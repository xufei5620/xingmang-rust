use super::*;
use std::path::Path;

enum Origin {
    Demo,
    File(PathBuf),
}
fn export_to(record: &Record, origin: Origin, mut output: PathBuf) -> Result<String, String> {
    if output.extension().is_none() {
        output.set_extension("md");
    }
    let result = match origin {
        Origin::Demo => records::demo_markdown(record),
        Origin::File(path) => {
            let bytes = xingmang_storage::read_limited(&path, records::MAX_INPUT_BYTES)
                .map_err(|_| "未能重新读取原备份，请重新选择。".to_string())?;
            records::export_markdown(&bytes, record)
        }
    }
    .map_err(|e| e.to_string())?;
    xingmang_storage::create_markdown(&output, &result.text).map_err(|e| e.to_string())?;
    let name = output
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("Markdown 文件");
    let incomplete = if result.incomplete {
        " 原备份有缺失，文件内已标明。"
    } else {
        ""
    };
    Ok(format!(
        "已保存 {} 条消息到 {name}。{incomplete}",
        result.count
    ))
}
fn folder() -> PathBuf {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .filter(|p| Path::is_absolute(p))
        .unwrap_or_default()
}

impl Desk {
    pub(super) fn export_record(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let h = &mut self.history;
        if h.busy {
            return;
        }
        let Some(record) = h.open.and_then(|i| h.items.get(i)).cloned() else {
            return;
        };
        let id = record.source_id();
        let origin = if h.example {
            Origin::Demo
        } else if let Some(p) = h.sources.get(&id) {
            Origin::File(p.clone())
        } else {
            h.receipt = Some((id, "未找到原备份，请重新选择。".into()));
            cx.notify();
            return;
        };
        let suggested = format!("{} 对话.md", record.tool.label());
        let picker = cx.prompt_for_new_path(&folder(), Some(&suggested));
        h.busy = true;
        h.writing = true;
        h.receipt = None;
        cx.spawn_in(w, async move |this, cx| {
            let outcome = match picker.await {
                Ok(Ok(None)) => None,
                Ok(Ok(Some(path))) => {
                    if this.upgrade().is_none() {
                        return;
                    }
                    let saved = cx
                        .background_executor()
                        .spawn(async move { export_to(&record, origin, path) })
                        .await;
                    Some(saved.unwrap_or_else(|reason| format!("导出未完成。{reason}")))
                }
                _ => Some("未能打开保存窗口，请重试。".into()),
            };
            let _ = this.update_in(cx, |s, _, c| {
                s.history.busy = false;
                s.history.writing = false;
                if s.notice == Some("导出完成后再关闭工作台") {
                    s.notice = None
                }
                s.history.receipt = outcome.map(|msg| (id, msg));
                c.notify()
            });
        })
        .detach();
        cx.notify()
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_FILES, Origin, export_to, read_files, records};
    use std::fs;
    use std::path::PathBuf;
    use tempfile::tempdir;
    const SOURCE: &str = r#"{"type":"session_meta","timestamp":"2026-04-16T08:30:00Z","payload":{"cwd":"竹林"}}
{"type":"response_item","payload":{"type":"message","role":"user","content":"画面可以更亮吗"}}
{"type":"response_item","payload":{"type":"message","role":"assistant","content":"可以加一盏灯。"}}"#;

    #[test]
    fn import_retains_only_approved_sources_and_export_rejects_changes() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("小径.jsonl");
        fs::write(&file, SOURCE).unwrap();
        let loaded = read_files(vec![
            file.clone(),
            file.clone(),
            dir.path().join("缺失.json"),
            dir.path().join("错的格式.md"),
        ]);
        assert_eq!(
            (loaded.items.len(), loaded.skipped, loaded.sources.len()),
            (1, 2, 1)
        );
        let record = &loaded.items[0];
        assert_eq!(loaded.sources.get(&record.source_id()), Some(&file));
        let out = dir.path().join("导出");
        let saved = export_to(record, Origin::File(file.clone()), out.clone()).unwrap();
        assert!(saved.contains("2 条消息"));
        let contents = fs::read_to_string(out.with_extension("md")).unwrap();
        assert!(contents.contains("画面可以更亮吗") && contents.contains("可以加一盏灯"));
        assert!(export_to(record, Origin::File(file.clone()), out.clone()).is_err());
        fs::write(&file, SOURCE.replace("亮", "暗")).unwrap();
        let other = dir.path().join("停止.md");
        assert!(export_to(record, Origin::File(file), other.clone()).is_err());
        assert!(!other.exists());
        assert_eq!(
            fs::read_to_string(out.with_extension("md")).unwrap(),
            contents
        );
    }
    #[test]
    fn demo_export_needs_no_real_input_and_preserves_existing_files() {
        let dir = tempdir().unwrap();
        let out = dir.path().join("示例.md");
        let samples = records::demo();
        export_to(&samples[0], Origin::Demo, out.clone()).unwrap();
        let bytes = fs::read(&out).unwrap();
        assert!(export_to(&samples[1], Origin::Demo, out.clone()).is_err());
        assert_eq!(fs::read(&out).unwrap(), bytes);
    }
    #[test]
    fn oversized_batches_stop_before_opening_the_first_path() {
        let result = read_files(vec![PathBuf::from("none.jsonl"); MAX_FILES + 1]);
        assert!(result.items.is_empty() && result.sources.is_empty());
        assert_eq!(result.skipped, MAX_FILES + 1);
        assert!(result.first_issue.unwrap().contains("128"));
    }
}
