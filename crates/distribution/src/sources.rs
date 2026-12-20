//! A source is a closed recipe, never a URL from the UI. A local selection
//! cannot trigger a network fallback. A mirror cannot define the release.
use crate::{
    Result, Spec, Tool, npm_manifest,
    regions::{self, Order},
    running,
    transfer::{self, Remote, metadata},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::{fs::File, path::Path, sync::atomic::AtomicBool, time::Duration};
use xingmang_install_core::{ExactVersion, Source};

const OFFICIAL: &str = "https://registry.npmjs.org";
const MIRROR: &str = "https://registry.npmmirror.com";
const XAI: &str = "https://x.ai/cli";
const GOOGLE: &str = "https://storage.googleapis.com/grok-build-public-artifacts/cli";
pub(super) const STABLE: [&str; 2] = [
    "https://x.ai/cli/stable",
    "https://storage.googleapis.com/grok-build-public-artifacts/cli/stable",
];
const AGY: &str = "https://antigravity-cli-auto-updater-974169037036.us-central1.run.app/manifests";
const META: Duration = Duration::from_secs(10);
const NO_RELEASE: &str = "官方清单与已验证的安装包不一致，请重新检查版本。";
const INVALID: &str = "当前工具没有这个下载源。";
const NPM_FAILURE: &str = "暂时无法核对 npm 官方清单，未下载软件。可重试或选择已下载的本地安装包。";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Local,
    Npm,
    Mirror,
    Bucket,
    Xai,
    Google,
}
impl Origin {
    pub fn label(self) -> &'static str {
        match self {
            Self::Npm => "npm 官方源",
            Self::Mirror => "国内 npm 镜像",
            Self::Local => "本地安装包",
            Self::Xai => "xAI 官方源",
            Self::Google => "Google 官方源",
            Self::Bucket => "星芒下载源",
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Plan {
    pub file: bool,
    pub order: Order,
    pub bucket: bool,
}
impl Plan {
    pub(super) fn candidates(self, spec: &Spec) -> Vec<Source> {
        use Source::*;
        if self.file {
            return vec![Official];
        }
        if !spec.standalone() {
            return if self.order == Order::OfficialFirst {
                vec![Official, Mirror]
            } else {
                vec![Mirror, Official]
            };
        }
        // The Grok stable lookup happens only after the bucket is skipped or
        // fails. The two vendor roots each have an extension/no-extension URL.
        let mut list = vec![Official];
        if self.bucket {
            list.insert(0, Bucket);
        }
        list
    }
    pub(super) fn prepare(self, spec: &Spec, cancel: &AtomicBool) -> Result<Vec<Source>> {
        if self.file || spec.standalone() {
            return Ok(self.candidates(spec));
        }
        transfer::run(cancel, async {
            let [parent, platform] = metadata_urls(spec)?;
            let doc = metadata(&parent, 256 * 1024, META, "application/json")
                .await
                .map_err(|_| NPM_FAILURE)?;
            running(cancel)?;
            let binary = metadata(&platform, 256 * 1024, META, "application/json")
                .await
                .map_err(|_| NPM_FAILURE)?;
            npm_manifest::verify_native(spec, &doc, &binary)?;
            let order = regions::resolve(self.order).await;
            Ok(Self { order, ..self }.candidates(spec))
        })
    }
}

// Grok uses an independent Windows release. On Unix both the package and
// its parent must be pinned to npm before either download route is tried.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Release {
    Npm(&'static str),
    GrokWindows,
    Google {
        manifest: String,
        packaging: &'static str,
    },
}

pub(super) fn release(spec: &Spec) -> Result<Release> {
    Ok(match spec.tool {
        Tool::Claude => Release::Npm("@anthropic-ai/claude-code"),
        Tool::Codex => Release::Npm("@openai/codex"),
        Tool::Grok if spec.os == "win32" && spec.cpu == "x64" => Release::GrokWindows,
        Tool::Grok if matches!(spec.os, "darwin" | "linux") => Release::Npm("@xai-official/grok"),
        Tool::AntigravityCli => {
            let (name, packaging) = match (spec.os, spec.cpu) {
                ("win32", "x64") => ("windows_amd64", "executable"),
                ("darwin", "x64") => ("darwin_amd64", "tar.gz"),
                ("darwin", "arm64") => ("darwin_arm64", "tar.gz"),
                _ => return Err(INVALID),
            };
            Release::Google {
                manifest: format!("{AGY}/{name}.json"),
                packaging,
            }
        }
        _ => return Err(INVALID),
    })
}

pub(super) fn metadata_urls(spec: &Spec) -> Result<[String; 2]> {
    let Release::Npm(main) = release(spec)? else {
        return Err(INVALID);
    };
    let url = |name: &str, v: &str| format!("{OFFICIAL}/{}/{v}", name.replace('/', "%2f"));
    Ok([
        url(main, &spec.version),
        url(&spec.package, &spec.package_version),
    ])
}

fn mirror_pair(spec: &Spec) -> Result<(String, String)> {
    if !matches!(release(spec)?, Release::Npm(_)) {
        return Err(INVALID);
    }
    let package = spec.package.strip_prefix('@').ok_or(INVALID)?;
    let (_, name) = package.split_once('/').ok_or(INVALID)?;
    let file = format!("{name}-{}.tgz", spec.package_version);
    let path = format!("/@{package}/-/{file}");
    if spec.url != format!("{OFFICIAL}{path}") {
        return Err(INVALID);
    }
    let target = format!(
        "https://cdn.npmmirror.com/packages/%40{package}/{}/{file}",
        spec.package_version
    );
    Ok((format!("{MIRROR}{path}"), target))
}

fn digest_matches(spec: &Spec, hex: &str) -> bool {
    let Some(expected) = spec
        .integrity
        .strip_prefix("sha512-")
        .and_then(|s| STANDARD.decode(s).ok())
    else {
        return false;
    };
    expected.len() == 64 && transfer::same_hex(&expected, hex)
}

fn verify_google(spec: &Spec, bytes: &[u8]) -> Result<()> {
    #[derive(serde::Deserialize)]
    struct Manifest<'a> {
        version: &'a str,
        url: &'a str,
        sha512: &'a str,
    }
    let item: Manifest = serde_json::from_slice(bytes).map_err(|_| NO_RELEASE)?;
    if spec.tool != Tool::AntigravityCli
        || item.version != spec.version
        || item.url != spec.url
        || !digest_matches(spec, item.sha512)
    {
        return Err(NO_RELEASE);
    }
    Ok(())
}

fn numeric(version: &str) -> Option<[u32; 3]> {
    if version.len() > 80
        || version.contains('+')
        || ExactVersion::parse(version).is_none()
        || version
            .split_once('-')
            .is_some_and(|(_, pre)| pre.len() > 63)
    {
        return None;
    }
    let mut parts = version.split('-').next()?.split('.');
    Some([
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    ])
}

async fn grok_primary(spec: &Spec, cancel: &AtomicBool) -> Result<usize> {
    for start in [0, 1] {
        running(cancel)?;
        let Ok((bytes, origin)) = transfer::stable(STABLE, start).await else {
            continue;
        };
        let Ok(text) = std::str::from_utf8(&bytes) else {
            continue;
        };
        let version = text.trim();
        let Some(stable) = numeric(version) else {
            continue;
        };
        let requested = numeric(&spec.version).ok_or(INVALID)?;
        if requested > stable || (requested == stable && version.contains('-')) {
            return Err("该版本高于 xAI 当前稳定版，请改用已核验的稳定版本。");
        }
        return Ok(origin);
    }
    // An explicitly pinned release remains usable if both indexes are offline.
    Ok(0)
}

fn grok_urls(spec: &Spec, first: usize) -> [(Origin, String); 4] {
    let roots = [(Origin::Xai, XAI), (Origin::Google, GOOGLE)];
    std::array::from_fn(|i| {
        let (origin, root) = roots[(first + i / 2) % 2];
        let ext = if i % 2 == 0 { ".exe" } else { "" };
        (
            origin,
            format!("{root}/grok-{}-windows-x86_64{ext}", spec.version),
        )
    })
}

pub(super) struct Job<'a> {
    pub spec: &'a Spec,
    pub root: &'a Path,
    pub cancel: &'a AtomicBool,
}
impl Job<'_> {
    pub(super) fn online(
        &self,
        kind: Source,
        mut progress: impl FnMut(Origin, u64),
    ) -> Result<File> {
        let Self { spec, root, cancel } = *self;
        transfer::run(cancel, async {
            if kind == Source::Mirror && !spec.standalone() {
                progress(Origin::Mirror, 0);
                let (url, cdn) = mirror_pair(spec)?;
                return transfer::fetch(
                    Remote {
                        url: &url,
                        cdn: Some(&cdn),
                        sha256: None,
                    },
                    root,
                    spec,
                    cancel,
                    &mut |n| progress(Origin::Mirror, n),
                )
                .await;
            }
            if kind != Source::Official {
                return Err(INVALID);
            }
            let origin = match release(spec)? {
                Release::GrokWindows => {
                    let first = grok_primary(spec, cancel).await?;
                    for (origin, url) in grok_urls(spec, first) {
                        running(cancel)?;
                        progress(origin, 0);
                        match transfer::fetch(
                            Remote {
                                url: &url,
                                cdn: None,
                                sha256: None,
                            },
                            root,
                            spec,
                            cancel,
                            &mut |n| progress(origin, n),
                        )
                        .await
                        {
                            Ok(file) => return Ok(file),
                            Err(transfer::SAVE) => return Err(transfer::SAVE),
                            Err(_) => running(cancel)?,
                        }
                    }
                    return Err("无法下载 Grok 安装包，请检查网络后重试。");
                }
                Release::Google { manifest, .. } => {
                    progress(Origin::Google, 0);
                    let data = metadata(&manifest, 16 * 1024, META, "application/json").await?;
                    verify_google(spec, &data)?;
                    Origin::Google
                }
                Release::Npm(_) => {
                    progress(Origin::Npm, 0);
                    Origin::Npm
                }
            };
            transfer::fetch(
                Remote {
                    url: spec.url,
                    cdn: None,
                    sha256: None,
                },
                root,
                spec,
                cancel,
                &mut |n| progress(origin, n),
            )
            .await
        })
    }
}

/// The account service alone implements this port. A preview without a live
/// session passes None. No account headers are forwarded to object storage.
pub trait BucketAccess: Sync {
    fn issue(&self, key: &str, renew: bool, cancel: &AtomicBool) -> Result<crate::tickets::Reply>;
}

impl Job<'_> {
    pub(super) fn bucket(
        &self,
        broker: &dyn BucketAccess,
        authorized: impl Fn() -> bool,
        progress: &mut dyn FnMut(u64),
    ) -> Result<File> {
        use crate::{
            buckets,
            tickets::{self, Reply},
        };
        let Self { spec, root, cancel } = *self;
        let check = || {
            running(cancel)?;
            if !authorized() {
                return Err("当前账号无法使用星芒下载源。");
            }
            Ok(())
        };
        check()?;
        let packaging = match release(spec)? {
            Release::GrokWindows => "executable",
            Release::Google { packaging, .. } => packaging,
            Release::Npm(_) => return Err(INVALID),
        };
        let index = buckets::index(spec.tool, spec.os, spec.cpu).ok_or(INVALID)?;
        let bytes = transfer::run(
            cancel,
            metadata(&index.url, index.max_bytes, META, "application/json"),
        )?;
        let found = buckets::parse(
            spec.tool,
            spec.os,
            spec.cpu,
            &bytes,
            Some(&spec.version),
            jiff::Timestamp::now().as_second(),
        )?;
        if found.version != spec.version
            || found.bytes != spec.bytes
            || found.packaging != packaging
            || found
                .sha512
                .as_deref()
                .is_some_and(|h| !digest_matches(spec, h))
            || found
                .build
                .as_ref()
                .is_some_and(|b| !spec.url.contains(&format!("-{b}/")))
        {
            return Err(NO_RELEASE);
        }
        let key = tickets::object_key(&found)?;
        for attempt in 0..=2 {
            check()?;
            let ticket = broker.issue(key, attempt > 0, cancel)?;
            check()?;
            let url = match &ticket {
                Reply::Issued(t) => {
                    if t.expires_at_ms() <= jiff::Timestamp::now().as_millisecond()
                        || t.url().as_str().split_once('?').map(|x| x.0) != Some(found.url.as_str())
                    {
                        return Err(INVALID);
                    }
                    t.url().as_str()
                }
                Reply::Rejected(denial) => return Err(denial.message()),
                // Legacy public object access is restricted to the original
                // transition case, never an explicit rejection or renewal.
                Reply::Unavailable(_) if attempt == 0 => &found.url,
                Reply::Unavailable(e) => return Err(e),
            };
            progress(0);
            let r = transfer::run(
                cancel,
                transfer::fetch(
                    Remote {
                        url,
                        cdn: None,
                        sha256: Some(&found.sha256),
                    },
                    root,
                    spec,
                    cancel,
                    progress,
                ),
            );
            if matches!(r, Err(transfer::DENIED))
                && matches!(ticket, Reply::Issued(_))
                && attempt < 2
            {
                continue;
            }
            check()?;
            return r;
        }
        Err(transfer::DENIED)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn pinned(tool: Tool) -> Spec {
        Spec::for_platform(tool, "windows", "x86_64").unwrap()
    }
    #[test]
    fn fallback_order_for_unknown_overseas_fixed_and_airgapped() {
        use Source::*;
        let a = Plan {
            file: false,
            order: Order::Auto,
            bucket: true,
        };
        let b = Plan { file: true, ..a };
        for tool in [Tool::Claude, Tool::Codex] {
            let s = pinned(tool);
            assert_eq!(a.candidates(&s), [Mirror, Official]);
            assert_eq!(
                Plan {
                    order: Order::OfficialFirst,
                    ..a
                }
                .candidates(&s),
                [Official, Mirror]
            );
            assert_eq!(
                Plan {
                    order: Order::MirrorFirst,
                    ..a
                }
                .candidates(&s),
                [Mirror, Official]
            );
            assert_eq!(b.prepare(&s, &AtomicBool::new(false)).unwrap(), [Official]);
        }
        for tool in [Tool::Grok, Tool::AntigravityCli] {
            let s = pinned(tool);
            assert_eq!(a.candidates(&s), [Bucket, Official]);
            assert_eq!(Plan { bucket: false, ..a }.candidates(&s), [Official]);
            assert_eq!(b.candidates(&s), [Official]);
        }
    }
    #[test]
    fn only_canonical_native_cdn_object_matches_checked_release() {
        let c = pinned(Tool::Codex);
        let [main, binary] = metadata_urls(&c).unwrap();
        assert_eq!(main, "https://registry.npmjs.org/@openai%2fcodex/0.177.4");
        assert_eq!(binary, format!("{main}-win32-x64"));
        let (mirror, cdn) = mirror_pair(&c).unwrap();
        assert_eq!(
            mirror,
            "https://registry.npmmirror.com/@openai/codex/-/codex-0.177.4-win32-x64.tgz"
        );
        assert_eq!(
            cdn,
            "https://cdn.npmmirror.com/packages/%40openai/codex/0.177.4-win32-x64/codex-0.177.4-win32-x64.tgz"
        );
        assert!(mirror_pair(&pinned(Tool::Grok)).is_err());
        assert!(metadata_urls(&pinned(Tool::AntigravityCli)).is_err());
    }
    #[test]
    fn grok_download_root_follows_answering_stable_origin() {
        let s = pinned(Tool::Grok);
        let urls = grok_urls(&s, 1);
        assert_eq!(urls[0].0, Origin::Google);
        assert_eq!(urls[1].1.strip_suffix(".exe"), None);
        assert_eq!(urls[0].1, format!("{}.exe", urls[1].1));
        assert_eq!(urls[2].0, Origin::Xai);
        assert_eq!(urls[2].1, s.url);
        assert!(numeric("1.1.100").unwrap() > numeric("1.1.9").unwrap());
        assert!(numeric("1.2.3-rc.1").is_some());
        for v in ["1.2.3\n4", "latest", "1.2.3+build", "../1.2.3"] {
            assert_eq!(numeric(v), None);
        }
    }
    #[test]
    fn checks_google_manifest_before_accepting_any_package_url() {
        let s = pinned(Tool::AntigravityCli);
        let doc=serde_json::json!({"version":s.version,"url":s.url,"sha512":"1bc7d46da13a31c3520b108b31409274403a8dcb54266cd72e83e7415d5803d2542364e1880f0ddb51aa8de537a6e989bc4f0265a854c127e3ef2d5cfa31c410"}).to_string();
        verify_google(&s, doc.as_bytes()).unwrap();
        for wrong in [
            doc.replace("5833254750781440", "1000"),
            doc.replace("1.6.1", "1.6.0"),
            doc.replace("1bc7d46d", "2bc7d46d"),
        ] {
            assert!(verify_google(&s, wrong.as_bytes()).is_err());
        }
    }

    #[test]
    fn unix_npm_routes_pin_both_documents_and_the_only_cdn_target() {
        use Source::*;
        let plan = Plan {
            file: false,
            order: Order::Auto,
            bucket: true,
        };
        for (platform, os) in [("macos", "darwin"), ("linux", "linux")] {
            for (arch, cpu) in [("x86_64", "x64"), ("aarch64", "arm64")] {
                for (tool, parent, version) in [
                    (Tool::Claude, "@anthropic-ai/claude-code", "2.1.347"),
                    (Tool::Codex, "@openai/codex", "0.177.4"),
                    (Tool::Grok, "@xai-official/grok", "1.0.112"),
                ] {
                    let spec = Spec::for_platform(tool, platform, arch).unwrap();
                    assert_eq!(release(&spec), Ok(Release::Npm(parent)));
                    assert_eq!(plan.candidates(&spec), [Mirror, Official]);
                    assert_eq!(
                        Plan {
                            order: Order::OfficialFirst,
                            ..plan
                        }
                        .candidates(&spec),
                        [Official, Mirror]
                    );
                    assert_eq!(
                        Plan { file: true, ..plan }
                            .prepare(&spec, &AtomicBool::new(false))
                            .unwrap(),
                        [Official]
                    );
                    let (package, pin) = if tool == Tool::Codex {
                        (parent.to_owned(), format!("{version}-{os}-{cpu}"))
                    } else {
                        (format!("{parent}-{os}-{cpu}"), version.to_owned())
                    };
                    let [main, native] = metadata_urls(&spec).unwrap();
                    assert_eq!(
                        main,
                        format!(
                            "https://registry.npmjs.org/{}/{version}",
                            parent.replace('/', "%2f")
                        )
                    );
                    assert_eq!(
                        native,
                        format!(
                            "https://registry.npmjs.org/{}/{pin}",
                            package.replace('/', "%2f")
                        )
                    );
                    let file = format!("{}-{pin}.tgz", package.rsplit('/').next().unwrap());
                    let (mirror, cdn) = mirror_pair(&spec).unwrap();
                    assert_eq!(
                        mirror,
                        format!("https://registry.npmmirror.com/{package}/-/{file}")
                    );
                    assert_eq!(
                        cdn,
                        format!(
                            "https://cdn.npmmirror.com/packages/%40{}/{pin}/{file}",
                            package.strip_prefix('@').unwrap()
                        )
                    );
                }
            }
        }
    }

    #[test]
    fn mirror_cannot_select_another_host_chip_or_query() {
        let mut spec = Spec::for_platform(Tool::Grok, "macos", "aarch64").unwrap();
        for url in [
            "https://registry.npmjs.org.invalid/@xai-official/grok-darwin-arm64/-/grok-darwin-arm64-1.0.112.tgz",
            "https://registry.npmjs.org/@xai-official/grok-darwin-x64/-/grok-darwin-x64-1.0.112.tgz",
            "https://registry.npmjs.org/@xai-official/grok-darwin-arm64/-/grok-darwin-arm64-1.0.112.tgz?q=1",
        ] {
            spec.url = url;
            assert!(mirror_pair(&spec).is_err());
        }
    }

    #[test]
    fn mac_google_manifests_and_bucket_archives_bind_the_selected_chip() {
        use Source::*;
        let plan = Plan {
            file: false,
            order: Order::MirrorFirst,
            bucket: true,
        };
        for (arch, name, path, sha512) in [
            (
                "x86_64",
                "darwin_amd64",
                "darwin-x64/cli_mac_x64.tar.gz",
                "9c1679e9c8bee175a1bfea011b31df1621e3078a9f60e5d4b83a065f64af80f08617b9d40d98d50574a8d09345b6c1cb2ccf62a5f292ca009386ca8d7cb7215e",
            ),
            (
                "aarch64",
                "darwin_arm64",
                "darwin-arm/cli_mac_arm64.tar.gz",
                "d520f3b82986213f36b05220ce6fd4b249b4d41a5ac6b18de3db81631d79bbb6cf996550ebe74e7c46c638e11e9e01a3af05a9d95c375df4be956aac4c961e78",
            ),
        ] {
            let spec = Spec::for_platform(Tool::AntigravityCli, "macos", arch).unwrap();
            assert_eq!(
                release(&spec),
                Ok(Release::Google {
                    manifest: format!(
                        "https://antigravity-cli-auto-updater-974169037036.us-central1.run.app/manifests/{name}.json"
                    ),
                    packaging: "tar.gz",
                })
            );
            assert!(metadata_urls(&spec).is_err());
            assert!(mirror_pair(&spec).is_err());
            assert_eq!(plan.candidates(&spec), [Bucket, Official]);
            assert_eq!(
                Plan {
                    bucket: false,
                    ..plan
                }
                .candidates(&spec),
                [Official]
            );
            assert_eq!(Plan { file: true, ..plan }.candidates(&spec), [Official]);
            let doc = serde_json::json!({
                "version": "1.6.1",
                "url": format!("https://storage.googleapis.com/antigravity-public/antigravity-cli/1.6.1-5833254750781440/{path}"),
                "sha512": sha512
            }).to_string();
            verify_google(&spec, doc.as_bytes()).unwrap();
            for wrong in [
                doc.replace(path, "windows-x64/cli_windows_x64.exe"),
                doc.replace("5833254750781440", "1000"),
                doc.replace(".tar.gz", ".tar.gz?alternate=1"),
                doc.replace(sha512, &"0".repeat(128)),
            ] {
                assert!(verify_google(&spec, wrong.as_bytes()).is_err());
            }
        }
        assert_eq!(
            release(&pinned(Tool::AntigravityCli)),
            Ok(Release::Google {
                manifest: format!("{AGY}/windows_amd64.json"),
                packaging: "executable",
            })
        );
        let windows = pinned(Tool::Grok);
        assert_eq!(release(&windows), Ok(Release::GrokWindows));
        assert!(metadata_urls(&windows).is_err());
    }
}
