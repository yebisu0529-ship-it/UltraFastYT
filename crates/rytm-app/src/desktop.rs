//! Native desktop shell (`tao` + `wry` WebView2 / WebKitGTK / WKWebView),
//! system tray, OS media controls, global hotkeys, Windows DWM backdrop,
//! WebView hibernation, and the `POST /cli` single-instance IPC router.

#[cfg(feature = "desktop")]
use std::collections::HashSet;
#[cfg(feature = "desktop")]
use std::io::Write as _;
#[cfg(feature = "desktop")]
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
#[cfg(feature = "desktop")]
use std::time::{Duration, Instant};

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::post;
use axum::{Json, Router};
#[cfg(feature = "desktop")]
use rytm_core::WsEvent;
use rytm_core::{AppAxis, PlaybackStatus};
#[cfg(feature = "desktop")]
use rytm_innertube::{AuthCookie, YouTubeAuthSession};
use rytm_server::{RytmBackend, ServerState};
use rytm_win::ipc::{InstanceCommand, InstanceReply};
#[cfg(feature = "desktop")]
use rytm_win::ipc::{clear_instance_info, write_instance_info, InstanceInfo};
#[cfg(feature = "desktop")]
use rytm_win::{
    generate_tray_rgba_icon, HotkeyAction, HotkeyController, SmtcAction, SmtcController,
    SmtcMetadata, TrayAction, TrayController, TrayLocale,
};
use serde::Deserialize;
#[cfg(feature = "desktop")]
use tao::dpi::{LogicalSize, PhysicalSize};
#[cfg(all(feature = "desktop", target_os = "macos"))]
use tao::event::StartCause;
#[cfg(feature = "desktop")]
use tao::event::{Event, WindowEvent};
#[cfg(feature = "desktop")]
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy, EventLoopWindowTarget};
#[cfg(feature = "desktop")]
use tao::window::{Fullscreen, Icon, Window, WindowBuilder, WindowId};
use tokio::runtime::Runtime;
use tokio::task::JoinHandle;
#[cfg(feature = "desktop")]
use wry::{WebContext, WebView, WebViewBuilder};

use crate::backend::LiveBackend;
#[cfg(feature = "desktop")]
use crate::backend::{MAX_WALLPAPER_UPLOAD_BYTES, SmtcSyncState};

#[cfg(feature = "desktop")]
const NORMAL_WIDTH: f64 = 1280.0;
#[cfg(feature = "desktop")]
const NORMAL_HEIGHT: f64 = 820.0;
#[cfg(feature = "desktop")]
const MINI_WIDTH: f64 = 360.0;
#[cfg(feature = "desktop")]
const MINI_HEIGHT: f64 = 112.0;
#[cfg(feature = "desktop")]
const LOGIN_WIDTH: f64 = 520.0;
#[cfg(feature = "desktop")]
const LOGIN_HEIGHT: f64 = 720.0;
#[cfg(feature = "desktop")]
const LOGIN_POLL_INTERVAL: Duration = Duration::from_millis(600);
/// Google AccountChooser used for "Switch Account": it forces the account
/// picker instead of silently reusing the logged-in session the isolated
/// webview still holds.
#[cfg(feature = "desktop")]
const ACCOUNT_CHOOSER_LOGIN_URL: &str =
    "https://accounts.google.com/AccountChooser?continue=https%3A%2F%2Fmusic.youtube.com%2F";
/// File extensions accepted from OS drag-and-drop onto the main webview.
#[cfg(feature = "desktop")]
const DROPPED_AUDIO_EXTS: &[&str] = &["flac", "wav", "mp3", "opus", "m4a", "ogg", "aac", "webm"];
#[cfg(feature = "desktop")]
const DROPPED_IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "webp", "gif", "avif"];

/// Signals sent from the HTTP `/cli` handler or background tasks to the host shell.
#[derive(Debug, Clone)]
pub enum DesktopSignal {
    Show,
    Hide,
    Quit,
    OpenLogin,
    /// Re-open the isolated sign-in window on the Google AccountChooser so the
    /// user can pick a different account instead of re-harvesting the current one.
    SwitchAccount,
    ClearAuthWebView,
}

/// Callback sink delivering [`DesktopSignal`]s to either the `tao` event loop or `--web` shutdown.
pub type DesktopSignalSender = Arc<dyn Fn(DesktopSignal) + Send + Sync>;

/// Typed events delivered to the `tao` main event loop via `EventLoopProxy`.
#[cfg(feature = "desktop")]
#[derive(Debug, Clone)]
enum DesktopEvent {
    Signal(DesktopSignal),
    Ipc(WebIpcCommand),
    /// Files dropped onto the main WebView2 (local audio or wallpaper image).
    FilesDropped(Vec<PathBuf>),
}

#[cfg(feature = "desktop")]
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
enum WebIpcCommand {
    Minimize,
    Maximize,
    Close {
        #[serde(default)]
        force: bool,
    },
    Drag,
    MiniMode {
        enabled: bool,
    },
    Hibernate,
    OpenLogin,
    SwitchAccount,
    Fullscreen {
        /// `None` toggles; `Some(true)` / `Some(false)` set the state directly.
        #[serde(default, alias = "fullscreen")]
        enabled: Option<bool>,
    },
    SignOut,
}

#[derive(Debug, Deserialize)]
struct CliWireRequest {
    token: String,
    command: InstanceCommand,
}

#[derive(Clone)]
struct CliRouteState {
    token: String,
    backend: LiveBackend,
    desktop_tx: Option<DesktopSignalSender>,
}

/// Mount `POST /cli` onto `rytm_server::build_router(server_state)` so running
/// instances (both desktop and `--web`) respond to `rytm` / `ryt` CLI commands.
pub fn build_app_router(
    server_state: Arc<ServerState>,
    backend: LiveBackend,
    desktop_tx: Option<DesktopSignalSender>,
) -> Router {
    let cli_state = CliRouteState {
        token: server_state.token.clone(),
        backend,
        desktop_tx,
    };
    let cli_router = Router::new()
        .route("/cli", post(handle_cli_command))
        .with_state(cli_state);

    rytm_server::build_router(server_state).merge(cli_router)
}

async fn handle_cli_command(
    State(state): State<CliRouteState>,
    Json(req): Json<CliWireRequest>,
) -> (StatusCode, Json<InstanceReply>) {
    if req.token != state.token {
        return (
            StatusCode::UNAUTHORIZED,
            Json(InstanceReply {
                ok: false,
                message: "unauthorized".to_string(),
            }),
        );
    }

    let reply = dispatch_instance_command(&state.backend, &state.desktop_tx, req.command).await;
    (StatusCode::OK, Json(reply))
}

async fn dispatch_instance_command(
    backend: &LiveBackend,
    desktop_tx: &Option<DesktopSignalSender>,
    command: InstanceCommand,
) -> InstanceReply {
    match command {
        InstanceCommand::Play => match backend.resume().await {
            Ok(snap) => InstanceReply {
                ok: true,
                message: format_status_line(&snap),
            },
            Err(e) => InstanceReply {
                ok: false,
                message: e.to_string(),
            },
        },
        InstanceCommand::Pause => match backend.pause().await {
            Ok(snap) => InstanceReply {
                ok: true,
                message: format_status_line(&snap),
            },
            Err(e) => InstanceReply {
                ok: false,
                message: e.to_string(),
            },
        },
        InstanceCommand::Toggle => match backend.toggle_play_pause().await {
            Ok(snap) => InstanceReply {
                ok: true,
                message: format_status_line(&snap),
            },
            Err(e) => InstanceReply {
                ok: false,
                message: e.to_string(),
            },
        },
        InstanceCommand::Next => match backend.next().await {
            Ok(snap) => InstanceReply {
                ok: true,
                message: format_status_line(&snap),
            },
            Err(e) => InstanceReply {
                ok: false,
                message: e.to_string(),
            },
        },
        InstanceCommand::Prev => match backend.prev().await {
            Ok(snap) => InstanceReply {
                ok: true,
                message: format_status_line(&snap),
            },
            Err(e) => InstanceReply {
                ok: false,
                message: e.to_string(),
            },
        },
        InstanceCommand::Status => match backend.snapshot().await {
            Ok(snap) => InstanceReply {
                ok: true,
                message: format_status_line(&snap),
            },
            Err(e) => InstanceReply {
                ok: false,
                message: e.to_string(),
            },
        },
        InstanceCommand::Show => {
            if let Some(tx) = desktop_tx {
                tx(DesktopSignal::Show);
            }
            InstanceReply {
                ok: true,
                message: "window shown".to_string(),
            }
        }
        InstanceCommand::Hide => {
            if let Some(tx) = desktop_tx {
                tx(DesktopSignal::Hide);
            }
            InstanceReply {
                ok: true,
                message: "window hidden".to_string(),
            }
        }
        InstanceCommand::SwitchAxis { axis } => match backend.switch_axis(axis).await {
            Ok(snap) => {
                if let Some(tx) = desktop_tx {
                    tx(DesktopSignal::Show);
                }
                InstanceReply {
                    ok: true,
                    message: format!("switched axis to {:?}", snap.axis),
                }
            }
            Err(e) => InstanceReply {
                ok: false,
                message: e.to_string(),
            },
        },
        InstanceCommand::Yt { query } => {
            if let Some(q) = query.filter(|s| !s.trim().is_empty()) {
                let parsed = rytm_innertube::parse_url(&q);
                let play_res = if let Some(vid) = parsed.video_id {
                    backend
                        .play(rytm_server::PlayRequest {
                            track: None,
                            video: None,
                            video_id: Some(vid),
                            axis: Some(AppAxis::YouTube),
                            position_ms: parsed.position_ms,
                            append_queue: None,
                        })
                        .await
                } else {
                    // Respect the user's Shorts filter; default to hiding Shorts if the
                    // config cannot be read (previous hardcoded `false` leaked Shorts in).
                    let hide_shorts = backend
                        .get_config()
                        .await
                        .map(|c| c.hide_shorts)
                        .unwrap_or(true);
                    match backend.youtube_search(q.clone(), hide_shorts).await {
                        Ok(mut items) if !items.is_empty() => {
                            let first = items.remove(0);
                            backend
                                .play(rytm_server::PlayRequest {
                                    track: None,
                                    video: Some(first),
                                    video_id: None,
                                    axis: Some(AppAxis::YouTube),
                                    position_ms: None,
                                    append_queue: None,
                                })
                                .await
                        }
                        Ok(_) => {
                            return InstanceReply {
                                ok: false,
                                message: format!("no YouTube videos found for `{q}`"),
                            };
                        }
                        Err(e) => Err(e),
                    }
                };
                match play_res {
                    Ok(snap) => {
                        if let Some(tx) = desktop_tx {
                            tx(DesktopSignal::Show);
                        }
                        InstanceReply {
                            ok: true,
                            message: format_status_line(&snap),
                        }
                    }
                    Err(e) => InstanceReply {
                        ok: false,
                        message: e.to_string(),
                    },
                }
            } else {
                match backend.switch_axis(AppAxis::YouTube).await {
                    Ok(_) => {
                        if let Some(tx) = desktop_tx {
                            tx(DesktopSignal::Show);
                        }
                        InstanceReply {
                            ok: true,
                            message: "switched to YouTube axis".to_string(),
                        }
                    }
                    Err(e) => InstanceReply {
                        ok: false,
                        message: e.to_string(),
                    },
                }
            }
        }
        InstanceCommand::Quit => {
            if let Some(tx) = desktop_tx {
                tx(DesktopSignal::Quit);
            }
            InstanceReply {
                ok: true,
                message: "shutting down".to_string(),
            }
        }
    }
}

fn format_status_line(snap: &rytm_core::PlaybackSnapshot) -> String {
    let state = match &snap.status {
        PlaybackStatus::Playing => "Playing",
        PlaybackStatus::Paused => "Paused",
        PlaybackStatus::Loading => "Loading",
        PlaybackStatus::Stopped => "Stopped",
        PlaybackStatus::Error(err) => err.as_str(),
    };
    let axis = match snap.axis {
        AppAxis::Music => "music",
        AppAxis::YouTube => "youtube",
    };
    let pos_s = snap.position_ms / 1000;
    let dur_s = snap.duration_ms / 1000;
    let media = match snap.axis {
        AppAxis::Music => snap
            .current_track
            .as_ref()
            .map(|t| format!("{} — {}", t.title, t.artist))
            .unwrap_or_else(|| "Idle".to_string()),
        AppAxis::YouTube => snap
            .current_video
            .as_ref()
            .map(|v| format!("{} — {}", v.title, v.channel))
            .unwrap_or_else(|| "Idle".to_string()),
    };
    format!(
        "[{axis}] {state}: {media} ({:02}:{:02} / {:02}:{:02}) · {:.1} MB RAM",
        pos_s / 60,
        pos_s % 60,
        dur_s / 60,
        dur_s % 60,
        snap.ram_mb
    )
}

/// Startup options for the native desktop shell.
pub struct DesktopConfig {
    pub initial_axis: AppAxis,
    pub initial_mini: bool,
    pub port: u16,
    pub no_tray: bool,
    pub print_url: bool,
    pub data_dir: PathBuf,
}

#[cfg(feature = "desktop")]
pub fn run_native_desktop(
    runtime: Runtime,
    backend: LiveBackend,
    server_state: Arc<ServerState>,
    ticker_handle: JoinHandle<()>,
    config: DesktopConfig,
    portable: bool,
    cinema_launch: Option<InstanceCommand>,
) -> Result<(), String> {
    use rytm_gpui::{GpuiDesktopConfig, GpuiSignal, WindowAction};
    use tokio::sync::mpsc;

    let (window_tx, window_rx) = mpsc::unbounded_channel();
    let (auth_tx, auth_rx) = mpsc::unbounded_channel();
    let send_window: Arc<dyn Fn(WindowAction) + Send + Sync> = Arc::new({
        let window_tx = window_tx.clone();
        move |action| {
            let _ = window_tx.send(GpuiSignal::Window(action));
        }
    });
    let signal_sender: DesktopSignalSender = Arc::new({
        let auth_tx = auth_tx.clone();
        let send_window = send_window.clone();
        move |signal| match signal {
            DesktopSignal::Show => send_window(WindowAction::Show),
            DesktopSignal::Hide => send_window(WindowAction::Hide),
            DesktopSignal::Quit => send_window(WindowAction::Quit),
            DesktopSignal::OpenLogin => {
                let _ = auth_tx.send(AuthCommand::Open(false));
            }
            DesktopSignal::SwitchAccount => {
                let _ = auth_tx.send(AuthCommand::Open(true));
            }
            DesktopSignal::ClearAuthWebView => {
                let _ = auth_tx.send(AuthCommand::Clear);
            }
        }
    });
    let (listener, bound_port) = runtime.block_on(async {
        let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, config.port))
            .await
            .map_err(|error| format!("failed to bind 127.0.0.1:{}: {error}", config.port))?;
        let port = listener
            .local_addr()
            .map_err(|error| error.to_string())?
            .port();
        Ok::<_, String>((listener, port))
    })?;
    let token = server_state.token.clone();
    let local_base_url = format!("http://127.0.0.1:{bound_port}");
    backend.set_local_endpoint(local_base_url.clone(), token.clone());
    backend.attach_desktop_signal(signal_sender.clone());
    backend.set_native_gpui_shell(true);
    let router = build_app_router(server_state.clone(), backend.clone(), Some(signal_sender));
    let info = InstanceInfo {
        port: bound_port,
        token: token.clone(),
        pid: std::process::id(),
    };
    let mut shutdown = server_state.subscribe_shutdown();
    let server = runtime.spawn(async move {
        let shutdown = async move {
            let _ = shutdown.wait_for(|requested| *requested).await;
        };
        if let Err(error) = axum::serve(listener, router)
            .with_graceful_shutdown(shutdown)
            .await
        {
            tracing::error!(%error, "native desktop HTTP server exited");
        }
    });
    let auth = runtime.spawn(run_auth_subprocess(
        backend.clone(),
        config.data_dir.clone(),
        portable,
        auth_rx,
    ));
    let rt_handle = runtime.handle().clone();
    let drop_runtime = rt_handle.clone();
    let result = rytm_gpui::run_gpui_desktop(
        GpuiDesktopConfig {
            runtime: rt_handle.clone(),
            server_state: server_state.clone(),
            data_dir: config.data_dir.clone(),
            local_base_url: local_base_url.clone(),
            initial_axis: config.initial_axis,
            initial_config: backend.config_snapshot(),
            initial_mini: config.initial_mini,
            no_tray: config.no_tray,
            on_open_auth: Arc::new({
                let auth_tx = auth_tx.clone();
                move |switch| {
                    let _ = auth_tx.send(AuthCommand::Open(switch));
                }
            }),
            on_window_action: send_window,
            on_drop_files: Arc::new({
                let backend = backend.clone();
                move |paths| {
                    drop_runtime.spawn(handle_native_drop(
                        backend.clone(),
                        window_tx.clone(),
                        paths,
                    ));
                }
            }),
            stop_playback: Arc::new({
                let backend = backend.clone();
                move || backend.stop_playback()
            }),
        },
        window_rx,
        {
            let data_dir = config.data_dir.clone();
            let print_url = config.print_url;
            let info = info.clone();
            let startup_backend = backend.clone();
            let startup_state = server_state.clone();
            move || {
                if let Err(error) = write_instance_info(&data_dir, &info) {
                    tracing::warn!(%error, "failed to write instance.json");
                }
                if print_url {
                    println!("{local_base_url}/?token={token}");
                    let _ = std::io::stdout().flush();
                }
                if let Some(command) = cinema_launch {
                    rt_handle.spawn(async move {
                        let reply =
                            dispatch_instance_command(&startup_backend, &None, command).await;
                        if !reply.ok {
                            startup_state.ws.send(WsEvent::Toast {
                                level: "error".to_string(),
                                message: reply.message,
                            });
                        }
                    });
                }
            }
        },
    );

    ticker_handle.abort();
    server_state.trigger_shutdown();
    if matches!(rytm_win::ipc::read_instance_info(&config.data_dir), Ok(Some(existing)) if existing.pid == info.pid && existing.token == info.token)
    {
        let _ = clear_instance_info(&config.data_dir);
    }
    let _ = auth_tx.send(AuthCommand::Shutdown);
    runtime.block_on(async {
        backend.shutdown_sidecars().await;
        tokio::join!(
            wait_for_native_task(server),
            wait_for_native_task(auth),
            wait_for_native_task(tokio::task::spawn_blocking(move || backend.stop_playback())),
        );
    });
    drop(server_state);
    runtime.shutdown_timeout(Duration::from_secs(2));
    result.map_err(|error| format!("native desktop failed: {error:#}"))
}

#[cfg(feature = "desktop")]
async fn wait_for_native_task(mut task: JoinHandle<()>) {
    if tokio::time::timeout(Duration::from_secs(2), &mut task)
        .await
        .is_err()
    {
        task.abort();
    }
}

#[cfg(feature = "desktop")]
enum AuthCommand {
    Open(bool),
    Clear,
    Shutdown,
}

#[cfg(feature = "desktop")]
async fn run_auth_subprocess(
    backend: LiveBackend,
    data_dir: PathBuf,
    portable: bool,
    mut commands: tokio::sync::mpsc::UnboundedReceiver<AuthCommand>,
) {
    use tokio::process::Child;

    let mut child: Option<(Child, u64)> = None;
    loop {
        tokio::select! {
            biased;
            command = commands.recv() => match command {
                Some(AuthCommand::Open(switch)) if child.is_none() => {
                    let launch_epoch = backend.auth_epoch();
                    match spawn_auth_window(portable, switch) {
                        Ok(process) => child = Some((process, launch_epoch)),
                        Err(error) => {
                            tracing::warn!(%error, "could not start the YouTube Music sign-in window");
                            backend.emit_ws(WsEvent::Toast { level: "error".into(), message: format!("Could not open sign-in: {error}") });
                        }
                    }
                }
                Some(AuthCommand::Open(_)) => {}
                Some(AuthCommand::Clear) => {
                    if let Some((mut process, _)) = child.take() {
                        let _ = process.kill().await;
                        let _ = process.wait().await;
                    }
                    let _ = rytm_win::dpapi::delete_encrypted_session(&data_dir);
                    #[cfg(not(target_os = "macos"))]
                    {
                        let auth_profile = data_dir.join("webview-auth");
                        if let Err(error) = tokio::fs::remove_dir_all(&auth_profile).await
                            && error.kind() != std::io::ErrorKind::NotFound
                        {
                            tracing::warn!(%error, "failed to clear the isolated sign-in profile");
                        }
                    }
                }
                Some(AuthCommand::Shutdown) | None => {
                    if let Some((mut process, _)) = child.take() {
                        let _ = process.kill().await;
                        let _ = process.wait().await;
                    }
                    break;
                }
            },
            status = async { child.as_mut().expect("auth process is running").0.wait().await }, if child.is_some() => {
                let (_, launch_epoch) = child.take().expect("auth process was active");
                match status {
                    Ok(status) if status.success() => {
                        backend.reload_dpapi_session_if_epoch(Some(launch_epoch)).await;
                    }
                    Ok(status) => {
                        tracing::warn!(%status, "sign-in subprocess failed");
                        backend.emit_ws(WsEvent::Toast { level: "error".into(), message: "The sign-in window closed with an error.".into() });
                    }
                    Err(error) => tracing::warn!(%error, "could not wait for sign-in subprocess"),
                }
            }
        }
    }
}

#[cfg(feature = "desktop")]
fn spawn_auth_window(portable: bool, switch: bool) -> std::io::Result<tokio::process::Child> {
    let mut command = tokio::process::Command::new(std::env::current_exe()?);
    command.arg("--auth-window").kill_on_drop(true);
    if portable {
        command.arg("--portable");
    }
    if switch {
        command.arg("--auth-switch-account");
    }
    command.spawn()
}

#[cfg(feature = "desktop")]
async fn handle_native_drop(
    backend: LiveBackend,
    window_tx: tokio::sync::mpsc::UnboundedSender<rytm_gpui::GpuiSignal>,
    paths: Vec<PathBuf>,
) {
    let (audio, wallpaper) = classify_dropped_files(paths);
    if audio.is_none() && wallpaper.is_none() {
        backend.emit_ws(WsEvent::Toast {
            level: "warn".into(),
            message: rytm_gpui::i18n::Text::UnsupportedDrop
                .in_locale(backend.resolved_locale())
                .into(),
        });
        return;
    }
    if let Some(path) = audio {
        let backend = backend.clone();
        tokio::spawn(async move {
            if let Err(error) = backend
                .play_local_file(path.to_string_lossy().into_owned())
                .await
            {
                backend.emit_ws(WsEvent::Toast {
                    level: "error".into(),
                    message: error.to_string(),
                });
            }
        });
    }
    if let Some(path) = wallpaper {
        let result = async {
            let bytes = tokio::task::spawn_blocking(move || read_dropped_wallpaper(&path))
                .await
                .map_err(|error| error.to_string())?
                .map_err(|error| error.to_string())?;
            backend
                .save_wallpaper_bytes(bytes, "application/octet-stream".into())
                .await
                .map_err(|error| error.to_string())?;
            rytm_gpui::views::settings::activate_local_wallpaper(&backend)
                .await
                .map_err(|error| error.to_string())
        }
        .await;
        match result {
            Ok(config) => {
                let _ = window_tx.send(rytm_gpui::GpuiSignal::ConfigChanged(Box::new(config)));
            }
            Err(error) => backend.emit_ws(WsEvent::Toast {
                level: "error".into(),
                message: error,
            }),
        }
    }
}

/// Launch the native desktop window, WebView, tray, media controls, hotkeys, and local server.
#[cfg(feature = "desktop")]
pub fn run_desktop(
    runtime: Arc<Runtime>,
    backend: LiveBackend,
    server_state: Arc<ServerState>,
    ticker_handle: JoinHandle<()>,
    cfg: DesktopConfig,
) -> Result<(), String> {
    let event_loop = EventLoopBuilder::<DesktopEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let signal_proxy = proxy.clone();
    let signal_sender: DesktopSignalSender = Arc::new(move |sig| {
        let _ = signal_proxy.send_event(DesktopEvent::Signal(sig));
    });
    backend.attach_desktop_signal(signal_sender.clone());

    // Bind the local HTTP/WS + `/cli` server on the Tokio runtime before building WebView2.
    let router = build_app_router(server_state.clone(), backend.clone(), Some(signal_sender));
    let (bound_port, server_handle) = runtime.block_on(async move {
        let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, cfg.port))
            .await
            .map_err(|e| format!("failed to bind 127.0.0.1:{}: {e}", cfg.port))?;
        let port = listener
            .local_addr()
            .map_err(|e| format!("failed to inspect local address: {e}"))?
            .port();
        let handle = tokio::spawn(async move {
            if let Err(err) = axum::serve(listener, router.into_make_service()).await {
                tracing::error!(error = %err, "rytm desktop HTTP server exited");
            }
        });
        Ok::<(u16, JoinHandle<()>), String>((port, handle))
    })?;

    let token = server_state.token.clone();
    backend.set_local_endpoint(format!("http://127.0.0.1:{bound_port}"), token.clone());
    let instance_info = InstanceInfo {
        port: bound_port,
        token: token.clone(),
        pid: std::process::id(),
    };
    if let Err(err) = write_instance_info(&cfg.data_dir, &instance_info) {
        tracing::warn!(error = %err, "failed to write instance.json");
    }

    let app_url = format!("http://127.0.0.1:{bound_port}/?token={token}");
    if cfg.print_url {
        println!("{app_url}");
        let _ = std::io::stdout().flush();
    }

    let window_title = match cfg.initial_axis {
        AppAxis::YouTube => "UltraFastYT — YouTube",
        AppAxis::Music => "UltraFastYT — Music",
    };

    let (init_w, init_h) = if cfg.initial_mini {
        (MINI_WIDTH, MINI_HEIGHT)
    } else {
        (NORMAL_WIDTH, NORMAL_HEIGHT)
    };

    let mut window_builder = WindowBuilder::new()
        .with_title(window_title)
        .with_decorations(false)
        .with_resizable(true)
        .with_inner_size(LogicalSize::new(init_w, init_h))
        .with_min_inner_size(LogicalSize::new(MINI_WIDTH, MINI_HEIGHT))
        .with_always_on_top(cfg.initial_mini);

    let (icon_rgba, icon_w, icon_h) = generate_tray_rgba_icon();
    if let Ok(icon) = Icon::from_rgba(icon_rgba, icon_w, icon_h) {
        window_builder = window_builder.with_window_icon(Some(icon));
    }

    let window = window_builder.build(&event_loop).map_err(|e| {
        let _ = clear_instance_info(&cfg.data_dir);
        format!("failed to create desktop window: {e}")
    })?;

    #[cfg(target_os = "windows")]
    let hwnd: Option<isize> = {
        use tao::platform::windows::WindowExtWindows;
        let raw = window.hwnd();
        if let Err(err) = rytm_win::dwm::apply_windows_backdrop(raw, true) {
            tracing::warn!(error = %err, "DWM backdrop failed; continuing with default frame");
        }
        Some(raw)
    };
    #[cfg(not(target_os = "windows"))]
    let hwnd: Option<isize> = None;

    // Reusable main WebView2 context: pins the user-data folder inside the app data
    // directory (no `<exe>.WebView2` beside the release binary) and survives hibernation
    // wakeups so the same environment is reused instead of recreated.
    let mut main_web_ctx = WebContext::new(Some(cfg.data_dir.join("webview")));

    let mut webview: Option<WebView> = Some(
        build_webview(
            &window,
            &mut main_web_ctx,
            bound_port,
            &token,
            cfg.initial_axis,
            cfg.initial_mini,
            proxy.clone(),
        )
        .map_err(|e| {
            let _ = clear_instance_info(&cfg.data_dir);
            e
        })?,
    );

    let mut smtc = match SmtcController::new(hwnd) {
        Ok(ctrl) => Some(ctrl),
        Err(err) => {
            tracing::warn!(error = %err, "SMTC unavailable; continuing without OS media controls");
            None
        }
    };

    let tray_locale = TrayLocale::from_code(backend.resolved_locale().code());
    #[cfg(not(target_os = "macos"))]
    let tray = (!cfg.no_tray).then(|| create_tray(tray_locale)).flatten();
    #[cfg(target_os = "macos")]
    let mut tray = None;

    let hotkeys = match HotkeyController::new() {
        Ok(ctrl) => Some(ctrl),
        Err(err) => {
            tracing::warn!(error = %err, "global hotkeys unavailable; continuing without them");
            None
        }
    };

    let mut is_mini = cfg.initial_mini;
    let mut is_visible = true;
    let mut saved_normal_size: Option<PhysicalSize<u32>> = None;
    let mut last_smtc_state = SmtcSyncState::default();
    let mut last_smtc_push = Instant::now();
    let mut cleaned_up = false;

    let data_dir = cfg.data_dir;
    let no_tray = cfg.no_tray;
    #[cfg(not(target_os = "macos"))]
    let auth_data_dir = data_dir.join("webview-auth");
    #[cfg(not(target_os = "macos"))]
    let mut auth_web_context: Option<WebContext> = None;
    let mut login_window: Option<(Window, WebView, WindowId)> = None;
    let mut login_epoch: Option<u64> = None;
    let mut last_login_poll = Instant::now();
    // Armed while a "switch account" login window sits on the Google
    // AccountChooser: harvesting must wait until the webview has navigated away
    // from the chooser and back to music.youtube.com, so stale pre-switch state
    // (the already logged-in session in the isolated cookie jar) is never
    // re-captured silently.
    let mut awaiting_account_switch = false;
    let mut switch_seen_away = false;

    event_loop.run(move |event, target, control_flow| {
        if *control_flow != ControlFlow::Exit {
            let poll_ms = if webview.is_some() || login_window.is_some() {
                50
            } else {
                200
            };
            *control_flow = ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(poll_ms));
        }

        match event {
            #[cfg(target_os = "macos")]
            Event::NewEvents(StartCause::Init) if !no_tray => {
                tray = create_tray(tray_locale);
            }
            #[cfg(target_os = "macos")]
            Event::Reopen {
                has_visible_windows,
                ..
            } if !has_visible_windows || !is_visible => {
                show_or_wake_window(
                    &window,
                    &mut webview,
                    &mut main_web_ctx,
                    &mut is_visible,
                    bound_port,
                    &token,
                    &backend,
                    is_mini,
                    &proxy,
                );
            }
            Event::WindowEvent {
                window_id,
                event: WindowEvent::CloseRequested,
                ..
            } => {
                if login_window
                    .as_ref()
                    .is_some_and(|(_, _, login_id)| *login_id == window_id)
                {
                    login_window = None;
                    login_epoch = None;
                    awaiting_account_switch = false;
                    switch_seen_away = false;
                    tracing::info!("closed official YouTube Music login window");
                } else if window_id == window.id() {
                    handle_close_request(
                        &window,
                        &mut webview,
                        &mut is_visible,
                        &backend,
                        &runtime,
                        no_tray,
                        false,
                        control_flow,
                    );
                }
            }
            Event::UserEvent(DesktopEvent::Signal(signal)) => match signal {
                DesktopSignal::Show => {
                    show_or_wake_window(
                        &window,
                        &mut webview,
                        &mut main_web_ctx,
                        &mut is_visible,
                        bound_port,
                        &token,
                        &backend,
                        is_mini,
                        &proxy,
                    );
                }
                DesktopSignal::Hide => {
                    window.set_visible(false);
                    is_visible = false;
                }
                DesktopSignal::Quit => {
                    *control_flow = ControlFlow::Exit;
                }
                DesktopSignal::OpenLogin => {
                    let locale_code = backend.resolved_locale().code();
                    let was_open = login_window.is_some();
                    if open_or_focus_login_window(
                        target,
                        #[cfg(not(target_os = "macos"))]
                        &mut auth_web_context,
                        #[cfg(not(target_os = "macos"))]
                        &auth_data_dir,
                        &mut login_window,
                        &mut last_login_poll,
                        locale_code,
                        false,
                    ) && !was_open
                    {
                        login_epoch = Some(backend.auth_epoch());
                    }
                }
                DesktopSignal::SwitchAccount => {
                    let locale_code = backend.resolved_locale().code();
                    if open_or_focus_login_window(
                        target,
                        #[cfg(not(target_os = "macos"))]
                        &mut auth_web_context,
                        #[cfg(not(target_os = "macos"))]
                        &auth_data_dir,
                        &mut login_window,
                        &mut last_login_poll,
                        locale_code,
                        true,
                    ) {
                        login_epoch = Some(backend.auth_epoch());
                        awaiting_account_switch = true;
                        switch_seen_away = false;
                    }
                }
                DesktopSignal::ClearAuthWebView => {
                    #[cfg(target_os = "macos")]
                    drop(login_window.take());
                    #[cfg(not(target_os = "macos"))]
                    {
                        if let Some((_, wv, _)) = login_window.take() {
                            let _ = wv.clear_all_browsing_data();
                        }
                        let _ = std::fs::remove_dir_all(&auth_data_dir);
                        auth_web_context = None;
                    }
                    login_epoch = None;
                    awaiting_account_switch = false;
                    switch_seen_away = false;
                }
            },
            Event::UserEvent(DesktopEvent::Ipc(cmd)) => match cmd {
                WebIpcCommand::Minimize => {
                    window.set_minimized(true);
                }
                WebIpcCommand::Maximize => {
                    window.set_maximized(!window.is_maximized());
                }
                WebIpcCommand::Close { force } => {
                    handle_close_request(
                        &window,
                        &mut webview,
                        &mut is_visible,
                        &backend,
                        &runtime,
                        no_tray,
                        force,
                        control_flow,
                    );
                }
                WebIpcCommand::Drag => {
                    let _ = window.drag_window();
                }
                WebIpcCommand::MiniMode { enabled } => {
                    apply_mini_mode(&window, &mut is_mini, &mut saved_normal_size, enabled);
                }
                WebIpcCommand::Hibernate => {
                    if !no_tray {
                        tracing::info!("hibernating WebView2 to tray; Rust audio engine remains active");
                        hibernate_cleanup_on_tray(&backend, &runtime);
                        webview = None;
                        window.set_visible(false);
                        is_visible = false;
                    } else {
                        window.set_minimized(true);
                    }
                }
                WebIpcCommand::OpenLogin => {
                    let locale_code = backend.resolved_locale().code();
                    let was_open = login_window.is_some();
                    if open_or_focus_login_window(
                        target,
                        #[cfg(not(target_os = "macos"))]
                        &mut auth_web_context,
                        #[cfg(not(target_os = "macos"))]
                        &auth_data_dir,
                        &mut login_window,
                        &mut last_login_poll,
                        locale_code,
                        false,
                    ) && !was_open
                    {
                        login_epoch = Some(backend.auth_epoch());
                    }
                }
                WebIpcCommand::SwitchAccount => {
                    tracing::info!("switching YouTube Music account via Google AccountChooser");
                    let locale_code = backend.resolved_locale().code();
                    if open_or_focus_login_window(
                        target,
                        #[cfg(not(target_os = "macos"))]
                        &mut auth_web_context,
                        #[cfg(not(target_os = "macos"))]
                        &auth_data_dir,
                        &mut login_window,
                        &mut last_login_poll,
                        locale_code,
                        true,
                    ) {
                        login_epoch = Some(backend.auth_epoch());
                        awaiting_account_switch = true;
                        switch_seen_away = false;
                    }
                }
                WebIpcCommand::Fullscreen { enabled } => {
                    let next = match enabled {
                        Some(true) => Some(Fullscreen::Borderless(None)),
                        Some(false) => None,
                        // Toggle: enter borderless fullscreen on the current
                        // monitor, or leave it, based on the current state.
                        None => window
                            .fullscreen()
                            .is_none()
                            .then(|| Fullscreen::Borderless(None)),
                    };
                    window.set_fullscreen(next);
                }
                WebIpcCommand::SignOut => {
                    let b = backend.clone();
                    runtime.spawn(async move {
                        let _ = b.auth_sign_out().await;
                    });
                }
            },
            Event::UserEvent(DesktopEvent::FilesDropped(paths)) => {
                dispatch_dropped_files(&backend, &runtime, webview.as_ref(), paths);
            }
            Event::MainEventsCleared => {
                if login_window.is_some() && last_login_poll.elapsed() >= LOGIN_POLL_INTERVAL {
                    last_login_poll = Instant::now();
                    let harvested = login_window.as_ref().and_then(|(_, view, _)| {
                        poll_login_session(view, awaiting_account_switch, &mut switch_seen_away)
                    });

                    if let Some(session) = harvested {
                        tracing::info!(
                            cookies = session.cookies.len(),
                            "captured official YouTube Music session from isolated WebView2"
                        );
                        login_window = None;
                        let captured_epoch = login_epoch.take();
                        let _switch_pending = std::mem::take(&mut awaiting_account_switch);
                        switch_seen_away = false;
                        let b = backend.clone();
                        runtime.spawn(async move {
                            b.complete_webview_login_at_epoch(session, captured_epoch).await;
                        });
                    }
                }
                if let Some(ref tray_ctrl) = tray {
                    for action in tray_ctrl.poll() {
                        match action {
                            TrayAction::ShowHide => {
                                if is_visible && webview.is_some() {
                                    window.set_visible(false);
                                    is_visible = false;
                                } else {
                                    show_or_wake_window(
                                        &window,
                                        &mut webview,
                                        &mut main_web_ctx,
                                        &mut is_visible,
                                        bound_port,
                                        &token,
                                        &backend,
                                        is_mini,
                                        &proxy,
                                    );
                                }
                            }
                            TrayAction::PlayPause => {
                                let b = backend.clone();
                                runtime.spawn(async move {
                                    let _ = b.toggle_play_pause().await;
                                });
                            }
                            TrayAction::Next => {
                                let b = backend.clone();
                                runtime.spawn(async move {
                                    let _ = b.next().await;
                                });
                            }
                            TrayAction::Prev => {
                                let b = backend.clone();
                                runtime.spawn(async move {
                                    let _ = b.prev().await;
                                });
                            }
                            TrayAction::SwitchAxis => {
                                let b = backend.clone();
                                runtime.spawn(async move {
                                    if let Ok(snap) = b.snapshot().await {
                                        let target = match snap.axis {
                                            AppAxis::Music => AppAxis::YouTube,
                                            AppAxis::YouTube => AppAxis::Music,
                                        };
                                        let _ = b.switch_axis(target).await;
                                    }
                                });
                            }
                            TrayAction::ToggleMini => {
                                toggle_mini_with_webview(
                                    &window,
                                    &webview,
                                    &mut is_mini,
                                    &mut saved_normal_size,
                                );
                            }
                            TrayAction::HibernateUi => {
                                tracing::info!("tray requested WebView2 hibernation");
                                hibernate_cleanup_on_tray(&backend, &runtime);
                                webview = None;
                                window.set_visible(false);
                                is_visible = false;
                            }
                            TrayAction::Quit => {
                                *control_flow = ControlFlow::Exit;
                            }
                        }
                    }
                }

                if let Some(ref hotkey_ctrl) = hotkeys {
                    for action in hotkey_ctrl.poll() {
                        match action {
                            HotkeyAction::PlayPause => {
                                let b = backend.clone();
                                runtime.spawn(async move {
                                    let _ = b.toggle_play_pause().await;
                                });
                            }
                            HotkeyAction::Next => {
                                let b = backend.clone();
                                runtime.spawn(async move {
                                    let _ = b.next().await;
                                });
                            }
                            HotkeyAction::Prev => {
                                let b = backend.clone();
                                runtime.spawn(async move {
                                    let _ = b.prev().await;
                                });
                            }
                            HotkeyAction::ToggleMini => {
                                toggle_mini_with_webview(
                                    &window,
                                    &webview,
                                    &mut is_mini,
                                    &mut saved_normal_size,
                                );
                            }
                        }
                    }
                }

                if let Some(ref mut smtc_ctrl) = smtc {
                    for action in smtc_ctrl.poll() {
                        match action {
                            SmtcAction::Play => {
                                let b = backend.clone();
                                runtime.spawn(async move {
                                    let _ = b.resume().await;
                                });
                            }
                            SmtcAction::Pause => {
                                let b = backend.clone();
                                runtime.spawn(async move {
                                    let _ = b.pause().await;
                                });
                            }
                            SmtcAction::Toggle => {
                                let b = backend.clone();
                                runtime.spawn(async move {
                                    let _ = b.toggle_play_pause().await;
                                });
                            }
                            SmtcAction::Next => {
                                let b = backend.clone();
                                runtime.spawn(async move {
                                    let _ = b.next().await;
                                });
                            }
                            SmtcAction::Prev => {
                                let b = backend.clone();
                                runtime.spawn(async move {
                                    let _ = b.prev().await;
                                });
                            }
                            SmtcAction::Stop => {
                                backend.stop_playback();
                            }
                            SmtcAction::SeekForward => {
                                let b = backend.clone();
                                runtime.spawn(async move {
                                    if let Ok(snap) = b.snapshot().await {
                                        let _ = b.seek(snap.position_ms.saturating_add(10_000)).await;
                                    }
                                });
                            }
                            SmtcAction::SeekBackward => {
                                let b = backend.clone();
                                runtime.spawn(async move {
                                    if let Ok(snap) = b.snapshot().await {
                                        let _ = b.seek(snap.position_ms.saturating_sub(10_000)).await;
                                    }
                                });
                            }
                            SmtcAction::SetPositionMs(ms) => {
                                let b = backend.clone();
                                runtime.spawn(async move {
                                    let _ = b.seek(ms).await;
                                });
                            }
                            SmtcAction::Raise => {
                                show_or_wake_window(
                                    &window,
                                    &mut webview,
                                    &mut main_web_ctx,
                                    &mut is_visible,
                                    bound_port,
                                    &token,
                                    &backend,
                                    is_mini,
                                    &proxy,
                                );
                            }
                            SmtcAction::Quit => {
                                *control_flow = ControlFlow::Exit;
                            }
                        }
                    }

                    // Sync metadata and playback state to Windows SMTC when changed or every 1s while playing.
                    let current = backend.smtc_state();
                    let metadata_changed = current.media_id != last_smtc_state.media_id
                        || current.title != last_smtc_state.title;
                    let status_changed = current.status != last_smtc_state.status;
                    let periodic_pos = current.status == PlaybackStatus::Playing
                        && last_smtc_push.elapsed() >= Duration::from_secs(1);

                    if metadata_changed {
                        let md = SmtcMetadata {
                            title: current.title.clone(),
                            artist: current.artist.clone(),
                            album: current.album.clone(),
                            cover_url: current.cover_url.clone(),
                            duration_ms: current.duration_ms,
                            ..Default::default()
                        };
                        let _ = smtc_ctrl.set_metadata(&md);
                    }
                    if metadata_changed || status_changed || periodic_pos {
                        match current.status {
                            PlaybackStatus::Playing => {
                                let _ = smtc_ctrl.set_state(true, current.position_ms);
                            }
                            PlaybackStatus::Paused | PlaybackStatus::Loading => {
                                let _ = smtc_ctrl.set_state(false, current.position_ms);
                            }
                            PlaybackStatus::Stopped | PlaybackStatus::Error(_) => {
                                let _ = smtc_ctrl.set_stopped();
                            }
                        }
                        last_smtc_state = current;
                        last_smtc_push = Instant::now();
                    }
                }
            }
            Event::LoopDestroyed => {
                if !cleaned_up {
                    cleaned_up = true;
                    login_window = None;
                    login_epoch = None;
                    webview = None;
                    backend.stop_playback();
                    let _ = clear_instance_info(&data_dir);
                    ticker_handle.abort();
                    server_handle.abort();
                }
            }
            _ => {}
        }
    });
}

#[cfg(feature = "desktop")]
fn create_tray(locale: TrayLocale) -> Option<TrayController> {
    match TrayController::new(locale) {
        Ok(ctrl) => Some(ctrl),
        Err(err) => {
            tracing::warn!(error = %err, "tray icon unavailable; continuing without tray");
            None
        }
    }
}

#[cfg(feature = "desktop")]
pub fn run_auth_window_only(
    data_dir: &Path,
    locale_code: &str,
    switch_account: bool,
) -> Result<(), String> {
    use tao::platform::run_return::EventLoopExtRunReturn as _;

    let mut event_loop = EventLoopBuilder::<DesktopEvent>::with_user_event().build();
    #[cfg(not(target_os = "macos"))]
    let auth_data_dir = data_dir.join("webview-auth");
    #[cfg(not(target_os = "macos"))]
    let mut auth_web_context = None;
    let mut login_window = None;
    let mut last_login_poll = Instant::now();
    let mut switch_seen_away = false;
    let mut result = Ok(());
    if !open_or_focus_login_window(
        &event_loop,
        #[cfg(not(target_os = "macos"))]
        &mut auth_web_context,
        #[cfg(not(target_os = "macos"))]
        &auth_data_dir,
        &mut login_window,
        &mut last_login_poll,
        locale_code,
        switch_account,
    ) {
        return Err("failed to open the YouTube Music sign-in window".into());
    }

    let exit_code = event_loop.run_return(|event, _, flow| {
        if *flow == ControlFlow::Exit {
            return;
        }
        *flow = ControlFlow::WaitUntil(last_login_poll + LOGIN_POLL_INTERVAL);
        match event {
            Event::WindowEvent {
                window_id,
                event: WindowEvent::CloseRequested,
                ..
            } if login_window
                .as_ref()
                .is_some_and(|(_, _, id)| *id == window_id) =>
            {
                *flow = ControlFlow::Exit;
            }
            Event::MainEventsCleared if last_login_poll.elapsed() >= LOGIN_POLL_INTERVAL => {
                last_login_poll = Instant::now();
                *flow = ControlFlow::WaitUntil(last_login_poll + LOGIN_POLL_INTERVAL);
                let harvested = login_window.as_ref().and_then(|(_, view, _)| {
                    poll_login_session(view, switch_account, &mut switch_seen_away)
                });
                if let Some(session) = harvested {
                    result = serde_json::to_vec(&session)
                        .map_err(|e| e.to_string())
                        .and_then(|bytes| {
                            // The atomic replacement retires the old account only after the new blob is saved.
                            rytm_win::dpapi::save_encrypted_session(data_dir, &bytes)
                                .map_err(|e| e.to_string())
                        });
                    *flow = ControlFlow::Exit;
                }
            }
            _ => {}
        }
    });
    drop(login_window);
    if exit_code == 0 {
        result
    } else {
        Err(format!("sign-in event loop exited with code {exit_code}"))
    }
}

#[cfg(feature = "desktop")]
fn cookie_matches_host(cookie_domain: &str, host: &str) -> bool {
    let raw = cookie_domain.trim();
    let domain = raw.strip_prefix('.').unwrap_or(raw);
    if domain.is_empty() || domain.starts_with('.') {
        return false;
    }
    let domain_lower = domain.to_ascii_lowercase();
    let host_lower = host.to_ascii_lowercase();
    host_lower == domain_lower || host_lower.ends_with(&format!(".{domain_lower}"))
}

#[cfg(feature = "desktop")]
fn partition_cookies_for_hosts<'a>(
    all_cookies: Vec<wry::cookie::Cookie<'a>>,
) -> (Vec<wry::cookie::Cookie<'a>>, Vec<wry::cookie::Cookie<'a>>) {
    let mut music = Vec::new();
    let mut youtube = Vec::new();
    for cookie in all_cookies {
        let Some(domain) = cookie.domain() else {
            continue;
        };
        if cookie_matches_host(domain, "music.youtube.com") {
            music.push(cookie);
        } else if cookie_matches_host(domain, "www.youtube.com") {
            youtube.push(cookie);
        }
    }
    (music, youtube)
}

#[cfg(feature = "desktop")]
fn poll_login_session(
    view: &WebView,
    switch_account: bool,
    switch_seen_away: &mut bool,
) -> Option<YouTubeAuthSession> {
    if !is_music_youtube_url(&view.url().ok()?) {
        *switch_seen_away |= switch_account;
        return None;
    }
    if switch_account && !*switch_seen_away {
        return None;
    }
    #[cfg(target_os = "macos")]
    let session = {
        let (music, youtube) = partition_cookies_for_hosts(view.cookies().unwrap_or_default());
        collect_auth_session_from_cookies(music, youtube)
    };
    #[cfg(not(target_os = "macos"))]
    let session = {
        let music = view
            .cookies_for_url("https://music.youtube.com")
            .unwrap_or_default();
        let youtube = view
            .cookies_for_url("https://www.youtube.com")
            .unwrap_or_default();
        let direct = collect_auth_session_from_cookies(music, youtube);
        if direct.is_authenticated() {
            direct
        } else {
            let (fb_music, fb_youtube) =
                partition_cookies_for_hosts(view.cookies().unwrap_or_default());
            collect_auth_session_from_cookies(fb_music, fb_youtube)
        }
    };
    session.is_authenticated().then_some(session)
}

#[cfg(feature = "desktop")]
fn open_or_focus_login_window(
    target: &EventLoopWindowTarget<DesktopEvent>,
    #[cfg(not(target_os = "macos"))]
    auth_web_context: &mut Option<WebContext>,
    #[cfg(not(target_os = "macos"))]
    auth_data_dir: &Path,
    login_window: &mut Option<(Window, WebView, WindowId)>,
    last_login_poll: &mut Instant,
    locale_code: &str,
    switch_account: bool,
) -> bool {
    let login_url = if switch_account {
        ACCOUNT_CHOOSER_LOGIN_URL.to_string()
    } else {
        build_login_url(locale_code)
    };

    if let Some((win, wv, _)) = login_window {
        if switch_account {
            let _ = wv.load_url(&login_url);
        }
        win.set_visible(true);
        win.set_minimized(false);
        win.set_focus();
        *last_login_poll = Instant::now();
        return true;
    }

    let mut builder = WindowBuilder::new()
        .with_title("Sign in to YouTube Music")
        .with_decorations(true)
        .with_resizable(true)
        .with_inner_size(LogicalSize::new(LOGIN_WIDTH, LOGIN_HEIGHT));

    let (icon_rgba, icon_w, icon_h) = generate_tray_rgba_icon();
    if let Ok(icon) = Icon::from_rgba(icon_rgba, icon_w, icon_h) {
        builder = builder.with_window_icon(Some(icon));
    }

    let win = match builder.build(target) {
        Ok(w) => w,
        Err(err) => {
            tracing::error!(error = %err, "failed to create official YouTube Music login window");
            return false;
        }
    };

    #[cfg(target_os = "windows")]
    {
        use tao::platform::windows::WindowExtWindows;
        let raw = win.hwnd();
        if let Err(err) = rytm_win::dwm::apply_windows_backdrop(raw, true) {
            tracing::debug!(error = %err, "DWM backdrop unavailable for login window");
        }
    }

    // Keep the native WebView user agent so Google Sign-In never blocks the flow.
    #[cfg(not(target_os = "macos"))]
    let builder = {
        let ctx = auth_web_context
            .get_or_insert_with(|| WebContext::new(Some(auth_data_dir.to_path_buf())));
        WebViewBuilder::new_with_web_context(ctx)
    };
    #[cfg(target_os = "macos")]
    let builder = WebViewBuilder::new().with_incognito(true);
    let builder = builder
        .with_devtools(false)
        .with_navigation_handler(|url| is_allowed_login_nav_url(&url))
        .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny);
    match build_platform_webview(builder.with_url(&login_url), &win) {
        Ok(wv) => {
            let win_id = win.id();
            win.set_focus();
            *last_login_poll = Instant::now();
            *login_window = Some((win, wv, win_id));
            tracing::info!("opened isolated login webview for YouTube Music");
            true
        }
        Err(err) => {
            tracing::error!(error = %err, "failed to build isolated login webview");
            false
        }
    }
}

#[cfg(feature = "desktop")]
fn build_login_url(locale_code: &str) -> String {
    let hl = if locale_code.eq_ignore_ascii_case("ja") {
        "ja"
    } else {
        "en"
    };
    format!(
        "https://accounts.google.com/ServiceLogin?service=youtube&uilel=3&passive=true&continue=https%3A%2F%2Fmusic.youtube.com%2F&hl={hl}"
    )
}

#[cfg(feature = "desktop")]
fn is_music_youtube_url(raw: &str) -> bool {
    reqwest::Url::parse(raw)
        .ok()
        .and_then(|u| {
            u.host_str()
                .map(|host| host.eq_ignore_ascii_case("music.youtube.com"))
        })
        .unwrap_or(false)
}

#[cfg(any(feature = "desktop", test))]
fn is_allowed_login_nav_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("about:blank") {
        return true;
    }
    let Ok(url) = reqwest::Url::parse(trimmed) else {
        return false;
    };
    if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
        return false;
    }
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host.to_ascii_lowercase();
    if matches!(
        host.as_str(),
        "accounts.google.com"
            | "accounts.google.co.jp"
            | "accounts.google.co.uk"
            | "accounts.google.de"
            | "accounts.google.fr"
            | "accounts.google.ca"
            | "accounts.google.com.au"
            | "accounts.google.co.kr"
            | "accounts.google.com.tw"
            | "accounts.google.com.hk"
            | "accounts.google.co.in"
            | "accounts.google.com.br"
            | "accounts.google.es"
            | "accounts.google.it"
            | "accounts.google.nl"
            | "accounts.google.pl"
            | "accounts.google.se"
            | "accounts.youtube.com"
            | "music.youtube.com"
            | "www.youtube.com"
            | "m.youtube.com"
            | "consent.youtube.com"
            | "consent.google.com"
            | "myaccount.google.com"
            | "gds.google.com"
            | "ogs.google.com"
    ) {
        return true;
    }
    let is_google_or_yt_sub = host.ends_with(".youtube.com") || host.ends_with(".google.com");
    if is_google_or_yt_sub {
        let path = url.path().to_ascii_lowercase();
        return path.starts_with("/signin")
            || path.starts_with("/servicelogin")
            || path.starts_with("/checkcookie")
            || path.starts_with("/challenge")
            || path.starts_with("/o/oauth2")
            || path.starts_with("/v3/signin")
            || path.contains("consent");
    }
    false
}

#[cfg(feature = "desktop")]
fn collect_auth_session_from_cookies<'a>(
    music_cookies: Vec<wry::cookie::Cookie<'a>>,
    youtube_cookies: Vec<wry::cookie::Cookie<'a>>,
) -> YouTubeAuthSession {
    let mut seen = HashSet::<(String, String)>::new();
    let mut cookies = Vec::with_capacity(music_cookies.len() + youtube_cookies.len());

    for (default_domain, batch) in [
        ("music.youtube.com", music_cookies),
        ("youtube.com", youtube_cookies),
    ] {
        for c in batch {
            let name = c.name().to_string();
            if name.is_empty() {
                continue;
            }
            let domain = c
                .domain()
                .filter(|d| !d.trim().is_empty())
                .unwrap_or(default_domain)
                .to_string();
            if !seen.insert((name.clone(), domain.to_ascii_lowercase())) {
                continue;
            }
            let path = c.path().unwrap_or("/").to_string();
            let secure = c.secure().unwrap_or(true);
            let expires = c
                .expires()
                .and_then(|exp| exp.datetime())
                .map(|dt| dt.unix_timestamp());
            cookies.push(AuthCookie {
                name,
                value: c.value().to_string(),
                domain,
                path,
                secure,
                expires,
            });
        }
    }

    YouTubeAuthSession {
        cookies,
        auth_user: 0,
    }
}

#[cfg(feature = "desktop")]
fn build_webview(
    window: &Window,
    web_context: &mut WebContext,
    port: u16,
    token: &str,
    axis: AppAxis,
    mini: bool,
    proxy: EventLoopProxy<DesktopEvent>,
) -> Result<WebView, String> {
    let url = format!("http://127.0.0.1:{port}/?token={token}");
    let bootstrap_json = serde_json::json!({
        "token": token,
        "port": port,
        "axis": match axis {
            AppAxis::Music => "music",
            AppAxis::YouTube => "youtube",
        },
        "rustyoutube_compiled": cfg!(feature = "rustyoutube"),
        "mini": mini,
        "platform": std::env::consts::OS,
    });
    let init_script = format!(
        "if (window.location.origin === 'http://127.0.0.1:{port}') {{ window.__RYTM_BOOTSTRAP__ = {bootstrap_json}; }}"
    );
    let drop_proxy = proxy.clone();

    let builder = WebViewBuilder::new_with_web_context(web_context)
        .with_url(&url)
        .with_background_color((12, 14, 18, 255))
        .with_initialization_script(&init_script)
        .with_autoplay(true)
        .with_drag_drop_handler(move |event| {
            if let wry::DragDropEvent::Drop { paths, .. } = event {
                if !paths.is_empty() {
                    let _ = drop_proxy.send_event(DesktopEvent::FilesDropped(paths));
                }
                return true;
            }
            false
        })
        .with_ipc_handler(move |req| {
            let body = req.body();
            match serde_json::from_str::<WebIpcCommand>(body) {
                Ok(cmd) => {
                    let _ = proxy.send_event(DesktopEvent::Ipc(cmd));
                }
                Err(err) => {
                    tracing::debug!(body = %body, error = %err, "ignored unknown webview IPC message");
                }
            }
        });
    build_platform_webview(builder, window)
        .map_err(|e| format!("failed to build WebView instance: {e}"))
}

#[cfg(all(
    feature = "desktop",
    any(
        target_os = "linux",
        target_os = "dragonfly",
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "openbsd",
    )
))]
fn build_platform_webview<'a>(
    builder: WebViewBuilder<'a>,
    window: &'a Window,
) -> wry::Result<WebView> {
    use tao::platform::unix::WindowExtUnix as _;
    use wry::WebViewBuilderExtUnix as _;
    if let Some(vbox) = window.default_vbox() {
        builder.build_gtk(vbox)
    } else {
        builder.build_gtk(window.gtk_window())
    }
}

#[cfg(all(
    feature = "desktop",
    not(any(
        target_os = "linux",
        target_os = "dragonfly",
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "openbsd",
    ))
))]
fn build_platform_webview<'a>(
    builder: WebViewBuilder<'a>,
    window: &'a Window,
) -> wry::Result<WebView> {
    builder.build(window)
}

#[cfg(feature = "desktop")]
fn file_ext_lowercase(path: &Path) -> Option<String> {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(|s| s.to_ascii_lowercase())
}

#[cfg(feature = "desktop")]
fn classify_dropped_files(paths: Vec<PathBuf>) -> (Option<PathBuf>, Option<PathBuf>) {
    let mut audio_path: Option<PathBuf> = None;
    let mut image_path: Option<PathBuf> = None;

    for path in paths {
        let Some(ext) = file_ext_lowercase(&path) else {
            continue;
        };
        if audio_path.is_none() && DROPPED_AUDIO_EXTS.contains(&ext.as_str()) && path.is_file() {
            audio_path = Some(path);
        } else if image_path.is_none() && DROPPED_IMAGE_EXTS.contains(&ext.as_str()) {
            image_path = Some(path);
        }
    }
    (audio_path, image_path)
}

#[cfg(feature = "desktop")]
fn dispatch_dropped_files(
    backend: &LiveBackend,
    runtime: &Runtime,
    webview: Option<&WebView>,
    paths: Vec<PathBuf>,
) {
    let (audio_path, image_path) = classify_dropped_files(paths);
    if audio_path.is_none() && image_path.is_none() {
        backend.emit_ws(WsEvent::Toast {
            level: "warn".to_string(),
            message: "Unsupported dropped file (drop an audio file or wallpaper image)."
                .to_string(),
        });
        return;
    }

    if let Some(path) = audio_path {
        let path_str = path.to_string_lossy().into_owned();
        let file_name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("local audio")
            .to_string();
        let b = backend.clone();
        runtime.spawn(async move {
            match b.play_local_file(path_str).await {
                Ok(_) => {
                    b.emit_ws(WsEvent::Toast {
                        level: "info".to_string(),
                        message: format!("Playing local file: {file_name}"),
                    });
                }
                Err(err) => {
                    b.emit_ws(WsEvent::Toast {
                        level: "error".to_string(),
                        message: format!("Failed to play {file_name}: {err}"),
                    });
                }
            }
        });
    }

    if let Some(path) = image_path {
        let file_name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("wallpaper")
            .to_string();
        let res = runtime.block_on(async {
            let bytes = read_dropped_wallpaper(&path)?;
            backend
                .save_wallpaper_bytes(bytes, "application/octet-stream".to_string())
                .await?;
            rytm_gpui::views::settings::activate_local_wallpaper(backend).await
        });
        match res {
            Ok(updated) => {
                if let Some(wv) = webview {
                    if let Ok(cfg_json) = serde_json::to_string(&updated.custom_theme) {
                        let js = format!(
                            "(() => {{ \
                                const cfg = {cfg_json}; \
                                const url = window.RYTM?.api?.wallpaperUrl ? window.RYTM.api.wallpaperUrl(Date.now()) : '/api/theme/wallpaper'; \
                                if (window.RYTM?.themes?.applyCustomTheme) {{ window.RYTM.themes.applyCustomTheme(cfg, {{ wallpaperUrl: url }}); }} \
                                window.dispatchEvent(new CustomEvent('rytm:wallpaper', {{ detail: {{ custom_theme: cfg, wallpaper_url: url }} }})); \
                            }})();"
                        );
                        let _ = wv.evaluate_script(&js);
                    }
                }
                backend.emit_ws(WsEvent::Toast {
                    level: "info".to_string(),
                    message: format!("Wallpaper applied: {file_name}"),
                });
            }
            Err(err) => {
                backend.emit_ws(WsEvent::Toast {
                    level: "error".to_string(),
                    message: format!("Failed to apply wallpaper {file_name}: {err}"),
                });
            }
        }
    }
}

#[cfg(feature = "desktop")]
fn read_dropped_wallpaper(path: &Path) -> rytm_server::BackendResult<Vec<u8>> {
    use rytm_server::BackendError;
    use std::io::Read as _;
    #[cfg(unix)]
    use std::os::unix::fs::OpenOptionsExt as _;
    #[cfg(windows)]
    use std::os::windows::fs::{MetadataExt as _, OpenOptionsExt as _};
    use std::path::Component;

    let local_file_error = || BackendError::bad_request("wallpaper must be a local file");
    let read_error = |err| BackendError::bad_request(format!("wallpaper read failed: {err}"));
    let path_text = path.to_string_lossy();
    let double_separator = path_text
        .as_bytes()
        .get(..2)
        .is_some_and(|prefix| prefix.iter().all(|byte| matches!(byte, b'/' | b'\\')));
    #[cfg(windows)]
    let double_separator = double_separator
        && !matches!(path.components().next(), Some(Component::Prefix(prefix))
            if matches!(prefix.kind(), std::path::Prefix::VerbatimDisk(_)));
    if double_separator
        || path
            .components()
            .any(|part| matches!(part, Component::ParentDir))
    {
        return Err(local_file_error());
    }

    let absolute = std::path::absolute(path).map_err(read_error)?;
    let is_link = |metadata: &std::fs::Metadata| {
        #[cfg(windows)]
        {
            const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
            if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                return true;
            }
        }
        metadata.file_type().is_symlink()
    };
    let check_file = |metadata: std::fs::Metadata| {
        if !metadata.is_file() || is_link(&metadata) {
            return Err(BackendError::bad_request(
                "wallpaper must be a regular file",
            ));
        }
        if metadata.len() > MAX_WALLPAPER_UPLOAD_BYTES as u64 {
            return Err(BackendError::bad_request("wallpaper exceeds 15 MiB"));
        }
        Ok(())
    };
    let check_ancestry = |path: &Path| -> rytm_server::BackendResult<()> {
        #[cfg(windows)]
        if !matches!(path.components().next(), Some(Component::Prefix(prefix))
            if matches!(prefix.kind(), std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_)))
        {
            return Err(local_file_error());
        }

        let ancestors = path.ancestors().collect::<Vec<_>>();
        for ancestor in ancestors
            .into_iter()
            .rev()
            .filter(|ancestor| ancestor.has_root())
        {
            let metadata = std::fs::symlink_metadata(ancestor).map_err(read_error)?;
            if is_link(&metadata) {
                return Err(local_file_error());
            }
            if ancestor == path {
                check_file(metadata)?;
            }
        }
        Ok(())
    };

    check_ancestry(&absolute)?;
    let canonical = std::fs::canonicalize(&absolute).map_err(read_error)?;
    check_ancestry(&canonical)?;

    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    #[cfg(unix)]
    options.custom_flags(wallpaper_no_follow_flag()?);
    let file = options.open(&canonical).map_err(read_error)?;
    check_file(file.metadata().map_err(read_error)?)?;
    let mut bytes = Vec::new();
    file.take(MAX_WALLPAPER_UPLOAD_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(read_error)?;
    if bytes.len() > MAX_WALLPAPER_UPLOAD_BYTES {
        return Err(BackendError::bad_request("wallpaper exceeds 15 MiB"));
    }
    Ok(bytes)
}

#[cfg(all(feature = "desktop", unix))]
fn wallpaper_no_follow_flag() -> rytm_server::BackendResult<i32> {
    // OpenOptionsExt takes the platform's native O_NOFOLLOW flag.
    #[cfg(any(
        target_vendor = "apple",
        target_os = "freebsd",
        target_os = "dragonfly",
        target_os = "netbsd",
        target_os = "openbsd"
    ))]
    const O_NOFOLLOW: i32 = 0x0100;
    #[cfg(all(
        any(target_os = "linux", target_os = "android"),
        any(
            target_arch = "arm",
            target_arch = "aarch64",
            target_arch = "powerpc",
            target_arch = "powerpc64",
            target_arch = "m68k"
        )
    ))]
    const O_NOFOLLOW: i32 = 0x8000;
    #[cfg(all(
        any(target_os = "linux", target_os = "android"),
        not(any(
            target_arch = "arm",
            target_arch = "aarch64",
            target_arch = "powerpc",
            target_arch = "powerpc64",
            target_arch = "m68k"
        ))
    ))]
    const O_NOFOLLOW: i32 = 0x2_0000;
    #[cfg(any(
        target_vendor = "apple",
        target_os = "freebsd",
        target_os = "dragonfly",
        target_os = "netbsd",
        target_os = "openbsd",
        target_os = "linux",
        target_os = "android"
    ))]
    return Ok(O_NOFOLLOW);

    #[cfg(not(any(
        target_vendor = "apple",
        target_os = "freebsd",
        target_os = "dragonfly",
        target_os = "netbsd",
        target_os = "openbsd",
        target_os = "linux",
        target_os = "android"
    )))]
    Err(rytm_server::BackendError::bad_request(
        "secure wallpaper file opening is unavailable on this platform",
    ))
}

#[cfg(feature = "desktop")]
#[allow(clippy::too_many_arguments)]
fn show_or_wake_window(
    window: &Window,
    webview: &mut Option<WebView>,
    web_context: &mut WebContext,
    is_visible: &mut bool,
    port: u16,
    token: &str,
    backend: &LiveBackend,
    is_mini: bool,
    proxy: &EventLoopProxy<DesktopEvent>,
) {
    if webview.is_none() {
        let axis = backend.current_axis();
        match build_webview(
            window,
            web_context,
            port,
            token,
            axis,
            is_mini,
            proxy.clone(),
        ) {
            Ok(wv) => {
                *webview = Some(wv);
                tracing::info!("recreated WebView2 after tray hibernation");
            }
            Err(err) => {
                tracing::error!(error = %err, "failed to recreate WebView2");
            }
        }
    }
    window.set_visible(true);
    window.set_minimized(false);
    window.set_focus();
    *is_visible = true;
}

#[cfg(feature = "desktop")]
#[allow(clippy::too_many_arguments)]
fn handle_close_request(
    window: &Window,
    webview: &mut Option<WebView>,
    is_visible: &mut bool,
    backend: &LiveBackend,
    runtime: &Runtime,
    no_tray: bool,
    force: bool,
    control_flow: &mut ControlFlow,
) {
    if force || no_tray {
        *control_flow = ControlFlow::Exit;
        return;
    }
    let hibernate = backend.config_snapshot().tray_hibernate_webview;
    if hibernate {
        tracing::info!("closing to tray with WebView2 hibernation");
        hibernate_cleanup_on_tray(backend, runtime);
        *webview = None;
    }
    window.set_visible(false);
    *is_visible = false;
}

/// While hibernating to the tray the main WebView2 is dropped. Playback carried by
/// browser HTML5 audio would die with it, so pause the backend for a clean state;
/// native Rust audio keeps playing through hibernation and must not be paused.
#[cfg(feature = "desktop")]
fn hibernate_cleanup_on_tray(backend: &LiveBackend, runtime: &Runtime) {
    let b = backend.clone();
    runtime.spawn(async move {
        let Ok(snap) = b.snapshot().await else {
            return;
        };
        if snap.audio_engine == "browser-html5"
            && matches!(
                snap.status,
                PlaybackStatus::Playing | PlaybackStatus::Loading
            )
        {
            tracing::info!("hibernating with browser audio; pausing for clean state");
            let _ = b.pause().await;
        }
    });
}

#[cfg(feature = "desktop")]
fn toggle_mini_with_webview(
    window: &Window,
    webview: &Option<WebView>,
    is_mini: &mut bool,
    saved_normal_size: &mut Option<PhysicalSize<u32>>,
) {
    let next_mini = !*is_mini;
    apply_mini_mode(window, is_mini, saved_normal_size, next_mini);
    if let Some(wv) = webview {
        let js = format!(
            "window.dispatchEvent(new CustomEvent('rytm:mini', {{ detail: {{ enabled: {} }} }}));",
            if next_mini { "true" } else { "false" }
        );
        let _ = wv.evaluate_script(&js);
    }
}

#[cfg(feature = "desktop")]
fn apply_mini_mode(
    window: &Window,
    is_mini: &mut bool,
    saved_normal_size: &mut Option<PhysicalSize<u32>>,
    enabled: bool,
) {
    if *is_mini == enabled {
        return;
    }
    *is_mini = enabled;
    if enabled {
        if window.is_maximized() {
            window.set_maximized(false);
        }
        *saved_normal_size = Some(window.inner_size());
        window.set_inner_size(LogicalSize::new(MINI_WIDTH, MINI_HEIGHT));
        window.set_always_on_top(true);
    } else {
        window.set_always_on_top(false);
        if let Some(prev) = saved_normal_size.take() {
            window.set_inner_size(prev);
        } else {
            window.set_inner_size(LogicalSize::new(NORMAL_WIDTH, NORMAL_HEIGHT));
        }
    }
}

/// Headless fallback compiled when `desktop` feature is disabled.
#[cfg(not(feature = "desktop"))]
pub fn run_desktop(
    runtime: Arc<Runtime>,
    backend: LiveBackend,
    server_state: Arc<ServerState>,
    ticker_handle: JoinHandle<()>,
    cfg: DesktopConfig,
) -> Result<(), String> {
    let _ = (runtime, backend, server_state, cfg);
    ticker_handle.abort();
    Err(
        "native desktop window is disabled in this headless build (compiled without the `desktop` feature). Re-run with `--web` for the HTTP/WebSocket web UI, `mcp` for the MCP stdio server, or `--help` for CLI subcommands."
            .to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets::static_assets_provider;
    use rytm_core::config::ConfigManager;
    use rytm_win::ipc::send_instance_command;

    #[test]
    #[cfg(feature = "desktop")]
    fn native_wallpaper_drop_reads_regular_local_files_within_size_limit() {
        let dir = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("rytm-wallpaper-drop-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("wallpaper.png");
        let png = b"\x89PNG\r\n\x1a\n";
        std::fs::write(&path, png).unwrap();
        assert_eq!(read_dropped_wallpaper(&path).unwrap(), png);
        assert!(read_dropped_wallpaper(&dir).is_err());
        assert!(matches!(
            read_dropped_wallpaper(Path::new(r"\\unreachable\share\wallpaper.png")),
            Err(rytm_server::BackendError::BadRequest(message)) if message == "wallpaper must be a local file"
        ));

        assert!(
            read_dropped_wallpaper(Path::new(r"\\?\UNC\unreachable\share\wallpaper.png")).is_err()
        );

        #[cfg(unix)]
        {
            let symlink = dir.join("link.png");
            std::os::unix::fs::symlink(&path, &symlink).unwrap();
            assert!(read_dropped_wallpaper(&symlink).is_err());
        }

        let target = dir.join("original");
        std::fs::create_dir_all(target.join("nested")).unwrap();
        std::fs::write(target.join("nested").join("wallpaper.png"), png).unwrap();
        let link = dir.join("linked");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&target, &link).unwrap();
        #[cfg(windows)]
        assert!(
            std::process::Command::new("cmd.exe")
                .current_dir(&dir)
                .args(["/C", "mklink", "/J", "linked", "original"])
                .output()
                .unwrap()
                .status
                .success()
        );
        assert!(read_dropped_wallpaper(&link.join("nested").join("wallpaper.png")).is_err());

        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len(MAX_WALLPAPER_UPLOAD_BYTES as u64 + 1)
            .unwrap();
        assert!(read_dropped_wallpaper(&path).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn live_router_serves_health_assets_and_cli_ipc() {
        let dir = std::env::temp_dir().join(format!(
            "rytm-app-router-test-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).expect("create temp test dir");

        let cfg_mgr = ConfigManager::from_dir(&dir);
        let backend = LiveBackend::new(cfg_mgr, dir.clone(), AppAxis::Music, true)
            .expect("build live backend");
        let token = "test-session-token-123".to_string();
        let state = Arc::new(
            ServerState::new(Arc::new(backend.clone()), token.clone())
                .with_static_assets(static_assets_provider()),
        );
        backend.attach_server_state(&state);

        let router = build_app_router(state, backend, None);
        let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .expect("bind ephemeral port");
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, router.into_make_service()).await;
        });

        let http = reqwest::Client::new();

        // 1. Unauthorized /api/health returns 401.
        let unauth = http
            .get(format!("http://127.0.0.1:{port}/api/health"))
            .send()
            .await
            .expect("unauth request");
        assert_eq!(unauth.status(), reqwest::StatusCode::UNAUTHORIZED);

        // 2. Authorized /api/health returns 200 with real metrics & feature flag.
        let ok = http
            .get(format!("http://127.0.0.1:{port}/api/health"))
            .header("X-Rytm-Token", &token)
            .send()
            .await
            .expect("auth health request");
        assert_eq!(ok.status(), reqwest::StatusCode::OK);
        let body: serde_json::Value = ok.json().await.expect("health json");
        assert_eq!(body["ok"], true);
        assert_eq!(
            body["rustyoutube_compiled"],
            cfg!(feature = "rustyoutube")
        );

        // 3. Embedded UI index.html served without auth.
        let index = http
            .get(format!("http://127.0.0.1:{port}/"))
            .send()
            .await
            .expect("index request");
        assert_eq!(index.status(), reqwest::StatusCode::OK);
        let html = index.text().await.expect("index text");
        assert!(
            (html.contains("UltraFastYT") || html.contains("RustYouTubeMusic"))
                && html.contains("kodama.css")
        );

        // 4. POST /cli rejects bad token and accepts valid InstanceCommand::Status.
        let bad_cli = send_instance_command(port, "wrong-token", &InstanceCommand::Status).await;
        assert!(bad_cli.is_err(), "mismatched CLI token must be rejected");

        let reply = send_instance_command(port, &token, &InstanceCommand::Status)
            .await
            .expect("valid CLI status command");
        assert!(reply.ok);
        assert!(reply.message.contains("[music]"));

        server.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[cfg(feature = "desktop")]
    fn ipc_parses_open_login_and_sign_out() {
        let open: WebIpcCommand =
            serde_json::from_str(r#"{"cmd":"open_login"}"#).expect("open_login ipc");
        assert!(matches!(open, WebIpcCommand::OpenLogin));

        let sign_out: WebIpcCommand =
            serde_json::from_str(r#"{"cmd":"sign_out"}"#).expect("sign_out ipc");
        assert!(matches!(sign_out, WebIpcCommand::SignOut));

        let fs_toggle: WebIpcCommand =
            serde_json::from_str(r#"{"cmd":"fullscreen"}"#).expect("fullscreen toggle");
        assert!(matches!(
            fs_toggle,
            WebIpcCommand::Fullscreen { enabled: None }
        ));

        let fs_enabled: WebIpcCommand =
            serde_json::from_str(r#"{"cmd":"fullscreen","enabled":true}"#).expect("enabled");
        assert!(matches!(
            fs_enabled,
            WebIpcCommand::Fullscreen {
                enabled: Some(true)
            }
        ));

        let fs_alias: WebIpcCommand =
            serde_json::from_str(r#"{"cmd":"fullscreen","fullscreen":false}"#).expect("alias");
        assert!(matches!(
            fs_alias,
            WebIpcCommand::Fullscreen {
                enabled: Some(false)
            }
        ));
    }

    #[test]
    #[cfg(feature = "desktop")]
    fn login_url_and_music_host_detection() {
        let ja_url = build_login_url("ja");
        assert!(ja_url.starts_with("https://accounts.google.com/ServiceLogin?"));
        assert!(ja_url.ends_with("&hl=ja"));

        let en_url = build_login_url("en");
        assert!(en_url.ends_with("&hl=en"));

        assert!(is_music_youtube_url("https://music.youtube.com/"));
        assert!(is_music_youtube_url("https://music.youtube.com/library/liked_music"));
        assert!(!is_music_youtube_url("https://accounts.google.com/ServiceLogin"));
        assert!(!is_music_youtube_url("https://www.youtube.com/"));
        assert!(!is_music_youtube_url("not-a-url"));
    }

    #[test]
    #[cfg(feature = "desktop")]
    fn collect_auth_session_dedups_by_name_and_domain() {
        let c1 = wry::cookie::Cookie::build(("SAPISID", "abc123"))
            .domain(".youtube.com")
            .path("/")
            .secure(true)
            .build();
        let c1_dup = wry::cookie::Cookie::build(("SAPISID", "duplicate-ignored"))
            .domain(".YOUTUBE.COM")
            .path("/")
            .secure(true)
            .build();
        let c2 = wry::cookie::Cookie::build(("LOGIN_INFO", "tok"))
            .domain(".youtube.com")
            .path("/")
            .secure(true)
            .build();

        let session = collect_auth_session_from_cookies(vec![c1], vec![c1_dup, c2]);
        assert!(session.is_authenticated());
        assert_eq!(session.auth_user, 0);
        assert_eq!(session.cookies.len(), 2);
        assert_eq!(session.cookie_value("SAPISID"), Some("abc123"));
        assert_eq!(session.cookie_value("LOGIN_INFO"), Some("tok"));
    }

    #[test]
    #[cfg(feature = "desktop")]
    fn cookie_domain_matching_accepts_parent_domains_and_blocks_lookalikes() {
        assert!(cookie_matches_host(".youtube.com", "music.youtube.com"));
        assert!(cookie_matches_host("YOUTUBE.COM", "www.youtube.com"));
        assert!(cookie_matches_host("music.youtube.com", "music.youtube.com"));
        assert!(!cookie_matches_host("evil-youtube.com", "music.youtube.com"));
        assert!(!cookie_matches_host(".google.com", "music.youtube.com"));
        assert!(!cookie_matches_host("", "music.youtube.com"));
        assert!(!cookie_matches_host("..youtube.com", "music.youtube.com"));
    }

    #[test]
    #[cfg(feature = "desktop")]
    fn partition_cookies_for_hosts_captures_parent_youtube_cookies_only() {
        let sapisid = wry::cookie::Cookie::build(("SAPISID", "sap"))
            .domain(".youtube.com")
            .path("/")
            .secure(true)
            .build();
        let login_info = wry::cookie::Cookie::build(("LOGIN_INFO", "info"))
            .domain(".youtube.com")
            .path("/")
            .secure(true)
            .build();
        let music_host = wry::cookie::Cookie::build(("YSC", "ysc1"))
            .domain("music.youtube.com")
            .path("/")
            .secure(true)
            .build();
        let www_host = wry::cookie::Cookie::build(("PREF", "pref1"))
            .domain("www.youtube.com")
            .path("/")
            .secure(true)
            .build();
        let google_cookie = wry::cookie::Cookie::build(("SID", "should-not-leak"))
            .domain(".google.com")
            .path("/")
            .secure(true)
            .build();

        let (music, youtube) = partition_cookies_for_hosts(vec![
            sapisid,
            login_info,
            music_host,
            www_host,
            google_cookie,
        ]);
        let session = collect_auth_session_from_cookies(music, youtube);
        assert!(session.is_authenticated());
        assert_eq!(session.cookie_value("SAPISID"), Some("sap"));
        assert_eq!(session.cookie_value("LOGIN_INFO"), Some("info"));
        assert_eq!(session.cookie_value("YSC"), Some("ysc1"));
        assert_eq!(session.cookie_value("PREF"), Some("pref1"));
        assert_eq!(session.cookie_value("SID"), None);
    }

    #[test]
    #[cfg(not(feature = "desktop"))]
    fn headless_run_desktop_returns_web_guidance() {
        let dir = std::env::temp_dir().join(format!(
            "rytm-app-headless-desk-test-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).expect("create temp test dir");
        let rt = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("runtime"),
        );
        let backend = LiveBackend::new(ConfigManager::from_dir(&dir), dir.clone(), AppAxis::Music, true)
            .expect("backend");
        let state = Arc::new(ServerState::new(Arc::new(backend.clone()), "tok"));
        let ticker = rt.spawn(async {});
        let err = run_desktop(
            rt,
            backend,
            state,
            ticker,
            DesktopConfig {
                initial_axis: AppAxis::Music,
                initial_mini: false,
                port: 0,
                no_tray: true,
                print_url: false,
                data_dir: dir.clone(),
            },
        )
        .expect_err("headless run_desktop must return guidance");
        assert!(err.contains("--web"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn allowed_login_nav_url_enforces_https_and_auth_allowlist() {
        assert!(is_allowed_login_nav_url("about:blank"));
        assert!(is_allowed_login_nav_url(
            "https://accounts.google.com/ServiceLogin?service=youtube"
        ));
        assert!(is_allowed_login_nav_url("https://accounts.google.co.jp/v3/signin"));
        assert!(is_allowed_login_nav_url("https://music.youtube.com/"));
        assert!(is_allowed_login_nav_url("https://consent.youtube.com/m?continue=1"));
        assert!(is_allowed_login_nav_url("https://myaccount.google.com/"));
        assert!(is_allowed_login_nav_url("https://foo.google.com/ServiceLogin"));

        assert!(!is_allowed_login_nav_url("http://accounts.google.com/ServiceLogin"));
        assert!(!is_allowed_login_nav_url("file:///etc/passwd"));
        assert!(!is_allowed_login_nav_url("javascript:alert(1)"));
        assert!(!is_allowed_login_nav_url("data:text/html,<h1>x</h1>"));
        assert!(!is_allowed_login_nav_url("https://evil.example/accounts.google.com"));
        assert!(!is_allowed_login_nav_url("https://accounts.google.com@evil.example/"));
        assert!(!is_allowed_login_nav_url("https://accounts.google.evil/signin"));
        assert!(!is_allowed_login_nav_url("https://accounts.google.a.b/signin"));
        assert!(!is_allowed_login_nav_url("https://docs.google.com/document/d/1"));
    }
}
