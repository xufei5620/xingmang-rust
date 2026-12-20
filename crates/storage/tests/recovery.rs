//! Separate OS processes, with no shared Rust handles or application data.
use std::{
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    process::{Command, Stdio},
};
use xingmang_storage::drafts::Drafts;

const CHILD: &str = "XINGMANG_TEST_DRAFT_OWNER";
const NOTE: &[u8] = b"latest confirmed revision";

#[test]
fn held_until_process_exit() {
    if std::env::var_os(CHILD).is_none() {
        return;
    }
    let dir = tempfile::tempdir_in(std::env::current_dir().unwrap())
        .unwrap()
        .keep();
    let drafts = Drafts::new(dir.clone());
    let first = drafts.protect(None, b"old").unwrap();
    let last = drafts.protect(Some(&first), NOTE).unwrap();
    println!("OWNER_READY {}", dir.file_name().unwrap().to_str().unwrap());
    std::io::stdout().flush().unwrap();
    let mut input = [0];
    std::io::stdin().read_exact(&mut input).unwrap();
    assert_eq!(input[0], 1);
    // Simulate exit without releasing the owner in the application.
    std::mem::forget(last);
}

#[test]
fn other_process_can_recover_only_after_writer_exits() {
    let base = tempfile::tempdir().unwrap();
    let mut owner = Command::new(std::env::current_exe().unwrap())
        .current_dir(base.path())
        .env(CHILD, "1")
        .args(["--exact", "held_until_process_exit", "--nocapture"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut output = BufReader::new(owner.stdout.take().unwrap());
    let mut line = String::new();
    let name = loop {
        line.clear();
        assert_ne!(
            output.read_line(&mut line).unwrap(),
            0,
            "fixture failed to start"
        );
        if let Some((_, name)) = line.trim().split_once("OWNER_READY ") {
            break name.to_owned();
        }
    };
    let component = Path::new(&name);
    assert_eq!(component.file_name(), Some(component.as_os_str()));
    let observer = Drafts::new(base.path().join(component));
    let before = observer.list();
    owner.stdin.take().unwrap().write_all(&[1]).unwrap();
    assert!(owner.wait().unwrap().success());
    assert!(before.unwrap().is_empty(), "a second process saw live work");
    let recovered = observer.list().unwrap();
    assert_eq!(recovered.len(), 1);
    assert_eq!(observer.read(&recovered[0]).unwrap(), NOTE);
    observer.discard(&recovered[0]).unwrap();
    assert!(observer.list().unwrap().is_empty());
}
