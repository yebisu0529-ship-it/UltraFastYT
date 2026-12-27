pub mod app;
pub mod components;
mod glass;
pub mod http_client;
pub mod i18n;
pub mod icons;
pub mod image_hq;
pub mod navigation;
pub mod state;
pub mod theme;
pub mod video;
pub mod views;

use std::{
    cell::RefCell,
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::{AppContext as _, Bounds, Context, Pixels, Size, Window, WindowBounds, point, px, size};
use gpui_component::{Root, TitleBar};
use rytm_core::{AppAxis, AppConfig, PlaybackSnapshot, PlaybackStatus, WsEvent};
use rytm_server::ServerState;
use rytm_win::{
    HotkeyAction, HotkeyController, SmtcAction, SmtcController, SmtcMetadata, TaskbarProgress,
    TaskbarProgressState, TrayAction, TrayController, TrayLocale, WakeGuard,
};
use tokio::{
    runtime::Handle,
    sync::{broadcast, mpsc},
};

use crate::{
    app::{MINI_SIZE, NORMAL_SIZE, UltraFastApp, hwnd, set_topmost},
    http_client::RytmHttpClient,
    state::PlaybackCommand,
    theme::RytmThemePalette,
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct RectF32 {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

pub(crate) fn rect_from_bounds(bounds: Bounds<Pixels>) -> RectF32 {
    RectF32 {
        x: f32::from(bounds.origin.x),
        y: f32::from(bounds.origin.y),
        w: f32::from(bounds.size.width),
        h: f32::from(bounds.size.height),
    }
}

pub(crate) fn bounds_from_rect(rect: RectF32) -> Bounds<Pixels> {
    Bounds::new(point(px(rect.x), px(rect.y)), size(px(rect.w), px(rect.h)))
}

pub(crate) fn clamp_window_rect(
    desired: RectF32,
    displays: &[RectF32],
    min_w: f32,
    min_h: f32,
) -> Option<RectF32> {
    if displays.is_empty()
        || !desired.x.is_finite()
        || !desired.y.is_finite()
        || !desired.w.is_finite()
        || !desired.h.is_finite()
        || desired.w <= 0.0
        || desired.h <= 0.0
    {
        return None;
    }
    let best_display = displays
        .iter()
        .copied()
        .filter(|d| d.x.is_finite() && d.y.is_finite() && d.w > 0.0 && d.h > 0.0)
        .max_by(|a, b| {
            let area_a = intersection_area(desired, *a);
            let area_b = intersection_area(desired, *b);
            area_a.total_cmp(&area_b)
        })?;
    let w = desired.w.clamp(min_w.min(best_display.w), best_display.w);
    let h = desired.h.clamp(min_h.min(best_display.h), best_display.h);
    let max_x = (best_display.x + best_display.w - w).max(best_display.x);
    let max_y = (best_display.y + best_display.h - h).max(best_display.y);
    Some(RectF32 {
        x: desired.x.clamp(best_display.x, max_x),
        y: desired.y.clamp(best_display.y, max_y),
        w,
        h,
    })
}

fn intersection_area(a: RectF32, b: RectF32) -> f32 {
    let x_overlap = ((a.x + a.w).min(b.x + b.w) - a.x.max(b.x)).max(0.0);
    let y_overlap = ((a.y + a.h).min(b.y + b.h) - a.y.max(b.y)).max(0.0);
    x_overlap * y_overlap
}

fn initial_window_bounds(
    config: &AppConfig,
    initial_mini: bool,
    displays: &[RectF32],
    fallback_size: Size<Pixels>,
) -> Option<WindowBounds> {
    let wp = &config.window_placement;
    if initial_mini {
        let desired = RectF32 {
            x: wp.mini_x?,
            y: wp.mini_y?,
            w: f32::from(fallback_size.width),
            h: f32::from(fallback_size.height),
        };
        let clamped = clamp_window_rect(
            desired,
            displays,
            f32::from(MINI_SIZE.width),
            f32::from(MINI_SIZE.height),
        )?;
        return Some(WindowBounds::Windowed(bounds_from_rect(clamped)));
    }
    let desired = RectF32 {
        x: wp.x?,
        y: wp.y?,
        w: wp.width?,
        h: wp.height?,
    };
    let clamped = clamp_window_rect(
        desired,
        displays,
        f32::from(MINI_SIZE.width),
        f32::from(MINI_SIZE.height),
    )?;
    let bounds = bounds_from_rect(clamped);
    Some(if wp.maximized {
        WindowBounds::Maximized(bounds)
    } else {
        WindowBounds::Windowed(bounds)
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowAction {
    Show,
    Hide,
    Minimize,
    Close,
    Quit,
    ToggleMini,
    ToggleFullscreen,
}

pub enum GpuiSignal {
    Window(WindowAction),
    ConfigChanged(Box<AppConfig>),
}

pub struct GpuiDesktopConfig {
    pub runtime: Handle,
    pub server_state: Arc<ServerState>,
    pub data_dir: PathBuf,
    pub local_base_url: String,
    pub initial_axis: AppAxis,
    pub initial_config: AppConfig,
    pub initial_mini: bool,
    pub no_tray: bool,
    pub on_open_auth: Arc<dyn Fn(bool) + Send + Sync>,
    pub on_window_action: Arc<dyn Fn(WindowAction) + Send + Sync>,
    pub on_drop_files: Arc<dyn Fn(Vec<PathBuf>) + Send + Sync>,
    pub stop_playback: Arc<dyn Fn() + Send + Sync>,
}

pub fn run_gpui_desktop(
    config: GpuiDesktopConfig,
    signals: mpsc::UnboundedReceiver<GpuiSignal>,
    on_ready: impl FnOnce() + 'static,
) -> anyhow::Result<()> {
    let artwork_cache =
        match rytm_db::ArtworkCache::with_default_cap(config.data_dir.join("artwork_cache")) {
            Ok(cache) => Some(Arc::new(cache)),
            Err(error) => {
                tracing::warn!(%error, "artwork disk cache is unavailable");
                None
            }
        };
    let http = RytmHttpClient::with_disk_cache(
        config.runtime.clone(),
        &config.local_base_url,
        artwork_cache.clone(),
    )?;
    let result = Rc::new(RefCell::new(Ok(())));
    let launch_result = result.clone();
    gpui_platform::application()
        .with_assets(gpui_kit_assets::AllAssets)
        .with_http_client(Arc::new(http))
        .run(move |cx| {
            gpui_component::init(cx);
            let mut options = TitleBar::window_options();
            options.app_id = Some("io.ultrafastyt.desktop".to_string());
            let size = if config.initial_mini {
                MINI_SIZE
            } else {
                NORMAL_SIZE
            };
            let displays: Vec<RectF32> = cx
                .displays()
                .into_iter()
                .map(|display| rect_from_bounds(display.visible_bounds()))
                .collect();
            let restored =
                initial_window_bounds(&config.initial_config, config.initial_mini, &displays, size);
            options.window_bounds = Some(
                restored
                    .unwrap_or_else(|| WindowBounds::Windowed(Bounds::centered(None, size, cx))),
            );
            options.window_min_size = Some(MINI_SIZE);
            if let Some(titlebar) = options.titlebar.as_mut() {
                titlebar.title = Some("UltraFastYT".into());
            }
            let initial_dark = RytmThemePalette::resolve(&config.initial_config, None).dark;
            let runtime = config.runtime.clone();
            let shutdown = config.server_state.clone();
            let stop = config.stop_playback.clone();
            cx.on_app_quit(move |_| {
                shutdown.trigger_shutdown();
                let stopped = runtime.spawn_blocking({
                    let stop = stop.clone();
                    move || stop()
                });
                async move {
                    let _ = stopped.await;
                }
            })
            .detach();

            let opened = cx.open_window(options, move |window, cx| {
                if let Some(raw) = hwnd(window) {
                    if let Err(error) = rytm_win::dwm::apply_windows_backdrop(raw, initial_dark) {
                        tracing::debug!(%error, "DWM backdrop unavailable");
                    }
                    if let Err(error) = rytm_win::apply_windows_app_icon(raw) {
                        tracing::debug!(%error, "Windows app icon unavailable");
                    }
                }
                set_topmost(window, config.initial_mini);
                let integrations = Integrations::new(&config, artwork_cache.clone(), window);
                let view = cx.new(|cx| {
                    let mut app =
                        UltraFastApp::new(&config, integrations.tray.is_some(), window, cx);
                    app.tasks.push(subscribe(&app, signals, window, cx));
                    app.tasks.push(poll_integrations(integrations, window, cx));
                    app
                });
                let weak = view.downgrade();
                window.on_window_should_close(cx, move |window, cx| {
                    weak.update(cx, |app, cx| {
                        app.window_action(WindowAction::Close, window, cx)
                    })
                    .is_err()
                });
                cx.new(|cx| Root::new(view, window, cx))
            });
            cx.spawn(async move |cx| {
                let opened = opened.await;
                cx.update(|cx| {
                    if let Err(error) = opened {
                        *launch_result.borrow_mut() = Err(error);
                        cx.quit();
                    } else {
                        on_ready();
                        cx.activate(true);
                    }
                });
            })
            .detach();
        });
    std::mem::replace(&mut *result.borrow_mut(), Ok(()))
}

fn should_refresh_on_spectrum(
    effectively_visible: bool,
    playing: bool,
    axis: AppAxis,
    mini_mode: bool,
    music_view: state::MusicView,
    effective_fx: rytm_core::WaveformFxMode,
    visualizer_mode: state::VisualizerMode,
) -> bool {
    effectively_visible
        && playing
        && axis == AppAxis::Music
        && !mini_mode
        && music_view == state::MusicView::Stage
        && (effective_fx != rytm_core::WaveformFxMode::Off
            || visualizer_mode != state::VisualizerMode::Off)
}

fn subscribe(
    app: &UltraFastApp,
    mut signals: mpsc::UnboundedReceiver<GpuiSignal>,
    window: &Window,
    cx: &Context<UltraFastApp>,
) -> gpui::Task<()> {
    let mut events = app.store.subscribe();
    let initial = app.store.spawn_backend(|backend| async move {
        tokio::join!(
            backend.snapshot(),
            backend.auth_status(),
            backend.audio_devices(),
            backend.update_status(),
            backend.sleep_timer_status(),
            backend.get_config()
        )
    });
    cx.spawn_in(window, async move |view, cx| {
        if let Ok((playback, account, output, update, sleep, config)) = initial.await {
            let _ = cx.update(|window, cx| view.update(cx, |app, cx| {
                if let Ok(playback) = playback {
                    app.store.set_playback(playback);
                    app.sync_lyrics_offset_for_current_track(cx);
                    app.sync_waveform_for_current_track(cx, false);
                }
                if let Ok(account) = account && account != app.store.account {
                    app.store.apply_auth_change(account);
                }
                if let Ok(output) = output { app.store.audio_output = output; }
                if let Ok(update) = update { app.store.update_status = update; }
                if let Ok(sleep) = sleep { app.store.sleep_timer = sleep; }
                if let Ok(config) = config && config != app.store.config { app.apply_config(config, cx); }
                if !app.store.config.hardware_setup_completed {
                    cx.on_next_frame(window, |app, _, cx| views::home::first_run::begin(app, cx));
                }
                app.sync_theme(cx);
                cx.notify();
            }));
        }

        let mut replay = std::collections::VecDeque::new();
        loop {
            tokio::select! {
                signal = signals.recv() => {
                    let Some(signal) = signal else { break; };
                    if cx.update(|window, cx| view.update(cx, |app, cx| app.signal(signal, window, cx))).is_err() {
                        break;
                    }
                }
                event = async {
                    match replay.pop_front() {
                        Some(event) => Ok(event),
                        None => events.recv().await,
                    }
                } => match event {
                    Ok(event) => {
                        if cx.update(|window, cx| view.update(cx, |app, cx| {
                            let effectively_visible = app.is_effectively_visible()
                                && !crate::app::is_window_minimized(window);
                            if let WsEvent::WaveformUpdated(update) = event {
                                if app.store.apply_waveform_update(update) && effectively_visible {
                                    cx.notify();
                                }
                                return;
                            }
                            let palette_changed = matches!(event, WsEvent::State(_));
                            let playback_moved =
                                matches!(event, WsEvent::State(_) | WsEvent::SleepTimer(_));
                            let prev_track_id = if palette_changed {
                                app.store
                                    .playback
                                    .current_track
                                    .as_ref()
                                    .map(|track| track.id.clone())
                            } else {
                                None
                            };
                            let refresh = match &event {
                                WsEvent::Spectrum { .. } => should_refresh_on_spectrum(
                                    effectively_visible,
                                    app.store.playback.status == PlaybackStatus::Playing,
                                    app.store.axis,
                                    app.store.mini_mode,
                                    app.store.music_view,
                                    app.store.effective_waveform_fx(cx.reduce_motion()),
                                    app.store.visualizer_mode,
                                ),
                                WsEvent::Loudness(_) | WsEvent::SignalPath(_) => app.store.music_view == state::MusicView::Eq,
                                WsEvent::VideoSync(_) => app.store.axis == AppAxis::YouTube && app.store.yt_view == state::YtView::Cinema,
                                WsEvent::AiStep(_) => app.store.copilot_open,
                                WsEvent::LyricsUpdated(_) => {
                                    app.store.music_view == state::MusicView::Stage
                                }
                                _ => true,
                            };
                            if matches!(event, WsEvent::Auth(_) | WsEvent::Handoff(_)) {
                                app.invalidate_ui_snapshot();
                            }
                            if let Some((request_id, action)) = app.store.apply_ws_event(event) {
                                app.receive_ui_command(request_id, action, window, cx);
                            }
                            // A video that ends while the window is hidden still has to move on.
                            if playback_moved {
                                views::cinema::sync_autoplay(app, window, cx);
                            }
                            app.flush_toast_notifications(window, cx);
                            if palette_changed {
                                app.sync_theme(cx);
                                app.sync_dwm_backdrop(window);
                                app.sync_lyrics_offset_for_current_track(cx);
                                let next_track_id = app
                                    .store
                                    .playback
                                    .current_track
                                    .as_ref()
                                    .map(|track| track.id.as_str());
                                let track_changed = prev_track_id.as_deref() != next_track_id;
                                app.sync_waveform_for_current_track(cx, track_changed);
                            }
                            if effectively_visible && refresh { cx.notify(); }
                        })).is_err() { break; }
                    }
                    Err(broadcast::error::RecvError::Lagged(missed)) => {
                        tracing::debug!(missed, "native UI lagged behind WebSocket events");
                        let pending = rytm_server::ws::LaggedEvents::drain(&mut events);
                        let refresh = cx.update(|_, cx| view.update(cx, |app, _| {
                            app.store.spawn_backend(|backend| async move {
                                tokio::join!(backend.snapshot(), backend.auth_status(), backend.sleep_timer_status())
                            })
                        }));
                        let Ok(Ok(refresh)) = refresh else { break };
                        if let Ok((state, account, sleep)) = refresh.await {
                            replay = pending.replay(state.ok(), sleep.ok());
                            if let Ok(account) = account {
                                replay.retain(|event| !matches!(event, WsEvent::Auth(_)));
                                let _ = cx.update(|_, cx| view.update(cx, |app, cx| {
                                    if account != app.store.account {
                                        app.store.apply_auth_change(account);
                                    }
                                    app.invalidate_ui_snapshot();
                                    cx.notify();
                                }));
                            }
                        } else {
                            replay = pending.replay(None, None);
                        }
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TaskbarSnapshot {
    Stopped,
    Loading,
    Error,
    Progress {
        paused: bool,
        bucket: u64,
        total_non_zero: bool,
    },
}

impl TaskbarSnapshot {
    fn from_playback(status: &PlaybackStatus, pos_ms: u64, duration_ms: u64) -> Self {
        let progress = |paused| {
            let bucket = if duration_ms > 0 {
                (pos_ms.saturating_mul(1000) / duration_ms).min(1000)
            } else {
                0
            };
            Self::Progress {
                paused,
                bucket,
                total_non_zero: duration_ms > 0,
            }
        };
        match status {
            PlaybackStatus::Stopped => Self::Stopped,
            PlaybackStatus::Loading => Self::Loading,
            PlaybackStatus::Error(_) => Self::Error,
            PlaybackStatus::Playing => progress(false),
            PlaybackStatus::Paused => progress(true),
        }
    }
}

struct Integrations {
    tray: Option<TrayController>,
    hotkeys: Option<HotkeyController>,
    smtc: Option<SmtcController>,
    taskbar: Option<TaskbarProgress>,
    last_taskbar: Option<TaskbarSnapshot>,
    wake_guard: WakeGuard,
    #[cfg(windows)]
    artwork_cache: Option<Arc<rytm_db::ArtworkCache>>,
    metadata: SmtcSync,
    last_status: PlaybackStatus,
    last_smtc_push: Instant,
    tray_locale: TrayLocale,
}

impl Integrations {
    fn new(
        config: &GpuiDesktopConfig,
        artwork_cache: Option<Arc<rytm_db::ArtworkCache>>,
        window: &Window,
    ) -> Self {
        let tray_locale = tray_locale(i18n::Locale::resolve(&config.initial_config.locale));
        let tray = (!config.no_tray && init_tray_platform())
            .then(|| optional_integration("system tray", TrayController::new(tray_locale)))
            .flatten();
        let hotkeys = optional_integration("global hotkeys", HotkeyController::new());
        let window_hwnd = hwnd(window);
        let smtc = optional_integration("media controls", SmtcController::new(window_hwnd));
        let taskbar = optional_integration("taskbar progress", TaskbarProgress::new(window_hwnd));
        #[cfg(not(windows))]
        let _ = artwork_cache;
        Self {
            tray,
            hotkeys,
            smtc,
            taskbar,
            last_taskbar: None,
            wake_guard: WakeGuard::new(),
            #[cfg(windows)]
            artwork_cache,
            metadata: SmtcSync::default(),
            last_status: PlaybackStatus::Stopped,
            last_smtc_push: Instant::now(),
            tray_locale,
        }
    }

    fn poll(
        &mut self,
        app: &mut UltraFastApp,
        window: &mut Window,
        cx: &mut Context<UltraFastApp>,
    ) {
        if let Some(tray) = self.tray.as_mut() {
            #[cfg(target_os = "linux")]
            for _ in 0..16 {
                if !gtk::glib::MainContext::default().iteration(false) {
                    break;
                }
            }
            let locale = tray_locale(app.store.locale);
            if self.tray_locale != locale {
                tray.set_locale(locale);
                self.tray_locale = locale;
            }
            for action in tray.poll() {
                match action {
                    TrayAction::ShowHide => {
                        let action = if app.visible {
                            WindowAction::Hide
                        } else {
                            WindowAction::Show
                        };
                        app.window_action(action, window, cx);
                    }
                    TrayAction::PlayPause => app.playback(PlaybackCommand::Toggle, cx),
                    TrayAction::Next => app.playback(PlaybackCommand::Next, cx),
                    TrayAction::Prev => app.playback(PlaybackCommand::Previous, cx),
                    TrayAction::SwitchAxis if app.store.config.youtube_axis_enabled => {
                        let axis = if app.store.axis == AppAxis::Music {
                            AppAxis::YouTube
                        } else {
                            AppAxis::Music
                        };
                        app.playback(PlaybackCommand::Axis(axis), cx);
                    }
                    TrayAction::ToggleMini => {
                        app.window_action(WindowAction::ToggleMini, window, cx)
                    }
                    TrayAction::HibernateUi => app.window_action(WindowAction::Hide, window, cx),
                    TrayAction::Quit => app.window_action(WindowAction::Quit, window, cx),
                    TrayAction::SwitchAxis => {}
                }
            }
        }
        if let Some(hotkeys) = self.hotkeys.as_ref() {
            for action in hotkeys.poll() {
                match action {
                    HotkeyAction::PlayPause => app.playback(PlaybackCommand::Toggle, cx),
                    HotkeyAction::Next => app.playback(PlaybackCommand::Next, cx),
                    HotkeyAction::Prev => app.playback(PlaybackCommand::Previous, cx),
                    HotkeyAction::ToggleMini => {
                        app.window_action(WindowAction::ToggleMini, window, cx)
                    }
                }
            }
        }
        let keep_awake = app.visible
            && !crate::app::is_window_minimized(window)
            && app.store.axis == AppAxis::YouTube
            && app.store.yt_view == state::YtView::Cinema
            && !app.store.cinema_audio_only
            && app.store.playback.status == PlaybackStatus::Playing;
        self.wake_guard.set_keep_display_awake(keep_awake);

        if let Some(taskbar) = self.taskbar.as_mut() {
            let pos_ms = app.store.playback_position_ms();
            let duration_ms = app.store.playback.duration_ms;
            let next =
                TaskbarSnapshot::from_playback(&app.store.playback.status, pos_ms, duration_ms);
            if self.last_taskbar != Some(next) {
                let result = match next {
                    TaskbarSnapshot::Stopped => taskbar.clear(),
                    TaskbarSnapshot::Loading => {
                        taskbar.set_state(TaskbarProgressState::Indeterminate)
                    }
                    TaskbarSnapshot::Error => taskbar.set_state(TaskbarProgressState::Error),
                    TaskbarSnapshot::Progress { paused, .. } => {
                        taskbar.set_progress(pos_ms, duration_ms, paused)
                    }
                };
                match result {
                    Ok(()) => self.last_taskbar = Some(next),
                    Err(err) => tracing::debug!(%err, "taskbar progress update failed"),
                }
            }
        }

        #[cfg(windows)]
        let artwork_cache = self.artwork_cache.as_ref();
        if let Some(smtc) = self.smtc.as_mut() {
            for action in smtc.poll() {
                let command = match action {
                    SmtcAction::Play => PlaybackCommand::Play,
                    SmtcAction::Pause => PlaybackCommand::Pause,
                    SmtcAction::Toggle => PlaybackCommand::Toggle,
                    SmtcAction::Next => PlaybackCommand::Next,
                    SmtcAction::Prev => PlaybackCommand::Previous,
                    SmtcAction::SeekForward => PlaybackCommand::SeekBy(5000),
                    SmtcAction::SeekBackward => PlaybackCommand::SeekBy(-5000),
                    SmtcAction::SetPositionMs(ms) => PlaybackCommand::Seek(ms),
                    SmtcAction::Raise => {
                        app.window_action(WindowAction::Show, window, cx);
                        continue;
                    }
                    SmtcAction::Quit => {
                        app.window_action(WindowAction::Quit, window, cx);
                        continue;
                    }
                    SmtcAction::Stop => {
                        let stop = app.stop_playback.clone();
                        app.store.runtime.spawn_blocking(move || stop());
                        continue;
                    }
                };
                app.playback(command, cx);
            }
            if self.last_status != app.store.playback.status
                || self.last_smtc_push.elapsed() >= Duration::from_secs(1)
            {
                self.last_status = app.store.playback.status.clone();
                self.last_smtc_push = Instant::now();
                let metadata = media_metadata(&app.store.playback);
                #[cfg(windows)]
                let loader =
                    artwork_cache.map(|cache| move |url: &str| load_smtc_artwork_bytes(cache, url));
                #[cfg(not(windows))]
                let loader: Option<fn(&str) -> Option<Vec<u8>>> = None;
                self.metadata
                    .sync(metadata, Instant::now(), loader, |next| {
                        smtc.set_metadata(next)
                    });
                if self.last_status == PlaybackStatus::Stopped {
                    let _ = smtc.set_stopped();
                } else {
                    let playing = self.last_status == PlaybackStatus::Playing;
                    let _ = smtc.set_state(playing, app.store.playback_position_ms());
                }
            }
        }
    }
}

#[derive(Default)]
struct SmtcSync {
    published: SmtcMetadata,
    retry_after: Option<Instant>,
    artwork_probe_at: Option<Instant>,
    last_smtc_artwork: Option<(String, Vec<u8>)>,
}

impl SmtcSync {
    fn sync<E: std::fmt::Display>(
        &mut self,
        mut next: SmtcMetadata,
        now: Instant,
        load: Option<impl FnOnce(&str) -> Option<Vec<u8>>>,
        set_metadata: impl FnOnce(&SmtcMetadata) -> Result<(), E>,
    ) {
        if self
            .last_smtc_artwork
            .as_ref()
            .is_some_and(|(cached_url, _)| Some(cached_url.as_str()) != next.cover_url.as_deref())
        {
            self.last_smtc_artwork = None;
        }
        let unchanged = self.published == next;
        let already_published = unchanged && self.retry_after.is_none();
        if already_published && !self.artwork_probe_at.is_some_and(|at| now >= at) {
            return;
        }
        if self.retry_after.is_some_and(|until| now < until) {
            return;
        }
        let mut probe_at = None;
        if let Some(url) = next.cover_url.as_deref() {
            if let Some((_, bytes)) = self
                .last_smtc_artwork
                .as_ref()
                .filter(|(cached_url, _)| cached_url == url)
            {
                next.artwork_png = Some(bytes.clone());
            } else if let Some(load) = load {
                if let Some(bytes) = load(url).filter(|bytes| !bytes.is_empty()) {
                    self.last_smtc_artwork = Some((url.to_owned(), bytes.clone()));
                    next.artwork_png = Some(bytes);
                } else {
                    probe_at = Some(now + Duration::from_secs(5));
                    if already_published {
                        self.artwork_probe_at = probe_at;
                        return;
                    }
                }
            }
        }
        match set_metadata(&next) {
            Ok(()) => {
                next.artwork_png = None;
                self.published = next;
                self.artwork_probe_at = probe_at;
                self.retry_after = None;
            }
            Err(err) => {
                tracing::debug!(%err, "failed to update SMTC metadata; retrying after backoff");
                self.retry_after = Some(now + Duration::from_secs(2));
            }
        }
    }
}

fn poll_integrations(
    mut integrations: Integrations,
    window: &Window,
    cx: &Context<UltraFastApp>,
) -> gpui::Task<()> {
    cx.spawn_in(window, async move |view, cx| {
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            let alive = cx.update(|window, cx| {
                view.update(cx, |app, cx| {
                    integrations.poll(app, window, cx);
                    app.flush_toast_notifications(window, cx);
                    app.sync_dwm_backdrop(window);
                    if !app.visible || crate::app::is_window_minimized(window) {
                        app.note_hidden_or_minimized();
                        app.maybe_hibernate_after_idle(window, cx);
                    } else {
                        app.clear_hibernate_idle();
                    }
                    let expired =
                        app.store.toasts.front().is_some_and(|toast| {
                            toast.received_at.elapsed() >= Duration::from_secs(5)
                        });
                    if expired {
                        app.store
                            .toasts
                            .retain(|toast| toast.received_at.elapsed() < Duration::from_secs(5));
                    }
                    if app.is_effectively_visible()
                        && !crate::app::is_window_minimized(window)
                        && expired
                    {
                        cx.notify();
                    }
                })
            });
            if !matches!(alive, Ok(Ok(()))) {
                break;
            }
        }
    })
}

fn media_metadata(state: &PlaybackSnapshot) -> SmtcMetadata {
    let media = match state.axis {
        AppAxis::Music => state.current_track.as_ref().map(|track| {
            (
                &track.title,
                &track.artist,
                track.album.clone(),
                &track.thumbnail_url,
            )
        }),
        AppAxis::YouTube => state
            .current_video
            .as_ref()
            .map(|video| (&video.title, &video.channel, None, &video.thumbnail_url)),
    };
    let is_video = state.axis == AppAxis::YouTube;
    media.map_or_else(SmtcMetadata::default, |(title, artist, album, cover)| {
        SmtcMetadata {
            title: title.clone(),
            artist: Some(artist.clone()),
            album,
            cover_url: (!cover.is_empty()).then(|| cover.clone()),
            artwork_png: None,
            is_video,
            duration_ms: (state.duration_ms > 0).then_some(state.duration_ms),
        }
    })
}

#[cfg(windows)]
fn load_smtc_artwork_bytes(cache: &rytm_db::ArtworkCache, url: &str) -> Option<Vec<u8>> {
    let candidates = [
        Some(url.to_string()),
        crate::http_client::hero_cover_url(url),
        crate::http_client::card_thumbnail_url(url),
        crate::http_client::image_url(url),
    ];
    let (content_type, bytes) = candidates
        .into_iter()
        .flatten()
        .find_map(|candidate| cache.get(&candidate))?;
    if content_type.eq_ignore_ascii_case("image/png")
        || content_type.eq_ignore_ascii_case("image/jpeg")
    {
        return Some(bytes);
    }
    let decoded = image::load_from_memory(&bytes).ok()?;
    let mut png = Vec::new();
    decoded
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .ok()?;
    Some(png)
}

fn tray_locale(locale: i18n::Locale) -> TrayLocale {
    match locale {
        i18n::Locale::Ja => TrayLocale::Ja,
        i18n::Locale::En => TrayLocale::En,
    }
}

fn optional_integration<T>(name: &str, result: rytm_win::WinResult<T>) -> Option<T> {
    match result {
        Ok(value) => Some(value),
        Err(error) => {
            tracing::warn!(%error, integration = name, "desktop integration is unavailable");
            None
        }
    }
}

fn init_tray_platform() -> bool {
    #[cfg(target_os = "linux")]
    if let Err(error) = gtk::init() {
        tracing::warn!(%error, "GTK tray is unavailable");
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::{RectF32, SmtcSync, clamp_window_rect};
    use rytm_win::SmtcMetadata;
    use std::time::{Duration, Instant};

    #[test]
    fn clamp_window_rect_handles_disconnected_monitors_oversize_and_nan() {
        let displays = [
            RectF32 {
                x: 0.0,
                y: 0.0,
                w: 1920.0,
                h: 1080.0,
            },
            RectF32 {
                x: 1920.0,
                y: 0.0,
                w: 1920.0,
                h: 1080.0,
            },
        ];
        // On-screen placement on secondary monitor stays untouched.
        assert_eq!(
            clamp_window_rect(
                RectF32 {
                    x: 2000.0,
                    y: 120.0,
                    w: 1280.0,
                    h: 820.0,
                },
                &displays,
                360.0,
                112.0,
            ),
            Some(RectF32 {
                x: 2000.0,
                y: 120.0,
                w: 1280.0,
                h: 820.0,
            })
        );
        // Disconnected third monitor (-2500, 100) clamps back onto primary monitor.
        let single_display = [displays[0]];
        let clamped = clamp_window_rect(
            RectF32 {
                x: -2500.0,
                y: 5000.0,
                w: 3000.0,
                h: 2000.0,
            },
            &single_display,
            360.0,
            112.0,
        )
        .expect("clamped");
        assert_eq!(clamped.x, 0.0);
        assert_eq!(clamped.y, 0.0);
        assert_eq!(clamped.w, 1920.0);
        assert_eq!(clamped.h, 1080.0);

        // Non-finite inputs return None instead of poisoning bounds.
        assert_eq!(
            clamp_window_rect(
                RectF32 {
                    x: f32::NAN,
                    y: 10.0,
                    w: 800.0,
                    h: 600.0,
                },
                &single_display,
                360.0,
                112.0,
            ),
            None
        );
    }

    #[test]
    fn sync_smtc_metadata_adds_late_art_once_and_limits_cache_reads() {
        let mut sync = SmtcSync::default();
        let start = Instant::now();
        let track = SmtcMetadata {
            title: "A".into(),
            cover_url: Some("cover-a".into()),
            ..Default::default()
        };
        let mut reads = Vec::new();
        let mut sent = Vec::new();
        for sec in 0..=20 {
            sync.sync(
                track.clone(),
                start + Duration::from_secs(sec),
                Some(|url: &str| {
                    assert_eq!(url, "cover-a");
                    reads.push(sec);
                    (sec >= 6).then_some(vec![1])
                }),
                |msg| {
                    sent.push(msg.clone());
                    Ok::<_, &str>(())
                },
            );
        }
        assert_eq!(reads, [0, 5, 10]);
        let mut enriched = track.clone();
        enriched.artwork_png = Some(vec![1]);
        assert_eq!(sent, [track, enriched]);
    }

    #[test]
    fn sync_smtc_metadata_retries_late_art_and_switches_covers() {
        let mut sync = SmtcSync::default();
        let start = Instant::now();
        let mut attempts = Vec::new();
        for (sec, cover) in [
            (0, "a"),
            (5, "a"),
            (6, "a"),
            (7, "a"),
            (8, "b"),
            (13, "c"),
            (18, "c"),
        ] {
            let track = SmtcMetadata {
                title: cover.into(),
                cover_url: Some(cover.into()),
                ..Default::default()
            };
            sync.sync(
                track,
                start + Duration::from_secs(sec),
                Some(|url: &str| {
                    assert_eq!(url, cover);
                    (sec >= 5 && sec != 8).then(|| url.as_bytes().to_vec())
                }),
                |msg| {
                    assert_eq!(msg.cover_url.as_deref(), Some(cover));
                    attempts.push((sec, msg.artwork_png.clone()));
                    if sec == 5 { Err("failed") } else { Ok(()) }
                },
            );
        }
        assert_eq!(
            attempts,
            [
                (0, None),
                (5, Some(vec![b'a'])),
                (7, Some(vec![b'a'])),
                (8, None),
                (13, Some(vec![b'c'])),
            ]
        );
    }

    #[test]
    fn sync_smtc_republishes_removed_cover_after_partial_windows_update() {
        let mut sync = SmtcSync::default();
        let start = Instant::now();
        let mut attempts = Vec::new();
        for (sec, cover) in [(0, None), (1, Some("b")), (2, None), (3, None), (4, None)] {
            sync.sync(
                SmtcMetadata {
                    title: "Track".into(),
                    cover_url: cover.map(str::to_owned),
                    ..Default::default()
                },
                start + Duration::from_secs(sec),
                Some(|_: &str| Some(vec![1])),
                |msg| {
                    attempts.push((sec, msg.artwork_png.clone()));
                    if sec == 1 {
                        Err("Update failed")
                    } else {
                        Ok(())
                    }
                },
            );
        }
        assert_eq!(attempts, [(0, None), (1, Some(vec![1])), (3, None)]);
        assert!(sync.retry_after.is_none());
    }

    #[test]
    fn sync_smtc_metadata_retains_prior_state_and_sets_backoff_on_error() {
        let mut sync = SmtcSync::default();
        let loader: Option<fn(&str) -> Option<Vec<u8>>> = None;
        let next = SmtcMetadata {
            title: "Track A".into(),
            artist: Some("Artist A".into()),
            ..Default::default()
        };
        let t0 = Instant::now();

        sync.sync(next.clone(), t0, loader, |_| Err("boom"));
        assert_eq!(sync.published, SmtcMetadata::default());
        assert!(sync.retry_after.is_some());

        let mut called_during_backoff = false;
        sync.sync(
            next.clone(),
            t0 + Duration::from_millis(500),
            loader,
            |_| {
                called_during_backoff = true;
                Ok::<(), &str>(())
            },
        );
        assert!(!called_during_backoff);

        sync.sync(next.clone(), t0 + Duration::from_secs(3), loader, |_| {
            Ok::<(), &str>(())
        });
        assert_eq!(sync.published, next);
        assert!(sync.retry_after.is_none());
    }

    #[test]
    fn spectrum_refresh_gate_blocks_minimized_youtube_mini_and_fx_off() {
        use super::should_refresh_on_spectrum;
        use crate::state::{MusicView, VisualizerMode};
        use rytm_core::{AppAxis, WaveformFxMode};

        assert!(should_refresh_on_spectrum(
            true,
            true,
            AppAxis::Music,
            false,
            MusicView::Stage,
            WaveformFxMode::Dynamic,
            VisualizerMode::Off,
        ));
        assert!(should_refresh_on_spectrum(
            true,
            true,
            AppAxis::Music,
            false,
            MusicView::Stage,
            WaveformFxMode::Off,
            VisualizerMode::NeonBar,
        ));
        // Minimized / hidden
        assert!(!should_refresh_on_spectrum(
            false,
            true,
            AppAxis::Music,
            false,
            MusicView::Stage,
            WaveformFxMode::Dynamic,
            VisualizerMode::NeonBar,
        ));
        // YouTube axis
        assert!(!should_refresh_on_spectrum(
            true,
            true,
            AppAxis::YouTube,
            false,
            MusicView::Stage,
            WaveformFxMode::Dynamic,
            VisualizerMode::NeonBar,
        ));
        // Mini player (handled by 100ms/200ms ticker, not 20Hz WS)
        assert!(!should_refresh_on_spectrum(
            true,
            true,
            AppAxis::Music,
            true,
            MusicView::Stage,
            WaveformFxMode::Dynamic,
            VisualizerMode::NeonBar,
        ));
        // Both FX and visualizer off on Stage
        assert!(!should_refresh_on_spectrum(
            true,
            true,
            AppAxis::Music,
            false,
            MusicView::Stage,
            WaveformFxMode::Off,
            VisualizerMode::Off,
        ));
        // Non-Stage Music view
        assert!(!should_refresh_on_spectrum(
            true,
            true,
            AppAxis::Music,
            false,
            MusicView::Home,
            WaveformFxMode::Dynamic,
            VisualizerMode::NeonBar,
        ));
    }

    #[test]
    fn taskbar_snapshot_buckets_progress_and_diffs_states() {
        use super::TaskbarSnapshot;
        use rytm_core::PlaybackStatus;

        assert_eq!(
            TaskbarSnapshot::from_playback(&PlaybackStatus::Stopped, 1200, 300_000),
            TaskbarSnapshot::Stopped
        );
        assert_eq!(
            TaskbarSnapshot::from_playback(&PlaybackStatus::Loading, 0, 0),
            TaskbarSnapshot::Loading
        );
        assert_eq!(
            TaskbarSnapshot::from_playback(&PlaybackStatus::Error("net".into()), 50, 100),
            TaskbarSnapshot::Error
        );

        let unknown_dur = TaskbarSnapshot::from_playback(&PlaybackStatus::Playing, 500, 0);
        let zero_pos_known_dur =
            TaskbarSnapshot::from_playback(&PlaybackStatus::Playing, 0, 300_000);
        assert_eq!(
            unknown_dur,
            TaskbarSnapshot::Progress {
                paused: false,
                bucket: 0,
                total_non_zero: false,
            }
        );
        assert_ne!(unknown_dur, zero_pos_known_dur);

        let sub_bucket_a = TaskbarSnapshot::from_playback(&PlaybackStatus::Playing, 100, 300_000);
        let sub_bucket_b = TaskbarSnapshot::from_playback(&PlaybackStatus::Playing, 299, 300_000);
        let next_bucket = TaskbarSnapshot::from_playback(&PlaybackStatus::Playing, 300, 300_000);
        assert_eq!(sub_bucket_a, sub_bucket_b);
        assert_ne!(sub_bucket_a, next_bucket);

        let paused_same_bucket =
            TaskbarSnapshot::from_playback(&PlaybackStatus::Paused, 300, 300_000);
        assert_ne!(next_bucket, paused_same_bucket);

        let clamped = TaskbarSnapshot::from_playback(&PlaybackStatus::Playing, u64::MAX, 300_000);
        assert_eq!(
            clamped,
            TaskbarSnapshot::Progress {
                paused: false,
                bucket: 1000,
                total_non_zero: true,
            }
        );
    }

    #[test]
    fn sync_smtc_memoizes_artwork_across_retries_and_clears_on_cover_change() {
        let mut sync = SmtcSync::default();
        let t0 = Instant::now();
        let mut disk_reads = 0usize;
        let track_a = SmtcMetadata {
            title: "Song A".into(),
            cover_url: Some("cover-a".into()),
            ..Default::default()
        };

        sync.sync(
            track_a.clone(),
            t0,
            Some(|_: &str| {
                disk_reads += 1;
                Some(vec![9, 8, 7])
            }),
            |_| Err("transient COM failure"),
        );
        assert_eq!(disk_reads, 1);
        assert_eq!(
            sync.last_smtc_artwork.as_ref().map(|(u, _)| u.as_str()),
            Some("cover-a")
        );

        let mut published_art = None;
        sync.sync(
            track_a,
            t0 + Duration::from_secs(3),
            Some(|_: &str| {
                disk_reads += 1;
                Some(vec![9, 8, 7])
            }),
            |msg| {
                published_art = msg.artwork_png.clone();
                Ok::<(), &str>(())
            },
        );
        assert_eq!(disk_reads, 1);
        assert_eq!(published_art, Some(vec![9, 8, 7]));

        let track_no_cover = SmtcMetadata {
            title: "No Cover".into(),
            cover_url: None,
            ..Default::default()
        };
        sync.sync(
            track_no_cover,
            t0 + Duration::from_secs(4),
            Some(|_: &str| Some(vec![1])),
            |_| Ok::<(), &str>(()),
        );
        assert!(sync.last_smtc_artwork.is_none());
    }
}
