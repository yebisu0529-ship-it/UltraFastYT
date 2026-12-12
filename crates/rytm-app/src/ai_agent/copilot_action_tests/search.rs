use super::*;
use rytm_core::i18n::Locale;

fn discovery_prompts(locale: Locale) -> impl Iterator<Item = (&'static str, &'static str)> {
    SAMPLES.iter().filter_map(move |entry| {
        let prompt = entry.localized(locale).prompt?;
        (!guide::for_prompt(prompt)?.data_only()).then_some((entry.id, prompt))
    })
}

#[tokio::test]
async fn every_discovery_sample_can_read_results_and_only_offers_verified_media() {
    let (base, app) = spawn_fake_app().await;
    let mut n = 0;
    for locale in Locale::all() {
        for (id, prompt) in discovery_prompts(locale) {
            n += 1;
            let scope = guide::for_prompt(prompt).unwrap();
            let (tool, axis, args, first) = if scope.allows("get_charts") {
                let video = id == "video_charts";
                (
                    "get_charts",
                    if video { "youtube" } else { "music" },
                    json!({"country":"JP"}),
                    if video { "VideoID0004" } else { "TrackID0004" },
                )
            } else if scope.allows("search_youtube") {
                (
                    "search_youtube",
                    "youtube",
                    json!({"query":"Secret Song","hide_shorts":true}),
                    "VideoID0004",
                )
            } else {
                (
                    "search_music",
                    "music",
                    json!({"query":"City Lights"}),
                    "TrackID0004",
                )
            };
            let mut script = vec![tool_turn(vec![("query", tool, args)])];
            let proposing = scope.allows("propose_playlist");
            if proposing {
                script.push(tool_turn(vec![(
                    "draft",
                    "propose_playlist",
                    json!({"name":"Night","video_ids":["TrackID0004","TrackID0002"]}),
                )]));
            }
            script.push(final_turn(&format!(
                "https://youtu.be/{first} then MadeUpID000"
            )));
            let (provider_base, provider) = spawn_fake_provider(script).await;
            let settings = provider_settings(provider_base, "local", 3);
            let (out, events) = run_loop(&settings, &base, prompt).await;
            assert_eq!(out.steps, events);
            let final_step = out.steps.last().unwrap();
            assert_eq!(final_step.kind, "final");
            let requests = provider.requests.lock();
            let reply = tool_messages(&requests[1])[0]["content"].as_str().unwrap();
            let _: Value = serde_json::from_str(reply).expect("tool reply must be complete JSON");
            assert!(reply.len() < MAX_TOOL_OUTPUT_BYTES);
            assert!(reply.contains(first), "{id}: {first}");
            assert!(!reply.contains("artwork-bytes") && !reply.contains("large video description"));
            if proposing {
                assert!(
                    final_step.detail.is_none(),
                    "{id}: already has a playlist card"
                );
                assert_eq!(app.recorded().last().unwrap().0, "propose-playlist");
                continue;
            }
            let media = final_step.detail.as_ref().unwrap()["media"]
                .as_array()
                .unwrap();
            let expected = match id {
                "related" | "learn_song" | "live_session" | "behind_scenes" => 3,
                "jp_charts" | "video_charts" => 5,
                _ => 6,
            };
            assert_eq!(media.len(), expected, "{id}");
            assert_eq!(media[0]["id"], first, "{id}");
            assert!(
                media.iter().all(|row| {
                    row["axis"] == axis
                        && row["id"] != "MadeUpID000"
                        && (tool != "search_youtube" || row["id"] != "VideoID0000")
                        && row["duration_ms"] == 180000
                        && row["title"].is_string()
                        && row["byline"].is_string()
                }),
                "{id}: {media:?}"
            );
        }
    }
    assert!(n >= 32);
}

#[tokio::test]
async fn a_short_step_budget_still_shows_the_verified_choices_without_a_second_request() {
    for locale in Locale::all() {
        let (base, _) = spawn_fake_app().await;
        let (_, prompt) = discovery_prompts(locale)
            .find(|(id, _)| *id == "related")
            .unwrap();
        let (provider_base, provider) = spawn_fake_provider(vec![tool_turn(vec![(
            "lookup",
            "search_music",
            json!({"query":"Evening"}),
        )])])
        .await;
        let (out, events) =
            run_loop(&provider_settings(provider_base, "local", 1), &base, prompt).await;
        assert_eq!(provider.requests.lock().len(), 1);
        assert_eq!(events, out.steps);
        let last = out.steps.last().unwrap();
        assert_eq!(last.step, 3);
        assert_eq!(
            last.detail.as_ref().unwrap()["media"]
                .as_array()
                .unwrap()
                .len(),
            3
        );
        assert!(out.reply.contains(if locale == Locale::Ja {
            "ステップ"
        } else {
            "limit"
        }));
    }
}

#[test]
fn codex_uses_only_our_completed_search_results_and_never_a_guessed_id() {
    let mut run = JsonlRun::default();
    let payload = |id: &str| {
        json!({
            "items":[{"id":id,"title":"Evening Light","channel":"Unit Test","duration_ms":210_000,"is_short":false}]
        })
    };
    for (i, (server, status, id)) in [
        ("other", "completed", "VideoID0001"),
        ("ultrafastyt", "failed", "VideoID0002"),
        ("ultrafastyt", "completed", "VideoID0003"),
        ("ultrafastyt", "completed", "VideoID0003"),
    ]
    .into_iter()
    .enumerate()
    {
        run.feed(mcp_item("item.completed", &format!("query-{i}"), "search_youtube", json!({
            "status":status, "server":server, "result":{"content":[{"type":"text", "text":payload(id).to_string()}]}
        })), TOKEN);
    }
    let detail = run
        .matches
        .for_reply("https://youtu.be/NotReal0001", None, None, TOKEN)
        .unwrap();
    assert_eq!(
        detail["media"],
        json!([{
           "axis":"youtube", "id":"VideoID0003", "title":"Evening Light", "byline":"Unit Test","duration_ms":210000
        }])
    );
}

#[test]
fn explicit_links_rank_above_duplicate_titles_and_failed_drafts_keep_the_choices() {
    let mut matches = results::Matches::default();
    matches.record_codex(
        "search_music",
        &json!({
            "server": "ultrafastyt",
            "result": { "structuredContent": { "tracks": [
                {"id":"TrackID0001", "title":"One Name", "artist":"An entirely different artist","duration_ms":25000},
                {"id":"TrackID0002", "title":"One Name", "artist":"The performing artist","duration_ms":45000},
                {"id":"TrackID0003", "title":"Another Name", "artist":"The performing artist","duration_ms":30000}
            ] } }
        }),
    );
    matches.record(
        "propose_playlist",
        &json!({"ok": false, "error": "no draft"}),
    );
    let detail = matches
        .for_reply("One Name: https://youtu.be/TrackID0002", None, None, TOKEN)
        .unwrap();
    assert_eq!(detail["media"][0]["id"], "TrackID0002");
    assert_eq!(detail["media"][0]["byline"], "The performing artist");
    assert_eq!(detail["media"][1]["id"], "TrackID0001");
}

#[test]
fn artist_credit_breaks_a_tie_for_identically_named_search_hits() {
    let mut choices = results::Matches::default();
    choices.record(
        "search_music",
        &json!({"tracks":[
            {"id":"TrackID0000","artist":"Night Parade","title":"Rain","duration_ms":120000},
            {"id":"TrackID0001","artist":"Quiet Garden","title":"Rain","duration_ms":165000}
        ]}),
    );
    let detail = choices
        .for_reply(
            "1. Rain · Quiet Garden\n2. Another Song · Night Parade",
            None,
            None,
            TOKEN,
        )
        .unwrap();
    assert_eq!(detail["media"][0]["id"], "TrackID0001");
}

#[test]
fn short_japanese_titles_follow_the_answer_without_matching_inside_other_titles() {
    let mut choices = results::Matches::default();
    let tracks: Vec<Value> = ["雪", "春", "Dance on Christmas", "告白", "Closer", "先へ", "春の空"]
        .iter()
        .enumerate()
        .map(|(i, title)| json!({"id":format!("TrackID{i:04}"), "title":title, "artist":"A","duration_ms":185000}))
        .collect();
    choices.record("get_charts", &json!({"top_tracks":tracks}));
    let (_, prompt) = discovery_prompts(Locale::Ja)
        .find(|(id, _)| *id == "jp_charts")
        .unwrap();
    let answer = "初雪の季節に選んだ5曲です。\n1. 春の空 · A\n2. Closer · A\n3. 告白 · A\n4. Dance on Christmas · A\n5.「春」";
    let reply = choices
        .for_reply(answer, guide::for_prompt(prompt), None, TOKEN)
        .unwrap();
    let titles: Vec<_> = reply["media"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["title"].as_str().unwrap())
        .collect();
    assert_eq!(
        titles,
        ["春の空", "Closer", "告白", "Dance on Christmas", "春"]
    );
}

#[test]
fn selecting_a_result_hides_the_search_list_for_the_rest_of_the_turn() {
    let hits = json!({"tracks": [{"id":"TrackID0001", "title":"First Song", "artist":"A","duration_ms":10000}]});
    assert_eq!(discovery::media("search_music", &hits).len(), 1);
    let mut matches = results::Matches::default();
    matches.record("search_music", &hits);
    matches.record("enqueue_tracks", &json!({"ok":true}));
    matches.record("search_music", &hits);
    assert!(matches.for_reply("Added", None, None, TOKEN).is_none());
}

#[tokio::test]
#[ignore = "manual check with a local OpenAI-compatible model and a synthetic catalog"]
async fn local_model_with_synthetic_catalog() {
    let port: u16 = std::env::var("RYTM_TEST_AI_PORT")
        .expect("local server port")
        .parse()
        .unwrap();
    let model = std::env::var("RYTM_TEST_AI_MODEL").expect("local model name");
    let settings = provider_settings(format!("http://127.0.0.1:{port}/v1"), &model, 5);
    let client = AiClient::new(Client::builder().no_proxy().build().unwrap());
    let (base, app) = spawn_fake_app().await;
    let mut failures = Vec::new();
    for (id, prompt) in discovery_prompts(Locale::Ja) {
        let start = app.recorded().len();
        let result = run_agent_loop(&client, &settings, None, &base, TOKEN, prompt, |_| {}).await;
        let routes = app.recorded()[start..]
            .iter()
            .map(|(name, _)| name.clone())
            .collect::<Vec<_>>();
        assert!(routes.iter().all(|name| matches!(
            name.as_str(),
            "state"
                | "/api/music/charts"
                | "/api/music/search"
                | "/api/youtube/search"
                | "propose-playlist"
        )));
        match result {
            Ok(output) => {
                let media = output
                    .steps
                    .last()
                    .and_then(|s| s.detail.as_ref())
                    .and_then(|detail| detail["media"].as_array())
                    .map(Vec::len)
                    .unwrap_or(0);
                let drafts = routes.iter().filter(|&v| v == "propose-playlist").count();
                println!(
                    "{id}  tools={}  hits={media}  drafts={drafts}  chars={}",
                    output.tool_calls_executed,
                    output.reply.chars().count()
                );
                if output.reply.trim().is_empty()
                    || !routes.iter().any(|name| name.starts_with("/api/"))
                    || drafts > 1
                    || (media == 0 && drafts == 0)
                {
                    println!(
                        "{id}: no usable selection from {routes:?}: {:.240}",
                        output.reply
                    );
                    failures.push(id);
                }
            }
            Err(err) => {
                println!("{id}  error={err}");
                failures.push(id);
            }
        }
    }
    assert!(
        failures.is_empty(),
        "inspect the local model's turns for {failures:?}"
    );
}

#[tokio::test]
async fn external_mcp_keeps_complete_results_while_codex_receives_compact_json() {
    let (base, _) = spawn_fake_app().await;
    let client = McpBridgeClient::new(base, TOKEN.to_string());
    let request = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{
        "name":"get_charts","arguments":{"country":"JP"}
    }});
    let full = mcp::handle_jsonrpc_request(request.clone(), &client)
        .await
        .unwrap();
    let scoped = mcp::COPILOT_RUN
        .scope(
            "check".into(),
            mcp::handle_jsonrpc_request(request, &client),
        )
        .await
        .unwrap();
    let body = |response: Value| {
        response["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let full = body(full);
    let compact = body(scoped);
    assert!(full.len() > MAX_TOOL_OUTPUT_BYTES && full.contains("artwork-bytes"));
    assert!(compact.len() < MAX_TOOL_OUTPUT_BYTES && !compact.contains("artwork-bytes"));
    let chart: Value = serde_json::from_str(&compact).unwrap();
    assert_eq!(chart["top_tracks"][0]["id"], "TrackID0000");
    assert_eq!(chart["trending_videos"][0]["id"], "VideoID0000");
}
