//! Stand-alone native CLI regression runner.
#![forbid(unsafe_code)]
use std::path::Path;
use xingmang_account_core::Realm;
use xingmang_cli_trial::{TOOLS, exercise_package};
use xingmang_storage::tools;
type Result<T> = std::result::Result<T, &'static str>;
fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let arg = args.next().ok_or("请指定已验证本地包的绝对目录")?;
    if arg == "--native-downloads" || arg == "--native-directory" {
        let path = if arg == "--native-directory" {
            Some(args.next().ok_or("请指定已核验的本地包目录")?)
        } else {
            None
        };
        if args.next().is_some() {
            return Err("多余的验收参数");
        }
        return xingmang_cli_trial::exercise_native(path.as_deref().map(Path::new));
    }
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
        if cfg!(target_os = "linux") && name == "agy" && filter == "all" {
            continue;
        }
        if filter != "all" && filter != name {
            continue;
        }
        for &realm in sites {
            attempted += 1;
            println!("{tool:?} · {realm:?}");
            let result = exercise_package(source, tool, realm);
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
