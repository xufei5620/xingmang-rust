//! Fixed replies for the local CLI configuration smoke test.
//! The parent supplies the expected fixture model, never the client's request body.
//! HTTP framing and WebSocket transport are deliberately kept outside this module.

use serde_json::{Value, json};

pub(super) const REPLY: &str = "xingmang-smoke-ok";
const CREATED: u64 = 1_800_000_000;
const MESSAGE_ID: &str = "msg_000000000001";

#[derive(Debug, PartialEq)]
pub(super) enum Response {
    Json(Value),
    Sse(Vec<Value>),
    Events(Vec<Value>),
    Done(Vec<Value>),
}

pub(super) fn answer(path: &str, model: &str, stream: bool) -> Option<Response> {
    match path {
        "/v1/models" => Some(Response::Json(json!({"object": "list", "data": []}))),
        "/v1/messages/count_tokens" => Some(Response::Json(json!({"input_tokens": 10}))),
        "/v1/messages" => Some(messages(model, stream)),
        "/v1/chat/completions" => Some(chat(model, stream)),
        "/v1/responses" if stream => Some(Response::Events(responses(model))),
        "/v1/responses" => Some(Response::Json(response_body(model, true))),
        _ => generate_content(path, model),
    }
}

fn messages(model: &str, stream: bool) -> Response {
    let mut message = json!({
        "id": MESSAGE_ID, "type": "message", "role": "assistant", "model": model,
        "content": [{"type": "text", "text": REPLY}],
        "stop_reason": "end_turn", "stop_sequence": null,
        "usage": {"input_tokens": 10, "output_tokens": 2}
    });
    if !stream {
        return Response::Json(message);
    }

    message["content"] = json!([]);
    message["stop_reason"] = Value::Null;
    message["usage"]["output_tokens"] = json!(1);
    Response::Events(vec![
        json!({"type": "message_start", "message": message}),
        json!({
            "type": "content_block_start", "index": 0,
            "content_block": {"type": "text", "text": ""}
        }),
        json!({
            "type": "content_block_delta", "index": 0,
            "delta": {"type": "text_delta", "text": REPLY}
        }),
        json!({"type": "content_block_stop", "index": 0}),
        json!({
            "type": "message_delta", "delta": {"stop_reason": "end_turn", "stop_sequence": null},
            "usage": {"output_tokens": 2}
        }),
        json!({"type": "message_stop"}),
    ])
}

fn chat(model: &str, stream: bool) -> Response {
    let id = "chatcmpl_000000000001";
    let message = json!({"role": "assistant", "content": REPLY});
    if !stream {
        return Response::Json(json!({
            "id": id, "object": "chat.completion", "created": CREATED, "model": model,
            "choices": [{"index": 0, "message": message, "finish_reason": "stop"}],
            "usage": {"prompt_tokens": 10, "completion_tokens": 2, "total_tokens": 12}
        }));
    }

    let chunk = |delta: Value, finish: Option<&str>| {
        json!({
            "id": id, "object": "chat.completion.chunk", "created": CREATED, "model": model,
            "choices": [{"index": 0, "delta": delta, "finish_reason": finish}]
        })
    };
    Response::Done(vec![chunk(message, None), chunk(json!({}), Some("stop"))])
}

fn output_part(text: &str) -> Value {
    json!({"type": "output_text", "text": text, "annotations": []})
}

fn output_item(completed: bool) -> Value {
    let mut item = json!({
        "id": MESSAGE_ID, "type": "message", "role": "assistant",
        "status": "in_progress", "content": []
    });
    if completed {
        item["status"] = json!("completed");
        item["content"] = json!([output_part(REPLY)]);
    }
    item
}

fn response_body(model: &str, completed: bool) -> Value {
    let mut body = json!({
        "id": "resp_000000000001", "object": "response", "created_at": CREATED,
        "status": "in_progress", "model": model, "output": [],
        "error": null, "incomplete_details": null, "instructions": null,
        "max_output_tokens": null, "metadata": {}, "parallel_tool_calls": true,
        "previous_response_id": null, "reasoning": {"effort": null, "summary": null},
        "store": false, "temperature": 1, "text": {"format": {"type": "text"}},
        "tool_choice": "auto", "tools": [], "top_p": 1, "truncation": "disabled",
        "usage": null, "user": null
    });
    if completed {
        body["status"] = json!("completed");
        body["output"] = json!([output_item(true)]);
        body["usage"] = json!({
            "input_tokens": 10, "input_tokens_details": {"cached_tokens": 0},
            "output_tokens": 2, "output_tokens_details": {"reasoning_tokens": 0},
            "total_tokens": 12
        });
    }
    body
}

// Codex consumes the same event sequence over SSE and WebSocket.
pub(super) fn responses(model: &str) -> Vec<Value> {
    let start = response_body(model, false);
    let mut events = vec![
        json!({"type": "response.created", "response": start}),
        json!({"type": "response.in_progress", "response": start}),
        json!({"type": "response.output_item.added", "output_index": 0, "item": output_item(false)}),
        json!({
            "type": "response.content_part.added", "item_id": MESSAGE_ID,
            "output_index": 0, "content_index": 0, "part": output_part("")
        }),
        json!({
            "type": "response.output_text.delta", "item_id": MESSAGE_ID,
            "output_index": 0, "content_index": 0, "delta": REPLY
        }),
        json!({
            "type": "response.output_text.done", "item_id": MESSAGE_ID,
            "output_index": 0, "content_index": 0, "text": REPLY
        }),
        json!({
            "type": "response.content_part.done", "item_id": MESSAGE_ID,
            "output_index": 0, "content_index": 0, "part": output_part(REPLY)
        }),
        json!({"type": "response.output_item.done", "output_index": 0, "item": output_item(true)}),
        json!({"type": "response.completed", "response": response_body(model, true)}),
    ];
    for (sequence, event) in events.iter_mut().enumerate() {
        event["sequence_number"] = json!(sequence);
    }
    events
}

// GenAI selects streaming with the URL action, regardless of the JSON stream flag.
fn generate_content(path: &str, model: &str) -> Option<Response> {
    let (name, action) = path.strip_prefix("/v1beta/models/")?.split_once(':')?;
    if name.len() > 128
        || !name.starts_with(|c: char| c.is_ascii_alphanumeric())
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-@+".contains(&b))
    {
        return None;
    }
    let body = json!({
        "candidates": [{
            "index": 0, "content": {"role": "model", "parts": [{"text": REPLY}]},
            "finishReason": "STOP"
        }],
        "modelVersion": model,
        "usageMetadata": {"promptTokenCount": 10, "candidatesTokenCount": 2, "totalTokenCount": 12}
    });
    match action {
        "streamGenerateContent" => Some(Response::Sse(vec![body])),
        "generateContent" => Some(Response::Json(body)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(path: &str, model: &str) -> Value {
        let Some(Response::Json(value)) = answer(path, model, false) else {
            panic!("expected JSON at {path}");
        };
        value
    }

    fn event_names(events: &[Value]) -> Vec<&str> {
        events.iter().map(|e| e["type"].as_str().unwrap()).collect()
    }

    #[test]
    fn probes_are_plain_json_and_never_emit_a_reply() {
        for stream in [false, true] {
            assert_eq!(
                answer("/v1/messages/count_tokens", "", stream),
                Some(Response::Json(json!({"input_tokens": 10})))
            );
            assert_eq!(
                answer("/v1/models", "", stream),
                Some(Response::Json(json!({"object": "list", "data": []})))
            );
        }
    }

    #[test]
    fn claude_receives_one_complete_text_block() {
        let model = "claude-opus-5-5";
        let message = plain("/v1/messages", model);
        let Some(Response::Events(events)) = answer("/v1/messages", model, true) else {
            panic!("expected named events");
        };
        assert_eq!(
            event_names(&events),
            [
                "message_start",
                "content_block_start",
                "content_block_delta",
                "content_block_stop",
                "message_delta",
                "message_stop"
            ]
        );
        assert_eq!(events[0]["message"]["model"], model);
        assert_eq!(events[0]["message"]["content"], json!([]));
        assert_eq!(events[2]["delta"]["text"], REPLY);
        assert_eq!(message["content"][0]["text"], REPLY);
        assert_eq!(events[4]["delta"]["stop_reason"], message["stop_reason"]);
        assert_eq!(events[4]["usage"]["output_tokens"], 2);
    }

    #[test]
    fn codex_http_and_websocket_share_the_full_numbered_sequence() {
        let model = "gpt-6.3-astra";
        let events = responses(model);
        assert_eq!(
            event_names(&events),
            [
                "response.created",
                "response.in_progress",
                "response.output_item.added",
                "response.content_part.added",
                "response.output_text.delta",
                "response.output_text.done",
                "response.content_part.done",
                "response.output_item.done",
                "response.completed"
            ]
        );
        for (i, event) in events.iter().enumerate() {
            assert_eq!(event["sequence_number"], i);
        }
        assert_eq!(events[0]["response"]["output"], json!([]));
        assert_eq!(events[0]["response"]["id"], events[8]["response"]["id"]);
        assert_eq!(events[4]["item_id"], events[2]["item"]["id"]);
        assert_eq!(events[4]["delta"], REPLY);
        assert_eq!(events[7]["item"]["content"][0]["text"], REPLY);
        assert_eq!(events[8]["response"]["output"][0], events[7]["item"]);
        assert_eq!(events[8]["response"], plain("/v1/responses", model));
        assert_eq!(
            answer("/v1/responses", model, true),
            Some(Response::Events(events))
        );
    }

    #[test]
    fn grok_has_two_chunks_before_the_transport_terminator() {
        let path = "/v1/chat/completions";
        let model = "grok-4.6";
        let Some(Response::Done(chunks)) = answer(path, model, true) else {
            panic!("expected a stream with the done marker");
        };
        let message = plain(path, model);
        assert_eq!(chunks.len(), 2);
        assert_eq!(chunks[0]["choices"][0]["delta"]["content"], REPLY);
        assert_eq!(
            chunks[0]["choices"][0]["delta"],
            message["choices"][0]["message"]
        );
        assert_eq!(chunks[1]["choices"][0]["delta"], json!({}));
        assert_eq!(chunks[1]["choices"][0]["finish_reason"], "stop");
    }

    #[test]
    fn antigravity_uses_the_url_action_without_reflecting_the_path() {
        let model = "gemini-4-neon";
        let path = "/v1beta/models/fixture:streamGenerateContent";
        let Some(Response::Sse(chunks)) = answer(path, model, false) else {
            panic!("expected data-only SSE");
        };
        let single = "/v1beta/models/gemini-4-neon:generateContent";
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0]["modelVersion"], model);
        let candidate = &chunks[0]["candidates"][0];
        assert_eq!(candidate["content"]["parts"][0]["text"], REPLY);
        assert_eq!(candidate["finishReason"], "STOP");
        assert_eq!(
            answer(single, model, true),
            Some(Response::Json(chunks[0].clone()))
        );
    }

    #[test]
    fn unknown_routes_do_not_look_like_successful_model_calls() {
        for path in [
            "/v1/messages/extra",
            "/v1/responses/",
            "/v1beta/models/:generateContent",
            "/v1beta/models/a/b:generateContent",
            "/v1beta/models/%2f:generateContent",
            "/v1beta/models/model:generateContent:streamGenerateContent",
            "/v1beta/models/model:countTokens",
        ] {
            assert_eq!(answer(path, "gemini-4-neon", true), None, "{path}");
        }
    }
}
