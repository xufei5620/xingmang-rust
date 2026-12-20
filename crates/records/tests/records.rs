use serde_json::json;
use xingmang_records::{
    BODY_SEARCH_LIMIT, MAX_INPUT_BYTES, MAX_PREVIEW_BYTES, PAGE_SIZE, ParseError, Record, Role,
    Tool, dedup_sort, demo, page, parse,
};

fn read(source: &str) -> Record {
    parse(source.as_bytes()).unwrap()
}

fn codex_user(body: &str) -> Record {
    read(
        &json!({
            "type": "response_item",
            "payload": {"type": "message", "role": "user", "content": [
                {"type": "input_text", "text": body}
            ]}
        })
        .to_string(),
    )
}

#[test]
fn codex_uses_canonical_messages_and_normalizes_timestamps() {
    let record = read(
        r#"
        {"type":"session_meta","payload":{"id":"sample","cwd":"garden\\fern\\","timestamp":"2026-03-04T00:00:00+08:00","environment":"omit"}}
        {"type":"turn_context","payload":{"model":"codex-example"}}
        {"type":"response_item","payload":{"type":"message","role":"developer","content":"omit"}}
        {"type":"event_msg","payload":{"type":"user_message","message":"种植清单"}}
        {"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"<environment_context>omit</environment_context>"},{"type":"input_text","text":"种植清单"},{"type":"input_image","image_url":"data:image/png;base64,omit"}]}}
        {"type":"response_item","payload":{"type":"reasoning","content":[{"type":"output_text","text":"omit"}]}}
        {"type":"response_item","payload":{"type":"function_call_output","output":"omit"}}
        {"type":"response_item","payload":{"type":"message","role":"assistant","phase":"analysis","content":"omit"}}
        {"type":"response_item","timestamp":"2026-03-03T16:01:00.120Z","payload":{"type":"message","role":"assistant","phase":"final_answer","content":[{"type":"output_text","text":"薄荷"},{"type":"output_text","text":"迷迭香"}]}}
        {"type":"event_msg","payload":{"type":"agent_message","message":"薄荷\n迷迭香"}}
    "#,
    );
    assert_eq!(record.tool, Tool::Codex);
    assert_eq!(record.title, "种植清单");
    assert_eq!(record.model.as_deref(), Some("codex-example"));
    assert_eq!(record.project.as_deref(), Some("fern"));
    assert_eq!(
        record.started_at.as_deref(),
        Some("2026-03-03 16:00:00 UTC")
    );
    assert_eq!(
        record.updated_at.as_deref(),
        Some("2026-03-03 16:01:00 UTC")
    );
    assert_eq!(record.messages.len(), 2);
    assert_eq!(record.messages[0].role, Role::User);
    assert_eq!(record.messages[1].role, Role::Assistant);
    assert_eq!(record.messages[1].text, "薄荷\n迷迭香");
    assert!(!record.truncated);
    assert!(!format!("{record:?}").contains("种植清单"));
    assert_eq!(page(&[record], None, "omit", true, 0).total, 0);
}

#[test]
fn codex_displays_requests_or_attachment_names_without_context_paths() {
    for heading in ["## My request:", "## My request for Codex:"] {
        let message = format!(
            "# Files mentioned by the user: ## leaf.md: notes/leaf.md {heading} 校对这段文字"
        );
        let record = codex_user(&message);
        assert_eq!(record.title, "校对这段文字");
        assert_eq!(record.messages[0].text, record.title);
    }
    let record = codex_user(
        "# Files mentioned by the user:\n## a.jpg: pictures/a.jpg\n## b.md: drafts/b.md\n## My request:\n",
    );
    assert_eq!(record.title, "a.jpg、b.md");
    assert_eq!(record.messages[0].text, record.title);
    let record = codex_user(
        "# Context from my IDE setup:\n## Active file: draft.txt\n## My request for Codex:\n请讲讲\n这一段",
    );
    assert_eq!(record.title, "请讲讲 这一段");
    assert_eq!(record.messages[0].text, "请讲讲\n这一段");
}

#[test]
fn claude_skips_sidechains_tools_reasoning_and_replayed_rows() {
    let record = read(
        r#"
        {"type":"user","isSidechain":true,"message":{"role":"user","content":"omit"}}
        {"type":"user","agentId":"sample","message":{"role":"user","content":"omit"}}
        {"type":"user","isMeta":true,"message":{"role":"user","content":"omit"}}
        {"type":"user","message":{"role":"user","content":"<system-reminder>omit</system-reminder>"}}
        {"type":"user","message":{"role":"user","content":[{"type":"tool_result","text":"omit","content":"omit"}]}}
        {"type":"user","cwd":"garden/notes/","uuid":"first","message":{"role":"user","content":"今天的风"}}
        {"type":"user","uuid":"first","message":{"role":"user","content":"今天的风"}}
        malformed
        {"type":"assistant","message":{"role":"assistant","model":"claude-example","content":[{"type":"thinking","text":"omit"},{"type":"tool_use","text":"omit"},{"type":"image","source":{"data":"omit"}},{"type":"text","text":"微风"}]}}
        {"type":"assistant","message":{"role":"system","content":"omit"}}
        {"type":"user","uuid":"second","message":{"role":"user","content":"今天的风"}}
        {"type":"ai-title","aiTitle":"风的记录"}
        {"type":"custom-title","customTitle":"风与植物"}
        {"type":"ai-title","aiTitle":"植物日记"}
    "#,
    );
    assert_eq!(record.tool, Tool::Claude);
    assert_eq!(record.project.as_deref(), Some("notes"));
    assert_eq!(record.model.as_deref(), Some("claude-example"));
    assert_eq!(record.title, "风与植物");
    assert_eq!(record.messages.len(), 3);
    assert_eq!(record.messages[0].text, record.messages[2].text);
    assert_eq!(record.messages[1].text, "微风");
    assert!(record.truncated);
    assert_eq!(page(&[record], None, "omit", true, 0).total, 0);
}

#[test]
fn grok_supports_jsonl_without_summary_and_arrays_with_metadata() {
    let chat = read(
        "\u{feff}{\"type\":\"user\",\"content\":\"山路\"}\r\n{\"type\":\"assistant\",\"content\":\"散步\"}",
    );
    assert_eq!(chat.tool, Tool::Grok);
    assert_eq!(chat.title, "山路");
    assert!(chat.model.is_none() && chat.project.is_none() && chat.updated_at.is_none());
    let record = read(
        r#"[
        {"info":{"id":"sample","cwd":"sample/woods"},"current_model_id":"grok-example","generated_title":"森林","created_at":1704067200,"last_active_at":1704067260000},
        {"role":"user","content":[{"type":"input_text","text":"散步"}]},
        {"type":"system","content":"omit"},
        {"type":"reasoning","summary":[{"type":"summary_text","text":"omit"}]},
        {"role":"assistant","content":[{"type":"output_text","text":"树荫"}]}
    ]"#,
    );
    assert_eq!(record.tool, Tool::Grok);
    assert_eq!(record.title, "森林");
    assert_eq!(record.project.as_deref(), Some("woods"));
    assert_eq!(
        record.started_at.as_deref(),
        Some("2024-01-01 00:00:00 UTC")
    );
    assert_eq!(
        record.updated_at.as_deref(),
        Some("2024-01-01 00:01:00 UTC")
    );
    assert_eq!(record.messages.len(), 2);
}

#[test]
fn rejects_ambiguous_retired_mixed_and_empty_sources_without_echoing_input() {
    for source in [
        r#"{"role":"user","content":"omit"}"#,
        r#"{"type":"user","content":"omit"}"#,
        r#"{"messages":[{"type":"user","content":"omit"},{"type":"gemini","content":"omit"}]}"#,
        r#"[{"type":"user","content":"omit"},{"type":"gemini","content":"omit"}]"#,
        r#"[{"type":"session_meta","payload":{"id":"example"}},{"type":"user","message":{"role":"user","content":"omit"}}]"#,
        r#"{"type":"user","isSidechain":true,"message":{"role":"user","content":"omit"}}"#,
        r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"image","text":"omit"}]}}"#,
        r#"{"type":"assistant","message":{"role":"assistant","content":"data:image/jpeg;base64,omit"}}"#,
        r#"[{"type":"user","message":{"role":"user","content":"omit"}}] trailing"#,
    ] {
        let err = parse(source.as_bytes()).unwrap_err();
        assert!(!err.to_string().contains("omit"));
    }
    let summary =
        br#"{"info":{"id":"demo"},"current_model_id":"grok-demo","generated_title":"short"}"#;
    assert_eq!(parse(summary).unwrap_err(), ParseError::NoMessages);
    assert_eq!(parse(b"{broken").unwrap_err(), ParseError::InvalidJson);
    assert_eq!(parse(&[0xff]).unwrap_err(), ParseError::InvalidUtf8);
    assert_eq!(
        parse(&vec![0; MAX_INPUT_BYTES + 1]).unwrap_err(),
        ParseError::TooLarge
    );
}

#[test]
fn distinguishes_multiline_events_from_broken_wrappers_around_nested_messages() {
    let parsed = read(
        r#"{
        "type": "user",
        "message": {"role": "user", "content": "一份便签"}
    }"#,
    );
    assert_eq!(parsed.title, "一份便签");
    let broken = r#"{"tool_result":[
        {"type":"user","message":{"role":"user","content":"omit"}}
    "#;
    assert_eq!(
        parse(broken.as_bytes()).unwrap_err(),
        ParseError::InvalidJson
    );
}

#[test]
fn filters_non_message_envelopes_and_positional_content_blocks() {
    let parsed = read(
        r#"
        {"type":"user","message":{"role":"user","content":"读书清单"}}
        {"type":"user","role":"system","message":{"role":"user","content":"omit"}}
        {"type":"assistant","message":{"role":"assistant","type":"thinking","content":"omit"}}
        {"type":"assistant","message":{"role":"assistant","content":[["text","omit",null,null]]}}
        {"type":"assistant","message":{"role":"assistant","content":"<tool_result>omit</tool_result>"}}
        {"type":"assistant","is_sidechain":true,"message":{"role":"assistant","content":"omit"}}
        {"type":"assistant","message":{"type":"message","role":"assistant","content":"自然随笔"}}
    "#,
    );
    assert_eq!(parsed.messages.len(), 2);
    assert_eq!(parsed.messages[1].text, "自然随笔");
}

#[test]
fn bounds_message_count_and_byte_budget_on_unicode_boundaries() {
    let entry = json!({"type":"user","message":{"role":"user","content":"🌿春".repeat(6000)}});
    let record = read(&serde_json::to_string(&vec![entry; 10]).unwrap());
    assert!(record.truncated);
    let total: usize = record.messages.iter().map(|m| m.text.len()).sum();
    assert!((MAX_PREVIEW_BYTES - 4..=MAX_PREVIEW_BYTES).contains(&total));
    assert!(record.messages.iter().all(|m| !m.text.contains('\u{fffd}')));
    let entry = r#"{"type":"user","message":{"role":"user","content":"again"}}"#;
    let record = read(&format!("{entry}\n").repeat(300));
    assert!(record.truncated);
    assert_eq!(record.messages.len(), 250);
}

#[test]
fn deduplicates_distinct_backups_by_tool_and_session_then_sorts_by_activity() {
    let old = read(
        r#"{"type":"user","sessionId":"test","timestamp":20,"message":{"role":"user","content":"旧版"}}"#,
    );
    let new = read(
        r#"{"type":"user","sessionId":"test","timestamp":30,"message":{"role":"user","content":"新版"}}"#,
    );
    let separate = read(
        r#"[{"type":"session_meta","payload":{"id":"test"}},{"type":"response_item","timestamp":25,"payload":{"type":"message","role":"user","content":"独立"}}]"#,
    );
    let unknown = codex_user("不详");
    let mut records = vec![old, unknown.clone(), separate, new, unknown];
    dedup_sort(&mut records);
    let titles: Vec<_> = records.iter().map(|r| r.title.as_str()).collect();
    assert_eq!(titles, ["新版", "独立", "不详"]);
}

#[test]
fn search_uses_only_visible_fields_and_a_scoped_preview_window() {
    let records = demo();
    assert_eq!(records.len(), 3);
    assert!(records.iter().any(|r| r.messages.len() >= 8));
    for tool in Tool::ALL {
        assert_eq!(page(&records, Some(tool), "", false, 0).total, 1);
    }
    assert_eq!(page(&records, None, "海边手记", false, 0).total, 1);
    assert_eq!(page(&records, None, "  CLAUDE-DEMO  ", false, 0).total, 1);
    assert_eq!(page(&records, None, "明信片", false, 0).total, 1);
    assert_eq!(page(&records, None, "灯塔", false, 0).total, 0);
    assert_eq!(page(&records, None, "灯塔", true, 0).total, 1);
    let mut many = vec![records[1].clone(); BODY_SEARCH_LIMIT];
    many.push(records[0].clone());
    assert_eq!(page(&many, None, "灯塔", true, 0).total, 0);
    assert_eq!(page(&many, Some(Tool::Codex), "灯塔", true, 0).total, 1);
    assert_eq!(page(&many, None, "明信片", true, 0).total, 1);
    let first = page(&many, None, "", false, 0);
    assert_eq!(first.items.len(), PAGE_SIZE);
    assert_eq!(first.total, 101);
    let last = page(&many, None, "", false, usize::MAX);
    assert_eq!((last.pages, last.index, last.items.len()), (6, 5, 1));
    let empty = page(&many, Some(Tool::Grok), "", true, 42);
    assert_eq!((empty.pages, empty.index, empty.total), (0, 0, 0));
}
