//! Audit migration cases and acceptance records without contacting a service.
//! Only the public inventory can resolve anchors against a source checkout.
#![forbid(unsafe_code)]

use std::{
    collections::HashMap,
    env,
    ffi::OsString,
    fs,
    path::{Component, Path, PathBuf},
    process::ExitCode,
};

const BASE: &str = "798063824c3382a7dc6574ec89616e591c3941f8";
// The fingerprint covers only the original rows. New cases belong at the end.
const TABLES: [(&str, &str, usize, u64); 6] = [
    ("accounts", "ACC", 203, 0xb897_21c3_66ac_367c),
    ("tools", "TLS", 225, 0x22ff_312c_18d1_67da),
    ("desktop", "DSK", 250, 0x5c7d_5c9e_1284_dbb0),
    ("workspace", "WRK", 206, 0xff95_d9a8_288c_1f7f),
    ("creation", "ART", 284, 0xdca2_c263_a4c0_6bfb),
    ("canvas", "CNV", 440, 0xb745_586d_b565_495b),
];
const SUPPLEMENT_MIN: usize = 515;

// Stable FNV-1a over UTF-8: trimmed first four cells joined with '|', then LF.
// This detects accidental edits, not malicious changes to the inventory.
const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
fn fingerprint(mut hash: u64, fields: [&str; 4]) -> u64 {
    for (cell, separator) in fields.into_iter().zip(*b"|||\n") {
        for byte in cell.bytes().chain([separator]) {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3);
        }
    }
    hash
}

#[derive(Debug, Default, PartialEq)]
struct Counts {
    rows: usize,
    started: usize,
    approved: usize,
}

impl Counts {
    fn pending(&self) -> usize {
        self.rows - self.approved
    }

    fn report(&self, prefix: &str) {
        println!(
            "{prefix}  共 {} 条，进行中 {}，已验收 {}",
            self.rows, self.started, self.approved
        );
    }
}

struct Sources {
    root: PathBuf,
    files: HashMap<String, String>,
}

fn symbol_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$' | '\u{200c}' | '\u{200d}')
}

impl Sources {
    fn check(&mut self, path: &str, anchor: &str) -> Result<(), String> {
        if !self.files.contains_key(path) {
            let full = self
                .root
                .join(path)
                .canonicalize()
                .map_err(|_| format!("缺少旧版文件 {path}"))?;
            if !full.starts_with(&self.root) || !full.is_file() {
                return Err(format!("引用离开指定源码目录 {path}"));
            }
            let body = fs::read_to_string(full).map_err(|_| format!("无法读取旧版源码 {path}"))?;
            self.files.insert(path.to_owned(), body);
        }
        let code = &self.files[path];
        let valid = if let Some(name) = anchor.strip_prefix('#') {
            // Avoid matching a longer identifier such as saveAs or $save.
            code.split(|c| !symbol_char(c)).any(|token| token == name)
        } else {
            anchor[1..]
                .parse::<usize>()
                .ok()
                .and_then(|n| n.checked_sub(1))
                .and_then(|n| code.lines().nth(n))
                .is_some_and(|s| !s.trim().is_empty())
        };
        if valid {
            Ok(())
        } else {
            Err(format!("旧版引用无效 {path}{anchor}"))
        }
    }
}

fn location(reference: &str) -> Option<(&str, &str)> {
    let idx = reference.rfind(['#', ':'])?;
    let (path, anchor) = reference.split_at(idx);
    if path.contains(['\\', ':', '#'])
        || path.split('/').any(|part| matches!(part, "" | "." | ".."))
        || !Path::new(path)
            .components()
            .all(|p| matches!(p, Component::Normal(_)))
    {
        return None;
    }
    let value = &anchor[1..];
    let valid = if anchor.starts_with('#') {
        value.starts_with(|c: char| c.is_alphabetic() || matches!(c, '_' | '$'))
            && value.chars().all(symbol_char)
    } else {
        value.bytes().all(|b| b.is_ascii_digit()) && value.parse::<usize>().is_ok_and(|n| n > 0)
    };
    valid.then_some((path, anchor))
}

fn receipt(folder: &Path, id: &str) -> Result<(), String> {
    let path = folder.join("evidence").join(format!("{id}.md"));
    let body = fs::read_to_string(path).map_err(|_| format!("{id} 缺少验收记录"))?;
    for key in ["用例", "实现", "验证", "平台", "结果"] {
        let prefix = format!("- {key} ");
        let mut values = body.lines().filter_map(|line| line.strip_prefix(&prefix));
        let value = values.next().unwrap_or("").trim();
        if value.is_empty()
            || values.next().is_some()
            || (key == "用例" && value != id)
            || (key == "结果" && value != "通过")
        {
            return Err(format!("{id} 验收记录中的「{key}」无效"));
        }
    }
    Ok(())
}

fn check(
    text: &str,
    prefix: &str,
    minimum: usize,
    baseline: Option<u64>,
    folder: &Path,
    mut sources: Option<&mut Sources>,
) -> Result<Counts, String> {
    let mut count = Counts::default();
    let mut hash = OFFSET;
    for line in text.lines().map(str::trim).filter(|l| l.starts_with('|')) {
        // Local cells, including the supplied ID, must never reach diagnostics.
        let expected = format!("{prefix}-{:03}", count.rows + 1);
        let row = line
            .strip_prefix('|')
            .and_then(|l| l.strip_suffix('|'))
            .ok_or_else(|| format!("{expected} 缺少表格分隔符"))?;
        let cols: Vec<_> = row.split('|').map(str::trim).collect();
        let &[id, title, reference, scenario, state] = cols.as_slice() else {
            return Err(format!("{expected} 需要五列"));
        };
        if matches!(
            cols.as_slice(),
            ["编号", "功能", "旧版依据", "验收场景", "状态"]
                | ["编号", "功能", "旧版引用", "具体场景", "进度"]
        ) || cols
            .iter()
            .all(|s| s.len() >= 3 && s.bytes().all(|b| b == b'-'))
        {
            continue;
        }
        if id != expected {
            return Err(format!("需要 {expected}"));
        }
        if title.is_empty() || scenario.is_empty() {
            return Err(format!("{id} 缺少功能或验收场景"));
        }
        let (path, anchor) = location(reference).ok_or_else(|| format!("{id} 旧版引用格式无效"))?;
        if let Some(src) = sources.as_mut() {
            src.check(path, anchor).map_err(|e| format!("{id} {e}"))?;
        }
        match state {
            "待迁移" => {}
            "部分实现" | "待实机" => count.started += 1,
            "已验收" => {
                receipt(folder, id)?;
                count.approved += 1;
            }
            _ => return Err(format!("{id} 状态无效")),
        }
        if baseline.is_some() && count.rows < minimum {
            hash = fingerprint(hash, [id, title, reference, scenario]);
        }
        count.rows += 1;
    }
    if count.rows < minimum {
        return Err(format!(
            "{prefix} 基线至少 {minimum} 条，只读到 {} 条",
            count.rows
        ));
    }
    if baseline.is_some_and(|expected| hash != expected) {
        return Err(format!(
            "{prefix} 前 {minimum} 条的功能、旧版引用、验收场景或顺序已改变"
        ));
    }
    Ok(count)
}

#[derive(Default)]
struct Options {
    source: Option<Sources>,
    supplement: Option<PathBuf>,
    require_complete: bool,
}

fn options(mut args: impl Iterator<Item = OsString>) -> Option<Options> {
    let mut opts = Options::default();
    while let Some(arg) = args.next() {
        if arg == "--require-complete" && !opts.require_complete {
            opts.require_complete = true;
            continue;
        }
        let path = args
            .next()
            .filter(|p| !p.is_empty() && !p.as_encoded_bytes().starts_with(b"--"))?;
        if arg == "--source" && opts.source.is_none() {
            let root = Path::new(&path)
                .canonicalize()
                .ok()
                .filter(|p| p.is_dir())?;
            opts.source = Some(Sources {
                root,
                files: HashMap::new(),
            });
        } else if arg == "--supplement" && opts.supplement.is_none() {
            opts.supplement = Some(path.into());
        } else {
            return None;
        }
    }
    Some(opts)
}

fn supplement(folder: &Path) -> Result<Counts, String> {
    let text = fs::read_to_string(folder.join("standalone.md")).map_err(|_| "无法读取 STD 附表")?;
    check(&text, "STD", SUPPLEMENT_MIN, None, folder, None)
}

fn require_complete(public_pending: usize, local: Option<&Counts>) -> Result<(), String> {
    let Some(local) = local else {
        return Err("完整验收需要通过 --supplement 提供 STD 附表，不能切换默认客户端。".into());
    };
    if public_pending != 0 || local.pending() != 0 {
        return Err("功能验收尚未完成，不能切换默认客户端。".into());
    }
    Ok(())
}

fn audit(folder: &Path, mut opts: Options) -> Result<(), String> {
    let mut total = 0;
    let mut pending = 0;
    println!("旧版行为基线 {BASE}");
    for (file, prefix, minimum, hash) in TABLES {
        let text = fs::read_to_string(folder.join(format!("{file}.md")))
            .map_err(|_| format!("缺少 {file}.md"))?;
        let result = check(
            &text,
            prefix,
            minimum,
            Some(hash),
            folder,
            opts.source.as_mut(),
        )?;
        total += result.rows;
        pending += result.pending();
        result.report(prefix);
    }
    if let Some(source) = opts.source {
        println!("已核对 {} 份旧版源文件中的引用。", source.files.len());
    }
    println!("公开表共 {total} 条，尚有 {pending} 条未验收。");
    let local = opts.supplement.as_deref().map(supplement).transpose()?;
    if let Some(local) = &local {
        local.report("STD");
        println!(
            "共 {} 条，尚有 {} 条未验收。",
            total + local.rows,
            pending + local.pending()
        );
    }
    if opts.require_complete {
        require_complete(pending, local.as_ref())?;
    }
    Ok(())
}

fn main() -> ExitCode {
    let Some(opts) = options(env::args_os().skip(1)) else {
        eprintln!(
            "用法：xingmang-parity [--source <旧版源码目录>] [--supplement <本机目录>] [--require-complete]"
        );
        return ExitCode::from(2);
    };
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/parity");
    match audit(&folder, opts) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests;
