//! Explicit developer exercise on selected packages or the opt-in HTTPS path. Never reads
//! personal settings or authenticates. Leaves no installation outside its tempdir.
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use xingmang_distribution::{Completion, Stage};
use xingmang_install_core::{Eligibility, Policy, Tool};

fn exercise() -> Result<(), &'static str> {
    let directory = PathBuf::from(std::env::args_os().nth(1).ok_or("请选择本地安装包目录")?);
    let mirror = directory == std::path::Path::new("--mirror-download");
    let managed_npm = directory == std::path::Path::new("--managed-mirror")
        || directory == std::path::Path::new("--managed-official");
    let mirror = mirror || directory == std::path::Path::new("--managed-mirror");
    let network = managed_npm || mirror || directory == std::path::Path::new("--official-download");
    if !network && !directory.is_absolute() {
        return Err("请指定绝对目录或 --official-download");
    }
    let work =
        xingmang_distribution::Trial::new(&std::env::temp_dir()).map_err(|_| "无法创建试用目录")?;
    let area = work.path();
    xingmang_storage::tools::ensure_private(&area)?;
    let local = || Policy {
        install_enabled: true,
        launch_enabled: false,
        eligibility: Eligibility::Unknown,
    };
    let only = std::env::args().nth(2);
    let mut attempted = 0;
    let mut failed = false;
    for tool in [Tool::Claude, Tool::Codex, Tool::Grok, Tool::AntigravityCli] {
        if cfg!(target_os = "linux") && tool == Tool::AntigravityCli {
            continue;
        }
        if managed_npm && !matches!(tool, Tool::Claude | Tool::Codex) {
            continue;
        }
        let pkg = xingmang_distribution::package(tool)?;
        if only.as_deref().is_some_and(|entry| entry != pkg.archive) {
            continue;
        }
        attempted += 1;
        let file = directory.join(&pkg.archive);
        let cancel = AtomicBool::new(false);
        let exercise = || -> Result<(), &'static str> {
            let first = xingmang_distribution::install_with(
                &area,
                tool,
                xingmang_distribution::Setup {
                    archive: (!network).then_some(file.as_path()),
                    managed_npm,
                    order: if mirror {
                        xingmang_distribution::Order::MirrorFirst
                    } else {
                        xingmang_distribution::Order::OfficialFirst
                    },
                    ..Default::default()
                },
                &cancel,
                local,
                |stage| {
                    if !matches!(stage, Stage::Copying(_) | Stage::Downloading(_, 1..)) {
                        print!("{stage:?} ");
                    }
                },
            )?;
            if first != Completion::Installed {
                return Err("首装状态不一致");
            }
            let check = xingmang_distribution::check(&area, tool, &cancel)?;
            if check != Completion::Checked {
                return Err("复检未通过");
            }
            let again =
                xingmang_distribution::install(&area, tool, Some(&file), &cancel, local, |_| {})?;
            if again != Completion::AlreadyInstalled {
                return Err("重复安装未复用");
            }
            Ok(())
        };
        let result = exercise();
        println!("{tool:?} {} {result:?}", pkg.version);
        failed |= result.is_err();
    }
    work.close().map_err(|_| "请检查试用临时目录")?;
    if attempted == 0 {
        return Err("没有匹配的官方安装包");
    }
    if failed {
        return Err("存在未通过的工具");
    }
    Ok(())
}
fn main() -> Result<(), &'static str> {
    exercise()
}
