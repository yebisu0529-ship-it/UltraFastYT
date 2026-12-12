//! Multi-turn internal AI Copilot agent loop and tool execution engine for UltraFastYT.
//!
//! Translates model tool calls into local authenticated REST calls against the
//! running `rytm-server` loopback API (`X-Rytm-Token`) and enforces strict
//! secret redaction plus UTF-8-safe output truncation.

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
pub(crate) mod discovery;
mod guide;
mod results;

use reqwest::{Client, Method};
use rytm_core::{AppConfig, CANONICAL_THEMES, EqSettings, MediaSource, PlaybackSnapshot, Track};
use rytm_services::ai::{
    AiChatMessage, AiClient, AiProviderSettings, AiToolCall, AiToolSpec,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::process::{Child, Command};

use crate::mcp::{self, McpBridgeClient, ToolError};

const MAX_TOOL_OUTPUT_BYTES: usize = 12 * 1024;
const MAX_STEP_DETAIL_BYTES: usize = 2 * 1024;
const LOCAL_API_TIMEOUT: Duration = Duration::from_secs(30);
const CODEX_STATUS_TIMEOUT: Duration = Duration::from_secs(10);
const CODEX_EXEC_TIMEOUT: Duration = Duration::from_secs(180);
const HEADLESS_TOOLS: &str = "Operate headlessly using only direct UltraFastYT tools: search_music, enqueue_tracks, play_music, search_youtube, play_youtube_video, control_playback, get_player_state, get_charts, get_lyrics, list_playlists, propose_playlist, create_playlist, add_to_playlist, remove_from_playlist, delete_playlist, copilot_action, set_eq, and set_theme.";
const QUEUE_GUIDANCE: &str = "For a draft using the existing queue, history, likes, album or artist on this device, use copilot_action directly. Examples: queue_unique drafts a deduplicated queue as a card (重複を省いて選曲), queue_report only counts duplicates and time (残り時間), focus_25 drafts a 25-minute mix. Drafts never change the queue. For discovery beyond this device search real tracks with search_music or get_charts, then call propose_playlist with concrete video_ids for an interactive Approve & Play card. Only use target youtube_cloud when explicitly requested. For a fresh queue that starts immediately use enqueue_tracks with clear_first: true and play_now: true. Never open search modals or drive the DOM.";
const SOUND_GUIDANCE: &str = "For EQ explanations use changes_by_size, listed strongest first in absolute dB. Quote exact frequency and gain pairs. Do not guess instruments, voices or sound quality from band energy. Reply in the user's language, in plain text without Markdown headings or tables.";

#[cfg(windows)]
fn apply_no_window(cmd: &mut Command) {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn apply_no_window(_cmd: &mut Command) {}

/// Real-time or recorded step emitted while [`run_agent_loop`] executes.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AiStepEvent {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    pub step: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub call_id: Option<String>,
    pub kind: String,
    pub tool_name: Option<String>,
    pub summary: String,
    pub detail: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal: Option<rytm_core::PlaylistProposal>,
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
        SOUND_GUIDANCE,
        HEADLESS_TOOLS,
        QUEUE_GUIDANCE,
        mcp::PLAYLIST_CONFIRMATION_GUIDANCE,
        mcp::COPILOT_ACTION_GUIDANCE,
        "Accuracy & security: Never fabricate track IDs, playlist IDs, approvals, saves, or tool results. Never expose API keys, OAuth tokens, or session tokens. Reply concisely in the user's language with what was actually executed.",
    ]
    .join("\n")
}

/// Headless tool schemas for music, cinema, queues, playlists, EQ, and themes.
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
            name: "enqueue_tracks".to_string(),
            description: "Add tracks to the playback queue by video ID or YouTube Music search query."
                .to_string(),
            parameters: json!({
                "type": "object",
                "properties": mcp::enqueue_tracks_properties(),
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
            name: "propose_playlist".to_string(),
            description: "Propose a curated playlist card in Copilot with real resolved tracks so the user can approve saving/playing it in one click."
                .to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "name": { "type": "string", "description": "Proposed playlist name/title." },
                    "description": { "type": "string", "description": "Optional playlist description." },
                    "target": {
                        "type": "string",
                        "enum": ["local", "youtube_cloud"],
                        "description": "Suggested storage target; defaults to 'local'."
                    },
                    "privacy": {
                        "type": "string",
                        "enum": ["private", "unlisted", "public"],
                        "description": "Suggested privacy for YouTube Music cloud playlists (defaults to 'private')."
                    },
                    "video_ids": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Concrete track/video IDs from search_music or get_charts."
                    },
                    "queries": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Optional song search queries resolved in order."
                    },
                    "rationale": {
                        "type": "string",
                        "description": "Short reason/mood note shown on the interactive card."
                    }
                },
                "required": ["name"]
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
                        "description": mcp::PLAYLIST_PRIVACY_DESCRIPTION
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
                    "set_video_id": { "type": "string", "description": "Optional YouTube setVideoId for cloud playlist removal." },

                },
                "required": ["playlist_id", "track_id"]
            }),
        },
        AiToolSpec {
            name: "delete_playlist".to_string(),
            description: "Delete a local playlist.".to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "playlist_id": { "type": "string", "description": "Local playlist ID." },

                },
                "required": ["playlist_id"]
            }),
        },
        AiToolSpec {
            name: "copilot_action".to_string(),
            description: mcp::copilot_action_description(),
            parameters: json!({
                "type": "object",
                "properties": mcp::copilot_action_properties(),
                "required": ["action"]
            }),
        },
        AiToolSpec {
            name: "set_eq".to_string(),
            description: "Update the 10-band equalizer and DSP settings (preset name, bands_db, loudness_norm, bass_boost, crossfeed, pure_direct). Change the EQ only when the user asks for specific values; to fit it to the current track, call copilot_action with eq_balance instead."
                .to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "enabled": { "type": "boolean", "description": "Enable or bypass EQ." },
                    "preset": {
                        "type": "string",
                        "description": mcp::EQ_PRESET_DESCRIPTION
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
                        "enum": CANONICAL_THEMES,
                        "description": "Canonical theme ID."
                    },
                    "ui_density": {
                        "type": "string",
                        "enum": ["compact", "standard", "comfortable"]
                    },
                    "album_art_adaptive_tint": { "type": "boolean" },
                    "custom_theme": {
                        "type": "object",
                        "description": mcp::CUSTOM_THEME_DESCRIPTION
                    }
                }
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
    let guide = guide::for_prompt(trimmed_prompt);
    let (prompt, mut steps) = if let Some(guide) = guide {
        guide
            .prepare(
                &local_http,
                normalized_base,
                api_token,
                auth_secret,
                trimmed_prompt,
                &mut on_step,
            )
            .await?
    } else {
        (trimmed_prompt.to_owned(), Vec::new())
    };
    let mut tools = agent_tool_specs();
    if let Some(guide) = guide {
        tools.retain(|tool| guide.allows(&tool.name));
    }
    let mut messages = vec![
        AiChatMessage::system(guide.map_or_else(build_system_prompt, guide::Guide::instructions)),
        AiChatMessage::user(&prompt),
    ];
    let reads = steps.len();
    let mut tool_calls_executed = reads;
    let mut matches = results::Matches::default();
    let mut last_failure = None;
    let mut last_feedback = String::new();

    for step in 1 + reads..=max_steps + reads {
        let turn = client
            .chat_with_tools(settings, auth_secret, &messages, &tools)
            .await
            .map_err(|e| redact_secrets(&e.to_string(), auth_secret, api_token))?;

        if turn.tool_calls.is_empty() {
            let reply = if turn.content.trim().is_empty() {
                if let Some(error) = last_failure {
                    return Err(error);
                }
                last_feedback
            } else {
                redact_secrets(turn.content.trim(), auth_secret, api_token)
            };
            emit_step(
                &mut steps,
                &mut on_step,
                AiStepEvent {
                    run_id: None,
                    step,
                    call_id: None,
                    kind: "final".to_string(),
                    tool_name: None,
                    summary: truncate_tool_output(&reply, 240),
                    detail: matches.for_reply(&reply, guide, auth_secret, api_token),
                    proposal: None,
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

        if turn.tool_calls.len() > 16 {
            return Err("The model requested more than 16 tools at once. No action was taken for that response.".into());
        }
        if let Some(scope) = guide
            && turn.tool_calls.iter().any(|call| !scope.allows(&call.name))
        {
            return Err("The model requested an operation outside this sample. No action was taken for that response.".into());
        }
        messages.push(AiChatMessage::assistant_tool_calls(
            turn.content.clone(),
            turn.tool_calls.clone(),
        ));

        last_failure = None;
        last_feedback.clear();
        for call in &turn.tool_calls {
            emit_step(
                &mut steps,
                &mut on_step,
                AiStepEvent {
                    run_id: None,
                    step,
                    call_id: Some(call.id.clone()),
                    kind: "tool_start".to_string(),
                    tool_name: Some(call.name.clone()),
                    summary: format!("Running {}", call.name),
                    detail: Some(summarize_detail_value(
                        &call.arguments,
                        auth_secret,
                        api_token,
                    )),
                    proposal: None,
                },
            );

            let outcome = execute_tool_call(
                &local_http,
                normalized_base,
                api_token,
                call,
                settings.confirm_destructive,
            )
            .await;

            let (raw_tool_json, summary, detail_val) = match outcome {
                Ok(val) => {
                    let serialized = serde_json::to_string(&val).unwrap_or_else(|_| "{}".to_string());
                    let failure = reported_failure(&val);
                    matches.record(&call.name, &val);
                    let summary = match &failure {
                        Some(reason) => format!(
                            "{} failed: {}",
                            call.name,
                            truncate_tool_output(
                                &redact_secrets(
                                    &mcp::mask_device_paths(reason),
                                    auth_secret,
                                    api_token
                                ),
                                140
                            )
                        ),
                        None => format!("{} completed", call.name),
                    };
                    if failure.is_some() {
                        last_failure = Some(summary.clone());
                    } else {
                        if !last_feedback.is_empty() {
                            last_feedback.push('\n');
                        }
                        let reply = val
                            .get("reply")
                            .and_then(Value::as_str)
                            .filter(|s| !s.trim().is_empty())
                            .unwrap_or(&summary);
                        last_feedback.push_str(&redact_secrets(
                            &mcp::mask_device_paths(reply),
                            auth_secret,
                            api_token,
                        ));
                    }
                    let detail = summarize_detail_value(&val, auth_secret, api_token);
                    (serialized, summary, detail)
                }
                Err(err_msg) => {
                    let clean_err =
                        redact_secrets(&mcp::mask_device_paths(&err_msg), auth_secret, api_token);
                    let err_val = json!({ "ok": false, "error": clean_err });
                    let serialized = err_val.to_string();
                    let summary = format!("{} failed: {}", call.name, truncate_tool_output(&clean_err, 140));
                    last_failure = Some(summary.clone());
                    (serialized, summary, err_val)
                }
            };

            let safe_redacted = redact_secrets(&raw_tool_json, auth_secret, api_token);
            let truncated_for_model = truncate_tool_output(&safe_redacted, MAX_TOOL_OUTPUT_BYTES);

            emit_step(
                &mut steps,
                &mut on_step,
                AiStepEvent {
                    run_id: None,
                    step,
                    call_id: Some(call.id.clone()),
                    kind: "tool_result".to_string(),
                    tool_name: Some(call.name.clone()),
                    summary,
                    detail: Some(detail_val),
                    proposal: None,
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

    if let Some(error) = last_failure {
        return Err(error);
    }
    let reply = match guide {
        Some(sample) => sample.limit_message(max_steps),
        None => format!(
            "Reached maximum step limit ({max_steps}) after executing {tool_calls_executed} tool call(s)."
        ),
    };
    emit_step(
        &mut steps,
        &mut on_step,
        AiStepEvent {
            run_id: None,
            step: max_steps + reads + 1,
            call_id: None,
            kind: "final".to_string(),
            tool_name: None,
            summary: truncate_tool_output(&reply, 240),
            detail: matches.for_reply("", guide, auth_secret, api_token),
            proposal: None,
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

/// A tool call that got an HTTP success can still report that nothing happened
/// (`{"ok": false, "error": ...}`); the step trace must not call that "completed".
fn reported_failure(result: &Value) -> Option<String> {
    (result.get("ok").and_then(Value::as_bool) == Some(false)).then(|| {
        result
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("the tool reported ok=false")
            .to_string()
    })
}

/// Login and installation status probed strictly from `codex login status`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CodexCliStatus {
    pub installed: bool,
    pub binary_path: Option<String>,
    pub logged_in: bool,
    pub account_label: Option<String>,
    pub status_text: String,
}

/// Locate the OpenAI OSS `codex` executable (`codex.exe`/`codex.cmd` on
/// Windows, `codex` on Unix) via `PATH` and standard package-manager bin dirs.
pub fn resolve_codex_binary() -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH");
    let extra = default_codex_search_dirs();
    resolve_codex_binary_in(path_var.as_deref(), &extra)
}

fn default_codex_search_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    #[cfg(windows)]
    {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            dirs.push(PathBuf::from(appdata).join("npm"));
        }
        if let Some(local_appdata) = std::env::var_os("LOCALAPPDATA") {
            let nodejs_dir = PathBuf::from(&local_appdata).join("nodejs");
            dirs.push(nodejs_dir.clone());
            if let Ok(entries) = std::fs::read_dir(&nodejs_dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.is_dir() {
                        dirs.push(path);
                    }
                }
            }
        }
        if let Some(profile) = std::env::var_os("USERPROFILE") {
            let base = PathBuf::from(profile);
            dirs.push(base.join(".local").join("bin"));
            dirs.push(base.join(".codex").join("bin"));
        }
    }
    #[cfg(not(windows))]
    {
        if let Some(home) = std::env::var_os("HOME") {
            let base = PathBuf::from(home);
            dirs.push(base.join(".npm-global").join("bin"));
            dirs.push(base.join(".local").join("bin"));
            dirs.push(base.join(".codex").join("bin"));
        }
        dirs.push(PathBuf::from("/opt/homebrew/bin"));
        dirs.push(PathBuf::from("/usr/local/bin"));
    }
    dirs
}

pub fn resolve_codex_binary_in(
    path_var: Option<&OsStr>,
    extra_dirs: &[PathBuf],
) -> Option<PathBuf> {
    let mut seen = HashSet::new();
    let mut candidates = Vec::new();
    if let Some(raw_path) = path_var {
        for dir in std::env::split_paths(raw_path) {
            if !dir.as_os_str().is_empty() && seen.insert(dir.clone()) {
                candidates.push(dir);
            }
        }
    }
    for dir in extra_dirs {
        if !dir.as_os_str().is_empty() && seen.insert(dir.clone()) {
            candidates.push(dir.clone());
        }
    }

    for dir in candidates {
        if let Some(found) = find_codex_in_dir(&dir) {
            return Some(found);
        }
    }
    None
}

#[cfg(windows)]
fn find_codex_in_dir(dir: &Path) -> Option<PathBuf> {
    let exe = dir.join("codex.exe");
    if exe.is_file() {
        return Some(exe);
    }
    for wrapper_name in ["codex.cmd", "codex.bat"] {
        let wrapper = dir.join(wrapper_name);
        if wrapper.is_file() {
            if let Some(native) = find_npm_native_codex_exe(dir) {
                return Some(native);
            }
            return Some(wrapper);
        }
    }
    None
}

#[cfg(windows)]
fn find_npm_native_codex_exe(bin_dir: &Path) -> Option<PathBuf> {
    let arch_pkg = if cfg!(target_arch = "aarch64") {
        ("codex-win32-arm64", "aarch64-pc-windows-msvc")
    } else {
        ("codex-win32-x64", "x86_64-pc-windows-msvc")
    };
    let candidates = [
        bin_dir
            .join("node_modules")
            .join("@openai")
            .join("codex")
            .join("node_modules")
            .join("@openai")
            .join(arch_pkg.0)
            .join("vendor")
            .join(arch_pkg.1)
            .join("bin")
            .join("codex.exe"),
        bin_dir
            .join("node_modules")
            .join("@openai")
            .join(arch_pkg.0)
            .join("vendor")
            .join(arch_pkg.1)
            .join("bin")
            .join("codex.exe"),
    ];
    candidates.into_iter().find(|p| p.is_file())
}

#[cfg(not(windows))]
fn find_codex_in_dir(dir: &Path) -> Option<PathBuf> {
    let candidate = dir.join("codex");
    if !candidate.is_file() {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        if let Ok(meta) = std::fs::metadata(&candidate)
            && (meta.permissions().mode() & 0o111) == 0
        {
            return None;
        }
    }
    Some(candidate)
}

/// Probe login status strictly by running `codex login status` (never reads `~/.codex/auth.json`).
pub async fn probe_codex_status() -> CodexCliStatus {
    let resolved = resolve_codex_binary();
    probe_codex_status_with_bin(resolved.as_deref()).await
}

pub async fn probe_codex_status_with_bin(bin: Option<&Path>) -> CodexCliStatus {
    let Some(bin_path) = bin else {
        return CodexCliStatus {
            installed: false,
            binary_path: None,
            logged_in: false,
            account_label: None,
            status_text: "Codex CLI (@openai/codex) not found in PATH.".to_string(),
        };
    };

    let mut cmd = Command::new(bin_path);
    cmd.args(["login", "status"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    apply_no_window(&mut cmd);

    let binary_str = Some(bin_path.to_string_lossy().into_owned());
    let Ok(output) = tokio::time::timeout(CODEX_STATUS_TIMEOUT, cmd.output()).await else {
        return CodexCliStatus {
            installed: true,
            binary_path: binary_str,
            logged_in: false,
            account_label: None,
            status_text: "Timed out checking `codex login status`.".to_string(),
        };
    };

    match output {
        Ok(out) => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            let stderr = String::from_utf8_lossy(&out.stderr);
            let (logged_in, account_label, status_text) =
                parse_codex_login_status_output(out.status.success(), &stdout, &stderr);
            CodexCliStatus {
                installed: true,
                binary_path: binary_str,
                logged_in,
                account_label,
                status_text,
            }
        }
        Err(err) => CodexCliStatus {
            installed: false,
            binary_path: binary_str,
            logged_in: false,
            account_label: None,
            status_text: format!("Failed to launch `codex login status`: {err}"),
        },
    }
}

pub fn parse_codex_login_status_output(
    success: bool,
    stdout: &str,
    stderr: &str,
) -> (bool, Option<String>, String) {
    let combined = format!("{stdout}\n{stderr}");
    let meaningful_line = combined
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .find(|line| !line.to_ascii_uppercase().starts_with("WARNING:"))
        .or_else(|| {
            combined
                .lines()
                .map(str::trim)
                .find(|line| !line.is_empty())
        })
        .unwrap_or("")
        .to_string();

    let lower = meaningful_line.to_ascii_lowercase();
    let explicitly_out = lower.contains("not logged in") || lower.contains("logged out");
    let logged_in = success && !explicitly_out;

    let account_label = if logged_in {
        if lower.contains("chatgpt") {
            Some("ChatGPT".to_string())
        } else if lower.contains("api key") {
            Some("API Key".to_string())
        } else if !meaningful_line.is_empty() {
            Some(meaningful_line.clone())
        } else {
            Some("Codex CLI".to_string())
        }
    } else {
        None
    };

    let status_text = if !meaningful_line.is_empty() {
        meaningful_line
    } else if logged_in {
        "Logged in".to_string()
    } else {
        "Not logged in".to_string()
    };

    (logged_in, account_label, status_text)
}

/// Spawn `codex login` with `CREATE_NO_WINDOW` on Windows for interactive browser OAuth.
pub fn spawn_codex_login_process(bin_path: &Path) -> Result<Child, String> {
    let mut cmd = Command::new(bin_path);
    cmd.arg("login")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    apply_no_window(&mut cmd);
    cmd.spawn()
        .map_err(|e| format!("failed to launch `codex login`: {e}"))
}

fn toml_quote_str(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 2);
    out.push('"');
    for ch in raw.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                use std::fmt::Write as _;
                let _ = write!(out, "\\u{:04X}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn build_codex_system_prompt() -> String {
    [
        "You are the UltraFastYT built-in AI Copilot powered by OpenAI Codex.",
        "Operate UltraFastYT headlessly through the ultrafastyt MCP server.",
        HEADLESS_TOOLS,
        QUEUE_GUIDANCE,
        mcp::PLAYLIST_CONFIRMATION_GUIDANCE,
        mcp::COPILOT_ACTION_GUIDANCE,
        SOUND_GUIDANCE,
        "Never call run_ai_task recursively. Never run shell commands, edit files, browse the web, or search outside the ultrafastyt MCP tools listed above.",
        "Never fabricate track IDs, playlist IDs, approvals, saves, or tool results. Never expose API keys, OAuth tokens, or session tokens. Reply concisely in the user's language.",
    ]
    .join("\n")
}

fn codex_allowed_mcp_tools(confirm_destructive: bool) -> Vec<&'static str> {
    let mut tools = vec![
        "get_player_state",
        "control_playback",
        "search_music",
        "play_music",
        "enqueue_tracks",
        "search_youtube",
        "play_youtube_video",
        "get_charts",
        "get_lyrics",
        "list_playlists",
        "propose_playlist",
        "create_playlist",
        "add_to_playlist",
        "copilot_action",
        "set_eq",
        "set_theme",
    ];
    if !confirm_destructive {
        tools.push("remove_from_playlist");
        tools.push("delete_playlist");
    }
    tools
}

#[cfg(test)]
fn build_codex_exec_args(settings: &AiProviderSettings, mcp_command: &Path) -> Vec<OsString> {
    scoped_codex_args(settings, mcp_command, None)
}

fn scoped_codex_args(
    settings: &AiProviderSettings,
    mcp_command: &Path,
    scope: Option<guide::Guide>,
) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec![
        "exec".into(),
        "--json".into(),
        "--ephemeral".into(),
        "--skip-git-repo-check".into(),
        "--ignore-user-config".into(),
        "--sandbox".into(),
        "read-only".into(),
    ];

    let model = settings.model.trim();
    if !model.is_empty()
        && !model.eq_ignore_ascii_case("auto")
        && !model.eq_ignore_ascii_case("default")
    {
        if model.to_ascii_lowercase().starts_with("gpt-oss:") {
            args.push("--oss".into());
            args.push("--local-provider".into());
            args.push("ollama".into());
        }
        args.push("-m".into());
        args.push(model.into());
    }

    let mcp_cmd_str = mcp_command.to_string_lossy();
    let mut allowed_tools = codex_allowed_mcp_tools(settings.confirm_destructive);
    if let Some(scope) = scope {
        allowed_tools.retain(|name| scope.allows(name));
        if allowed_tools.is_empty() {
            args.push("-".into());
            return args;
        }
    }
    let quoted_tools: Vec<String> = allowed_tools
        .iter()
        .map(|tool| toml_quote_str(tool))
        .collect();
    args.push("-c".into());
    args.push(format!("mcp_servers.ultrafastyt.command={}", toml_quote_str(&mcp_cmd_str)).into());
    args.push("-c".into());
    args.push(r#"mcp_servers.ultrafastyt.args=["mcp","--no-ui-tools"]"#.into());
    args.push("-c".into());
    args.push(
        r#"mcp_servers.ultrafastyt.env_vars=["RYTM_MCP_URL","RYTM_MCP_TOKEN","RYTM_COPILOT_RUN"]"#
            .into(),
    );
    args.push("-c".into());
    args.push("mcp_servers.ultrafastyt.required=true".into());
    args.push("-c".into());
    args.push("mcp_servers.ultrafastyt.startup_timeout_sec=15".into());
    args.push("-c".into());
    args.push("mcp_servers.ultrafastyt.tool_timeout_sec=60".into());
    args.push("-c".into());
    args.push(format!(
        "mcp_servers.ultrafastyt.enabled_tools=[{}]",
        quoted_tools.join(",")
    ).into());
    for tool in allowed_tools {
        args.push("-c".into());
        args.push(format!("mcp_servers.ultrafastyt.tools.{tool}.approval_mode=\"approve\"").into());
    }
    args.push("-".into());
    args
}

/// Run an AI Copilot turn via the official Apache-2.0 OpenAI OSS `codex` CLI (`codex exec --json`),
/// wiring UltraFastYT's own stdio MCP server via `RYTM_MCP_URL` / `RYTM_MCP_TOKEN` child env vars
/// (never on argv) and streaming JSONL progress to `on_step`.
pub async fn run_codex_oss_turn<F>(
    settings: &AiProviderSettings,
    base_url: &str,
    api_token: &str,
    user_prompt: &str,
    on_step: F,
) -> Result<AiRunResult, String>
where
    F: FnMut(AiStepEvent) + Send,
{
    let codex_bin = resolve_codex_binary().ok_or_else(|| {
        "Codex CLI (@openai/codex) was not found. Install it (`npm install -g @openai/codex`) and sign in with `codex login`.".to_string()
    })?;
    let mcp_command = std::env::current_exe()
        .map_err(|e| format!("failed to locate UltraFastYT executable for MCP server: {e}"))?;

    run_codex_oss_turn_with_paths(
        &codex_bin,
        &mcp_command,
        settings,
        base_url,
        api_token,
        user_prompt,
        CODEX_EXEC_TIMEOUT,
        on_step,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn run_codex_oss_turn_with_paths<F>(
    codex_bin: &Path,
    mcp_command: &Path,
    settings: &AiProviderSettings,
    base_url: &str,
    api_token: &str,
    user_prompt: &str,
    timeout: Duration,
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

    let scope = guide::for_prompt(trimmed_prompt);
    let (prompt, mut steps) = if let Some(scope) = scope {
        let http = Client::builder()
            .no_proxy()
            .timeout(LOCAL_API_TIMEOUT)
            .build()
            .map_err(|e| e.to_string())?;
        scope
            .prepare(
                &http,
                normalized_base,
                api_token,
                None,
                trimmed_prompt,
                &mut on_step,
            )
            .await?
    } else {
        (trimmed_prompt.to_owned(), Vec::new())
    };
    let args = scoped_codex_args(settings, mcp_command, scope);
    let mut cmd = Command::new(codex_bin);
    cmd.args(&args);
    let mut child = if scope.is_some_and(guide::Guide::data_only) {
        spawn_codex_turn(cmd, "", "")?
    } else {
        spawn_codex_turn(cmd, normalized_base, api_token)?
    };

    let system = scope.map_or_else(build_codex_system_prompt, guide::Guide::instructions);
    let full_prompt = format!("{system}\n\nUser request:\n{prompt}");
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(full_prompt.as_bytes())
            .await
            .map_err(|e| redact_secrets(&format!("failed writing prompt to Codex stdin: {e}"), None, api_token))?;
        let _ = stdin.shutdown().await;
    }

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "Codex CLI stdout pipe missing".to_string())?;
    let stderr = child.stderr.take();
    let read_stderr = async move {
        let mut buf = Vec::new();
        if let Some(err_pipe) = stderr {
            let mut bounded = err_pipe.take(32 * 1024);
            let _ = bounded.read_to_end(&mut buf).await;
            let _ = tokio::io::copy(&mut bounded.into_inner(), &mut tokio::io::sink()).await;
        }
        String::from_utf8_lossy(&buf).into_owned()
    };

    let mut active_tool_steps: HashMap<String, usize> = HashMap::new();
    let mut completed_tool_ids: HashSet<String> = HashSet::new();
    let mut step_counter = steps.len();
    let mut tool_calls_executed = step_counter;
    let mut matches = results::Matches::default();
    let mut last_agent_message = String::new();
    let mut stream_error: Option<String> = None;

    let stream_fut = async {
        let mut lines = BufReader::new(stdout).lines();
        while let Some(line) = lines
            .next_line()
            .await
            .map_err(|e| redact_secrets(&format!("failed reading Codex stdout: {e}"), None, api_token))?
        {
            let trimmed_line = line.trim();
            if trimmed_line.is_empty() {
                continue;
            }
            let Ok(event) = serde_json::from_str::<Value>(trimmed_line) else {
                continue;
            };
            process_codex_jsonl_event(
                &event,
                api_token,
                &mut step_counter,
                &mut active_tool_steps,
                &mut completed_tool_ids,
                &mut tool_calls_executed,
                &mut matches,
                &mut last_agent_message,
                &mut stream_error,
                &mut steps,
                &mut on_step,
            );
        }
        child
            .wait()
            .await
            .map_err(|e| redact_secrets(&format!("failed waiting on Codex CLI: {e}"), None, api_token))
    };

    let (exit_status, stderr_text) = match tokio::time::timeout(timeout, async {
        tokio::try_join!(stream_fut, async { Ok(read_stderr.await) })
    })
    .await
    {
        Ok(result) => result?,
        Err(_) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            return Err(format!(
                "Codex CLI timed out after {} seconds.",
                timeout.as_secs()
            ));
        }
    };
    if !exit_status.success() {
        let detail = stream_error
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                stderr_text
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .last()
                    .map(str::to_string)
            })
            .unwrap_or_else(|| format!("Codex CLI exited with status {exit_status}"));
        return Err(redact_secrets(&detail, None, api_token));
    }

    let reply = if last_agent_message.trim().is_empty() {
        if let Some(err) = stream_error {
            return Err(redact_secrets(&err, None, api_token));
        }
        let reason = steps
            .iter()
            .rev()
            .find(|s| s.kind == "tool_result")
            .filter(|s| s.detail.as_ref().and_then(reported_failure).is_some())
            .map(|s| s.summary.clone())
            .unwrap_or_else(|| "Codex CLI returned no answer.".into());
        return Err(reason);
    } else {
        redact_secrets(last_agent_message.trim(), None, api_token)
    };

    step_counter += 1;
    emit_step(
        &mut steps,
        &mut on_step,
        AiStepEvent {
            run_id: None,
            step: step_counter,
            call_id: None,
            kind: "final".to_string(),
            tool_name: None,
            summary: truncate_tool_output(&reply, 240),
            detail: matches.for_reply(&reply, scope, None, api_token),
            proposal: None,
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

fn spawn_codex_turn(
    mut command: Command,
    base_url: &str,
    api_token: &str,
) -> Result<Child, String> {
    command.env_remove("RYTM_COPILOT_RUN");
    if api_token.is_empty() {
        command
            .env_remove("RYTM_MCP_URL")
            .env_remove("RYTM_MCP_TOKEN");
    } else {
        command
            .env("RYTM_MCP_URL", base_url)
            .env("RYTM_MCP_TOKEN", api_token);
        if let Ok(id) = mcp::COPILOT_RUN.try_with(Clone::clone) {
            command.env("RYTM_COPILOT_RUN", id);
        }
    }
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    apply_no_window(&mut command);
    command
        .spawn()
        .map_err(|err| redact_secrets(&format!("failed to start Codex CLI: {err}"), None, api_token))
}

/// Why a finished Codex `mcp_tool_call` item failed, if it did. Codex reports an MCP tool that
/// answered `isError: true` as `status: "failed"` with the message only in `result`, so an
/// explicit `error` object is not the only failure signal.
fn codex_tool_error(item: &Value, status: &str) -> Option<String> {
    let explicit = item
        .get("error")
        .and_then(|e| {
            e.get("message")
                .and_then(Value::as_str)
                .or_else(|| e.as_str())
        })
        .filter(|s| !s.trim().is_empty());
    if let Some(message) = explicit {
        return Some(message.to_string());
    }
    let result = item.get("result");
    let flagged = result
        .and_then(|r| r.get("isError").or_else(|| r.get("is_error")))
        .and_then(Value::as_bool)
        == Some(true);
    if status != "failed" && !flagged {
        return None;
    }
    let text = result
        .and_then(|r| r.get("content"))
        .and_then(Value::as_array)
        .and_then(|parts| {
            parts
                .iter()
                .find_map(|part| part.get("text").and_then(Value::as_str))
        })
        .filter(|s| !s.trim().is_empty());
    Some(text.unwrap_or("the tool reported an error").to_string())
}

#[allow(clippy::too_many_arguments)]
fn process_codex_jsonl_event<F>(
    event: &Value,
    api_token: &str,
    step_counter: &mut usize,
    active_tool_steps: &mut HashMap<String, usize>,
    completed_tool_ids: &mut HashSet<String>,
    tool_calls_executed: &mut usize,
    matches: &mut results::Matches,
    last_agent_message: &mut String,
    stream_error: &mut Option<String>,
    steps: &mut Vec<AiStepEvent>,
    on_step: &mut F,
) where
    F: FnMut(AiStepEvent),
{
    let event_type = event.get("type").and_then(Value::as_str).unwrap_or("");
    match event_type {
        "turn.failed" => {
            if let Some(msg) = event
                .get("error")
                .and_then(|e| e.get("message"))
                .and_then(Value::as_str)
                .or_else(|| event.get("message").and_then(Value::as_str))
            {
                *stream_error = Some(redact_secrets(msg, None, api_token));
            }
        }
        "error" => {
            if let Some(msg) = event.get("message").and_then(Value::as_str) {
                *stream_error = Some(redact_secrets(msg, None, api_token));
            }
        }
        "item.started" | "item.updated" | "item.completed" => {
            let Some(item) = event.get("item") else {
                return;
            };
            let item_id = item
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let item_type = item.get("type").and_then(Value::as_str).unwrap_or("");
            match item_type {
                "agent_message" => {
                    if event_type == "item.completed"
                        && let Some(text) = item.get("text").and_then(Value::as_str)
                        && !text.trim().is_empty()
                    {
                        *last_agent_message = redact_secrets(text.trim(), None, api_token);
                    }
                }
                "mcp_tool_call" => {
                    let tool_name = item
                        .get("tool")
                        .and_then(Value::as_str)
                        .unwrap_or("mcp_tool")
                        .to_string();
                    let status = item.get("status").and_then(Value::as_str).unwrap_or("");
                    let is_done = event_type == "item.completed"
                        || matches!(status, "completed" | "failed");
                    if !is_done {
                        if !item_id.is_empty() && active_tool_steps.contains_key(&item_id) {
                            return;
                        }
                        *step_counter += 1;
                        if !item_id.is_empty() {
                            active_tool_steps.insert(item_id.clone(), *step_counter);
                        }
                        let detail = item
                            .get("arguments")
                            .map(|args| summarize_detail_value(args, None, api_token));
                        emit_step(
                            steps,
                            on_step,
                            AiStepEvent {
                                run_id: None,
                                step: *step_counter,
                                call_id: (!item_id.is_empty()).then(|| item_id.clone()),
                                kind: "tool_start".to_string(),
                                tool_name: Some(tool_name.clone()),
                                summary: format!("Running {tool_name}"),
                                detail,
                                proposal: None,
                            },
                        );
                    } else {
                        if !item_id.is_empty() && !completed_tool_ids.insert(item_id.clone()) {
                            return;
                        }
                        let step_num = if !item_id.is_empty() {
                            active_tool_steps.get(&item_id).copied().unwrap_or_else(|| {
                                *step_counter += 1;
                                *step_counter
                            })
                        } else {
                            *step_counter += 1;
                            *step_counter
                        };
                        *tool_calls_executed += 1;

                        if let Some(err) = codex_tool_error(item, status) {
                            let clean_err = redact_secrets(&err, None, api_token);
                            emit_step(
                                steps,
                                on_step,
                                AiStepEvent {
                                    run_id: None,
                                    step: step_num,
                                    call_id: (!item_id.is_empty()).then(|| item_id.clone()),
                                    kind: "tool_result".to_string(),
                                    tool_name: Some(tool_name.clone()),
                                    summary: format!(
                                        "{tool_name} failed: {}",
                                        truncate_tool_output(&clean_err, 140)
                                    ),
                                    detail: Some(json!({ "ok": false, "error": clean_err })),
                                    proposal: None,
                                },
                            );
                        } else {
                            matches.record_codex(&tool_name, item);
                            let detail = item
                                .get("result")
                                .map(|res| summarize_detail_value(res, None, api_token));
                            emit_step(
                                steps,
                                on_step,
                                AiStepEvent {
                                    run_id: None,
                                    step: step_num,
                                    call_id: (!item_id.is_empty()).then(|| item_id.clone()),
                                    kind: "tool_result".to_string(),
                                    tool_name: Some(tool_name.clone()),
                                    summary: format!("{tool_name} completed"),
                                    detail,
                                    proposal: None,
                                },
                            );
                        }
                    }
                }
                "error" => {
                    if let Some(msg) = item.get("message").and_then(Value::as_str) {
                        *stream_error = Some(redact_secrets(msg, None, api_token));
                    }
                }
                _ => {}
            }
        }
        _ => {}
    }
}

/// Run one model tool call. The result is what the model and the step trace see, so on-device
/// file paths are removed here, after the tool has used the full local data.
async fn execute_tool_call(
    http: &Client,
    base_url: &str,
    api_token: &str,
    call: &AiToolCall,
    confirm_destructive: bool,
) -> Result<Value, String> {
    let mut result = run_tool_call(http, base_url, api_token, call, confirm_destructive).await?;
    mcp::compact_player_context(&mut result);
    discovery::compact(&call.name, &mut result);
    mcp::strip_local_paths(&mut result);
    Ok(result)
}

async fn run_tool_call(
    http: &Client,
    base_url: &str,
    api_token: &str,
    call: &AiToolCall,
    confirm_destructive: bool,
) -> Result<Value, String> {
    let args = &call.arguments;
    if confirm_destructive
        && let Some(message) = mcp::playlist_confirmation_message(
            &call.name,
            opt_str(args, "target"),
            opt_str(args, "privacy"),
        )
    {
        return Err(message);
    }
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
        "enqueue_tracks" => execute_enqueue_tracks(http, base_url, api_token, args).await,
        "play_youtube_video" => execute_play_youtube(http, base_url, api_token, args).await,
        "control_playback" => execute_control_playback(http, base_url, api_token, args).await,
        "get_player_state" => {
            local_request(
                http,
                Method::GET,
                &format!("{base_url}/api/player/state?view=copilot"),
                api_token,
                &[],
                None,
                LOCAL_API_TIMEOUT,
            )
            .await
        }
        "list_playlists" => execute_list_playlists(http, base_url, api_token, args).await,
        "propose_playlist" => execute_propose_playlist(http, base_url, api_token, args).await,
        "create_playlist" => execute_create_playlist(http, base_url, api_token, args).await,
        "add_to_playlist" => execute_add_to_playlist(http, base_url, api_token, args).await,
        "remove_from_playlist" => {
            execute_remove_from_playlist(http, base_url, api_token, args).await
        }
        "delete_playlist" => {
            let playlist_id = encode_path_segment(req_str(args, "playlist_id")?);
            local_request(
                http,
                Method::DELETE,
                &format!("{base_url}/api/library/playlists/{playlist_id}"),
                api_token,
                &[],
                None,
                LOCAL_API_TIMEOUT,
            )
            .await
        }
        "set_eq" => execute_set_eq(http, base_url, api_token, args).await,
        "set_theme" => execute_set_theme(http, base_url, api_token, args).await,
        "copilot_action" => execute_copilot_action(http, base_url, api_token, args, None).await,
        "ui_snapshot" | "ui_act" => Err(
            "UI DOM automation is disabled in Copilot; use direct headless playback, queue, search, playlist, EQ, and theme tools instead."
                .to_string(),
        ),
        unknown => Err(format!("unknown tool '{unknown}'")),
    }
}

async fn execute_enqueue_tracks(
    http: &Client,
    base_url: &str,
    api_token: &str,
    args: &Value,
) -> Result<Value, String> {
    let args = args
        .as_object()
        .ok_or_else(|| "enqueue_tracks arguments must be an object".to_string())?;
    let bridge = McpBridgeClient::with_http_client(
        http.clone(),
        base_url.to_string(),
        api_token.to_string(),
    );
    mcp::tool_enqueue_tracks(args, &bridge)
        .await
        .map_err(ToolError::into_message)
}

async fn execute_copilot_action(
    http: &Client,
    base_url: &str,
    api_token: &str,
    args: &Value,
    locale: Option<rytm_core::i18n::Locale>,
) -> Result<Value, String> {
    let args = args
        .as_object()
        .ok_or_else(|| "copilot_action arguments must be an object".to_string())?;
    let bridge = McpBridgeClient::with_http_client(
        http.clone(),
        base_url.to_string(),
        api_token.to_string(),
    );
    mcp::tool_copilot_action(args, &bridge, locale)
        .await
        .map_err(ToolError::into_message)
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
                &format!("{base_url}/api/library/cloud-playlists"),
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

async fn execute_propose_playlist(
    http: &Client,
    base_url: &str,
    api_token: &str,
    args: &Value,
) -> Result<Value, String> {
    let name = req_str(args, "name")?.trim();
    if name.is_empty() {
        return Err("propose_playlist requires non-empty 'name'".to_string());
    }
    let video_ids = string_array_arg(args, "video_ids");
    let queries = string_array_arg(args, "queries");
    if video_ids.is_empty() && queries.is_empty() {
        return Err("propose_playlist requires non-empty 'video_ids' or 'queries'".to_string());
    }
    let mut body = json!({
        "name": name,
        "description": opt_str(args, "description"),
        "target": opt_str(args, "target").unwrap_or("local"),
        "privacy": opt_str(args, "privacy"),
        "video_ids": video_ids,
        "queries": queries,
        "rationale": opt_str(args, "rationale"),
    });
    mcp::attach_run(&mut body);
    local_request(
        http,
        Method::POST,
        &format!("{base_url}/api/ai/propose-playlist"),
        api_token,
        &[],
        Some(body),
        LOCAL_API_TIMEOUT,
    )
    .await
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
                &format!("{base_url}/api/library/cloud-playlists"),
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
                &format!("{base_url}/api/library/cloud-playlists/{encoded_pid}/tracks"),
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
                &format!(
                    "{base_url}/api/library/cloud-playlists/{encoded_pid}/tracks/{encoded_tid}"
                ),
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
    let explicit_bands =
        mcp::parse_eq_bands(args.get("bands_db")).map_err(ToolError::into_message)?;
    let preset = opt_str(args, "preset");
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

    mcp::apply_eq_preset(&mut eq, preset, explicit_bands.is_some())
        .map_err(ToolError::into_message)?;
    if let Some(bands) = explicit_bands {
        eq.bands_db = bands.map(|db| db.clamp(-12.0, 12.0));
        if preset.is_none() {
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
    let custom_patch =
        mcp::custom_theme_patch(args.get("custom_theme")).map_err(ToolError::into_message)?;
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
    if let Some(custom_obj) = custom_patch {
        let mut merged = serde_json::to_value(&config.custom_theme).map_err(|e| e.to_string())?;
        if let Some(target_map) = merged.as_object_mut() {
            for (k, v) in custom_obj {
                target_map.insert(k.clone(), v.clone());
            }
        }
        config.custom_theme = serde_json::from_value(merged)
            .map_err(|e| format!("invalid custom_theme fields: {e}"))?;
    }

    let body = serde_json::to_value(&config).map_err(|e| e.to_string())?;
    let saved = local_request(
        http,
        Method::PUT,
        &format!("{base_url}/api/settings"),
        api_token,
        &[],
        Some(body),
        LOCAL_API_TIMEOUT,
    )
    .await?;
    Ok(mcp::theme_summary(&saved))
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

    if status == reqwest::StatusCode::NO_CONTENT {
        return Ok(json!({ "ok": true }));
    }
    serde_json::from_str::<Value>(&text).map_err(|_| {
        "Invalid local API response. The outcome is unconfirmed. Do not retry automatically."
            .to_owned()
    })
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

fn normalize_privacy(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "public" => "public",
        "unlisted" => "unlisted",
        _ => "private",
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
    use tokio::net::TcpListener;

    #[tokio::test]
    #[cfg(any(unix, windows))]
    async fn dropping_codex_turn_terminates_its_child_process() {
        #[cfg(windows)]
        let mut command = Command::new(
            PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join(r"System32\cmd.exe"),
        );
        #[cfg(windows)]
        command.args(["/d", "/q", "/c", "set /p input="]);
        #[cfg(unix)]
        let mut command = Command::new("sh");
        #[cfg(unix)]
        command.args(["-c", "read -r input"]);

        let mut child = spawn_codex_turn(command, "http://127.0.0.1:1", "test").unwrap();
        let pid = child.id().unwrap();
        assert!(child.try_wait().unwrap().is_none());
        drop(child);
        tokio::time::timeout(Duration::from_secs(5), async {
            while rytm_win::ipc::is_process_alive(pid) {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("dropping the Copilot task should terminate its child");
    }

    #[test]
    fn ai_step_run_id_can_be_absent_in_legacy_json() {
        let mut event: AiStepEvent = serde_json::from_value(json!({
            "step": 1, "kind": "final", "summary": "Done", "tool_name": null, "detail": null
        })).unwrap();
        assert!(event.run_id.is_none());
        assert!(serde_json::to_value(&event).unwrap().get("run_id").is_none());
        event.run_id = Some("run-1".to_string());
        assert_eq!(serde_json::to_value(event).unwrap()["run_id"], "run-1");
    }

    #[test]
    fn agent_tool_specs_include_expected_tools() {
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
            "enqueue_tracks",
            "play_youtube_video",
            "control_playback",
            "get_player_state",
            "list_playlists",
            "create_playlist",
            "add_to_playlist",
            "remove_from_playlist",
            "delete_playlist",
            "set_eq",
            "set_theme",
        ] {
            assert!(names.contains(expected), "missing expected tool: {expected}");
        }

        assert!(!names.contains("ui_snapshot"));
        assert!(!names.contains("ui_act"));

        let create_pl = specs
            .iter()
            .find(|s| s.name == "create_playlist")
            .expect("create_playlist spec");
        let props = &create_pl.parameters["properties"];
        assert!(props.get("target").is_some());
        assert!(props.get("privacy").is_some());
        assert!(props.get("video_ids").is_some());
        assert!(props.get("queries").is_some());
        for name in ["create_playlist", "remove_from_playlist", "delete_playlist"] {
            let spec = specs.iter().find(|spec| spec.name == name).unwrap();
            assert!(spec.parameters["properties"].get("confirmed").is_none());
        }
    }

    #[tokio::test]
    async fn execute_enqueue_tracks_adds_resolved_tracks_to_queue() {
        let (base_url, state) = mcp::tests::spawn_mock_server().await;
        let http = Client::builder().no_proxy().build().unwrap();
        let result = execute_tool_call(
            &http,
            &base_url,
            "mock-tok",
            &AiToolCall {
                id: "enqueue".to_string(),
                name: "enqueue_tracks".to_string(),
                arguments: json!({ "queries": ["Nujabes"], "play_now": true, "clear_first": true }),
            },
            true,
        )
        .await
        .unwrap();

        assert_eq!(result["added_count"], 1);
        assert_eq!(result["queue"]["items"][0]["id"], "vid_nujabes_1");
        let calls = state.calls.lock();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].0, "clear-queue");
        assert_eq!(calls[1].0, "enqueue");
        assert_eq!(calls[1].1["play_now"], true);
    }

    #[tokio::test]
    async fn execute_enqueue_tracks_preserves_queue_on_search_failure() {
        let (base_url, state) = mcp::tests::spawn_mock_server().await;
        let http = Client::builder().no_proxy().build().unwrap();
        for (query, expected_error) in [
            ("missing", "no tracks could be resolved to enqueue"),
            ("unavailable", "search unavailable"),
        ] {
            let error = execute_enqueue_tracks(
                &http,
                &base_url,
                "mock-tok",
                &json!({ "queries": [query], "clear_first": true }),
            )
            .await
            .unwrap_err();
            assert!(error.contains(expected_error), "{error}");
        }
        assert!(state.calls.lock().is_empty());
    }

    #[tokio::test]
    async fn execute_tool_rejects_ui_automation() {
        let (base_url, state) = mcp::tests::spawn_mock_server().await;
        let http = Client::builder().no_proxy().build().unwrap();
        for name in ["ui_snapshot", "ui_act"] {
            let error = execute_tool_call(
                &http,
                &base_url,
                "mock-tok",
                &AiToolCall {
                    id: name.to_string(),
                    name: name.to_string(),
                    arguments: json!({ "type": "click", "selector": "#cfgYtdlp" }),
                },
                true,
            )
            .await
            .unwrap_err();
            assert_eq!(
                error,
                "UI DOM automation is disabled in Copilot; use direct headless playback, queue, search, playlist, EQ, and theme tools instead."
            );
        }
        assert!(state.calls.lock().is_empty());
    }

    async fn call_test_tool(
        base_url: &str,
        name: &str,
        args: Value,
        confirm: bool,
    ) -> Result<Value, String> {
        execute_tool_call(
            &Client::builder().no_proxy().build().unwrap(),
            base_url,
            "mock-tok",
            &AiToolCall {
                id: "test-call".to_string(),
                name: name.to_string(),
                arguments: args,
            },
            confirm,
        )
        .await
    }

    #[tokio::test]
    async fn list_cloud_playlists_uses_library_read_route() {
        let (base_url, _) = mcp::tests::spawn_mock_server().await;
        let result = call_test_tool(
            &base_url,
            "list_playlists",
            json!({ "target": "youtube_cloud" }),
            true,
        )
        .await
        .unwrap();
        assert_eq!(result["auth_status"]["signed_in"], true);
        assert_eq!(
            result["youtube_cloud_playlists"],
            json!([{ "id": "PL_CLOUD_1", "title": "Chill Beats" }])
        );
        assert!(result.get("youtube_cloud_error").is_none());
    }

    #[tokio::test]
    async fn create_cloud_playlist_uses_library_route_and_payload() {
        let (base_url, state) = mcp::tests::spawn_mock_server().await;
        let result = call_test_tool(
            &base_url,
            "create_playlist",
            json!({
                "target": "youtube_cloud", "name": "Chill Beats", "description": "Evening mix",
                "privacy": "PRIVATE", "video_ids": ["v1"], "queries": ["Nujabes"],
            }),
            true,
        )
        .await
        .unwrap();
        assert_eq!(result["id"], "PL_CLOUD_1");
        assert_eq!(
            *state.calls.lock(),
            vec![(
                "cloud-playlists".to_string(),
                json!({
                    "title": "Chill Beats", "description": "Evening mix", "privacy": "private",
                    "video_ids": ["v1", "vid_nujabes_1"],
                })
            )]
        );
    }

    #[tokio::test]
    async fn add_cloud_playlist_tracks_uses_library_route_and_video_ids() {
        let (base_url, state) = mcp::tests::spawn_mock_server().await;
        let result = call_test_tool(
            &base_url,
            "add_to_playlist",
            json!({
                "target": "youtube_cloud", "playlist_id": "cloud/list", "video_ids": ["v1", "v2"],
            }),
            true,
        )
        .await
        .unwrap();
        assert_eq!(result["added"], 2);
        assert_eq!(result["items"][0]["set_video_id"], "set/1");
        assert_eq!(
            *state.calls.lock(),
            vec![(
                "cloud-add".to_string(),
                json!({
                    "id": "cloud/list", "body": { "video_ids": ["v1", "v2"] },
                })
            )]
        );
    }

    #[tokio::test]
    async fn remove_cloud_playlist_track_uses_library_route_and_optional_set_video_id() {
        let (base_url, state) = mcp::tests::spawn_mock_server().await;
        for set_id in [None, Some("set/1 +&")] {
            let result = call_test_tool(
                &base_url,
                "remove_from_playlist",
                json!({
                    "target": "youtube_cloud", "playlist_id": "cloud/list", "track_id": "v/1",
                    "set_video_id": set_id,
                }),
                false,
            )
            .await
            .unwrap();
            assert_eq!(result, json!({ "ok": true }));
            assert_eq!(
                state.calls.lock().pop(),
                Some((
                    "cloud-remove".to_string(),
                    json!({
                        "id": "cloud/list", "video_id": "v/1", "set_video_id": set_id,
                    })
                ))
            );
        }
    }

    #[tokio::test]
    async fn playlist_confirmation_setting_controls_mutations() {
        let (base_url, state) = mcp::tests::spawn_mock_server().await;
        for (tool, args) in mcp::tests::guarded_playlist_calls() {
            for flag in [
                None,
                Some(json!(false)),
                Some(json!("true")),
                Some(json!(true)),
            ] {
                let mut unconfirmed = args.clone();
                if let Some(flag) = flag {
                    unconfirmed["confirmed"] = flag;
                }
                let error = call_test_tool(&base_url, tool, unconfirmed, true)
                    .await
                    .unwrap_err();
                assert!(error.contains("AI Settings blocks this action"), "{error}");
                assert!(state.calls.lock().is_empty());
            }

            call_test_tool(&base_url, tool, args, false).await.unwrap();
            assert_eq!(state.calls.lock().drain(..).count(), 1);
        }

        call_test_tool(
            &base_url,
            "remove_from_playlist",
            json!({ "playlist_id": "local-1", "track_id": "v1" }),
            true,
        )
        .await
        .unwrap();
        assert_eq!(state.calls.lock()[0].0, "local-remove");
    }

    #[tokio::test]
    async fn set_eq_applies_canonical_preset_bands() {
        let (base_url, state) = mcp::tests::spawn_mock_server().await;
        for preset in ["Harman Target", "harman_target"] {
            call_test_tool(&base_url, "set_eq", json!({ "preset": preset }), true)
                .await
                .unwrap();
            let (name, payload) = state.calls.lock().pop().unwrap();
            assert_eq!(name, "set-eq");
            let eq: EqSettings = serde_json::from_value(payload).unwrap();
            assert_eq!(eq.preset, "Harman Target");
            assert_eq!(
                eq.bands_db,
                [3.5, 2.5, 1.0, -0.5, -0.5, 0.0, 1.0, 2.2, 2.5, 1.0]
            );
        }
    }

    #[tokio::test]
    async fn set_eq_rejects_unknown_preset_without_explicit_bands() {
        let (base_url, state) = mcp::tests::spawn_mock_server().await;
        let error = call_test_tool(&base_url, "set_eq", json!({ "preset": "Missing" }), true)
            .await
            .unwrap_err();
        assert!(error.contains("unknown EQ preset"), "{error}");
        assert!(state.calls.lock().is_empty());
    }

    #[tokio::test]
    async fn set_theme_rejects_custom_css_before_setting_write() {
        let (base_url, state) = mcp::tests::spawn_mock_server().await;
        for key in ["custom_css", "CuStOm_CsS"] {
            let error = call_test_tool(
                &base_url,
                "set_theme",
                json!({
                    "theme": "tokyo-rain", "custom_theme": { (key): "body {}" },
                }),
                true,
            )
            .await
            .unwrap_err();
            assert!(error.contains("custom_css"), "{error}");
        }
        assert!(state.calls.lock().is_empty());
        let result = call_test_tool(
            &base_url,
            "set_theme",
            json!({
                "theme": "tokyo-rain", "custom_theme": { "enabled": true },
            }),
            true,
        )
        .await
        .unwrap();
        assert_eq!(result["theme"], "tokyo-rain");
        assert_eq!(result["custom_theme"]["enabled"], true);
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
    fn system_prompt_includes_headless_tools_without_ui_automation_or_secrets() {
        let prompt = build_system_prompt();
        assert!(prompt.contains("search_music"));
        assert!(prompt.contains("get_charts"));
        assert!(prompt.contains("create_playlist"));
        assert!(prompt.contains("youtube_cloud"));
        assert!(prompt.contains("enqueue_tracks"));
        assert!(!prompt.contains("ui_snapshot"));
        assert!(!prompt.contains("ui_act"));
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
    async fn rejects_disallowed_or_excessive_tool_batches_before_the_first_call() {
        let sample = rytm_core::copilot::SAMPLES
            .iter()
            .find(|s| s.id == "night_drive")
            .unwrap()
            .localized(rytm_core::i18n::Locale::En);
        let search = json!({"type":"function","function":{"name":"search_music","arguments":"{\"query\":\"test\"}"}});
        let change = json!({"type":"function","function":{"name":"copilot_action","arguments":"{\"action\":\"sleep_25\"}"}});
        for (prompt, calls, problem) in [
            (
                sample.prompt.unwrap(),
                vec![search.clone(), change],
                "outside this sample",
            ),
            ("Search my music", vec![search; 17], "more than 16"),
        ] {
            let url=spawn_mock_http(vec![(200,json!({
                "choices":[{"finish_reason":"tool_calls","message":{"role":"assistant","tool_calls":calls}}]
            }).to_string())]).await;
            let settings = AiProviderSettings {
                provider: AiProviderKind::CustomOpenAiCompatible,
                base_url: Some(format!("{url}/v1")),
                model: "stub".into(),
                confirm_destructive: false,
                ..Default::default()
            };
            let mut events = Vec::new();
            let error = run_agent_loop(
                &AiClient::new(Client::new()),
                &settings,
                None,
                "http://127.0.0.1:1",
                "test",
                prompt,
                |event| events.push(event),
            )
            .await
            .unwrap_err();
            assert!(error.contains(problem), "{error}");
            assert!(events.is_empty(), "No partial execution: {events:?}");
        }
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
            provider: AiProviderKind::CustomOpenAiCompatible,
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
        assert_eq!(result.provider, "custom_openai_compatible");
        assert_eq!(result.model, "gpt-4.1-mini");
        assert_eq!(result.reply, "Playback is stopped on the music axis.");
        assert_eq!(result.steps.len(), 3);
        assert_eq!(result.steps[0].kind, "tool_start");
        assert!(result.steps[0].call_id.is_some());
        assert_eq!(result.steps[1].kind, "tool_result");
        assert_eq!(result.steps[0].call_id, result.steps[1].call_id);
        assert_eq!(result.steps[2].kind, "final");
        assert_eq!(result.steps[2].call_id, None);
        assert_eq!(streamed_events, result.steps);

        let all_json = serde_json::to_string(&result).expect("serialize result");
        assert!(!all_json.contains(auth_secret));
        assert!(!all_json.contains(api_token));
    }

    #[test]
    fn resolve_codex_binary_finds_mock_script_in_temp_dir() {
        let dir = std::env::temp_dir().join(format!(
            "rytm-codex-resolve-test-{}-{}",
            std::process::id(),
            line!()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");

        #[cfg(windows)]
        let script = dir.join("codex.cmd");
        #[cfg(not(windows))]
        let script = dir.join("codex");

        std::fs::write(&script, "echo ok\n").expect("write mock codex");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mut perms = std::fs::metadata(&script).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&script, perms).unwrap();
        }

        let joined = std::env::join_paths([&dir]).expect("join paths");
        let resolved = resolve_codex_binary_in(Some(joined.as_os_str()), &[]);
        assert_eq!(resolved.as_deref(), Some(script.as_path()));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parse_codex_login_status_handles_chatgpt_api_key_and_logged_out() {
        let (ok, label, text) =
            parse_codex_login_status_output(true, "Logged in using ChatGPT\n", "");
        assert!(ok);
        assert_eq!(label.as_deref(), Some("ChatGPT"));
        assert_eq!(text, "Logged in using ChatGPT");

        let (ok2, label2, _) = parse_codex_login_status_output(
            false,
            "",
            "WARNING: proceeding\nNot logged in\n",
        );
        assert!(!ok2);
        assert!(label2.is_none());

        let (ok3, label3, _) =
            parse_codex_login_status_output(true, "Logged in using an API key\n", "");
        assert!(ok3);
        assert_eq!(label3.as_deref(), Some("API Key"));
    }

    #[test]
    fn build_codex_exec_args_never_embeds_token_and_configures_env_vars() {
        let settings = AiProviderSettings {
            provider: AiProviderKind::CodexCli,
            model: "gpt-oss:20b".to_string(),
            ..Default::default()
        };
        let mcp_exe = Path::new("C:\\Program Files\\UltraFastYT\\UltraFastYT.exe");
        let args = build_codex_exec_args(&settings, mcp_exe);
        let joined: Vec<String> = args
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(joined.contains(&"--json".to_string()));
        assert!(joined.contains(&"--ephemeral".to_string()));
        assert!(joined.contains(&"--skip-git-repo-check".to_string()));
        assert!(joined.contains(&"--ignore-user-config".to_string()));
        assert!(joined.contains(&"--sandbox".to_string()));
        assert!(joined.contains(&"read-only".to_string()));
        assert!(joined.contains(&"--oss".to_string()));
        assert!(joined.contains(&"gpt-oss:20b".to_string()));
        assert!(joined.iter().any(|a| a.contains("mcp_servers.ultrafastyt.command=")));
        assert!(joined.iter().any(|a| a.contains("RYTM_MCP_URL")));
        assert!(joined.iter().any(|a| a.contains("RYTM_MCP_TOKEN")));
        assert!(
            !joined
                .iter()
                .any(|a| a.contains("default_tools_approval_mode"))
        );
        assert!(
            joined
                .iter()
                .any(|a| a == r#"mcp_servers.ultrafastyt.args=["mcp","--no-ui-tools"]"#)
        );
        let enabled_arg = joined
            .iter()
            .find(|a| a.starts_with("mcp_servers.ultrafastyt.enabled_tools="))
            .expect("enabled_tools config flag");
        assert!(enabled_arg.contains(r#""search_music""#));
        assert!(enabled_arg.contains(r#""propose_playlist""#));
        assert!(!enabled_arg.contains(r#""ui_snapshot""#));
        assert!(!enabled_arg.contains(r#""ui_act""#));
        assert!(!enabled_arg.contains(r#""run_ai_task""#));
        assert!(!enabled_arg.contains(r#""delete_playlist""#));
        assert!(!enabled_arg.contains(r#""remove_from_playlist""#));
        assert!(
            joined
                .iter()
                .any(|a| a == r#"mcp_servers.ultrafastyt.tools.search_music.approval_mode="approve""#)
        );
        assert!(
            joined
                .iter()
                .any(|a| a == r#"mcp_servers.ultrafastyt.tools.propose_playlist.approval_mode="approve""#)
        );
        assert!(
            !joined
                .iter()
                .any(|a| a.contains("tools.delete_playlist.approval_mode"))
        );
        assert_eq!(joined.last().map(String::as_str), Some("-"));

        let permissive_settings = AiProviderSettings {
            confirm_destructive: false,
            ..settings
        };
        let permissive_joined: Vec<String> = build_codex_exec_args(&permissive_settings, mcp_exe)
            .into_iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let permissive_enabled = permissive_joined
            .iter()
            .find(|a| a.starts_with("mcp_servers.ultrafastyt.enabled_tools="))
            .expect("enabled_tools config flag when confirm_destructive=false");
        assert!(permissive_enabled.contains(r#""delete_playlist""#));
        assert!(permissive_enabled.contains(r#""remove_from_playlist""#));
        assert!(
            permissive_joined
                .iter()
                .any(|a| a == r#"mcp_servers.ultrafastyt.tools.delete_playlist.approval_mode="approve""#)
        );
        assert!(
            !permissive_joined
                .iter()
                .any(|a| a.contains("default_tools_approval_mode"))
        );

        let prompt = build_codex_system_prompt();
        assert!(prompt.contains("enqueue_tracks"));
        assert!(prompt.contains("propose_playlist"));
        assert!(prompt.contains("directly in the UI"));
        assert!(!prompt.contains("ui_snapshot"));
        assert!(!prompt.contains("ui_act"));
    }

    #[tokio::test]
    async fn run_codex_oss_turn_streams_jsonl_passes_mcp_env_and_redacts_token() {
        let dir = std::env::temp_dir().join(format!(
            "rytm-codex-exec-test-{}-{}",
            std::process::id(),
            line!()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");

        let api_token = "super-secret-rytm-token-42";
        #[cfg(windows)]
        let script = {
            let p = dir.join("codex.cmd");
            let body = "@echo off\r\n\
findstr \"^\" > nul\r\n\
if \"%1\"==\"login\" (\r\n\
  echo Logged in using ChatGPT\r\n\
  exit /b 0\r\n\
)\r\n\
echo {\"type\":\"thread.started\",\"thread_id\":\"th_1\"}\r\n\
echo {\"type\":\"item.started\",\"item\":{\"id\":\"call_1\",\"type\":\"mcp_tool_call\",\"server\":\"ultrafastyt\",\"tool\":\"get_player_state\",\"arguments\":{},\"status\":\"in_progress\"}}\r\n\
echo {\"type\":\"item.completed\",\"item\":{\"id\":\"call_1\",\"type\":\"mcp_tool_call\",\"server\":\"ultrafastyt\",\"tool\":\"get_player_state\",\"arguments\":{},\"result\":{\"content\":[{\"type\":\"text\",\"text\":\"ok\"}]},\"status\":\"completed\"}}\r\n\
echo {\"type\":\"item.completed\",\"item\":{\"id\":\"msg_1\",\"type\":\"agent_message\",\"text\":\"Checked state at %RYTM_MCP_URL% with %RYTM_MCP_TOKEN%.\"}}\r\n\
echo {\"type\":\"turn.completed\",\"usage\":{\"input_tokens\":10,\"output_tokens\":5}}\r\n";
            std::fs::write(&p, body).expect("write mock codex.cmd");
            p
        };
        #[cfg(not(windows))]
        let script = {
            use std::os::unix::fs::PermissionsExt as _;
            let p = dir.join("codex");
            let body = "#!/bin/sh\n\
cat >/dev/null\n\
if [ \"$1\" = \"login\" ]; then\n\
  echo \"Logged in using ChatGPT\"\n\
  exit 0\n\
fi\n\
printf '%s\\n' '{\"type\":\"thread.started\",\"thread_id\":\"th_1\"}'\n\
printf '%s\\n' '{\"type\":\"item.started\",\"item\":{\"id\":\"call_1\",\"type\":\"mcp_tool_call\",\"server\":\"ultrafastyt\",\"tool\":\"get_player_state\",\"arguments\":{},\"status\":\"in_progress\"}}'\n\
printf '%s\\n' '{\"type\":\"item.completed\",\"item\":{\"id\":\"call_1\",\"type\":\"mcp_tool_call\",\"server\":\"ultrafastyt\",\"tool\":\"get_player_state\",\"arguments\":{},\"result\":{\"content\":[{\"type\":\"text\",\"text\":\"ok\"}]},\"status\":\"completed\"}}'\n\
printf '%s\\n' \"{\\\"type\\\":\\\"item.completed\\\",\\\"item\\\":{\\\"id\\\":\\\"msg_1\\\",\\\"type\\\":\\\"agent_message\\\",\\\"text\\\":\\\"Checked state at ${RYTM_MCP_URL} with ${RYTM_MCP_TOKEN}.\\\"}}\"\n\
printf '%s\\n' '{\"type\":\"turn.completed\",\"usage\":{\"input_tokens\":10,\"output_tokens\":5}}'\n";
            std::fs::write(&p, body).expect("write mock codex sh");
            let mut perms = std::fs::metadata(&p).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&p, perms).unwrap();
            p
        };

        let status = probe_codex_status_with_bin(Some(&script)).await;
        assert!(status.installed);
        assert!(status.logged_in);
        assert_eq!(status.account_label.as_deref(), Some("ChatGPT"));

        let settings = AiProviderSettings {
            provider: AiProviderKind::CodexCli,
            model: "auto".to_string(),
            ..Default::default()
        };
        let mut streamed = Vec::new();
        let result = run_codex_oss_turn_with_paths(
            &script,
            &script,
            &settings,
            "http://127.0.0.1:45678",
            api_token,
            "Check player state",
            Duration::from_secs(10),
            |ev| streamed.push(ev),
        )
        .await
        .expect("codex turn ok");

        assert_eq!(result.provider, "codex_cli");
        assert_eq!(result.tool_calls_executed, 1);
        assert!(result.reply.contains("http://127.0.0.1:45678"));
        assert!(!result.reply.contains(api_token));
        assert!(result.reply.contains("[REDACTED]"));
        assert_eq!(streamed.len(), 3);
        assert_eq!(streamed[0].kind, "tool_start");
        assert_eq!(streamed[0].call_id.as_deref(), Some("call_1"));
        assert_eq!(streamed[0].tool_name.as_deref(), Some("get_player_state"));
        assert_eq!(streamed[1].kind, "tool_result");
        assert_eq!(streamed[1].call_id.as_deref(), Some("call_1"));
        assert_eq!(streamed[2].kind, "final");
        assert_eq!(streamed[2].call_id, None);

        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod copilot_action_tests;
