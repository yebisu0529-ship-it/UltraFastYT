//! Command-line interface for `rytm` (RustYouTubeMusic) and `ryt` (RustYoutube).

use std::path::Path;
use std::time::Duration;

use clap::{Parser, Subcommand, ValueEnum};
use rytm_core::{AppAxis, MusicSearchResults, PlaybackSnapshot};
use rytm_innertube::parse_url;
use rytm_win::ipc::{
    forward_command, read_instance_info, InstanceCommand, InstanceInfo, InstanceReply,
};

/// Top-level CLI options shared by `rytm` and `ryt`.
#[derive(Parser, Debug, Clone)]
#[command(
    name = "rytm",
    version,
    about = "KODAMA — Lightweight audiophile YouTube Music desktop client in Rust"
)]
pub struct CliArgs {
    /// Launch directly into the RustYoutube cinema axis.
    #[arg(long)]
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

/// Subcommands forwarded to a running `rytm` / `ryt` instance.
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
    /// Switch to the RustYoutube cinema axis, optionally searching a query.
    Yt {
        /// Optional YouTube search query.
        #[arg(trailing_var_arg = true)]
        query: Vec<String>,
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
}

/// Execute a CLI subcommand against the running instance described in `data_dir`.
pub async fn execute_subcommand(data_dir: &Path, command: &CliCommand) -> Result<String, String> {
    match command {
        CliCommand::Pause => forward_and_format(data_dir, &InstanceCommand::Pause).await,
        CliCommand::Next => forward_and_format(data_dir, &InstanceCommand::Next).await,
        CliCommand::Prev => forward_and_format(data_dir, &InstanceCommand::Prev).await,
        CliCommand::Status => forward_and_format(data_dir, &InstanceCommand::Status).await,
        CliCommand::Yt { query } => {
            let joined = join_non_empty(query);
            forward_and_format(data_dir, &InstanceCommand::Yt { query: joined }).await
        }
        CliCommand::Play { query } => {
            let Some(query_str) = join_non_empty(query) else {
                return forward_and_format(data_dir, &InstanceCommand::Play).await;
            };
            play_query_on_instance(data_dir, &query_str).await
        }
        CliCommand::Search { query } => {
            let query_str = join_non_empty(query)
                .ok_or_else(|| "search query cannot be empty".to_string())?;
            search_on_instance(data_dir, &query_str).await
        }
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

async fn forward_and_format(data_dir: &Path, cmd: &InstanceCommand) -> Result<String, String> {
    let reply: InstanceReply = forward_command(data_dir, cmd)
        .await
        .map_err(|e| format!("could not reach running rytm instance: {e}"))?;
    if reply.ok {
        Ok(reply.message)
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

async fn play_query_on_instance(data_dir: &Path, query: &str) -> Result<String, String> {
    let info = load_instance(data_dir)?;
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(12))
        .build()
        .map_err(|e| format!("http client error: {e}"))?;

    let parsed = parse_url(query);
    let payload = if let Some(video_id) = parsed.video_id {
        serde_json::json!({
            "video_id": video_id,
            "axis": "music",
            "position_ms": parsed.position_ms,
        })
    } else {
        let search_url = format!(
            "http://127.0.0.1:{}/api/music/search?q={}&filter=songs",
            info.port,
            urlencoding_query(query)
        );
        let search_resp = http
            .get(&search_url)
            .header("X-Rytm-Token", &info.token)
            .send()
            .await
            .map_err(|e| format!("search request failed: {e}"))?
            .error_for_status()
            .map_err(|e| format!("search returned error: {e}"))?;
        let results: MusicSearchResults = search_resp
            .json()
            .await
            .map_err(|e| format!("invalid search response: {e}"))?;
        let first = results
            .tracks
            .into_iter()
            .next()
            .ok_or_else(|| format!("no tracks found for `{query}`"))?;
        serde_json::json!({
            "track": first,
            "axis": "music",
        })
    };

    let play_url = format!("http://127.0.0.1:{}/api/player/play", info.port);
    let resp = http
        .post(&play_url)
        .header("X-Rytm-Token", &info.token)
        .json(&payload)
        .send()
        .await
        .map_err(|e| format!("play request failed: {e}"))?
        .error_for_status()
        .map_err(|e| format!("play returned error: {e}"))?;
    let snap: PlaybackSnapshot = resp
        .json()
        .await
        .map_err(|e| format!("invalid playback snapshot: {e}"))?;

    if let Some(track) = snap.current_track {
        Ok(format!("Playing: {} — {}", track.title, track.artist))
    } else {
        Ok("Playback started".to_string())
    }
}

async fn search_on_instance(data_dir: &Path, query: &str) -> Result<String, String> {
    let info = load_instance(data_dir)?;
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(12))
        .build()
        .map_err(|e| format!("http client error: {e}"))?;
    let url = format!(
        "http://127.0.0.1:{}/api/music/search?q={}&filter=all",
        info.port,
        urlencoding_query(query)
    );
    let resp = http
        .get(&url)
        .header("X-Rytm-Token", &info.token)
        .send()
        .await
        .map_err(|e| format!("search request failed: {e}"))?
        .error_for_status()
        .map_err(|e| format!("search returned error: {e}"))?;
    let results: MusicSearchResults = resp
        .json()
        .await
        .map_err(|e| format!("invalid search response: {e}"))?;

    if results.tracks.is_empty() {
        return Ok(format!("No results for `{query}`."));
    }

    let mut lines = Vec::with_capacity(results.tracks.len().min(10));
    for (idx, track) in results.tracks.iter().take(10).enumerate() {
        let secs = track.duration_ms / 1000;
        lines.push(format!(
            "{:>2}. {} — {} ({:02}:{:02}) [{}]",
            idx + 1,
            track.title,
            track.artist,
            secs / 60,
            secs % 60,
            track.id
        ));
    }
    Ok(lines.join("\n"))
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
