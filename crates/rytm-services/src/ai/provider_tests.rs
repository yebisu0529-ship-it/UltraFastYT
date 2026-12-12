//! Provider-layer behavior over a real loopback socket.
//!
//! Each test drives `AiClient::chat_with_tools` against a scripted local
//! server, so request encoding, response decoding and failure reporting are
//! checked end to end for the providers whose base URL may be a local server
//! (Ollama and custom OpenAI-compatible). Official endpoints are pinned and
//! never reached from here.

use std::collections::HashSet;

use super::loopback::{MockServer, Recorded, Reply};
use super::*;

mod failures;
mod turns;

fn client() -> AiClient {
    let http = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("build loopback http client");
    AiClient::new(http)
}

fn local_settings(
    provider: AiProviderKind,
    model: &str,
    server: &MockServer,
) -> AiProviderSettings {
    AiProviderSettings {
        provider,
        model: model.to_string(),
        base_url: Some(format!("{}/v1", server.base_url())),
        ..Default::default()
    }
}

fn custom(server: &MockServer) -> AiProviderSettings {
    local_settings(AiProviderKind::CustomOpenAiCompatible, "qwen3:4b", server)
}

fn ollama(server: &MockServer) -> AiProviderSettings {
    local_settings(AiProviderKind::Ollama, "llama3.2:3b", server)
}

fn player_tools() -> Vec<AiToolSpec> {
    let tool = |name: &str, description: &str, properties: Value| AiToolSpec {
        name: name.to_string(),
        description: description.to_string(),
        parameters: json!({ "type": "object", "properties": properties }),
    };
    vec![
        tool(
            "play_track",
            "Play a track by video ID",
            json!({ "video_id": { "type": "string" } }),
        ),
        tool(
            "set_volume",
            "Set the volume from 0 to 100",
            json!({ "level": { "type": "integer" } }),
        ),
        tool(
            "search_library",
            "Search the saved library",
            json!({ "query": { "type": "string" }, "limit": { "type": "integer" } }),
        ),
    ]
}

async fn ask(
    settings: &AiProviderSettings,
    secret: Option<&str>,
    messages: &[AiChatMessage],
) -> Result<AiTurnResponse> {
    client()
        .chat_with_tools(settings, secret, messages, &player_tools())
        .await
}

fn opening() -> Vec<AiChatMessage> {
    vec![
        AiChatMessage::system("You control a music player."),
        AiChatMessage::user("Play abc quietly"),
    ]
}

fn completion(message: Value, finish_reason: &str) -> Value {
    json!({ "choices": [{ "index": 0, "finish_reason": finish_reason, "message": message }] })
}

fn assistant_text(text: &str) -> Value {
    json!({ "role": "assistant", "content": text })
}

fn assistant_calls(calls: Vec<Value>) -> Value {
    json!({ "role": "assistant", "content": null, "tool_calls": calls })
}

fn function_call(id: Option<&str>, name: &str, arguments: Value) -> Value {
    let mut call = json!({
        "type": "function",
        "function": { "name": name, "arguments": arguments },
    });
    if let Some(id) = id {
        call["id"] = json!(id);
    }
    call
}

fn tool_turn(calls: Vec<AiToolCall>) -> AiTurnResponse {
    AiTurnResponse {
        content: String::new(),
        tool_calls: calls,
        finish_reason: Some("tool_calls".to_string()),
    }
}

fn call(id: &str, name: &str, arguments: Value) -> AiToolCall {
    AiToolCall {
        id: id.to_string(),
        name: name.to_string(),
        arguments,
    }
}

/// Appends the assistant tool-call turn and one `{"ok":true}` result per call.
fn record_tool_round(messages: &mut Vec<AiChatMessage>, turn: &AiTurnResponse) {
    messages.push(AiChatMessage::assistant_tool_calls(
        turn.content.clone(),
        turn.tool_calls.clone(),
    ));
    for call in &turn.tool_calls {
        messages.push(AiChatMessage::tool_result(
            &call.id,
            &call.name,
            r#"{"ok":true}"#,
        ));
    }
}

fn wire_messages(request: &Recorded) -> Vec<Value> {
    request.json()["messages"]
        .as_array()
        .expect("messages array")
        .clone()
}

fn wire_calls(message: &Value) -> Vec<(String, Value)> {
    message["tool_calls"]
        .as_array()
        .expect("tool_calls array")
        .iter()
        .map(|call| {
            let id = call["id"].as_str().expect("tool call id").to_string();
            let arguments = call["function"]["arguments"]
                .as_str()
                .expect("arguments travel as a JSON string");
            (
                id,
                serde_json::from_str(arguments).expect("arguments parse"),
            )
        })
        .collect()
}

#[tokio::test]
async fn openai_compatible_parallel_tool_calls_round_trip_with_every_result_echoed() {
    let server = MockServer::start(vec![
        Reply::json(
            200,
            &completion(
                assistant_calls(vec![
                    function_call(Some("call_a"), "play_track", json!(r#"{"video_id":"abc"}"#)),
                    function_call(Some("call_b"), "set_volume", json!(r#"{"level":35}"#)),
                ]),
                "tool_calls",
            ),
        ),
        Reply::json(
            200,
            &completion(assistant_text("Playing abc at volume 35."), "stop"),
        ),
    ]);
    let settings = custom(&server);
    let mut messages = opening();

    let first = ask(&settings, Some("sk-local"), &messages)
        .await
        .expect("first turn");
    assert_eq!(first.finish_reason.as_deref(), Some("tool_calls"));
    let calls: Vec<_> = first
        .tool_calls
        .iter()
        .map(|c| (c.id.as_str(), c.name.as_str(), c.arguments.clone()))
        .collect();
    assert_eq!(
        calls,
        [
            ("call_a", "play_track", json!({ "video_id": "abc" })),
            ("call_b", "set_volume", json!({ "level": 35 })),
        ]
    );

    record_tool_round(&mut messages, &first);
    let second = ask(&settings, Some("sk-local"), &messages)
        .await
        .expect("second turn");
    assert_eq!(second.content, "Playing abc at volume 35.");
    assert!(second.tool_calls.is_empty());

    let requests = server.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].method, "POST");
    assert_eq!(requests[0].path, "/v1/chat/completions");
    assert_eq!(requests[0].header("authorization"), Some("Bearer sk-local"));

    let sent = requests[1].json();
    assert_eq!(sent["model"], "qwen3:4b");
    assert_eq!(sent["tools"].as_array().map(Vec::len), Some(3));
    let wire = wire_messages(&requests[1]);
    let roles: Vec<_> = wire
        .iter()
        .map(|m| m["role"].as_str().unwrap_or(""))
        .collect();
    assert_eq!(roles, ["system", "user", "assistant", "tool", "tool"]);
    assert_eq!(wire[2]["content"], Value::Null);
    assert_eq!(
        wire_calls(&wire[2]),
        [
            ("call_a".to_string(), json!({ "video_id": "abc" })),
            ("call_b".to_string(), json!({ "level": 35 })),
        ]
    );
    assert_eq!(wire[3]["tool_call_id"], "call_a");
    assert_eq!(wire[3]["name"], "play_track");
    assert_eq!(wire[4]["tool_call_id"], "call_b");
    assert_eq!(wire[4]["name"], "set_volume");
}

#[tokio::test]
async fn ollama_accepts_object_arguments_and_sends_no_credentials_without_a_key() {
    let server = MockServer::start(vec![
        Reply::json(
            200,
            &completion(
                assistant_calls(vec![function_call(
                    Some("call_9f3k2m1q"),
                    "search_library",
                    json!({ "query": "jazz", "limit": 3 }),
                )]),
                "stop",
            ),
        ),
        Reply::json(
            200,
            &completion(assistant_text("Found 3 jazz tracks."), "stop"),
        ),
    ]);
    let settings = ollama(&server);
    let mut messages = opening();

    let first = ask(&settings, None, &messages).await.expect("first turn");
    assert_eq!(
        first.tool_calls[0].arguments,
        json!({ "query": "jazz", "limit": 3 })
    );

    record_tool_round(&mut messages, &first);
    let second = ask(&settings, Some("  "), &messages)
        .await
        .expect("second turn");
    assert_eq!(second.content, "Found 3 jazz tracks.");

    let requests = server.requests();
    assert!(requests.iter().all(|r| r.header("authorization").is_none()));
    assert_eq!(requests[0].json()["model"], "llama3.2:3b");
    assert_eq!(
        wire_calls(&wire_messages(&requests[1])[2]),
        [(
            "call_9f3k2m1q".to_string(),
            json!({ "query": "jazz", "limit": 3 })
        )]
    );
}

#[tokio::test]
async fn tool_call_ids_stay_unique_and_non_empty_across_turns() {
    let server = MockServer::start(vec![
        Reply::json(
            200,
            &completion(
                assistant_calls(vec![
                    function_call(Some(""), "play_track", json!(r#"{"video_id":"a"}"#)),
                    function_call(None, "play_track", json!(r#"{"video_id":"b"}"#)),
                    function_call(Some("call_dup"), "set_volume", json!(r#"{"level":10}"#)),
                    function_call(Some("call_dup"), "set_volume", json!(r#"{"level":20}"#)),
                ]),
                "tool_calls",
            ),
        ),
        Reply::json(
            200,
            &completion(
                assistant_calls(vec![function_call(
                    None,
                    "set_volume",
                    json!(r#"{"level":30}"#),
                )]),
                "tool_calls",
            ),
        ),
        Reply::json(200, &completion(assistant_text("Queued."), "stop")),
    ]);
    let settings = custom(&server);
    let mut messages = opening();
    let mut all_ids: Vec<String> = Vec::new();

    for round in 0..2 {
        let turn = ask(&settings, None, &messages).await.expect("tool turn");
        let ids: Vec<String> = turn.tool_calls.iter().map(|c| c.id.clone()).collect();
        assert!(
            ids.iter().all(|id| !id.trim().is_empty()),
            "round {round}: blank id in {ids:?}"
        );
        all_ids.extend(ids);
        let distinct: HashSet<_> = all_ids.iter().collect();
        assert_eq!(
            distinct.len(),
            all_ids.len(),
            "round {round}: ids must be unique across the conversation: {all_ids:?}"
        );
        record_tool_round(&mut messages, &turn);
    }
    assert_eq!(all_ids[2], "call_dup", "a unique server id is kept as is");

    let last = ask(&settings, None, &messages).await.expect("final turn");
    assert_eq!(last.content, "Queued.");

    let wire = wire_messages(&server.requests()[2]);
    let announced: Vec<String> = wire
        .iter()
        .filter(|m| m["role"] == "assistant")
        .flat_map(|m| wire_calls(m).into_iter().map(|(id, _)| id))
        .collect();
    let answered: Vec<String> = wire
        .iter()
        .filter(|m| m["role"] == "tool")
        .map(|m| m["tool_call_id"].as_str().unwrap_or_default().to_string())
        .collect();
    assert_eq!(announced, all_ids);
    assert_eq!(answered, all_ids);
}

#[tokio::test]
async fn unusable_tool_arguments_fail_the_turn_instead_of_becoming_a_call() {
    let broken = [
        ("truncated json", json!(r#"{"video_id":"ab"#)),
        ("single quotes", json!("{'video_id': 'abc'}")),
        (
            "markdown fence",
            json!("```json\n{\"video_id\":\"abc\"}\n```"),
        ),
        ("array text", json!(r#"["abc"]"#)),
        ("string text", json!(r#""abc""#)),
        ("number text", json!("42")),
        ("raw number", json!(42)),
        ("raw bool", json!(true)),
        ("raw array", json!(["abc"])),
    ];
    for (label, arguments) in broken {
        let server = MockServer::start(vec![Reply::json(
            200,
            &completion(
                assistant_calls(vec![function_call(Some("call_1"), "play_track", arguments)]),
                "tool_calls",
            ),
        )]);
        let err = ask(&custom(&server), None, &opening())
            .await
            .err()
            .unwrap_or_else(|| panic!("{label}: unusable arguments were accepted"));
        assert!(
            err.to_string().contains("play_track"),
            "{label}: the error should name the tool: {err}"
        );
    }
}

#[tokio::test]
async fn tool_calls_without_a_name_are_rejected() {
    for name in ["", "  "] {
        let server = MockServer::start(vec![Reply::json(
            200,
            &completion(
                assistant_calls(vec![function_call(
                    Some("call_1"),
                    name,
                    json!(r#"{"video_id":"abc"}"#),
                )]),
                "tool_calls",
            ),
        )]);
        let err = ask(&custom(&server), None, &opening())
            .await
            .err()
            .unwrap_or_else(|| panic!("{name:?}: a nameless call was accepted"));
        assert!(err.to_string().contains("function.name"), "{name:?}: {err}");
    }
}

#[tokio::test]
async fn absent_or_empty_tool_arguments_mean_an_empty_object() {
    let mut without_arguments = function_call(Some("call_1"), "pause", json!({}));
    without_arguments["function"]
        .as_object_mut()
        .expect("function object")
        .remove("arguments");
    let accepted = [
        (
            "empty string",
            function_call(Some("call_1"), "pause", json!("")),
        ),
        (
            "blank string",
            function_call(Some("call_1"), "pause", json!("  \n")),
        ),
        (
            "empty object text",
            function_call(Some("call_1"), "pause", json!("{}")),
        ),
        (
            "null text",
            function_call(Some("call_1"), "pause", json!("null")),
        ),
        ("null", function_call(Some("call_1"), "pause", Value::Null)),
        ("absent", without_arguments),
    ];
    for (label, tool_call) in accepted {
        let server = MockServer::start(vec![Reply::json(
            200,
            &completion(assistant_calls(vec![tool_call]), "tool_calls"),
        )]);
        let turn = ask(&custom(&server), None, &opening())
            .await
            .unwrap_or_else(|err| panic!("{label}: {err}"));
        assert_eq!(turn.tool_calls.len(), 1, "{label}");
        assert_eq!(turn.tool_calls[0].arguments, json!({}), "{label}");
    }
}

#[tokio::test]
async fn tool_calls_from_a_cut_off_reply_are_not_returned() {
    for reason in ["length", "content_filter"] {
        for arguments in [json!(r#"{"video_id":"abc"}"#), json!(r#"{"video_id":"ab"#)] {
            let server = MockServer::start(vec![Reply::json(
                200,
                &completion(
                    assistant_calls(vec![function_call(
                        Some("call_1"),
                        "play_track",
                        arguments.clone(),
                    )]),
                    reason,
                ),
            )]);
            let err = ask(&custom(&server), None, &opening())
                .await
                .err()
                .unwrap_or_else(|| panic!("{reason}/{arguments}: a cut-off call was returned"));
            assert!(
                err.to_string().contains(reason),
                "{reason}/{arguments}: the error should say why: {err}"
            );
        }
    }
}

#[tokio::test]
async fn refusals_and_empty_replies_are_errors_not_successful_turns() {
    let cases = [
        (
            "refusal",
            json!({ "role": "assistant", "content": null, "refusal": "I can't help with that request." }),
            "stop",
            "I can't help with that request.",
        ),
        ("empty text", assistant_text(""), "stop", "empty"),
        ("blank text", assistant_text(" \n\t "), "stop", "empty"),
        (
            "null content",
            json!({ "role": "assistant", "content": null }),
            "stop",
            "empty",
        ),
        (
            "filtered",
            assistant_text(""),
            "content_filter",
            "content_filter",
        ),
    ];
    for (label, message, finish_reason, expected) in cases {
        let server = MockServer::start(vec![Reply::json(200, &completion(message, finish_reason))]);
        let err = ask(&custom(&server), None, &opening())
            .await
            .err()
            .unwrap_or_else(|| panic!("{label}: reported as a successful turn"));
        assert!(
            err.to_string().contains(expected),
            "{label}: expected {expected:?} in {err}"
        );
    }
}

#[tokio::test]
async fn stopped_or_filtered_replies_cannot_finish_a_tool_round() {
    let mut history = opening();
    record_tool_round(
        &mut history,
        &tool_turn(vec![call(
            "a",
            "copilot_action",
            json!({"action":"loop_last_10"}),
        )]),
    );
    for reason in [
        "content_filter",
        "SAFETY",
        "recitation",
        "refusal",
        "MALFORMED_FUNCTION_CALL",
        "length",
        "MAX_TOKENS",
    ] {
        let mut replies = vec![assistant_text("")];
        if !matches!(reason, "length" | "MAX_TOKENS") {
            replies.push(assistant_text("Done."));
            replies.push(assistant_calls(vec![function_call(
                Some("b"),
                "play_track",
                json!({}),
            )]));
        }
        for message in replies {
            let server = MockServer::start(vec![Reply::json(200, &completion(message, reason))]);
            let error = ask(&custom(&server), None, &history)
                .await
                .expect_err("interruption must fail");
            assert!(error.to_string().contains(reason), "{error}");
        }
    }
}

#[tokio::test]
async fn replies_that_are_still_meaningful_stay_successful() {
    let mut after_tools = opening();
    record_tool_round(
        &mut after_tools,
        &tool_turn(vec![call(
            "call_1",
            "play_track",
            json!({ "video_id": "abc" }),
        )]),
    );
    let server = MockServer::start(vec![
        Reply::json(200, &completion(assistant_text(""), "stop")),
        Reply::json(
            200,
            &completion(assistant_text("The queue has two tra"), "length"),
        ),
    ]);
    let settings = custom(&server);

    let silent = ask(&settings, None, &after_tools)
        .await
        .expect("nothing to add after the tool results");
    assert!(silent.content.is_empty() && silent.tool_calls.is_empty());

    let clipped = ask(&settings, None, &opening())
        .await
        .expect("partial prose is still prose");
    assert_eq!(clipped.content, "The queue has two tra");
    assert_eq!(clipped.finish_reason.as_deref(), Some("length"));
}

#[tokio::test]
async fn model_name_is_sent_without_surrounding_whitespace() {
    let server = MockServer::start(vec![Reply::json(
        200,
        &completion(assistant_text("hi"), "stop"),
    )]);
    let mut settings = ollama(&server);
    settings.model = " llama3.2:3b \n".to_string();
    ask(&settings, None, &opening()).await.expect("turn");
    assert_eq!(server.requests()[0].json()["model"], "llama3.2:3b");
}

#[tokio::test]
async fn ids_the_server_omits_never_repeat_between_turns() {
    let omitted = || {
        Reply::json(
            200,
            &completion(
                assistant_calls(vec![function_call(
                    None,
                    "set_volume",
                    json!(r#"{"level":10}"#),
                )]),
                "tool_calls",
            ),
        )
    };
    let server = MockServer::start(vec![omitted(), omitted()]);
    let settings = custom(&server);
    let mut messages = opening();
    let mut ids = Vec::new();
    for _ in 0..2 {
        let turn = ask(&settings, None, &messages).await.expect("tool turn");
        ids.push(turn.tool_calls[0].id.clone());
        record_tool_round(&mut messages, &turn);
    }
    assert!(ids.iter().all(|id| !id.is_empty()), "{ids:?}");
    assert_ne!(ids[0], ids[1]);
}
