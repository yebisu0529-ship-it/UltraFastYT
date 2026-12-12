//! How the provider layer reports transport and HTTP failures: what the
//! user is told, what is kept out of the message, and how much is read.

use super::*;

#[tokio::test]
async fn http_failures_report_the_provider_message_without_leaking_the_key() {
    let secret = "sk-live-0123456789abcdef";
    let server = MockServer::start(vec![Reply::json(
        401,
        &json!({ "error": {
            "message": format!("Incorrect API key provided: {secret}. Check your key."),
            "type": "invalid_request_error",
            "code": "invalid_api_key",
        } }),
    )]);
    let err = ask(&custom(&server), Some(secret), &opening())
        .await
        .expect_err("401 must fail");
    let ServiceError::Status { status, body } = &err else {
        panic!("expected a status error, got {err:?}");
    };
    assert_eq!(*status, 401);
    assert!(body.contains("Incorrect API key provided"), "{body}");
    assert!(!err.to_string().contains(secret), "{err}");
}

#[tokio::test]
async fn local_server_error_messages_are_shown_as_plain_text() {
    let cases = [
        (
            404,
            json!({ "error": {
                "message": "model \"qwen3:4b\" not found, try pulling it first",
                "type": "api_error", "param": null, "code": null,
            } }),
            "model \"qwen3:4b\" not found, try pulling it first",
        ),
        (
            400,
            json!({ "error": {
                "message": "registry.ollama.ai/library/gemma:2b does not support tools",
                "type": "api_error", "param": null, "code": null,
            } }),
            "registry.ollama.ai/library/gemma:2b does not support tools",
        ),
        (
            500,
            json!({ "error": "llama runner process has terminated: exit status 2" }),
            "llama runner process has terminated: exit status 2",
        ),
        (
            503,
            json!({ "message": "model is loading" }),
            "model is loading",
        ),
    ];
    for (status, body, expected) in cases {
        let server = MockServer::start(vec![Reply::json(status, &body)]);
        let err = ask(&ollama(&server), None, &opening())
            .await
            .expect_err("error statuses must fail");
        let ServiceError::Status {
            status: got,
            body: text,
        } = &err
        else {
            panic!("{status}: expected a status error, got {err:?}");
        };
        assert_eq!(*got, status);
        assert_eq!(text, expected);
    }
}

#[tokio::test]
async fn oversized_or_hostile_error_pages_keep_the_status_and_stay_short() {
    let cases = [
        (
            "64 KiB page",
            format!("<html><body>{}</body></html>", "bad gateway ".repeat(6000)),
        ),
        ("9 MiB page", "x".repeat(9 << 20)),
        (
            "control characters",
            "boom\u{1b}[31m\r\n\r\nred\0text".to_string(),
        ),
    ];
    for (label, page) in cases {
        let server = MockServer::start(vec![Reply::text(502, "text/html", page)]);
        let err = ask(&ollama(&server), None, &opening())
            .await
            .expect_err("502 must fail");
        let ServiceError::Status { status, body } = &err else {
            panic!("{label}: expected a status error, got {err:?}");
        };
        assert_eq!(*status, 502, "{label}");
        assert!(
            body.chars().count() <= 600,
            "{label}: {} chars",
            body.chars().count()
        );
        assert!(!body.chars().any(char::is_control), "{label}: {body:?}");
    }
}

#[tokio::test]
async fn oversized_success_bodies_are_rejected() {
    let over = MAX_AI_RESPONSE_BYTES + 1;
    let announced = MockServer::start(vec![
        Reply::text(200, "application/json", "{}").announcing(over as u64),
    ]);
    let streamed = MockServer::start(vec![
        Reply::text(200, "application/json", "x".repeat(over)).until_close(),
    ]);
    for (label, server) in [("announced", announced), ("streamed", streamed)] {
        let err = ask(&custom(&server), None, &opening())
            .await
            .expect_err(label);
        assert!(err.to_string().contains("exceeds"), "{label}: {err}");
    }
}

#[tokio::test]
async fn error_object_inside_a_200_reply_is_reported_with_its_message() {
    let server = MockServer::start(vec![Reply::json(
        200,
        &json!({ "error": { "message": "upstream overloaded, retry later", "code": 529 } }),
    )]);
    let err = ask(&custom(&server), None, &opening())
        .await
        .expect_err("an error object is not a completion");
    assert!(
        err.to_string().contains("upstream overloaded, retry later"),
        "{err}"
    );
}

#[tokio::test]
async fn non_json_success_pages_show_what_the_endpoint_returned() {
    let server = MockServer::start(vec![Reply::text(
        200,
        "text/html",
        "<!doctype html><html><title>Sign in</title></html>",
    )]);
    let err = ask(&custom(&server), None, &opening())
        .await
        .expect_err("HTML is not a completion");
    let text = err.to_string();
    assert!(text.contains("JSON"), "{text}");
    assert!(text.contains("<!doctype html>"), "{text}");
}

#[tokio::test]
async fn connection_failures_name_the_host_but_not_url_credentials() {
    let port = {
        let probe = std::net::TcpListener::bind("127.0.0.1:0").expect("bind probe listener");
        probe.local_addr().expect("probe address").port()
    };
    let settings = AiProviderSettings {
        provider: AiProviderKind::Ollama,
        model: "llama3.2:3b".to_string(),
        base_url: Some(format!("http://alice:hunter2@127.0.0.1:{port}/v1")),
        ..Default::default()
    };
    let err = ask(&settings, None, &opening())
        .await
        .expect_err("nothing is listening");
    let text = err.to_string();
    assert!(!text.contains("hunter2"), "{text}");
    assert!(text.contains(&format!("127.0.0.1:{port}")), "{text}");
}

#[tokio::test]
async fn configuration_mistakes_are_invalid_input_errors() {
    let blank_model = AiProviderSettings {
        provider: AiProviderKind::Ollama,
        model: "  ".to_string(),
        ..Default::default()
    };
    let no_url = AiProviderSettings {
        provider: AiProviderKind::CustomOpenAiCompatible,
        model: "m".to_string(),
        ..Default::default()
    };
    let no_key = AiProviderSettings {
        provider: AiProviderKind::OpenAiApi,
        model: "m".to_string(),
        ..Default::default()
    };
    let codex = AiProviderSettings::default();
    for (label, settings) in [
        ("blank model", blank_model),
        ("custom without base_url", no_url),
        ("official provider without a key", no_key),
        ("codex_cli through the HTTP client", codex),
    ] {
        let err = ask(&settings, None, &opening()).await.expect_err(label);
        assert!(
            matches!(&err, ServiceError::Io(io) if io.kind() == std::io::ErrorKind::InvalidInput),
            "{label}: {err:?}"
        );
    }
}

#[tokio::test]
async fn connection_failures_say_so_and_do_not_echo_url_query_strings() {
    let port = {
        let probe = std::net::TcpListener::bind("127.0.0.1:0").expect("bind probe listener");
        probe.local_addr().expect("probe address").port()
    };
    let settings = AiProviderSettings {
        provider: AiProviderKind::Ollama,
        model: "llama3.2:3b".to_string(),
        base_url: Some(format!("http://127.0.0.1:{port}/v1?api_key=QSECRET")),
        ..Default::default()
    };
    let err = ask(&settings, None, &opening())
        .await
        .expect_err("nothing is listening");
    let text = err.to_string();
    assert!(
        text.contains(&format!("could not connect to http://127.0.0.1:{port}")),
        "{text}"
    );
    assert!(!text.contains("QSECRET"), "{text}");
}

#[tokio::test]
async fn timeouts_name_the_endpoint_and_how_long_the_request_waited() {
    let silent = std::net::TcpListener::bind("127.0.0.1:0").expect("bind silent listener");
    let port = silent.local_addr().expect("listener address").port();
    let hold = std::thread::spawn(move || {
        let held = silent.accept();
        std::thread::sleep(Duration::from_millis(600));
        drop(held);
    });
    let err = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("client")
        .post(format!(
            "http://127.0.0.1:{port}/v1/chat/completions?api_key=QSECRET"
        ))
        .timeout(Duration::from_millis(150))
        .send()
        .await
        .expect_err("the server never answers");
    let text = transport_error(err, Duration::from_secs(180)).to_string();
    assert!(text.contains("timed out after 180s"), "{text}");
    assert!(text.contains(&format!("http://127.0.0.1:{port}")), "{text}");
    assert!(!text.contains("QSECRET"), "{text}");
    hold.join().expect("silent server thread");
}

#[tokio::test]
async fn error_details_are_masked_before_they_are_cut() {
    let secret = "sk-live-0123456789abcdef";
    let message = format!(
        "{}{secret} and then some trailing words",
        "x".repeat(MAX_ERROR_DETAIL_CHARS - 8)
    );
    let server = MockServer::start(vec![Reply::json(
        401,
        &json!({ "error": { "message": message } }),
    )]);
    let err = ask(&custom(&server), Some(secret), &opening())
        .await
        .expect_err("401 must fail");
    let text = err.to_string();
    assert!(!text.contains(&secret[..8]), "{text}");
}

#[tokio::test]
async fn bodies_without_a_message_still_explain_the_status() {
    let cases = [
        (503, "text/plain", "", "Service Unavailable"),
        (
            404,
            "text/plain",
            "404 page not found",
            "404 page not found",
        ),
    ];
    for (status, content_type, body, expected) in cases {
        let server = MockServer::start(vec![Reply::text(status, content_type, body)]);
        let err = ask(&ollama(&server), None, &opening())
            .await
            .expect_err("error statuses must fail");
        let ServiceError::Status {
            status: got,
            body: text,
        } = &err
        else {
            panic!("{status}: expected a status error, got {err:?}");
        };
        assert_eq!((*got, text.as_str()), (status, expected));
    }
}

#[tokio::test]
async fn empty_success_bodies_are_called_empty() {
    let server = MockServer::start(vec![Reply::text(200, "application/json", "")]);
    let err = ask(&custom(&server), None, &opening())
        .await
        .expect_err("an empty body is not a completion");
    assert!(err.to_string().contains("empty body"), "{err}");
}

#[tokio::test]
async fn aborted_requests_stay_http_errors_and_do_not_echo_url_query_strings() {
    let server = MockServer::start(vec![Reply::hang_up()]);
    let settings = AiProviderSettings {
        provider: AiProviderKind::Ollama,
        model: "llama3.2:3b".to_string(),
        base_url: Some(format!("{}/v1?api_key=QSECRET", server.base_url())),
        ..Default::default()
    };
    let err = ask(&settings, None, &opening())
        .await
        .expect_err("the server hangs up");
    // Callers class `Http` as an upstream failure, unlike the local-looking `Io` ones.
    assert!(matches!(err, ServiceError::Http(_)), "{err:?}");
    assert!(!err.to_string().contains("QSECRET"), "{err}");
}
