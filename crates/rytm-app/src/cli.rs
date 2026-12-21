//! Command-line interface for `rytm` (RustYouTubeMusic) and `ryt` (RustYoutube).

use std::path::{Path, PathBuf};
use std::time::Duration;

use clap::{Parser, Subcommand, ValueEnum};
use reqwest::Method;
use rytm_core::copilot::{ActionReply, SAMPLES, sample as copilot_sample};
use rytm_core::i18n::Locale;
use rytm_core::{
    AppAxis, MusicSearchResults, MusicShelfPlaylist, PlaybackSnapshot, Playlist, QueueState, Track,
};
use rytm_innertube::parse_url;
use rytm_win::ipc::{
    forward_command, read_instance_info, InstanceCommand, InstanceInfo, InstanceReply,
};
use serde_json::{json, Map, Value};

const LOCAL_HTTP_TIMEOUT: Duration = Duration::from_secs(15);
const UI_HTTP_TIMEOUT: Duration = Duration::from_secs(20);
const AI_HTTP_TIMEOUT: Duration = Duration::from_secs(120);

/// Top-level CLI options shared by `rytm` and `ryt`.
#[derive(Parser, Debug, Clone)]
#[command(
    name = "rytm",
    version = crate::updater::current_version(),
    about = "UltraFastYT — YT & YTM UltraFast desktop client"
)]
pub struct CliArgs {
    /// Launch directly into the YouTube cinema axis.
    #[arg(long, overrides_with = "youtube")]
    pub youtube: bool,

    /// Explicit initial axis (`music` or `youtube`).
    #[arg(long, value_enum)]
    pub axis: Option<AxisArg>,

    /// Start in ultra-compact 360x112 mini-player mode.
    #[arg(long)]
    pub mini: bool,

    /// Run headless HTTP + WebSocket server without opening a native window.
    #[arg(long)]
    pub web: bool,

    /// Open the legacy WebView desktop shell.
    #[arg(long, conflicts_with = "web")]
    pub legacy_webview: bool,

    #[arg(long, hide = true, conflicts_with_all = ["web", "legacy_webview"])]
    pub auth_window: bool,

    #[arg(long, hide = true, requires = "auth_window")]
    pub auth_switch_account: bool,

    /// Localhost TCP port to bind (`0` picks an ephemeral free port).
    #[arg(long, default_value_t = 0)]
    pub port: u16,

    /// Store config, SQLite library, and audio cache in `rytm-portable` next to the binary.
    #[arg(long)]
    pub portable: bool,

    /// Disable the Windows system tray icon.
    #[arg(long)]
    pub no_tray: bool,

    /// Print the authenticated localhost URL (`http://127.0.0.1:<port>/?token=<token>`) and flush immediately.
    #[arg(long)]
    pub print_url: bool,

    /// Emit machine-readable JSON output for CLI subcommands.
    #[arg(long, global = true)]
    pub json: bool,

    /// YouTube search phrase or video URL to play when launching Cinema.
    #[arg(value_name = "QUERY_OR_URL")]
    pub target: Option<String>,

    /// Control an already-running instance via local IPC.
    #[command(subcommand)]
    pub command: Option<CliCommand>,
}

/// CLI flag values for `--axis`.
#[derive(ValueEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum AxisArg {
    Music,
    Youtube,
}

impl From<AxisArg> for AppAxis {
    fn from(value: AxisArg) -> Self {
        match value {
            AxisArg::Music => AppAxis::Music,
            AxisArg::Youtube => AppAxis::YouTube,
        }
    }
}

/// Subcommands forwarded to a running `rytm` / `ryt` instance or run directly.
#[derive(Subcommand, Debug, Clone, PartialEq, Eq)]
pub enum CliCommand {
    /// Resume playback, or search & play a query / YouTube URL.
    Play {
        /// Optional track title, artist, or YouTube URL.
        #[arg(trailing_var_arg = true)]
        query: Vec<String>,
    },
    /// Pause playback.
    Pause,
    /// Skip to the next track in the queue.
    Next,
    /// Go to the previous track or restart the current track.
    Prev,
    /// Print current playback status.
    Status,
    /// Search YouTube Music through the running instance.
    Search {
        /// Search terms.
        #[arg(trailing_var_arg = true, required = true)]
        query: Vec<String>,
    },
    /// Switch to the YouTube cinema axis, optionally searching a query.
    Yt {
        /// Optional YouTube search query.
        #[arg(trailing_var_arg = true)]
        query: Vec<String>,
    },
    /// Start the MCP stdio JSON-RPC 2.0 server.
    Mcp {
        /// Base URL of a running rytm server (defaults to instance.json).
        #[arg(long)]
        url: Option<String>,
        /// Auth token for the target rytm server (defaults to instance.json).
        #[arg(long)]
        token: Option<String>,
        /// Disable Browser-Use UI DOM automation tools (`ui_snapshot`, `ui_act`) and `ultrafastyt://ui/tree`.
        #[arg(long)]
        no_ui_tools: bool,
    },
    /// Run a Copilot sample or ask the configured AI assistant.
    Ai {
        /// Natural-language prompt for the assistant.
        #[arg(trailing_var_arg = true, required_unless_present_any = ["samples", "sample", "eq"], conflicts_with_all = ["samples", "sample", "eq"])]
        prompt: Vec<String>,
        /// List Copilot samples offline. Entries marked AI use your configured provider.
        #[arg(long, conflicts_with_all = ["sample", "eq"])]
        samples: bool,
        /// Run the sample with this ID. See --samples for IDs and connection requirements.
        #[arg(long, conflicts_with = "eq")]
        sample: Option<String>,
        /// Language for the sample catalog and requests.
        #[arg(long, value_parser = ["ja", "en"], conflicts_with_all = ["prompt", "eq"])]
        lang: Option<String>,
        /// Preview for 20 seconds, use just this track, restore, save globally or undo a save.
        #[arg(long, requires = "offer", value_parser = ["preview","track","restore","save","undo"])]
        eq: Option<String>,
        /// EQ offer ID from a previous sample on this player.
        #[arg(long, requires = "eq")]
        offer: Option<String>,
    },
    /// Manage local and YouTube Music cloud playlists.
    Playlist {
        #[command(subcommand)]
        action: PlaylistCliAction,
    },
    /// Inspect or clear the playback queue.
    Queue {
        #[command(subcommand)]
        action: QueueCliAction,
    },
    /// Switch the active application axis (`music` or `youtube`).
    Axis {
        /// Target axis (`music` or `youtube`).
        #[arg(value_enum)]
        axis: AxisArg,
    },
    /// Inspect or drive the live UI DOM (Browser-Use bridge).
    Ui {
        #[command(subcommand)]
        action: UiCliAction,
    },
    /// Check for or install an UltraFastYT update.
    Update {
        /// Check availability without downloading or restarting.
        #[arg(long)]
        check: bool,
        /// Select a specific newer release by version.
        #[arg(long)]
        version: Option<String>,
        /// Consider stable releases only.
        #[arg(long)]
        stable_only: bool,
        /// Leave UltraFastYT closed after applying the update.
        #[arg(long)]
        no_relaunch: bool,
        /// Allow updates to a Cargo development build.
        #[arg(long)]
        allow_dev: bool,
        /// Report what would update without downloading or restarting.
        #[arg(long)]
        dry_run: bool,
    },
    /// Add UltraFastYT to the Start Menu or application menu.
    Install {
        /// Install root (default: `%LOCALAPPDATA%\RustYouTubeMusic`, `~/.local`,
        /// or `~/Applications/UltraFastYT.app`).
        #[arg(long)]
        install_dir: Option<PathBuf>,
        /// Register this executable where it is instead of copying it.
        #[arg(long)]
        in_place: bool,
        /// Skip the Windows Desktop shortcut.
        #[arg(long)]
        no_desktop: bool,
        /// Do not start UltraFastYT at sign-in (removes an earlier entry).
        #[arg(long)]
        no_startup: bool,
        /// Skip adding the Windows `bin` folder to the user PATH.
        #[arg(long)]
        no_path: bool,
        /// Provide the `rytm` command only, without `ryt`.
        #[arg(long)]
        music_only: bool,
        /// Show planned changes without applying them.
        #[arg(long)]
        dry_run: bool,
    },
    /// Remove what `install` created; user settings and library are kept.
    Uninstall {
        /// Install root given to `install`, when it was not the default.
        #[arg(long)]
        install_dir: Option<PathBuf>,
        /// Remove menu entries and registrations but keep installed files.
        #[arg(long)]
        keep_binaries: bool,
        /// Show planned changes without applying them.
        #[arg(long)]
        dry_run: bool,
    },
}

/// Playlist management subcommands (`rytm playlist ...`).
#[derive(Subcommand, Debug, Clone, PartialEq, Eq)]
pub enum PlaylistCliAction {
    /// List local and YouTube Music cloud playlists.
    List,
    /// Create a local or YouTube Music cloud playlist.
    Create {
        /// Playlist name.
        name: String,
        /// Optional playlist description.
        #[arg(long, default_value = "")]
        description: String,
        /// Create on YouTube Music cloud instead of the local library.
        #[arg(long)]
        cloud: bool,
        /// Cloud playlist privacy (`private`, `unlisted`, or `public`).
        #[arg(long, default_value = "private")]
        privacy: String,
        /// Track/video IDs to include in the new playlist.
        #[arg(long = "video-id")]
        video_ids: Vec<String>,
        /// Search queries resolved to their top song and added to the playlist.
        #[arg(long = "query")]
        queries: Vec<String>,
    },
    /// Add tracks by video ID or search query to an existing playlist.
    Add {
        /// Target playlist ID.
        playlist_id: String,
        /// Target a YouTube Music cloud playlist instead of a local playlist.
        #[arg(long)]
        cloud: bool,
        /// Track/video IDs to add.
        #[arg(long = "video-id")]
        video_ids: Vec<String>,
        /// Search queries resolved to their top song and added.
        #[arg(long = "query")]
        queries: Vec<String>,
    },
    /// Remove a track from a local or cloud playlist.
    Remove {
        /// Target playlist ID.
        playlist_id: String,
        /// Track or video ID to remove.
        track_id: String,
        /// Target a YouTube Music cloud playlist instead of a local playlist.
        #[arg(long)]
        cloud: bool,
        /// Cloud playlist `set_video_id` disambiguator when removing duplicates.
        #[arg(long)]
        set_video_id: Option<String>,
    },
    /// Delete a local playlist.
    Delete {
        /// Local playlist ID to delete.
        playlist_id: String,
    },
}

/// Queue subcommands (`rytm queue ...`).
#[derive(Subcommand, Debug, Clone, PartialEq, Eq)]
pub enum QueueCliAction {
    /// Print the current playback queue.
    List,
    /// Clear all items from the playback queue.
    Clear,
}

/// UI control subcommands (`rytm ui ...`) for the active desktop or web window.
#[derive(Subcommand, Debug, Clone, PartialEq, Eq)]
pub enum UiCliAction {
    /// Capture an interactive UI snapshot with numeric `ref` IDs (`snapshot`, `click`, `navigate`, `wait` in native GPUI; `type`/`select`/`scroll` require web DOM).
    Snapshot {
        /// Maximum interactive elements to include (1..=500).
        #[arg(long, default_value_t = 120)]
        max_elements: usize,
    },
    /// Click a visible interactive UI element by `ref`, `#id` selector, or label text.
    Click {
        /// Numeric `ref` from `rytm ui snapshot`.
        #[arg(long)]
        r#ref: Option<u32>,
        /// Optional snapshot sequence from `rytm ui snapshot` to reject stale refs.
        #[arg(long)]
        snapshot_seq: Option<u64>,
        /// `#id` (native GPUI) or CSS selector (web DOM) fallback when `--ref` is omitted.
        #[arg(long)]
        selector: Option<String>,
    },
    /// Type text into an input element by `ref` or CSS selector (web DOM only).
    Type {
        /// Numeric `data-ai-ref` from `rytm ui snapshot`.
        #[arg(long)]
        r#ref: Option<u32>,
        /// CSS selector fallback when `--ref` is omitted.
        #[arg(long)]
        selector: Option<String>,
        /// Text to enter into the input.
        text: String,
        /// Press Enter / submit form after typing.
        #[arg(long)]
        submit: bool,
    },
    /// Choose an option in a `<select>` element by `ref` or CSS selector (web DOM only).
    Select {
        /// Numeric `data-ai-ref` from `rytm ui snapshot`.
        #[arg(long)]
        r#ref: Option<u32>,
        /// CSS selector fallback when `--ref` is omitted.
        #[arg(long)]
        selector: Option<String>,
        /// Option value (or label fallback) to select.
        value: String,
    },
    /// Scroll the active view or a target container vertically (web DOM only).
    Scroll {
        /// Vertical scroll delta in pixels.
        #[arg(long, default_value_t = 400, allow_hyphen_values = true)]
        delta_y: i32,
        /// Optional CSS selector of a specific scroll container.
        #[arg(long)]
        selector: Option<String>,
    },
    /// Navigate to a UI view and/or switch the active axis.
    Navigate {
        /// Target view/tab identifier (e.g. `home`, `search`, `library`, `liked`, `playlists`, `history`).
        #[arg(long)]
        view: Option<String>,
        /// Target axis (`music` or `youtube`).
        #[arg(long, value_enum)]
        axis: Option<AxisArg>,
    },
}

impl CliArgs {
    /// Resolve the startup axis while respecting compile-time feature gating.
    pub fn resolve_initial_axis(&self, default_axis: AppAxis) -> AppAxis {
        let requested = if self.youtube {
            AppAxis::YouTube
        } else if let Some(axis) = self.axis {
            axis.into()
        } else {
            default_axis
        };

        #[cfg(not(feature = "rustyoutube"))]
        if requested == AppAxis::YouTube {
            tracing::warn!(
                "binary was compiled without the `rustyoutube` feature; falling back to Music axis"
            );
            return AppAxis::Music;
        }

        requested
    }

    pub(crate) fn cinema_launch_command(&self, initial_axis: AppAxis) -> Option<InstanceCommand> {
        if initial_axis != AppAxis::YouTube || self.web || self.legacy_webview {
            return None;
        }
        let query = self.target.as_deref()?.trim();
        (!query.is_empty()).then(|| InstanceCommand::Yt {
            query: Some(query.to_owned()),
        })
    }
}

/// Execute a CLI subcommand against the running instance described in `data_dir`.
pub async fn execute_subcommand(data_dir: &Path, command: &CliCommand) -> Result<String, String> {
    execute_subcommand_with_format(data_dir, command, false).await
}

/// Execute a CLI subcommand against the running instance described in `data_dir`,
/// formatting the response as JSON when `json_output` is `true`.
pub async fn execute_subcommand_with_format(
    data_dir: &Path,
    command: &CliCommand,
    json_output: bool,
) -> Result<String, String> {
    match command {
        CliCommand::Pause => forward_and_format(data_dir, &InstanceCommand::Pause, json_output).await,
        CliCommand::Next => forward_and_format(data_dir, &InstanceCommand::Next, json_output).await,
        CliCommand::Prev => forward_and_format(data_dir, &InstanceCommand::Prev, json_output).await,
        CliCommand::Status => {
            if json_output {
                let client = LocalInstanceClient::connect(data_dir, LOCAL_HTTP_TIMEOUT)?;
                let snap: PlaybackSnapshot = client.get_typed("/api/player/state").await?;
                pretty_json(&snap)
            } else {
                forward_and_format(data_dir, &InstanceCommand::Status, false).await
            }
        }
        CliCommand::Yt { query } => {
            let joined = join_non_empty(query);
            forward_and_format(data_dir, &InstanceCommand::Yt { query: joined }, json_output).await
        }
        CliCommand::Play { query } => {
            let Some(query_str) = join_non_empty(query) else {
                return forward_and_format(data_dir, &InstanceCommand::Play, json_output).await;
            };
            play_query_on_instance(data_dir, &query_str, json_output).await
        }
        CliCommand::Search { query } => {
            let query_str = join_non_empty(query)
                .ok_or_else(|| "search query cannot be empty".to_string())?;
            search_on_instance(data_dir, &query_str, json_output).await
        }
        CliCommand::Mcp { .. } => Err(
            "`rytm mcp` runs the stdio JSON-RPC 2.0 server directly via `run_app` and cannot be executed as a forwarded subcommand"
                .to_string(),
        ),
        CliCommand::Install { .. } | CliCommand::Uninstall { .. } => Err(
            "`rytm install` and `rytm uninstall` run locally via `run_app` and cannot be executed as a forwarded subcommand"
                .to_string(),
        ),
        CliCommand::Update { .. } => Err("`rytm update` runs locally via `run_app`".into()),
        CliCommand::Ai { prompt, samples, sample, lang, eq, offer } => {
            let language = lang.as_deref().and_then(Locale::from_code).unwrap_or_else(Locale::detect);
            if *samples {
                return format_samples(language,json_output);
            }
            if let Some(id) = sample {
                let item = copilot_sample(id).ok_or_else(||format!("Unknown sample '{id}'. Run ai --samples to see the available IDs."))?.localized(language);
                if let Some(text) = item.prompt {
                    return run_ai_on_instance(data_dir, text, json_output).await;
                }
                let client = LocalInstanceClient::connect(data_dir, LOCAL_HTTP_TIMEOUT)?;
                let reply: ActionReply = client.post_typed("/api/ai/action",&json!({
                    "action":id,"locale":language.code(),"publish":true
                })).await?;
                return if json_output { pretty_json(&reply) } else { Ok(format_local_reply(reply)) };
            }
            if let (Some(operation),Some(id)) = (eq,offer) {
                let client = LocalInstanceClient::connect(data_dir, LOCAL_HTTP_TIMEOUT)?;
                let receipt = client.post_json("/api/ai/eq",&json!({"operation":operation,"id":id})).await?;
                return if json_output {pretty_json(&receipt)} else {
                    let status = receipt["status"].as_str().ok_or("Missing EQ status from player")?;
                    Ok(format!("EQ · {status} · {id}"))
                };
            }
            let prompt_str = join_non_empty(prompt)
                .ok_or_else(|| "AI prompt cannot be empty".to_string())?;
            run_ai_on_instance(data_dir, &prompt_str, json_output).await
        }
        CliCommand::Playlist { action } => {
            execute_playlist_action(data_dir, action, json_output).await
        }
        CliCommand::Queue { action } => {
            execute_queue_action(data_dir, action, json_output).await
        }
        CliCommand::Axis { axis } => {
            switch_axis_on_instance(data_dir, (*axis).into(), json_output).await
        }
        CliCommand::Ui { action } => execute_ui_action(data_dir, action, json_output).await,
    }
}

fn join_non_empty(parts: &[String]) -> Option<String> {
    let joined = parts.join(" ").trim().to_string();
    if joined.is_empty() {
        None
    } else {
        Some(joined)
    }
}

fn pretty_json<T: serde::Serialize + ?Sized>(value: &T) -> Result<String, String> {
    serde_json::to_string_pretty(value).map_err(|e| format!("json serialization error: {e}"))
}

async fn forward_and_format(
    data_dir: &Path,
    cmd: &InstanceCommand,
    json_output: bool,
) -> Result<String, String> {
    let reply: InstanceReply = forward_command(data_dir, cmd)
        .await
        .map_err(|e| format!("could not reach running rytm instance: {e}"))?;
    if reply.ok {
        if json_output {
            pretty_json(&reply)
        } else {
            Ok(reply.message)
        }
    } else {
        Err(reply.message)
    }
}

fn load_instance(data_dir: &Path) -> Result<InstanceInfo, String> {
    match read_instance_info(data_dir) {
        Ok(Some(info)) => Ok(info),
        Ok(None) => Err("no running rytm instance found (instance.json missing)".to_string()),
        Err(err) => Err(format!("failed to read instance info: {err}")),
    }
}

/// Build an HTTP client restricted to direct localhost connections so ambient
/// `HTTP_PROXY` / `HTTPS_PROXY` variables never intercept `127.0.0.1` traffic
/// or expose `X-Rytm-Token`.
fn build_localhost_http_client(timeout: Duration) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .no_proxy()
        .timeout(timeout)
        .build()
        .map_err(|e| format!("http client error: {e}"))
}

struct LocalInstanceClient {
    http: reqwest::Client,
    base_url: String,
    token: String,
}

impl LocalInstanceClient {
    fn connect(data_dir: &Path, timeout: Duration) -> Result<Self, String> {
        let info = load_instance(data_dir)?;
        let http = build_localhost_http_client(timeout)?;
        Ok(Self {
            http,
            base_url: format!("http://127.0.0.1:{}", info.port),
            token: info.token,
        })
    }

    async fn send_json(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Value, String> {
        let url = format!("{}{}", self.base_url, path);
        let mut req = self
            .http
            .request(method.clone(), &url)
            .header("X-Rytm-Token", &self.token);
        if let Some(payload) = body {
            req = req.json(payload);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| format!("{method} {path} failed: {e}"))?;
        let status = resp.status();
        let text = resp
            .text()
            .await
            .map_err(|e| format!("failed reading response from {path}: {e}"))?;
        if !status.is_success() {
            if let Ok(err_json) = serde_json::from_str::<Value>(&text) {
                if let Some(msg) = err_json.get("error").and_then(Value::as_str) {
                    return Err(format!("{path} returned {status}: {msg}"));
                }
            }
            let trimmed = text.trim();
            return Err(if trimmed.is_empty() {
                format!("{path} returned {status}")
            } else {
                format!("{path} returned {status}: {trimmed}")
            });
        }
        if text.trim().is_empty() {
            return Ok(json!({ "ok": true }));
        }
        serde_json::from_str(&text)
            .map_err(|e| format!("invalid JSON response from {path}: {e}"))
    }

    async fn get_json(&self, path: &str) -> Result<Value, String> {
        self.send_json(Method::GET, path, None).await
    }

    async fn post_json(&self, path: &str, body: &Value) -> Result<Value, String> {
        self.send_json(Method::POST, path, Some(body)).await
    }

    async fn delete_json(&self, path: &str) -> Result<Value, String> {
        self.send_json(Method::DELETE, path, None).await
    }

    async fn get_typed<T: serde::de::DeserializeOwned>(&self, path: &str) -> Result<T, String> {
        let value = self.get_json(path).await?;
        serde_json::from_value(value).map_err(|e| format!("unexpected response from {path}: {e}"))
    }

    async fn post_typed<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        body: &Value,
    ) -> Result<T, String> {
        let value = self.post_json(path, body).await?;
        serde_json::from_value(value).map_err(|e| format!("unexpected response from {path}: {e}"))
    }

    async fn delete_typed<T: serde::de::DeserializeOwned>(&self, path: &str) -> Result<T, String> {
        let value = self.delete_json(path).await?;
        serde_json::from_value(value).map_err(|e| format!("unexpected response from {path}: {e}"))
    }
}

async fn play_query_on_instance(
    data_dir: &Path,
    query: &str,
    json_output: bool,
) -> Result<String, String> {
    let client = LocalInstanceClient::connect(data_dir, LOCAL_HTTP_TIMEOUT)?;
    let parsed = parse_url(query);
    let payload = if let Some(video_id) = parsed.video_id {
        json!({
            "video_id": video_id,
            "axis": "music",
            "position_ms": parsed.position_ms,
        })
    } else {
        let search_path = format!(
            "/api/music/search?q={}&filter=songs",
            urlencoding_query(query)
        );
        let results: MusicSearchResults = client.get_typed(&search_path).await?;
        let first = results
            .tracks
            .into_iter()
            .next()
            .ok_or_else(|| format!("no tracks found for `{query}`"))?;
        json!({
            "track": first,
            "axis": "music",
        })
    };

    let snap: PlaybackSnapshot = client.post_typed("/api/player/play", &payload).await?;
    if json_output {
        return pretty_json(&snap);
    }

    if let Some(track) = snap.current_track {
        Ok(format!("Playing: {} — {}", track.title, track.artist))
    } else {
        Ok("Playback started".to_string())
    }
}

fn format_track_duration(duration_ms: u64) -> String {
    if duration_ms == 0 {
        return "--:--".to_string();
    }
    let seconds = duration_ms / 1000;
    format!("{:02}:{:02}", seconds / 60, seconds % 60)
}

async fn search_on_instance(
    data_dir: &Path,
    query: &str,
    json_output: bool,
) -> Result<String, String> {
    let client = LocalInstanceClient::connect(data_dir, LOCAL_HTTP_TIMEOUT)?;
    let path = format!("/api/music/search?q={}&filter=all", urlencoding_query(query));
    let results: MusicSearchResults = client.get_typed(&path).await?;

    if json_output {
        return pretty_json(&results);
    }

    if results.tracks.is_empty() {
        return Ok(format!("No results for `{query}`."));
    }

    let mut lines = Vec::with_capacity(results.tracks.len().min(10));
    for (idx, track) in results.tracks.iter().take(10).enumerate() {
        lines.push(format!(
            "{:>2}. {} — {} ({}) [{}]",
            idx + 1,
            track.title,
            track.artist,
            format_track_duration(track.duration_ms),
            track.id
        ));
    }
    Ok(lines.join("\n"))
}

fn format_samples(locale: Locale, json_output: bool) -> Result<String, String> {
    let list: Vec<_> = SAMPLES.iter().map(|s| s.localized(locale)).collect();
    if json_output {
        return pretty_json(&list);
    }
    let mut lines = Vec::with_capacity(list.len());
    for item in list {
        let mode = if item.prompt.is_some() {
            "AI"
        } else if locale == Locale::Ja {
            "端末内"
        } else {
            "Local"
        };
        lines.push(format!(
            "[{mode}] {}  {} · {}",
            item.id,
            item.group.label(locale),
            item.title
        ));
    }
    Ok(lines.join("\n"))
}

fn format_local_reply(reply: ActionReply) -> String {
    let mut lines = vec![reply.reply];
    if let Some(eq) = reply.eq {
        lines.push(format!("{} · {:?} dB", eq.title, eq.bands_db));
        lines.push(format!("--offer {}", eq.id));
    }
    if let Some(proposal) = reply.proposal {
        for (i, track) in proposal.tracks.iter().enumerate() {
            lines.push(format!("{}. {} · {}", i + 1, track.title, track.artist));
        }
    }
    lines.join("\n")
}

async fn run_ai_on_instance(
    data_dir: &Path,
    prompt: &str,
    json_output: bool,
) -> Result<String, String> {
    let client = LocalInstanceClient::connect(data_dir, AI_HTTP_TIMEOUT)?;
    let response = client
        .post_json("/api/ai/run", &json!({ "prompt": prompt }))
        .await?;

    if json_output {
        return pretty_json(&response);
    }

    Ok(format_ai_run_response(&response))
}

fn format_ai_run_response(value: &Value) -> String {
    let mut lines = Vec::new();
    let reply = value
        .get("reply")
        .and_then(Value::as_str)
        .unwrap_or("(no reply)");
    lines.push(reply.to_string());

    if let Some(steps) = value.get("steps").and_then(Value::as_array) {
        if !steps.is_empty() {
            lines.push(String::new());
            lines.push("Steps:".to_string());
            for (idx, step) in steps.iter().enumerate() {
                let num = step
                    .get("step")
                    .and_then(Value::as_u64)
                    .unwrap_or((idx + 1) as u64);
                let tool = step
                    .get("tool_name")
                    .or_else(|| step.get("tool"))
                    .and_then(Value::as_str)
                    .unwrap_or("step");
                let summary = step
                    .get("summary")
                    .or_else(|| step.get("output"))
                    .or_else(|| step.get("status"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if summary.is_empty() {
                    lines.push(format!("  {num}. {tool}"));
                } else {
                    lines.push(format!("  {num}. [{tool}] {summary}"));
                }
            }
        }
    }

    lines.join("\n")
}

struct ResolvedPlaylistTracks {
    tracks: Vec<Track>,
    video_ids: Vec<String>,
    unresolved_queries: Vec<String>,
}

async fn resolve_playlist_tracks(
    client: &LocalInstanceClient,
    video_ids: &[String],
    queries: &[String],
    need_full_tracks: bool,
) -> Result<ResolvedPlaylistTracks, String> {
    let mut resolved_tracks = Vec::new();
    let mut resolved_ids = Vec::new();
    let mut unresolved_queries = Vec::new();

    for raw_id in video_ids {
        let vid = raw_id.trim();
        if vid.is_empty() {
            continue;
        }
        resolved_ids.push(vid.to_string());
        if need_full_tracks {
            resolved_tracks.push(lookup_track_or_minimal(client, vid).await);
        }
    }

    for raw_query in queries {
        let query = raw_query.trim();
        if query.is_empty() {
            continue;
        }
        let search_path = format!(
            "/api/music/search?q={}&filter=songs",
            urlencoding_query(query)
        );
        let results: MusicSearchResults = client.get_typed(&search_path).await?;
        if let Some(track) = results
            .tracks
            .into_iter()
            .find(|t| !t.id.trim().is_empty())
        {
            resolved_ids.push(track.id.clone());
            if need_full_tracks {
                resolved_tracks.push(track);
            }
        } else {
            unresolved_queries.push(query.to_string());
        }
    }

    Ok(ResolvedPlaylistTracks {
        tracks: resolved_tracks,
        video_ids: resolved_ids,
        unresolved_queries,
    })
}

async fn lookup_track_or_minimal(client: &LocalInstanceClient, video_id: &str) -> Track {
    let search_path = format!(
        "/api/music/search?q={}&filter=songs",
        urlencoding_query(video_id)
    );
    if let Ok(results) = client.get_typed::<MusicSearchResults>(&search_path).await {
        if let Some(matched) = results.tracks.into_iter().find(|t| t.id == video_id) {
            return matched;
        }
    }
    Track {
        id: video_id.to_string(),
        title: video_id.to_string(),
        artist: "Unknown".to_string(),
        ..Track::default()
    }
}

async fn execute_playlist_action(
    data_dir: &Path,
    action: &PlaylistCliAction,
    json_output: bool,
) -> Result<String, String> {
    let client = LocalInstanceClient::connect(data_dir, LOCAL_HTTP_TIMEOUT)?;
    match action {
        PlaylistCliAction::List => {
            let local_val = client.get_json("/api/library/playlists").await?;
            let local_playlists: Vec<Playlist> = serde_json::from_value(
                local_val
                    .get("playlists")
                    .cloned()
                    .unwrap_or_else(|| json!([])),
            )
            .map_err(|e| format!("invalid local playlists payload: {e}"))?;

            let (cloud_playlists, cloud_error): (Vec<MusicShelfPlaylist>, Option<String>) =
                match client.get_json("/api/music/cloud/playlists").await {
                    Ok(cloud_val) => {
                        let parsed = serde_json::from_value(
                            cloud_val
                                .get("playlists")
                                .cloned()
                                .unwrap_or_else(|| json!([])),
                        )
                        .map_err(|e| format!("invalid cloud playlists payload: {e}"))?;
                        (parsed, None)
                    }
                    Err(err) => (Vec::new(), Some(err)),
                };

            if json_output {
                let mut payload = json!({
                    "local_playlists": local_playlists,
                    "cloud_playlists": cloud_playlists,
                });
                if let Some(err) = cloud_error {
                    if let Some(obj) = payload.as_object_mut() {
                        obj.insert("cloud_error".to_string(), json!(err));
                    }
                }
                return pretty_json(&payload);
            }

            let mut lines = Vec::new();
            lines.push(format!("Local playlists ({}):", local_playlists.len()));
            if local_playlists.is_empty() {
                lines.push("  (none)".to_string());
            } else {
                for pl in &local_playlists {
                    lines.push(format!(
                        "  - {} [{}] ({} tracks)",
                        pl.name,
                        pl.id,
                        pl.tracks.len()
                    ));
                }
            }

            lines.push(format!("Cloud playlists ({}):", cloud_playlists.len()));
            if let Some(err) = cloud_error {
                lines.push(format!("  (unavailable: {err})"));
            } else if cloud_playlists.is_empty() {
                lines.push("  (none)".to_string());
            } else {
                for pl in &cloud_playlists {
                    let subtitle = pl.subtitle.as_deref().unwrap_or("");
                    if subtitle.is_empty() {
                        lines.push(format!("  - {} [{}]", pl.title, pl.id));
                    } else {
                        lines.push(format!("  - {} [{}] — {}", pl.title, pl.id, subtitle));
                    }
                }
            }
            Ok(lines.join("\n"))
        }
        PlaylistCliAction::Create {
            name,
            description,
            cloud,
            privacy,
            video_ids,
            queries,
        } => {
            let trimmed_name = name.trim();
            if trimmed_name.is_empty() {
                return Err("playlist name cannot be empty".to_string());
            }

            let privacy_norm = privacy.trim().to_ascii_lowercase();
            if *cloud && !matches!(privacy_norm.as_str(), "private" | "unlisted" | "public") {
                return Err(format!(
                    "invalid privacy `{privacy}` (expected private, unlisted, or public)"
                ));
            }

            let resolved =
                resolve_playlist_tracks(&client, video_ids, queries, !*cloud).await?;

            if *cloud {
                let body = json!({
                    "title": trimmed_name,
                    "description": description,
                    "privacy": privacy_norm,
                    "video_ids": resolved.video_ids,
                });
                let created = client
                    .post_json("/api/library/cloud-playlists", &body)
                    .await?;
                if json_output {
                    return pretty_json(&json!({
                        "target": "youtube_cloud",
                        "playlist": created,
                        "unresolved_queries": resolved.unresolved_queries,
                    }));
                }
                let id = created
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("(unknown)");
                let mut msg = format!(
                    "Created cloud playlist `{trimmed_name}` [{id}] ({} tracks, privacy: {privacy_norm})",
                    resolved.video_ids.len()
                );
                if !resolved.unresolved_queries.is_empty() {
                    msg.push_str(&format!(
                        "\nUnresolved queries: {}",
                        resolved.unresolved_queries.join(", ")
                    ));
                }
                return Ok(msg);
            }

            let desc_opt = if description.trim().is_empty() {
                None
            } else {
                Some(description.as_str())
            };
            let mut playlist: Playlist = client
                .post_typed(
                    "/api/library/playlists",
                    &json!({
                        "name": trimmed_name,
                        "description": desc_opt,
                    }),
                )
                .await?;

            if !resolved.tracks.is_empty() {
                let add_path = format!(
                    "/api/library/playlists/{}/tracks",
                    encode_path_segment(&playlist.id)
                );
                for track in resolved.tracks {
                    playlist = client
                        .post_typed(&add_path, &json!({ "track": track }))
                        .await?;
                }
            }

            if json_output {
                return pretty_json(&json!({
                    "target": "local",
                    "playlist": playlist,
                    "unresolved_queries": resolved.unresolved_queries,
                }));
            }

            let mut msg = format!(
                "Created local playlist `{}` [{}] ({} tracks)",
                playlist.name,
                playlist.id,
                playlist.tracks.len()
            );
            if !resolved.unresolved_queries.is_empty() {
                msg.push_str(&format!(
                    "\nUnresolved queries: {}",
                    resolved.unresolved_queries.join(", ")
                ));
            }
            Ok(msg)
        }
        PlaylistCliAction::Add {
            playlist_id,
            cloud,
            video_ids,
            queries,
        } => {
            if video_ids.is_empty() && queries.is_empty() {
                return Err("provide at least one --video-id or --query".to_string());
            }

            let resolved =
                resolve_playlist_tracks(&client, video_ids, queries, !*cloud).await?;
            let enc_playlist = encode_path_segment(playlist_id);

            if *cloud {
                if resolved.video_ids.is_empty() {
                    return Err("no tracks could be resolved to add to cloud playlist".to_string());
                }
                let path = format!("/api/library/cloud-playlists/{enc_playlist}/tracks");
                let result = client
                    .post_json(&path, &json!({ "video_ids": resolved.video_ids }))
                    .await?;
                if json_output {
                    return pretty_json(&json!({
                        "target": "youtube_cloud",
                        "result": result,
                        "unresolved_queries": resolved.unresolved_queries,
                    }));
                }
                let added = result
                    .get("added")
                    .and_then(Value::as_u64)
                    .unwrap_or(resolved.video_ids.len() as u64);
                let mut msg = format!("Added {added} track(s) to cloud playlist [{playlist_id}]");
                if !resolved.unresolved_queries.is_empty() {
                    msg.push_str(&format!(
                        "\nUnresolved queries: {}",
                        resolved.unresolved_queries.join(", ")
                    ));
                }
                return Ok(msg);
            }

            if resolved.tracks.is_empty() {
                return Err("no tracks could be resolved to add to local playlist".to_string());
            }
            let added_count = resolved.tracks.len();
            let path = format!("/api/library/playlists/{enc_playlist}/tracks");
            let mut updated: Option<Playlist> = None;
            for track in resolved.tracks {
                updated = Some(
                    client
                        .post_typed(&path, &json!({ "track": track }))
                        .await?,
                );
            }
            let playlist = updated.ok_or_else(|| "no tracks added".to_string())?;
            if json_output {
                return pretty_json(&json!({
                    "target": "local",
                    "playlist": playlist,
                    "unresolved_queries": resolved.unresolved_queries,
                }));
            }
            let mut msg = format!(
                "Added {added_count} track(s) to `{}` [{}] (now {} tracks)",
                playlist.name,
                playlist.id,
                playlist.tracks.len()
            );
            if !resolved.unresolved_queries.is_empty() {
                msg.push_str(&format!(
                    "\nUnresolved queries: {}",
                    resolved.unresolved_queries.join(", ")
                ));
            }
            Ok(msg)
        }
        PlaylistCliAction::Remove {
            playlist_id,
            track_id,
            cloud,
            set_video_id,
        } => {
            let enc_playlist = encode_path_segment(playlist_id);
            let enc_track = encode_path_segment(track_id);
            if *cloud {
                let mut path = format!(
                    "/api/library/cloud-playlists/{enc_playlist}/tracks/{enc_track}"
                );
                if let Some(svid) = set_video_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    path.push_str("?set_video_id=");
                    path.push_str(&urlencoding_query(svid));
                }
                let result = client.delete_json(&path).await?;
                if json_output {
                    return pretty_json(&result);
                }
                return Ok(format!(
                    "Removed track `{track_id}` from cloud playlist [{playlist_id}]"
                ));
            }

            let path = format!("/api/library/playlists/{enc_playlist}/tracks/{enc_track}");
            let playlist: Playlist = client.delete_typed(&path).await?;
            if json_output {
                return pretty_json(&playlist);
            }
            Ok(format!(
                "Removed track `{track_id}` from `{}` [{}] ({} tracks remaining)",
                playlist.name,
                playlist.id,
                playlist.tracks.len()
            ))
        }
        PlaylistCliAction::Delete { playlist_id } => {
            let path = format!(
                "/api/library/playlists/{}",
                encode_path_segment(playlist_id)
            );
            let result = client.delete_json(&path).await?;
            if json_output {
                return pretty_json(&result);
            }
            Ok(format!("Deleted playlist [{playlist_id}]"))
        }
    }
}

async fn execute_queue_action(
    data_dir: &Path,
    action: &QueueCliAction,
    json_output: bool,
) -> Result<String, String> {
    let client = LocalInstanceClient::connect(data_dir, LOCAL_HTTP_TIMEOUT)?;
    match action {
        QueueCliAction::List => {
            let snap: PlaybackSnapshot = client.get_typed("/api/player/state").await?;
            let queue = snap.queue;
            if json_output {
                return pretty_json(&queue);
            }
            if queue.items.is_empty() {
                return Ok("Queue is empty.".to_string());
            }
            let mut lines = Vec::with_capacity(queue.items.len() + 1);
            lines.push(format!(
                "Queue ({} items, shuffle={}, repeat={:?}, autoplay={}):",
                queue.items.len(),
                queue.shuffle,
                queue.repeat,
                queue.autoplay_radio
            ));
            for (idx, track) in queue.items.iter().enumerate() {
                let marker = if queue.current_index == Some(idx) {
                    ">"
                } else {
                    " "
                };
                lines.push(format!(
                    "{marker}{:>2}. {} — {} ({}) [{}]",
                    idx + 1,
                    track.title,
                    track.artist,
                    format_track_duration(track.duration_ms),
                    track.id
                ));
            }
            Ok(lines.join("\n"))
        }
        QueueCliAction::Clear => {
            let queue: QueueState = client.delete_typed("/api/player/queue").await?;
            if json_output {
                return pretty_json(&queue);
            }
            Ok("Queue cleared.".to_string())
        }
    }
}

async fn switch_axis_on_instance(
    data_dir: &Path,
    axis: AppAxis,
    json_output: bool,
) -> Result<String, String> {
    let client = LocalInstanceClient::connect(data_dir, LOCAL_HTTP_TIMEOUT)?;
    let snap: PlaybackSnapshot = client
        .post_typed("/api/axis", &json!({ "axis": axis }))
        .await?;
    if json_output {
        return pretty_json(&snap);
    }
    let label = match snap.axis {
        AppAxis::Music => "music",
        AppAxis::YouTube => "youtube",
    };
    Ok(format!("Switched axis to {label}"))
}

/// Convert a [`UiCliAction`] into the JSON payload expected by `POST /api/ui/command`.
pub(crate) fn build_ui_command_payload(action: &UiCliAction) -> Result<Value, String> {
    let mut map = Map::new();
    match action {
        UiCliAction::Snapshot { max_elements } => {
            map.insert("type".to_string(), json!("snapshot"));
            map.insert(
                "maxElements".to_string(),
                json!((*max_elements).clamp(1, 500)),
            );
        }
        UiCliAction::Click {
            r#ref,
            snapshot_seq,
            selector,
        } => {
            insert_element_target(&mut map, *r#ref, selector.as_deref(), "click")?;
            map.insert("type".to_string(), json!("click"));
            if let Some(seq) = snapshot_seq {
                map.insert("snapshot_seq".to_string(), json!(seq));
            }
        }
        UiCliAction::Type {
            r#ref,
            selector,
            text,
            submit,
        } => {
            insert_element_target(&mut map, *r#ref, selector.as_deref(), "type")?;
            map.insert("type".to_string(), json!("type"));
            map.insert("text".to_string(), json!(text));
            map.insert("submit".to_string(), json!(submit));
        }
        UiCliAction::Select {
            r#ref,
            selector,
            value,
        } => {
            insert_element_target(&mut map, *r#ref, selector.as_deref(), "select")?;
            map.insert("type".to_string(), json!("select"));
            map.insert("value".to_string(), json!(value));
        }
        UiCliAction::Scroll { delta_y, selector } => {
            map.insert("type".to_string(), json!("scroll"));
            map.insert("deltaY".to_string(), json!(delta_y));
            if let Some(sel) = selector.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                map.insert("target".to_string(), json!(sel));
            }
        }
        UiCliAction::Navigate { view, axis } => {
            let trimmed_view = view.as_deref().map(str::trim).filter(|s| !s.is_empty());
            if trimmed_view.is_none() && axis.is_none() {
                return Err("`ui navigate` requires --view and/or --axis".to_string());
            }
            map.insert("type".to_string(), json!("navigate"));
            if let Some(v) = trimmed_view {
                map.insert("view".to_string(), json!(v));
            }
            if let Some(ax) = axis {
                map.insert("axis".to_string(), json!(AppAxis::from(*ax)));
            }
        }
    }
    Ok(Value::Object(map))
}

fn insert_element_target(
    map: &mut Map<String, Value>,
    elem_ref: Option<u32>,
    selector: Option<&str>,
    verb: &str,
) -> Result<(), String> {
    let trimmed_sel = selector.map(str::trim).filter(|s| !s.is_empty());
    if elem_ref.is_none() && trimmed_sel.is_none() {
        return Err(format!("`ui {verb}` requires --ref or --selector"));
    }
    if let Some(r) = elem_ref {
        map.insert("ref".to_string(), json!(r));
    }
    if let Some(sel) = trimmed_sel {
        map.insert("selector".to_string(), json!(sel));
    }
    Ok(())
}

async fn execute_ui_action(
    data_dir: &Path,
    action: &UiCliAction,
    json_output: bool,
) -> Result<String, String> {
    let payload = build_ui_command_payload(action)?;
    let client = LocalInstanceClient::connect(data_dir, UI_HTTP_TIMEOUT)?;
    let response = client.post_json("/api/ui/command", &payload).await?;

    if response.get("ok").and_then(Value::as_bool) == Some(false) {
        let error = response
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("UI command failed");
        return Err(format!("UI error: {error}"));
    }
    if json_output {
        return pretty_json(&response);
    }

    Ok(format_ui_command_response(&response))
}

fn format_ui_command_response(value: &Value) -> String {
    let mut lines = Vec::new();

    if let Some(snap) = value.get("snapshot") {
        let axis = snap
            .get("axis")
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        let view = snap
            .get("view")
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        let title = snap
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("UltraFastYT");
        lines.push(format!("UI [{axis}/{view}] — {title}"));

        if let Some(elements) = snap.get("elements").and_then(Value::as_array) {
            lines.push(format!("Interactive elements ({}):", elements.len()));
            for el in elements {
                let ref_num = el.get("ref").and_then(Value::as_u64).unwrap_or(0);
                let tag = el.get("tag").and_then(Value::as_str).unwrap_or("?");
                let label = el
                    .get("label")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .or_else(|| {
                        el.get("text")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                    })
                    .or_else(|| el.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()))
                    .unwrap_or("");
                let disabled = if el.get("disabled").and_then(Value::as_bool).unwrap_or(false) {
                    " [disabled]"
                } else {
                    ""
                };
                if label.is_empty() {
                    lines.push(format!("  [{ref_num}] <{tag}>{disabled}"));
                } else {
                    lines.push(format!("  [{ref_num}] <{tag}> {label}{disabled}"));
                }
            }
        }
    } else if lines.is_empty() {
        lines.push(
            serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string()),
        );
    }

    lines.join("\n")
}

fn urlencoding_query(input: &str) -> String {
    let mut encoded = String::with_capacity(input.len() * 2);
    for byte in input.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                encoded.push(*byte as char);
            }
            b' ' => encoded.push('+'),
            b => encoded.push_str(&format!("%{b:02X}")),
        }
    }
    encoded
}

fn encode_path_segment(input: &str) -> String {
    let mut encoded = String::with_capacity(input.len() * 2);
    for byte in input.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                encoded.push(*byte as char);
            }
            b => encoded.push_str(&format!("%{b:02X}")),
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn copilot_cli_preserves_prompts_and_rejects_ambiguous_writes() {
        let args = CliArgs::try_parse_from(["rytm", "ai", "あと", "何分？"]).unwrap();
        let Some(CliCommand::Ai { prompt, .. }) = args.command else {
            panic!("ai prompt")
        };
        assert_eq!(prompt, ["あと", "何分？"]);
        for invalid in [
            &[][..],
            &["--sample"],
            &["--lang", "ja"],
            &["--samples", "--sample", "eq_flat"],
            &["--lang", "xx", "--samples"],
            &["--eq", "save"],
            &["--offer", "x"],
            &["--eq", "undo", "--offer", "x", "play"],
            &["--eq", "set", "--offer", "x"],
            &["--sample", "eq_flat", "ask"],
            &["--eq", "save", "--offer", "x", "--sample", "eq_flat"],
        ] {
            assert!(
                CliArgs::try_parse_from(["rytm", "ai"].into_iter().chain(invalid.iter().copied()))
                    .is_err(),
                "{invalid:?}"
            );
        }
        for kind in ["preview", "track", "restore", "save", "undo"] {
            let args = CliArgs::try_parse_from([
                "rytm", "--json", "ai", "--eq", kind, "--offer", "test-id",
            ])
            .unwrap();
            assert!(
                matches!(args.command,Some(CliCommand::Ai{eq:Some(op),offer:Some(id),..}) if op==kind && id=="test-id")
            );
        }
    }

    #[tokio::test]
    async fn copilot_catalog_and_unknown_samples_need_no_running_player() {
        let missing = std::env::temp_dir().join(format!("missing-{}", uuid::Uuid::new_v4()));
        for lang in ["ja", "en"] {
            let cmd = CliArgs::try_parse_from(["rytm", "ai", "--samples", "--lang", lang])
                .unwrap()
                .command
                .unwrap();
            let raw = execute_subcommand_with_format(&missing, &cmd, true)
                .await
                .unwrap();
            let rows = serde_json::from_str::<Vec<Value>>(&raw).unwrap();
            assert_eq!(rows.len(), SAMPLES.len());
            let display = execute_subcommand(&missing, &cmd).await.unwrap();
            assert_eq!(display.lines().count(), rows.len());
            for row in rows {
                let id = row["id"].as_str().unwrap();
                let mode = if row["prompt"].is_string() {
                    "AI"
                } else if lang == "ja" {
                    "端末内"
                } else {
                    "Local"
                };
                assert!(display.contains(&format!("[{mode}] {id} ")));
            }
        }
        let cmd = CliArgs::try_parse_from(["rytm", "ai", "--sample", "nonexistent"])
            .unwrap()
            .command
            .unwrap();
        let err = execute_subcommand(&missing, &cmd).await.unwrap_err();
        assert!(err.contains("Unknown sample"));
        assert!(!missing.exists());
    }

    #[test]
    fn parses_top_level_flags() {
        let args = CliArgs::try_parse_from([
            "rytm",
            "--youtube",
            "--mini",
            "--web",
            "--port",
            "41234",
            "--portable",
            "--no-tray",
            "--print-url",
        ])
        .expect("flags must parse");

        assert!(args.youtube);
        assert!(args.mini);
        assert!(args.web);
        assert_eq!(args.port, 41234);
        assert!(args.portable);
        assert!(args.no_tray);
        assert!(args.print_url);
        assert!(args.command.is_none());
    }

    #[test]
    fn parses_axis_flag_and_defaults() {
        let music = CliArgs::try_parse_from(["rytm", "--axis", "music"]).expect("music axis");
        assert_eq!(music.axis, Some(AxisArg::Music));
        assert_eq!(music.resolve_initial_axis(AppAxis::Music), AppAxis::Music);

        let yt = CliArgs::try_parse_from(["rytm", "--axis", "youtube"]).expect("youtube axis");
        assert_eq!(yt.axis, Some(AxisArg::Youtube));
        #[cfg(feature = "rustyoutube")]
        assert_eq!(yt.resolve_initial_axis(AppAxis::Music), AppAxis::YouTube);
        #[cfg(not(feature = "rustyoutube"))]
        assert_eq!(yt.resolve_initial_axis(AppAxis::Music), AppAxis::Music);
    }

    #[test]
    fn parses_all_subcommands() {
        let play = CliArgs::try_parse_from(["rytm", "play", "Nujabes", "Luv", "Sic"])
            .expect("play subcommand");
        assert_eq!(
            play.command,
            Some(CliCommand::Play {
                query: vec!["Nujabes".into(), "Luv".into(), "Sic".into()]
            })
        );

        let pause = CliArgs::try_parse_from(["rytm", "pause"]).expect("pause");
        assert_eq!(pause.command, Some(CliCommand::Pause));

        let next = CliArgs::try_parse_from(["rytm", "next"]).expect("next");
        assert_eq!(next.command, Some(CliCommand::Next));

        let prev = CliArgs::try_parse_from(["rytm", "prev"]).expect("prev");
        assert_eq!(prev.command, Some(CliCommand::Prev));

        let status = CliArgs::try_parse_from(["rytm", "status"]).expect("status");
        assert_eq!(status.command, Some(CliCommand::Status));

        let search = CliArgs::try_parse_from(["rytm", "search", "city", "pop"]).expect("search");
        assert_eq!(
            search.command,
            Some(CliCommand::Search {
                query: vec!["city".into(), "pop".into()]
            })
        );

        let yt = CliArgs::try_parse_from(["rytm", "yt", "rust", "audio"]).expect("yt");
        assert_eq!(
            yt.command,
            Some(CliCommand::Yt {
                query: vec!["rust".into(), "audio".into()]
            })
        );
    }

    #[test]
    fn parses_desktop_and_private_auth_modes() {
        let legacy = CliArgs::try_parse_from(["rytm", "--legacy-webview"]).unwrap();
        assert!(legacy.legacy_webview);
        let auth = CliArgs::try_parse_from([
            "rytm",
            "--portable",
            "--auth-window",
            "--auth-switch-account",
        ])
        .unwrap();
        assert!(auth.portable && auth.auth_window && auth.auth_switch_account);
        assert!(CliArgs::try_parse_from(["rytm", "--auth-switch-account"]).is_err());
        assert!(CliArgs::try_parse_from(["rytm", "--web", "--auth-window"]).is_err());
        assert!(CliArgs::try_parse_from(["rytm", "--web", "--legacy-webview"]).is_err());
    }

    #[test]
    fn parses_web_and_print_url_flags() {
        let args = CliArgs::try_parse_from(["rytm", "--web", "--print-url"]).expect("web flags");
        assert!(args.web);
        assert!(args.print_url);
        assert!(!args.portable);
        assert!(args.command.is_none());
        assert!(args.target.is_none());
    }

    #[test]
    fn parses_portable_flag() {
        let args = CliArgs::try_parse_from(["rytm", "--portable"]).expect("portable");
        assert!(args.portable);
        assert!(!args.web);
        assert!(!args.print_url);
        assert!(args.command.is_none());
    }

    #[test]
    fn parses_update_flags_and_global_json() {
        let argv = [
            "rytm",
            "update",
            "--check",
            "--version",
            "v0.1.2",
            "--stable-only",
            "--no-relaunch",
            "--allow-dev",
            "--dry-run",
            "--json",
        ];
        let args = CliArgs::try_parse_from(argv).expect("update");
        assert!(args.json);
        assert_eq!(
            args.command,
            Some(CliCommand::Update {
                check: true,
                version: Some("v0.1.2".into()),
                stable_only: true,
                no_relaunch: true,
                allow_dev: true,
                dry_run: true,
            })
        );
        assert!(crate::should_attach_parent_console(&["update".into()]));
    }

    #[test]
    fn parses_status_subcommand() {
        let args = CliArgs::try_parse_from(["rytm", "status"]).expect("status");
        assert_eq!(args.command, Some(CliCommand::Status));
        assert!(args.target.is_none());
    }

    #[test]
    fn parses_optional_positional_target() {
        // Documented `ryt [QUERY_OR_URL]` launch form must parse cleanly.
        let args = CliArgs::try_parse_from(["ryt", "video query"]).expect("ryt target");
        assert_eq!(args.target.as_deref(), Some("video query"));
        assert!(args.command.is_none());

        // A bare `ryt` with no positional still parses with defaults.
        let bare = CliArgs::try_parse_from(["ryt"]).expect("bare ryt");
        assert!(bare.target.is_none());
        assert!(bare.command.is_none());
    }

    #[cfg(feature = "rustyoutube")]
    #[test]
    fn cinema_launch_forwards_the_query_or_timestamped_url() {
        for target in ["artist title", "https://youtu.be/dQw4w9WgXcQ?t=32"] {
            let args = CliArgs::try_parse_from(["ryt", "--youtube", target]).unwrap();
            let axis = args.resolve_initial_axis(AppAxis::Music);
            assert!(matches!(
                args.cinema_launch_command(axis),
                Some(InstanceCommand::Yt { query: Some(query) }) if query == target
            ));
        }
        let bare = CliArgs::try_parse_from(["ryt", "--youtube"]).unwrap();
        assert!(bare.cinema_launch_command(AppAxis::YouTube).is_none());
    }

    #[test]
    fn positional_yields_to_subcommands() {
        // `rytm play "query"` keeps the play subcommand instead of the positional.
        let args =
            CliArgs::try_parse_from(["rytm", "play", "query"]).expect("play beats positional");
        assert_eq!(
            args.command,
            Some(CliCommand::Play {
                query: vec!["query".into()]
            })
        );
        assert!(args.target.is_none());
    }

    #[test]
    fn empty_ultrafastyt_parses_with_defaults() {
        // `UltraFastYT` with no args must parse cleanly (launch Music defaults).
        let args = CliArgs::try_parse_from(["UltraFastYT"]).expect("no args");
        assert!(!args.youtube);
        assert!(!args.mini);
        assert!(!args.web);
        assert_eq!(args.port, 0);
        assert!(!args.portable);
        assert!(!args.no_tray);
        assert!(!args.print_url);
        assert!(!args.json);
        assert!(args.axis.is_none());
        assert!(args.target.is_none());
        assert!(args.command.is_none());
    }

    #[tokio::test]
    async fn copilot_samples_are_discoverable_offline_and_bad_ids_never_start_ai() {
        let data = Path::new("no-running-player-needed");
        let args =
            CliArgs::try_parse_from(["rytm", "--json", "ai", "--samples", "--lang", "ja"]).unwrap();
        let output = execute_subcommand_with_format(data, &args.command.unwrap(), true)
            .await
            .unwrap();
        let list: Vec<Value> = serde_json::from_str(&output).unwrap();
        assert_eq!(list.len(), SAMPLES.len());
        assert!(
            list.iter()
                .any(|row| row["id"] == "eq_balance" && row.get("prompt").is_none())
        );
        assert!(list.iter().any(
            |row| row["id"] == "night_drive" && row["prompt"].as_str().unwrap().contains('曲')
        ));
        let args = CliArgs::try_parse_from(["rytm", "ai", "--sample", "bad-id"]).unwrap();
        let msg = execute_subcommand(data, &args.command.unwrap())
            .await
            .unwrap_err();
        assert!(msg.contains("--samples"));
        for invalid in [
            vec!["ai"],
            vec!["ai", "--samples", "pause"],
            vec!["ai", "--samples", "--sample", "sleep_end"],
            vec!["ai", "--sample", "sleep_end", "--lang", "bad"],
            vec!["ai", "--eq", "save"],
            vec!["ai", "--eq", "unknown", "--offer", "draft"],
            vec!["ai", "--offer", "draft"],
        ] {
            assert!(CliArgs::try_parse_from(std::iter::once("rytm").chain(invalid)).is_err());
        }
    }

    #[test]
    fn help_text_documents_flags_and_target() {
        let help = CliArgs::command().render_help().to_string();
        assert!(help.contains("UltraFastYT — YT & YTM UltraFast desktop client"));
        assert!(help.contains("--web"));
        assert!(help.contains("--portable"));
        assert!(help.contains("--print-url"));
        assert!(help.contains("--json"));
        assert!(help.contains("QUERY_OR_URL"));
        assert!(help.contains("play"));
        assert!(help.contains("status"));
        assert!(help.contains("mcp"));
        assert!(help.contains("ai"));
        assert!(help.contains("playlist"));
        assert!(help.contains("queue"));
        assert!(help.contains("axis"));
        assert!(help.contains("ui"));
    }

    #[test]
    fn parses_mcp_and_ai_and_global_json() {
        let mcp = CliArgs::try_parse_from([
            "rytm",
            "mcp",
            "--url",
            "http://127.0.0.1:41234",
            "--token",
            "tok-123",
        ])
        .expect("mcp parses");
        assert!(!mcp.json);
        assert_eq!(
            mcp.command,
            Some(CliCommand::Mcp {
                url: Some("http://127.0.0.1:41234".into()),
                token: Some("tok-123".into()),
                no_ui_tools: false,
            })
        );

        let headless = CliArgs::try_parse_from(["rytm", "mcp", "--no-ui-tools"])
            .expect("headless mcp parses");
        assert!(matches!(
            headless.command,
            Some(CliCommand::Mcp { no_ui_tools: true, .. })
        ));

        let ai_before = CliArgs::try_parse_from([
            "rytm",
            "--json",
            "ai",
            "create",
            "night",
            "drive",
            "playlist",
        ])
        .expect("ai parses with leading --json");
        assert!(ai_before.json);
        assert_eq!(
            ai_before.command,
            Some(CliCommand::Ai {
                samples: false,
                sample: None,
                lang: None,
                eq: None,
                offer: None,
                prompt: vec![
                    "create".into(),
                    "night".into(),
                    "drive".into(),
                    "playlist".into(),
                ]
            })
        );

        let status_after =
            CliArgs::try_parse_from(["rytm", "status", "--json"]).expect("trailing --json");
        assert!(status_after.json);
        assert_eq!(status_after.command, Some(CliCommand::Status));
    }

    #[test]
    fn parses_playlist_queue_axis_and_ui_subcommands() {
        let pl_create = CliArgs::try_parse_from([
            "rytm",
            "playlist",
            "create",
            "--cloud",
            "--privacy",
            "unlisted",
            "--query",
            "YOASOBI Idol",
            "Chill",
        ])
        .expect("playlist create parses");
        assert_eq!(
            pl_create.command,
            Some(CliCommand::Playlist {
                action: PlaylistCliAction::Create {
                    name: "Chill".into(),
                    description: String::new(),
                    cloud: true,
                    privacy: "unlisted".into(),
                    video_ids: Vec::new(),
                    queries: vec!["YOASOBI Idol".into()],
                }
            })
        );

        let pl_list = CliArgs::try_parse_from(["rytm", "playlist", "list"]).expect("playlist list");
        assert_eq!(
            pl_list.command,
            Some(CliCommand::Playlist {
                action: PlaylistCliAction::List
            })
        );

        let pl_add = CliArgs::try_parse_from([
            "rytm",
            "playlist",
            "add",
            "pl-1",
            "--video-id",
            "v1",
            "--query",
            "Nujabes",
        ])
        .expect("playlist add");
        assert_eq!(
            pl_add.command,
            Some(CliCommand::Playlist {
                action: PlaylistCliAction::Add {
                    playlist_id: "pl-1".into(),
                    cloud: false,
                    video_ids: vec!["v1".into()],
                    queries: vec!["Nujabes".into()],
                }
            })
        );

        let pl_remove = CliArgs::try_parse_from([
            "rytm",
            "playlist",
            "remove",
            "pl-1",
            "v1",
            "--cloud",
            "--set-video-id",
            "set-9",
        ])
        .expect("playlist remove");
        assert_eq!(
            pl_remove.command,
            Some(CliCommand::Playlist {
                action: PlaylistCliAction::Remove {
                    playlist_id: "pl-1".into(),
                    track_id: "v1".into(),
                    cloud: true,
                    set_video_id: Some("set-9".into()),
                }
            })
        );

        let pl_delete =
            CliArgs::try_parse_from(["rytm", "playlist", "delete", "pl-1"]).expect("playlist delete");
        assert_eq!(
            pl_delete.command,
            Some(CliCommand::Playlist {
                action: PlaylistCliAction::Delete {
                    playlist_id: "pl-1".into()
                }
            })
        );

        let q_list = CliArgs::try_parse_from(["rytm", "queue", "list"]).expect("queue list");
        assert_eq!(
            q_list.command,
            Some(CliCommand::Queue {
                action: QueueCliAction::List
            })
        );

        let q_clear = CliArgs::try_parse_from(["rytm", "queue", "clear"]).expect("queue clear");
        assert_eq!(
            q_clear.command,
            Some(CliCommand::Queue {
                action: QueueCliAction::Clear
            })
        );

        let axis = CliArgs::try_parse_from(["rytm", "axis", "youtube"]).expect("axis youtube");
        assert_eq!(
            axis.command,
            Some(CliCommand::Axis {
                axis: AxisArg::Youtube
            })
        );

        let ui_snap = CliArgs::try_parse_from(["rytm", "ui", "snapshot", "--max-elements", "50"])
            .expect("ui snapshot");
        assert_eq!(
            ui_snap.command,
            Some(CliCommand::Ui {
                action: UiCliAction::Snapshot { max_elements: 50 }
            })
        );

        let ui_click =
            CliArgs::try_parse_from(["rytm", "ui", "click", "--ref", "3"]).expect("ui click");
        assert_eq!(
            ui_click.command,
            Some(CliCommand::Ui {
                action: UiCliAction::Click {
                    r#ref: Some(3),
                    snapshot_seq: None,
                    selector: None
                }
            })
        );

        let ui_type = CliArgs::try_parse_from([
            "rytm",
            "ui",
            "type",
            "--selector",
            "#searchInput",
            "YOASOBI",
            "--submit",
        ])
        .expect("ui type");
        assert_eq!(
            ui_type.command,
            Some(CliCommand::Ui {
                action: UiCliAction::Type {
                    r#ref: None,
                    selector: Some("#searchInput".into()),
                    text: "YOASOBI".into(),
                    submit: true,
                }
            })
        );

        let ui_select = CliArgs::try_parse_from([
            "rytm",
            "ui",
            "select",
            "--ref",
            "7",
            "dark",
        ])
        .expect("ui select");
        assert_eq!(
            ui_select.command,
            Some(CliCommand::Ui {
                action: UiCliAction::Select {
                    r#ref: Some(7),
                    selector: None,
                    value: "dark".into(),
                }
            })
        );

        let ui_scroll = CliArgs::try_parse_from([
            "rytm",
            "ui",
            "scroll",
            "--delta-y",
            "-240",
            "--selector",
            "#mainContent",
        ])
        .expect("ui scroll");
        assert_eq!(
            ui_scroll.command,
            Some(CliCommand::Ui {
                action: UiCliAction::Scroll {
                    delta_y: -240,
                    selector: Some("#mainContent".into()),
                }
            })
        );

        let ui_nav = CliArgs::try_parse_from([
            "rytm",
            "ui",
            "navigate",
            "--view",
            "library",
            "--axis",
            "music",
        ])
        .expect("ui navigate");
        assert_eq!(
            ui_nav.command,
            Some(CliCommand::Ui {
                action: UiCliAction::Navigate {
                    view: Some("library".into()),
                    axis: Some(AxisArg::Music),
                }
            })
        );
    }

    #[test]
    fn ui_command_payload_matches_dom_bridge_contract() {
        let snap = build_ui_command_payload(&UiCliAction::Snapshot { max_elements: 50 })
            .expect("snapshot payload");
        assert_eq!(snap, json!({ "type": "snapshot", "maxElements": 50 }));

        let click = build_ui_command_payload(&UiCliAction::Click {
            r#ref: Some(3),
            snapshot_seq: None,
            selector: None,
        })
        .expect("click payload");
        assert_eq!(click, json!({ "type": "click", "ref": 3 }));

        let scroll = build_ui_command_payload(&UiCliAction::Scroll {
            delta_y: 400,
            selector: Some("#mainContent".into()),
        })
        .expect("scroll payload");
        assert_eq!(
            scroll,
            json!({ "type": "scroll", "deltaY": 400, "target": "#mainContent" })
        );

        let nav = build_ui_command_payload(&UiCliAction::Navigate {
            view: Some("home".into()),
            axis: Some(AxisArg::Youtube),
        })
        .expect("navigate payload");
        assert_eq!(
            nav,
            json!({ "type": "navigate", "view": "home", "axis": "youtube" })
        );

        assert!(build_ui_command_payload(&UiCliAction::Click {
            r#ref: None,
            snapshot_seq: None,
            selector: None,
        })
        .is_err());
        assert!(build_ui_command_payload(&UiCliAction::Navigate {
            view: None,
            axis: None,
        })
        .is_err());
    }

    #[tokio::test]
    async fn ui_action_fails_on_unsuccessful_json_in_both_output_modes() {
        use axum::{Json, Router, routing::post};

        let dir = std::env::temp_dir().join(format!("rytm-cli-test-{}", uuid::Uuid::new_v4()));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        rytm_win::ipc::write_instance_info(
            &dir,
            &InstanceInfo {
                port: listener.local_addr().unwrap().port(),
                token: "test".to_string(),
                pid: std::process::id(),
            },
        )
        .unwrap();
        let router = Router::new().route(
            "/api/ui/command",
            post(|Json(payload): Json<Value>| async move {
                Json(if payload.get("ref") == Some(&json!(1)) {
                    json!({ "ok": true })
                } else {
                    json!({ "ok": false, "error": "Element not found" })
                })
            }),
        );
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        for json in [false, true] {
            let failure = execute_ui_action(
                &dir,
                &UiCliAction::Click {
                    r#ref: Some(2),
                    snapshot_seq: None,
                    selector: None,
                },
                json,
            )
            .await
            .unwrap_err();
            assert_eq!(failure, "UI error: Element not found");
            assert!(
                execute_ui_action(
                    &dir,
                    &UiCliAction::Click {
                        r#ref: Some(1),
                        snapshot_seq: None,
                        selector: None
                    },
                    json
                )
                .await
                .is_ok()
            );
        }
        server.abort();
        let _ = server.await;
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn ui_click_parses_and_emits_snapshot_seq() {
        let parsed = CliArgs::try_parse_from([
            "rytm",
            "ui",
            "click",
            "--ref",
            "2",
            "--snapshot-seq",
            "7",
        ])
        .expect("ui click with snapshot-seq");
        let Some(CliCommand::Ui { action }) = parsed.command else {
            panic!("expected Ui command");
        };
        assert_eq!(
            action,
            UiCliAction::Click {
                r#ref: Some(2),
                snapshot_seq: Some(7),
                selector: None,
            }
        );
        let payload = build_ui_command_payload(&action).expect("click payload with snapshot_seq");
        assert_eq!(
            payload,
            json!({ "type": "click", "ref": 2, "snapshot_seq": 7 })
        );
    }

    #[test]
    fn track_duration_distinguishes_unknown_and_elapsed_time() {
        assert_eq!(format_track_duration(0), "--:--");
        assert_eq!(format_track_duration(800), "00:00");
        assert_eq!(format_track_duration(125_000), "02:05");
        assert_eq!(format_track_duration(6_001_000), "100:01");
    }

    #[tokio::test]
    async fn mcp_subcommand_reports_direct_execution_requirement() {
        let err = execute_subcommand_with_format(
            Path::new("."),
            &CliCommand::Mcp {
                url: None,
                token: None,
                no_ui_tools: false,
            },
            false,
        )
        .await
        .expect_err("mcp is not forwarded");
        assert!(err.contains("run_app"));
    }
}
