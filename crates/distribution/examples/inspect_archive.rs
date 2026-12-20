//! Local-only provenance check. No package is run or retained.
use std::path::PathBuf;
use xingmang_tool_planner::Tool;
fn main() {
    let root = PathBuf::from(std::env::args_os().nth(1).expect("local package directory"));
    let scratch = tempfile::tempdir().unwrap();
    let mut bad = false;
    for tool in [Tool::Claude, Tool::Codex, Tool::Grok, Tool::AntigravityCli] {
        let path = root.join(xingmang_distribution::package(tool).unwrap().archive);
        match xingmang_distribution::inspect_archive(scratch.path(), &path, tool) {
            Ok((hash, signature)) => {
                println!("{tool:?} tree={hash} signature={signature:?}");
                bad |= signature.is_err();
            }
            Err(e) => {
                println!("{tool:?} {e}");
                bad = true;
            }
        }
    }
    if bad {
        std::process::exit(1);
    }
}
