pub mod app;
pub mod components;
pub mod http_client;
pub mod i18n;
pub mod icons;
pub mod image_hq;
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

use gpui::{AppContext as _, Bounds, Context, Window, WindowBounds};
use gpui_component::{Root, TitleBar};
use rytm_core::{AppAxis, AppConfig, PlaybackSnapshot, PlaybackStatus, WsEvent};
use rytm_server::ServerState;
use rytm_win::{
    HotkeyAction, HotkeyController, SmtcAction, SmtcController, SmtcMetadata, TrayAction,
    TrayController, TrayLocale,
};
use tokio::{
    runtime::Handle,
    sync::{broadcast, mpsc},
};

use crate::{
    app::{MINI_SIZE, NORMAL_SIZE, UltraFastApp, hwnd, set_topmost},
    http_client::RytmHttpClient,
    state::PlaybackCommand,
};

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
    let http = RytmHttpClient::new(config.runtime.clone(), &config.local_base_url)?;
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
            options.window_bounds = Some(WindowBounds::Windowed(Bounds::centered(None, size, cx)));
            options.window_min_size = Some(MINI_SIZE);
            if let Some(titlebar) = options.titlebar.as_mut() {
                titlebar.title = Some("UltraFastYT".into());
            }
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
                if let Some(raw) = hwnd(window)
                    && let Err(error) = rytm_win::dwm::apply_windows_backdrop(raw, true)
                {
                    tracing::debug!(%error, "DWM backdrop unavailable");
                }
                set_topmost(window, config.initial_mini);
                let integrations = Integrations::new(&config, window);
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
            let _ = cx.update(|_, cx| view.update(cx, |app, cx| {
                if let Ok(playback) = playback {
                    app.store.set_playback(playback);
                    app.sync_lyrics_offset_for_current_track(cx);
                }
                if let Ok(account) = account { app.store.account = account; }
                if let Ok(output) = output { app.store.audio_output = output; }
                if let Ok(update) = update { app.store.update_status = update; }
                if let Ok(sleep) = sleep { app.store.sleep_timer = sleep; }
                if let Ok(config) = config && config != app.store.config { app.apply_config(config, cx); }
                app.sync_theme(cx);
                cx.notify();
            }));
        }

        loop {
            tokio::select! {
                signal = signals.recv() => {
                    let Some(signal) = signal else { break; };
                    if cx.update(|window, cx| view.update(cx, |app, cx| app.signal(signal, window, cx))).is_err() {
                        break;
                    }
                }
                event = events.recv() => match event {
                    Ok(event) => {
                        if cx.update(|window, cx| view.update(cx, |app, cx| {
                            let palette_changed = matches!(event, WsEvent::State(_));
                            let refresh = match &event {
                                WsEvent::Spectrum { .. } => {
                                    app.store.music_view == state::MusicView::Stage || app.store.mini_mode
                                }
                                WsEvent::Loudness(_) | WsEvent::SignalPath(_) => app.store.music_view == state::MusicView::Eq,
                                WsEvent::VideoSync(_) => app.store.axis == AppAxis::YouTube && app.store.yt_view == state::YtView::Cinema,
                                WsEvent::AiStep(_) => app.store.copilot_open,
                                _ => true,
                            };
                            if matches!(event, WsEvent::Auth(_) | WsEvent::Handoff(_)) {
                                app.invalidate_ui_snapshot();
                            }
                            if let Some((request_id, action)) = app.store.apply_ws_event(event) {
                                app.receive_ui_command(request_id, action, window, cx);
                            }
                            if palette_changed {
                                app.sync_theme(cx);
                                app.sync_lyrics_offset_for_current_track(cx);
                            }
                            if app.visible && refresh { cx.notify(); }
                        })).is_err() { break; }
                    }
                    Err(broadcast::error::RecvError::Lagged(missed)) => {
                        tracing::debug!(missed, "native UI lagged behind WebSocket events");
                        let refresh = cx.update(|_, cx| view.update(cx, |app, _| {
                            app.store.spawn_backend(|backend| async move {
                                tokio::join!(backend.snapshot(), backend.auth_status(), backend.sleep_timer_status())
                            })
                        }));
                        if let Ok(Ok(refresh)) = refresh && let Ok((state, account, sleep)) = refresh.await {
                            let _ = cx.update(|_, cx| view.update(cx, |app, cx| {
                                if let Ok(state) = state {
                                    app.store.set_playback(state);
                                    app.sync_lyrics_offset_for_current_track(cx);
                                }
                                if let Ok(account) = account { app.store.account = account; }
                                if let Ok(sleep) = sleep { app.store.sleep_timer = sleep; }
                                app.sync_theme(cx);
                                cx.notify();
                            }));
                        }
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    })
}

struct Integrations {
    tray: Option<TrayController>,
    hotkeys: Option<HotkeyController>,
    smtc: Option<SmtcController>,
    metadata: SmtcMetadata,
    smtc_metadata_retry_after: Option<Instant>,
    last_status: PlaybackStatus,
    last_smtc_push: Instant,
    tray_locale: TrayLocale,
}

impl Integrations {
    fn new(config: &GpuiDesktopConfig, window: &Window) -> Self {
        let tray_locale = tray_locale(i18n::Locale::resolve(&config.initial_config.locale));
        let tray = (!config.no_tray && init_tray_platform())
            .then(|| optional_integration("system tray", TrayController::new(tray_locale)))
            .flatten();
        let hotkeys = optional_integration("global hotkeys", HotkeyController::new());
        let smtc = optional_integration("media controls", SmtcController::new(hwnd(window)));
        Self {
            tray,
            hotkeys,
            smtc,
            metadata: SmtcMetadata::default(),
            smtc_metadata_retry_after: None,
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
                sync_smtc_metadata(
                    &mut self.metadata,
                    &mut self.smtc_metadata_retry_after,
                    &metadata,
                    Instant::now(),
                    |next| smtc.set_metadata(next),
                );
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

fn sync_smtc_metadata<E: std::fmt::Display>(
    cached: &mut SmtcMetadata,
    retry_after: &mut Option<Instant>,
    next: &SmtcMetadata,
    now: Instant,
    set_metadata: impl FnOnce(&SmtcMetadata) -> Result<(), E>,
) {
    if *cached == *next {
        return;
    }
    if retry_after.is_some_and(|until| now < until) {
        return;
    }
    match set_metadata(next) {
        Ok(()) => {
            *cached = next.clone();
            *retry_after = None;
        }
        Err(err) => {
            tracing::debug!(%err, "failed to update SMTC metadata; retrying after backoff");
            *retry_after = Some(now + Duration::from_secs(2));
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
                    let expired =
                        app.store.toasts.front().is_some_and(|toast| {
                            toast.received_at.elapsed() >= Duration::from_secs(5)
                        });
                    if expired {
                        app.store
                            .toasts
                            .retain(|toast| toast.received_at.elapsed() < Duration::from_secs(5));
                    }
                    if app.visible
                        && (expired || app.store.playback.status == PlaybackStatus::Playing)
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
    media.map_or_else(SmtcMetadata::default, |(title, artist, album, cover)| {
        SmtcMetadata {
            title: title.clone(),
            artist: Some(artist.clone()),
            album,
            cover_url: (!cover.is_empty()).then(|| cover.clone()),
            duration_ms: (state.duration_ms > 0).then_some(state.duration_ms),
        }
    })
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
    use super::sync_smtc_metadata;
    use rytm_win::SmtcMetadata;
    use std::time::{Duration, Instant};

    #[test]
    fn sync_smtc_metadata_retains_prior_state_and_sets_backoff_on_error() {
        let mut cached = SmtcMetadata::default();
        let mut retry_after = None;
        let next = SmtcMetadata {
            title: "Track A".into(),
            artist: Some("Artist A".into()),
            ..Default::default()
        };
        let t0 = Instant::now();

        sync_smtc_metadata(&mut cached, &mut retry_after, &next, t0, |_| Err("boom"));
        assert_eq!(cached, SmtcMetadata::default());
        assert!(retry_after.is_some());

        let mut called_during_backoff = false;
        sync_smtc_metadata(
            &mut cached,
            &mut retry_after,
            &next,
            t0 + Duration::from_millis(500),
            |_| {
                called_during_backoff = true;
                Ok::<(), &str>(())
            },
        );
        assert!(!called_during_backoff);

        sync_smtc_metadata(
            &mut cached,
            &mut retry_after,
            &next,
            t0 + Duration::from_secs(3),
            |_| Ok::<(), &str>(()),
        );
        assert_eq!(cached, next);
        assert!(retry_after.is_none());
    }
}
