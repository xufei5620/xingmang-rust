//! Read-only, per-tool inventory. Run on a worker under the installation lock.
//! A displayed version never grants permission to launch or replace an app.

use xingmang_tool_planner::Tool;

const UNSUPPORTED: &str = "当前系统或工具不支持这项桌面应用检查。";

#[cfg(not(target_os = "macos"))]
pub fn probe(_: Tool) -> Result<Option<String>, &'static str> {
    Err(UNSUPPORTED)
}

#[cfg(target_os = "macos")]
pub use native::detect;
#[cfg(target_os = "macos")]
pub fn probe(tool: Tool) -> Result<Option<String>, &'static str> {
    Ok(detect(tool)?.map(|app| app.version))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct App {
    pub version: String,
    /// Only the short name from the closed, verified candidate list.
    pub name: &'static str,
    pub personal: bool,
}

#[cfg(any(target_os = "macos", test))]
mod policy {
    use super::*;
    use crate::desktop_macos::{BundleEvidence, mac_target, verify_evidence};
    use xingmang_distribution::desktop_sources::Identity;

    pub(super) const PATH: &str = "无法核实应用程序目录的路径、所有者或访问权限。";
    pub(super) const INVALID: &str = "无法核实应用的身份、签名、版本或系统兼容性。";

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub(super) enum Root<'a> {
        System,
        Personal(&'a str),
    }

    // Match tool-planner's local home convention. HOME is only a hint: the
    // native walk also requires the home directory to belong to the caller.
    fn personal(home: Option<&str>) -> Result<Root<'_>, &'static str> {
        let name = home.and_then(|h| h.strip_prefix("/Users/")).ok_or(PATH)?;
        if name.is_empty()
            || name.len() > 255
            || name.starts_with('.')
            || name.contains(['/', '\\', ':'])
            || name.chars().any(char::is_control)
        {
            return Err(PATH);
        }
        Ok(Root::Personal(name))
    }

    // As in darwin-path-trust, /Applications can be group-writable by
    // wheel or admin. A sticky bit never excuses a world-writable parent.
    pub(super) fn trusted(uid: u32, owner: u32, group: u32, mode: u32, home: bool) -> bool {
        uid != 0
            && (owner == uid || (!home && owner == 0))
            && mode & 0o002 == 0
            && (mode & 0o020 == 0 || matches!(group, 0 | 80))
    }

    pub(super) fn select(
        tool: Tool,
        arch: &str,
        home: Option<&str>,
        mut inspect: impl FnMut(Root<'_>, &'static str) -> Result<Option<BundleEvidence>, &'static str>,
    ) -> Result<Option<App>, &'static str> {
        let target = mac_target(tool, "macos", arch).ok_or(UNSUPPORTED)?;
        let Identity::MacBundle { bundle, .. } = target.identity() else {
            return Err(UNSUPPORTED);
        };
        // Both names shipped with com.openai.codex. inspect_installed checks
        // the real identifier, not the name, and reports the catalog identity.
        let alias = (tool == Tool::CodexDesktop).then_some("Codex.app");
        let mut failure = None;
        for root in [Ok(Root::System), personal(home)] {
            let root = match root {
                Ok(root) => root,
                Err(reason) => {
                    failure.get_or_insert(reason);
                    continue;
                }
            };
            for name in [alias, Some(bundle)].into_iter().flatten() {
                let reason = match inspect(root, name) {
                    Ok(None) => continue,
                    Err(reason) => reason,
                    Ok(Some(proof)) => {
                        // The signed plist supplies the parsed release. There
                        // is no remote feed or expected update in inventory.
                        if verify_evidence(target, arch, &proof, &proof.version).is_ok() {
                            return Ok(Some(App {
                                version: proof.version,
                                name: name.strip_suffix(".app").ok_or(INVALID)?,
                                personal: matches!(root, Root::Personal(_)),
                            }));
                        }
                        INVALID
                    }
                };
                failure.get_or_insert(reason);
            }
        }
        // A verified copy wins over an earlier damaged one. Only a complete
        // set of negative lookups is evidence that the app is absent.
        failure.map_or(Ok(None), Err)
    }
}

#[cfg(target_os = "macos")]
mod native {
    use super::policy::{INVALID, PATH, Root, select, trusted};
    use super::*;
    use crate::{desktop_macos::mac_target, mac_bundle};
    use rustix::fs::{Mode, OFlags, open, openat};
    use rustix::io::Errno;
    use rustix::process::{geteuid, getuid};
    use std::fs::File;
    use std::os::unix::fs::MetadataExt;
    use std::path::PathBuf;
    use xingmang_distribution::desktop_sources::Failure;

    fn flags() -> OFlags {
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK
    }

    fn check(file: &File, uid: u32, home: bool) -> Result<(), &'static str> {
        let meta = file.metadata().map_err(|_| PATH)?;
        trusted(uid, meta.uid(), meta.gid(), meta.mode(), home)
            .then_some(())
            .ok_or(PATH)
    }

    // tools::identity requires a single-link regular file. For an open
    // application directory use the same volume/inode pair as mac_swap.
    fn directory_id(dir: &File) -> Result<(u64, u64), &'static str> {
        let meta = dir.metadata().map_err(|_| PATH)?;
        Ok((meta.dev(), meta.ino()))
    }

    // Each openat takes one validated component, relative to a pinned parent.
    // ENOENT is a negative lookup only below a confirmed system or user root.
    fn locate(
        root: Root<'_>,
        name: &str,
        uid: u32,
    ) -> Result<Option<(PathBuf, File)>, &'static str> {
        let mut path = PathBuf::from("/");
        let mut dir = File::from(open(&path, flags(), Mode::empty()).map_err(|_| PATH)?);
        check(&dir, uid, false)?;
        if let Root::Personal(user) = root {
            for (part, home) in [("Users", false), (user, true)] {
                dir = File::from(openat(&dir, part, flags(), Mode::empty()).map_err(|_| PATH)?);
                check(&dir, uid, home)?;
                path.push(part);
            }
        }
        for part in ["Applications", name] {
            dir = match openat(&dir, part, flags(), Mode::empty()) {
                Ok(fd) => File::from(fd),
                Err(Errno::NOENT) => return Ok(None),
                Err(_) => return Err(PATH),
            };
            check(&dir, uid, false)?;
            path.push(part);
        }
        Ok(Some((path, dir)))
    }

    pub fn detect(tool: Tool) -> Result<Option<App>, &'static str> {
        mac_target(tool, "macos", std::env::consts::ARCH).ok_or(UNSUPPORTED)?;
        let uid = geteuid();
        if uid.is_root() || uid != getuid() {
            return Err("请以普通用户身份检查桌面应用。");
        }
        let uid = uid.as_raw();
        let (arch, os) = mac_bundle::machine().map_err(|_| "无法核实 Mac 的处理器或系统版本。")?;
        let home = std::env::var("HOME").ok();
        select(tool, arch, home.as_deref(), |root, name| {
            let Some((path, pinned)) = locate(root, name, uid)? else {
                return Ok(None);
            };
            let proof =
                mac_bundle::inspect_installed(tool, &path, &os).map_err(|reason| match reason {
                    Failure::PermissionDenied => PATH,
                    Failure::Unavailable => "未能完成系统验证，请稍后重试。",
                    _ => INVALID,
                })?;
            let (_, current) = locate(root, name, uid)?.ok_or(PATH)?;
            if directory_id(&current)? != directory_id(&pinned)? {
                return Err("检查期间应用发生了变化，请重新检查。");
            }
            Ok(Some(proof))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::policy::{INVALID, PATH, Root::*, select, trusted};
    use super::*;
    use crate::desktop_macos::{BundleEvidence, mac_target};
    use Tool::*;
    use xingmang_distribution::desktop_sources::Identity;

    const HOME: Option<&str> = Some("/Users/小明");

    fn proof(tool: Tool) -> BundleEvidence {
        let Identity::MacBundle {
            bundle,
            identifier,
            team,
            ..
        } = mac_target(tool, "macos", "arm64").unwrap().identity()
        else {
            unreachable!()
        };
        BundleEvidence {
            bundle: bundle.into(),
            identifier: identifier.into(),
            team: team.into(),
            version: "2.34.0".into(),
            arch: "arm64".into(),
            codesign_ok: true,
            gatekeeper_ok: true,
            plain_bundle: true,
            minimum_os_met: true,
        }
    }

    #[test]
    fn probes_only_the_requested_names_and_prefers_the_system_copy() {
        for (tool, names) in [
            (CodexDesktop, &["Codex.app", "ChatGPT.app"][..]),
            (ClaudeDesktop, &["Claude.app"][..]),
            (AntigravityDesktop, &["Antigravity.app"][..]),
        ] {
            let mut visits = Vec::new();
            assert_eq!(
                select(tool, "arm64", HOME, |root, name| {
                    visits.push((root == System, name));
                    Ok(None)
                }),
                Ok(None)
            );
            let expected: Vec<_> = [true, false]
                .into_iter()
                .flat_map(|system| names.iter().map(move |&name| (system, name)))
                .collect();
            assert_eq!(visits, expected);
            let first = select(tool, "aarch64", None, |root, name| {
                assert_eq!((root, name), (System, names[0]));
                Ok(Some(proof(tool)))
            });
            assert_eq!(
                first,
                Ok(Some(App {
                    version: "2.34.0".into(),
                    name: names[0].strip_suffix(".app").unwrap(),
                    personal: false
                }))
            );
        }
        for (tool, arch) in [
            (Codex, "arm64"),
            (WorkBuddy, "x64"),
            (ClaudeDesktop, "i686"),
        ] {
            assert_eq!(select(tool, arch, HOME, |_, _| panic!()), Err(UNSUPPORTED));
        }
    }

    #[test]
    fn failed_checks_do_not_hide_a_valid_personal_copy_or_imply_absence() {
        for tool in [CodexDesktop, ClaudeDesktop, AntigravityDesktop] {
            for found in [false, true] {
                let result = select(tool, "x64", HOME, |root, name| {
                    if root == System {
                        return Err(PATH);
                    }
                    assert_eq!(root, Personal("小明"));
                    if !found || name == "Codex.app" {
                        return Ok(None);
                    }
                    let mut app = proof(tool);
                    app.arch = "universal".into();
                    Ok(Some(app))
                });
                assert_eq!(
                    result,
                    if found {
                        Ok(Some(App {
                            version: "2.34.0".into(),
                            name: match tool {
                                CodexDesktop => "ChatGPT",
                                ClaudeDesktop => "Claude",
                                AntigravityDesktop => "Antigravity",
                                _ => unreachable!(),
                            },
                            personal: true,
                        }))
                    } else {
                        Err(PATH)
                    }
                );
            }
        }
    }

    #[test]
    fn rejects_legacy_chat_wrong_publisher_and_incompatible_apps() {
        for case in 0..9 {
            let mut app = proof(CodexDesktop);
            match case {
                0 => app.identifier = "com.openai.chat".into(),
                1 => app.team = "OTHER".into(),
                2 => app.bundle = "Claude.app".into(),
                3 => app.arch = "x64".into(),
                4 => app.minimum_os_met = false,
                5 => app.plain_bundle = false,
                6 => app.gatekeeper_ok = false,
                7 => app.codesign_ok = false,
                _ => app.version.clear(),
            }
            let result = select(CodexDesktop, "arm64", HOME, |root, name| {
                Ok((root == System && name == "ChatGPT.app").then(|| app.clone()))
            });
            assert_eq!(result, Err(INVALID));
        }
    }

    #[test]
    fn refuses_untrusted_homes_and_shared_writers() {
        for home in [
            None,
            Some("/"),
            Some("/Users/"),
            Some("/Users/."),
            Some("/Users/a/../b"),
            Some("/Users/a\\b"),
            Some("/Users/a\nb"),
            Some("/tmp/a"),
        ] {
            assert_eq!(
                select(ClaudeDesktop, "arm64", home, |root, _| {
                    assert_eq!(root, System);
                    Ok(None)
                }),
                Err(PATH)
            );
        }
        assert!(trusted(501, 0, 80, 0o775, false));
        assert!(trusted(501, 501, 20, 0o700, true));
        assert!(!trusted(0, 0, 0, 0o755, false));
        assert!(!trusted(501, 0, 0, 0o755, true));
        assert!(!trusted(501, 502, 20, 0o755, true));
        assert!(!trusted(501, 501, 20, 0o775, false));
        assert!(!trusted(501, 0, 80, 0o1777, false));
    }
}
