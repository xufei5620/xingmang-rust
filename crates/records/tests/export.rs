use serde_json::json;
use xingmang_records::{
    ExportError, MAX_EXPORT_BYTES, MAX_INPUT_BYTES, ParseError, dedup_sort, demo, demo_markdown,
    export_markdown, parse,
};

fn user(content: &str) -> String {
    json!({"type":"user","message":{"role":"user","content":content}}).to_string()
}

#[test]
fn export_recovers_long_messages_and_all_messages_after_the_preview() {
    let long = format!("{}长段落结尾", "春".repeat(10_000));
    let bytes = format!(
        "{}{}\n",
        format!("{}\n", user(&long)).repeat(5),
        user("末页")
    )
    .into_bytes();
    let preview = parse(&bytes).unwrap();
    assert!(preview.truncated);
    assert!(
        preview
            .messages
            .iter()
            .all(|m| !m.text.contains("长段落结尾"))
    );
    let exported = export_markdown(&bytes, &preview).unwrap();
    assert!(!exported.incomplete);
    assert_eq!(exported.count, 6);
    assert_eq!(exported.text.matches("长段落结尾").count(), 5);
    assert!(exported.text.contains("末页"));

    let mut chat = format!("{}\n", user("一页")).repeat(260);
    chat.push_str(r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"thinking","text":"omit"},{"type":"text","text":"最后一句"}]}}"#);
    let preview = parse(chat.as_bytes()).unwrap();
    assert_eq!(preview.messages.len(), 250);
    let exported = export_markdown(chat.as_bytes(), &preview).unwrap();
    assert_eq!(exported.count, 261);
    assert!(exported.text.contains("最后一句"));
    assert!(!exported.text.contains("omit"));
    assert!(!exported.incomplete);
}

#[test]
fn exact_source_identity_is_distinct_from_session_deduplication() {
    let old = br#"{"type":"user","sessionId":"sample","timestamp":10,"message":{"role":"user","content":"same"}}"#;
    let new = br#"{"type":"user","sessionId":"sample","timestamp":20,"message":{"role":"user","content":"same"}}"#;
    let mut records = vec![parse(old).unwrap(), parse(new).unwrap()];
    assert_ne!(records[0].source_id(), records[1].source_id());
    dedup_sort(&mut records);
    assert_eq!(records.len(), 1);
    let preview = &records[0];
    assert!(preview.matches_source(new));
    assert!(!preview.matches_source(old));
    assert_eq!(
        export_markdown(old, preview).unwrap_err(),
        ExportError::SourceChanged
    );
    let mut changed = new.to_vec();
    changed.push(b'\n');
    let error = export_markdown(&changed, preview).unwrap_err();
    assert_eq!(error, ExportError::SourceChanged);
    assert!(error.to_string().contains("重新选择"));
    assert!(export_markdown(new, preview).is_ok());
}

#[test]
fn export_is_derived_from_the_reread_bytes_and_excludes_non_message_data() {
    let source = r#"
        {"type":"session_meta","payload":{"id":"omit-id","cwd":"omit-root/omit-folder","environment":"omit-env"}}
        {"type":"response_item","payload":{"type":"message","role":"system","content":"omit-system"}}
        {"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"海边的草地"},{"type":"input_image","image_url":"data:image/png;base64,omit-image"}]}}
        {"type":"response_item","payload":{"type":"function_call_output","output":"omit-call"}}
        {"type":"response_item","payload":{"type":"message","role":"assistant","content":"海边的白帆"}}
    "#;
    let mut preview = parse(source.as_bytes()).unwrap();
    preview.title = "omit-title".into();
    preview.messages[0].text = "omit-edit".into();
    let exported = export_markdown(source.as_bytes(), &preview).unwrap();
    assert_eq!(exported.count, 2);
    assert!(!exported.incomplete);
    assert!(exported.text.contains("海边的草地"));
    assert!(exported.text.contains("海边的白帆"));
    assert!(!exported.text.contains("omit"));
    assert!(!format!("{exported:?}").contains("海边"));
}

#[test]
fn damaged_rows_and_an_interrupted_last_line_are_marked_in_the_document() {
    let chat = format!("{}\nbroken\n{}\n{{", user("甲"), user("乙"));
    let preview = parse(chat.as_bytes()).unwrap();
    let exported = export_markdown(chat.as_bytes(), &preview).unwrap();
    assert!(exported.incomplete);
    assert_eq!(exported.count, 2);
    assert!(exported.text.contains("**记录不完整**"));
    assert!(!exported.text.contains("broken"));
}

#[test]
fn every_untrusted_line_is_literal_even_after_line_break_normalization() {
    let body = [
        "![封面](covers/book.png)\r\n",
        "<img src='cover.png'>\r",
        "[索引](notes.md)\n",
        "~~~html\n",
        "<div>示意</div>\n",
        "~~~\u{2028}",
        "## 自写标题\u{2029}",
        "<!-- 说明 -->\u{85}",
        ":::note\n\n",
        "---\n",
        "分隔行",
    ]
    .concat();
    let fences = "\u{60}\u{60}\u{60}";
    let chat = user(&format!("{fences}\n{body}\n{fences}"));
    let preview = parse(chat.as_bytes()).unwrap();
    let exported = export_markdown(chat.as_bytes(), &preview).unwrap();
    let (_, payload) = exported.text.split_once("## 您\n\n").unwrap();
    assert!(!payload.contains(['\r', '\u{85}', '\u{2028}', '\u{2029}']));
    assert!(
        payload
            .trim_end_matches('\n')
            .lines()
            .all(|s| s.starts_with("    "))
    );
    assert!(payload.contains("    <img src='cover.png'>"));
    assert!(payload.contains("    ![封面](covers/book.png)"));
    assert_eq!(payload.matches(&format!("    {fences}")).count(), 2);
}

#[test]
fn demo_export_only_accepts_the_builtin_examples() {
    let records = demo();
    for record in &records {
        let exported = demo_markdown(record).unwrap();
        assert_eq!(exported.count, record.messages.len());
        assert!(exported.text.contains(record.tool.label()));
        assert!(!exported.incomplete);
    }
    let copied_title = user(&records[0].title);
    let mut unrelated = parse(copied_title.as_bytes()).unwrap();
    unrelated.tool = records[0].tool;
    unrelated.messages = records[0].messages.clone();
    assert_eq!(
        demo_markdown(&unrelated).unwrap_err(),
        ExportError::UnknownDemo
    );
}

#[test]
fn rejects_oversized_source_or_expanded_markdown_without_partial_success() {
    let preview = parse(user("短句").as_bytes()).unwrap();
    let oversized = vec![b' '; MAX_INPUT_BYTES + 1];
    assert_eq!(
        export_markdown(&oversized, &preview).unwrap_err(),
        ExportError::Read(ParseError::TooLarge)
    );
    // Each escaped newline is two input bytes but needs a newline and four
    // spaces in the indented output. Leave visible text at both ends.
    let input = user(&format!("甲{}乙", "\n".repeat(MAX_EXPORT_BYTES / 5 + 1)));
    assert!(input.len() <= MAX_INPUT_BYTES);
    let preview = parse(input.as_bytes()).unwrap();
    assert_eq!(
        export_markdown(input.as_bytes(), &preview).unwrap_err(),
        ExportError::OutputTooLarge
    );
}
