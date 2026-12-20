use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

const ONE: &str = "| A-001 | 试验 | src/a.rs:8 | 保存后内容相同 | 待迁移 |";
const TWO: &str = "| A-002 | 打开 | src/a.rs#open | 打开后显示内容 | 待实机 |";
const HEADER: &str =
    "| 编号 | 功能 | 旧版引用 | 具体场景 | 进度 |\n| --- | --- | --- | --- | --- |";

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = env::temp_dir().join(format!(
            "parity-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn inventory_is_contiguous_and_has_receipts() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/parity");
    audit(&folder, Options::default()).unwrap();
}

#[test]
fn omissions_duplicates_and_nonlocal_anchors_fail() {
    let validate = |s: &str| check(s, "A", 1, None, Path::new("."), None);
    assert!(validate(ONE).is_ok());
    assert!(validate(&ONE.replace(":8", "#save")).is_ok());
    for text in [
        String::new(),
        format!("{ONE}\n{ONE}"),
        ONE.replace("A-001", "A-002"),
        ONE.replace("待迁移", "已验收"),
        ONE.replace("试验", ""),
        ONE.replace("待迁移", "完成"),
    ] {
        assert!(validate(&text).is_err(), "{text}");
    }
    for bad in [
        "src/a.rs",
        "src/a.rs:0",
        "src/a.rs:+2",
        "src/a.rs:",
        "src/a.rs#",
        "src/a.rs#save()",
        "src/a.rs#save file",
        "src/a.rs#6",
        "../a:1",
        "/a:1",
        "src/../a:1",
        "src/./a:1",
        "src//a:1",
        "C:/a:1",
        "src\\a:1",
    ] {
        assert!(location(bad).is_none(), "{bad}");
    }
    assert!(check(ONE, "A", 2, None, Path::new("."), None).is_err());
}

#[test]
fn fingerprints_bind_cases_to_original_ids_but_allow_progress_and_appends() {
    let first = fingerprint(OFFSET, ["A-001", "试验", "src/a.rs:8", "保存后内容相同"]);
    let both = fingerprint(first, ["A-002", "打开", "src/a.rs#open", "打开后显示内容"]);
    let validate = |s: &str| check(s, "A", 2, Some(both), Path::new("."), None);
    let original = format!("{ONE}\r\n{TWO}");
    assert!(validate(&original).is_ok());
    let edited = original
        .replace("待迁移", "部分实现")
        .replace(" 试验 ", "\t试验   ");
    let appended = ONE.replace("A-001", "A-003").replace("试验", "新增");
    let result = validate(&format!("{edited}\n{appended}")).unwrap();
    assert_eq!((result.rows, result.started, result.approved), (3, 2, 0));
    for changed in [
        original.replace("试验", "试用"),
        original.replace(":8", ":9"),
        original.replace("保存后内容相同", "保存后内容变化"),
        format!(
            "{}\n{}",
            TWO.replace("A-002", "A-001"),
            ONE.replace("A-001", "A-002")
        ),
    ] {
        assert!(validate(&changed).unwrap_err().contains("已改变"));
    }
}

#[test]
fn source_anchor_must_be_a_whole_identifier_or_a_nonempty_line() {
    let mut src = Sources {
        root: PathBuf::new(),
        files: HashMap::from([(
            "a.ts".to_string(),
            "const saveAs = autosave + $save + save_ + save2 + 文save;\n\nfunction open() {}"
                .to_string(),
        )]),
    };
    for good in ["#open", "#saveAs", "#$save", ":1", ":3"] {
        src.check("a.ts", good).unwrap();
    }
    for bad in ["#save", "#auto", "#Open", ":2", ":4"] {
        assert!(src.check("a.ts", bad).is_err());
    }
}

#[test]
fn local_diagnostics_never_echo_inputs() {
    let fixture = Fixture::new();
    let validate = |s: &str| check(s, "STD", 1, None, &fixture.0, None).unwrap_err();
    let row = "| STD-001 | SENTINEL | SENTINEL:8 | SENTINEL | 待迁移 |";
    for text in [
        row.replace("STD-001", "SENTINEL"),
        row.replace(":8", ":0"),
        row.replace("待迁移", "SENTINEL"),
        row.replace("待迁移", "已验收"),
        row.replace("待迁移 |", "待迁移"),
        row.replace(":8", ":8 | SENTINEL"),
    ] {
        let message = validate(&text);
        assert!(message.contains("STD-001"));
        assert!(!message.contains("SENTINEL"));
    }
    assert_eq!(supplement(&fixture.0).unwrap_err(), "无法读取 STD 附表");
}

#[test]
fn local_minimum_and_numbering_extend_past_three_digits_without_source_lookup() {
    let fixture = Fixture::new();
    let path = fixture.0.join("standalone.md");
    let rows = |n: usize| {
        let mut text = HEADER.to_owned();
        for i in 1..=n {
            text.push_str(&format!(
                "\n| STD-{i:03} | 试验 | missing.rs:1 | 保存 | 待迁移 |"
            ));
        }
        text
    };
    fs::write(&path, rows(SUPPLEMENT_MIN - 1)).unwrap();
    assert!(supplement(&fixture.0).is_err());
    fs::write(&path, rows(SUPPLEMENT_MIN)).unwrap();
    assert_eq!(supplement(&fixture.0).unwrap().pending(), SUPPLEMENT_MIN);
    let extended = rows(1000);
    fs::write(&path, &extended).unwrap();
    assert_eq!(supplement(&fixture.0).unwrap().rows, 1000);
    fs::write(&path, extended.replace("STD-1000", "STD-999")).unwrap();
    assert_eq!(supplement(&fixture.0).unwrap_err(), "需要 STD-1000");
}

#[test]
fn approved_rows_require_local_matching_and_unambiguous_evidence() {
    let fixture = Fixture::new();
    let row = "| STD-001 | 试验 | missing.rs#save | 保存 | 已验收 |";
    let validate = || check(row, "STD", 1, None, &fixture.0, None);
    assert!(validate().is_err());
    let evidence = fixture.0.join("evidence");
    fs::create_dir(&evidence).unwrap();
    let path = evidence.join("STD-001.md");
    let record = "- 用例 STD-001\n- 实现 fixture.rs\n- 验证 cargo test\n- 平台 Linux\n- 结果 通过";
    for invalid in [
        record.replace("STD-001", "STD-002"),
        record.replace("fixture.rs", ""),
        record.replace("- 验证 cargo test", ""),
        record.replace("Linux", "  "),
        record.replace("通过", "失败"),
        format!("{record}\n- 结果 失败"),
    ] {
        fs::write(&path, invalid).unwrap();
        assert!(validate().is_err());
    }
    fs::write(&path, record).unwrap();
    assert_eq!(validate().unwrap().approved, 1);
}

#[test]
fn strict_mode_requires_both_inventories_to_be_complete() {
    let complete = Counts {
        rows: 1,
        approved: 1,
        started: 0,
    };
    let pending = Counts {
        rows: 1,
        approved: 0,
        started: 1,
    };
    assert!(
        require_complete(0, None)
            .unwrap_err()
            .contains("--supplement")
    );
    assert!(require_complete(1, None).is_err());
    assert!(require_complete(1, Some(&complete)).is_err());
    assert!(require_complete(0, Some(&pending)).is_err());
    assert!(require_complete(0, Some(&complete)).is_ok());
}

#[test]
fn switches_accept_both_paths_and_reject_missing_or_repeated_arguments() {
    let parse = |args: &[&str]| options(args.iter().map(OsString::from));
    let opts = parse(&[
        "--supplement",
        "folder",
        "--require-complete",
        "--source",
        ".",
    ])
    .unwrap();
    assert!(opts.source.is_some());
    assert_eq!(opts.supplement, Some("folder".into()));
    assert!(opts.require_complete);
    for args in [
        &["--source"][..],
        &["--supplement"],
        &["--supplement", "--require-complete"],
        &["--unknown", "folder"],
        &["--supplement", "one", "--supplement", "two"],
        &["--source", ".", "--source", "."],
    ] {
        assert!(parse(args).is_none());
    }
}
