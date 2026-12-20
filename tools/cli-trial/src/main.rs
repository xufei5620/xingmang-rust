//! Opt-in interop test. Uses only the bundled sample login and disposable
//! directories. The signed binaries receive a synthetic key via files, never
//! via an argument. All gateway origins are replaced before a CLI is run.
#![forbid(unsafe_code)]

mod process;
mod relay;
mod shapes;

use std::{fs::File, io::Write, path::Path, sync::atomic::AtomicBool};
use xingmang_account_core::Realm;
use xingmang_account_service::{Client, Login};
use xingmang_cli_config::{
    endpoint,
    post_install::{Request, Scope},
};
use xingmang_distribution::{Completion, Trial, install, package};
use xingmang_install_core::{Eligibility, Policy, Tool};
use xingmang_route_policy::Line;
use xingmang_storage::{
    profile_tx::{ConfigStore, Profile},
    tools,
};

type Result<T> = std::result::Result<T, &'static str>;
const SETUP: &str = "无法准备独立的模拟工作目录";
const FILES: &str = "模拟配置未通过回读检查";
const TOOLS: [(Tool, &str); 4] = [
    (Tool::Claude, "claude"),
    (Tool::Codex, "codex"),
    (Tool::Grok, "grok"),
    (Tool::AntigravityCli, "agy"),
];

#[derive(Clone)]
struct Case {
    tool: Tool,
    realm: Realm,
    key: String,
    model: &'static str,
    dir: &'static str,
    file: &'static str,
    kind: Profile,
}
impl Case {
    fn new(tool: Tool, realm: Realm) -> Result<Self> {
        let (id, model, dir, file, kind) = match tool {
            Tool::Claude => (
                100,
                "claude-opus-5-5",
                ".claude",
                "settings.json",
                Profile::Claude,
            ),
            Tool::Codex => (
                101,
                "gpt-6.3-astra",
                ".codex",
                "config.toml",
                Profile::Codex,
            ),
            Tool::Grok => (102, "grok-4.6", ".grok", "config.toml", Profile::Grok),
            Tool::AntigravityCli => (
                103,
                "gemini-4-neon",
                ".gemini/config",
                "config.json",
                Profile::Antigravity,
            ),
            _ => return Err("只支持指定的 CLI"),
        };
        let prefix = if realm == Realm::Legacy {
            "sample-old-local-"
        } else {
            "sk-sample-xm-local-"
        };
        Ok(Self {
            tool,
            realm,
            model,
            key: format!("{prefix}{id}"),
            dir,
            file,
            kind,
        })
    }
    fn prepare(&self, root: &Path, home: &Path, origin: &str) -> Result<()> {
        if !is_local(origin) {
            return Err(FILES);
        }
        let site = self.realm;
        let user = if site == Realm::Legacy {
            "preview@example.test"
        } else {
            "preview"
        };
        let Login::Verified(session) = Client::sample(site)
            .login(user, "preview-test", true)
            .map_err(|_| FILES)?
        else {
            return Err(FILES);
        };
        let permit = session.installation().map_err(|_| FILES)?;
        let scope = Scope {
            account: permit.account(),
            generation: 1,
        };
        let line = Line::preferred(site);
        let stop = AtomicBool::new(false);
        let report = permit.link(root, Request::installed(self.tool, scope, 1), line, &stop);
        if !report.outcome.report.linked() || report.problem.is_some() {
            return Err(FILES);
        }
        let saved = ConfigStore::new(root.to_owned(), self.kind).snapshot()?;
        let target = endpoint(self.tool, site, line)?;
        let base = target.strip_suffix("/v1").unwrap_or(target);
        let main = saved.main().ok_or(FILES)?;
        if !main.contains(target)
            || !main.contains(self.model)
            || !saved.auth().unwrap_or(main).contains(&self.key)
        {
            return Err(FILES);
        }
        let private = main.replace(base, origin);
        if !private.contains(origin)
            || !isolated(&private, origin)
            || saved.auth().is_some_and(|a| !isolated(a, origin))
        {
            return Err(FILES);
        }
        let mut dir = home.to_owned();
        for component in self.dir.split('/') {
            dir.push(component);
            tools::ensure_private(&dir)?;
        }
        fresh(&dir.join(self.file), &private)?;
        if let Some(auth) = saved.auth() {
            fresh(&dir.join("auth.json"), auth)?;
        }
        Ok(())
    }
}

fn fresh(path: &Path, data: &str) -> Result<()> {
    let mut out = File::create_new(path).map_err(|_| SETUP)?;
    out.write_all(data.as_bytes())
        .and_then(|_| out.sync_all())
        .map_err(|_| SETUP)?;
    drop(out);
    let handle = tools::open_source(path)?;
    tools::same_file(path, &handle)
}
fn is_local(origin: &str) -> bool {
    origin
        .strip_prefix("http://127.0.0.1:")
        .and_then(|p| p.parse::<u16>().ok())
        .is_some_and(|port| port != 0 && origin == format!("http://127.0.0.1:{port}"))
}
fn isolated(input: &str, origin: &str) -> bool {
    for (at, _) in input.match_indices(origin) {
        if input[at + origin.len()..]
            .starts_with(|c: char| !matches!(c, '/' | '"' | '\'' | ' ' | ',' | '\n' | '\r'))
        {
            return false;
        }
    }
    let other = input.replace(origin, "").to_ascii_lowercase();
    is_local(origin)
        && !["solov.cc", "http:", "https:", "ws:", "wss:"]
            .iter()
            .any(|s| other.contains(s))
}

fn exercise(archives: &Path, case: Case) -> Result<()> {
    let temp = Trial::new(&std::env::temp_dir()).map_err(|_| SETUP)?;
    let root = temp.path();
    tools::ensure_private(&root)?;
    let home = root.join("home");
    let work = root.join("work");
    tools::ensure_private(&home)?;
    tools::ensure_private(&work)?;
    let stop = AtomicBool::new(false);
    let pkg = package(case.tool)?;
    let archive = archives.join(pkg.archive);
    let policy = || Policy {
        install_enabled: true,
        launch_enabled: false,
        eligibility: Eligibility::Unknown,
    };
    if install(&root, case.tool, Some(&archive), &stop, policy, |_| {})? != Completion::Installed {
        return Err("本地安装未完成");
    }
    let server = relay::Relay::start(case.clone())?;
    case.prepare(&root, &home, &server.origin())?;
    let launched = temp.with_verified(case.tool, |exe| process::run(exe, &home, &work, case.tool));
    let counts = server.finish();
    temp.close().map_err(|_| "清理临时目录失败")?;
    if let Err(reason) = launched {
        println!("  程序检查 · {reason}");
    }
    let counts = counts?;
    println!(
        "  {} · {} · HTTP {} · WebSocket {} · 记忆 {}",
        pkg.version, case.model, counts.http, counts.websocket, counts.background
    );
    launched
}

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let arg = args.next().ok_or("请指定已验证本地包的绝对目录")?;
    let source = Path::new(&arg);
    if !source.is_absolute() {
        return Err("仅允许本地绝对目录");
    }
    tools::check_directory(source)?;
    let filter = args.next().unwrap_or_else(|| "all".into());
    let account = args.next().unwrap_or_else(|| "both".into());
    let sites: &[Realm] = match account.to_str() {
        Some("both") => &[Realm::Xingmang, Realm::Legacy],
        Some("xm") => &[Realm::Xingmang],
        Some("legacy") => &[Realm::Legacy],
        _ => return Err("请选 xm、legacy 或 both"),
    };
    if args.next().is_some() {
        return Err("参数过多");
    }
    let mut attempted = 0;
    let mut ok = 0;
    for (tool, name) in TOOLS {
        if filter != "all" && filter != name {
            continue;
        }
        for &realm in sites {
            attempted += 1;
            println!("{tool:?} · {realm:?}");
            let result = exercise(source, Case::new(tool, realm)?);
            match result {
                Ok(()) => {
                    println!("  已核对密钥、型号和固定回答");
                    ok += 1;
                }
                Err(reason) => println!("  未通过 · {reason}"),
            }
        }
    }
    println!("passed={ok} attempted={attempted}");
    if attempted == 0 || ok != attempted {
        return Err("部分 CLI 未通过本机回环测试");
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn two_sites_generate_only_loopback_settings_for_each_tool() {
        for (tool, _) in TOOLS {
            for site in [Realm::Xingmang, Realm::Legacy] {
                let tmp = tempfile::tempdir().unwrap();
                let home = tmp.path().join("home");
                tools::ensure_private(&home).unwrap();
                Case::new(tool, site)
                    .unwrap()
                    .prepare(tmp.path(), &home, "http://127.0.0.1:54321")
                    .unwrap();
            }
        }
    }
    #[test]
    fn no_live_origin_can_be_passed_to_the_exercise() {
        let local = "http://127.0.0.1:18000";
        assert!(!isolated("http://127.0.0.1:1800099", local));
        for target in [
            "https://xm.solov.cc",
            "https://API.solov.cc",
            "http://localhost:18000",
            "http://127.0.0.1:0",
            "http://127.0.0.1:80/",
            "wss://example.invalid",
        ] {
            assert!(!isolated(target, local));
            assert!(!is_local(target));
        }
    }
}
