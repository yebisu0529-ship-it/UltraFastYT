//! Native Windows desktop shell (`tao` + `wry` WebView2), system tray, SMTC,
//! global hotkeys, DWM backdrop, WebView2 hibernation, and the `POST /cli`
//! single-instance IPC router.

use std::collections::HashSet;
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::post;
use axum::{Json, Router};
use rytm_core::{AppAxis, PlaybackStatus};
use rytm_innertube::{AuthCookie, YouTubeAuthSession};
use rytm_server::{RytmBackend, ServerState};
use rytm_win::ipc::{
    clear_instance_info, write_instance_info, InstanceCommand, InstanceInfo, InstanceReply,
};
use rytm_win::{
    generate_tray_rgba_icon, HotkeyAction, HotkeyController, SmtcAction, SmtcController,
    SmtcMetadata, TrayAction, TrayController, TrayLocale,
};
use serde::Deserialize;
use tao::dpi::{LogicalSize, PhysicalSize};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy, EventLoopWindowTarget};
use tao::window::{Icon, Window, WindowBuilder, WindowId};
use tokio::runtime::Runtime;
use tokio::task::JoinHandle;
use wry::{WebContext, WebView, WebViewBuilder};

use crate::backend::{LiveBackend, SmtcSyncState};

const NORMAL_WIDTH: f64 = 1280.0;
const NORMAL_HEIGHT: f64 = 820.0;
const MINI_WIDTH: f64 = 360.0;
const MINI_HEIGHT: f64 = 112.0;
const LOGIN_WIDTH: f64 = 520.0;
const LOGIN_HEIGHT: f64 = 720.0;
const LOGIN_POLL_INTERVAL: Duration = Duration::from_millis(600);

/// Signals sent from the HTTP `/cli` handler or background tasks to the host shell.
#[derive(Debug, Clone)]
pub enum DesktopSignal {
    Show,
    Hide,
    Quit,
    OpenLogin,
    ClearAuthWebView,
}

/// Callback sink delivering [`DesktopSignal`]s to either the `tao` event loop or `--web` shutdown.
pub type DesktopSignalSender = Arc<dyn Fn(DesktopSignal) + Send + Sync>;

/// Typed events delivered to the `tao` main event loop via `EventLoopProxy`.
#[derive(Debug, Clone)]
enum DesktopEvent {
    Signal(DesktopSignal),
    Ipc(WebIpcCommand),
}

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

/// Launch the native Windows desktop window, WebView2, tray, SMTC, hotkeys, and local server.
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

    let window = window_builder
        .build(&event_loop)
        .map_err(|e| format!("failed to create desktop window: {e}"))?;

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

    let mut smtc = match SmtcController::new(hwnd) {
        Ok(ctrl) => Some(ctrl),
        Err(err) => {
            tracing::warn!(error = %err, "SMTC unavailable; continuing without OS media controls");
            None
        }
    };

    let tray_locale = TrayLocale::from_code(backend.resolved_locale().code());
    let tray = if cfg.no_tray {
        None
    } else {
        match TrayController::new(tray_locale) {
            Ok(ctrl) => Some(ctrl),
            Err(err) => {
                tracing::warn!(error = %err, "tray icon unavailable; continuing without tray");
                None
            }
        }
    };

    let hotkeys = match HotkeyController::new() {
        Ok(ctrl) => Some(ctrl),
        Err(err) => {
            tracing::warn!(error = %err, "global hotkeys unavailable; continuing without them");
            None
        }
    };

    // Reusable main WebView2 context: pins the user-data folder inside the app data
    // directory (no `<exe>.WebView2` beside the release binary) and survives hibernation
    // wakeups so the same environment is reused instead of recreated.
    let mut main_web_ctx = WebContext::new(Some(cfg.data_dir.join("webview")));

    let mut webview: Option<WebView> = Some(build_webview(
        &window,
        &mut main_web_ctx,
        bound_port,
        &token,
        cfg.initial_axis,
        cfg.initial_mini,
        proxy.clone(),
    )?);

    let mut is_mini = cfg.initial_mini;
    let mut is_visible = true;
    let mut saved_normal_size: Option<PhysicalSize<u32>> = None;
    let mut last_smtc_state = SmtcSyncState::default();
    let mut last_smtc_push = Instant::now();
    let mut cleaned_up = false;

    let data_dir = cfg.data_dir;
    let no_tray = cfg.no_tray;
    let auth_data_dir = data_dir.join("webview-auth");
    let mut auth_web_context = WebContext::new(Some(auth_data_dir.clone()));
    let mut login_window: Option<(Window, WebView, WindowId)> = None;
    let mut last_login_poll = Instant::now();

    event_loop.run(move |event, target, control_flow| {
        let poll_ms = if webview.is_some() || login_window.is_some() {
            50
        } else {
            200
        };
        *control_flow = ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(poll_ms));

        match event {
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
                    open_or_focus_login_window(
                        target,
                        &mut auth_web_context,
                        &mut login_window,
                        &mut last_login_poll,
                        locale_code,
                    );
                }
                DesktopSignal::ClearAuthWebView => {
                    if let Some((_, wv, _)) = login_window.take() {
                        let _ = wv.clear_all_browsing_data();
                    }
                    let _ = std::fs::remove_dir_all(&auth_data_dir);
                    auth_web_context = WebContext::new(Some(auth_data_dir.clone()));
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
                    open_or_focus_login_window(
                        target,
                        &mut auth_web_context,
                        &mut login_window,
                        &mut last_login_poll,
                        locale_code,
                    );
                }
                WebIpcCommand::SignOut => {
                    let b = backend.clone();
                    runtime.spawn(async move {
                        let _ = b.auth_sign_out().await;
                    });
                }
            },
            Event::MainEventsCleared => {
                if login_window.is_some() && last_login_poll.elapsed() >= LOGIN_POLL_INTERVAL {
                    last_login_poll = Instant::now();
                    let harvested = login_window.as_ref().and_then(|(_, login_wv, _)| {
                        let current_url = login_wv.url().ok()?;
                        if !is_music_youtube_url(&current_url) {
                            return None;
                        }
                        let music_cookies = login_wv
                            .cookies_for_url("https://music.youtube.com")
                            .unwrap_or_default();
                        let yt_cookies = login_wv
                            .cookies_for_url("https://www.youtube.com")
                            .unwrap_or_default();
                        let session = collect_auth_session_from_cookies(music_cookies, yt_cookies);
                        session.is_authenticated().then_some(session)
                    });

                    if let Some(session) = harvested {
                        tracing::info!(
                            cookies = session.cookies.len(),
                            "captured official YouTube Music session from isolated WebView2"
                        );
                        login_window = None;
                        let b = backend.clone();
                        runtime.spawn(async move {
                            b.complete_webview_login(session).await;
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

fn open_or_focus_login_window(
    target: &EventLoopWindowTarget<DesktopEvent>,
    auth_web_context: &mut WebContext,
    login_window: &mut Option<(Window, WebView, WindowId)>,
    last_login_poll: &mut Instant,
    locale_code: &str,
) {
    if let Some((win, _, _)) = login_window {
        win.set_visible(true);
        win.set_minimized(false);
        win.set_focus();
        return;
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
            return;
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

    let login_url = build_login_url(locale_code);
    // Keep the native WebView2 user agent so Google Sign-In never blocks the flow.
    match WebViewBuilder::new_with_web_context(auth_web_context)
        .with_url(&login_url)
        .build(&win)
    {
        Ok(wv) => {
            let win_id = win.id();
            win.set_focus();
            *last_login_poll = Instant::now();
            *login_window = Some((win, wv, win_id));
            tracing::info!("opened isolated WebView2 login window for YouTube Music");
        }
        Err(err) => {
            tracing::error!(error = %err, "failed to build isolated login WebView2");
        }
    }
}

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

fn is_music_youtube_url(raw: &str) -> bool {
    reqwest::Url::parse(raw)
        .ok()
        .and_then(|u| {
            u.host_str()
                .map(|host| host.eq_ignore_ascii_case("music.youtube.com"))
        })
        .unwrap_or(false)
}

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
        "platform": "windows",
    });
    let init_script = format!("window.__RYTM_BOOTSTRAP__ = {bootstrap_json};");

    WebViewBuilder::new_with_web_context(web_context)
        .with_url(&url)
        .with_initialization_script(&init_script)
        .with_autoplay(true)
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
        })
        .build(window)
        .map_err(|e| format!("failed to build WebView2 instance: {e}"))
}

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets::static_assets_provider;
    use rytm_core::config::ConfigManager;
    use rytm_win::ipc::send_instance_command;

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
    fn ipc_parses_open_login_and_sign_out() {
        let open: WebIpcCommand =
            serde_json::from_str(r#"{"cmd":"open_login"}"#).expect("open_login ipc");
        assert!(matches!(open, WebIpcCommand::OpenLogin));

        let sign_out: WebIpcCommand =
            serde_json::from_str(r#"{"cmd":"sign_out"}"#).expect("sign_out ipc");
        assert!(matches!(sign_out, WebIpcCommand::SignOut));
    }

    #[test]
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
}
