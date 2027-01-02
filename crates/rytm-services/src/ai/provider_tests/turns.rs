//! Request builders and reply vetting for the providers that cannot be
//! reached over loopback (their endpoints are pinned), plus endpoint defaults.

use super::*;

#[test]
fn ollama_without_base_url_targets_the_standard_local_endpoint() {
    let settings = AiProviderSettings {
        provider: AiProviderKind::Ollama,
        ..Default::default()
    };
    assert_eq!(
        openai_endpoint_url(&settings).expect("endpoint"),
        "http://127.0.0.1:11434/v1/chat/completions"
    );
}

#[test]
fn gemini_parallel_tool_results_share_one_user_turn() {
    let messages = vec![
        AiChatMessage::user("Queue two songs"),
        AiChatMessage::assistant_tool_calls(
            "",
            vec![
                call("g1", "search_library", json!({ "query": "jazz" })),
                call("g2", "search_library", json!({ "query": "blues" })),
            ],
        ),
        AiChatMessage::tool_result("g1", "search_library", r#"{"count":3}"#),
        AiChatMessage::tool_result("g2", "search_library", "plain text result"),
    ];
    let payload = build_gemini_payload(&messages, &[]);
    let contents = payload["contents"].as_array().expect("contents");
    assert_eq!(
        contents.len(),
        3,
        "one model turn, one user turn: {contents:?}"
    );
    assert_eq!(contents[1]["role"], "model");
    assert_eq!(contents[1]["parts"].as_array().map(Vec::len), Some(2));
    assert_eq!(contents[2]["role"], "user");
    let responses = contents[2]["parts"].as_array().expect("response parts");
    assert_eq!(responses.len(), 2);
    assert_eq!(responses[0]["functionResponse"]["response"]["count"], 3);
    assert_eq!(
        responses[1]["functionResponse"]["response"]["content"],
        "plain text result"
    );
}

#[test]
fn anthropic_parallel_tool_results_share_one_user_turn() {
    let settings = AiProviderSettings {
        provider: AiProviderKind::AnthropicApi,
        model: "claude-sonnet-4-5".to_string(),
        ..Default::default()
    };
    let messages = vec![
        AiChatMessage::user("Queue two songs"),
        AiChatMessage::assistant_tool_calls(
            "",
            vec![
                call("toolu_1", "search_library", json!({ "query": "jazz" })),
                call("toolu_2", "search_library", json!({ "query": "blues" })),
            ],
        ),
        AiChatMessage::tool_result("toolu_1", "search_library", "three hits"),
        AiChatMessage::tool_result("toolu_2", "search_library", "two hits"),
    ];
    let payload = build_anthropic_payload(&settings, &messages, &[]);
    let wire = payload["messages"].as_array().expect("messages");
    assert_eq!(wire.len(), 3);
    let results = wire[2]["content"].as_array().expect("tool results");
    let ids: Vec<_> = results
        .iter()
        .map(|r| r["tool_use_id"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(ids, ["toolu_1", "toolu_2"]);
}

fn vetted(
    parse: fn(&Value) -> Result<AiTurnResponse>,
    raw: Value,
    history: &[AiChatMessage],
) -> Result<AiTurnResponse> {
    vet_turn(parse(&raw)?, history)
}

fn after_tool_results() -> Vec<AiChatMessage> {
    let mut messages = opening();
    record_tool_round(
        &mut messages,
        &tool_turn(vec![call(
            "toolu_1",
            "play_track",
            json!({ "video_id": "abc" }),
        )]),
    );
    messages
}

#[test]
fn anthropic_replies_that_ended_early_or_refused_are_not_answers() {
    let tool_use = |input: Value| json!({ "type": "tool_use", "id": "toolu_1", "name": "play_track", "input": input });
    let errors = [
        (
            "cut off mid tool call",
            json!({ "stop_reason": "max_tokens", "content": [
                { "type": "text", "text": "Working on it." },
                tool_use(json!({ "video_id": "ab" })),
            ] }),
            "max_tokens",
        ),
        (
            "refusal",
            json!({ "stop_reason": "refusal", "content": [] }),
            "refusal",
        ),
        (
            "empty first reply",
            json!({ "stop_reason": "end_turn", "content": [] }),
            "empty",
        ),
        (
            "input that is not an object",
            json!({ "stop_reason": "tool_use", "content": [tool_use(json!(["oops"]))] }),
            "play_track",
        ),
    ];
    for (label, raw, expected) in errors {
        let err = vetted(parse_anthropic_response, raw, &opening())
            .err()
            .unwrap_or_else(|| panic!("{label}: accepted"));
        assert!(err.to_string().contains(expected), "{label}: {err}");
    }

    let silent = json!({ "stop_reason": "end_turn", "content": [] });
    vetted(parse_anthropic_response, silent, &after_tool_results())
        .expect("nothing to add after tool results");
    let fine =
        json!({ "stop_reason": "tool_use", "content": [tool_use(json!({ "video_id": "abc" }))] });
    let turn = vetted(parse_anthropic_response, fine, &opening()).expect("complete tool call");
    assert_eq!(turn.tool_calls[0].arguments, json!({ "video_id": "abc" }));
}

#[test]
fn gemini_replies_that_ended_early_or_were_blocked_are_not_answers() {
    let function_call = |args: Option<Value>| {
        let mut call = json!({ "name": "play_track" });
        if let Some(args) = args {
            call["args"] = args;
        }
        json!({ "functionCall": call })
    };
    let candidate = |finish: &str, parts: Vec<Value>| json!({ "candidates": [{ "finishReason": finish, "content": { "role": "model", "parts": parts } }] });
    let errors = [
        (
            "cut off mid tool call",
            candidate(
                "MAX_TOKENS",
                vec![function_call(Some(json!({ "video_id": "a" })))],
            ),
            "MAX_TOKENS",
        ),
        (
            "safety stop without content",
            json!({ "candidates": [{ "finishReason": "SAFETY" }] }),
            "SAFETY",
        ),
        (
            "prompt blocked",
            json!({ "promptFeedback": { "blockReason": "PROHIBITED_CONTENT" } }),
            "PROHIBITED_CONTENT",
        ),
        (
            "args that are not an object",
            candidate("STOP", vec![function_call(Some(json!(["abc"])))]),
            "play_track",
        ),
    ];
    for (label, raw, expected) in errors {
        let err = vetted(parse_gemini_response, raw, &opening())
            .err()
            .unwrap_or_else(|| panic!("{label}: accepted"));
        assert!(err.to_string().contains(expected), "{label}: {err}");
    }

    let no_args = vetted(
        parse_gemini_response,
        candidate("STOP", vec![function_call(None)]),
        &opening(),
    )
    .expect("a call without args is a call with no arguments");
    assert_eq!(no_args.tool_calls[0].arguments, json!({}));
}

#[test]
fn anthropic_payload_trims_the_model_name() {
    let settings = AiProviderSettings {
        provider: AiProviderKind::AnthropicApi,
        model: "\tclaude-sonnet-4-5 ".to_string(),
        ..Default::default()
    };
    let payload = build_anthropic_payload(&settings, &opening(), &[]);
    assert_eq!(payload["model"], "claude-sonnet-4-5");
}
