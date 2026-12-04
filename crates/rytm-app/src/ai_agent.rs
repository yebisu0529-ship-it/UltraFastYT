//! Multi-turn internal AI Copilot agent loop and tool execution engine for UltraFastYT.
//!
//! Translates model tool calls into local authenticated REST calls against the
//! running `rytm-server` loopback API (`X-Rytm-Token`) and enforces strict
//! secret redaction plus UTF-8-safe output truncation.

use std::collections::HashSet;
use std::time::Duration;

use reqwest::{Client, Method};
use rytm_core::{AppConfig, EqSettings, MediaSource, PlaybackSnapshot, Track};
use rytm_services::ai::{
    AiChatMessage, AiClient, AiProviderSettings, AiToolCall, AiToolSpec,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const MAX_TOOL_OUTPUT_BYTES: usize = 12 * 1024;
const MAX_STEP_DETAIL_BYTES: usize = 2 * 1024;
const LOCAL_API_TIMEOUT: Duration = Duration::from_secs(30);
const UI_COMMAND_TIMEOUT: Duration = Duration::from_secs(15);
const DEFAULT_MAX_UI_ELEMENTS: u64 = 120;

/// Real-time or recorded step emitted while [`run_agent_loop`] executes.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AiStepEvent {
    pub step: usize,
    pub kind: String,
    pub tool_name: Option<String>,
    pub summary: String,
    pub detail: Option<Value>,
}

/// Final summary returned when [`run_agent_loop`] completes.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AiRunResult {
    pub reply: String,
    pub steps: Vec<AiStepEvent>,
    pub tool_calls_executed: usize,
    pub provider: String,
    pub model: String,
}

/// Truncate `raw` to at most `max_bytes` bytes without splitting a UTF-8 codepoint.
pub fn truncate_tool_output(raw: &str, max_bytes: usize) -> String {
    if raw.len() <= max_bytes {
        return raw.to_string();
    }

    const SUFFIX: &str = "\n...[truncated]";
    if max_bytes > SUFFIX.len() {
        let mut cut = floor_char_boundary(raw, max_bytes - SUFFIX.len());
        while cut > 0 && raw.as_bytes()[cut - 1].is_ascii_whitespace() {
            cut -= 1;
        }
        let mut out = String::with_capacity(cut + SUFFIX.len());
        out.push_str(&raw[..cut]);
        out.push_str(SUFFIX);
        out
    } else {
        let cut = floor_char_boundary(raw, max_bytes);
        raw[..cut].to_string()
    }
}

fn floor_char_boundary(s: &str, max_bytes: usize) -> usize {
    let mut end = max_bytes.min(s.len());
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    end
}

fn redact_secrets(text: &str, auth_secret: Option<&str>, api_token: &str) -> String {
    let mut out = text.to_string();
    for secret in [auth_secret.unwrap_or(""), api_token] {
        let trimmed = secret.trim();
        if !trimmed.is_empty() {
            out = out.replace(trimmed, "[REDACTED]");
        }
    }
    out
}

fn sanitize_value(value: &Value, auth_secret: Option<&str>, api_token: &str) -> Value {
    match value {
        Value::String(s) => Value::String(redact_secrets(s, auth_secret, api_token)),
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| sanitize_value(item, auth_secret, api_token))
                .collect(),
        ),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(k, v)| (k.clone(), sanitize_value(v, auth_secret, api_token)))
                .collect(),
        ),
        other => other.clone(),
    }
}

fn summarize_detail_value(value: &Value, auth_secret: Option<&str>, api_token: &str) -> Value {
    let sanitized = sanitize_value(value, auth_secret, api_token);
    let raw = serde_json::to_string(&sanitized).unwrap_or_default();
    if raw.len() <= MAX_STEP_DETAIL_BYTES {
        sanitized
    } else {
        json!({
            "truncated": true,
            "preview": truncate_tool_output(&raw, MAX_STEP_DETAIL_BYTES),
        })
    }
}

/// System prompt instructing the AI how to operate UltraFastYT reliably.
pub fn build_system_prompt() -> String {
    [
        "You are the UltraFastYT built-in AI Copilot controlling a dual-axis Rust desktop player (YouTube Music audio axis and YouTube Cinema video axis).",
        "",
        "Core operating rules:",
        "1. Playlists (YouTube Music cloud & local): When asked to build a playlist from a mood, artist, genre, or topic prompt, first search real tracks with `search_music` or `get_charts`, collect concrete `video_ids`, and call `create_playlist` with those `video_ids`. Use `target: \"youtube_cloud\"` when the user asks for a YouTube / cloud playlist and the account is signed in; if the account is signed out, explain that clearly (or offer/use `target: \"local\"` if appropriate) instead of pretending a cloud playlist was created.",
        "2. Browser-Use UI control: When asked to inspect or drive the app UI (navigation tabs, visual cards, queue/AI drawers, custom theme studio, etc.), follow the Browser-Use pattern: call `ui_snapshot` to read visible interactive elements and their `ref` IDs, call `ui_act` (`click`, `type`, `select`, `scroll`, `navigate`, `wait`), and verify the resulting UI state.",
        "3. Playback, EQ & themes: Use `play_music`, `play_youtube_video`, `control_playback`, `get_player_state`, `set_eq`, and `set_theme` directly rather than guessing state.",
        "4. Accuracy & security: Never fabricate track IDs, playlist IDs, or tool results. Never expose API keys, OAuth tokens, or session tokens. Reply concisely in the user's language with what was actually executed.",
    ]
    .join("\n")
}

/// Focused tool schemas exposed to the AI model across music, cinema, playlists, DSP/theme, and Browser-Use UI.
pub fn agent_tool_specs() -> Vec<AiToolSpec> {
    vec![
        AiToolSpec {
            name: "search_music".to_string(),
            description: "Search the YouTube Music catalog for songs, videos, or playlists."
                .to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Search query (artist, song, mood, or genre)." },
                    "filter": {
                        "type": "string",
                        "enum": ["all", "songs", "videos", "playlists"],
                        "description": "Optional result filter; defaults to 'songs' when unspecified or 'all'."
                    }
                },
                "required": ["query"]
            }),
        },
        AiToolSpec {
            name: "search_youtube".to_string(),
            description: "Search YouTube videos for the Cinema axis.".to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "YouTube search query." },
                    "hide_shorts": { "type": "boolean", "description": "Optional override to filter Shorts." }
                },
                "required": ["query"]
            }),
        },
        AiToolSpec {
            name: "get_charts".to_string(),
            description: "Fetch YouTube Music top tracks, trending videos, and genres for a country."
                .to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "country": { "type": "string", "description": "ISO 3166-1 alpha-2 country code (e.g. 'US', 'JP'). Defaults to 'US'." }
                }
            }),
        },
        AiToolSpec {
            name: "get_lyrics".to_string(),
            description: "Fetch synced or plain lyrics for a track by its video/track ID."
                .to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "track_id": { "type": "string", "description": "YouTube Music track / video ID." },
                    "title": { "type": "string", "description": "Optional track title for fallback lookup." },
                    "artist": { "type": "string", "description": "Optional artist name for fallback lookup." },
                    "duration_ms": { "type": "integer", "description": "Optional duration in milliseconds." }
                },
                "required": ["track_id"]
            }),
        },
        AiToolSpec {
            name: "play_music".to_string(),
            description: "Play or append a track on the Music audio axis by video_id or search query."
                .to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "video_id": { "type": "string", "description": "YouTube Music track/video ID." },
                    "query": { "type": "string", "description": "Search query to resolve and play if video_id is not known." },
                    "title": { "type": "string", "description": "Optional track title metadata." },
                    "artist": { "type": "string", "description": "Optional artist metadata." },
                    "append_queue": { "type": "boolean", "description": "If true, append to Up Next queue instead of replacing playback." },
                    "position_ms": { "type": "integer", "description": "Optional start position in milliseconds." }
                }
            }),
        },
        AiToolSpec {
            name: "play_youtube_video".to_string(),
            description: "Play a video on the YouTube Cinema axis by video_id or search query."
                .to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "video_id": { "type": "string", "description": "YouTube video ID or URL." },
                    "query": { "type": "string", "description": "Search query to resolve and play if video_id is not provided." },
                    "position_ms": { "type": "integer", "description": "Optional start position in milliseconds." }
                }
            }),
        },
        AiToolSpec {
            name: "control_playback".to_string(),
            description: "Control playback state, seek position, volume/speed, queue clearing, or Music/YouTube axis switching."
                .to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["pause", "resume", "next", "prev", "seek", "volume", "clear_queue", "switch_axis"],
                        "description": "Playback control action to run."
                    },
                    "position_ms": { "type": "integer", "description": "Target seek position in ms (for action='seek')." },
                    "volume": { "type": "number", "description": "Volume 0.0..1.0 (for action='volume')." },
                    "muted": { "type": "boolean", "description": "Mute toggle (for action='volume')." },
                    "playback_rate": { "type": "number", "description": "Playback speed multiplier (for action='volume')." },
                    "axis": {
                        "type": "string",
                        "enum": ["music", "youtube"],
                        "description": "Target axis (for action='switch_axis')."
                    }
                },
                "required": ["action"]
            }),
        },
        AiToolSpec {
            name: "get_player_state".to_string(),
            description: "Get the current playback snapshot, active axis, track/video, queue, and EQ settings."
                .to_string(),
            parameters: json!({
                "type": "object",
                "properties": {}
            }),
        },
        AiToolSpec {
            name: "list_playlists".to_string(),
            description: "List local library playlists and/or signed-in YouTube Music cloud playlists plus auth status."
                .to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "target": {
                        "type": "string",
                        "enum": ["all", "local", "youtube_cloud"],
                        "description": "Which playlists to list; defaults to 'all'."
                    }
                }
            }),
        },
        AiToolSpec {
            name: "create_playlist".to_string(),
            description: "Create a local or YouTube Music cloud playlist populated with concrete video_ids or resolved search queries."
                .to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "name": { "type": "string", "description": "Playlist name / title." },
                    "description": { "type": "string", "description": "Optional playlist description." },
                    "target": {
                        "type": "string",
                        "enum": ["local", "youtube_cloud"],
                        "description": "Where to create the playlist ('local' or signed-in 'youtube_cloud'). Defaults to 'local'."
                    },
                    "privacy": {
                        "type": "string",
                        "enum": ["private", "unlisted", "public"],
                        "description": "Privacy status for youtube_cloud playlists. Defaults to 'private'."
                    },
                    "video_ids": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Concrete YouTube/YouTube Music video IDs to include."
                    },
                    "queries": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Optional search queries resolved to top tracks if video_ids are omitted or supplemented."
                    }
                },
                "required": ["name"]
            }),
        },
        AiToolSpec {
            name: "add_to_playlist".to_string(),
            description: "Add tracks (by video_ids or queries) to an existing local or YouTube Music cloud playlist."
                .to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "playlist_id": { "type": "string", "description": "Target playlist ID." },
                    "target": {
                        "type": "string",
                        "enum": ["local", "youtube_cloud"],
                        "description": "Playlist storage target; defaults to 'local'."
                    },
                    "video_ids": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Video IDs to add."
                    },
                    "queries": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Search queries resolved to top tracks."
                    }
                },
                "required": ["playlist_id"]
            }),
        },
        AiToolSpec {
            name: "remove_from_playlist".to_string(),
            description: "Remove a track from a local or YouTube Music cloud playlist."
                .to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "playlist_id": { "type": "string", "description": "Target playlist ID." },
                    "track_id": { "type": "string", "description": "Track / video ID to remove." },
                    "target": {
                        "type": "string",
                        "enum": ["local", "youtube_cloud"],
                        "description": "Playlist storage target; defaults to 'local'."
                    },
                    "set_video_id": { "type": "string", "description": "Optional YouTube setVideoId for cloud playlist removal." }
                },
                "required": ["playlist_id", "track_id"]
            }),
        },
        AiToolSpec {
            name: "set_eq".to_string(),
            description: "Update the 10-band equalizer and DSP settings (preset name, bands_db, loudness_norm, bass_boost, crossfeed, pure_direct)."
                .to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "enabled": { "type": "boolean", "description": "Enable or bypass EQ." },
                    "preset": {
                        "type": "string",
                        "description": "Named preset ('Flat', 'Harman Target', 'Audiophile Warm', 'Vocal Presence', 'Club Sub', 'Studio Monitor', 'Custom')."
                    },
                    "bands_db": {
                        "type": "array",
                        "items": { "type": "number" },
                        "description": "Optional 10-element dB array [32, 64, 125, 250, 500, 1k, 2k, 4k, 8k, 16k]."
                    },
                    "loudness_norm": { "type": "boolean" },
                    "crossfade_secs": { "type": "number" },
                    "bass_boost": { "type": "number" },
                    "pure_direct": { "type": "boolean" },
                    "true_peak_limiter": { "type": "boolean" },
                    "auto_headroom": { "type": "boolean" },
                    "crossfeed": {
                        "type": "string",
                        "enum": ["off", "default", "cmoy", "jmeier"]
                    }
                }
            }),
        },
        AiToolSpec {
            name: "set_theme".to_string(),
            description: "Switch the UI theme and optional Custom Theme Extension overrides."
                .to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "theme": {
                        "type": "string",
                        "enum": [
                            "studio-noir", "kyoto-washi", "oled-ink", "braun-atelier",
                            "mcintosh-blue", "nord-frost", "tokyo-rain", "sakura-dusk",
                            "matcha-zen", "amber-tape", "swiss-gallery", "catppuccin-mocha"
                        ],
                        "description": "Canonical theme ID."
                    },
                    "ui_density": {
                        "type": "string",
                        "enum": ["compact", "standard", "comfortable"]
                    },
                    "album_art_adaptive_tint": { "type": "boolean" },
                    "custom_theme": {
                        "type": "object",
                        "description": "Optional Custom Theme Extension fields (enabled, accent_hex, accent_secondary_hex, canvas_hex, surface_alpha, wallpaper_alpha, wallpaper_blur_px, wallpaper_fit, custom_css)."
                    }
                }
            }),
        },
        AiToolSpec {
            name: "ui_snapshot".to_string(),
            description: "Inspect the live Browser-Use DOM tree of visible interactive controls, active axis/view, and now-playing bar."
                .to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "max_elements": {
                        "type": "integer",
                        "description": "Maximum interactive elements to return (1..500, default 120)."
                    }
                }
            }),
        },
        AiToolSpec {
            name: "ui_act".to_string(),
            description: "Execute a Browser-Use action against the live UI DOM (click, type, select, scroll, navigate, wait) and return the updated snapshot."
                .to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["click", "type", "select", "scroll", "navigate", "wait"],
                        "description": "UI action type."
                    },
                    "ref": { "type": ["integer", "string"], "description": "Element ref number from ui_snapshot." },
                    "selector": { "type": "string", "description": "Optional CSS selector fallback." },
                    "match_text": { "type": "string", "description": "Optional visible text/label match for click." },
                    "text": { "type": "string", "description": "Text to enter (for type) or match." },
                    "submit": { "type": "boolean", "description": "Press Enter / submit form after typing." },
                    "value": { "type": "string", "description": "Option value (for select)." },
                    "label": { "type": "string", "description": "Option label (for select)." },
                    "axis": { "type": "string", "enum": ["music", "youtube"], "description": "Target axis (for navigate)." },
                    "view": { "type": "string", "description": "Target view/tab name (for navigate)." },
                    "target": { "type": "string", "description": "Scroll container CSS selector (for scroll)." },
                    "delta_y": { "type": "number", "description": "Vertical scroll delta in px (for scroll)." },
                    "delta_x": { "type": "number", "description": "Horizontal scroll delta in px (for scroll)." },
                    "to": { "type": "string", "enum": ["top", "bottom"], "description": "Scroll shortcut (for scroll)." },
                    "ms": { "type": "integer", "description": "Wait duration in ms (0..5000, for wait)." }
                },
                "required": ["action"]
            }),
        },
    ]
}

/// Run the multi-turn AI agent loop against `client`, executing tool calls against `base_url`.
pub async fn run_agent_loop<F>(
    client: &AiClient,
    settings: &AiProviderSettings,
    auth_secret: Option<&str>,
    base_url: &str,
    api_token: &str,
    user_prompt: &str,
    mut on_step: F,
) -> Result<AiRunResult, String>
where
    F: FnMut(AiStepEvent) + Send,
{
    let trimmed_prompt = user_prompt.trim();
    if trimmed_prompt.is_empty() {
        return Err("user prompt cannot be empty".to_string());
    }
    let normalized_base = base_url.trim().trim_end_matches('/');
    if normalized_base.is_empty() {
        return Err("local server base_url cannot be empty".to_string());
    }

    let local_http = Client::builder()
        .timeout(LOCAL_API_TIMEOUT)
        .no_proxy()
        .build()
        .map_err(|e| format!("failed to build local API HTTP client: {e}"))?;

    let max_steps = settings.max_steps.clamp(1, 16);
    let tools = agent_tool_specs();
    let mut messages = vec![
        AiChatMessage::system(build_system_prompt()),
        AiChatMessage::user(trimmed_prompt),
    ];
    let mut steps = Vec::new();
    let mut tool_calls_executed = 0usize;
    let mut last_assistant_text = String::new();

    for step in 1..=max_steps {
        let turn = client
            .chat_with_tools(settings, auth_secret, &messages, &tools)
            .await
            .map_err(|e| redact_secrets(&e.to_string(), auth_secret, api_token))?;

        if !turn.content.trim().is_empty() {
            last_assistant_text = redact_secrets(turn.content.trim(), auth_secret, api_token);
        }

        if turn.tool_calls.is_empty() {
            let reply = if turn.content.trim().is_empty() {
                "Done.".to_string()
            } else {
                redact_secrets(turn.content.trim(), auth_secret, api_token)
            };
            emit_step(
                &mut steps,
                &mut on_step,
                AiStepEvent {
                    step,
                    kind: "final".to_string(),
                    tool_name: None,
                    summary: truncate_tool_output(&reply, 240),
                    detail: None,
                },
            );
            return Ok(AiRunResult {
                reply,
                steps,
                tool_calls_executed,
                provider: settings.provider.key().to_string(),
                model: settings.model.clone(),
            });
        }

        messages.push(AiChatMessage::assistant_tool_calls(
            turn.content.clone(),
            turn.tool_calls.clone(),
        ));

        for call in &turn.tool_calls {
            emit_step(
                &mut steps,
                &mut on_step,
                AiStepEvent {
                    step,
                    kind: "tool_start".to_string(),
                    tool_name: Some(call.name.clone()),
                    summary: format!("Running {}", call.name),
                    detail: Some(summarize_detail_value(
                        &call.arguments,
                        auth_secret,
                        api_token,
                    )),
                },
            );

            let outcome = execute_tool_call(
                &local_http,
                normalized_base,
                api_token,
                call,
            )
            .await;

            let (raw_tool_json, summary, detail_val) = match outcome {
                Ok(val) => {
                    let serialized = serde_json::to_string(&val).unwrap_or_else(|_| "{}".to_string());
                    let summary = format!("{} completed", call.name);
                    let detail = summarize_detail_value(&val, auth_secret, api_token);
                    (serialized, summary, detail)
                }
                Err(err_msg) => {
                    let clean_err = redact_secrets(&err_msg, auth_secret, api_token);
                    let err_val = json!({ "ok": false, "error": clean_err });
                    let serialized = err_val.to_string();
                    let summary = format!("{} failed: {}", call.name, truncate_tool_output(&clean_err, 140));
                    (serialized, summary, err_val)
                }
            };

            let safe_redacted = redact_secrets(&raw_tool_json, auth_secret, api_token);
            let truncated_for_model = truncate_tool_output(&safe_redacted, MAX_TOOL_OUTPUT_BYTES);

            emit_step(
                &mut steps,
                &mut on_step,
                AiStepEvent {
                    step,
                    kind: "tool_result".to_string(),
                    tool_name: Some(call.name.clone()),
                    summary,
                    detail: Some(detail_val),
                },
            );

            messages.push(AiChatMessage::tool_result(
                &call.id,
                &call.name,
                truncated_for_model,
            ));
            tool_calls_executed += 1;
        }
    }

    let reply = if last_assistant_text.is_empty() {
        format!(
            "Reached maximum step limit ({max_steps}) after executing {tool_calls_executed} tool call(s)."
        )
    } else {
        last_assistant_text
    };
    emit_step(
        &mut steps,
        &mut on_step,
        AiStepEvent {
            step: max_steps,
            kind: "final".to_string(),
            tool_name: None,
            summary: truncate_tool_output(&reply, 240),
            detail: None,
        },
    );

    Ok(AiRunResult {
        reply,
        steps,
        tool_calls_executed,
        provider: settings.provider.key().to_string(),
        model: settings.model.clone(),
    })
}

fn emit_step<F>(steps: &mut Vec<AiStepEvent>, on_step: &mut F, event: AiStepEvent)
where
    F: FnMut(AiStepEvent),
{
    steps.push(event.clone());
    on_step(event);
}

async fn execute_tool_call(
    http: &Client,
    base_url: &str,
    api_token: &str,
    call: &AiToolCall,
) -> Result<Value, String> {
    let args = &call.arguments;
    match call.name.as_str() {
        "search_music" => {
            let query = req_str(args, "query")?;
            let filter = opt_str(args, "filter").unwrap_or("all");
            local_request(
                http,
                Method::GET,
                &format!("{base_url}/api/music/search"),
                api_token,
                &[("q", query), ("filter", filter)],
                None,
                LOCAL_API_TIMEOUT,
            )
            .await
        }
        "search_youtube" => {
            let query = req_str(args, "query")?;
            let mut params: Vec<(&str, String)> = vec![("q", query.to_string())];
            if let Some(hide_shorts) = args.get("hide_shorts").and_then(Value::as_bool) {
                params.push(("hide_shorts", hide_shorts.to_string()));
            }
            let param_refs: Vec<(&str, &str)> =
                params.iter().map(|(k, v)| (*k, v.as_str())).collect();
            local_request(
                http,
                Method::GET,
                &format!("{base_url}/api/youtube/search"),
                api_token,
                &param_refs,
                None,
                LOCAL_API_TIMEOUT,
            )
            .await
        }
        "get_charts" => {
            let country = opt_str(args, "country").unwrap_or("US");
            local_request(
                http,
                Method::GET,
                &format!("{base_url}/api/music/charts"),
                api_token,
                &[("country", country)],
                None,
                LOCAL_API_TIMEOUT,
            )
            .await
        }
        "get_lyrics" => {
            let track_id = req_str(args, "track_id")?;
            let encoded_id = encode_path_segment(track_id);
            let mut params: Vec<(&str, String)> = Vec::new();
            if let Some(title) = opt_str(args, "title") {
                params.push(("title", title.to_string()));
            }
            if let Some(artist) = opt_str(args, "artist") {
                params.push(("artist", artist.to_string()));
            }
            if let Some(duration_ms) = args.get("duration_ms").and_then(Value::as_u64) {
                params.push(("duration_ms", duration_ms.to_string()));
            }
            let param_refs: Vec<(&str, &str)> =
                params.iter().map(|(k, v)| (*k, v.as_str())).collect();
            local_request(
                http,
                Method::GET,
                &format!("{base_url}/api/lyrics/{encoded_id}"),
                api_token,
                &param_refs,
                None,
                LOCAL_API_TIMEOUT,
            )
            .await
        }
        "play_music" => execute_play_music(http, base_url, api_token, args).await,
        "play_youtube_video" => execute_play_youtube(http, base_url, api_token, args).await,
        "control_playback" => execute_control_playback(http, base_url, api_token, args).await,
        "get_player_state" => {
            local_request(
                http,
                Method::GET,
                &format!("{base_url}/api/player/state"),
                api_token,
                &[],
                None,
                LOCAL_API_TIMEOUT,
            )
            .await
        }
        "list_playlists" => execute_list_playlists(http, base_url, api_token, args).await,
        "create_playlist" => execute_create_playlist(http, base_url, api_token, args).await,
        "add_to_playlist" => execute_add_to_playlist(http, base_url, api_token, args).await,
        "remove_from_playlist" => {
            execute_remove_from_playlist(http, base_url, api_token, args).await
        }
        "set_eq" => execute_set_eq(http, base_url, api_token, args).await,
        "set_theme" => execute_set_theme(http, base_url, api_token, args).await,
        "ui_snapshot" => {
            let max_elements = args
                .get("max_elements")
                .and_then(Value::as_u64)
                .unwrap_or(DEFAULT_MAX_UI_ELEMENTS)
                .clamp(1, 500);
            let body = json!({
                "action": {
                    "type": "snapshot",
                    "maxElements": max_elements,
                }
            });
            local_request(
                http,
                Method::POST,
                &format!("{base_url}/api/ui/command"),
                api_token,
                &[],
                Some(body),
                UI_COMMAND_TIMEOUT,
            )
            .await
        }
        "ui_act" => execute_ui_act(http, base_url, api_token, args).await,
        unknown => Err(format!("unknown tool '{unknown}'")),
    }
}

async fn execute_play_music(
    http: &Client,
    base_url: &str,
    api_token: &str,
    args: &Value,
) -> Result<Value, String> {
    let append_queue = args.get("append_queue").and_then(Value::as_bool);
    let position_ms = args.get("position_ms").and_then(Value::as_u64);

    let mut payload = serde_json::Map::new();
    payload.insert("axis".to_string(), json!("music"));
    if let Some(append) = append_queue {
        payload.insert("append_queue".to_string(), json!(append));
    }
    if let Some(pos) = position_ms {
        payload.insert("position_ms".to_string(), json!(pos));
    }

    if let Some(video_id) = opt_str(args, "video_id") {
        if let Some(title) = opt_str(args, "title") {
            let track = Track {
                id: video_id.to_string(),
                title: title.to_string(),
                artist: opt_str(args, "artist")
                    .unwrap_or("YouTube Music")
                    .to_string(),
                source: MediaSource::YouTubeMusic,
                ..Default::default()
            };
            payload.insert(
                "track".to_string(),
                serde_json::to_value(track).map_err(|e| e.to_string())?,
            );
        } else {
            payload.insert("video_id".to_string(), json!(video_id));
        }
    } else if let Some(query) = opt_str(args, "query") {
        let track = search_first_music_track(http, base_url, api_token, query)
            .await?
            .ok_or_else(|| format!("no music track found for query '{query}'"))?;
        payload.insert(
            "track".to_string(),
            serde_json::to_value(track).map_err(|e| e.to_string())?,
        );
    } else {
        return Err("play_music requires 'video_id' or 'query'".to_string());
    }

    local_request(
        http,
        Method::POST,
        &format!("{base_url}/api/player/play"),
        api_token,
        &[],
        Some(Value::Object(payload)),
        LOCAL_API_TIMEOUT,
    )
    .await
}

async fn execute_play_youtube(
    http: &Client,
    base_url: &str,
    api_token: &str,
    args: &Value,
) -> Result<Value, String> {
    let position_ms = args.get("position_ms").and_then(Value::as_u64);
    let mut payload = serde_json::Map::new();
    payload.insert("axis".to_string(), json!("youtube"));
    if let Some(pos) = position_ms {
        payload.insert("position_ms".to_string(), json!(pos));
    }

    if let Some(video_id) = opt_str(args, "video_id") {
        payload.insert("video_id".to_string(), json!(video_id));
    } else if let Some(query) = opt_str(args, "query") {
        let search_res = local_request(
            http,
            Method::GET,
            &format!("{base_url}/api/youtube/search"),
            api_token,
            &[("q", query)],
            None,
            LOCAL_API_TIMEOUT,
        )
        .await?;
        let first_video = search_res
            .get("items")
            .and_then(Value::as_array)
            .and_then(|arr| arr.first())
            .cloned()
            .ok_or_else(|| format!("no YouTube video found for query '{query}'"))?;
        payload.insert("video".to_string(), first_video);
    } else {
        return Err("play_youtube_video requires 'video_id' or 'query'".to_string());
    }

    local_request(
        http,
        Method::POST,
        &format!("{base_url}/api/player/play"),
        api_token,
        &[],
        Some(Value::Object(payload)),
        LOCAL_API_TIMEOUT,
    )
    .await
}

async fn execute_control_playback(
    http: &Client,
    base_url: &str,
    api_token: &str,
    args: &Value,
) -> Result<Value, String> {
    let action = req_str(args, "action")?;
    match action {
        "pause" => {
            local_request(
                http,
                Method::POST,
                &format!("{base_url}/api/player/pause"),
                api_token,
                &[],
                None,
                LOCAL_API_TIMEOUT,
            )
            .await
        }
        "resume" => {
            local_request(
                http,
                Method::POST,
                &format!("{base_url}/api/player/resume"),
                api_token,
                &[],
                None,
                LOCAL_API_TIMEOUT,
            )
            .await
        }
        "next" => {
            local_request(
                http,
                Method::POST,
                &format!("{base_url}/api/player/next"),
                api_token,
                &[],
                None,
                LOCAL_API_TIMEOUT,
            )
            .await
        }
        "prev" => {
            local_request(
                http,
                Method::POST,
                &format!("{base_url}/api/player/prev"),
                api_token,
                &[],
                None,
                LOCAL_API_TIMEOUT,
            )
            .await
        }
        "seek" => {
            let position_ms = args
                .get("position_ms")
                .and_then(Value::as_u64)
                .ok_or_else(|| "control_playback(action='seek') requires 'position_ms'".to_string())?;
            local_request(
                http,
                Method::POST,
                &format!("{base_url}/api/player/seek"),
                api_token,
                &[],
                Some(json!({ "position_ms": position_ms })),
                LOCAL_API_TIMEOUT,
            )
            .await
        }
        "volume" => {
            let mut body = serde_json::Map::new();
            if let Some(vol) = args.get("volume").and_then(Value::as_f64) {
                body.insert("volume".to_string(), json!(vol));
            }
            if let Some(muted) = args.get("muted").and_then(Value::as_bool) {
                body.insert("muted".to_string(), json!(muted));
            }
            if let Some(rate) = args.get("playback_rate").and_then(Value::as_f64) {
                body.insert("playback_rate".to_string(), json!(rate));
            }
            if body.is_empty() {
                return Err(
                    "control_playback(action='volume') requires at least one of volume, muted, playback_rate"
                        .to_string(),
                );
            }
            local_request(
                http,
                Method::POST,
                &format!("{base_url}/api/player/volume"),
                api_token,
                &[],
                Some(Value::Object(body)),
                LOCAL_API_TIMEOUT,
            )
            .await
        }
        "clear_queue" => {
            local_request(
                http,
                Method::DELETE,
                &format!("{base_url}/api/player/queue"),
                api_token,
                &[],
                None,
                LOCAL_API_TIMEOUT,
            )
            .await
        }
        "switch_axis" => {
            let axis = req_str(args, "axis")?;
            local_request(
                http,
                Method::POST,
                &format!("{base_url}/api/axis"),
                api_token,
                &[],
                Some(json!({ "axis": axis })),
                LOCAL_API_TIMEOUT,
            )
            .await
        }
        other => Err(format!("unsupported playback action '{other}'")),
    }
}

async fn execute_list_playlists(
    http: &Client,
    base_url: &str,
    api_token: &str,
    args: &Value,
) -> Result<Value, String> {
    let target = opt_str(args, "target").unwrap_or("all");
    let mut out = serde_json::Map::new();

    if matches!(target, "all" | "local") {
        let local = local_request(
            http,
            Method::GET,
            &format!("{base_url}/api/library/playlists"),
            api_token,
            &[],
            None,
            LOCAL_API_TIMEOUT,
        )
        .await?;
        out.insert(
            "local_playlists".to_string(),
            local.get("playlists").cloned().unwrap_or(local),
        );
    }

    if matches!(target, "all" | "youtube_cloud") {
        let auth = local_request(
            http,
            Method::GET,
            &format!("{base_url}/api/auth/status"),
            api_token,
            &[],
            None,
            LOCAL_API_TIMEOUT,
        )
        .await;
        let signed_in = auth
            .as_ref()
            .ok()
            .and_then(|v| v.get("signed_in"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if let Ok(auth_val) = auth {
            out.insert("auth_status".to_string(), auth_val);
        }
        if signed_in {
            match local_request(
                http,
                Method::GET,
                &format!("{base_url}/api/music/cloud/playlists"),
                api_token,
                &[],
                None,
                LOCAL_API_TIMEOUT,
            )
            .await
            {
                Ok(cloud) => {
                    out.insert(
                        "youtube_cloud_playlists".to_string(),
                        cloud.get("playlists").cloned().unwrap_or(cloud),
                    );
                }
                Err(err) => {
                    out.insert("youtube_cloud_error".to_string(), json!(err));
                }
            }
        } else {
            out.insert("youtube_cloud_playlists".to_string(), json!([]));
        }
    }

    Ok(Value::Object(out))
}

async fn execute_create_playlist(
    http: &Client,
    base_url: &str,
    api_token: &str,
    args: &Value,
) -> Result<Value, String> {
    let name = req_str(args, "name")?;
    let description = opt_str(args, "description").map(ToString::to_string);
    let target = opt_str(args, "target").unwrap_or("local");
    let privacy = opt_str(args, "privacy").unwrap_or("private");
    let raw_video_ids = string_array_arg(args, "video_ids");
    let queries = string_array_arg(args, "queries");

    let resolved_tracks = resolve_tracks(http, base_url, api_token, &raw_video_ids, &queries).await?;

    match target {
        "youtube_cloud" => {
            let auth = local_request(
                http,
                Method::GET,
                &format!("{base_url}/api/auth/status"),
                api_token,
                &[],
                None,
                LOCAL_API_TIMEOUT,
            )
            .await?;
            let signed_in = auth
                .get("signed_in")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if !signed_in {
                return Ok(json!({
                    "ok": false,
                    "target": "youtube_cloud",
                    "signed_in": false,
                    "error": "Account is not signed in to YouTube Music. Please sign in first, or create a 'local' playlist instead."
                }));
            }

            let video_ids: Vec<String> = resolved_tracks.into_iter().map(|t| t.id).collect();
            let body = json!({
                "title": name,
                "description": description.unwrap_or_default(),
                "privacy": normalize_privacy(privacy),
                "video_ids": video_ids,
            });
            local_request(
                http,
                Method::POST,
                &format!("{base_url}/api/music/cloud/playlists"),
                api_token,
                &[],
                Some(body),
                LOCAL_API_TIMEOUT,
            )
            .await
        }
        "local" => {
            let body = json!({
                "name": name,
                "description": description,
                "tracks": resolved_tracks,
            });
            local_request(
                http,
                Method::POST,
                &format!("{base_url}/api/library/playlists"),
                api_token,
                &[],
                Some(body),
                LOCAL_API_TIMEOUT,
            )
            .await
        }
        other => Err(format!("unsupported playlist target '{other}'")),
    }
}

async fn execute_add_to_playlist(
    http: &Client,
    base_url: &str,
    api_token: &str,
    args: &Value,
) -> Result<Value, String> {
    let playlist_id = req_str(args, "playlist_id")?;
    let target = opt_str(args, "target").unwrap_or("local");
    let raw_video_ids = string_array_arg(args, "video_ids");
    let queries = string_array_arg(args, "queries");
    let resolved_tracks = resolve_tracks(http, base_url, api_token, &raw_video_ids, &queries).await?;
    if resolved_tracks.is_empty() {
        return Err("add_to_playlist requires non-empty 'video_ids' or 'queries'".to_string());
    }

    let encoded_pid = encode_path_segment(playlist_id);
    match target {
        "youtube_cloud" => {
            let video_ids: Vec<String> = resolved_tracks.into_iter().map(|t| t.id).collect();
            local_request(
                http,
                Method::POST,
                &format!("{base_url}/api/music/cloud/playlists/{encoded_pid}/tracks"),
                api_token,
                &[],
                Some(json!({ "video_ids": video_ids })),
                LOCAL_API_TIMEOUT,
            )
            .await
        }
        "local" => {
            let mut last_playlist = Value::Null;
            let added = resolved_tracks.len();
            for track in resolved_tracks {
                last_playlist = local_request(
                    http,
                    Method::POST,
                    &format!("{base_url}/api/library/playlists/{encoded_pid}/tracks"),
                    api_token,
                    &[],
                    Some(json!({ "track": track })),
                    LOCAL_API_TIMEOUT,
                )
                .await?;
            }
            Ok(json!({
                "ok": true,
                "added": added,
                "playlist": last_playlist,
            }))
        }
        other => Err(format!("unsupported playlist target '{other}'")),
    }
}

async fn execute_remove_from_playlist(
    http: &Client,
    base_url: &str,
    api_token: &str,
    args: &Value,
) -> Result<Value, String> {
    let playlist_id = req_str(args, "playlist_id")?;
    let track_id = req_str(args, "track_id")?;
    let target = opt_str(args, "target").unwrap_or("local");
    let encoded_pid = encode_path_segment(playlist_id);
    let encoded_tid = encode_path_segment(track_id);

    match target {
        "youtube_cloud" => {
            let mut params: Vec<(&str, &str)> = Vec::new();
            if let Some(set_id) = opt_str(args, "set_video_id") {
                params.push(("set_video_id", set_id));
            }
            local_request(
                http,
                Method::DELETE,
                &format!("{base_url}/api/music/cloud/playlists/{encoded_pid}/tracks/{encoded_tid}"),
                api_token,
                &params,
                None,
                LOCAL_API_TIMEOUT,
            )
            .await
        }
        "local" => {
            local_request(
                http,
                Method::DELETE,
                &format!("{base_url}/api/library/playlists/{encoded_pid}/tracks/{encoded_tid}"),
                api_token,
                &[],
                None,
                LOCAL_API_TIMEOUT,
            )
            .await
        }
        other => Err(format!("unsupported playlist target '{other}'")),
    }
}

async fn execute_set_eq(
    http: &Client,
    base_url: &str,
    api_token: &str,
    args: &Value,
) -> Result<Value, String> {
    let state_val = local_request(
        http,
        Method::GET,
        &format!("{base_url}/api/player/state"),
        api_token,
        &[],
        None,
        LOCAL_API_TIMEOUT,
    )
    .await?;

    let mut eq: EqSettings = serde_json::from_value::<PlaybackSnapshot>(state_val)
        .map(|snap| snap.eq)
        .unwrap_or_default();

    let explicit_bands = args
        .get("bands_db")
        .and_then(Value::as_array)
        .filter(|arr| arr.len() == 10);

    if let Some(preset) = opt_str(args, "preset") {
        eq.preset = preset.to_string();
        if explicit_bands.is_none()
            && let Some(curve) = eq_preset_bands(preset)
        {
            eq.bands_db = curve;
        }
    }
    if let Some(arr) = explicit_bands {
        for (idx, item) in arr.iter().enumerate() {
            if let Some(db) = item.as_f64() {
                eq.bands_db[idx] = (db as f32).clamp(-12.0, 12.0);
            }
        }
        if opt_str(args, "preset").is_none() {
            eq.preset = "Custom".to_string();
        }
    }
    if let Some(enabled) = args.get("enabled").and_then(Value::as_bool) {
        eq.enabled = enabled;
    }
    if let Some(norm) = args.get("loudness_norm").and_then(Value::as_bool) {
        eq.loudness_norm = norm;
    }
    if let Some(xfade) = args.get("crossfade_secs").and_then(Value::as_f64) {
        eq.crossfade_secs = (xfade as f32).clamp(0.0, 12.0);
    }
    if let Some(bass) = args.get("bass_boost").and_then(Value::as_f64) {
        eq.bass_boost = (bass as f32).clamp(0.0, 12.0);
    }
    if let Some(pure) = args.get("pure_direct").and_then(Value::as_bool) {
        eq.pure_direct = pure;
    }
    if let Some(limiter) = args.get("true_peak_limiter").and_then(Value::as_bool) {
        eq.true_peak_limiter = limiter;
    }
    if let Some(headroom) = args.get("auto_headroom").and_then(Value::as_bool) {
        eq.auto_headroom = headroom;
    }
    if let Some(crossfeed) = opt_str(args, "crossfeed") {
        eq.crossfeed = crossfeed.to_string();
    }

    let body = serde_json::to_value(&eq).map_err(|e| e.to_string())?;
    local_request(
        http,
        Method::POST,
        &format!("{base_url}/api/player/eq"),
        api_token,
        &[],
        Some(body),
        LOCAL_API_TIMEOUT,
    )
    .await
}

async fn execute_set_theme(
    http: &Client,
    base_url: &str,
    api_token: &str,
    args: &Value,
) -> Result<Value, String> {
    let settings_val = local_request(
        http,
        Method::GET,
        &format!("{base_url}/api/settings"),
        api_token,
        &[],
        None,
        LOCAL_API_TIMEOUT,
    )
    .await?;

    let mut config: AppConfig =
        serde_json::from_value(settings_val).map_err(|e| format!("invalid settings JSON: {e}"))?;

    if let Some(theme) = opt_str(args, "theme") {
        config.theme = theme.to_string();
    }
    if let Some(density) = opt_str(args, "ui_density") {
        config.ui_density = density.to_string();
    }
    if let Some(tint) = args.get("album_art_adaptive_tint").and_then(Value::as_bool) {
        config.album_art_adaptive_tint = tint;
    }
    if let Some(custom_obj) = args.get("custom_theme").and_then(Value::as_object) {
        let mut merged =
            serde_json::to_value(&config.custom_theme).map_err(|e| e.to_string())?;
        if let Some(target_map) = merged.as_object_mut() {
            for (k, v) in custom_obj {
                target_map.insert(k.clone(), v.clone());
            }
        }
        config.custom_theme = serde_json::from_value(merged)
            .map_err(|e| format!("invalid custom_theme fields: {e}"))?;
    }

    let body = serde_json::to_value(&config).map_err(|e| e.to_string())?;
    local_request(
        http,
        Method::PUT,
        &format!("{base_url}/api/settings"),
        api_token,
        &[],
        Some(body),
        LOCAL_API_TIMEOUT,
    )
    .await
}

async fn execute_ui_act(
    http: &Client,
    base_url: &str,
    api_token: &str,
    args: &Value,
) -> Result<Value, String> {
    let action_type = req_str(args, "action")?;
    let mut action = serde_json::Map::new();
    action.insert("type".to_string(), json!(action_type));

    copy_if_present(args, &mut action, "ref", "ref");
    copy_if_present(args, &mut action, "selector", "selector");
    copy_if_present(args, &mut action, "match_text", "matchText");
    copy_if_present(args, &mut action, "text", "text");
    copy_if_present(args, &mut action, "submit", "submit");
    copy_if_present(args, &mut action, "value", "value");
    copy_if_present(args, &mut action, "label", "label");
    copy_if_present(args, &mut action, "axis", "axis");
    copy_if_present(args, &mut action, "view", "view");
    copy_if_present(args, &mut action, "target", "target");
    copy_if_present(args, &mut action, "delta_y", "deltaY");
    copy_if_present(args, &mut action, "delta_x", "deltaX");
    copy_if_present(args, &mut action, "to", "to");
    copy_if_present(args, &mut action, "ms", "ms");

    local_request(
        http,
        Method::POST,
        &format!("{base_url}/api/ui/command"),
        api_token,
        &[],
        Some(json!({ "action": Value::Object(action) })),
        UI_COMMAND_TIMEOUT,
    )
    .await
}

async fn search_first_music_track(
    http: &Client,
    base_url: &str,
    api_token: &str,
    query: &str,
) -> Result<Option<Track>, String> {
    let res = local_request(
        http,
        Method::GET,
        &format!("{base_url}/api/music/search"),
        api_token,
        &[("q", query), ("filter", "songs")],
        None,
        LOCAL_API_TIMEOUT,
    )
    .await?;

    let tracks = res
        .get("tracks")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for item in tracks {
        if let Ok(track) = serde_json::from_value::<Track>(item)
            && !track.id.trim().is_empty()
        {
            return Ok(Some(track));
        }
    }
    Ok(None)
}

async fn resolve_tracks(
    http: &Client,
    base_url: &str,
    api_token: &str,
    video_ids: &[String],
    queries: &[String],
) -> Result<Vec<Track>, String> {
    let mut seen = HashSet::new();
    let mut tracks = Vec::new();

    for raw_id in video_ids {
        let id = raw_id.trim();
        if id.is_empty() || !seen.insert(id.to_string()) {
            continue;
        }
        tracks.push(Track {
            id: id.to_string(),
            title: id.to_string(),
            artist: "YouTube Music".to_string(),
            source: MediaSource::YouTubeMusic,
            ..Default::default()
        });
    }

    for query in queries {
        let q = query.trim();
        if q.is_empty() {
            continue;
        }
        if let Some(track) = search_first_music_track(http, base_url, api_token, q).await?
            && seen.insert(track.id.clone())
        {
            tracks.push(track);
        }
    }

    Ok(tracks)
}

async fn local_request(
    http: &Client,
    method: Method,
    url: &str,
    api_token: &str,
    query: &[(&str, &str)],
    json_body: Option<Value>,
    timeout: Duration,
) -> Result<Value, String> {
    let mut req = http
        .request(method, url)
        .timeout(timeout)
        .header("X-Rytm-Token", api_token);
    if !query.is_empty() {
        req = req.query(query);
    }
    if let Some(body) = json_body {
        req = req.json(&body);
    }

    let response = req
        .send()
        .await
        .map_err(|e| format!("local API request failed: {e}"))?;
    let status = response.status();
    let text = response
        .text()
        .await
        .map_err(|e| format!("failed reading local API response: {e}"))?;

    if !status.is_success() {
        let detail = serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|v| v.get("error").and_then(Value::as_str).map(ToString::to_string))
            .unwrap_or_else(|| truncate_tool_output(&text, 400));
        return Err(format!("HTTP {}: {detail}", status.as_u16()));
    }

    if text.trim().is_empty() {
        return Ok(json!({ "ok": true }));
    }
    serde_json::from_str::<Value>(&text)
        .or_else(|_| Ok(json!({ "raw": text })))
}

fn req_str<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    opt_str(args, key).ok_or_else(|| format!("missing required string argument '{key}'"))
}

fn opt_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn string_array_arg(args: &Value, key: &str) -> Vec<String> {
    args.get(key)
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn copy_if_present(
    src: &Value,
    dst: &mut serde_json::Map<String, Value>,
    src_key: &str,
    dst_key: &str,
) {
    if let Some(val) = src.get(src_key)
        && !val.is_null()
    {
        dst.insert(dst_key.to_string(), val.clone());
    }
}

fn normalize_privacy(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "public" => "public",
        "unlisted" => "unlisted",
        _ => "private",
    }
}

fn eq_preset_bands(name: &str) -> Option<[f32; 10]> {
    match name.trim().to_ascii_lowercase().as_str() {
        "flat" => Some([0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
        "harman target" => Some([3.5, 2.5, 1.0, -0.5, -0.5, 0.0, 1.0, 2.2, 2.5, 1.0]),
        "audiophile warm" => Some([2.2, 2.8, 1.6, 0.4, -0.4, 0.2, 1.2, 1.8, 1.4, 0.8]),
        "vocal presence" => Some([-1.0, -0.5, 0.2, 1.4, 2.8, 3.4, 2.6, 1.2, 0.4, 0.0]),
        "club sub" => Some([5.8, 4.6, 2.4, 0.4, -1.2, -0.6, 0.8, 1.8, 2.6, 2.0]),
        "studio monitor" => Some([0.6, 0.4, 0.0, -0.2, 0.0, 0.2, 0.6, 0.8, 0.5, 0.3]),
        _ => None,
    }
}

fn encode_path_segment(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for byte in raw.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            use std::fmt::Write as _;
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use rytm_services::ai::AiProviderKind;
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio::net::TcpListener;

    #[test]
    fn agent_tool_specs_have_unique_names_and_valid_schemas() {
        let specs = agent_tool_specs();
        let mut names = HashSet::new();
        for spec in &specs {
            assert!(!spec.name.trim().is_empty(), "tool name must not be empty");
            assert!(
                names.insert(spec.name.clone()),
                "duplicate tool name: {}",
                spec.name
            );
            assert!(
                !spec.description.trim().is_empty(),
                "tool {} missing description",
                spec.name
            );
            assert_eq!(
                spec.parameters["type"], "object",
                "tool {} parameters must have type=object",
                spec.name
            );
            assert!(
                spec.parameters["properties"].is_object(),
                "tool {} parameters must define properties",
                spec.name
            );
        }

        for expected in [
            "search_music",
            "search_youtube",
            "get_charts",
            "get_lyrics",
            "play_music",
            "play_youtube_video",
            "control_playback",
            "get_player_state",
            "list_playlists",
            "create_playlist",
            "add_to_playlist",
            "remove_from_playlist",
            "set_eq",
            "set_theme",
            "ui_snapshot",
            "ui_act",
        ] {
            assert!(names.contains(expected), "missing expected tool: {expected}");
        }

        let create_pl = specs
            .iter()
            .find(|s| s.name == "create_playlist")
            .expect("create_playlist spec");
        let props = &create_pl.parameters["properties"];
        assert!(props.get("target").is_some());
        assert!(props.get("privacy").is_some());
        assert!(props.get("video_ids").is_some());
        assert!(props.get("queries").is_some());
    }

    #[test]
    fn truncate_tool_output_respects_utf8_boundaries_for_japanese_text() {
        let jp = "日本語のマルチバイト文字列テスト：東京の夜とジャズプレイリスト🎵✨";
        assert_eq!(truncate_tool_output(jp, jp.len()), jp);
        assert_eq!(truncate_tool_output(jp, jp.len() + 64), jp);

        for limit in 0..=jp.len() {
            let truncated = truncate_tool_output(jp, limit);
            assert!(
                truncated.len() <= limit,
                "truncated length {} exceeded limit {}",
                truncated.len(),
                limit
            );
            assert!(std::str::from_utf8(truncated.as_bytes()).is_ok());
        }
    }

    #[test]
    fn system_prompt_includes_playlist_and_browser_use_guidance_without_secrets() {
        let prompt = build_system_prompt();
        assert!(prompt.contains("search_music"));
        assert!(prompt.contains("get_charts"));
        assert!(prompt.contains("create_playlist"));
        assert!(prompt.contains("youtube_cloud"));
        assert!(prompt.contains("ui_snapshot"));
        assert!(prompt.contains("ui_act"));
        assert!(!prompt.contains("X-Rytm-Token"));
        assert!(!prompt.contains("sk-"));
    }

    #[test]
    fn redact_secrets_strips_tokens_from_strings_and_details() {
        let auth = "sk-secret-provider-key";
        let api_tok = "rytm-local-session-token";
        let detail = json!({
            "msg": format!("used {auth} and {api_tok}"),
            "nested": [api_tok]
        });
        let sanitized = summarize_detail_value(&detail, Some(auth), api_tok);
        let serialized = sanitized.to_string();
        assert!(!serialized.contains(auth));
        assert!(!serialized.contains(api_tok));
        assert!(serialized.contains("[REDACTED]"));
    }

    async fn spawn_mock_http(routes: Vec<(u16, String)>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock listener");
        let port = listener.local_addr().expect("local addr").port();
        tokio::spawn(async move {
            for (status, body) in routes {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let mut raw = Vec::new();
                let mut buf = [0u8; 8192];
                let mut header_end = None;
                let mut content_len = 0usize;
                loop {
                    let Ok(n) = stream.read(&mut buf).await else {
                        break;
                    };
                    if n == 0 {
                        break;
                    }
                    raw.extend_from_slice(&buf[..n]);
                    if header_end.is_none()
                        && let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n")
                    {
                        let end = pos + 4;
                        header_end = Some(end);
                        let head = String::from_utf8_lossy(&raw[..end]);
                        content_len = head
                            .lines()
                            .find_map(|line| {
                                let (k, v) = line.split_once(':')?;
                                k.trim()
                                    .eq_ignore_ascii_case("content-length")
                                    .then(|| v.trim().parse::<usize>().ok())
                                    .flatten()
                            })
                            .unwrap_or(0);
                    }
                    if let Some(end) = header_end
                        && raw.len() >= end + content_len
                    {
                        break;
                    }
                }
                let resp = format!(
                    "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
                let _ = stream.shutdown().await;
            }
        });
        format!("http://127.0.0.1:{port}")
    }

    #[tokio::test]
    async fn run_agent_loop_executes_tool_calls_and_redacts_secrets() {
        let auth_secret = "sk-very-secret-key-123";
        let api_token = "local-rytm-token-999";

        let ai_base = spawn_mock_http(vec![
            (
                200,
                json!({
                    "choices": [{
                        "finish_reason": "tool_calls",
                        "message": {
                            "role": "assistant",
                            "content": "",
                            "tool_calls": [{
                                "id": "call_1",
                                "type": "function",
                                "function": {
                                    "name": "get_player_state",
                                    "arguments": "{}"
                                }
                            }]
                        }
                    }]
                })
                .to_string(),
            ),
            (
                200,
                json!({
                    "choices": [{
                        "finish_reason": "stop",
                        "message": {
                            "role": "assistant",
                            "content": "Playback is stopped on the music axis."
                        }
                    }]
                })
                .to_string(),
            ),
        ])
        .await;

        let local_base = spawn_mock_http(vec![(
            200,
            json!({
                "axis": "music",
                "status": { "state": "stopped" },
                "echo_token_leak_guard": api_token
            })
            .to_string(),
        )])
        .await;

        let client = AiClient::new(Client::new());
        let settings = AiProviderSettings {
            provider: AiProviderKind::OpenAiApi,
            model: "gpt-4.1-mini".to_string(),
            base_url: Some(format!("{ai_base}/v1")),
            max_steps: 4,
            confirm_destructive: false,
            ..Default::default()
        };

        let mut streamed_events = Vec::new();
        let result = run_agent_loop(
            &client,
            &settings,
            Some(auth_secret),
            &local_base,
            api_token,
            "Check current playback state",
            |ev| streamed_events.push(ev),
        )
        .await
        .expect("agent loop completes");

        assert_eq!(result.tool_calls_executed, 1);
        assert_eq!(result.provider, "openai_api");
        assert_eq!(result.model, "gpt-4.1-mini");
        assert_eq!(result.reply, "Playback is stopped on the music axis.");
        assert_eq!(result.steps.len(), 3);
        assert_eq!(result.steps[0].kind, "tool_start");
        assert_eq!(result.steps[1].kind, "tool_result");
        assert_eq!(result.steps[2].kind, "final");
        assert_eq!(streamed_events, result.steps);

        let all_json = serde_json::to_string(&result).expect("serialize result");
        assert!(!all_json.contains(auth_secret));
        assert!(!all_json.contains(api_token));
    }
}
