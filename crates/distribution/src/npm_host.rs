//! npm operates in disposable directories. Only an anonymous verified
//! platform archive can cross the boundary into the normal slot transaction.
use crate::{
    Order, Origin, Result, Spec, Stage, Tool, fingerprint, npm_flow::*, npm_manifest, probe,
    regions, running, sources, space, transfer,
};
use NpmFailure::{CandidateLock, Machine, MissingNative, Official, Source, Staged};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha512};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::Duration,
};
use xingmang_storage::tools;

const NODE: &str = "https://nodejs.org/dist/v24.22.1/node-v24.22.1-win-x64.zip";
const NODE_UNAVAILABLE: &str = "无法取得已核对的 Node.js 24.22.1 免安装包，请检查网络后重试。";
const LOCAL: &str = "无法为 npm 准备独立的临时目录。";
const PARENT_LIMIT: u64 = 32 * 1024 * 1024;

pub(super) fn acquire(
    root: &Path,
    spec: &Spec,
    order: Order,
    cancel: &AtomicBool,
    current: &dyn Fn() -> bool,
    progress: &mut dyn FnMut(Stage),
) -> Result<File> {
    space::preflight_npm(root, spec)?;
    running(cancel)?;
    let tmp = tempfile::Builder::new()
        .prefix("xm-npm-")
        .rand_bytes(16)
        .tempdir_in(root)
        .map_err(|_| LOCAL)?;
    let dir = tmp.path();
    tools::check_directory(dir)?;
    let runtime = dir.join("runtime");
    tools::ensure_private(&runtime)?;
    progress(Stage::NodeRuntime);
    let bytes = transfer::run(
        cancel,
        transfer::metadata(
            NODE,
            crate::runtime_zip::SIZE,
            Duration::from_secs(150),
            "application/octet-stream",
        ),
    )
    .map_err(|_| NODE_UNAVAILABLE)?;
    crate::runtime_zip::extract(&bytes, &runtime, cancel)?;
    drop(bytes);
    let route = transfer::run(cancel, async { Ok(regions::resolve(order).await) })?;
    let request = NpmRequest {
        tool: spec.tool,
        os: std::env::consts::OS,
        arch: std::env::consts::ARCH,
        version: NpmVersion::Exact(&spec.version),
        first: if route == Order::OfficialFirst {
            NpmRegistry::Official
        } else {
            NpmRegistry::Mirror
        },
    };
    let mut host = Host {
        root,
        dir,
        runtime,
        spec,
        progress,
        current,
        archive: None,
    };
    match run_npm_install(&mut host, request, cancel) {
        Ok(found) if found.version == spec.version => {
            host.archive.take().ok_or(MissingNative.message())
        }
        Ok(_) => Err(Staged.message()),
        Err(NpmFailure::Recovery) => {
            // The child might still be using this transaction. Never retry
            // the source, promote the archive or tear down the working tree.
            let _ = tmp.keep();
            Err("npm 尚未确认退出，临时目录已保留。现用版本未更改。")
        }
        Err(_) if !current() => Err("登录或安装权限已改变，未激活工具。"),
        Err(e) => Err(e.message()),
    }
}

struct Host<'a> {
    root: &'a Path,
    dir: &'a Path,
    runtime: PathBuf,
    spec: &'a Spec,
    progress: &'a mut dyn FnMut(Stage),
    current: &'a dyn Fn() -> bool,
    archive: Option<File>,
}

fn origin(scope: NpmScope) -> Origin {
    match scope.registry() {
        NpmRegistry::Official => Origin::Npm,
        NpmRegistry::Mirror => Origin::Mirror,
    }
}

fn fresh(path: &Path, bytes: &[u8]) -> NpmResult<()> {
    let mut file = File::create_new(path).map_err(|_| Machine)?;
    file.write_all(bytes)
        .and_then(|_| file.sync_all())
        .map_err(|_| Machine)?;
    drop(file);
    let check = tools::open_source(path).map_err(|_| Machine)?;
    tools::same_file(path, &check).map_err(|_| Machine)
}

fn read_lock(cwd: &Path) -> NpmResult<Vec<u8>> {
    let path = cwd.join("package-lock.json");
    let mut file = tools::open_source(&path).map_err(|_| Machine)?;
    let len = file.metadata().map_err(|_| Machine)?.len();
    if len == 0 || len > LOCK_LIMIT as u64 {
        return Err(CandidateLock);
    }
    let mut data = Vec::with_capacity(len as usize);
    Read::by_ref(&mut file)
        .take(len + 1)
        .read_to_end(&mut data)
        .map_err(|_| Machine)?;
    tools::same_file(&path, &file).map_err(|_| Machine)?;
    if data.len() as u64 != len {
        return Err(CandidateLock);
    }
    Ok(data)
}

fn check_lock(cwd: &Path, expected: &[u8]) -> NpmResult<()> {
    if read_lock(cwd)? != expected {
        return Err(CandidateLock);
    }
    Ok(())
}

// npm's content-addressed package cache is only a lookup hint. Both
// tarballs are hashed again; the child is streamed into a new anonymous file.
fn cache_file(root: &Path, integrity: &str) -> NpmResult<(PathBuf, [u8; 64])> {
    let pin: [u8; 64] = integrity
        .strip_prefix("sha512-")
        .and_then(|s| STANDARD.decode(s).ok())
        .and_then(|v| v.try_into().ok())
        .ok_or(Official)?;
    let mut hex = String::with_capacity(128);
    for b in pin {
        use std::fmt::Write;
        write!(hex, "{b:02x}").map_err(|_| Machine)?;
    }
    Ok((
        root.join("cache/_cacache/content-v2/sha512")
            .join(&hex[..2])
            .join(&hex[2..4])
            .join(&hex[4..]),
        pin,
    ))
}

fn verify_parent(dir: &Path, spec: &Spec, cancel: &AtomicBool) -> NpmResult<()> {
    let (path, expected) = cache_file(dir, spec.parent_integrity().ok_or(Official)?)?;
    let mut file = tools::open_source(&path).map_err(|_| Source)?;
    let len = file.metadata().map_err(|_| Machine)?.len();
    if len == 0 || len > PARENT_LIMIT {
        return Err(Source);
    }
    let mut sum = Sha512::new();
    let mut block = vec![0u8; 128 * 1024];
    let mut total = 0;
    loop {
        running(cancel).map_err(|_| NpmFailure::Cancelled)?;
        let n = file.read(&mut block).map_err(|_| Machine)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > len {
            return Err(Source);
        }
        sum.update(&block[..n]);
    }
    tools::same_file(&path, &file).map_err(|_| Machine)?;
    if total != len || sum.finalize()[..] != expected {
        return Err(Source);
    }
    Ok(())
}

fn native(cwd: &Path, tool: Tool) -> NpmResult<PathBuf> {
    let name = match tool {
        Tool::Claude => "@anthropic-ai/claude-code-win32-x64",
        Tool::Codex => "@openai/codex-win32-x64",
        _ => return Err(NpmFailure::Unsupported),
    };
    Ok(cwd.join("node_modules").join(name))
}

// npm ci normally hoists the optional native package to the project root.
// npm install -g keeps it inside the installed parent's own node_modules.
// Probe exactly these two paths and reject ambiguous layouts.
fn platform_dir(base: &Path, tool: Tool, package: &str) -> NpmResult<PathBuf> {
    let flat = native(base, tool)?;
    let nested = native(&base.join("node_modules").join(package), tool)?;
    let present = |p: &Path| match fs::symlink_metadata(p) {
        Ok(_) => tools::check_directory(p).map(|_| true).map_err(|_| Machine),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err(Machine),
    };
    match (present(&flat)?, present(&nested)?) {
        (true, false) => Ok(flat),
        (false, true) => Ok(nested),
        _ => Err(MissingNative),
    }
}

impl Host<'_> {
    fn active(&self) -> NpmResult<()> {
        if !(self.current)() {
            return Err(NpmFailure::Cancelled);
        }
        Ok(())
    }
    fn scope(&self, cmd: &NpmCommand<'_>) -> PathBuf {
        self.dir.join(cmd.scope.directory())
    }
    fn exec(
        &self,
        cmd: &NpmCommand<'_>,
        cwd: &Path,
        lock: Option<&[u8]>,
        cancel: &AtomicBool,
    ) -> NpmResult<()> {
        self.active()?;
        fingerprint::node_runtime(&self.runtime, cancel).map_err(|_| Machine)?;
        if let Some(expected) = lock {
            check_lock(cwd, expected)?;
        }
        self.active()?;
        crate::npm_launch::run(&self.runtime, cwd, cmd, cancel)?;
        if let Some(expected) = lock {
            check_lock(cwd, expected)?;
        }
        self.active()
    }
}

impl NpmHost for Host<'_> {
    fn official_metadata(&mut self, url: &str, cancel: &AtomicBool) -> NpmResult<Vec<u8>> {
        self.active()?;
        (self.progress)(Stage::NpmReference);
        let [parent, child] = sources::metadata_urls(self.spec).map_err(|_| Official)?;
        if parent != url {
            return Err(Official);
        }
        let docs = transfer::run(cancel, async {
            let body = transfer::metadata(
                &parent,
                METADATA_LIMIT,
                METADATA_TIMEOUT,
                "application/json",
            )
            .await?;
            let platform =
                transfer::metadata(&child, METADATA_LIMIT, METADATA_TIMEOUT, "application/json")
                    .await?;
            npm_manifest::verify_native(self.spec, &body, &platform)?;
            Ok(body)
        });
        docs.map_err(|_| Official)
    }
    fn resolve_lock(
        &mut self,
        cmd: &NpmCommand<'_>,
        manifest: &[u8],
        cancel: &AtomicBool,
    ) -> NpmResult<Vec<u8>> {
        self.active()?;
        self.archive = None;
        let scope = self.scope(cmd);
        let cwd = scope.join("resolution");
        (self.progress)(match cmd.scope {
            NpmScope::Reference => Stage::NpmReference,
            _ => Stage::NpmResolve(origin(cmd.scope)),
        });
        fs::create_dir(&scope).map_err(|_| Machine)?;
        tools::check_directory(&scope).map_err(|_| Machine)?;
        tools::ensure_private(&cwd).map_err(|_| Machine)?;
        fresh(&scope.join("npmrc"), b"")?;
        fresh(&scope.join("global-npmrc"), b"")?;
        fresh(&cwd.join("package.json"), manifest)?;
        self.exec(cmd, &cwd, None, cancel)?;
        read_lock(&cwd)
    }
    fn download(
        &mut self,
        cmd: &NpmCommand<'_>,
        lock: &[u8],
        cancel: &AtomicBool,
    ) -> NpmResult<()> {
        (self.progress)(Stage::Downloading(origin(cmd.scope), 0));
        self.exec(cmd, &self.scope(cmd).join("resolution"), Some(lock), cancel)
    }
    fn verify_download(
        &mut self,
        cmd: &NpmCommand<'_>,
        lock: &[u8],
        cancel: &AtomicBool,
    ) -> NpmResult<()> {
        (self.progress)(Stage::NpmVerify);
        self.active()?;
        let dir = self.scope(cmd);
        let cwd = dir.join("resolution");
        check_lock(&cwd, lock)?;
        verify_parent(&dir, self.spec, cancel)?;
        let (src, _) = cache_file(&dir, self.spec.integrity)?;
        let file = transfer::download(Some(&src), self.root, self.spec, cancel, &mut |_| {})
            .map_err(|e| {
                if e == transfer::SAVE {
                    Machine
                } else {
                    MissingNative
                }
            })?;
        fingerprint::verify(
            &platform_dir(&cwd, cmd.tool, cmd.package)?,
            self.spec,
            cancel,
        )
        .map_err(|_| MissingNative)?;
        self.archive = Some(file);
        Ok(())
    }
    fn install_offline(
        &mut self,
        cmd: &NpmCommand<'_>,
        lock: &[u8],
        cancel: &AtomicBool,
    ) -> NpmResult<()> {
        (self.progress)(Stage::NpmOffline);
        self.exec(cmd, &self.scope(cmd).join("resolution"), Some(lock), cancel)
    }
    fn verify_staged(
        &mut self,
        cmd: &NpmCommand<'_>,
        lock: &[u8],
        cancel: &AtomicBool,
    ) -> NpmResult<String> {
        (self.progress)(Stage::NpmStage);
        self.active()?;
        let dir = self.scope(cmd);
        check_lock(&dir.join("resolution"), lock)?;
        verify_parent(&dir, self.spec, cancel).map_err(|_| Staged)?;
        let prefix = dir.join("staged-prefix");
        let path = platform_dir(&prefix, cmd.tool, cmd.package)?;
        (self.progress)(Stage::Checking);
        let exe = fingerprint::verify(&path, self.spec, cancel).map_err(|_| Staged)?;
        (self.progress)(Stage::Testing);
        probe::probe(&exe, self.root, self.spec.tool, &self.spec.version, cancel)
            .map_err(|_| Staged)?;
        Ok(self.spec.version.clone())
    }
    fn commit(&mut self, _cmd: &NpmCommand<'_>, cancel: &AtomicBool) -> NpmResult<()> {
        // Seal only this handoff; the outer queue rechecks the signature and
        // version and is the sole owner of atomic slot activation and rollback.
        self.active()?;
        running(cancel).map_err(|_| NpmFailure::Cancelled)?;
        self.archive.as_ref().map(|_| ()).ok_or(NpmFailure::Commit)
    }
    fn cleanup(&mut self, _: NpmScope) {
        // TempDir owns all three scopes. It removes them together on exit
        // unless the supervisor reports an indeterminate process state.
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_layout_accepts_one_location_only() {
        let root = tempfile::tempdir().unwrap();
        for (tool, package) in [
            (Tool::Claude, "@anthropic-ai/claude-code"),
            (Tool::Codex, "@openai/codex"),
        ] {
            let base = root.path().join(package);
            let direct = native(&base, tool).unwrap();
            let private = native(&base.join("node_modules").join(package), tool).unwrap();
            assert_eq!(platform_dir(&base, tool, package), Err(MissingNative));
            fs::create_dir_all(&private).unwrap();
            assert_eq!(platform_dir(&base, tool, package).unwrap(), private);
            fs::create_dir_all(&direct).unwrap();
            assert_eq!(platform_dir(&base, tool, package), Err(MissingNative));
            fs::remove_dir(&private).unwrap();
            assert_eq!(platform_dir(&base, tool, package).unwrap(), direct);
        }
    }
    #[test]
    fn package_lock_is_checked_by_value_at_every_step() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("package-lock.json");
        assert!(read_lock(dir.path()).is_err());
        fresh(&path, b"reference").unwrap();
        assert!(fresh(&path, b"replacement").is_err());
        assert!(check_lock(dir.path(), b"reference").is_ok());
        fs::write(&path, b"candidate").unwrap();
        assert_eq!(check_lock(dir.path(), b"reference"), Err(CandidateLock));
        File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len(LOCK_LIMIT as u64 + 1)
            .unwrap();
        assert_eq!(read_lock(dir.path()), Err(CandidateLock));
    }

    #[test]
    fn content_addresses_are_derived_from_pins_only() {
        let dir = tempfile::tempdir().unwrap();
        for s in ["sha1-any", "sha512-", "sha512-AAAA", "sha512-../../"] {
            assert!(cache_file(dir.path(), s).is_err());
        }
        let pin = STANDARD.encode([0x44; 64]);
        let (file, hash) = cache_file(dir.path(), &format!("sha512-{pin}")).unwrap();
        assert_eq!(hash, [0x44; 64]);
        assert_eq!(
            file,
            dir.path()
                .join("cache/_cacache/content-v2/sha512/44/44")
                .join("44".repeat(62))
        );
    }
}
