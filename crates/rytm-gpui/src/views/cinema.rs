use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    future::Future,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AppContext, Bounds, Context, Div, ElementId, Entity, InteractiveElement, IntoElement,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit, ParentElement, Pixels,
    SharedString, SharedUri, StatefulInteractiveElement, Styled, StyledImage, Window, canvas, div,
    img, px, relative, rgb, rgba, size,
};
use gpui_component::{
    ActiveTheme, Disableable, Sizable,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
    progress::ProgressCircle,
    tooltip::Tooltip,
};
use rytm_core::{
    AppAxis, CinemaPreferences, CinemaVideoMode, GlassMode, PlaybackStatus, SponsorSegment,
    VideoDetails, VideoItem,
};
use rytm_server::{BackendError, BackendResult, PlayRequest, RytmBackend};

use crate::{
    WindowAction,
    app::{ControlAction, Overlay, UltraFastApp},
    components::{
        loading,
        page::{PageFrame, PageHeader, TITLE_LINE, page_button, space},
        parts::{
            self, OUTSET, ROW_COVER, SLIM_COVER, chip, corners, heading, pressable, row, rows,
            segment, segments, wide_picture,
        },
        volume,
    },
    glass::{self, Surface, cast, glass_mode, glass_plate, jacket_shadow, plate},
    http_client::{card_thumbnail_url, hero_cover_url, image_url},
    i18n::{Locale, Text},
    icons::{IconName, icon},
    state::{AppStore, PlaybackCommand, YtSearchStatus, YtView},
    theme::RytmThemePalette,
    video::{
        StubVideoEngine, VideoBackendKind, VideoFrame, VideoTelemetry, create_native_video_engine,
        next_sponsor_skip_target, select_video_format_for_quality, stream_endpoint,
    },
};

mod autoplay;
mod feedback;
mod gesture;
mod keys;
mod layout;
mod resume;

use autoplay::{EndContext, SleepLatch, SleepTimer, UpNext};
use feedback::{BezelIcon, Feedback, Side};
use gesture::{Click, Gesture, Held, Released, StagePointer};
use keys::{KeyMods, WatchKey, adjacent_chapter, chapter_at};
use layout::{Cards, ListLayout, TheaterPlan, WatchPlan};

/// The controls that float over the video in fullscreen, and when they step aside.
#[derive(Default)]
struct Hud {
    last_activity: Option<Instant>,
    hovered: bool,
    hidden: bool,
    /// The pointer was inside the window on the last frame.
    pointer_inside: bool,
}

const HUD_IDLE: Duration = Duration::from_millis(3000);

impl Hud {
    fn wake(&mut self) -> bool {
        self.last_activity = Some(Instant::now());
        std::mem::take(&mut self.hidden)
    }

    /// `started` is false before the first play and after the end, where the controls stay.
    /// `busy` covers an open menu, a drag and a held button.
    fn idle(&self, now: Instant, started: bool, busy: bool) -> bool {
        started
            && !busy
            && !self.hovered
            && self
                .last_activity
                .is_some_and(|at| now.saturating_duration_since(at) >= HUD_IDLE)
    }
}

/// GPUI has no hidden cursor style. Windows keeps the cursor it was last given until the next
/// mouse move asks the window again, and that move is also what brings the controls back.
#[cfg(target_os = "windows")]
fn show_pointer(visible: bool) {
    use windows::Win32::UI::WindowsAndMessaging::{IDC_ARROW, LoadCursorW, SetCursor};
    // SAFETY: both calls only read their arguments. No cursor hides the pointer.
    unsafe {
        let cursor = if visible {
            LoadCursorW(None, IDC_ARROW).ok()
        } else {
            None
        };
        SetCursor(cursor);
    }
}

#[cfg(not(target_os = "windows"))]
fn show_pointer(_visible: bool) {}

fn wake_hud(app: &UltraFastApp, cx: &mut Context<UltraFastApp>) {
    if app.store.fullscreen && app.cinema.update(cx, |ui, _| ui.wake()) {
        cx.notify();
    }
}

fn finish_rate(app: &mut UltraFastApp, cx: &mut Context<UltraFastApp>) {
    let next = app.cinema.update(cx, |ui, _| {
        ui.rate_in_flight = None;
        ui.queued_rate.take()
    });
    if let Some(rate) = next {
        set_rate(app, rate, cx);
    }
}

fn set_rate(app: &UltraFastApp, rate: f32, cx: &mut Context<UltraFastApp>) {
    if app.cinema.update(cx, |ui, _| {
        if ui.rate_in_flight.is_some() {
            ui.queued_rate = Some(rate);
            true
        } else {
            ui.rate_in_flight = Some(rate);
            false
        }
    }) {
        return;
    }
    app.run_backend_with_err(
        move |backend| async move { backend.set_volume(None, None, Some(rate)).await },
        |app, snapshot, cx| {
            app.store.playback.playback_rate = snapshot.playback_rate;
            finish_rate(app, cx);
        },
        finish_rate,
        cx,
    );
}

fn target_rate(app: &UltraFastApp, cx: &Context<UltraFastApp>) -> f32 {
    let ui = app.cinema.read(cx);
    ui.queued_rate
        .or(ui.rate_in_flight)
        .unwrap_or(app.store.playback.playback_rate)
}

fn playing_or_loading(app: &UltraFastApp) -> bool {
    matches!(
        app.store.playback.status,
        PlaybackStatus::Playing | PlaybackStatus::Loading
    )
}

fn is_live(app: &UltraFastApp) -> bool {
    app.store.yt_watch.as_ref().is_some_and(|details| {
        details.is_live && Some(details.video.id.as_str()) == current_id(app)
    })
}

/// Whether a hold that ends pauses the video again. `held_video` is the video the hold was on
/// and `playing` the one in the player now. A hold that ends because another video starts has
/// nothing to pause.
fn repause(held: Held, held_video: Option<&str>, playing: Option<&str>, ended: bool) -> bool {
    held.was_paused && !ended && held_video.is_some() && held_video == playing
}

fn end_hold(app: &UltraFastApp, held: Held, cx: &mut Context<UltraFastApp>) {
    set_rate(app, held.saved_rate, cx);
    let ended = matches!(
        app.store.playback.status,
        PlaybackStatus::Stopped | PlaybackStatus::Error(_)
    );
    let held_video = app.cinema.read(cx).video_id.clone();
    if repause(held, held_video.as_deref(), current_id(app), ended)
        && let Some(video) = held_video
    {
        // The pause names its video. It can arrive after the start of the next one, and the
        // player then leaves that one alone.
        app.run_backend(
            move |backend| async move { backend.pause_video(video).await },
            |_, _, _| {},
            cx,
        );
    }
    // The controls stepped aside for the 2x pill and come back with the release.
    wake_hud(app, cx);
    cx.notify();
}

/// Drops a press that has not become a hold. Returns the hold that was running.
fn cancel_presses(app: &UltraFastApp, cx: &mut Context<UltraFastApp>) -> Option<Held> {
    app.cinema.update(cx, |ui, _| {
        let pointer = ui.pointer.cancel();
        ui.space.cancel().or(pointer)
    })
}

/// Ends a 2x hold and drops a press that has not become one. A toggle that an earlier click
/// armed stays armed. Returns the rate a hold restores.
fn end_gestures(app: &UltraFastApp, cx: &mut Context<UltraFastApp>) -> Option<f32> {
    let held = cancel_presses(app, cx)?;
    end_hold(app, held, cx);
    Some(held.saved_rate)
}

/// Ends the gestures because the player is leaving this video, for another one or for Music.
/// A hold gives its rate back but not its pause, which would chase the request that follows
/// and could stop what that request starts.
fn end_gestures_leaving(app: &UltraFastApp, cx: &mut Context<UltraFastApp>) {
    if let Some(held) = cancel_presses(app, cx) {
        let rate_only = Held {
            was_paused: false,
            ..held
        };
        end_hold(app, rate_only, cx);
    }
}

/// Whether the toggle of a click still applies when its 200 ms are over. It belongs to the
/// video it was made on, and a menu or an overlay that opened meanwhile takes it back.
fn click_still_applies(armed_for: Option<&str>, playing: Option<&str>, covered: bool) -> bool {
    !covered && armed_for.is_some() && armed_for == playing
}

pub(crate) fn sync_interactions(
    app: &mut UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    let active = in_cinema(app) && !crate::app::is_window_minimized(window);
    let id = current_id(app).filter(|_| active);
    let overlay = overlay_open(app);
    let ended = matches!(
        app.store.playback.status,
        PlaybackStatus::Stopped | PlaybackStatus::Error(_)
    );
    // The lists reload when the YouTube pages come back into view, as they did while this
    // state only lived as long as those pages were on screen.
    let pages_hidden = app.store.axis != AppAxis::YouTube || app.store.mini_mode;
    let ui = app.cinema.read(cx);
    let changed = ui.video_id.as_deref() != id;
    let covered = overlay || ui.covers_video();
    let down = ui.pointer.is_down() || ui.space.is_down();
    let (space_down, hold_over) = (ui.space.is_down(), ui.holding() && ended);
    let stale_view = pages_hidden && ui.last_view.is_some();
    // Whatever took the keyboard gets the rest of a Space press: a text field, or a button
    // that Tab moved the focus to.
    let space_lost = space_down && !app.shortcuts_focused(window, cx);
    if changed || space_lost || hold_over || (down && (!window.is_window_active() || overlay)) {
        end_gestures(app, cx);
    }
    if changed || stale_view || covered {
        app.cinema.update(cx, |ui, _| {
            if stale_view {
                ui.last_view = None;
            }
            if covered {
                ui.take_back_click();
            }
            if changed {
                ui.change_video(id.map(str::to_owned));
            }
        });
    }
    if app.cinema.read(cx).mini_pending && !window.is_fullscreen() {
        app.cinema.update(cx, |ui, _| ui.mini_pending = false);
        app.window_action(WindowAction::ToggleMini, window, cx);
    }
}

/// Sleeps until `due`. A timer can fire early, and the gestures compare real time.
async fn sleep_until(due: Instant, cx: &gpui::AsyncApp) {
    loop {
        let left = due.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return;
        }
        cx.background_executor().timer(left).await;
    }
}

/// Shows a bezel for its second on screen. Returns the generation that names it.
fn show_bezel(
    app: &UltraFastApp,
    icon: Option<BezelIcon>,
    text: Option<SharedString>,
    cx: &mut Context<UltraFastApp>,
) -> u64 {
    // The libmpv player shows feedback in the control row, so the row has to be on screen.
    if native_video(app) {
        wake_hud(app, cx);
    }
    let generation = app
        .cinema
        .update(cx, |ui, _| ui.feedback.show_bezel(icon, text));
    let task = cx.spawn(async move |view, cx| {
        cx.background_executor()
            .timer(feedback::BEZEL_LIFETIME)
            .await;
        let _ = view.update(cx, |app, cx| {
            if app
                .cinema
                .update(cx, |ui, _| ui.feedback.expire_bezel(generation))
            {
                cx.notify();
            }
        });
    });
    app.cinema.update(cx, |ui, _| ui.bezel_task = Some(task));
    cx.notify();
    generation
}

fn show_seek(app: &UltraFastApp, side: Side, label: SeekLabel, cx: &mut Context<UltraFastApp>) {
    if native_video(app) {
        wake_hud(app, cx);
    }
    let generation = app.cinema.update(cx, |ui, _| match label {
        SeekLabel::Seconds(seconds) => ui.feedback.show_seek(side, seconds),
        SeekLabel::Chapter(title) => ui.feedback.show_chapter(side, title),
    });
    let task = cx.spawn(async move |view, cx| {
        cx.background_executor()
            .timer(feedback::SEEK_LIFETIME)
            .await;
        let _ = view.update(cx, |app, cx| {
            if app
                .cinema
                .update(cx, |ui, _| ui.feedback.expire_seek(generation))
            {
                cx.notify();
            }
        });
    });
    app.cinema.update(cx, |ui, _| ui.seek_task = Some(task));
    cx.notify();
}

/// What a seek shows at the side of the video.
enum SeekLabel {
    Seconds(u32),
    Chapter(SharedString),
}

#[derive(Clone, Copy)]
enum HoldSource {
    Pointer,
    Space,
}

/// Starts the one-shot timer that turns the press `generation` into a 2x hold.
fn arm_hold(
    source: HoldSource,
    generation: u64,
    pressed: Instant,
    window: &Window,
    cx: &mut Context<UltraFastApp>,
) {
    cx.spawn_in(window, async move |view, cx| {
        sleep_until(pressed + gesture::HOLD_DELAY, cx).await;
        let _ = cx.update(|window, cx| {
            view.update(cx, |app, cx| {
                start_hold(app, source, generation, window, cx)
            })
        });
    })
    .detach();
}

fn start_hold(
    app: &mut UltraFastApp,
    source: HoldSource,
    generation: u64,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    let paused = app.store.playback.status == PlaybackStatus::Paused;
    // A Space press needs the keyboard it was made on. The pointer needs no focus.
    let focused = match source {
        HoldSource::Pointer => true,
        HoldSource::Space => app.shortcuts_focused(window, cx),
    };
    let ui = app.cinema.read(cx);
    let eligible = focused
        && in_cinema(app)
        && (paused || app.store.playback.status == PlaybackStatus::Playing)
        && !is_live(app)
        && !ui.holding()
        && ui.video_id.as_deref() == current_id(app);
    if !eligible {
        return;
    }
    let (rate, now) = (target_rate(app, cx), Instant::now());
    let started = app.cinema.update(cx, |ui, _| match source {
        HoldSource::Pointer => ui.pointer.hold(generation, now, rate, paused),
        HoldSource::Space => ui.space.hold(generation, now, rate, paused),
    });
    if !started {
        return;
    }
    set_rate(app, gesture::HOLD_RATE, cx);
    if paused {
        app.playback(PlaybackCommand::Play, cx);
    }
    cx.notify();
}

fn stage_press(
    app: &mut UltraFastApp,
    event: &MouseDownEvent,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    app.window_focus.focus(window, cx);
    wake_hud(app, cx);
    if app.cinema.update(cx, |ui, _| ui.uncover_video()) {
        // The press that closes a menu or the drawer does nothing else.
        end_gestures(app, cx);
        cx.notify();
        return;
    }
    let now = Instant::now();
    let at = (f32::from(event.position.x), f32::from(event.position.y));
    let (generation, interrupted) = app.cinema.update(cx, |ui, _| {
        let serial = ui.press_serial.get();
        ui.pointer.press(now, at, serial, event.click_count)
    });
    if let Some(held) = interrupted {
        end_hold(app, held, cx);
    }
    arm_hold(HoldSource::Pointer, generation, now, window, cx);
}

/// A pointer move over the player wakes the fullscreen controls. An event that reports the
/// place the pointer already was is not a move and must not keep them awake.
fn wake_on_move(
    app: &mut UltraFastApp,
    event: &MouseMoveEvent,
    _: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    let at = (f32::from(event.position.x), f32::from(event.position.y));
    let moved = app
        .cinema
        .update(cx, |ui, _| ui.pointer_at.replace(at) != Some(at));
    if moved {
        wake_hud(app, cx);
    }
}

fn stage_release(
    app: &mut UltraFastApp,
    _: &MouseUpEvent,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    let up = app
        .cinema
        .update(cx, |ui, _| ui.pointer.release(Instant::now()));
    if let Some(held) = up.hold_ended {
        end_hold(app, held, cx);
    }
    match up.click {
        Some(Click::Armed { generation, due }) => {
            let icon = if playing_or_loading(app) {
                BezelIcon::Pause
            } else {
                BezelIcon::Play
            };
            let bezel = show_bezel(app, Some(icon), None, cx);
            app.cinema.update(cx, |ui, _| ui.click_bezel = Some(bezel));
            let armed_for = current_id(app).map(str::to_owned);
            cx.spawn(async move |view, cx| {
                sleep_until(due, cx).await;
                let _ = view.update(cx, |app, cx| {
                    let (fire, covered) = app.cinema.update(cx, |ui, _| {
                        let fire = ui.pointer.fire_toggle(generation, Instant::now());
                        if fire {
                            ui.click_bezel = None;
                        }
                        (fire, ui.covers_video())
                    });
                    let covered = covered || overlay_open(app);
                    if fire
                        && in_cinema(app)
                        && click_still_applies(armed_for.as_deref(), current_id(app), covered)
                    {
                        toggle_play(app, cx);
                    }
                });
            })
            .detach();
        }
        Some(Click::Cancelled) => {
            app.cinema.update(cx, |ui, _| {
                ui.click_bezel = None;
                ui.feedback.hide_bezel();
            });
            cx.notify();
        }
        None => {}
    }
    if up.fullscreen {
        app.window_action(WindowAction::ToggleFullscreen, window, cx);
    }
}

/// The button went up somewhere else, so this was not a click on the video.
fn stage_release_out(
    app: &mut UltraFastApp,
    _: &MouseUpEvent,
    _: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    if let Some(held) = app.cinema.update(cx, |ui, _| ui.pointer.cancel()) {
        end_hold(app, held, cx);
    }
}

/// Whether a wheel event scrolls down. `None` when it does not move up or down at all.
fn wheel_down(event: &gpui::ScrollEvent) -> Option<bool> {
    let y = match event.delta {
        gpui::ScrollDelta::Lines(lines) => lines.y,
        gpui::ScrollDelta::Pixels(distance) => f32::from(distance.y),
    };
    (y != 0.0).then_some(y < 0.0)
}

/// Whether the drawer of related videos is open after a wheel turn. Down pulls it up, and up
/// from the top of its list puts it away.
fn drawer_after_wheel(open: bool, down: bool, at_top: bool) -> bool {
    down || (open && !at_top)
}

/// In fullscreen the wheel pulls the related videos up over the video. Anywhere else the wheel
/// over the video is left to the page.
fn stage_scroll(
    app: &mut UltraFastApp,
    event: &gpui::ScrollEvent,
    _: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    if !app.store.fullscreen || native_video(app) {
        return;
    }
    let Some(down) = wheel_down(event) else {
        return;
    };
    wake_hud(app, cx);
    let open = app.cinema.read(cx).drawer_open;
    // The pointer is on the video and not on the list, which counts as the top of the list.
    let next = drawer_after_wheel(open, down, true);
    if next != open {
        app.cinema.update(cx, |ui, _| {
            if next {
                ui.open_drawer();
            } else {
                ui.drawer_open = false;
            }
        });
        cx.notify();
    }
    cx.stop_propagation();
}

fn stage_context(
    app: &mut UltraFastApp,
    event: &MouseDownEvent,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    app.window_focus.focus(window, cx);
    end_gestures(app, cx);
    wake_hud(app, cx);
    app.cinema.update(cx, |ui, _| {
        ui.take_back_click();
        if let Some(bounds) = ui.stage_bounds.get() {
            ui.context_at = (
                f32::from(event.position.x - bounds.origin.x),
                f32::from(event.position.y - bounds.origin.y),
            );
        }
        ui.menu = Some(Menu::Context);
    });
    cx.notify();
}

fn current_palette(app: &UltraFastApp) -> RytmThemePalette {
    app.active_palette()
}

const QUALITIES: [&str; 7] = ["auto", "2160p", "1440p", "1080p", "720p", "480p", "360p"];
/// The sleep timer lengths the settings menu offers, in minutes.
const SLEEP_MINUTES: [u32; 6] = [10, 15, 20, 30, 45, 60];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SettingsPage {
    Main,
    Captions,
    Sleep,
    /// A drag of the speed slider is part of its page, so it cannot outlive the menu.
    Speed {
        dragging: bool,
    },
    Quality,
}

const SPEED_PAGE: SettingsPage = SettingsPage::Speed { dragging: false };

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Menu {
    Settings(SettingsPage),
    Context,
    Chapters,
}

impl Menu {
    fn is_speed(self) -> bool {
        matches!(self, Self::Settings(SettingsPage::Speed { .. }))
    }
}

/// Thumbnail URLs are parsed and validated once instead of on every frame.
#[derive(Default)]
struct ThumbCache(RefCell<HashMap<String, Option<SharedUri>>>);

impl ThumbCache {
    fn get(&self, raw: &str) -> Option<SharedUri> {
        let mut cache = self.0.borrow_mut();
        if let Some(uri) = cache.get(raw) {
            return uri.clone();
        }
        if cache.len() >= 4096 {
            cache.clear();
        }
        let uri = card_thumbnail_url(raw).map(SharedUri::from);
        cache.insert(raw.to_owned(), uri.clone());
        uri
    }
}

#[derive(Default)]
pub(crate) struct CinemaState {
    pointer: StagePointer,
    space: Gesture,
    /// Counts every left press in the window while the video is on screen.
    press_serial: Rc<Cell<u64>>,
    feedback: Feedback,
    /// The bezel that announces the toggle a click armed.
    click_bezel: Option<u64>,
    bezel_task: Option<gpui::Task<()>>,
    seek_task: Option<gpui::Task<()>>,
    /// The video the gestures and overlays are about.
    video_id: Option<String>,
    watch_history: Vec<VideoItem>,
    stage_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    context_at: (f32, f32),
    stats_open: bool,
    /// The clock counts down to the end instead of up from the start.
    show_remaining: bool,
    rate_in_flight: Option<f32>,
    queued_rate: Option<f32>,
    speed_rail: Rc<Cell<Option<Bounds<Pixels>>>>,
    hud: Hud,
    /// The height the floating control bar was last laid out at.
    bar_height: Rc<Cell<Option<f32>>>,
    pointer_hidden: bool,
    /// Where the last move event put the pointer, in window coordinates.
    pointer_at: Option<(f32, f32)>,
    up_next: UpNext,
    /// The video `up_next` and `sleep_latch` are about.
    ended_video: Option<String>,
    sleep_latch: SleepLatch,
    countdown_task: Option<gpui::Task<()>>,
    /// The video whose details were asked for while the watch page was not drawing.
    related_requested: Option<u64>,
    /// The related videos are pulled up over the fullscreen video.
    drawer_open: bool,
    drawer_scroll: gpui::ScrollHandle,
    /// Where the pane beside the video is scrolled to.
    pane_scroll: gpui::ScrollHandle,
    /// The height the page of the video was last laid out at.
    page_height: Rc<Cell<Option<f32>>>,
    mini_pending: bool,
    initialized: bool,
    watcher: bool,
    last_view: Option<YtView>,
    progress: HashMap<String, (u64, u64)>,
    resume: Vec<(VideoItem, u64)>,
    resume_generation: u64,
    resume_expanded: bool,
    live_seen: Option<String>,
    thumbs: ThumbCache,
    continuation_attempted: Option<String>,
    channel: Option<String>,
    engine_key: Option<EngineLoadKey>,
    engine_error: Option<String>,
    streams_error: Option<String>,
    menu: Option<Menu>,
    scrub_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    audio_anchor: Option<(u64, u64, Instant)>,
    pending_seek: bool,
    seek_override: Option<(u64, u64, Instant)>,
    /// What YouTube says about the video, and what people wrote about it.
    details: Answer,
    comments: Answer,
    sponsor_retry_after: Option<Instant>,
    subs_loading: Option<u64>,
    watch_later_loading: Option<u64>,
}

#[derive(PartialEq, Eq)]
struct EngineLoadKey {
    video_id: String,
    quality: String,
    itag: Option<u32>,
    proxy_available: bool,
    decoder: VideoBackendKind,
}

impl EngineLoadKey {
    fn needs_load(&self, previous: Option<&Self>, loaded: bool, failed: bool) -> bool {
        previous.is_none_or(|previous| {
            if loaded {
                self.video_id != previous.video_id
                    || self.quality != previous.quality
                    || self.itag != previous.itag
                    || self.proxy_available != previous.proxy_available
            } else {
                !failed || self != previous
            }
        })
    }
}

pub fn render(
    app: &mut UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> impl IntoElement + use<> {
    let ui = app.cinema.clone();
    if !ui.read(cx).initialized {
        if app.video_engine.label() == StubVideoEngine::LABEL {
            app.video_engine = create_native_video_engine();
            app.video_engine
                .set_caption_vtt(app.store.cinema_caption_vtt.as_deref());
        }
        app.store.video_engine_label = app.video_engine.label().into();
        ui.update(cx, |ui, _| ui.initialized = true);
    }

    let view = app.store.yt_view;
    let previous = ui.read(cx).last_view;
    if should_load_home(&app.store, previous) {
        load_home(app, &ui, None, cx);
    }
    if previous != Some(view) {
        ui.update(cx, |ui, _| {
            ui.last_view = Some(view);
            ui.menu = None;
        });
        match view {
            YtView::Subscriptions => load_subscriptions(app, &ui, cx),
            YtView::WatchLater => load_watch_later(app, &ui, cx),
            YtView::Cinema => {
                load_subscriptions(app, &ui, cx);
                load_watch_later(app, &ui, cx);
            }
            _ => {}
        }
        if previous.is_none_or(|previous| previous == YtView::Cinema) {
            refresh_resume(app, &ui, cx);
        }
    }
    let live = live_entry(app).map(|entry| entry.video.id.as_str());
    if ui.read(cx).live_seen.as_deref() != live {
        let replaced = ui
            .update(cx, |ui, _| {
                std::mem::replace(&mut ui.live_seen, live.map(str::to_owned))
            })
            .is_some();
        if replaced && view != YtView::Cinema {
            refresh_resume(app, &ui, cx);
        }
    }

    let fullscreen = view == YtView::Cinema && window.is_fullscreen();
    let watching = view == YtView::Cinema && current_id(app).is_some();
    let root = div().size_full().min_h_0().flex().flex_col();
    if view != YtView::Cinema {
        ensure_stopped(app, &ui, window, cx);
    }
    if fullscreen || watching {
        return root.child(watch(app, &ui, window, cx).into_any_element());
    }
    let search = search_input(app, window, cx);
    let body = match view {
        YtView::Home => home(app, &ui, &search, window, cx).into_any_element(),
        YtView::Subscriptions => subscriptions(app, &ui, &search, window, cx).into_any_element(),
        YtView::WatchLater => watch_later(app, &ui, &search, window, cx).into_any_element(),
        YtView::Search => search_results(app, &ui, &search, window, cx).into_any_element(),
        YtView::Cinema => {
            ensure_stopped(app, &ui, window, cx);
            nothing_playing(app, &search, window, cx).into_any_element()
        }
    };
    root.child(body)
}

/// The field that searches YouTube. The first list that is shown makes it.
fn search_input(
    app: &mut UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> Entity<InputState> {
    if let Some(input) = &app.store.cinema_search_input {
        return input.clone();
    }
    let placeholder = app.store.tr(Text::SearchYouTube);
    let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
    cx.subscribe_in(&input, window, move |app, input, event, window, cx| {
        if matches!(event, InputEvent::PressEnter { .. }) && !input.read(cx).is_composing() {
            submit_search(app, input.read(cx).value().to_string(), window, cx);
        }
    })
    .detach();
    app.store.cinema_search_input = Some(input.clone());
    input
}

/// The search field with its button, `width` wide together.
fn search_box(
    app: &UltraFastApp,
    input: &Entity<InputState>,
    width: f32,
    cx: &Context<UltraFastApp>,
) -> Div {
    let palette = current_palette(app);
    let label = app.store.tr(Text::Search);
    let asked = input.clone();
    div()
        .flex_none()
        .w(px(width))
        .flex()
        .items_center()
        .gap(px(space::S))
        .child(
            div().flex_1().min_w_0().child(
                Input::new(input)
                    .cleanable(true)
                    .aria_label(app.store.t("Search YouTube", "YouTube を検索")),
            ),
        )
        .child(
            pressable(
                page_button(
                    "yt-search-submit",
                    IconName::Search,
                    label,
                    false,
                    &palette,
                    glass_mode(app),
                ),
                label,
                &palette,
            )
            .on_click(cx.listener(move |app, _, window, cx| {
                submit_search(app, asked.read(cx).value().to_string(), window, cx)
            })),
        )
}

/// The other lists to go to. Only a window without its sidebar needs them on the page.
fn list_tabs(app: &UltraFastApp, list: &ListLayout, cx: &Context<UltraFastApp>) -> Option<Div> {
    if app.show_sidebar() {
        return None;
    }
    let palette = current_palette(app);
    let accent = rgb(palette.accent);
    let tabs = [
        (YtView::Home, Text::Home),
        (YtView::Subscriptions, Text::Subscriptions),
        (YtView::WatchLater, Text::WatchLater),
        (YtView::Search, Text::Search),
        (YtView::Cinema, Text::Cinema),
    ];
    // Five views of one thing. A page too narrow for them in one piece shows chips, which wrap.
    let bar = if list.tabs_in_one_piece {
        segments(&palette)
    } else {
        div().flex().flex_wrap().gap(px(space::S))
    }
    .children(tabs.into_iter().enumerate().map(|(index, (view, label))| {
        let label = app.store.tr(label);
        let chosen = view == app.store.yt_view;
        let tab = if list.tabs_in_one_piece {
            segment(("youtube-tab", index), label, chosen, &palette)
        } else {
            chip(("youtube-tab", index), label, chosen, accent, &palette)
        };
        pressable(tab, label, &palette).on_click(cx.listener(move |app, _, window, cx| {
            app.dispatch(ControlAction::YouTube(view), window, cx);
            app.window_focus.focus(window, cx);
        }))
    }));
    Some(div().flex().child(bar))
}

/// How a list of videos begins: the name of the page with the search beside or under it. Returns
/// the page, and the column for what the list shows. `shorts` is the Shorts switch when it
/// stands beside the search.
fn list_page(
    app: &UltraFastApp,
    id: &'static str,
    name: impl Into<SharedString>,
    list: &ListLayout,
    search: &Entity<InputState>,
    shorts: Option<gpui::Stateful<Div>>,
    cx: &Context<UltraFastApp>,
) -> (gpui::Stateful<Div>, Div) {
    let frame = list.frame;
    let search = search_box(app, search, list.search, cx);
    let mut header = PageHeader::new(name, &current_palette(app));
    let mut under = Vec::new();
    if list.search_beside {
        header = header.action(search);
        if let Some(shorts) = shorts {
            header = header.action(shorts);
        }
    } else {
        under.push(
            div()
                .flex()
                .items_center()
                .gap(px(space::S))
                .child(search)
                .children(shorts),
        );
    }
    under.extend(list_tabs(app, list, cx));
    let mut page = frame.begin(
        div()
            .id(id)
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .track_scroll(&crate::navigation::page_scroll(app)),
        header,
    );
    // The search and the tabs belong to the name of the page: they stand closer to it and to
    // each other than the parts of the page do.
    let belongs_to_name = !under.is_empty();
    for (index, line) in under.into_iter().enumerate() {
        let above = if index == 0 {
            frame.lead
        } else {
            frame.section
        };
        page = page.child(line.mt(px(space::M - above)));
    }
    let column = div()
        .flex()
        .flex_col()
        .gap(px(frame.section))
        .when(belongs_to_name, |column| {
            column.mt(px(frame.lead - frame.section))
        });
    (page, column)
}

/// A heading with what belongs at the end of its line.
fn heading_line(
    title: impl Into<SharedString>,
    palette: &RytmThemePalette,
    end: impl IntoIterator<Item = gpui::AnyElement>,
) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::L))
        .child(heading(title, None, palette).flex_1().min_w_0())
        .child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(space::S))
                .children(end),
        )
}

/// A part of a list: its heading, when it has one, and its videos.
fn section(heading: Option<Div>, videos: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(space::M))
        .children(heading)
        .child(videos)
}

/// One quiet sentence where a list has nothing to show.
fn note(text: impl Into<SharedString>, palette: &RytmThemePalette) -> Div {
    div()
        .text_sm()
        .line_height(px(20.0))
        .text_color(rgb(palette.secondary_text))
        .child(text.into())
}

/// The Cinema page while nothing plays.
fn nothing_playing(
    app: &UltraFastApp,
    search: &Entity<InputState>,
    window: &Window,
    cx: &Context<UltraFastApp>,
) -> impl IntoElement + use<> {
    let list = ListLayout::new(app.content_width(window), false);
    let (page, column) = list_page(
        app,
        "youtube-cinema-empty",
        app.store.tr(Text::Cinema),
        &list,
        search,
        None,
        cx,
    );
    page.child(column.child(note(
        app.store.tr(Text::NothingPlaying),
        &current_palette(app),
    )))
}

fn submit_search(
    app: &mut UltraFastApp,
    query: String,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    let query = query.trim().to_owned();
    if super::palette::open_link_from_video_search(app, &query, window, cx) {
        return;
    }
    app.dispatch(ControlAction::YouTube(YtView::Search), window, cx);
    crate::navigation::load_video_search(app, query, cx);
}

/// A choice in one of the player's menus.
fn pill(id: impl Into<ElementId>, label: impl Into<SharedString>, selected: bool) -> Button {
    Button::new(id)
        .small()
        .label(label)
        .when(selected, |button| button.primary())
}

fn home_token_matches(store: &AppStore, token: Option<&str>) -> bool {
    token.is_none()
        || store
            .yt_home
            .as_ref()
            .and_then(|page| page.continuation.as_deref())
            == token
}

fn should_load_home(store: &AppStore, previous: Option<YtView>) -> bool {
    store.yt_view == YtView::Home
        && store.yt_home.is_none()
        && !store.yt_home_loading
        && (previous != Some(YtView::Home) || store.yt_home_reload_pending)
}

fn begin_home(store: &mut AppStore, token: Option<&str>) -> Option<u64> {
    if store.yt_home_loading || !home_token_matches(store, token) {
        return None;
    }
    store.yt_home_generation = store.yt_home_generation.wrapping_add(1);
    store.yt_home_loading = true;
    store.yt_home_reload_pending = false;
    Some(store.yt_home_generation)
}

fn finish_home(
    store: &mut AppStore,
    generation: u64,
    hide: bool,
    token: Option<String>,
    result: BackendResult<rytm_core::YouTubeHomeData>,
) {
    if store.yt_home_generation != generation
        || store.cinema_hide_shorts != hide
        || !store.yt_home_loading
        || !home_token_matches(store, token.as_deref())
    {
        return;
    }
    store.yt_home_loading = false;
    let mut page = match result {
        Ok(page) => page,
        Err(error) => {
            store.toast("error", error.to_string());
            return;
        }
    };
    if let Some(token) = token {
        let Some(home) = &mut store.yt_home else {
            return;
        };
        let mut seen = home
            .sections
            .iter()
            .flat_map(|section| section.items.iter().map(|item| item.id.clone()))
            .collect::<HashSet<_>>();
        for mut section in page.sections.drain(..) {
            section.items.retain(|item| seen.insert(item.id.clone()));
            if section.items.is_empty() {
                continue;
            }
            if let Some(previous) = home
                .sections
                .iter_mut()
                .find(|previous| previous.title == section.title)
            {
                previous.items.extend(section.items);
            } else {
                home.sections.push(section);
            }
        }
        home.continuation = page.continuation.filter(|next| *next != token);
    } else {
        store.yt_home = Some(page);
    }
}

fn load_home(
    app: &mut UltraFastApp,
    ui: &Entity<CinemaState>,
    continuation: Option<String>,
    cx: &mut Context<UltraFastApp>,
) {
    let Some(generation) = begin_home(&mut app.store, continuation.as_deref()) else {
        return;
    };
    let hide = app.store.cinema_hide_shorts;
    let token = continuation.clone();
    ui.update(cx, |ui, _| ui.continuation_attempted = token.clone());
    app.run_backend(
        move |backend| async move {
            Ok(match continuation {
                Some(token) => backend.youtube_home_continuation(token, hide).await,
                None => backend.youtube_home(hide).await,
            })
        },
        move |app, result, _| finish_home(&mut app.store, generation, hide, token, result),
        cx,
    );
}

fn refresh_resume(app: &UltraFastApp, ui: &Entity<CinemaState>, cx: &mut Context<UltraFastApp>) {
    let generation = ui.update(cx, |ui, _| {
        ui.resume_generation += 1;
        ui.resume_generation
    });
    let state = ui.downgrade();
    app.run_backend(
        |backend| async move {
            Ok(tokio::join!(
                backend.youtube_continue_watching(),
                backend.youtube_list_progress()
            ))
        },
        move |app, (saved, progress), cx| {
            let Some(state) = state.upgrade() else { return };
            if state.read(cx).resume_generation != generation {
                return;
            }
            let listed: &UltraFastApp = app;
            let saved =
                saved.map(|saved| resume::with_details(saved, |id| listed_video(listed, id)));
            state.update(cx, |ui, _| {
                match progress {
                    Ok(progress) => {
                        ui.progress = progress
                            .into_iter()
                            .map(|item| (item.video_id, (item.position_ms, item.duration_ms)))
                            .collect();
                    }
                    Err(error) => tracing::debug!(%error, "video progress is unavailable"),
                }
                match saved {
                    Ok(saved) => ui.resume = saved,
                    Err(error) => tracing::debug!(%error, "continue watching is unavailable"),
                }
            });
        },
        cx,
    );
}

/// Clears only the resume point kept on this device; YouTube history is untouched.
fn clear_resume(
    app: &UltraFastApp,
    ui: &Entity<CinemaState>,
    id: String,
    duration_ms: u64,
    cx: &mut Context<UltraFastApp>,
) {
    ui.update(cx, |ui, cx| {
        ui.resume.retain(|(video, _)| video.id != id);
        ui.progress.remove(&id);
        ui.resume_generation += 1;
        cx.notify();
    });
    let state = ui.downgrade();
    app.run_backend(
        move |backend| async move { Ok(backend.youtube_save_progress(id, 0, duration_ms).await) },
        move |app, result, cx| {
            if let Err(error) = result {
                app.store.toast("error", error.to_string());
                if let Some(state) = state.upgrade() {
                    refresh_resume(app, &state, cx);
                }
            }
        },
        cx,
    );
}

fn live_entry(app: &UltraFastApp) -> Option<resume::Entry<'_>> {
    let playback = &app.store.playback;
    let kind = resume::live_kind(&playback.status)?;
    let video = playback
        .current_video
        .as_ref()
        .filter(|_| playback.axis == AppAxis::YouTube)?;
    Some(resume::Entry {
        video,
        position_ms: app.store.playback_position_ms(),
        duration_ms: playback.duration_ms.max(video.duration_ms),
        kind,
    })
}

fn listed_video<'a>(app: &'a UltraFastApp, id: &str) -> Option<&'a VideoItem> {
    let store = &app.store;
    store
        .yt_home
        .iter()
        .flat_map(|home| home.sections.iter().flat_map(|section| &section.items))
        .chain(&store.yt_feed)
        .chain(&store.yt_watch_later)
        .chain(&store.yt_search_results)
        .chain(
            store
                .yt_watch
                .iter()
                .flat_map(|details| std::iter::once(&details.video).chain(&details.related)),
        )
        .chain(&store.playback.current_video)
        .find(|video| video.id == id)
}

fn shelf_title(title: &str, locale: Locale) -> &str {
    match (locale, title) {
        (Locale::Ja, "Music Live & 4K") => "ライブ映像・4K",
        (Locale::Ja, "Acoustic Sessions") => "アコースティックセッション",
        (Locale::Ja, "Tech Documentaries") => "テクノロジーのドキュメンタリー",
        _ => title,
    }
}

/// A first part that is named like the page itself says nothing the page's name has not said.
fn repeats_the_page(title: &str) -> bool {
    let title = title.trim();
    title.is_empty() || title.eq_ignore_ascii_case("home") || title == "ホーム"
}

/// The line a part gets for itself while there is no heading whose line it could stand in.
fn own_line(part: gpui::AnyElement) -> Div {
    div().flex().justify_end().child(part)
}

fn home(
    app: &UltraFastApp,
    ui: &Entity<CinemaState>,
    search: &Entity<InputState>,
    window: &Window,
    cx: &Context<UltraFastApp>,
) -> impl IntoElement + use<> {
    let palette = current_palette(app);
    let glass = glass_mode(app);
    let list = ListLayout::new(app.content_width(window), true);
    let change = ui.clone();
    let hide_shorts = app.store.t("Hide Shorts", "ショートを隠す");
    let shorts = pressable(
        chip(
            "hide-shorts",
            hide_shorts,
            app.store.cinema_hide_shorts,
            rgb(palette.accent),
            &palette,
        ),
        hide_shorts,
        &palette,
    )
    .when(app.store.cinema_hide_shorts, |chip| {
        chip.child(icon(IconName::Check).size(px(12.0)))
    })
    .on_click(cx.listener(move |app, _, _, cx| {
        app.store.reset_yt_home(!app.store.cinema_hide_shorts);
        load_home(app, &change, None, cx);
        cx.notify();
    }));
    // On a page too narrow for the switch beside the search, it waits for the first heading.
    let (beside, mut waiting) = if list.shorts_beside {
        (Some(shorts), None)
    } else {
        (None, Some(shorts.into_any_element()))
    };
    let (page, mut column) = list_page(
        app,
        "youtube-home",
        app.store.tr(Text::Home),
        &list,
        search,
        beside,
        cx,
    );
    let started = continue_shelf(app, ui, &list, &mut waiting, cx);
    let under_started = started.is_some();
    column = column.children(started);

    let loading = app.store.yt_home_loading;
    let Some(home) = &app.store.yt_home else {
        column = column.children(waiting.map(own_line));
        if loading {
            return page.child(
                column.child(loading_cards(
                    app,
                    list.cards,
                    app.store
                        .t("Tuning up YouTube Home", "YouTube ホームを準備中"),
                )),
            );
        }
        let state = ui.clone();
        let reload = app.store.t("Reload", "再読み込み");
        return page.child(
            column.child(
                div().flex().child(
                    pressable(
                        page_button(
                            "youtube-home-retry",
                            IconName::RefreshCw,
                            reload,
                            false,
                            &palette,
                            glass,
                        ),
                        reload,
                        &palette,
                    )
                    .on_click(cx.listener(move |app, _, _, cx| {
                        load_home(app, &state, None, cx);
                        cx.notify();
                    })),
                ),
            ),
        );
    };

    for (index, part) in home.sections.iter().enumerate() {
        let title = shelf_title(&part.title, app.store.locale);
        let title = if index > 0 || !repeats_the_page(title) {
            title
        } else if under_started {
            // Without a name of their own these would read as more of the started videos.
            app.store.t("Recommended", "おすすめ")
        } else {
            ""
        };
        let end = waiting.take();
        let line = (!title.is_empty() || end.is_some())
            .then(|| heading_line(title.to_owned(), &palette, end));
        column = column.child(section(
            line,
            grid(app, ui, part.items.iter(), index, false, list.cards, cx),
        ));
    }
    column = column.children(waiting.map(own_line));

    let generation = app.store.yt_home_generation;
    let more = home.continuation.clone().map(|token| {
        let label = app.store.t("Load more", "さらに表示");
        let button_state = ui.clone();
        let button_token = token.clone();
        let button = page_button(
            "youtube-load-more",
            IconName::ChevronDown,
            label,
            loading,
            &palette,
            glass,
        );
        // While it loads it cannot be pressed, and the Tab key passes it by.
        let button = if loading {
            button
        } else {
            pressable(button, label, &palette).on_click(cx.listener(move |app, _, _, cx| {
                if app.store.yt_home_generation == generation {
                    load_home(app, &button_state, Some(button_token.clone()), cx)
                }
            }))
        };
        // The rest loads by itself once the end of the list comes into view.
        let in_view = (!loading && ui.read(cx).continuation_attempted.as_ref() != Some(&token))
            .then(|| {
                let entity = cx.weak_entity();
                let state = ui.downgrade();
                canvas(
                    move |bounds, window, cx| {
                        let clip = window.content_mask().bounds;
                        if bounds.origin.y < clip.bottom() && bounds.bottom() > clip.origin.y {
                            window.defer(cx, move |_, cx| {
                                let Some(state) = state.upgrade() else { return };
                                let _ = entity.update(cx, |app, cx| {
                                    if app.store.axis == AppAxis::YouTube
                                        && app.store.yt_view == YtView::Home
                                        && app.store.yt_home_generation == generation
                                        && app
                                            .store
                                            .yt_home
                                            .as_ref()
                                            .and_then(|home| home.continuation.as_ref())
                                            == Some(&token)
                                        && state.read(cx).continuation_attempted.as_ref()
                                            != Some(&token)
                                    {
                                        load_home(app, &state, Some(token), cx);
                                        cx.notify();
                                    }
                                });
                            });
                        }
                    },
                    |_, _, _, _| {},
                )
                .w_full()
                .h(px(1.0))
            });
        div().flex().flex_col().child(button).children(in_view)
    });
    let loading_more = loading.then(|| {
        div()
            .h(px(parts::CONTROL))
            .px(px(space::M))
            .rounded_full()
            .border_1()
            .map(|pill| {
                plate(
                    pill,
                    glass,
                    &palette,
                    Surface::Card,
                    rgb(palette.elevated),
                    rgb(palette.border),
                )
            })
            .flex()
            .items_center()
            .gap(px(space::S))
            .child(loading::cinema_dots_indicator(
                app.store.anim_phase,
                palette.secondary_text,
            ))
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(palette.secondary_text))
                    .child(app.store.t("Loading more", "さらに読み込み中")),
            )
    });
    if more.is_some() || loading_more.is_some() {
        column = column.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(space::M))
                .children(more)
                .children(loading_more),
        );
    }
    page.child(column)
}

fn continue_shelf(
    app: &UltraFastApp,
    ui: &Entity<CinemaState>,
    list: &ListLayout,
    waiting: &mut Option<gpui::AnyElement>,
    cx: &Context<UltraFastApp>,
) -> Option<Div> {
    let palette = current_palette(app);
    let glass = glass_mode(app);
    let state = ui.read(cx);
    let entries = resume::entries(
        live_entry(app),
        &state.resume,
        &state.progress,
        app.store.cinema_hide_shorts,
    );
    if entries.is_empty() {
        return None;
    }
    // One row of the cards the lists below are made of. The rest waits behind "Show all".
    let columns = list.cards.columns;
    let overflow = entries.len() > columns;
    let expanded = overflow && state.resume_expanded;
    let toggle = overflow.then(|| {
        let state = ui.clone();
        let (glyph, label): (_, SharedString) = if expanded {
            (
                IconName::ChevronUp,
                app.store.t("Show less", "折りたたむ").into(),
            )
        } else {
            let all = app.store.t("Show all", "すべて表示");
            (
                IconName::ChevronDown,
                format!("{all} ({})", entries.len()).into(),
            )
        };
        pressable(
            page_button(
                "youtube-continue-toggle",
                glyph,
                label.clone(),
                false,
                &palette,
                glass,
            ),
            label,
            &palette,
        )
        .on_click(cx.listener(move |_, _, _, cx| {
            state.update(cx, |ui, cx| {
                ui.resume_expanded = !ui.resume_expanded;
                cx.notify();
            })
        }))
        .into_any_element()
    });
    let shown = if expanded { entries.len() } else { columns };
    let is_ja = app.store.locale == Locale::Ja;
    let cards = entries
        .iter()
        .take(shown)
        .enumerate()
        .map(|(index, entry)| {
            let video = entry.video;
            let live = entry.kind != resume::Kind::Saved;
            let line = [Some(video.channel.clone()), resume::time_hint(entry, is_ja)];
            let face = Face {
                picture: state.thumbs.get(&video.thumbnail_url),
                badge: badge(
                    app,
                    live.then_some(entry.kind),
                    entry.duration_ms.max(video.duration_ms),
                ),
                live,
                progress: Some((entry.position_ms, entry.duration_ms)),
                line: one_line(line),
                corner: (!live).then(|| clear_button(app, ui, entry, index, cx).into_any_element()),
            };
            let item = video.clone();
            let position = entry.position_ms;
            video_card(
                ("youtube-continue", index),
                CONTINUE_GROUP,
                video,
                face,
                list.cards.width,
                &palette,
                glass,
            )
            .on_click(cx.listener(move |app, _, window, cx| {
                play_video(app, item.clone(), Some(position), window, cx)
            }))
        });
    Some(section(
        Some(heading_line(
            app.store.t("Continue watching", "続きを見る"),
            &palette,
            toggle.into_iter().chain(waiting.take()),
        )),
        div()
            .flex()
            .flex_wrap()
            .gap_x(px(list.cards.gutter))
            .gap_y(px(list.cards.row_gap()))
            .children(cards),
    ))
}

/// Names the cards of started videos for what only shows while the pointer is over one.
const CONTINUE_GROUP: &str = "youtube-continue";

fn clear_button(
    app: &UltraFastApp,
    ui: &Entity<CinemaState>,
    entry: &resume::Entry<'_>,
    index: usize,
    cx: &Context<UltraFastApp>,
) -> gpui::Stateful<Div> {
    let label = app.store.t(
        "Clear resume point (this device only)",
        "再開位置を消去（この端末のみ）",
    );
    let state = ui.clone();
    let id = entry.video.id.clone();
    let duration = entry.duration_ms;
    corner_button(("youtube-continue-clear", index), label)
        .opacity(0.0)
        .group_hover(CONTINUE_GROUP, |style| style.opacity(1.0))
        .on_click(
            cx.listener(move |app, _, _, cx| clear_resume(app, &state, id.clone(), duration, cx)),
        )
}

/// A small round button over the top right corner of a picture, which takes its video off the
/// list. A press on it is not a press on the card.
fn corner_button(id: impl Into<ElementId>, label: &'static str) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .absolute()
        .top(px(space::S))
        .right(px(space::S))
        .size(px(SMALL_BUTTON))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(gpui::black().alpha(0.6))
        .hover(|style| style.bg(gpui::black().alpha(0.85)))
        .role(gpui::accesskit::Role::Button)
        .aria_label(label)
        .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(icon(IconName::X).size(px(14.0)).text_color(gpui::white()))
}

/// A small button inside a row or over a picture is this large, with a glyph of 14.
const SMALL_BUTTON: f32 = 28.0;

/// A small button that stands for itself beside the thing it acts on. Its name is shown under
/// the pointer and read by screen readers.
fn small_button(
    id: impl Into<ElementId>,
    glyph: IconName,
    label: &'static str,
    palette: &RytmThemePalette,
) -> gpui::Stateful<Div> {
    let bright = rgb(palette.foreground);
    let hover = rgb(palette.hover);
    pressable(
        div()
            .id(id)
            .flex_none()
            .size(px(SMALL_BUTTON))
            .rounded(px(corners(palette).thumb))
            .border_1()
            .border_color(gpui::transparent_black())
            .flex()
            .items_center()
            .justify_center()
            .text_color(rgb(palette.muted_text))
            .cursor_pointer()
            .hover(move |style| style.bg(hover).text_color(bright))
            .child(icon(glyph).size(px(14.0))),
        label,
        palette,
    )
    .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
}

/// What a card or a row shows of its video besides the name.
struct Face {
    picture: Option<SharedUri>,
    /// Its length, or that it is the video in the player.
    badge: Option<SharedString>,
    /// It is the video in the player.
    live: bool,
    /// How far it was watched, and of how much.
    progress: Option<(u64, u64)>,
    /// The quiet line under the name.
    line: String,
    /// What lies over the top right corner of the picture.
    corner: Option<gpui::AnyElement>,
}

/// What stands on the picture of a video: that it plays or waits in the player, else its length.
fn badge(app: &UltraFastApp, live: Option<resume::Kind>, duration_ms: u64) -> Option<SharedString> {
    match live {
        Some(resume::Kind::Paused) => Some(app.store.t("Paused", "一時停止中").into()),
        Some(_) => Some(app.store.t("Now playing", "再生中").into()),
        None => (duration_ms > 0).then(|| time(duration_ms).into()),
    }
}

/// The facts there are, in one line.
fn one_line(facts: impl IntoIterator<Item = Option<String>>) -> String {
    facts
        .into_iter()
        .flatten()
        .filter(|fact| !fact.trim().is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

/// Who made a video, and how many watched it.
fn made_by(video: &VideoItem, locale: Locale) -> String {
    one_line([
        Some(video.channel.clone()),
        video
            .view_count_text
            .as_deref()
            .map(|views| views_label(locale, views)),
    ])
}

/// The picture of a video with what lies on it.
fn video_picture(face: &mut Face, palette: &RytmThemePalette, glass: Option<GlassMode>) -> Div {
    let (badge_bg, badge_fg): (gpui::Hsla, gpui::Hsla) = if face.live {
        (rgb(palette.accent).into(), rgb(palette.on_accent).into())
    } else {
        (gpui::black().alpha(0.78), gpui::white())
    };
    wide_picture(face.picture.take(), IconName::Clapperboard, palette)
        .when_some(glass, |picture, mode| {
            picture
                .border_1()
                .border_color(glass::edge(mode))
                .shadow(jacket_shadow(mode))
        })
        .children(face.badge.take().map(|badge| {
            div()
                .absolute()
                .bottom(px(space::S))
                .right(px(space::S))
                .h(px(20.0))
                .px(px(space::XS + space::HAIR))
                .rounded(px(corners(palette).thumb))
                .bg(badge_bg)
                .flex()
                .items_center()
                .text_xs()
                .text_color(badge_fg)
                .child(badge)
        }))
        .children(face.progress.filter(|(_, duration)| *duration > 0).map(
            |(position, duration)| {
                div()
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .h(px(space::XS))
                    .bg(gpui::white().alpha(0.22))
                    .child(
                        div()
                            .h_full()
                            .w(relative(ratio(position, duration)))
                            .bg(rgb(palette.accent)),
                    )
            },
        ))
        .children(face.corner.take())
}

/// The name of a video in a list, on two lines at most.
fn video_name(title: &str, live: bool, room: f32, palette: &RytmThemePalette) -> Div {
    div()
        .text_size(px(14.0))
        .line_height(px(20.0))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(rgb(if live {
            palette.accent
        } else {
            palette.foreground
        }))
        .child(parts::Title::new(title.to_owned(), room))
}

fn quiet_line(line: impl Into<SharedString>, palette: &RytmThemePalette) -> Div {
    div()
        .text_xs()
        .line_height(px(space::L))
        .text_color(rgb(palette.secondary_text))
        .truncate()
        .child(line.into())
}

/// A video as a card: its picture on the line of the page, its name, and one quiet line.
fn video_card(
    id: impl Into<ElementId>,
    group: &'static str,
    video: &VideoItem,
    mut face: Face,
    width: f32,
    palette: &RytmThemePalette,
    glass: Option<GlassMode>,
) -> gpui::Stateful<Div> {
    let room = width - 2.0 * parts::card_padding(glass);
    parts::card(id, group, width, face.live, palette, glass)
        .child(video_picture(&mut face, palette, glass))
        .child(
            // The cards of a row are equally high, and so the lines under their names are too.
            div()
                .flex_grow(1.0)
                .flex()
                .flex_col()
                .gap(px(space::HAIR))
                .child(video_name(&video.title, face.live, room, palette).flex_grow(1.0))
                .child(quiet_line(face.line, palette)),
        )
}

/// Names the cards of a list for what only shows while the pointer is over one.
const CARD_GROUP: &str = "youtube-card";

/// Videos as cards, in rows that end where the page ends.
fn grid<'a>(
    app: &UltraFastApp,
    ui: &Entity<CinemaState>,
    videos: impl Iterator<Item = &'a VideoItem>,
    section: usize,
    removable: bool,
    cards: Cards,
    cx: &Context<UltraFastApp>,
) -> Div {
    let palette = current_palette(app);
    let glass = glass_mode(app);
    let state = ui.read(cx);
    let live = live_entry(app);
    let remove = app.store.t("Remove", "削除");
    div()
        .flex()
        .flex_wrap()
        .gap_x(px(cards.gutter))
        .gap_y(px(cards.row_gap()))
        .children(
            videos
                .filter(|video| !app.store.cinema_hide_shorts || !video.is_short)
                .enumerate()
                .map(|(index, video)| {
                    let item = video.clone();
                    let live = live.filter(|live| live.video.id == video.id);
                    let progress = live
                        .map(|live| (live.position_ms, live.duration_ms))
                        .or_else(|| state.progress.get(&video.id).copied());
                    let face = Face {
                        picture: state.thumbs.get(&video.thumbnail_url),
                        badge: badge(app, live.map(|live| live.kind), video.duration_ms),
                        live: live.is_some(),
                        progress,
                        line: made_by(video, app.store.locale),
                        corner: removable.then(|| {
                            let id = video.id.clone();
                            pressable(
                                corner_button(("remove-saved-video", index), remove),
                                remove,
                                &palette,
                            )
                            .on_click(cx.listener(move |app, _, _, cx| {
                                toggle_watch_later(app, id.clone(), None, cx)
                            }))
                            .into_any_element()
                        }),
                    };
                    video_card(
                        ElementId::Name(format!("youtube-card-{section}-{index}").into()),
                        CARD_GROUP,
                        video,
                        face,
                        cards.width,
                        &palette,
                        glass,
                    )
                    .on_click(cx.listener(move |app, _, window, cx| {
                        play_video(
                            app,
                            item.clone(),
                            progress.map(|(position, _)| position),
                            window,
                            cx,
                        )
                    }))
                }),
        )
}

/// The places of videos that are on their way: the cards of the list, still empty, under a line
/// that says what is being fetched.
fn loading_cards(app: &UltraFastApp, cards: Cards, headline: &'static str) -> Div {
    let palette = current_palette(app);
    let phase = app.store.anim_phase;
    let waiting = loading::rotating_message(
        phase,
        app.store.locale == Locale::Ja,
        &[
            (
                "Lining up fresh HD thumbnails…",
                "おすすめ動画をピックアップ中…",
            ),
            (
                "Tuning the 4K Cinema feed…",
                "4K シネマフィードを整えています…",
            ),
            ("Almost ready…", "まもなく準備が整います…"),
        ],
    );
    let width = cards.width - 2.0 * parts::card_padding(glass_mode(app));
    let bar = |share: f32, height: f32| {
        loading::shimmer_rect(
            phase,
            0.0,
            palette.well,
            palette.accent,
            Some((width * share).round()),
            height,
            corners(&palette).thumb,
        )
    };
    let card = || {
        div()
            .w(px(cards.width))
            .flex()
            .flex_col()
            .gap(px(space::S))
            .child(loading::shimmer_rect(
                phase,
                0.0,
                palette.well,
                palette.accent,
                None,
                (width * 9.0 / 16.0).round(),
                corners(&palette).control,
            ))
            // A name of one line and the quiet line, in the room a card keeps for them.
            .child(
                div()
                    .h(px(58.0))
                    .pt(px(space::XS))
                    .flex()
                    .flex_col()
                    .gap(px(space::M))
                    .child(bar(0.84, 14.0))
                    .child(bar(0.52, 12.0)),
            )
    };
    div()
        .flex()
        .flex_col()
        .gap(px(space::M))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::L))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(space::M))
                        .child(loading::cinema_dots_indicator(phase, palette.accent))
                        .child(heading(headline, None, &palette)),
                )
                .child(quiet_line(waiting, &palette).flex_none()),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(cards.gutter))
                .children((0..2 * cards.columns).map(|_| card())),
        )
}

fn auth_list_request<T: Send + 'static, F, Fut>(
    app: &UltraFastApp,
    operation: F,
    complete: impl FnOnce(&mut UltraFastApp, BackendResult<T>, &mut Context<UltraFastApp>) + 'static,
    cx: &mut Context<UltraFastApp>,
) where
    F: FnOnce(Arc<dyn RytmBackend>) -> Fut + Send + 'static,
    Fut: Future<Output = BackendResult<T>> + Send + 'static,
{
    let generation = app.store.auth_generation;
    app.run_backend(
        move |backend| async move { Ok(operation(backend).await) },
        move |app, result, cx| {
            if generation == app.store.auth_generation {
                complete(app, result, cx);
            }
        },
        cx,
    );
}

fn load_subscriptions(
    app: &UltraFastApp,
    ui: &Entity<CinemaState>,
    cx: &mut Context<UltraFastApp>,
) {
    let auth_generation = app.store.auth_generation;
    auth_list_request(
        app,
        |backend| async move { backend.youtube_subscriptions().await },
        |app, result, _| match result {
            Ok(channels) => app.store.yt_subs = channels,
            Err(error) => app.store.toast("error", error.to_string()),
        },
        cx,
    );
    if app.store.yt_view == YtView::Subscriptions {
        ui.update(cx, |ui, _| ui.subs_loading = Some(auth_generation));
        let state = ui.downgrade();
        auth_list_request(
            app,
            |backend| async move { backend.youtube_feed().await },
            move |app, feed, cx| {
                match feed {
                    Ok(feed) => app.store.yt_feed = feed,
                    Err(error) => app.store.toast("error", error.to_string()),
                }
                if let Some(state) = state.upgrade() {
                    state.update(cx, |ui, _| ui.subs_loading = None);
                }
            },
            cx,
        );
    }
}

fn subscriptions(
    app: &UltraFastApp,
    ui: &Entity<CinemaState>,
    search: &Entity<InputState>,
    window: &Window,
    cx: &Context<UltraFastApp>,
) -> impl IntoElement + use<> {
    let all = ui.clone();
    let selected = ui.read(cx).channel.as_deref();
    let subs_loading = ui.read(cx).subs_loading == Some(app.store.auth_generation);
    let palette = current_palette(app);
    let accent = rgb(palette.accent);
    let list = ListLayout::new(app.content_width(window), false);
    let (page, column) = list_page(
        app,
        "youtube-subscriptions",
        app.store.tr(Text::Subscriptions),
        &list,
        search,
        None,
        cx,
    );
    let all_channels = app.store.t("All channels", "すべてのチャンネル");
    let unsubscribe = app.store.t("Unsubscribe", "登録解除");
    let channels = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(px(space::M))
        .gap_y(px(space::S))
        .child(
            pressable(
                chip(
                    "yt-channel-all",
                    all_channels,
                    selected.is_none(),
                    accent,
                    &palette,
                ),
                all_channels,
                &palette,
            )
            .on_click(cx.listener(move |_, _, _, cx| {
                all.update(cx, |ui, cx| {
                    ui.channel = None;
                    cx.notify();
                })
            })),
        )
        .children(app.store.yt_subs.iter().enumerate().map(|(index, sub)| {
            let id = sub.channel_id.clone();
            let remove = sub.channel_id.clone();
            let state = ui.clone();
            let face = sub
                .avatar_url
                .as_deref()
                .and_then(image_url)
                .map(|source| img(source).flex_none().size(px(20.0)).rounded_full());
            let channel = chip(
                ("yt-channel", index),
                sub.name.clone(),
                selected == Some(&id),
                accent,
                &palette,
            )
            // A chip puts its words first. The face is added behind them and shown before them.
            .when(face.is_some(), |chip| {
                chip.flex_row_reverse().pl(px(space::S))
            })
            .children(face);
            // The channel, and right behind it what ends the subscription.
            div()
                .flex()
                .items_center()
                .gap(px(space::HAIR))
                .child(
                    pressable(channel, sub.name.clone(), &palette).on_click(cx.listener(
                        move |_, _, _, cx| {
                            state.update(cx, |ui, cx| {
                                ui.channel = Some(id.clone());
                                cx.notify();
                            })
                        },
                    )),
                )
                .child(
                    small_button(
                        ("yt-unsubscribe", index),
                        IconName::UserMinus,
                        unsubscribe,
                        &palette,
                    )
                    .on_click(cx.listener(move |app, _, _, cx| {
                        toggle_subscription(app, remove.clone(), None, None, cx)
                    })),
                )
        }));
    let column = column.child(channels);
    if subs_loading && app.store.yt_feed.is_empty() {
        return page.child(
            column.child(loading_cards(
                app,
                list.cards,
                app.store
                    .t("Loading subscriptions", "登録チャンネルを読み込み中"),
            )),
        );
    }
    if app.store.yt_feed.is_empty() {
        return page.child(
            column.child(note(
                app.store
                    .t("No subscription videos", "登録チャンネルの動画はありません"),
                &palette,
            )),
        );
    }
    page.child(
        column.child(grid(
            app,
            ui,
            app.store
                .yt_feed
                .iter()
                .filter(|video| selected.is_none() || video.channel_id.as_deref() == selected),
            0,
            false,
            list.cards,
            cx,
        )),
    )
}

fn load_watch_later(app: &UltraFastApp, ui: &Entity<CinemaState>, cx: &mut Context<UltraFastApp>) {
    let auth_generation = app.store.auth_generation;
    ui.update(cx, |ui, _| ui.watch_later_loading = Some(auth_generation));
    let state = ui.downgrade();
    auth_list_request(
        app,
        |backend| async move { backend.youtube_watch_later().await },
        move |app, videos, cx| {
            match videos {
                Ok(videos) => app.store.yt_watch_later = videos,
                Err(error) => app.store.toast("error", error.to_string()),
            }
            if let Some(state) = state.upgrade() {
                state.update(cx, |ui, _| ui.watch_later_loading = None);
            }
        },
        cx,
    );
}

fn watch_later(
    app: &UltraFastApp,
    ui: &Entity<CinemaState>,
    search: &Entity<InputState>,
    window: &Window,
    cx: &Context<UltraFastApp>,
) -> impl IntoElement + use<> {
    let watch_later_loading = ui.read(cx).watch_later_loading == Some(app.store.auth_generation);
    let list = ListLayout::new(app.content_width(window), false);
    let (page, column) = list_page(
        app,
        "youtube-watch-later",
        app.store.tr(Text::WatchLater),
        &list,
        search,
        None,
        cx,
    );
    let videos = &app.store.yt_watch_later;
    page.child(if watch_later_loading && videos.is_empty() {
        column.child(loading_cards(
            app,
            list.cards,
            app.store.t("Loading Watch later", "後で見るを読み込み中"),
        ))
    } else if videos.is_empty() {
        column.child(note(
            app.store.t("No saved videos", "保存済みの動画はありません"),
            &current_palette(app),
        ))
    } else {
        column.child(grid(app, ui, videos.iter(), 0, true, list.cards, cx))
    })
}

fn search_results(
    app: &UltraFastApp,
    ui: &Entity<CinemaState>,
    search: &Entity<InputState>,
    window: &Window,
    cx: &Context<UltraFastApp>,
) -> impl IntoElement + use<> {
    let status = app.store.cinema_search_status;
    let palette = current_palette(app);
    let is_ja = app.store.locale == Locale::Ja;
    let query = &app.store.cinema_search_query;
    let hide = app.store.cinema_hide_shorts;
    let found = app
        .store
        .yt_search_results
        .iter()
        .any(|video| !hide || !video.is_short);
    let list = ListLayout::new(app.content_width(window), false);
    let (page, column) = list_page(
        app,
        "youtube-search-results",
        if query.is_empty() {
            app.store.tr(Text::Search).to_owned()
        } else {
            query.clone()
        },
        &list,
        search,
        None,
        cx,
    );
    page.child(if query.is_empty() {
        column.child(note(
            app.store.t(
                "Search for videos with the box above.",
                "上の検索欄から動画を検索できます。",
            ),
            &palette,
        ))
    } else if status == YtSearchStatus::Loading && !found {
        column.child(loading_cards(
            app,
            list.cards,
            app.store.t("Searching YouTube", "YouTube を検索中"),
        ))
    } else if status == YtSearchStatus::Failed {
        let retry = app.store.t("Retry", "再試行");
        column.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(space::M))
                .child(note(
                    app.store.t(
                        "Couldn't load search results.",
                        "検索結果を読み込めませんでした。",
                    ),
                    &palette,
                ))
                .child(
                    pressable(
                        page_button(
                            "youtube-search-retry",
                            IconName::RefreshCw,
                            retry,
                            false,
                            &palette,
                            glass_mode(app),
                        ),
                        retry,
                        &palette,
                    )
                    .on_click(cx.listener(move |app, _, window, cx| {
                        let query = app.store.cinema_search_query.clone();
                        submit_search(app, query, window, cx)
                    })),
                ),
        )
    } else if !found {
        column.child(note(
            if is_ja {
                format!("「{query}」に一致する動画は見つかりませんでした。")
            } else {
                format!("No videos found for “{query}”.")
            },
            &palette,
        ))
    } else {
        column.child(grid(
            app,
            ui,
            app.store.yt_search_results.iter(),
            0,
            false,
            list.cards,
            cx,
        ))
    })
}

impl CinemaState {
    fn holding(&self) -> bool {
        self.pointer.is_holding() || self.space.is_holding()
    }

    /// Something keeps the fullscreen controls up: an open menu, a drag of the timeline, or the
    /// button or the Space key held down. A drag of the speed slider has its menu open.
    fn busy(&self, scrub_dragging: bool) -> bool {
        self.menu.is_some() || scrub_dragging || self.pointer.is_down() || self.space.is_down()
    }

    fn dragging_speed(&self) -> bool {
        self.menu == Some(Menu::Settings(SettingsPage::Speed { dragging: true }))
    }

    /// Starts or ends a drag of the speed slider. True when that changed anything, which it
    /// cannot while the speed page is not the open menu.
    fn drag_speed(&mut self, dragging: bool) -> bool {
        match &mut self.menu {
            Some(Menu::Settings(SettingsPage::Speed { dragging: current }))
                if *current != dragging =>
            {
                *current = dragging;
                true
            }
            _ => false,
        }
    }

    /// Takes back the play or pause a click armed, with the bezel that announced it. A menu, an
    /// overlay or another video came up before its 200 ms were over. True when a bezel went.
    fn take_back_click(&mut self) -> bool {
        let bezel = self.click_bezel.take();
        self.pointer.cancel_toggle() && bezel.is_some_and(|bezel| self.feedback.expire_bezel(bezel))
    }

    /// A menu or the drawer of related videos lies over the video. A click that was made on
    /// the video before it came up no longer plays or pauses, and the next press puts it
    /// away.
    fn covers_video(&self) -> bool {
        self.menu.is_some() || self.drawer_open
    }

    /// Pulls the related videos up over the fullscreen video.
    fn open_drawer(&mut self) {
        self.drawer_open = true;
        self.take_back_click();
    }

    /// Puts away what lies over the video. True when something did.
    fn uncover_video(&mut self) -> bool {
        let menu = self.menu.take().is_some();
        std::mem::take(&mut self.drawer_open) || menu
    }

    /// Another video, or none. Nothing armed, open or counted for the old one carries over.
    fn change_video(&mut self, id: Option<String>) {
        self.take_back_click();
        self.pointer.forget();
        self.feedback.clear_seek();
        self.menu = None;
        self.drawer_open = false;
        // What comes after another video is another list, read from its top.
        self.pane_scroll.set_offset(gpui::point(px(0.0), px(0.0)));
        self.hud = Hud::default();
        self.reveal_pointer();
        // Leaving the page clears the bezel too. Another video keeps it, because the bezel of
        // the key that asked for that video is still due.
        if id.is_none() {
            self.feedback.clear();
            self.stats_open = false;
            self.mini_pending = false;
        }
        self.video_id = id;
    }

    /// Brings the fullscreen controls and the pointer back. True when the controls were hidden.
    fn wake(&mut self) -> bool {
        let woke = self.hud.wake();
        if woke {
            self.reveal_pointer();
        }
        woke
    }

    /// `with_pointer` is false when the pointer is over another window, whose cursor is not
    /// ours to hide.
    fn hide_controls(&mut self, with_pointer: bool) {
        self.hud.hidden = true;
        self.hud.hovered = false;
        if with_pointer && !std::mem::replace(&mut self.pointer_hidden, true) {
            show_pointer(false);
        }
    }

    fn reveal_pointer(&mut self) {
        if std::mem::take(&mut self.pointer_hidden) {
            show_pointer(true);
        }
    }

    fn cancel_countdown(&mut self) {
        self.up_next = self.up_next.cancel();
        self.countdown_task = None;
    }

    fn remember(&mut self, video: &VideoItem) {
        if self
            .watch_history
            .last()
            .is_some_and(|previous| previous.id == video.id)
        {
            return;
        }
        if self.watch_history.len() == 30 {
            self.watch_history.remove(0);
        }
        self.watch_history.push(video.clone());
    }
}

fn watch_video(app: &UltraFastApp) -> Option<&VideoItem> {
    let current = app.store.playback.current_video.as_ref()?;
    Some(
        app.store
            .yt_watch
            .as_ref()
            .filter(|d| d.video.id == current.id)
            .map_or(current, |d| &d.video),
    )
}

fn next_video<'a>(app: &'a UltraFastApp, cx: &gpui::App) -> Option<&'a VideoItem> {
    let details = app.store.yt_watch.as_ref()?;
    if Some(details.video.id.as_str()) != current_id(app) {
        return None;
    }
    let history = &app.cinema.read(cx).watch_history;
    autoplay::pick_next(&details.related, &details.video.id, |id| {
        history.iter().any(|watched| watched.id == id)
    })
}

fn navigate_video(
    app: &mut UltraFastApp,
    forward: bool,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    let video = if forward {
        next_video(app, cx).cloned()
    } else {
        app.cinema.update(cx, |ui, _| ui.watch_history.pop())
    };
    if let Some(video) = video {
        start_video(app, video, None, forward, window, cx);
        let icon = if forward {
            BezelIcon::Next
        } else {
            BezelIcon::Previous
        };
        show_bezel(app, Some(icon), None, cx);
    }
}

fn reached_eof(playback: &rytm_core::PlaybackSnapshot) -> bool {
    playback.status == PlaybackStatus::Stopped
        && playback.duration_ms != 0
        && playback.position_ms >= playback.duration_ms
}

fn end_context(app: &UltraFastApp, sleep_at_end: bool, cx: &gpui::App) -> EndContext {
    let playback = &app.store.playback;
    EndContext {
        autoplay: app.store.cinema_prefs.autoplay,
        looping: playback.ab_loop.is_some(),
        sleep_at_end,
        // Only a queue track hands over to the queue. A video never does, whatever the queue
        // still holds.
        queue_continues: playback.current_track.is_some() && playback.next_queue_index.is_some(),
        has_next: next_video(app, cx).is_some(),
        fullscreen: app.store.fullscreen,
    }
}

/// Follows the player to the end of the video and starts or drops the "Up next" countdown.
/// It runs on every player event as well as on every frame of the watch page, so a video that
/// ends while the window is hidden or minimized still moves on.
pub(crate) fn sync_autoplay(
    app: &mut UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    let watching = app.store.axis == AppAxis::YouTube && app.store.yt_view == YtView::Cinema;
    if watching {
        load_related_off_screen(app, window, cx);
    }
    let id = current_id(app).filter(|_| watching);
    let at_end = id.is_some() && reached_eof(&app.store.playback);
    let timer = SleepTimer::of(&app.store.sleep_timer);
    let ui = app.cinema.read(cx);
    let same_video = ui.ended_video.as_deref() == id;
    let (latch, before) = if same_video {
        (ui.sleep_latch, ui.up_next)
    } else {
        Default::default()
    };
    let latch = latch.observe(timer, at_end);
    let after = before.observe(at_end, end_context(app, latch.holds(), cx));
    if same_video && after == ui.up_next && latch == ui.sleep_latch {
        return;
    }
    let id = id.map(str::to_owned);
    app.cinema.update(cx, |ui, _| {
        ui.ended_video = id;
        ui.sleep_latch = latch;
        ui.up_next = after;
        if !after.is_counting() {
            ui.countdown_task = None;
        }
    });
    if after.is_counting() && !before.is_counting() {
        start_countdown(app, window, cx);
    }
}

/// The details of the video in the player arrived. A video that ended before they did has
/// been waiting for its next video, and a stopped player sends no further event to notice
/// them by.
fn details_arrived(
    app: &mut UltraFastApp,
    details: VideoDetails,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    app.store.yt_watch = Some(details);
    sync_autoplay(app, window, cx);
}

/// The watch page loads a video's details when it draws, and the next video is picked from
/// them. While the window is hidden or shows the mini player, the page does not draw, so the
/// details are fetched here. Without them autoplay would stop after the first video that
/// started out of sight.
fn load_related_off_screen(
    app: &mut UltraFastApp,
    window: &Window,
    cx: &mut Context<UltraFastApp>,
) {
    let Some(id) = current_id(app) else { return };
    let loaded = app
        .store
        .yt_watch
        .as_ref()
        .is_some_and(|details| details.video.id == id);
    if loaded
        || (in_cinema(app) && app.is_effectively_visible())
        || app.cinema.read(cx).related_requested == Some(app.store.yt_watch_generation)
    {
        return;
    }
    let id = id.to_owned();
    app.cinema.update(cx, |ui, _| {
        ui.related_requested = Some(app.store.yt_watch_generation)
    });
    watch_result_in(
        app,
        &id,
        window,
        |backend, id| async move { backend.youtube_video(id).await },
        |app, result, window, cx| {
            if let Ok(details) = result {
                details_arrived(app, details, window, cx);
            }
        },
        cx,
    );
}

fn start_countdown(app: &UltraFastApp, window: &Window, cx: &mut Context<UltraFastApp>) {
    let task = cx.spawn_in(window, async move |view, cx| {
        loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let counting = cx.update(|window, cx| {
                view.update(cx, |app, cx| {
                    // The player comes first, because a replay or a new video ends the count.
                    sync_autoplay(app, window, cx);
                    let (state, play) = app.cinema.read(cx).up_next.tick();
                    app.cinema.update(cx, |ui, _| ui.up_next = state);
                    if play {
                        navigate_video(app, true, window, cx);
                    }
                    cx.notify();
                    state.is_counting()
                })
            });
            if !matches!(counting, Ok(Ok(true))) {
                break;
            }
        }
    });
    app.cinema
        .update(cx, |ui, _| ui.countdown_task = Some(task));
}

pub(super) fn play_video(
    app: &mut UltraFastApp,
    video: VideoItem,
    progress: Option<u64>,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    start_video(app, video, progress, true, window, cx);
}

fn start_video(
    app: &mut UltraFastApp,
    video: VideoItem,
    progress: Option<u64>,
    remember: bool,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    if remember && let Some(previous) = watch_video(app).filter(|v| v.id != video.id) {
        app.cinema.update(cx, |ui, _| ui.remember(previous));
    }
    if current_id(app) == Some(video.id.as_str())
        && resume::live_kind(&app.store.playback.status).is_some()
    {
        end_gestures(app, cx);
        app.dispatch(ControlAction::YouTube(YtView::Cinema), window, cx);
        if app.store.playback.status == PlaybackStatus::Paused {
            watch_result(
                app,
                &video.id,
                |backend, _| async move { backend.resume().await },
                playback_arrived,
                cx,
            );
        }
        return;
    }
    end_gestures_leaving(app, cx);
    app.cinema.update(cx, |ui, _| ui.feedback.clear_seek());
    let requested_id = video.id.clone();
    app.store.axis = AppAxis::YouTube;
    app.store.yt_view = YtView::Cinema;
    crate::navigation::follow(&mut app.store);
    app.store.begin_watch_visit();
    app.store.playback.axis = AppAxis::YouTube;
    app.store.playback.current_track = None;
    app.store.playback.current_video = Some(video.clone());
    app.store.playback.status = PlaybackStatus::Loading;
    app.store.playback.position_ms = progress.unwrap_or(0);
    app.store.reset_clock(progress.unwrap_or(0));
    app.store.playback.duration_ms = video.duration_ms;
    cx.notify();
    watch_result(
        app,
        &requested_id,
        move |backend, _| {
            let request = PlayRequest {
                axis: Some(AppAxis::YouTube),
                video: Some(video),
                position_ms: progress,
                ..Default::default()
            };
            async move { backend.play(request).await }
        },
        playback_arrived,
        cx,
    );
    app.window_focus.focus(window, cx);
}

fn toggle_watch_later(
    app: &UltraFastApp,
    id: String,
    item: Option<VideoItem>,
    cx: &mut Context<UltraFastApp>,
) {
    auth_list_request(
        app,
        move |backend| async move {
            if let Some(item) = item {
                backend.youtube_add_watch_later(item).await?;
            } else {
                backend.youtube_remove_watch_later(id).await?;
            }
            backend.youtube_watch_later().await
        },
        |app, result, _| match result {
            Ok(items) => app.store.yt_watch_later = items,
            Err(error) => app.store.toast("error", error.to_string()),
        },
        cx,
    );
}

fn toggle_subscription(
    app: &UltraFastApp,
    id: String,
    name: Option<String>,
    avatar: Option<String>,
    cx: &mut Context<UltraFastApp>,
) {
    auth_list_request(
        app,
        move |backend| async move {
            if let Some(name) = name {
                backend.youtube_subscribe(id, name, avatar).await?;
            } else {
                backend.youtube_unsubscribe(id).await?;
            }
            tokio::try_join!(backend.youtube_subscriptions(), backend.youtube_feed())
        },
        |app, result, _| match result {
            Ok((channels, videos)) => {
                app.store.yt_subs = channels;
                app.store.yt_feed = videos;
            }
            Err(error) => app.store.toast("error", error.to_string()),
        },
        cx,
    );
}

fn playback_arrived(
    app: &mut UltraFastApp,
    result: BackendResult<rytm_core::PlaybackSnapshot>,
    _: &mut Context<UltraFastApp>,
) {
    match result {
        Ok(snapshot) => app.store.set_playback(snapshot),
        Err(error) => app.store.toast("error", error.to_string()),
    }
}

fn visit_result<T>(
    store: &AppStore,
    generation: u64,
    id: &str,
    result: BackendResult<T>,
) -> Option<BackendResult<T>> {
    (generation == store.yt_watch_generation
        && store
            .playback
            .current_video
            .as_ref()
            .is_some_and(|video| video.id == id))
    .then_some(result)
}

fn current_id(app: &UltraFastApp) -> Option<&str> {
    app.store
        .playback
        .current_video
        .as_ref()
        .map(|video| video.id.as_str())
}

fn watch_result<T: Send + 'static, F, Fut>(
    app: &UltraFastApp,
    id: &str,
    operation: F,
    complete: impl FnOnce(&mut UltraFastApp, BackendResult<T>, &mut Context<UltraFastApp>) + 'static,
    cx: &mut Context<UltraFastApp>,
) where
    F: FnOnce(Arc<dyn RytmBackend>, String) -> Fut + Send + 'static,
    Fut: Future<Output = BackendResult<T>> + Send + 'static,
{
    let generation = app.store.yt_watch_generation;
    let requested = id.to_owned();
    let id = requested.clone();
    app.run_backend(
        move |backend| async move { Ok(operation(backend, id).await) },
        move |app, result, cx| {
            if let Some(result) = visit_result(&app.store, generation, &requested, result) {
                complete(app, result, cx);
            }
        },
        cx,
    );
}

/// `watch_result` for an answer that has to act on the window.
fn watch_result_in<T: Send + 'static, F, Fut>(
    app: &UltraFastApp,
    id: &str,
    window: &Window,
    operation: F,
    complete: impl FnOnce(&mut UltraFastApp, BackendResult<T>, &mut Window, &mut Context<UltraFastApp>)
    + 'static,
    cx: &mut Context<UltraFastApp>,
) where
    F: FnOnce(Arc<dyn RytmBackend>, String) -> Fut + Send + 'static,
    Fut: Future<Output = BackendResult<T>> + Send + 'static,
{
    let generation = app.store.yt_watch_generation;
    let requested = id.to_owned();
    let id = requested.clone();
    let job = app
        .store
        .spawn_backend(move |backend| operation(backend, id));
    cx.spawn_in(window, async move |view, cx| {
        let Ok(result) = job.await else { return };
        let _ = cx.update(|window, cx| {
            view.update(cx, |app, cx| {
                if let Some(result) = visit_result(&app.store, generation, &requested, result) {
                    complete(app, result, window, cx);
                    cx.notify();
                }
            })
        });
    })
    .detach();
}

fn load_watch(
    app: &mut UltraFastApp,
    ui: &Entity<CinemaState>,
    id: &str,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    app.video_engine.stop(Some(window));
    app.video_engine.set_caption_vtt(None);
    app.store.last_watch_video_id = Some(id.into());
    app.store.yt_watch = None;
    app.store.yt_streams = None;
    app.store.yt_comments.clear();
    app.store.sponsor_segments.clear();
    app.store.cinema_caption_generation = app.store.cinema_caption_generation.wrapping_add(1);
    app.store.cinema_caption_lang = None;
    app.store.cinema_caption_vtt = None;
    app.store.scrub_dragging = false;
    app.store.scrub_hover_ratio = None;
    ui.update(cx, |ui, _| {
        ui.engine_key = None;
        ui.engine_error = None;
        ui.streams_error = None;
        ui.audio_anchor = None;
        ui.pending_seek = false;
        ui.seek_override = None;
        ui.sponsor_retry_after = None;
        ui.menu = None;
        ui.details = Answer::Awaited;
        ui.comments = Answer::Awaited;
    });

    watch_result_in(
        app,
        id,
        window,
        |backend, id| async move { backend.youtube_video(id).await },
        |app, result, window, cx| match result {
            Ok(details) => details_arrived(app, details, window, cx),
            Err(error) => {
                app.cinema.update(cx, |ui, _| ui.details = Answer::Failed);
                app.store.toast("error", error.to_string());
            }
        },
        cx,
    );
    load_streams(app, ui, id, cx);
    watch_result(
        app,
        id,
        |backend, id| async move { backend.youtube_comments(id, 30).await },
        |app, result, cx| {
            let answer = if result.is_ok() {
                Answer::Here
            } else {
                Answer::Failed
            };
            app.cinema.update(cx, |ui, _| ui.comments = answer);
            app.store.yt_comments = result.unwrap_or_default();
        },
        cx,
    );
    watch_result(
        app,
        id,
        |backend, id| async move { backend.sponsorblock(id, Some(AppAxis::YouTube)).await },
        |app, result, _| app.store.sponsor_segments = result.unwrap_or_default(),
        cx,
    );
}

fn finish_streams(
    store: &mut AppStore,
    ui: &mut CinemaState,
    result: BackendResult<rytm_core::VideoStreamCatalog>,
) {
    store.yt_watch_loading = false;
    match result {
        Ok(streams) => {
            store.yt_streams = Some(streams);
            ui.streams_error = None;
        }
        Err(error) => {
            ui.streams_error = Some(match error {
                BackendError::Upstream(message) => message,
                other => other.to_string(),
            });
        }
    }
}

fn load_streams(
    app: &mut UltraFastApp,
    ui: &Entity<CinemaState>,
    id: &str,
    cx: &mut Context<UltraFastApp>,
) {
    app.store.yt_watch_loading = true;
    let state = ui.clone();
    watch_result(
        app,
        id,
        |backend, id| async move { backend.youtube_streams(id).await },
        move |app, result, cx| {
            state.update(cx, |ui, _| finish_streams(&mut app.store, ui, result));
        },
        cx,
    );
}

fn ensure_stopped(
    app: &mut UltraFastApp,
    ui: &Entity<CinemaState>,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    if ui.read(cx).engine_key.is_some() {
        app.video_engine.stop(Some(window));
        ui.update(cx, |ui, _| ui.engine_key = None);
    }
}

fn in_cinema(app: &UltraFastApp) -> bool {
    app.visible
        && !app.store.mini_mode
        && app.store.axis == AppAxis::YouTube
        && app.store.yt_view == YtView::Cinema
}

/// The fullscreen controls step aside once the video has started, paused or not. Before the
/// first play and after the end they stay.
fn hud_may_hide(app: &UltraFastApp) -> bool {
    matches!(
        app.store.playback.status,
        PlaybackStatus::Playing | PlaybackStatus::Paused
    )
}

fn start_watcher(
    app: &UltraFastApp,
    ui: &Entity<CinemaState>,
    window: &Window,
    cx: &mut Context<UltraFastApp>,
) {
    if !app.visible || ui.read(cx).watcher {
        return;
    }
    ui.update(cx, |ui, _| ui.watcher = true);
    let state = ui.downgrade();
    cx.spawn_in(window, async move |view, cx| {
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(70))
                .await;
            let keep_going = cx.update(|window, cx| {
                view.update(cx, |app, cx| {
                    // The release of a drag never arrives once the window or the page is gone.
                    let away = !in_cinema(app) || !window.is_window_active();
                    if away && app.store.scrub_dragging {
                        app.store.scrub_dragging = false;
                        app.store.scrub_hover_ratio = None;
                        cx.notify();
                    }
                    if away && app.cinema.update(cx, |ui, _| ui.drag_speed(false)) {
                        cx.notify();
                    }
                    let ui = app.cinema.read(cx);
                    if away && (ui.pointer.is_down() || ui.space.is_down()) {
                        end_gestures(app, cx);
                    }
                    let ui = app.cinema.read(cx);
                    let busy = ui.busy(app.store.scrub_dragging);
                    if window.is_fullscreen()
                        && !ui.hud.hidden
                        && ui.hud.idle(Instant::now(), hud_may_hide(app), busy)
                    {
                        let hovered = window.is_window_hovered();
                        app.cinema.update(cx, |ui, _| ui.hide_controls(hovered));
                        cx.notify();
                    }
                    if !in_cinema(app) || crate::app::is_window_minimized(window) {
                        app.video_engine.stop(Some(window));
                        if let Some(state) = state.upgrade() {
                            state.update(cx, |ui, _| {
                                ui.engine_key = None;
                                ui.watcher = false;
                            });
                        }
                        return false;
                    }
                    if app.video_engine.needs_frame_poll()
                        && (app.store.playback.status != PlaybackStatus::Playing
                            || app.video_engine.status().is_some())
                    {
                        cx.notify();
                    }
                    true
                })
            });
            if !matches!(keep_going, Ok(Ok(true))) {
                break;
            }
        }
    })
    .detach();
}

fn clock_position(
    app: &UltraFastApp,
    ui: &Entity<CinemaState>,
    cx: &mut Context<UltraFastApp>,
) -> u64 {
    let fallback = app.store.playback_position_ms();
    let playing = app.store.playback.status == PlaybackStatus::Playing;
    let duration = app.store.playback.duration_ms;
    let bound = |position: u64| {
        if duration == 0 {
            position
        } else {
            position.min(duration)
        }
    };
    let rate = app.store.playback.playback_rate;
    let sync = app
        .store
        .video_sync
        .as_ref()
        .filter(|frame| Some(frame.media_id.as_str()) == current_id(app));
    let now = Instant::now();
    let clock = ui.read(cx);
    if let Some((position, epoch, when)) = clock.seek_override {
        if now.duration_since(when) < Duration::from_secs(1)
            && sync.is_none_or(|frame| frame.sync_epoch == epoch)
        {
            return bound(position.saturating_add(if playing {
                elapsed_ms(when, rate)
            } else {
                0
            }));
        }
        ui.update(cx, |ui, _| ui.seek_override = None);
    }
    let Some(frame) = sync.filter(|frame| playing && frame.running) else {
        return fallback;
    };
    let when = match ui.read(cx).audio_anchor {
        Some((epoch, seq, when)) if epoch == frame.sync_epoch && seq == frame.seq => when,
        _ => {
            ui.update(cx, |ui, _| {
                ui.audio_anchor = Some((frame.sync_epoch, frame.seq, now))
            });
            now
        }
    };
    if when.elapsed() > Duration::from_secs(1) {
        return fallback;
    }
    bound(
        frame
            .media_pts_ms
            .saturating_add(elapsed_ms(when, frame.rate)),
    )
}

fn elapsed_ms(since: Instant, rate: f32) -> u64 {
    (since.elapsed().as_secs_f64() * 1000.0 * f64::from(rate)) as u64
}

/// Asks the player to seek. False when the request was dropped because an earlier seek has
/// not come back yet.
fn seek(
    app: &mut UltraFastApp,
    ui: &Entity<CinemaState>,
    position: u64,
    sponsor: bool,
    cx: &mut Context<UltraFastApp>,
) -> bool {
    let Some(id) = current_id(app).map(str::to_owned) else {
        return false;
    };
    if ui.read(cx).pending_seek {
        return false;
    }
    let epoch = app
        .store
        .video_sync
        .as_ref()
        .map_or(0, |frame| frame.sync_epoch);
    ui.update(cx, |ui, _| {
        ui.pending_seek = true;
        if sponsor {
            ui.sponsor_retry_after = Some(Instant::now() + Duration::from_secs(2));
        }
    });
    let state = ui.clone();
    watch_result(
        app,
        &id,
        move |backend, _| async move { backend.seek(position).await },
        move |app, result, cx| {
            state.update(cx, |ui, _| ui.pending_seek = false);
            match result {
                Ok(snapshot) => {
                    let position = snapshot.position_ms;
                    app.store.set_playback(snapshot);
                    state.update(cx, |ui, _| {
                        ui.seek_override = Some((position, epoch, Instant::now()));
                    });
                    let _ = app.video_engine.seek(position);
                    if sponsor {
                        app.store.toast("info", app.store.tr(Text::SponsorSkipped));
                    }
                }
                Err(error) => app.store.toast("error", error.to_string()),
            }
        },
        cx,
    );
    true
}

fn load_engine(
    app: &mut UltraFastApp,
    ui: &Entity<CinemaState>,
    id: &str,
    position: u64,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    if app.store.cinema_audio_only
        || app.store.playback.video_mode == Some(CinemaVideoMode::MuxedBrowser)
        || matches!(app.store.playback.status, PlaybackStatus::Error(_))
    {
        ensure_stopped(app, ui, window, cx);
        return;
    }
    let Some(streams) = app
        .store
        .yt_streams
        .as_ref()
        .filter(|streams| streams.video_id == id)
    else {
        return;
    };
    let quality = &app.store.cinema_quality;
    let itag = select_video_format_for_quality(&streams.formats, quality).map(|format| format.itag);
    let proxy_available = itag.is_some_and(|itag| {
        stream_endpoint(&app.store.local_base_url, id, &app.store.api_token, itag).is_some()
    });
    let key = EngineLoadKey {
        video_id: id.to_owned(),
        quality: quality.clone(),
        itag,
        proxy_available,
        decoder: app.video_engine.backend_kind(),
    };
    let state = ui.read(cx);
    if !key.needs_load(
        state.engine_key.as_ref(),
        app.video_engine.is_loaded(),
        state.engine_error.is_some(),
    ) {
        return;
    }
    ui.update(cx, |ui, _| {
        ui.engine_key = Some(key);
        ui.engine_error = None;
    });
    app.video_engine.stop(Some(window));
    if itag.is_some() && !proxy_available {
        ui.update(cx, |ui, _| {
            ui.engine_error = Some(
                app.store
                    .t(
                        "Guarded video stream proxy is unavailable.",
                        "保護された動画ストリームプロキシが利用できません。",
                    )
                    .to_owned(),
            );
        });
        return;
    }
    let result = app.video_engine.load_preferred(
        streams,
        &app.store.local_base_url,
        &app.store.api_token,
        position,
        quality,
        None,
    );
    ui.update(cx, |ui, _| {
        ui.engine_error = result.err().map(|error| error.to_string())
    });
}

fn watch(
    app: &mut UltraFastApp,
    ui: &Entity<CinemaState>,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> impl IntoElement + use<> {
    let Some(id) = current_id(app).map(str::to_owned) else {
        ensure_stopped(app, ui, window, cx);
        return div()
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .child(app.store.tr(Text::NothingPlaying));
    };
    let keep_ended_video = reached_eof(&app.store.playback)
        && app
            .store
            .yt_watch
            .as_ref()
            .is_some_and(|details| details.video.id == id);
    if !keep_ended_video && app.store.last_watch_video_id.as_deref() != Some(id.as_str()) {
        load_watch(app, ui, &id, window, cx);
    }
    start_watcher(app, ui, window, cx);
    sync_autoplay(app, window, cx);
    let fullscreen = window.is_fullscreen();
    let position = clock_position(app, ui, cx);
    let playing = app.store.playback.status == PlaybackStatus::Playing;
    if !app.visible || crate::app::is_window_minimized(window) {
        ensure_stopped(app, ui, window, cx);
    } else if in_cinema(app) {
        load_engine(app, ui, &id, position, window, cx);
        app.video_engine
            .sync_clock(position, playing, app.store.playback.playback_rate, window);
        let label = app.video_engine.label();
        if app.store.video_engine_label != label {
            app.store.video_engine_label = label.into();
        }
        let sponsor_ready = !app.store.scrub_dragging
            && !ui.read(cx).pending_seek
            && ui
                .read(cx)
                .sponsor_retry_after
                .is_none_or(|until| Instant::now() >= until);
        if playing
            && sponsor_ready
            && let Some(target) = next_sponsor_skip_target(
                position,
                &app.store.sponsor_segments,
                &app.store.config.sponsorblock_video_categories,
            )
        {
            let duration = app.store.playback.duration_ms.max(
                app.store
                    .playback
                    .current_video
                    .as_ref()
                    .map_or(0, |video| video.duration_ms),
            );
            let target = if duration > 0 {
                target.min(duration)
            } else {
                target
            };
            if target > position {
                seek(app, ui, target, true, cx);
            }
        }
    }

    let video = app
        .store
        .playback
        .current_video
        .as_ref()
        .expect("active video");
    let details = app
        .store
        .yt_watch
        .as_ref()
        .filter(|details| details.video.id == id);
    let display_video = details.map_or(video, |details| &details.video);
    let layout = WatchLayout::of(fullscreen, app.store.cinema_theater);
    let native = native_video(app);
    let state = ui.read(cx);
    let holding = state.holding();
    let busy = state.busy(app.store.scrub_dragging);
    let inside = window.is_window_hovered();
    let left_window = state.hud.pointer_inside && !inside;
    if !fullscreen {
        if state.hud.last_activity.is_some() || state.pointer_hidden || state.drawer_open {
            ui.update(cx, |ui, _| {
                ui.hud = Hud::default();
                ui.reveal_pointer();
                ui.drawer_open = false;
            });
        }
    } else if state.hud.last_activity.is_none() || !hud_may_hide(app) || busy {
        ui.update(cx, |ui, _| {
            ui.wake();
            ui.hud.pointer_inside = inside;
        });
    } else if state.hud.pointer_inside != inside {
        ui.update(cx, |ui, _| {
            ui.hud.pointer_inside = inside;
            // The pointer left the window, so the controls go at once.
            if left_window {
                ui.hide_controls(false);
            }
        });
    }
    // The 2x pill takes the place of the floating controls. The libmpv player shows it in
    // the control row, which therefore stays.
    let hidden = fullscreen && (ui.read(cx).hud.hidden || (holding && !native));
    if hidden && ui.read(cx).hud.hovered {
        ui.update(cx, |ui, _| ui.hud.hovered = false);
    }
    // Talk translation has a pane of its own. The page shares what that pane leaves.
    let room = app.content_width(window)
        - if app.store.talk_translate_open {
            super::talk_translate::WIDTH
        } else {
            0.0
        };
    let apart = PageFrame::new(room).section;
    let theater = TheaterPlan::new(room);
    let page_height = ui.read(cx).page_height.clone();
    let height = page_height
        .get()
        .unwrap_or(f32::from(window.viewport_size().height) - TITLE_BAR_GUESS);
    let details_min = layout.details_min_height();
    let plan = (layout == WatchLayout::Default).then(|| {
        let captions = caption_band_height(app).map_or(0.0, |(lowest, _)| lowest);
        WatchPlan::new(
            room,
            height,
            CONTROLS_HEIGHT + captions + details_min.unwrap_or(0.0),
        )
    });
    let glass = glass_mode(app);
    // How far the controls stand in from the sides of their bar.
    let inset = match layout {
        WatchLayout::Fullscreen => 24.0,
        WatchLayout::Theater => theater.margin,
        WatchLayout::Default if glass.is_some() => space::M,
        WatchLayout::Default => 0.0,
    };
    // The video, and under it what belongs to it. Only the last part scrolls: the video and its
    // controls stay where they are.
    let mut column = div()
        .flex()
        .flex_col()
        .min_h_0()
        .when(fullscreen, |column| column.bg(rgb(STAGE_BACKGROUND)))
        .when(native && fullscreen, |column| {
            let bar = top_bar(display_video, cx).when(hidden, |bar| bar.invisible());
            column.child(reserved_row(bar, cx))
        })
        .child(stage(app, ui, display_video, position, layout, cx))
        .children(caption_band(app, position))
        .when(native && ui.read(cx).stats_open, |column| {
            column.child(stats(app, position, cx))
        })
        .when(native, |column| {
            column.children(end_card(app, ui, cx).map(|card| {
                div()
                    .flex()
                    .flex_shrink_0()
                    .justify_center()
                    .py_2()
                    .bg(rgb(STAGE_BACKGROUND))
                    .child(card)
            }))
        });
    if !fullscreen {
        column = column.child(controls(
            app,
            ui,
            display_video,
            position,
            layout,
            inset,
            cx,
        ));
    } else if native {
        let bar = controls(app, ui, display_video, position, layout, inset, cx)
            .when(hidden, |bar| bar.invisible());
        column = column.child(reserved_row(bar, cx));
    }

    if let Some(min_height) = details_min {
        // A page without a pane beside the video shows the comments and the related videos
        // under the description.
        let related = match plan {
            Some(plan) => plan.pane.is_none().then(|| plan.cards(room)),
            None => Some(theater.cards),
        };
        // In its frame the video already stands on the line of the page, and what is under the
        // pointer reaches beyond that line. Without the frame the text needs its margins.
        let (reach, margin) = if plan.is_some() {
            (OUTSET, OUTSET)
        } else {
            (0.0, theater.margin)
        };
        column = column.child(
            div()
                .id("youtube-video-details")
                .flex_1()
                .min_h(px(min_height))
                .overflow_y_scroll()
                .mx(px(-reach))
                .px(px(margin))
                .pt(px(space::L))
                .pb(px(space::XXL))
                .child(about_video(
                    app,
                    ui,
                    display_video,
                    details,
                    related,
                    apart,
                    cx,
                )),
        );
    }
    let body = match plan {
        Some(plan) => div()
            .flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .px(px(plan.margin))
            .pt(px(plan.top))
            .gap(px(plan.gutter))
            .child(column.flex_1().min_w_0())
            .children(
                plan.pane
                    .map(|width| side_pane(app, ui, details, width, cx)),
            ),
        None => column.flex_1().w_full(),
    }
    // The height the page really has decides how large its video can be. It is known once the
    // page has been laid out, and a page laid out for another height is drawn again.
    .relative()
    .child(
        canvas(
            move |bounds, window, _| {
                let height = f32::from(bounds.size.height);
                let known = page_height.replace(Some(height));
                if known.is_none_or(|known| (known - height).abs() > 0.5) {
                    window.request_animation_frame();
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
        .size_full(),
    );
    if app.store.talk_translate_open {
        return div()
            .flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(body.flex_1().min_w_0())
            .child(super::talk_translate::render(
                app, &id, position, window, cx,
            ));
    }
    body
}

/// A row of the libmpv fullscreen layout. Nothing can float over that player's window, so the
/// row keeps its place while its content is hidden. Otherwise the video would resize each time
/// the controls come and go. Moving over the empty row brings them back.
fn reserved_row(row: impl IntoElement, cx: &Context<UltraFastApp>) -> Div {
    div()
        .flex_shrink_0()
        .w_full()
        .on_mouse_move(cx.listener(wake_on_move))
        .child(row)
}

/// How the watch page shares the window between the video and everything else.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WatchLayout {
    Default,
    Theater,
    Fullscreen,
}

impl WatchLayout {
    fn of(fullscreen: bool, theater: bool) -> Self {
        match (fullscreen, theater) {
            (true, _) => Self::Fullscreen,
            (false, true) => Self::Theater,
            (false, false) => Self::Default,
        }
    }

    /// Room kept under the controls so the title stays in view. Fullscreen has no details.
    fn details_min_height(self) -> Option<f32> {
        match self {
            Self::Default => Some(ABOUT_IN_VIEW),
            Self::Theater => Some(72.0),
            Self::Fullscreen => None,
        }
    }
}

/// How large the controls are drawn. In fullscreen they follow YouTube's "big mode", where
/// the 36 px row of controls is 54 px and everything in it grows by the same half.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ControlSize {
    Regular,
    Big,
}

impl ControlSize {
    fn of(layout: WatchLayout) -> Self {
        match layout {
            WatchLayout::Fullscreen => Self::Big,
            WatchLayout::Default | WatchLayout::Theater => Self::Regular,
        }
    }

    fn factor(self) -> f32 {
        match self {
            Self::Regular => 1.0,
            Self::Big => 1.5,
        }
    }

    /// A length of the regular controls at this size.
    fn px(self, regular: f32) -> Pixels {
        px(regular * self.factor())
    }

    /// The small text of the controls: the time, the chapter and the speed.
    fn text(self) -> gpui::Rems {
        gpui::rems(0.75 * self.factor())
    }

    fn rail(self) -> volume::RailSize {
        match self {
            Self::Regular => volume::RailSize::Regular,
            Self::Big => volume::RailSize::Big,
        }
    }
}

const STAGE_BACKGROUND: u32 = 0x080b12;
const STAGE_MIN_HEIGHT: f32 = layout::VIDEO_LOWEST;
/// The controls under the video: the timeline (18), the row of buttons (36), and what the bar
/// keeps free under them (4).
const CONTROLS_HEIGHT: f32 = 58.0;
/// The height of the window's title bar. The page of a video is laid out with it once, for its
/// first picture. From then on the page knows the height it really has.
const TITLE_BAR_GUESS: f32 = crate::components::titlebar::TITLEBAR_HEIGHT;
/// What stays in view under the controls in the usual view: the video's name and who made it,
/// whole, with the air above the name and a little under the maker. The line after them begins
/// below it, so a low window cuts between two lines and not through one.
const ABOUT_IN_VIEW: f32 = space::L + TITLE_LINE + space::M + ROW_COVER + space::XS;

/// The libmpv player is a Win32 child window that paints above GPUI, so nothing may overlap it.
fn native_video(app: &UltraFastApp) -> bool {
    !app.store.cinema_audio_only && app.video_engine.backend_kind() == VideoBackendKind::Mpv
}

fn stage(
    app: &UltraFastApp,
    ui: &Entity<CinemaState>,
    video: &VideoItem,
    position: u64,
    layout: WatchLayout,
    cx: &Context<UltraFastApp>,
) -> Div {
    let engine = &app.video_engine;
    let audio_only = app.store.cinema_audio_only;
    let native_child = native_video(app);
    let locale = app.store.locale;
    let content = div()
        .relative()
        .w_full()
        .bg(rgb(STAGE_BACKGROUND))
        .overflow_hidden();
    // The in-flow 16:9 spacer gives the stage the video's own shape at the width it is given, so
    // no bars stand beside the picture. In a window too low for that, the stage shrinks and the
    // part under it keeps the room for the video's name.
    let video_spacer = || div().w_full().aspect_ratio(16.0 / 9.0);
    let mut content = match layout {
        WatchLayout::Fullscreen => content.flex_1().min_h_0(),
        WatchLayout::Theater | WatchLayout::Default => {
            content.min_h(px(STAGE_MIN_HEIGHT)).child(video_spacer())
        }
    };
    let error = ui
        .read(cx)
        .engine_error
        .as_deref()
        .or(ui.read(cx).streams_error.as_deref());
    let playback_error = match &app.store.playback.status {
        PlaybackStatus::Error(message) if !message.trim().is_empty() => Some(message.as_str()),
        _ => None,
    };
    let video_frame = engine.current_frame();
    let has_frame = video_frame.is_some();
    let status = if audio_only {
        Some(app.store.t("Audio only", "音声のみ"))
    } else if let Some(message) = playback_error {
        Some(message)
    } else if app.store.playback.video_mode == Some(CinemaVideoMode::MuxedBrowser) {
        Some(app.store.t(
            "Native Cinema audio is unavailable for this video.",
            "この動画のネイティブ音声を開始できませんでした。",
        ))
    } else {
        error
            .or(engine.status())
            .map(|message| engine_message(locale, message))
            .or_else(|| {
                if app.store.yt_watch_loading {
                    return Some(app.store.tr(Text::Loading));
                }
                (!has_frame && !native_child).then_some(app.store.tr(Text::Loading))
            })
    };
    if !audio_only {
        if let Some(frame) = video_frame {
            content = content.children(ambient_glow(app, ui, &frame, layout, cx));
            content = content.child(
                img(frame.image)
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(ObjectFit::Contain),
            );
        } else {
            content = content.children(hero_cover_url(&video.thumbnail_url).map(|source| {
                img(source)
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(ObjectFit::Contain)
                    .opacity(0.35)
            }));
        }
    } else {
        content = content.children(hero_cover_url(&video.thumbnail_url).map(|source| {
            img(source)
                .absolute()
                .inset_0()
                .size_full()
                .object_fit(ObjectFit::Contain)
                .opacity(0.52)
        }));
    }
    let palette = current_palette(app);
    let show_viewfinder = !audio_only
        && error.is_none()
        && playback_error.is_none()
        && app.store.playback.video_mode != Some(CinemaVideoMode::MuxedBrowser)
        && !has_frame
        && status.is_some();
    if show_viewfinder {
        let status_line = if app.store.yt_watch_loading || app.store.yt_streams.is_none() {
            app.store.t("Resolving streams…", "ストリーム準備中…")
        } else {
            engine
                .status()
                .filter(|s| !s.trim().is_empty())
                .map_or_else(
                    || {
                        app.store
                            .t("Buffering video frames…", "映像フレームをバッファ中…")
                    },
                    |message| engine_message(locale, message),
                )
        };
        content = content.child(div().absolute().inset_0().child(
            loading::cinema_viewfinder_overlay(
                app.store.anim_phase,
                &palette,
                video.title.clone(),
                status_line,
            ),
        ));
    } else if let Some(status) = status {
        content = content.child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .rounded_md()
                        .px_3()
                        .py_2()
                        .text_sm()
                        .bg(rgba(0x121826e8))
                        .text_color(gpui::white())
                        .child(status.to_owned()),
                ),
        );
    }
    let view = cx.weak_entity();
    let stage_bounds = ui.read(cx).stage_bounds.clone();
    let press_serial = ui.read(cx).press_serial.clone();
    let pressed = ui.downgrade();
    let show_native = !overlay_open(app);
    content = content.child(
        canvas(
            move |mut bounds, window, cx| {
                stage_bounds.set(Some(bounds));
                let clip = window.content_mask().bounds;
                let visible = bounds.intersect(&clip);
                let clipped = if native_child {
                    visible.size.width <= Pixels::ZERO
                        || visible.size.height <= Pixels::ZERO
                        || (f32::from(bounds.size.width) - f32::from(visible.size.width)).abs()
                            > 2.0
                        || (f32::from(bounds.size.height) - f32::from(visible.size.height)).abs()
                            > 2.0
                } else {
                    visible.size.width <= Pixels::ZERO || visible.size.height <= Pixels::ZERO
                };
                if !show_native || clipped {
                    bounds.size = size(Pixels::ZERO, Pixels::ZERO);
                } else if native_child {
                    bounds = visible;
                }
                let _ = view.update(cx, |app, _| {
                    app.video_engine.set_viewport_rect(bounds, window)
                });
            },
            move |_, _, window, _| {
                // Every left press in the window is counted, also one that a menu or a button
                // over the video takes, because a double click needs both of its presses on
                // the video.
                window.on_mouse_event(move |event: &MouseDownEvent, phase, _, _| {
                    if phase == gpui::DispatchPhase::Capture && event.button == MouseButton::Left {
                        press_serial.set(press_serial.get().wrapping_add(1));
                    }
                });
                // The video itself only hears of moves over it. A press that strays off the
                // video has to be followed there too, or it would still become a hold. Every
                // other move in the window passes without touching the player.
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase != gpui::DispatchPhase::Capture
                        || event.pressed_button != Some(MouseButton::Left)
                    {
                        return;
                    }
                    let Some(ui) = pressed.upgrade() else { return };
                    if ui.read(cx).pointer.follows_pointer() {
                        let at = (f32::from(event.position.x), f32::from(event.position.y));
                        ui.update(cx, |ui, _| ui.pointer.moved(at));
                    }
                });
            },
        )
        .absolute()
        .inset_0()
        .size_full(),
    );
    content = content.child(
        div()
            .id("cinema-video-stage")
            .absolute()
            .inset_0()
            .on_mouse_down(MouseButton::Left, cx.listener(stage_press))
            .on_mouse_down(MouseButton::Right, cx.listener(stage_context))
            .on_mouse_up(MouseButton::Left, cx.listener(stage_release))
            .on_mouse_up_out(MouseButton::Left, cx.listener(stage_release_out))
            .on_mouse_move(cx.listener(wake_on_move))
            .on_scroll(cx.listener(stage_scroll)),
    );
    if native_child {
        return content;
    }
    let state = ui.read(cx);
    let holding = state.holding();
    let animate = !cx.reduce_motion();
    let fullscreen = layout == WatchLayout::Fullscreen;
    let floating = fullscreen && !state.hud.hidden && !holding;
    let reserve = controls_reserve(state.bar_height.get());
    content = content.children(engine.active_caption(position).map(|text| {
        div()
            .absolute()
            .bottom(px(if floating { reserve + 4.0 } else { 12.0 }))
            .left_3()
            .right_3()
            .flex()
            .justify_center()
            .child(caption_text(
                text,
                app.store.cinema_prefs.caption_size_percent,
            ))
    }));
    let lift = if floating { reserve } else { 0.0 };
    content = content.children(more_videos_grid(app, ui, fullscreen, lift, cx));
    if let Some(card) = end_card(app, ui, cx) {
        content = content.child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                // The floating control bar keeps its strip at the bottom.
                .when(fullscreen, |layer| layer.pb(px(reserve)))
                .child(card.occlude()),
        );
    }
    // Feedback is drawn over the end screen too, and takes no clicks from it.
    content = content
        .children(
            state
                .feedback
                .seek()
                .map(|seek| feedback::seek_layer(seek, animate)),
        )
        .children(
            state
                .feedback
                .bezel()
                .into_iter()
                .flat_map(|bezel| feedback::bezel_layers(bezel, animate)),
        )
        .when(holding, |stage| stage.child(feedback::speedmaster_layer()));
    if floating {
        let measured = state.bar_height.clone();
        content = content
            .child(top_bar(video, cx).absolute().top_0().left_0().right_0())
            .child(
                controls(app, ui, video, position, layout, 24.0, cx)
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .occlude()
                    .child(
                        canvas(
                            move |bounds, window, _| {
                                let height = f32::from(bounds.size.height);
                                let known = measured.replace(Some(height));
                                // What lies over the video was placed for the old height.
                                if known.is_none_or(|known| (known - height).abs() > 0.5) {
                                    window.request_animation_frame();
                                }
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0()
                        .size_full(),
                    ),
            );
    }
    if state.stats_open {
        content = content.child(
            stats(app, position, cx)
                .absolute()
                .left_2()
                .top(px(if floating { TOP_BAR_HEIGHT + 6.0 } else { 8.0 }))
                .max_w(relative(0.95))
                .occlude(),
        );
    }
    if let Some(menu) = state.menu {
        let (width, height) = viewport(state);
        let lift = if floating { reserve } else { 8.0 };
        let w = width.min(300.0);
        let h = (height - lift - 8.0).clamp(48.0, 420.0);
        let sheet = div()
            .id("yt-floating-menu")
            .absolute()
            .occlude()
            .w(px(w))
            .max_h(px(h))
            .overflow_y_scroll()
            .rounded_lg()
            .shadow_lg()
            .child(menu_sheet(app, ui, menu, None, cx));
        content = content.child(match menu {
            Menu::Context => {
                let (x, y) = state.context_at;
                let room = (height - CONTEXT_MENU_HEIGHT.min(h) - lift).max(0.0);
                sheet
                    .left(px(x.clamp(0.0, (width - w).max(0.0))))
                    .top(px(y.clamp(0.0, room)))
            }
            Menu::Chapters => sheet.left(px(12.0)).bottom(px(lift)),
            Menu::Settings(_) => sheet.right(px(12.0)).bottom(px(lift)),
        });
    }
    content
}

/// Height kept clear for the control bar while it floats over the video in fullscreen: the
/// timeline, the 54 px row of controls, their padding and some air.
const FLOATING_CONTROLS_HEIGHT: f32 = 104.0;
/// Air above a control bar that needs more than that.
const FLOATING_CONTROLS_AIR: f32 = 8.0;
/// Height of the title bar at the top of the fullscreen video.
const TOP_BAR_HEIGHT: f32 = 64.0;
/// Height of the right-click menu, to keep all of it on the video.
const CONTEXT_MENU_HEIGHT: f32 = 300.0;

/// Room to keep clear at the bottom of the fullscreen video. `bar` is the height the floating
/// control bar was last laid out at. In a narrow window its groups wrap onto a second row, and
/// captions, menus and the related videos have to clear that row too.
fn controls_reserve(bar: Option<f32>) -> f32 {
    bar.map_or(FLOATING_CONTROLS_HEIGHT, |bar| {
        (bar + FLOATING_CONTROLS_AIR).max(FLOATING_CONTROLS_HEIGHT)
    })
}

/// The average colour of a BGRA frame, read from a sparse grid of pixels, as `0xRRGGBB`.
fn ambient_color(bgra: &[u8], width: u32, height: u32) -> Option<u32> {
    const COLUMNS: usize = 8;
    const ROWS: usize = 6;
    let (width, height) = (width as usize, height as usize);
    if width == 0 || height == 0 || bgra.len() < width * height * 4 {
        return None;
    }
    let mut sum = [0usize; 3];
    for row in 0..ROWS {
        for column in 0..COLUMNS {
            let x = (2 * column + 1) * width / (2 * COLUMNS);
            let y = (2 * row + 1) * height / (2 * ROWS);
            let pixel = &bgra[(y * width + x) * 4..][..3];
            for (total, channel) in sum.iter_mut().zip(pixel) {
                *total += usize::from(*channel);
            }
        }
    }
    let [blue, green, red] = sum.map(|total| (total / (COLUMNS * ROWS)) as u32);
    Some((red << 16) | (green << 8) | blue)
}

/// Where a picture of `frame` pixels sits when it is fitted into a `stage`: left, top, width
/// and height.
fn contain_rect(stage: (f32, f32), frame: (u32, u32)) -> Option<(f32, f32, f32, f32)> {
    let (frame_w, frame_h) = (frame.0 as f32, frame.1 as f32);
    if stage.0 <= 0.0 || stage.1 <= 0.0 || frame_w <= 0.0 || frame_h <= 0.0 {
        return None;
    }
    let scale = (stage.0 / frame_w).min(stage.1 / frame_h);
    let (w, h) = (frame_w * scale, frame_h * scale);
    Some(((stage.0 - w) / 2.0, (stage.1 - h) / 2.0, w, h))
}

/// Ambient mode is a soft glow in the colour of the picture, behind it. The stage clips the
/// glow, so it lights the bars beside the picture and never the title or the buttons.
fn ambient_glow(
    app: &UltraFastApp,
    ui: &Entity<CinemaState>,
    frame: &VideoFrame,
    layout: WatchLayout,
    cx: &Context<UltraFastApp>,
) -> Option<Div> {
    let wanted = app.store.cinema_prefs.ambient_mode
        && layout != WatchLayout::Fullscreen
        && current_palette(app).dark
        && !cx.reduce_motion();
    if !wanted {
        return None;
    }
    let stage = ui.read(cx).stage_bounds.get()?.size;
    let color = ambient_color(frame.image.as_bytes(0)?, frame.width, frame.height)?;
    let (x, y, w, h) = contain_rect(
        (stage.width.into(), stage.height.into()),
        (frame.width, frame.height),
    )?;
    Some(
        div()
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(w))
            .h(px(h))
            .shadow(vec![cast(rgb(color), 0.6, 0.0, 96.0, 16.0)]),
    )
}

/// How low and how high the band of the native player's captions is. It always has room for two
/// lines at the chosen size, so the video above it keeps its size from one caption to the next.
/// `None` while there is no such band.
fn caption_band_height(app: &UltraFastApp) -> Option<(f32, f32)> {
    (native_video(app) && app.store.cinema_caption_lang.is_some()).then(|| {
        let percent = app.store.cinema_prefs.caption_size_percent;
        let line = caption_pixels(percent) * CAPTION_LINE_HEIGHT;
        (
            (line * 2.0 + 16.0).max(50.0),
            (line * 3.0 + 16.0).max(112.0),
        )
    })
}

/// Native-player captions sit in a band under the video, because nothing can overlap the player.
fn caption_band(app: &UltraFastApp, position: u64) -> Option<Div> {
    caption_band_height(app).map(|(lowest, highest)| {
        let percent = app.store.cinema_prefs.caption_size_percent;
        div()
            .flex_shrink_0()
            .min_h(px(lowest))
            .max_h(px(highest))
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(STAGE_BACKGROUND))
            .children(
                app.video_engine
                    .active_caption(position)
                    .map(|text| caption_text(text, percent)),
            )
    })
}

const CAPTION_LINE_HEIGHT: f32 = 1.22;

/// The height of caption text in pixels. 100% is 18 px.
fn caption_pixels(percent: u16) -> f32 {
    18.0 * f32::from(CinemaPreferences::nearest_caption_size(percent)) / 100.0
}

fn caption_text(text: String, percent: u16) -> Div {
    let size = caption_pixels(percent);
    div()
        .rounded_sm()
        .px_3()
        .py_1()
        .bg(rgba(0x05070ce8))
        .text_color(gpui::white())
        .text_size(px(size))
        .line_height(px(size * CAPTION_LINE_HEIGHT))
        .text_center()
        .whitespace_normal()
        .child(text)
}

/// Japanese text for the English status lines and engine names `video.rs` reports. Unknown text
/// passes through.
const ENGINE_MESSAGES_JA: [(&str, &str); 11] = [
    ("libmpv · Hardware video", "libmpv · ハードウェア再生"),
    ("FFmpeg · Native video", "FFmpeg · ネイティブ再生"),
    ("Native video unavailable", "動画を再生できません"),
    ("Buffering video…", "映像をバッファ中…"),
    ("Starting FFmpeg video…", "FFmpeg で映像を準備中…"),
    ("Detecting native video decoder…", "映像デコーダーを確認中…"),
    (
        "FFmpeg could not decode this stream.",
        "FFmpeg でこのストリームをデコードできませんでした。",
    ),
    (
        "libmpv could not open the video. Install FFmpeg for fallback playback.",
        "libmpv で動画を開けませんでした。代わりに再生するには FFmpeg をインストールしてください。",
    ),
    (
        "No playable video formats are available.",
        "再生できる動画形式がありません。",
    ),
    (
        "The video stream endpoint is unavailable.",
        "動画ストリームに接続できません。",
    ),
    (
        "Install libmpv or an FFmpeg build with HTTP input to enable native video playback.",
        "動画を再生するには libmpv か、HTTP 入力に対応した FFmpeg をインストールしてください。",
    ),
];

pub(super) fn engine_message(locale: crate::i18n::Locale, message: &str) -> &str {
    match locale {
        crate::i18n::Locale::En => message,
        crate::i18n::Locale::Ja => ENGINE_MESSAGES_JA
            .iter()
            .find(|(english, _)| *english == message)
            .map_or(message, |(_, japanese)| japanese),
    }
}

fn overlay_open(app: &UltraFastApp) -> bool {
    app.store.copilot_open
        || app.store.palette_open
        || app.store.settings_open
        || app.store.hardware_setup_open
        || app.store.shortcuts_open
        || app.store.queue_open
        || app.store.theme_popover_open
        || app.store.account_popover_open
        || app.store.speed_popover_open
        || app.store.sleep_popover_open
}

fn handoff(app: &UltraFastApp, cx: &mut Context<UltraFastApp>) {
    end_gestures_leaving(app, cx);
    let id = current_id(app).map(str::to_owned);
    let position = app.store.playback_position_ms();
    app.run_backend(
        move |backend| async move { backend.handoff(AppAxis::Music, id, Some(position)).await },
        |app, snapshot, _| app.store.set_playback(snapshot),
        cx,
    );
}

fn volume_icon(percent: u8, muted: bool) -> BezelIcon {
    if muted || percent == 0 {
        BezelIcon::Muted
    } else if percent < 50 {
        BezelIcon::VolumeLow
    } else {
        BezelIcon::Volume
    }
}

fn toggle_mute(app: &UltraFastApp, cx: &mut Context<UltraFastApp>) {
    let Some(id) = current_id(app) else { return };
    let mute = !app.store.playback.muted;
    // Muting reads as 0%. Unmuting reads as the level that comes back.
    let percent = if mute {
        0
    } else {
        volume::shown_for(cx, &app.store.playback).percent()
    };
    show_bezel(
        app,
        Some(volume_icon(percent, mute)),
        Some(format!("{percent}%").into()),
        cx,
    );
    watch_result(
        app,
        id,
        move |backend, _| async move { backend.set_volume(None, Some(mute), None).await },
        playback_arrived,
        cx,
    );
}

fn set_caption(app: &mut UltraFastApp, language: Option<String>, cx: &mut Context<UltraFastApp>) {
    app.store.cinema_caption_generation = app.store.cinema_caption_generation.wrapping_add(1);
    let generation = app.store.cinema_caption_generation;
    app.store.cinema_caption_lang.clone_from(&language);
    app.store.cinema_caption_vtt = None;
    app.video_engine.set_caption_vtt(None);
    cx.notify();
    let (Some(id), Some(language)) = (current_id(app), language) else {
        return;
    };
    watch_result(
        app,
        id,
        move |backend, id| async move { backend.youtube_captions(id, Some(language)).await },
        move |app, result, _| {
            if app.store.cinema_caption_generation != generation {
                return;
            }
            match result {
                Ok(vtt) => {
                    app.video_engine.set_caption_vtt(Some(&vtt));
                    app.store.cinema_caption_vtt = Some(vtt);
                }
                Err(error) => {
                    app.store.toast("error", error.to_string());
                }
            }
        },
        cx,
    );
}

fn caption_tracks(app: &UltraFastApp) -> &[rytm_core::CaptionTrack] {
    app.store
        .yt_streams
        .as_ref()
        .map(|streams| streams.captions.as_slice())
        .filter(|tracks| !tracks.is_empty())
        .or_else(|| {
            app.store
                .yt_watch
                .as_ref()
                .filter(|details| Some(details.video.id.as_str()) == current_id(app))
                .map(|details| details.captions.as_slice())
        })
        .unwrap_or_default()
}

fn caption_language<'a>(tracks: &'a [rytm_core::CaptionTrack], preferred: &str) -> Option<&'a str> {
    tracks
        .iter()
        .filter(|track| !track.lang_code.trim().is_empty())
        .min_by_key(|track| {
            let base = track.lang_code.split('-').next().unwrap_or_default();
            (!base.eq_ignore_ascii_case(preferred), track.is_asr)
        })
        .map(|track| track.lang_code.as_str())
}

fn toggle_video_loop(app: &mut UltraFastApp, cx: &mut Context<UltraFastApp>) {
    let duration = app.store.playback.duration_ms;
    let current = app.store.playback.ab_loop;
    let Some(id) = current_id(app).filter(|_| duration != 0) else {
        app.store.toast(
            "info",
            app.store.t(
                "Loop unavailable for this video",
                "この動画はリピートできません",
            ),
        );
        cx.notify();
        return;
    };
    if current.is_some_and(|range| range != (0, duration)) {
        app.store.toast(
            "info",
            app.store.t(
                "Turn off A–B repeat in Music first",
                "先に音楽プレイヤーで区間リピートを解除してください",
            ),
        );
        cx.notify();
        return;
    }
    let clear = current.is_some();
    watch_result(
        app,
        id,
        move |backend, _| async move { backend.set_ab_loop(Some(0), Some(duration), clear).await },
        move |app, result, cx| {
            let success = result.is_ok();
            playback_arrived(app, result, cx);
            if !success {
                return;
            }
            let label = if clear {
                app.store
                    .t("Video loop off", "動画のリピートを解除しました")
            } else {
                app.store.t("Video loop on", "この動画をリピートします")
            };
            app.store.toast("info", label);
        },
        cx,
    );
}

fn jump_chapter(app: &mut UltraFastApp, start: u64, title: String, cx: &mut Context<UltraFastApp>) {
    let ui = app.cinema.clone();
    ui.update(cx, |ui, _| ui.menu = None);
    let side = if start < app.store.playback_position_ms() {
        Side::Back
    } else {
        Side::Forward
    };
    // The overlay names the chapter only when the seek went out.
    if seek(app, &ui, start, false, cx) {
        show_seek(app, side, SeekLabel::Chapter(title.into()), cx);
    }
}

/// Sets the speed from the settings panel. A hold ends first, so the choice is not undone
/// when the button goes up.
fn choose_speed(app: &UltraFastApp, rate: f32, cx: &mut Context<UltraFastApp>) {
    end_gestures(app, cx);
    set_rate(app, rate, cx);
    cx.notify();
}

fn nudge_speed(app: &UltraFastApp, step: f32, up: bool, cx: &mut Context<UltraFastApp>) -> f32 {
    let restored = end_gestures(app, cx);
    let rate = keys::speed_after_step(restored, target_rate(app, cx), step, up);
    set_rate(app, rate, cx);
    cx.notify();
    rate
}

fn scale_caption(app: &mut UltraFastApp, up: bool, cx: &mut Context<UltraFastApp>) {
    let size = keys::step_caption_size(app.store.cinema_prefs.caption_size_percent, up);
    set_caption_size(app, size, cx);
    show_bezel(
        app,
        Some(BezelIcon::CaptionsOn),
        Some(format!("{size}%").into()),
        cx,
    );
}

fn set_caption_size(app: &mut UltraFastApp, percent: u16, cx: &mut Context<UltraFastApp>) {
    app.store.cinema_prefs.caption_size_percent = percent;
    app.remember_cinema(cx);
    cx.notify();
}

fn set_autoplay(app: &mut UltraFastApp, on: bool, cx: &mut Context<UltraFastApp>) {
    app.store.cinema_prefs.autoplay = on;
    app.remember_cinema(cx);
    cx.notify();
}

fn set_ambient(app: &mut UltraFastApp, on: bool, cx: &mut Context<UltraFastApp>) {
    app.store.cinema_prefs.ambient_mode = on;
    app.remember_cinema(cx);
    cx.notify();
}

/// Play or pause without a bezel, for a click on the video that showed its bezel 200 ms ago.
fn toggle_play(app: &mut UltraFastApp, cx: &mut Context<UltraFastApp>) {
    app.cinema.update(cx, |ui, _| ui.cancel_countdown());
    app.playback(PlaybackCommand::Toggle, cx);
    cx.notify();
}

fn toggle_play_with_bezel(app: &mut UltraFastApp, cx: &mut Context<UltraFastApp>) {
    let icon = if playing_or_loading(app) {
        BezelIcon::Pause
    } else {
        BezelIcon::Play
    };
    show_bezel(app, Some(icon), None, cx);
    toggle_play(app, cx);
}

fn seek_by(app: &mut UltraFastApp, side: Side, seconds: u32, cx: &mut Context<UltraFastApp>) {
    let delta = keys::seek_delta_ms(side, seconds, app.store.playback.playback_rate);
    app.playback(PlaybackCommand::SeekBy(delta), cx);
    show_seek(app, side, SeekLabel::Seconds(seconds), cx);
}

fn change_volume(app: &mut UltraFastApp, up: bool, cx: &mut Context<UltraFastApp>) {
    let shown = volume::nudge(app, if up { 5 } else { -5 }, cx);
    show_bezel(
        app,
        Some(volume_icon(shown.percent(), shown.is_muted())),
        Some(format!("{}%", shown.percent()).into()),
        cx,
    );
}

fn step_frame(app: &mut UltraFastApp, forward: bool, cx: &mut Context<UltraFastApp>) {
    if app.store.playback.status != PlaybackStatus::Paused {
        return;
    }
    let step = keys::frame_ms(app.video_engine.telemetry().source_fps);
    let at = app.store.playback_position_ms();
    let target = if forward {
        at.saturating_add(step)
    } else {
        at.saturating_sub(step)
    };
    let duration = app.store.playback.duration_ms;
    let target = if duration > 0 {
        target.min(duration)
    } else {
        target
    };
    let ui = app.cinema.clone();
    seek(app, &ui, target, false, cx);
}

fn toggle_theater(app: &mut UltraFastApp, cx: &mut Context<UltraFastApp>) {
    if !app.store.fullscreen {
        app.store.cinema_theater = !app.store.cinema_theater;
        cx.notify();
    }
}

fn toggle_mini(app: &mut UltraFastApp, window: &mut Window, cx: &mut Context<UltraFastApp>) {
    end_gestures(app, cx);
    if window.is_fullscreen() {
        app.cinema.update(cx, |ui, _| ui.mini_pending = true);
        app.window_action(WindowAction::ToggleFullscreen, window, cx);
    } else {
        app.window_action(WindowAction::ToggleMini, window, cx);
    }
}

fn toggle_captions(app: &mut UltraFastApp, cx: &mut Context<UltraFastApp>) {
    if app.store.cinema_caption_lang.is_some() {
        set_caption(app, None, cx);
        show_bezel(app, Some(BezelIcon::CaptionsOff), None, cx);
    } else if let Some(lang) = caption_language(caption_tracks(app), app.store.t("en", "ja")) {
        set_caption(app, Some(lang.to_owned()), cx);
        show_bezel(app, Some(BezelIcon::CaptionsOn), None, cx);
    } else {
        app.store.toast(
            "info",
            app.store.t("No captions available", "字幕はありません"),
        );
        cx.notify();
    }
}

/// Escape closes what is open on the player, innermost first. False when nothing was open,
/// which leaves Escape to its window-wide meaning of leaving fullscreen.
fn dismiss(app: &UltraFastApp, cx: &mut Context<UltraFastApp>) -> bool {
    let held = app.cinema.read(cx).holding();
    end_gestures(app, cx);
    app.cinema.update(cx, |ui, _| {
        if ui.menu.take().is_some() || held || std::mem::take(&mut ui.drawer_open) {
            return true;
        }
        if ui.up_next.is_counting() {
            ui.cancel_countdown();
            return true;
        }
        std::mem::take(&mut ui.stats_open)
    })
}

/// Ctrl with an arrow key jumps chapters. On macOS that chord is Option with an arrow key.
pub(crate) fn is_chapter_chord(key: &str, mods: gpui::Modifiers) -> bool {
    let chord = if cfg!(target_os = "macos") {
        mods.alt && !mods.control
    } else {
        mods.control && !mods.alt
    };
    chord && !mods.shift && !mods.platform && !mods.function && matches!(key, "left" | "right")
}

/// The watch page shows a video and nothing of the app lies over it, so the keys of the
/// player are live.
fn player_in_front(app: &UltraFastApp) -> bool {
    in_cinema(app) && current_id(app).is_some() && !overlay_open(app)
}

pub(crate) fn handle_watch_key(
    app: &mut UltraFastApp,
    event: &gpui::KeyDownEvent,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> bool {
    if !player_in_front(app) {
        return false;
    }
    let stroke = &event.keystroke;
    let mods = stroke.modifiers;
    let chapter = is_chapter_chord(&stroke.key, mods);
    if !chapter && (mods.control || mods.alt || mods.platform || mods.function) {
        return false;
    }
    let mods = KeyMods {
        shift: mods.shift,
        chapter,
    };
    let Some(key) = keys::watch_key(&stroke.key, stroke.key_char.as_deref(), mods) else {
        return false;
    };
    if event.is_held && !keys::repeats(key) {
        return true;
    }
    let handled = run_watch_key(app, key, window, cx);
    if handled {
        wake_hud(app, cx);
    }
    handled
}

fn run_watch_key(
    app: &mut UltraFastApp,
    key: WatchKey,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> bool {
    let duration = app.store.playback.duration_ms;
    let ui = app.cinema.clone();
    match key {
        WatchKey::SpaceDown => {
            let now = Instant::now();
            let (generation, interrupted) = ui.update(cx, |ui, _| ui.space.press(now, None));
            if let Some(held) = interrupted {
                end_hold(app, held, cx);
            }
            arm_hold(HoldSource::Space, generation, now, window, cx);
        }
        WatchKey::TogglePlay => toggle_play_with_bezel(app, cx),
        WatchKey::ToggleMute => toggle_mute(app, cx),
        WatchKey::Seek { side, seconds } => seek_by(app, side, seconds, cx),
        WatchKey::Volume { up } => change_volume(app, up, cx),
        WatchKey::SeekTenth(tenth) if duration > 0 => {
            seek(app, &ui, keys::tenth_ms(duration, tenth), false, cx);
        }
        WatchKey::SeekEnd if duration > 0 => {
            seek(app, &ui, duration.saturating_sub(2_000), false, cx);
        }
        WatchKey::SeekTenth(_) | WatchKey::SeekEnd => {}
        WatchKey::SeekStart => {
            seek(app, &ui, 0, false, cx);
        }
        WatchKey::FrameStep { forward } => step_frame(app, forward, cx),
        WatchKey::Speed { up } => {
            let rate = nudge_speed(app, keys::SPEED_KEY_STEP, up, cx);
            show_bezel(app, None, Some(format!("{rate}x").into()), cx);
        }
        WatchKey::Chapter { next } => {
            let at = app.store.playback_position_ms();
            let target = watch_video(app)
                .and_then(|video| adjacent_chapter(&video.chapters, at, next))
                .map(|chapter| (chapter.start_ms, chapter.title.clone()));
            if let Some((start, title)) = target {
                jump_chapter(app, start, title, cx);
            }
        }
        WatchKey::CaptionSize { up } => scale_caption(app, up, cx),
        WatchKey::Captions => toggle_captions(app, cx),
        WatchKey::Fullscreen => app.window_action(WindowAction::ToggleFullscreen, window, cx),
        WatchKey::Theater => toggle_theater(app, cx),
        WatchKey::MiniPlayer => toggle_mini(app, window, cx),
        WatchKey::NextVideo => navigate_video(app, true, window, cx),
        WatchKey::PreviousVideo => navigate_video(app, false, window, cx),
        WatchKey::Loop => toggle_video_loop(app, cx),
        WatchKey::PlayInMusic => handoff(app, cx),
        WatchKey::Dismiss => {
            let dismissed = dismiss(app, cx);
            if dismissed {
                cx.notify();
            }
            return dismissed;
        }
    }
    true
}

/// What the release of Space does once the keyboard may have gone elsewhere. A short press
/// that ends in a text field, on a button or under an overlay is not a tap on the video. A
/// hold ends wherever the key comes up.
fn space_up(released: Released, on_player: bool) -> Released {
    match released {
        Released::Click if !on_player => Released::Nothing,
        released => released,
    }
}

/// Space went up. A short press toggles play and pause here, on the way up, because a long
/// one is the 2x hold. True when the release belonged to a press the player took.
pub(crate) fn handle_watch_key_up(
    app: &mut UltraFastApp,
    event: &gpui::KeyUpEvent,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> bool {
    if event.keystroke.key != "space" {
        return false;
    }
    let released = app.cinema.update(cx, |ui, _| ui.space.release());
    if released == Released::Nothing {
        return false;
    }
    // The test the key-down passed, asked again now that the key comes up.
    let on_player = player_in_front(app) && app.shortcuts_focused(window, cx);
    match space_up(released, on_player) {
        Released::Nothing => {}
        Released::Click => {
            toggle_play_with_bezel(app, cx);
            wake_hud(app, cx);
        }
        Released::HoldEnded(held) => end_hold(app, held, cx),
    }
    true
}

/// The title across the top of the fullscreen video, at the size of YouTube's big mode.
fn top_bar(video: &VideoItem, cx: &Context<UltraFastApp>) -> Div {
    div()
        .on_mouse_move(cx.listener(wake_on_move))
        .flex_shrink_0()
        .w_full()
        .h(px(TOP_BAR_HEIGHT))
        .px(px(24.0))
        .flex()
        .items_center()
        .bg(rgba(0x06070bd9))
        .text_color(gpui::white())
        .text_size(px(27.0))
        .child(div().min_w_0().truncate().child(video.title.clone()))
}

/// How the related videos lie over the video.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MoreVideos {
    /// Over all of a video that ended with nothing to play next.
    Endscreen,
    /// Pulled up from the bottom of the fullscreen video with the wheel.
    Drawer,
}

fn more_videos(ended_for_good: bool, drawer_open: bool, fullscreen: bool) -> Option<MoreVideos> {
    if ended_for_good {
        Some(MoreVideos::Endscreen)
    } else if drawer_open && fullscreen {
        Some(MoreVideos::Drawer)
    } else {
        None
    }
}

/// The related videos as a grid of tiles. `lift` keeps it clear of the floating control bar.
fn more_videos_grid(
    app: &UltraFastApp,
    ui: &Entity<CinemaState>,
    fullscreen: bool,
    lift: f32,
    cx: &Context<UltraFastApp>,
) -> Option<gpui::Stateful<Div>> {
    let state = ui.read(cx);
    let playback = &app.store.playback;
    // A looping video stops for a moment before it starts again. That is not an end.
    let ended_for_good =
        reached_eof(playback) && playback.ab_loop.is_none() && !state.up_next.is_counting();
    let mode = more_videos(ended_for_good, state.drawer_open, fullscreen)?;
    let details = app
        .store
        .yt_watch
        .as_ref()
        .filter(|details| Some(details.video.id.as_str()) == current_id(app))?;
    let related: Vec<_> = details
        .related
        .iter()
        .filter(|video| !video.is_short && !video.id.is_empty() && video.id != details.video.id)
        .take(12)
        .collect();
    if related.is_empty() {
        return None;
    }
    let tile_w = (viewport(state).0 * 0.27).clamp(160.0, 320.0);
    let thumb_h = (tile_w * 9.0 / 16.0).round();
    let tiles = related.into_iter().enumerate().map(|(index, video)| {
        let item = video.clone();
        div()
            .id(("yt-more-video", index))
            .w(px(tile_w))
            .flex()
            .flex_col()
            .gap_1()
            .p_1()
            .rounded_md()
            .cursor_pointer()
            .hover(|tile| tile.bg(gpui::white().alpha(0.12)))
            .on_click(cx.listener(move |app, _, window, cx| {
                play_video(app, item.clone(), None, window, cx)
            }))
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(thumb_h))
                    .rounded_md()
                    .overflow_hidden()
                    .bg(gpui::black())
                    .children(
                        state
                            .thumbs
                            .get(&video.thumbnail_url)
                            .map(|source| img(source).size_full().object_fit(ObjectFit::Cover)),
                    )
                    .when(video.duration_ms > 0, |thumb| {
                        thumb.child(
                            div()
                                .absolute()
                                .bottom(px(4.0))
                                .right(px(4.0))
                                .px(px(4.0))
                                .rounded(px(3.0))
                                .bg(gpui::black().alpha(0.78))
                                .text_size(px(11.0))
                                .child(time(video.duration_ms)),
                        )
                    }),
            )
            .child(
                div()
                    .text_sm()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .line_clamp(2)
                    .child(video.title.clone()),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(gpui::white().alpha(0.7))
                    .truncate()
                    .child(video.channel.clone()),
            )
    });
    let grid = div()
        .id("yt-more-videos")
        .absolute()
        .left_0()
        .right_0()
        .bottom(px(lift))
        .occlude()
        .overflow_y_scroll()
        .track_scroll(&state.drawer_scroll)
        .flex()
        .flex_col()
        .gap_3()
        .p_4()
        .text_color(gpui::white())
        .on_mouse_move(cx.listener(wake_on_move))
        .on_scroll(cx.listener(|app, event: &gpui::ScrollEvent, _, cx| {
            // Opening is the video's business. The list only puts an open drawer away.
            let ui = app.cinema.read(cx);
            let at_top = ui.drawer_scroll.offset().y >= px(0.0);
            if ui.drawer_open
                && let Some(down) = wheel_down(event)
                && !drawer_after_wheel(true, down, at_top)
            {
                app.cinema.update(cx, |ui, _| ui.drawer_open = false);
                cx.notify();
            }
        }))
        .child(
            div()
                .text_sm()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(app.store.t("More videos", "他の動画")),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .justify_center()
                .gap(px(12.0))
                .children(tiles),
        );
    Some(match mode {
        MoreVideos::Endscreen => grid.top_0().bg(rgba(0x000000bf)),
        MoreVideos::Drawer => grid.h(relative(0.6)).bg(rgba(0x000000d9)),
    })
}

/// The "Up next" card that counts down to the next video.
fn end_card(
    app: &UltraFastApp,
    ui: &Entity<CinemaState>,
    cx: &Context<UltraFastApp>,
) -> Option<Div> {
    let state = ui.read(cx);
    let UpNext::Counting { remaining, total } = state.up_next else {
        return None;
    };
    let next = next_video(app, cx)?;
    let store = &app.store;
    let heading = match store.locale {
        Locale::En => format!("Up next in {remaining}"),
        Locale::Ja => format!("次の動画まで {remaining} 秒"),
    };
    let elapsed = f32::from(total.saturating_sub(remaining)) * 100.0 / f32::from(total.max(1));
    Some(
        div()
            .w(px(360.0))
            .max_w_full()
            .flex()
            .flex_col()
            .gap_3()
            .p_3()
            .rounded_lg()
            .bg(rgba(0x0a0b10f2))
            .text_color(gpui::white())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_sm()
                    .child(
                        ProgressCircle::new("yt-up-next-ring")
                            .value(elapsed)
                            .color(gpui::white())
                            .size(px(18.0)),
                    )
                    .child(heading),
            )
            .child(
                div()
                    .flex()
                    .gap_3()
                    .children(state.thumbs.get(&next.thumbnail_url).map(|source| {
                        img(source)
                            .flex_shrink_0()
                            .w(px(128.0))
                            .h(px(72.0))
                            .rounded_md()
                            .object_fit(ObjectFit::Cover)
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .line_clamp(2)
                                    .child(next.title.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(gpui::white().alpha(0.7))
                                    .truncate()
                                    .child(next.channel.clone()),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("yt-autoplay-cancel")
                            .small()
                            .label(store.t("Cancel", "キャンセル"))
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.window_focus.focus(window, cx);
                                app.cinema.update(cx, |ui, _| ui.cancel_countdown());
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("yt-autoplay-now")
                            .primary()
                            .small()
                            .label(store.t("Play now", "今すぐ再生"))
                            .on_click(cx.listener(|app, _, window, cx| {
                                navigate_video(app, true, window, cx)
                            })),
                    ),
            ),
    )
}

fn viewport(ui: &CinemaState) -> (f32, f32) {
    ui.stage_bounds
        .get()
        .map_or((0.0, 0.0), |b| (b.size.width.into(), b.size.height.into()))
}

/// Two decimals as a JSON number. An `f32` widened as it is would print its rounding noise.
fn hundredths(value: f32) -> f64 {
    (f64::from(value) * 100.0).round() / 100.0
}

fn debug_info(
    id: &str,
    t: &VideoTelemetry,
    viewport: (f32, f32),
    position: u64,
    speed: f32,
    volume: f32,
    muted: bool,
) -> String {
    serde_json::json!({
        "video_id": id, "decoder": t.decoder_label, "backend": format!("{:?}", t.backend_kind),
        "viewport": {"width": viewport.0.round(), "height": viewport.1.round()},
        "frame": {"width": t.frame_width, "height": t.frame_height, "pts_ms": t.frame_pts_ms},
        "source": {"width": t.source_width, "height": t.source_height, "fps": t.source_fps,
            "itag": t.source_itag, "bitrate": t.source_bitrate, "mime": t.source_mime},
        "position_ms": position, "playback_rate": hundredths(speed),
        "volume": hundredths(volume), "muted": muted,
    })
    .to_string()
}

fn copy_text(app: &mut UltraFastApp, text: String, cx: &mut Context<UltraFastApp>) {
    cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
    app.store
        .toast("info", app.store.t("Copied", "コピーしました"));
    cx.notify();
}

fn copy_debug(app: &mut UltraFastApp, cx: &mut Context<UltraFastApp>) {
    let playback = &app.store.playback;
    let info = debug_info(
        current_id(app).unwrap_or_default(),
        &app.video_engine.telemetry(),
        viewport(app.cinema.read(cx)),
        app.store.playback_position_ms(),
        playback.playback_rate,
        playback.volume,
        playback.muted,
    );
    copy_text(app, info, cx);
}

fn stats(app: &UltraFastApp, position: u64, cx: &Context<UltraFastApp>) -> Div {
    let store = &app.store;
    let t = app.video_engine.telemetry();
    let (w, h) = viewport(app.cinema.read(cx));
    let size = match (
        t.frame_width.or(t.source_width),
        t.frame_height.or(t.source_height),
    ) {
        (Some(width), Some(height)) => format!("{width}×{height}"),
        _ => "N/A".to_owned(),
    };
    let fps = t
        .source_fps
        .filter(|&fps| fps > 0)
        .map_or_else(|| "?".to_owned(), |fps| fps.to_string());
    let sync = t.frame_pts_ms.map_or_else(
        || {
            store
                .video_sync
                .as_ref()
                .filter(|s| Some(s.media_id.as_str()) == current_id(app))
                .map_or_else(
                    || "N/A".to_owned(),
                    |s| format!("{} ms · #{}", s.media_pts_ms, s.sync_epoch),
                )
        },
        |pts| format!("{:+} ms", i128::from(pts) - i128::from(position)),
    );
    let chapter = watch_video(app)
        .and_then(|video| chapter_at(&video.chapters, position))
        .map_or("N/A", |c| c.title.as_str());
    let fields = [
        (
            store.t("Video ID", "動画 ID"),
            current_id(app).unwrap_or_default().to_owned(),
        ),
        (store.t("Viewport", "表示領域"), format!("{w:.0}×{h:.0}")),
        (
            store.t("Resolution / FPS", "解像度 / FPS"),
            format!("{size} @ {fps}"),
        ),
        (store.t("Decoder", "デコーダー"), t.decoder_label.to_owned()),
        (
            store.t("Speed", "再生速度"),
            format!("{}x", store.playback.playback_rate),
        ),
        (
            store.t("Volume", "音量"),
            format!(
                "{:.0}%",
                if store.playback.muted {
                    0.0
                } else {
                    store.playback.volume * 100.0
                }
            ),
        ),
        (store.t("Sync", "同期"), sync),
        (store.t("Chapter", "チャプター"), chapter.to_owned()),
    ];
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .flex_shrink_0()
        .gap_2()
        .px_3()
        .py_2()
        .bg(rgba(0x080910ed))
        .text_xs()
        .text_color(gpui::white())
        .child(
            div()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(store.t("Stats for nerds", "詳細統計情報")),
        )
        .children(fields.into_iter().map(|(label, value)| {
            div()
                .max_w(px(300.0))
                .truncate()
                .child(format!("{label}  {value}"))
        }))
        .child(
            Button::new("yt-stats-copy")
                .small()
                .label(store.t("Copy debug info", "デバッグ情報をコピー"))
                .on_click(cx.listener(|app, _, _, cx| copy_debug(app, cx))),
        )
        .child(
            Button::new("yt-stats-close")
                .small()
                .label("×")
                .accessibility_label(store.t("Close", "閉じる"))
                .on_click(cx.listener(|app, _, _, cx| {
                    app.cinema.update(cx, |ui, _| ui.stats_open = false);
                    cx.notify();
                })),
        )
}

fn embed_code(id: &str) -> String {
    let safe: String = id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .collect();
    format!(
        r#"<iframe width="560" height="315" src="https://www.youtube.com/embed/{safe}" title="YouTube video player" allow="autoplay; encrypted-media; picture-in-picture" allowfullscreen></iframe>"#
    )
}

/// The right-click menu, in YouTube's order. The app's own entry comes last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ContextAction {
    Loop,
    Mini,
    Link,
    TimedLink,
    Embed,
    Debug,
    Stats,
    Music,
}

const CONTEXT_ACTIONS: [ContextAction; 8] = [
    ContextAction::Loop,
    ContextAction::Mini,
    ContextAction::Link,
    ContextAction::TimedLink,
    ContextAction::Embed,
    ContextAction::Debug,
    ContextAction::Stats,
    ContextAction::Music,
];

fn context_action(
    app: &mut UltraFastApp,
    action: ContextAction,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    use ContextAction::*;
    app.cinema.update(cx, |ui, _| ui.menu = None);
    app.window_focus.focus(window, cx);
    match action {
        Loop => toggle_video_loop(app, cx),
        Link | TimedLink | Embed => {
            let Some(id) = current_id(app) else { return };
            let text = match action {
                TimedLink => format!(
                    "https://youtu.be/{id}?t={}",
                    app.store.playback_position_ms() / 1000
                ),
                Embed => embed_code(id),
                _ => format!("https://youtu.be/{id}"),
            };
            copy_text(app, text, cx);
        }
        Mini => toggle_mini(app, window, cx),
        Music => handoff(app, cx),
        Debug => copy_debug(app, cx),
        Stats => app
            .cinema
            .update(cx, |ui, _| ui.stats_open = !ui.stats_open),
    }
    cx.notify();
}

fn context_rows(app: &UltraFastApp, cx: &Context<UltraFastApp>) -> Vec<gpui::AnyElement> {
    use ContextAction::*;
    let s = &app.store;
    let looping = s.playback.ab_loop == Some((0, s.playback.duration_ms));
    let mut rows = Vec::new();
    for (index, action) in CONTEXT_ACTIONS.into_iter().enumerate() {
        let label = match action {
            Loop => s.t("Loop", "ループ再生"),
            Mini => s.tr(Text::MiniPlayer),
            Link => s.t("Copy video URL", "動画の URL をコピー"),
            TimedLink => s.t(
                "Copy video URL at current time",
                "現時点の動画 URL をコピー",
            ),
            Embed => s.t("Copy embed code", "埋め込みコードをコピー"),
            Debug => s.t("Copy debug info", "デバッグ情報をコピー"),
            Stats => s.t("Stats for nerds", "詳細統計情報"),
            Music => s.t("Play in Music (Shift+M)", "音楽で再生 (Shift+M)"),
        };
        if action == Music {
            rows.push(menu_separator(cx).into_any_element());
        }
        let look = RowLook {
            // Only Loop is a checkbox. The tick column keeps the other labels in line.
            checked: Some(action == Loop && looping),
            ..RowLook::default()
        };
        rows.push(
            menu_row(("yt-context", index), label, look, cx)
                .on_click(
                    cx.listener(move |app, _, window, cx| context_action(app, action, window, cx)),
                )
                .into_any_element(),
        );
    }
    rows
}

fn controls(
    app: &UltraFastApp,
    ui: &Entity<CinemaState>,
    video: &VideoItem,
    position: u64,
    layout: WatchLayout,
    inset: f32,
    cx: &Context<UltraFastApp>,
) -> gpui::Stateful<Div> {
    use gpui_component::Selectable as _;

    let store = &app.store;
    let palette = current_palette(app);
    let accent: gpui::Hsla = rgb(palette.accent).into();
    let muted_text = cx.theme().muted_foreground;
    let fullscreen = layout == WatchLayout::Fullscreen;
    let size = ControlSize::of(layout);
    let glass = glass_mode(app).filter(|_| !fullscreen);
    // Under the video the controls stand on the page itself. Their bar is a pane of its own
    // only on glass, and over the fullscreen video.
    let on_page = !fullscreen && glass.is_none();
    // The glyphs of the first and the last button then stand on the edges of the bar, and the
    // surfaces under the pointer reach beyond them.
    let reach = if on_page { -OUTSET } else { 0.0 };
    let playing = playing_or_loading(app);
    let ended = reached_eof(&store.playback);
    let duration = if store.playback.duration_ms > 0 {
        store.playback.duration_ms
    } else {
        video.duration_ms
    };
    let state = ui.read(cx);
    let menu = state.menu;
    let toggle_menu = |item: Menu| {
        let state = ui.clone();
        cx.listener(move |app, _: &gpui::ClickEvent, window, cx| {
            app.window_focus.focus(window, cx);
            state.update(cx, |ui, cx| {
                // The speed page counts as open whether or not its slider is being dragged.
                let open = ui
                    .menu
                    .is_some_and(|menu| menu == item || (menu.is_speed() && item.is_speed()));
                ui.menu = (!open).then_some(item);
                cx.notify();
            })
        })
    };

    let (play_icon, play_label, play_key) = if ended {
        (IconName::RotateCcw, store.t("Replay", "もう一度再生"), None)
    } else if playing {
        (IconName::Pause, store.tr(Text::Pause), Some("K"))
    } else {
        (IconName::Play, store.tr(Text::Play), Some("K"))
    };
    let play = control_button(size, "yt-play-pause", play_icon, play_label, play_key, None)
        .on_click(cx.listener(move |app, _, window, cx| {
            app.window_focus.focus(window, cx);
            toggle_play_with_bezel(app, cx);
        }));
    let muted = store.playback.muted;
    let mute_label = store.tr(if muted { Text::Unmute } else { Text::Mute });
    let volume_glyph = volume::icon_for(volume::shown_for(cx, &store.playback));
    let mute = control_button(
        size,
        "yt-mute",
        volume_glyph,
        mute_label,
        Some("M"),
        muted.then(|| rgb(palette.danger).into()),
    )
    .on_click(cx.listener(|app, _, window, cx| {
        app.window_focus.focus(window, cx);
        toggle_mute(app, cx);
    }));
    let elapsed = if state.show_remaining && duration > 0 {
        format!("-{}", time(duration.saturating_sub(position)))
    } else {
        time(position)
    };
    let clock_state = ui.clone();
    let clock = div()
        .id("yt-clock")
        .flex()
        .flex_shrink_0()
        .gap_1()
        .pl_1()
        .text_size(size.text())
        .whitespace_nowrap()
        .when(duration > 0, |clock| {
            clock
                .cursor_pointer()
                .on_click(cx.listener(move |_, _, _, cx| {
                    clock_state.update(cx, |ui, cx| {
                        ui.show_remaining = !ui.show_remaining;
                        cx.notify();
                    })
                }))
        })
        .child(elapsed)
        .when(duration > 0, |clock| {
            clock.child(
                div()
                    .text_color(muted_text)
                    .child(format!("/ {}", time(duration))),
            )
        });
    let left = div()
        .flex()
        .flex_shrink_0()
        .ml(px(reach))
        .items_center()
        .gap_0p5()
        .child(play)
        .when(next_video(app, cx).is_some(), |row| {
            row.child(
                control_button(
                    size,
                    "yt-next",
                    IconName::SkipForward,
                    store.t("Next", "次の動画"),
                    Some("SHIFT+N"),
                    None,
                )
                .on_click(cx.listener(|app, _, window, cx| navigate_video(app, true, window, cx))),
            )
        })
        .child(mute)
        .child(
            div()
                .flex_shrink_0()
                .mr(px(space::M))
                .child(volume::render_volume_canvas(
                    app,
                    &palette,
                    volume::WheelStep::Coarse,
                    size.rail(),
                    cx,
                )),
        )
        .child(clock);
    let chapter = div()
        .relative()
        .flex_1()
        .min_w_0()
        .h(size.px(24.0))
        .flex()
        .items_center()
        .text_size(size.text())
        .text_color(muted_text)
        .when(!video.chapters.is_empty(), |chapter| {
            let name = chapter_at(&video.chapters, position)
                .map_or(store.t("Chapters", "チャプター"), |c| c.title.as_str());
            chapter.child(
                div()
                    .id("yt-current-chapter")
                    .max_w_full()
                    .cursor_pointer()
                    .truncate()
                    .hover(|s| s.text_color(accent))
                    .child(format!("• {name}  ›"))
                    .on_click(toggle_menu(Menu::Chapters)),
            )
        })
        // The libmpv player shows feedback here. The slot floats over the chapter title, so the
        // row keeps its shape and the video its size.
        .when(native_video(app), |chapter| {
            chapter.children(
                feedback::inline(&state.feedback, state.holding()).map(|line| {
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .right_0()
                        .flex()
                        .items_center()
                        .child(line)
                }),
            )
        });
    let mut right = div()
        .flex()
        .flex_shrink_0()
        .ml_auto()
        .mr(px(reach))
        .items_center()
        .gap_0p5();
    let failed = state.streams_error.is_some()
        || state.engine_error.is_some()
        || app
            .video_engine
            .status()
            .is_some_and(|status| !status.ends_with('…'));
    if failed {
        let state = ui.clone();
        right = right.child(
            Button::new("yt-video-retry")
                .small()
                .warning()
                .mr_1()
                .icon(icon(IconName::RotateCcw))
                .label(store.t("Retry video", "動画を再試行"))
                .on_click(cx.listener(move |app, _, window, cx| {
                    ensure_stopped(app, &state, window, cx);
                    app.video_engine.retry_decoder_discovery();
                    state.update(cx, |ui, _| {
                        ui.engine_error = None;
                        ui.streams_error = None;
                    });
                    if app.store.yt_streams.is_none()
                        && let Some(id) = current_id(app).map(str::to_owned)
                    {
                        load_streams(app, &state, &id, cx);
                    }
                    cx.notify();
                })),
        );
    }
    if store.config.talk_translate.enabled || store.talk_translate_open {
        let open = store.talk_translate_open;
        right = right.child(
            control_button(
                size,
                "yt-talk-translate",
                IconName::Languages,
                store.t("Talk translation", "Talk翻訳"),
                None,
                open.then_some(accent),
            )
            .selected(open)
            .on_click(cx.listener(|app, _, window, cx| {
                app.dispatch(ControlAction::ToggleTalkTranslate, window, cx);
            })),
        );
    }
    let autoplay = store.cinema_prefs.autoplay;
    let captions_on = store.cinema_caption_lang.is_some();
    let captions_missing = caption_tracks(app).is_empty();
    let rate = store.playback.playback_rate;
    let theater = store.cinema_theater;
    let settings_open = matches!(menu, Some(Menu::Settings(_)));
    let speed_open = menu.is_some_and(Menu::is_speed);
    let settings_state = ui.clone();
    right = right
        .child(
            control_button(
                size,
                "yt-autoplay",
                if autoplay {
                    IconName::ToggleRight
                } else {
                    IconName::ToggleLeft
                },
                if autoplay {
                    store.t("Autoplay is on", "自動再生はオンです")
                } else {
                    store.t("Autoplay is off", "自動再生はオフです")
                },
                None,
                autoplay.then_some(accent),
            )
            .on_click(cx.listener(|app, _, window, cx| {
                app.window_focus.focus(window, cx);
                set_autoplay(app, !app.store.cinema_prefs.autoplay, cx);
            })),
        )
        .child(
            control_button(
                size,
                "yt-captions",
                IconName::Captions,
                if captions_missing {
                    store.t(
                        "Subtitles/closed captions unavailable",
                        "字幕は利用できません",
                    )
                } else {
                    store.t("Subtitles/closed captions", "字幕")
                },
                (!captions_missing).then_some("C"),
                captions_on.then_some(accent),
            )
            .selected(captions_on)
            .disabled(captions_missing)
            .on_click(cx.listener(|app, _, window, cx| {
                app.window_focus.focus(window, cx);
                toggle_captions(app, cx);
            })),
        )
        .child(
            Button::new("yt-speed")
                .ghost()
                .map(|button| match size {
                    ControlSize::Regular => button.small(),
                    ControlSize::Big => button.large(),
                })
                .compact()
                .h(size.px(32.0))
                .min_w(size.px(40.0))
                .rounded_full()
                .label(format!("{rate}x"))
                .when(rate != 1.0, |button| button.text_color(accent))
                .selected(speed_open)
                .tooltip(store.t("Playback speed", "再生速度"))
                .tooltip_placement(gpui_component::Placement::Bottom)
                .on_click(toggle_menu(Menu::Settings(SPEED_PAGE))),
        )
        .child(
            control_button(
                size,
                "yt-settings",
                IconName::Settings,
                store.t("Settings", "設定"),
                None,
                None,
            )
            .selected(settings_open)
            .on_click(cx.listener(move |app, _, window, cx| {
                app.window_focus.focus(window, cx);
                settings_state.update(cx, |ui, cx| {
                    ui.menu = (!matches!(ui.menu, Some(Menu::Settings(_))))
                        .then_some(Menu::Settings(SettingsPage::Main));
                    cx.notify();
                })
            })),
        )
        .child(
            control_button(
                size,
                "yt-mini",
                IconName::Minimize2,
                store.tr(Text::MiniPlayer),
                Some("I"),
                None,
            )
            .on_click(cx.listener(|app, _, window, cx| toggle_mini(app, window, cx))),
        )
        .child(
            control_button(
                size,
                "yt-theater",
                IconName::RectangleHorizontal,
                if theater {
                    store.t("Default view", "通常表示")
                } else {
                    store.t("Theater mode", "シアターモード")
                },
                Some("T"),
                theater.then_some(accent),
            )
            .disabled(fullscreen)
            .on_click(cx.listener(|app, _, window, cx| {
                app.window_focus.focus(window, cx);
                toggle_theater(app, cx);
            })),
        )
        .child(
            control_button(
                size,
                "yt-fullscreen",
                if fullscreen {
                    IconName::Minimize
                } else {
                    IconName::Maximize
                },
                if fullscreen {
                    store.t("Exit full screen", "全画面を終了")
                } else {
                    store.t("Full screen", "全画面表示")
                },
                Some("F"),
                None,
            )
            .on_click(cx.listener(|app, _, window, cx| {
                app.window_action(WindowAction::ToggleFullscreen, window, cx)
            })),
        );

    let row = div()
        .relative()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_2()
        .min_h(size.px(36.0))
        .child(left)
        .child(chapter)
        .child(right)
        .children(scrub_preview(app, ui, video, duration, cx));
    div()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .px(px(inset))
        .pb_1()
        .when(!store.cinema_hud_visible, |bar| bar.pt_1())
        .when(fullscreen, |bar| bar.pb_2())
        .map(|bar| match glass {
            Some(mode) => glass_plate(bar.border_b_1(), mode, &palette, Surface::Chrome),
            None if on_page => bar,
            None => bar
                .border_b_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().background),
        })
        .children(
            store
                .cinema_hud_visible
                .then(|| scrub_bar(app, ui, video, position, duration, size, cx))
                .flatten(),
        )
        .child(row)
        // Menus float over the video. Only the libmpv player, which paints over anything on
        // the video, gets them in the bar.
        .children(menu.filter(|_| native_video(app)).map(|menu| {
            div()
                .id("yt-menu-scroll")
                .max_h(px(156.0))
                .overflow_y_scroll()
                .child(menu_sheet(app, ui, menu, glass, cx))
        }))
        .on_mouse_move(cx.listener(wake_on_move))
        .id("yt-watch-hud")
        .on_hover(cx.listener(|app, hovered: &bool, _, cx| {
            app.cinema.update(cx, |ui, _| ui.hud.hovered = *hovered);
            wake_hud(app, cx);
        }))
}

/// A round icon button for the watch controls. The tooltip shows the label and its key. `lit`
/// tints the icon while its mode is on.
fn control_button(
    size: ControlSize,
    id: impl Into<ElementId>,
    glyph: IconName,
    label: impl Into<SharedString>,
    key: Option<&'static str>,
    lit: Option<gpui::Hsla>,
) -> Button {
    let label = label.into();
    let (tooltip, spoken) = match key {
        Some(key) => (
            format!("{label}  {key}"),
            format!("{label} ({})", key.to_lowercase()),
        ),
        None => (label.to_string(), label.to_string()),
    };
    Button::new(id)
        .ghost()
        .compact()
        .map(|button| match size {
            ControlSize::Regular => button,
            // A button given a size draws its icon at three quarters of it. Asking for 32 px
            // gives the 24 px icon of the big controls, whatever the box below is set to.
            ControlSize::Big => button.with_size(gpui_component::Size::Size(px(32.0))),
        })
        .size(size.px(32.0))
        .rounded_full()
        .icon(icon(glyph).when_some(lit, |glyph, color| glyph.text_color(color)))
        .accessibility_label(spoken)
        .tooltip(tooltip)
        // Below the button, because the native player paints over anything above the controls.
        .tooltip_placement(gpui_component::Placement::Bottom)
}

/// Time and chapter under the pointer. It sits over the control row because the native player
/// would hide anything drawn over the video.
fn scrub_preview(
    app: &UltraFastApp,
    ui: &Entity<CinemaState>,
    video: &VideoItem,
    duration: u64,
    cx: &Context<UltraFastApp>,
) -> Option<Div> {
    let hover = app
        .store
        .scrub_hover_ratio
        .filter(|_| app.store.cinema_hud_visible && duration > 0)?;
    let at = (f64::from(hover) * duration as f64).round() as u64;
    let chapter = chapter_at(&video.chapters, at);
    let segment = app
        .store
        .sponsor_segments
        .iter()
        .find(|s| (s.start_ms..s.end_ms).contains(&at));
    // Keep the centered tag inside the bar: its widest form is the time plus a capped title.
    let half_width =
        if chapter.is_some() { 130.0 } else { 36.0 } + if segment.is_some() { 48.0 } else { 0.0 };
    let anchor = match ui.read(cx).scrub_bounds.get() {
        Some(bounds) if f32::from(bounds.size.width) > half_width * 2.0 => {
            let width = f32::from(bounds.size.width);
            (hover * width).clamp(half_width, width - half_width) / width
        }
        _ => hover,
    };
    let tag = div()
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap_1p5()
        .px_2()
        .py_0p5()
        .rounded_md()
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().popover)
        .text_color(cx.theme().popover_foreground)
        .shadow_md()
        .text_xs()
        .whitespace_nowrap()
        .child(
            div()
                .flex_shrink_0()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(time(at)),
        )
        .children(segment.map(|s| {
            div()
                .max_w(px(90.0))
                .truncate()
                .text_color(segment_color(s))
                .child(s.category.clone())
        }))
        .children(chapter.map(|chapter| {
            div()
                .flex_shrink_0()
                .max_w(px(200.0))
                .truncate()
                .text_color(cx.theme().muted_foreground)
                .child(chapter.title.clone())
        }));
    Some(
        div()
            .absolute()
            .top(px(2.0))
            .left(relative(anchor))
            .w(px(0.0))
            .flex()
            .justify_center()
            .child(tag),
    )
}

/// How one line of a player menu looks beside its label.
#[derive(Default)]
struct RowLook {
    icon: Option<IconName>,
    /// `Some` draws a tick column and ticks it when true.
    checked: Option<bool>,
    /// `Some` draws a switch at the end of the row.
    switch: Option<bool>,
    value: Option<SharedString>,
    /// The row opens another page.
    opens: bool,
}

fn menu_row(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    look: RowLook,
    cx: &Context<UltraFastApp>,
) -> gpui::Stateful<Div> {
    let muted = cx.theme().muted_foreground;
    let hover = cx.theme().muted;
    let accent = cx.theme().primary;
    div()
        .id(id)
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap_2()
        .min_h(px(30.0))
        .px_2()
        .rounded_md()
        .text_sm()
        .cursor_pointer()
        .hover(move |row| row.bg(hover))
        .children(
            look.icon
                .map(|glyph| icon(glyph).size(px(15.0)).text_color(muted)),
        )
        .children(look.checked.map(|checked| {
            div()
                .w(px(14.0))
                .flex_shrink_0()
                .children(checked.then(|| icon(IconName::Check).size(px(14.0))))
        }))
        .child(div().flex_1().min_w_0().truncate().child(label.into()))
        .children(look.value.map(|value| {
            div()
                .flex_shrink_0()
                .max_w(px(130.0))
                .truncate()
                .text_xs()
                .text_color(muted)
                .child(value)
        }))
        .children(look.switch.map(|on| {
            icon(if on {
                IconName::ToggleRight
            } else {
                IconName::ToggleLeft
            })
            .size(px(20.0))
            .text_color(if on { accent } else { muted })
        }))
        .when(look.opens, |row| {
            row.child(
                icon(IconName::ChevronRight)
                    .size(px(14.0))
                    .text_color(muted),
            )
        })
}

fn menu_separator(cx: &Context<UltraFastApp>) -> Div {
    div()
        .flex_shrink_0()
        .h(px(1.0))
        .my_1()
        .bg(cx.theme().border)
}

/// The header of a settings page: its title, and the way back to the first page.
fn menu_back(
    title: &'static str,
    ui: &Entity<CinemaState>,
    cx: &Context<UltraFastApp>,
) -> gpui::Stateful<Div> {
    let state = ui.clone();
    div()
        .id("yt-menu-back")
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap_2()
        .min_h(px(30.0))
        .px_1()
        .pb_1()
        .mb_1()
        .border_b_1()
        .border_color(cx.theme().border)
        .text_sm()
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .cursor_pointer()
        .child(icon(IconName::ChevronLeft).size(px(16.0)))
        .child(title)
        .on_click(cx.listener(move |_, _, _, cx| open_page(&state, SettingsPage::Main, cx)))
}

fn open_page(ui: &Entity<CinemaState>, page: SettingsPage, cx: &mut Context<UltraFastApp>) {
    ui.update(cx, |ui, cx| {
        ui.menu = Some(Menu::Settings(page));
        cx.notify();
    });
}

/// A preset chip reads "1.0" and "1.25": at least one decimal, and no rounding.
fn preset_label(preset: f32) -> String {
    if preset.fract() == 0.0 {
        format!("{preset:.1}")
    } else {
        preset.to_string()
    }
}

fn speed_value(app: &UltraFastApp, rate: f32) -> SharedString {
    if rate == 1.0 {
        app.store.t("Normal", "標準").into()
    } else {
        format!("{rate}x").into()
    }
}

fn sleep_value(app: &UltraFastApp) -> SharedString {
    let timer = &app.store.sleep_timer;
    match (timer.active, timer.mode.as_str(), timer.minutes) {
        (true, "end_of_track", _) => app.store.t("End of video", "動画の最後まで").into(),
        (true, _, Some(minutes)) => sleep_minutes_label(app, minutes),
        _ => app.store.t("Off", "オフ").into(),
    }
}

fn sleep_minutes_label(app: &UltraFastApp, minutes: u32) -> SharedString {
    match app.store.locale {
        Locale::En => format!("{minutes} minutes").into(),
        Locale::Ja => format!("{minutes} 分").into(),
    }
}

fn set_sleep_timer(
    app: &UltraFastApp,
    mode: &'static str,
    minutes: Option<u32>,
    cx: &mut Context<UltraFastApp>,
) {
    app.run_backend(
        move |backend| async move { backend.set_sleep_timer(mode.to_owned(), minutes).await },
        |app, status, _| app.store.sleep_timer = status,
        cx,
    );
}

/// The speed slider of the settings menu, from a quarter speed to 2x in steps of 0.05.
fn speed_slider(
    app: &UltraFastApp,
    ui: &Entity<CinemaState>,
    cx: &Context<UltraFastApp>,
) -> gpui::Stateful<Div> {
    let ratio = keys::slider_ratio(target_rate(app, cx));
    let state = ui.read(cx);
    let rail = state.speed_rail.clone();
    let pressed = rail.clone();
    let dragging = state.dragging_speed();
    let (moved, released) = (cx.weak_entity(), cx.weak_entity());
    let accent = rgb(current_palette(app).accent);
    div()
        .id("yt-speed-slider")
        .relative()
        .flex_1()
        .min_w(px(96.0))
        .h(px(24.0))
        .flex()
        .items_center()
        .cursor_pointer()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |app, event: &MouseDownEvent, _, cx| {
                app.cinema.update(cx, |ui, _| ui.drag_speed(true));
                if let Some(ratio) = mouse_ratio(&pressed, event.position.x) {
                    choose_speed(app, keys::slider_speed(ratio), cx);
                }
            }),
        )
        .child(
            canvas(
                move |bounds, _, _| rail.set(Some(bounds)),
                move |bounds, _, window, _| {
                    if !dragging || bounds.size.width <= Pixels::ZERO {
                        return;
                    }
                    // A drag keeps following the pointer after it leaves the thin rail.
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                        if phase != gpui::DispatchPhase::Bubble {
                            return;
                        }
                        let ratio = ((event.position.x - bounds.origin.x) / bounds.size.width)
                            .clamp(0.0, 1.0);
                        let held = event.pressed_button == Some(MouseButton::Left);
                        let _ = moved.update(cx, |app, cx| {
                            if !held {
                                app.cinema.update(cx, |ui, _| ui.drag_speed(false));
                                cx.notify();
                                return;
                            }
                            let rate = keys::slider_speed(ratio);
                            if rate != target_rate(app, cx) {
                                choose_speed(app, rate, cx);
                            }
                        });
                    });
                    window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                        if phase == gpui::DispatchPhase::Bubble && event.button == MouseButton::Left
                        {
                            let _ = released.update(cx, |app, cx| {
                                app.cinema.update(cx, |ui, _| ui.drag_speed(false));
                                cx.notify();
                            });
                        }
                    });
                },
            )
            .absolute()
            .inset_0()
            .size_full(),
        )
        .child(
            div()
                .relative()
                .w_full()
                .h(px(4.0))
                .rounded_full()
                .bg(cx.theme().muted)
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(relative(ratio))
                        .rounded_full()
                        .bg(accent),
                )
                .child(
                    div()
                        .absolute()
                        .left(relative(ratio))
                        .top(px(-4.0))
                        .ml(px(-6.0))
                        .size(px(12.0))
                        .rounded_full()
                        .bg(accent),
                ),
        )
}

fn menu_sheet(
    app: &UltraFastApp,
    ui: &Entity<CinemaState>,
    menu: Menu,
    glass: Option<GlassMode>,
    cx: &Context<UltraFastApp>,
) -> Div {
    let store = &app.store;
    let palette = current_palette(app);
    let sheet = div()
        .flex()
        .flex_col()
        .gap_0p5()
        .p_1p5()
        .rounded_lg()
        .border_1()
        .text_color(cx.theme().popover_foreground)
        .map(|sheet| match glass {
            Some(mode) => glass_plate(sheet, mode, &palette, Surface::Overlay),
            None => sheet.border_color(cx.theme().border).bg(cx.theme().popover),
        });
    let page = match menu {
        Menu::Context => return sheet.children(context_rows(app, cx)),
        Menu::Chapters => {
            let at = store.playback_position_ms();
            let Some(video) = watch_video(app) else {
                return sheet;
            };
            let playing = chapter_at(&video.chapters, at).map(|c| c.start_ms);
            return sheet.children(video.chapters.iter().enumerate().map(|(index, chapter)| {
                let start = chapter.start_ms;
                let name = chapter.title.clone();
                let look = RowLook {
                    checked: Some(Some(start) == playing),
                    value: Some(time(start).into()),
                    ..RowLook::default()
                };
                menu_row(("yt-chapter-menu", index), name.clone(), look, cx).on_click(cx.listener(
                    move |app, _, window, cx| {
                        app.window_focus.focus(window, cx);
                        jump_chapter(app, start, name.clone(), cx);
                    },
                ))
            }));
        }
        Menu::Settings(page) => page,
    };
    let open = |page: SettingsPage| {
        let state = ui.clone();
        cx.listener(move |_, _: &gpui::ClickEvent, _, cx| open_page(&state, page, cx))
    };
    match page {
        SettingsPage::Main => {
            let prefs = store.cinema_prefs;
            let caption = store.cinema_caption_lang.as_ref().map_or_else(
                || SharedString::from(store.t("Off", "オフ")),
                |language| {
                    caption_tracks(app)
                        .iter()
                        .find(|track| track.lang_code == *language)
                        .map_or(language, |track| &track.name)
                        .clone()
                        .into()
                },
            );
            let looping = store.playback.ab_loop == Some((0, store.playback.duration_ms));
            let audio_state = ui.clone();
            sheet
                .child(
                    menu_row(
                        "yt-set-ambient",
                        store.t("Ambient mode", "アンビエント モード"),
                        RowLook {
                            icon: Some(IconName::Lightbulb),
                            switch: Some(prefs.ambient_mode),
                            ..RowLook::default()
                        },
                        cx,
                    )
                    .on_click(cx.listener(|app, _, _, cx| {
                        set_ambient(app, !app.store.cinema_prefs.ambient_mode, cx)
                    })),
                )
                .child(
                    menu_row(
                        "yt-set-captions",
                        store.t("Subtitles/CC", "字幕"),
                        RowLook {
                            icon: Some(IconName::Captions),
                            value: Some(caption),
                            opens: true,
                            ..RowLook::default()
                        },
                        cx,
                    )
                    .on_click(open(SettingsPage::Captions)),
                )
                .child(
                    menu_row(
                        "yt-set-sleep",
                        store.t("Sleep timer", "スリープタイマー"),
                        RowLook {
                            icon: Some(IconName::Timer),
                            value: Some(sleep_value(app)),
                            opens: true,
                            ..RowLook::default()
                        },
                        cx,
                    )
                    .on_click(open(SettingsPage::Sleep)),
                )
                .child(
                    menu_row(
                        "yt-set-speed",
                        store.t("Playback speed", "再生速度"),
                        RowLook {
                            icon: Some(IconName::Gauge),
                            value: Some(speed_value(app, target_rate(app, cx))),
                            opens: true,
                            ..RowLook::default()
                        },
                        cx,
                    )
                    .on_click(open(SPEED_PAGE)),
                )
                .child(
                    menu_row(
                        "yt-set-quality",
                        store.t("Quality", "画質"),
                        RowLook {
                            icon: Some(IconName::Settings2),
                            value: Some(quality_label(app, &store.cinema_quality)),
                            opens: true,
                            ..RowLook::default()
                        },
                        cx,
                    )
                    .on_click(open(SettingsPage::Quality)),
                )
                .child(menu_separator(cx))
                .child(
                    menu_row(
                        "yt-audio-only",
                        store.t("Audio only", "音声のみ"),
                        RowLook {
                            icon: Some(IconName::Headphones),
                            switch: Some(store.cinema_audio_only),
                            ..RowLook::default()
                        },
                        cx,
                    )
                    .on_click(cx.listener(move |app, _, window, cx| {
                        app.store.cinema_audio_only = !app.store.cinema_audio_only;
                        if app.store.cinema_audio_only {
                            ensure_stopped(app, &audio_state, window, cx);
                        }
                        cx.notify();
                    })),
                )
                .when(store.playback.duration_ms > 0, |sheet| {
                    sheet.child(
                        menu_row(
                            "yt-video-loop",
                            store.t("Loop video (Shift+L)", "この動画をリピート (Shift+L)"),
                            RowLook {
                                icon: Some(IconName::Repeat),
                                switch: Some(looping),
                                ..RowLook::default()
                            },
                            cx,
                        )
                        .on_click(cx.listener(|app, _, _, cx| toggle_video_loop(app, cx))),
                    )
                })
                .child(
                    menu_row(
                        "yt-timeline-toggle",
                        store.t("Timeline", "タイムライン"),
                        RowLook {
                            icon: Some(IconName::PanelBottom),
                            switch: Some(store.cinema_hud_visible),
                            ..RowLook::default()
                        },
                        cx,
                    )
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.store.cinema_hud_visible = !app.store.cinema_hud_visible;
                        cx.notify();
                    })),
                )
                .child(
                    menu_row(
                        "yt-handoff",
                        store.t("Play in Music (Shift+M)", "音楽で再生 (Shift+M)"),
                        RowLook {
                            icon: Some(IconName::Music),
                            ..RowLook::default()
                        },
                        cx,
                    )
                    .on_click(cx.listener(|app, _, _, cx| handoff(app, cx))),
                )
                .child(
                    menu_row(
                        "yt-shortcuts",
                        store.t("Keyboard shortcuts (?)", "ショートカット (?)"),
                        RowLook {
                            icon: Some(IconName::Keyboard),
                            ..RowLook::default()
                        },
                        cx,
                    )
                    .on_click(cx.listener(|app, _, window, cx| {
                        app.cinema.update(cx, |ui, _| ui.menu = None);
                        app.dispatch(ControlAction::Toggle(Overlay::Shortcuts), window, cx);
                    })),
                )
        }
        SettingsPage::Captions => {
            let off_state = ui.clone();
            let mut rows = vec![
                menu_row(
                    "yt-captions-off",
                    store.t("Off", "オフ"),
                    RowLook {
                        checked: Some(store.cinema_caption_lang.is_none()),
                        ..RowLook::default()
                    },
                    cx,
                )
                .on_click(cx.listener(move |app, _, _, cx| {
                    set_caption(app, None, cx);
                    open_page(&off_state, SettingsPage::Main, cx);
                })),
            ];
            let mut seen = HashSet::new();
            rows.extend(
                caption_tracks(app)
                    .iter()
                    .filter(|track| seen.insert(track.lang_code.as_str()))
                    .enumerate()
                    .map(|(index, track)| {
                        let state = ui.clone();
                        let language = track.lang_code.clone();
                        let label = if track.is_asr {
                            format!("{} ({})", track.name, store.t("auto", "自動"))
                        } else {
                            track.name.clone()
                        };
                        let look = RowLook {
                            checked: Some(store.cinema_caption_lang.as_ref() == Some(&language)),
                            ..RowLook::default()
                        };
                        menu_row(("yt-caption-option", index), label, look, cx).on_click(
                            cx.listener(move |app, _, _, cx| {
                                set_caption(app, Some(language.clone()), cx);
                                open_page(&state, SettingsPage::Main, cx);
                            }),
                        )
                    }),
            );
            let size = store.cinema_prefs.caption_size_percent;
            sheet
                .child(menu_back(store.t("Subtitles/CC", "字幕"), ui, cx))
                .children(rows)
                .child(menu_separator(cx))
                .child(
                    div()
                        .px_2()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(store.t("Font size", "文字サイズ")),
                )
                .child(div().flex().flex_wrap().gap_1().px_1().pb_1().children(
                    CinemaPreferences::CAPTION_SIZES.into_iter().map(|percent| {
                        pill(
                            ("yt-caption-size", usize::from(percent)),
                            format!("{percent}%"),
                            percent == size,
                        )
                        .on_click(
                            cx.listener(move |app, _, _, cx| set_caption_size(app, percent, cx)),
                        )
                    }),
                ))
        }
        SettingsPage::Sleep => {
            let timer = &store.sleep_timer;
            let off = SharedString::from(store.t("Off", "オフ"));
            let at_end = SharedString::from(store.t("End of video", "動画の最後まで"));
            let options =
                std::iter::once(("off", None, off))
                    .chain(SLEEP_MINUTES.into_iter().map(|minutes| {
                        ("minutes", Some(minutes), sleep_minutes_label(app, minutes))
                    }))
                    .chain(std::iter::once(("end_of_track", None, at_end)));
            sheet
                .child(menu_back(
                    store.t("Sleep timer", "スリープタイマー"),
                    ui,
                    cx,
                ))
                .children(options.enumerate().map(
                    |(index, (mode, minutes, label)): (usize, (&'static str, Option<u32>, _))| {
                        let state = ui.clone();
                        let look = RowLook {
                            checked: Some(crate::components::dock::sleep_option_selected(
                                timer, mode, minutes,
                            )),
                            ..RowLook::default()
                        };
                        menu_row(("yt-sleep-option", index), label, look, cx).on_click(cx.listener(
                            move |app, _, _, cx| {
                                set_sleep_timer(app, mode, minutes, cx);
                                open_page(&state, SettingsPage::Main, cx);
                            },
                        ))
                    },
                ))
        }
        SettingsPage::Speed { .. } => {
            let rate = target_rate(app, cx);
            let step = |id: &'static str, up: bool| {
                Button::new(id)
                    .ghost()
                    .compact()
                    .size(px(28.0))
                    .rounded_full()
                    .icon(icon(if up { IconName::Plus } else { IconName::Minus }))
                    .accessibility_label(if up {
                        store.t("Increase playback speed 0.05", "再生速度を 0.05 上げる")
                    } else {
                        store.t("Decrease playback speed 0.05", "再生速度を 0.05 下げる")
                    })
                    .on_click(cx.listener(move |app, _, window, cx| {
                        app.window_focus.focus(window, cx);
                        nudge_speed(app, keys::SPEED_FINE_STEP, up, cx);
                    }))
            };
            sheet
                .child(menu_back(store.t("Playback speed", "再生速度"), ui, cx))
                .child(
                    div()
                        .flex()
                        .justify_center()
                        .text_lg()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(format!("{rate:.2}x")),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_1()
                        .child(step("yt-speed-minus", false))
                        .child(speed_slider(app, ui, cx))
                        .child(step("yt-speed-plus", true)),
                )
                .child(
                    div().flex().flex_wrap().gap_1().px_1().py_1().children(
                        keys::SPEED_PRESETS
                            .into_iter()
                            .enumerate()
                            .map(|(index, preset)| {
                                let label = if preset == 1.0 {
                                    format!(
                                        "{} {}",
                                        preset_label(preset),
                                        store.t("Normal", "標準")
                                    )
                                } else {
                                    preset_label(preset)
                                };
                                pill(("yt-speed-option", index), label, rate == preset).on_click(
                                    cx.listener(move |app, _, window, cx| {
                                        app.window_focus.focus(window, cx);
                                        choose_speed(app, preset, cx);
                                    }),
                                )
                            }),
                    ),
                )
        }
        SettingsPage::Quality => sheet
            .child(menu_back(store.t("Quality", "画質"), ui, cx))
            .children(QUALITIES.into_iter().enumerate().map(|(index, quality)| {
                let state = ui.clone();
                let look = RowLook {
                    checked: Some(store.cinema_quality == quality),
                    ..RowLook::default()
                };
                menu_row(
                    ("yt-quality-option", index),
                    quality_label(app, quality),
                    look,
                    cx,
                )
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.store.cinema_quality = quality.into();
                    open_page(&state, SettingsPage::Main, cx);
                }))
            })),
    }
}

fn quality_label(app: &UltraFastApp, quality: &str) -> SharedString {
    match quality {
        "auto" => app.store.t("Auto", "自動").into(),
        "2160p" => "2160p 4K".into(),
        value => value.to_owned().into(),
    }
}

fn ratio(position: u64, duration: u64) -> f32 {
    if duration == 0 {
        0.0
    } else {
        (position.min(duration) as f64 / duration as f64) as f32
    }
}

fn time(position: u64) -> String {
    let seconds = position / 1000;
    let minutes = seconds / 60;
    if minutes < 60 {
        format!("{}:{:02}", minutes, seconds % 60)
    } else {
        format!("{}:{:02}:{:02}", minutes / 60, minutes % 60, seconds % 60)
    }
}

fn mouse_ratio(bounds: &Cell<Option<Bounds<Pixels>>>, x: Pixels) -> Option<f32> {
    let bounds = bounds.get()?;
    if bounds.size.width <= Pixels::ZERO {
        return None;
    }
    Some(((x - bounds.origin.x) / bounds.size.width).clamp(0.0, 1.0))
}

fn scrub_bar(
    app: &UltraFastApp,
    ui: &Entity<CinemaState>,
    video: &VideoItem,
    position: u64,
    duration: u64,
    size: ControlSize,
    cx: &Context<UltraFastApp>,
) -> Option<gpui::Stateful<Div>> {
    if duration == 0 {
        return None;
    }
    // The rail at rest, the rail under the pointer, and the knob.
    let (rail, rail_hot, knob) = match size {
        ControlSize::Regular => (4.0, 6.0, 12.0),
        ControlSize::Big => (8.0, 10.0, 18.0),
    };
    let marks = ui.read(cx).scrub_bounds.clone();
    let down = marks.clone();
    let moved = marks.clone();
    let ended = marks.clone();
    let out = marks.clone();
    let inside_state = ui.clone();
    let outside_state = ui.clone();
    let dragging = app.store.scrub_dragging;
    let hover = app.store.scrub_hover_ratio;
    let display = hover
        .filter(|_| dragging)
        .unwrap_or(ratio(position, duration));
    let view = cx.weak_entity();
    let release = move |app: &mut UltraFastApp,
                        position: Option<f32>,
                        window: &mut Window,
                        cx: &mut Context<UltraFastApp>,
                        state: &Entity<CinemaState>| {
        if !app.store.scrub_dragging {
            return;
        }
        app.store.scrub_dragging = false;
        app.store.scrub_hover_ratio = None;
        if let Some(position) = position {
            seek(
                app,
                state,
                (position as f64 * duration as f64).round() as u64,
                false,
                cx,
            );
        }
        app.window_focus.focus(window, cx);
        cx.notify();
    };
    let palette = current_palette(app);
    let accent = palette.accent;
    let foreground = rgb(palette.foreground);
    let bar = div()
        .id("cinema-scrub-bar")
        .group("cinema-scrub-bar")
        .relative()
        .flex()
        .items_center()
        .h(size.px(18.0))
        .cursor_pointer()
        .on_hover(cx.listener(|app, hovered: &bool, _, cx| {
            if !*hovered
                && !app.store.scrub_dragging
                && app.store.scrub_hover_ratio.take().is_some()
            {
                cx.notify();
            }
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |app, event: &MouseDownEvent, _, cx| {
                app.store.scrub_dragging = true;
                app.store.scrub_hover_ratio = mouse_ratio(&down, event.position.x);
                cx.notify();
            }),
        )
        .on_mouse_move(cx.listener(move |app, event: &MouseMoveEvent, _, cx| {
            let hover = mouse_ratio(&moved, event.position.x);
            if !app.store.scrub_dragging && hover != app.store.scrub_hover_ratio {
                app.store.scrub_hover_ratio = hover;
                cx.notify();
            }
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |app, event: &MouseUpEvent, window, cx| {
                release(
                    app,
                    mouse_ratio(&ended, event.position.x),
                    window,
                    cx,
                    &inside_state,
                );
            }),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(move |app, event: &MouseUpEvent, window, cx| {
                release(
                    app,
                    mouse_ratio(&out, event.position.x),
                    window,
                    cx,
                    &outside_state,
                );
            }),
        )
        .child(
            canvas(
                move |bounds, _, _| marks.set(Some(bounds)),
                move |bounds, _, window, _| {
                    if !dragging || bounds.size.width <= Pixels::ZERO {
                        return;
                    }
                    // A drag keeps following the pointer after it leaves the thin bar.
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                        if phase != gpui::DispatchPhase::Bubble {
                            return;
                        }
                        let hover = ((event.position.x - bounds.origin.x) / bounds.size.width)
                            .clamp(0.0, 1.0);
                        let _ = view.update(cx, |app, cx| {
                            if app.store.scrub_dragging {
                                app.store.scrub_dragging =
                                    event.pressed_button == Some(MouseButton::Left);
                                app.store.scrub_hover_ratio =
                                    app.store.scrub_dragging.then_some(hover);
                                cx.notify();
                            }
                        });
                    });
                },
            )
            .absolute()
            .inset_0()
            .size_full(),
        )
        .child(
            div()
                .relative()
                .h(px(rail))
                .group_hover("cinema-scrub-bar", |style| style.h(px(rail_hot)))
                .when(dragging, |bar| bar.h(px(rail_hot)))
                .w_full()
                .bg(foreground.alpha(0.24))
                .rounded_full()
                .children(hover.filter(|_| !dragging).map(|hover| {
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(relative(hover))
                        .bg(foreground.alpha(0.28))
                        .rounded_full()
                }))
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(relative(display))
                        .bg(rgb(accent))
                        .rounded_full(),
                )
                .children(
                    app.store
                        .sponsor_segments
                        .iter()
                        .filter(|segment| {
                            segment.end_ms > segment.start_ms && segment.start_ms < duration
                        })
                        .map(|segment| {
                            let start = ratio(segment.start_ms, duration);
                            let span = ratio(segment.end_ms, duration) - start;
                            div()
                                .absolute()
                                .top_0()
                                .bottom_0()
                                .left(relative(start))
                                .w(relative(span))
                                .bg(segment_color(segment))
                        }),
                )
                .children(
                    video
                        .chapters
                        .iter()
                        .filter(|chapter| chapter.start_ms > 0 && chapter.start_ms < duration)
                        .map(|chapter| {
                            // A gap in the bar's own color splits the rail into chapters.
                            div()
                                .absolute()
                                .left(relative(ratio(chapter.start_ms, duration)))
                                .ml(px(-1.0))
                                .top_0()
                                .bottom_0()
                                .w(px(2.0))
                                .bg(cx.theme().background)
                        }),
                )
                .child(
                    div()
                        .absolute()
                        .left(relative(display))
                        .top(px((rail_hot - knob) / 2.0))
                        .ml(px(-knob / 2.0))
                        .size(px(knob))
                        .rounded_full()
                        .bg(rgb(accent))
                        .opacity(0.0)
                        .when(dragging, |thumb| thumb.opacity(1.0))
                        .group_hover("cinema-scrub-bar", |style| style.opacity(1.0)),
                ),
        );
    Some(bar)
}

fn segment_color(segment: &SponsorSegment) -> gpui::Rgba {
    rgb(match segment.category.as_str() {
        "sponsor" => 0x36be79,
        "intro" | "outro" => 0x46bdf0,
        "selfpromo" | "interaction" => 0xe1b547,
        _ => 0xa78af5,
    })
}

/// Text that is read line by line, such as a description or a comment, is never wider.
const TEXT_WIDEST: f32 = 760.0;
/// The picture of a video in the pane beside the one that plays.
const PANE_PICTURE: f32 = 160.0;
const PANE_ROW: f32 = PANE_PICTURE * 9.0 / 16.0 + 2.0 * OUTSET;

fn comments_label(app: &UltraFastApp) -> SharedString {
    format!(
        "{} ({})",
        app.store.t("Comments", "コメント"),
        app.store.yt_comments.len()
    )
    .into()
}

/// What stands under the video: its name, who made it, and what they wrote about it. `related`
/// is given on a page without a pane beside the video. The comments and the related videos then
/// follow here, the videos as these cards and `apart` from what was said about the video.
fn about_video(
    app: &UltraFastApp,
    ui: &Entity<CinemaState>,
    video: &VideoItem,
    details: Option<&VideoDetails>,
    related: Option<Cards>,
    apart: f32,
    cx: &Context<UltraFastApp>,
) -> Div {
    let locale = app.store.locale;
    let palette = current_palette(app);
    let glass = glass_mode(app);
    let accent = rgb(palette.accent);
    let facts = one_line([
        video
            .view_count_text
            .as_deref()
            .map(|views| views_label(locale, views)),
        video
            .published_text
            .as_deref()
            .map(|published| published_label(locale, published)),
        details
            .and_then(|details| details.like_count_text.as_deref())
            .filter(|likes| !likes.trim().is_empty())
            .map(|likes| format!("{} {likes}", app.store.tr(Text::Liked))),
    ]);
    let mut actions = div().flex().flex_wrap().gap(px(space::S));
    if let Some(id) = &video.channel_id {
        let subscribed = app
            .store
            .yt_subs
            .iter()
            .any(|channel| channel.channel_id == *id);
        let id = id.clone();
        let name = (!subscribed).then(|| video.channel.clone());
        let avatar = video.channel_avatar.clone();
        let label = if subscribed {
            app.store.t("Unsubscribe", "登録解除")
        } else {
            app.store.t("Subscribe", "登録")
        };
        actions = actions.child(
            pressable(
                chip("yt-subscribe-current", label, subscribed, accent, &palette),
                label,
                &palette,
            )
            .on_click(cx.listener(move |app, _, _, cx| {
                toggle_subscription(app, id.clone(), name.clone(), avatar.clone(), cx)
            })),
        );
    }
    let saved = app
        .store
        .yt_watch_later
        .iter()
        .any(|item| item.id == video.id);
    let id = video.id.clone();
    let item = (!saved).then(|| video.clone());
    let label = if saved {
        app.store.t("Remove from Watch later", "後で見るから削除")
    } else {
        app.store.tr(Text::WatchLater)
    };
    actions = actions.child(
        pressable(
            chip("yt-save-current", label, saved, accent, &palette),
            label,
            &palette,
        )
        .on_click(
            cx.listener(move |app, _, _, cx| toggle_watch_later(app, id.clone(), item.clone(), cx)),
        ),
    );
    let made_by = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(space::M))
        .children(
            video
                .channel_avatar
                .as_deref()
                .and_then(image_url)
                .map(|source| img(source).flex_none().size(px(ROW_COVER)).rounded_full()),
        )
        .child(
            div()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_sm()
                        .line_height(px(20.0))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(rgb(palette.foreground))
                        .truncate()
                        .child(video.channel.clone()),
                )
                .children(
                    details
                        .and_then(|details| details.subscriber_count_text.clone())
                        .map(|subscribers| quiet_line(subscribers, &palette)),
                ),
        )
        .child(actions);
    let mut info = div().flex().flex_col().gap(px(space::L)).child(
        div()
            .flex()
            .flex_col()
            .gap(px(space::M))
            .child(
                div()
                    .text_size(px(24.0))
                    .line_height(px(TITLE_LINE))
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(rgb(palette.foreground))
                    .child(video.title.clone()),
            )
            .child(made_by)
            .when(!facts.is_empty(), |about| {
                about.child(
                    div()
                        .text_xs()
                        .line_height(px(space::L))
                        .text_color(rgb(palette.muted_text))
                        .child(facts),
                )
            }),
    );
    info = info.children(
        video
            .description
            .clone()
            .filter(|text| !text.is_empty())
            .map(|description| {
                div()
                    .max_w(px(TEXT_WIDEST))
                    .text_sm()
                    .line_height(px(20.0))
                    .text_color(rgb(palette.secondary_text))
                    .whitespace_normal()
                    .when_some(glass, |text, mode| {
                        glass_plate(text, mode, &palette, Surface::Card)
                            .border_1()
                            .rounded(px(corners(&palette).panel))
                            .p(px(space::M))
                    })
                    .child(description)
            }),
    );
    if !video.chapters.is_empty() {
        let label = app.store.t("Chapters", "チャプター");
        let open = app.store.cinema_chapters_open;
        let toggle = pressable(
            chip("yt-chapters", label, open, accent, &palette),
            label,
            &palette,
        )
        .on_click(cx.listener(|app, _, _, cx| {
            app.store.cinema_chapters_open = !app.store.cinema_chapters_open;
            cx.notify();
        }));
        info = info.child(
            div()
                .flex()
                .flex_col()
                .gap(px(space::M))
                .child(div().flex().child(toggle))
                .when(open, |chapters| {
                    chapters.child(div().flex().flex_wrap().gap(px(space::S)).children(
                        video.chapters.iter().enumerate().map(|(index, chapter)| {
                            let position = chapter.start_ms;
                            let state = ui.clone();
                            let label: SharedString =
                                format!("{}  {}", time(position), chapter.title).into();
                            pressable(
                                chip(
                                    ("yt-chapter", index),
                                    label.clone(),
                                    false,
                                    accent,
                                    &palette,
                                ),
                                label,
                                &palette,
                            )
                            .on_click(cx.listener(
                                move |app, _, _, cx| {
                                    seek(app, &state, position, false, cx);
                                },
                            ))
                        }),
                    ))
                }),
        );
    }
    let Some(cards) = related else {
        return info;
    };
    let label = comments_label(app);
    let open = app.store.cinema_comments_open;
    let toggle = pressable(
        chip("yt-comments", label.clone(), open, accent, &palette),
        label,
        &palette,
    )
    .on_click(cx.listener(|app, _, _, cx| {
        app.store.cinema_comments_open = !app.store.cinema_comments_open;
        cx.notify();
    }));
    info = info.child(
        div()
            .flex()
            .flex_col()
            .gap(px(space::L))
            .child(div().flex().child(toggle))
            .when(open, |comments| {
                comments.child(comment_list(app, ui.read(cx).comments, &palette))
            }),
    );
    if let Some(details) = details.filter(|details| !details.related.is_empty()) {
        info = info.child(
            section(
                Some(heading_line(
                    app.store.t("Related videos", "関連動画"),
                    &palette,
                    None,
                )),
                grid(app, ui, details.related.iter(), 0, false, cards, cx),
            )
            // Another part of the page, not another paragraph about the video.
            .mt(px(apart - space::L)),
        );
    }
    info
}

/// How far an answer of YouTube is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Answer {
    #[default]
    Awaited,
    Here,
    Failed,
}

/// What people wrote about the video.
fn comment_list(app: &UltraFastApp, answer: Answer, palette: &RytmThemePalette) -> Div {
    if app.store.yt_comments.is_empty() {
        return note(
            match answer {
                Answer::Awaited => app.store.tr(Text::Loading),
                Answer::Here => app
                    .store
                    .t("No comments to show.", "表示できるコメントはありません。"),
                Answer::Failed => app.store.t(
                    "Couldn't load the comments.",
                    "コメントを読み込めませんでした。",
                ),
            },
            palette,
        );
    }
    div()
        .max_w(px(TEXT_WIDEST))
        .flex()
        .flex_col()
        .gap(px(space::L))
        .children(app.store.yt_comments.iter().map(|comment| {
            div()
                .flex()
                .items_start()
                .gap(px(space::M))
                .children(
                    comment
                        .avatar_url
                        .as_deref()
                        .and_then(image_url)
                        .map(|source| img(source).flex_none().size(px(SLIM_COVER)).rounded_full()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(space::HAIR))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(space::S))
                                .text_xs()
                                .line_height(px(space::L))
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(rgb(palette.foreground))
                                        .child(comment.author.clone()),
                                )
                                .child(
                                    div()
                                        .flex_none()
                                        .text_color(rgb(palette.muted_text))
                                        .child(comment.published_text.clone()),
                                ),
                        )
                        .child(
                            div()
                                .text_sm()
                                .line_height(px(20.0))
                                .text_color(rgb(palette.foreground))
                                .whitespace_normal()
                                .child(comment.text.clone()),
                        ),
                )
        }))
}

/// The videos that follow the one in the player, one under the other: the picture small, and
/// beside it the name, who made it and how many watched it.
fn related_rows(
    app: &UltraFastApp,
    ui: &Entity<CinemaState>,
    details: Option<&VideoDetails>,
    width: f32,
    cx: &Context<UltraFastApp>,
) -> Div {
    // What the picture and the space beside it leave for the words.
    let room = width - PANE_PICTURE - space::M;
    let palette = current_palette(app);
    let glass = glass_mode(app);
    let state = ui.read(cx);
    let Some(details) = details else {
        let text = if state.details == Answer::Failed {
            app.store.t(
                "Couldn't load related videos.",
                "関連動画を読み込めませんでした。",
            )
        } else {
            app.store.tr(Text::Loading)
        };
        return note(text, &palette);
    };
    let live = live_entry(app);
    let locale = app.store.locale;
    let hide = app.store.cinema_hide_shorts;
    let mut videos = details
        .related
        .iter()
        .filter(|video| !hide || !video.is_short)
        .peekable();
    if videos.peek().is_none() {
        return note(
            app.store.t("No related videos.", "関連動画はありません。"),
            &palette,
        );
    }
    rows().children(videos.enumerate().map(|(index, video)| {
        let item = video.clone();
        let live = live.filter(|live| live.video.id == video.id);
        let progress = live
            .map(|live| (live.position_ms, live.duration_ms))
            .or_else(|| state.progress.get(&video.id).copied());
        let mut face = Face {
            picture: state.thumbs.get(&video.thumbnail_url),
            badge: badge(app, live.map(|live| live.kind), video.duration_ms),
            live: live.is_some(),
            progress,
            line: one_line([
                video
                    .view_count_text
                    .as_deref()
                    .map(|views| views_label(locale, views)),
                video
                    .published_text
                    .as_deref()
                    .map(|published| published_label(locale, published)),
            ]),
            corner: None,
        };
        row(("youtube-related", index), PANE_ROW, face.live, &palette)
            .items_start()
            .py(px(OUTSET))
            .on_click(cx.listener(move |app, _, window, cx| {
                play_video(
                    app,
                    item.clone(),
                    progress.map(|(position, _)| position),
                    window,
                    cx,
                )
            }))
            .child(
                div()
                    .flex_none()
                    .w(px(PANE_PICTURE))
                    .child(video_picture(&mut face, &palette, glass)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(space::HAIR))
                    .child(video_name(&video.title, face.live, room, &palette))
                    .child(quiet_line(video.channel.clone(), &palette))
                    .when(!face.line.is_empty(), |words| {
                        words.child(
                            quiet_line(face.line, &palette).text_color(rgb(palette.muted_text)),
                        )
                    }),
            )
    }))
}

/// The pane beside the video: what comes next, or what people wrote about it.
fn side_pane(
    app: &UltraFastApp,
    ui: &Entity<CinemaState>,
    details: Option<&VideoDetails>,
    width: f32,
    cx: &Context<UltraFastApp>,
) -> Div {
    let palette = current_palette(app);
    let comments = app.store.cinema_comments_open;
    let show = |comments: bool| {
        cx.listener(move |app, _: &gpui::ClickEvent, _, cx| {
            if app.store.cinema_comments_open != comments {
                app.store.cinema_comments_open = comments;
                // The other list starts at its top.
                app.cinema
                    .read(cx)
                    .pane_scroll
                    .set_offset(gpui::point(px(0.0), px(0.0)));
                cx.notify();
            }
        })
    };
    // Not "Up next": the player skips Shorts and what was watched already.
    let related = app.store.t("Related", "関連動画");
    let written = comments_label(app);
    let switch = segments(&palette)
        .child(
            pressable(
                segment("yt-related", related, !comments, &palette),
                related,
                &palette,
            )
            .on_click(show(false)),
        )
        .child(
            pressable(
                segment("yt-comments", written.clone(), comments, &palette),
                written,
                &palette,
            )
            .on_click(show(true)),
        );
    let list = if comments {
        comment_list(app, ui.read(cx).comments, &palette)
    } else {
        related_rows(app, ui, details, width, cx)
    };
    let pane = div()
        .flex_none()
        .w(px(width))
        .min_h_0()
        .flex()
        .flex_col()
        .gap(px(space::M))
        .child(div().flex().child(switch))
        .child(
            div()
                .id("youtube-watch-pane")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&ui.read(cx).pane_scroll)
                // The rows reach beyond the pane by what they keep free inside.
                .mx(px(-OUTSET))
                .px(px(OUTSET))
                .pb(px(space::XXL))
                .child(list),
        );
    match glass_mode(app) {
        Some(mode) => glass_plate(pane, mode, &palette, Surface::Card)
            .border_1()
            .rounded(px(corners(&palette).panel))
            .p(px(space::M))
            .mb(px(space::L)),
        None => pane,
    }
}

/// The watch page reports the upload day as ISO `YYYY-MM-DD`, sometimes followed by a time.
/// Relative text such as "2 days ago" passes through.
fn published_label(locale: crate::i18n::Locale, text: &str) -> String {
    let text = text.trim();
    let day = text
        .get(..10)
        .and_then(|day| chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d").ok());
    let rest = text.get(10..).unwrap_or_default();
    match day {
        Some(day) if rest.is_empty() || rest.starts_with(['T', ' ']) => match locale {
            crate::i18n::Locale::Ja => day.format("%Y年%-m月%-d日").to_string(),
            crate::i18n::Locale::En => day.format("%b %-d, %Y").to_string(),
        },
        _ => text.to_owned(),
    }
}

/// The player reports a bare view count. YouTube's own text such as "1.2M views" passes through.
fn views_label(locale: crate::i18n::Locale, text: &str) -> String {
    let text = text.trim();
    let Some(count) = text
        .parse::<u64>()
        .ok()
        .filter(|_| text.bytes().all(|byte| byte.is_ascii_digit()))
    else {
        return text.to_owned();
    };
    let digits = count.to_string();
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    match locale {
        crate::i18n::Locale::Ja => format!("{grouped} 回視聴"),
        crate::i18n::Locale::En if count == 1 => "1 view".to_owned(),
        crate::i18n::Locale::En => format!("{grouped} views"),
    }
}

#[cfg(test)]
mod response_order_tests {
    use super::*;
    use crate::state::tests::{test_store, video_snapshot};
    use rytm_core::{VideoStreamCatalog, YouTubeHomeData};

    fn page(next: &str) -> YouTubeHomeData {
        YouTubeHomeData {
            continuation: Some(next.into()),
            ..Default::default()
        }
    }

    #[test]
    fn shorts_settings_change_reloads_visible_home_once_even_on_failure() {
        let (_rt, mut store) = test_store();
        store.yt_view = YtView::Home;
        let previous = Some(YtView::Home);
        store.yt_home = Some(page("old"));
        let mut config = store.config.clone();
        config.hide_shorts = !config.hide_shorts;
        let hide = config.hide_shorts;
        store.set_config(config.clone());
        assert!(should_load_home(&store, previous));
        let generation = begin_home(&mut store, None).unwrap();
        store.set_config(config);
        assert!(!should_load_home(&store, previous));
        finish_home(
            &mut store,
            generation,
            hide,
            None,
            Err(BackendError::Upstream("offline".into())),
        );
        assert!(!store.yt_home_loading);
        assert!(!should_load_home(&store, previous));
        assert!(should_load_home(&store, Some(YtView::Subscriptions)));
    }

    #[test]
    fn watch_a_b_a_rejects_old_mute_and_loop_snapshots() {
        let (_rt, mut store) = test_store();
        store.set_playback(video_snapshot());
        let old = store.yt_watch_generation;
        let mut b = video_snapshot();
        b.current_video.as_mut().unwrap().id = "v2".into();
        store.set_playback(b);
        let mut resumed = video_snapshot();
        resumed.position_ms = 25_000;
        resumed.status = rytm_core::PlaybackStatus::Paused;
        store.set_playback(resumed);
        let mut mute = video_snapshot();
        mute.muted = true;
        let mut repeat = video_snapshot();
        repeat.ab_loop = Some((0, repeat.duration_ms));
        for snapshot in [mute, repeat] {
            if let Some(Ok(snapshot)) = visit_result(&store, old, "v1", Ok(snapshot)) {
                store.set_playback(snapshot);
            }
            assert_eq!(store.playback.position_ms, 25_000);
            assert_eq!(store.playback.status, rytm_core::PlaybackStatus::Paused);
            assert!(!store.playback.muted);
            assert_eq!(store.playback.ab_loop, None);
        }
    }

    #[test]
    fn home_off_on_off_preserves_new_loading_content_and_errors() {
        let (_rt, mut store) = test_store();
        for fail in [false, true] {
            store.reset_yt_home(false);
            let old = begin_home(&mut store, None).unwrap();
            store.reset_yt_home(true);
            let middle = begin_home(&mut store, None).unwrap();
            store.reset_yt_home(false);
            let new = begin_home(&mut store, None).unwrap();
            let stale = |store: &mut AppStore| {
                finish_home(store, old, false, None, Ok(page("old")));
                finish_home(
                    store,
                    old,
                    false,
                    None,
                    Err(BackendError::Upstream("old".into())),
                );
                finish_home(store, middle, true, None, Ok(page("middle")));
            };
            stale(&mut store);
            assert!(store.yt_home_loading);
            assert!(store.yt_home.is_none() && store.toasts.is_empty());
            let result = if fail {
                Err(BackendError::Upstream("new".into()))
            } else {
                Ok(page("new"))
            };
            finish_home(&mut store, new, false, None, result);
            stale(&mut store);
            assert!(!store.yt_home_loading);
            assert_eq!(store.yt_home, (!fail).then(|| page("new")));
            assert_eq!(store.toasts.len(), usize::from(fail));
            if fail {
                assert!(store.toasts[0].message.contains("new"));
            }
        }
    }

    #[test]
    fn continuation_reused_by_a_new_home_cannot_accept_the_old_page() {
        let (_rt, mut store) = test_store();
        store.reset_yt_home(false);
        store.yt_home = Some(page("same"));
        let old = begin_home(&mut store, Some("same")).unwrap();
        store.reset_yt_home(true);
        store.reset_yt_home(false);
        store.yt_home = Some(page("same"));
        assert!(begin_home(&mut store, Some("wrong")).is_none());
        let new = begin_home(&mut store, Some("same")).unwrap();
        finish_home(
            &mut store,
            new,
            false,
            Some("wrong".into()),
            Err(BackendError::Upstream("wrong".into())),
        );
        assert!(store.yt_home_loading && store.toasts.is_empty());
        finish_home(&mut store, old, false, Some("same".into()), Ok(page("old")));
        assert!(store.yt_home_loading);
        assert_eq!(store.yt_home, Some(page("same")));
        finish_home(
            &mut store,
            new,
            false,
            Some("same".into()),
            Ok(page("next")),
        );
        finish_home(
            &mut store,
            old,
            false,
            Some("same".into()),
            Err(BackendError::Upstream("old".into())),
        );
        assert_eq!(store.yt_home, Some(page("next")));
        assert!(!store.yt_home_loading && store.toasts.is_empty());
    }

    #[test]
    fn watch_a_b_a_rejects_old_streams_and_errors_before_and_after_completion() {
        let (_rt, mut store) = test_store();
        let mut ui = CinemaState::default();
        let mut b = video_snapshot();
        b.current_video.as_mut().unwrap().id = "v2".into();
        store.set_playback(video_snapshot());
        let old = store.yt_watch_generation;
        store.set_playback(b);
        store.set_playback(video_snapshot());
        let new = store.yt_watch_generation;
        store.set_playback(video_snapshot());
        let deliver = |store: &mut AppStore, ui: &mut CinemaState, generation, result| {
            if let Some(result) = visit_result(store, generation, "v1", result) {
                finish_streams(store, ui, result);
            }
        };
        let streams = |expires_in_secs| VideoStreamCatalog {
            video_id: "v1".into(),
            expires_in_secs,
            ..Default::default()
        };
        for fail in [false, true] {
            store.yt_watch_loading = true;
            store.yt_streams = None;
            ui.streams_error = None;
            for pending in [true, false] {
                deliver(&mut store, &mut ui, old, Ok(streams(1)));
                deliver(
                    &mut store,
                    &mut ui,
                    old,
                    Err(BackendError::Upstream("old".into())),
                );
                assert_eq!(store.yt_watch_loading, pending);
                assert_eq!(store.yt_streams, (!pending && !fail).then(|| streams(2)));
                assert_eq!(
                    ui.streams_error.as_deref(),
                    (!pending && fail).then_some("new")
                );
                if pending {
                    let result = if fail {
                        Err(BackendError::Upstream("new".into()))
                    } else {
                        Ok(streams(2))
                    };
                    deliver(&mut store, &mut ui, new, result);
                }
            }
        }
        store.begin_watch_visit();
        assert!(visit_result(&store, new, "v1", Ok(video_snapshot())).is_none());
    }
}

#[cfg(test)]
mod interaction_tests {
    use super::*;

    #[test]
    fn embed_code_keeps_youtube_id_and_cannot_add_attributes() {
        let code = embed_code("aB_-0123456");
        assert!(code.contains(r#"src="https://www.youtube.com/embed/aB_-0123456""#));
        assert!(code.ends_with("allowfullscreen></iframe>"));
        assert!(!embed_code(r#"x" onload="alert(1)"#).contains(" onload="));
    }

    #[test]
    fn debug_json_contains_video_metrics_without_stream_credentials() {
        let telemetry = VideoTelemetry {
            decoder_label: "FFmpeg",
            backend_kind: VideoBackendKind::FfmpegNative,
            frame_pts_ms: Some(123),
            source_width: Some(1920),
            source_fps: Some(60),
            source_mime: Some("video/mp4".into()),
            ..Default::default()
        };
        let text = debug_info("test", &telemetry, (800.0, 450.0), 127, 1.5, 0.5, true);
        let data: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(data["video_id"], "test");
        assert_eq!(data["frame"]["pts_ms"], 123);
        assert_eq!(data["source"]["fps"], 60);
        assert_eq!(data["source"]["mime"], "video/mp4");
        assert_eq!(data["viewport"]["width"], 800.0);
        assert_eq!(data["muted"], true);
        assert!(data["source"]["height"].is_null());
        assert!(!text.contains("url") && !text.contains("token"));
    }

    #[test]
    fn debug_json_prints_rate_and_volume_as_the_user_set_them() {
        let text = debug_info(
            "test",
            &VideoTelemetry::default(),
            (0.0, 0.0),
            0,
            1.15,
            0.55,
            false,
        );
        assert!(text.contains(r#""playback_rate":1.15,"#), "{text}");
        assert!(text.contains(r#""volume":0.55,"#), "{text}");
    }

    #[test]
    fn the_right_click_menu_follows_youtube_and_puts_the_app_entry_last() {
        use ContextAction::*;
        assert_eq!(
            CONTEXT_ACTIONS,
            [Loop, Mini, Link, TimedLink, Embed, Debug, Stats, Music]
        );
    }

    #[test]
    fn the_controls_hide_three_seconds_after_the_last_input_once_the_video_started() {
        let mut hud = Hud::default();
        let now = Instant::now();
        let later = now + Duration::from_millis(3000);
        assert!(!hud.idle(later, true, false));
        hud.last_activity = Some(now);
        assert!(!hud.idle(later - Duration::from_millis(1), true, false));
        assert!(hud.idle(later, true, false));
        // Not before the first play or after the end, and not during a menu, a drag or a press.
        assert!(!hud.idle(later, false, false));
        assert!(!hud.idle(later, true, true));
        hud.hovered = true;
        assert!(!hud.idle(later, true, false));
        hud.hidden = true;
        assert!(hud.wake());
        assert!(!hud.hidden);
    }

    #[test]
    fn hiding_the_controls_ends_a_stale_hover_and_waking_them_is_reported_once() {
        let mut ui = CinemaState::default();
        ui.hud.hovered = true;
        ui.hide_controls(false);
        assert!(ui.hud.hidden && !ui.hud.hovered && !ui.pointer_hidden);
        assert!(ui.wake());
        assert!(!ui.wake());
    }

    fn video(id: &str) -> VideoItem {
        VideoItem {
            id: id.into(),
            title: String::new(),
            channel: String::new(),
            channel_id: None,
            channel_avatar: None,
            duration_ms: 100,
            view_count_text: None,
            published_text: None,
            thumbnail_url: String::new(),
            description: None,
            is_short: false,
            chapters: Vec::new(),
        }
    }

    #[test]
    fn a_menu_takes_back_a_click_and_only_the_bezel_of_that_click() {
        let start = Instant::now();
        let click = |ui: &mut CinemaState, serial| {
            ui.pointer.press(start, (10.0, 10.0), serial, 1);
            let Some(Click::Armed { generation, due }) = ui.pointer.release(start).click else {
                panic!("a click arms the toggle");
            };
            ui.click_bezel = Some(ui.feedback.show_bezel(Some(BezelIcon::Pause), None));
            (generation, due)
        };
        let mut ui = CinemaState::default();
        let (generation, due) = click(&mut ui, 1);
        assert!(ui.take_back_click());
        assert!(ui.feedback.bezel().is_none());
        assert!(!ui.pointer.fire_toggle(generation, due));
        assert!(!ui.take_back_click());

        // A key pressed after the click shows its own bezel, which stays.
        let (generation, due) = click(&mut ui, 2);
        ui.feedback
            .show_bezel(Some(BezelIcon::Volume), Some("95%".into()));
        assert!(!ui.take_back_click());
        assert_eq!(
            ui.feedback.bezel().and_then(|bezel| bezel.icon),
            Some(BezelIcon::Volume)
        );
        assert!(!ui.pointer.fire_toggle(generation, due));
    }

    #[test]
    fn a_click_toggles_only_the_video_it_was_made_on_and_not_under_a_menu() {
        assert!(click_still_applies(Some("a"), Some("a"), false));
        assert!(!click_still_applies(Some("a"), Some("b"), false));
        assert!(!click_still_applies(Some("a"), None, false));
        assert!(!click_still_applies(None, None, false));
        assert!(!click_still_applies(Some("a"), Some("a"), true));
    }

    #[test]
    fn the_drawer_of_related_videos_takes_a_click_back_like_a_menu() {
        let start = Instant::now();
        let mut ui = CinemaState::default();
        ui.pointer.press(start, (10.0, 10.0), 1, 1);
        let Some(Click::Armed { generation, due }) = ui.pointer.release(start).click else {
            panic!("a click arms the toggle");
        };
        ui.click_bezel = Some(ui.feedback.show_bezel(Some(BezelIcon::Pause), None));
        assert!(!ui.covers_video());
        // The wheel turns down 60 ms after the click.
        ui.open_drawer();
        assert!(ui.drawer_open && ui.covers_video());
        assert!(ui.feedback.bezel().is_none());
        assert!(!ui.pointer.fire_toggle(generation, due));
        // The timer of a click asks once more when it fires.
        assert!(!click_still_applies(
            Some("a"),
            Some("a"),
            ui.covers_video()
        ));
        // The next press on the video puts the drawer away and is not a click.
        assert!(ui.uncover_video());
        assert!(!ui.drawer_open && !ui.covers_video());
        assert!(!ui.uncover_video());
    }

    #[test]
    fn a_speed_drag_ends_with_its_menu_and_stops_holding_the_controls() {
        let mut ui = CinemaState::default();
        assert!(!ui.drag_speed(true), "no page, nothing to drag");
        ui.menu = Some(Menu::Settings(SPEED_PAGE));
        assert!(ui.drag_speed(true));
        assert!(ui.dragging_speed() && ui.busy(false));
        assert!(!ui.drag_speed(true));
        // Escape closes the menu while the button is still down.
        ui.menu = None;
        assert!(!ui.dragging_speed() && !ui.busy(false));
        assert!(!ui.drag_speed(false), "the release finds nothing to end");

        // Another video closes the menu too, and the page opens at rest the next time.
        ui.menu = Some(Menu::Settings(SPEED_PAGE));
        assert!(ui.drag_speed(true));
        ui.change_video(Some("next".into()));
        assert!(ui.menu.is_none() && !ui.busy(false));
        ui.menu = Some(Menu::Settings(SPEED_PAGE));
        assert!(!ui.dragging_speed());
        assert!(ui.drag_speed(true) && ui.drag_speed(false));
    }

    #[test]
    fn a_held_space_or_button_keeps_the_controls_up_until_it_is_released() {
        let now = Instant::now();
        let later = now + Duration::from_secs(5);
        let mut ui = CinemaState::default();
        ui.hud.last_activity = Some(now);
        assert!(ui.hud.idle(later, true, ui.busy(false)));
        ui.space.press(now, None);
        assert!(!ui.hud.idle(later, true, ui.busy(false)));
        ui.space.release();
        assert!(ui.hud.idle(later, true, ui.busy(false)));
        ui.pointer.press(now, (10.0, 10.0), 1, 1);
        assert!(!ui.hud.idle(later, true, ui.busy(false)));
        ui.pointer.release(now);
        assert!(ui.hud.idle(later, true, ui.busy(false)));
        assert!(!ui.hud.idle(later, true, ui.busy(true)));
    }

    #[test]
    fn a_new_video_starts_its_seek_total_from_zero_and_keeps_the_bezel_of_its_key() {
        let mut ui = CinemaState::default();
        ui.feedback.show_seek(Side::Forward, 5);
        ui.feedback.show_seek(Side::Forward, 5);
        ui.feedback.show_bezel(Some(BezelIcon::Next), None);
        ui.change_video(Some("b".into()));
        assert!(ui.feedback.seek().is_none());
        ui.feedback.show_seek(Side::Forward, 5);
        assert_eq!(
            ui.feedback.seek().map(|seek| seek.text()).as_deref(),
            Some("+ 5")
        );
        assert_eq!(
            ui.feedback.bezel().and_then(|bezel| bezel.icon),
            Some(BezelIcon::Next)
        );
        assert_eq!(ui.video_id.as_deref(), Some("b"));
        // Leaving the page takes the bezel too.
        ui.change_video(None);
        assert!(ui.feedback.bezel().is_none() && ui.feedback.seek().is_none());
    }

    #[test]
    fn a_hold_that_ends_on_another_video_does_not_pause_it() {
        use rytm_server::MockBackend;

        let held = Held {
            saved_rate: 1.0,
            was_paused: true,
        };
        assert!(repause(held, Some("a"), Some("a"), false));
        assert!(!repause(held, Some("a"), Some("b"), false));
        assert!(!repause(held, Some("a"), None, false));
        assert!(!repause(held, None, None, false));
        assert!(!repause(held, Some("a"), Some("a"), true));
        let was_playing = Held {
            was_paused: false,
            ..held
        };
        assert!(!repause(was_playing, Some("a"), Some("a"), false));

        // The pause of a hold on A reaches the player after B has started.
        let runtime = tokio::runtime::Runtime::new().expect("a runtime");
        let backend = MockBackend::new(std::env::temp_dir());
        let play = |id: &str| {
            let request = PlayRequest {
                axis: Some(AppAxis::YouTube),
                video: Some(video(id)),
                ..Default::default()
            };
            runtime
                .block_on(backend.play(request))
                .expect("the mock backend plays any video")
        };
        play("a");
        play("b");
        let late = runtime
            .block_on(backend.pause_video("a".into()))
            .expect("a snapshot");
        assert_eq!(late.status, PlaybackStatus::Playing);
        assert_eq!(
            late.current_video.map(|video| video.id).as_deref(),
            Some("b")
        );
        // The same pause still stops the video it was meant for.
        let paused = runtime
            .block_on(backend.pause_video("b".into()))
            .expect("a snapshot");
        assert_eq!(paused.status, PlaybackStatus::Paused);
    }

    #[test]
    fn a_space_release_away_from_the_player_ends_a_hold_but_is_not_a_tap() {
        let held = Held {
            saved_rate: 1.25,
            was_paused: true,
        };
        assert_eq!(space_up(Released::Click, true), Released::Click);
        assert_eq!(space_up(Released::Click, false), Released::Nothing);
        for on_player in [true, false] {
            assert_eq!(
                space_up(Released::HoldEnded(held), on_player),
                Released::HoldEnded(held)
            );
        }
    }

    #[test]
    fn a_space_press_ends_when_tab_moves_the_keyboard_to_a_button() {
        use crate::app::KeyFocus;

        let on_window = KeyFocus {
            text_input: false,
            window: true,
            own_control: false,
        };
        // Tab moved the focus to a button of the page. It is no text field, and it keeps
        // Space for itself.
        let on_button = KeyFocus {
            window: false,
            ..on_window
        };
        let on_dock_control = KeyFocus {
            own_control: true,
            ..on_button
        };
        let typing = KeyFocus {
            text_input: true,
            ..on_window
        };
        assert!(on_window.takes_shortcuts() && on_dock_control.takes_shortcuts());
        assert!(!on_button.takes_shortcuts() && !typing.takes_shortcuts());

        // Released there, the short press is not a tap on the video.
        assert_eq!(
            space_up(Released::Click, on_button.takes_shortcuts()),
            Released::Nothing
        );
        assert_eq!(
            space_up(Released::Click, on_window.takes_shortcuts()),
            Released::Click
        );
        // Held on there, the press is dropped with the focus and cannot become the 2x hold.
        let start = Instant::now();
        let mut ui = CinemaState::default();
        let (generation, _) = ui.space.press(start, None);
        assert_eq!(ui.space.cancel(), None);
        assert!(
            !ui.space
                .hold(generation, start + gesture::HOLD_DELAY, 1.0, false)
        );
        assert_eq!(ui.space.release(), Released::Nothing);
    }

    #[test]
    fn what_floats_over_the_fullscreen_video_clears_a_control_bar_that_wraps() {
        // Before the first layout, and with the usual single row: the 27 px timeline, the
        // 54 px row, 8 px of padding and the border.
        assert_eq!(controls_reserve(None), 104.0);
        assert_eq!(controls_reserve(Some(90.0)), 104.0);
        // 1024 px wide with the 340 px translation panel open, the groups of 48 px buttons
        // wrap onto two rows.
        let wrapped = 27.0 + 48.0 + 8.0 + 48.0 + 8.0 + 1.0;
        assert!(wrapped > FLOATING_CONTROLS_HEIGHT);
        for bar in [wrapped, wrapped + 56.0] {
            assert!(controls_reserve(Some(bar)) > bar, "{bar}");
        }
    }

    #[test]
    fn fullscreen_controls_are_one_and_a_half_times_the_regular_ones() {
        let big = ControlSize::of(WatchLayout::Fullscreen);
        assert_eq!(big.px(36.0), px(54.0));
        assert_eq!(big.rail(), volume::RailSize::Big);
        for layout in [WatchLayout::Default, WatchLayout::Theater] {
            let regular = ControlSize::of(layout);
            assert_eq!(regular.px(36.0), px(36.0));
            assert_eq!(regular.text(), gpui::rems(0.75));
            assert_eq!(regular.rail(), volume::RailSize::Regular);
        }
    }

    #[test]
    fn history_keeps_the_last_thirty_distinct_transitions() {
        let mut ui = CinemaState::default();
        for i in 0..35 {
            let video = VideoItem {
                id: i.to_string(),
                title: String::new(),
                channel: String::new(),
                channel_id: None,
                channel_avatar: None,
                duration_ms: 100,
                view_count_text: None,
                published_text: None,
                thumbnail_url: String::new(),
                description: None,
                is_short: false,
                chapters: Vec::new(),
            };
            ui.remember(&video);
            ui.remember(&video);
        }
        assert_eq!(ui.watch_history.len(), 30);
        assert_eq!(ui.watch_history[0].id, "5");
        assert_eq!(ui.watch_history.pop().unwrap().id, "34");
        assert_eq!(ui.watch_history.pop().unwrap().id, "33");
    }

    #[test]
    fn a_video_has_ended_only_when_it_stopped_at_its_full_length() {
        let mut playback = rytm_core::PlaybackSnapshot {
            status: PlaybackStatus::Stopped,
            duration_ms: 1234,
            position_ms: 1234,
            ..Default::default()
        };
        assert!(reached_eof(&playback));
        playback.status = PlaybackStatus::Paused;
        assert!(!reached_eof(&playback));
        playback.status = PlaybackStatus::Playing;
        assert!(!reached_eof(&playback));
        playback.status = PlaybackStatus::Stopped;
        playback.position_ms = 1233;
        assert!(!reached_eof(&playback));
        playback.duration_ms = 0;
        assert!(!reached_eof(&playback));
    }

    #[test]
    fn caption_text_scales_from_half_to_four_times_its_normal_height() {
        assert_eq!(
            CinemaPreferences::CAPTION_SIZES.map(caption_pixels),
            [9.0, 13.5, 18.0, 27.0, 36.0, 54.0, 72.0]
        );
        assert_eq!(caption_pixels(110), 18.0);
    }

    #[test]
    fn preset_chips_read_like_youtube() {
        assert_eq!(
            keys::SPEED_PRESETS.map(preset_label),
            ["1.0", "1.25", "1.5", "2.0", "3.0"]
        );
    }

    #[test]
    fn the_ambient_glow_takes_the_average_colour_of_the_frame() {
        // Left half pure blue, right half pure red, in BGRA.
        let (width, height) = (16usize, 12usize);
        let mut frame = Vec::with_capacity(width * height * 4);
        for _ in 0..height {
            for x in 0..width {
                frame.extend(if x < width / 2 {
                    [255, 0, 0, 255]
                } else {
                    [0, 0, 255, 255]
                });
            }
        }
        assert_eq!(ambient_color(&frame, 16, 12), Some(0x7f007f));
        assert_eq!(ambient_color(&frame, 16, 13), None);
        assert_eq!(ambient_color(&[], 0, 0), None);
    }

    #[test]
    fn the_picture_is_centred_in_the_stage_with_bars_on_the_longer_side() {
        let rounded = |stage, frame| {
            contain_rect(stage, frame).map(|(x, y, w, h)| [x, y, w, h].map(f32::round))
        };
        assert_eq!(
            rounded((1000.0, 450.0), (1920, 1080)),
            Some([100.0, 0.0, 800.0, 450.0])
        );
        assert_eq!(
            rounded((800.0, 600.0), (1920, 1080)),
            Some([0.0, 75.0, 800.0, 450.0])
        );
        assert_eq!(contain_rect((0.0, 450.0), (1920, 1080)), None);
        assert_eq!(contain_rect((800.0, 450.0), (0, 1080)), None);
    }

    #[test]
    fn the_wheel_pulls_related_videos_up_and_puts_them_away_from_the_top() {
        assert!(drawer_after_wheel(false, true, true));
        assert!(drawer_after_wheel(true, true, false));
        // Scrolling back up inside the list keeps it open until its top is reached.
        assert!(drawer_after_wheel(true, false, false));
        assert!(!drawer_after_wheel(true, false, true));
        assert!(!drawer_after_wheel(false, false, true));

        let turn = |y: f32| {
            wheel_down(&gpui::ScrollEvent {
                delta: gpui::ScrollDelta::Lines(gpui::point(0.0, y)),
                ..Default::default()
            })
        };
        assert_eq!(turn(-3.0), Some(true));
        assert_eq!(turn(3.0), Some(false));
        assert_eq!(turn(0.0), None);
        let swipe = gpui::ScrollEvent {
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(40.0), px(-12.0))),
            ..Default::default()
        };
        assert_eq!(wheel_down(&swipe), Some(true));
    }

    #[test]
    fn related_videos_cover_an_ended_video_and_open_as_a_drawer_only_in_fullscreen() {
        assert_eq!(more_videos(true, false, false), Some(MoreVideos::Endscreen));
        assert_eq!(more_videos(true, true, true), Some(MoreVideos::Endscreen));
        assert_eq!(more_videos(false, true, true), Some(MoreVideos::Drawer));
        assert_eq!(more_videos(false, true, false), None);
        assert_eq!(more_videos(false, false, true), None);
    }

    #[test]
    fn the_chapter_chord_is_ctrl_with_an_arrow_and_nothing_else() {
        let chord = |control, shift, alt| gpui::Modifiers {
            control,
            shift,
            alt,
            ..Default::default()
        };
        let (primary, other) = if cfg!(target_os = "macos") {
            (chord(false, false, true), chord(true, false, false))
        } else {
            (chord(true, false, false), chord(false, false, true))
        };
        assert!(is_chapter_chord("left", primary));
        assert!(is_chapter_chord("right", primary));
        assert!(!is_chapter_chord("up", primary));
        assert!(!is_chapter_chord("left", other));
        assert!(!is_chapter_chord("left", chord(false, true, false)));
        assert!(!is_chapter_chord("left", chord(true, true, false)));
        assert!(!is_chapter_chord("left", chord(false, false, false)));
    }
}

#[cfg(test)]
mod watch_view_tests {
    use super::{
        ENGINE_MESSAGES_JA, EngineLoadKey, VideoBackendKind, chapter_at, engine_message,
        published_label, views_label,
    };

    #[test]
    fn a_synchronous_startup_failure_waits_for_retry_or_changed_inputs() {
        let failed = EngineLoadKey {
            video_id: "video".into(),
            quality: "auto".into(),
            itag: Some(137),
            proxy_available: true,
            decoder: VideoBackendKind::Stub,
        };
        assert!(failed.needs_load(None, false, false));
        for _ in 0..5 {
            assert!(!failed.needs_load(Some(&failed), false, true));
        }
        let changed = EngineLoadKey {
            video_id: failed.video_id.clone(),
            quality: failed.quality.clone(),
            decoder: VideoBackendKind::FfmpegNative,
            ..failed
        };
        assert!(changed.needs_load(Some(&failed), false, true));
        assert!(!changed.needs_load(Some(&failed), true, false));
        assert!(failed.needs_load(None, false, true));
        assert!(failed.needs_load(Some(&failed), false, false));
    }
    use crate::i18n::Locale;
    use rytm_core::Chapter;

    #[test]
    fn iso_upload_days_read_naturally_in_both_locales() {
        assert_eq!(published_label(Locale::Ja, "2020-01-02"), "2020年1月2日");
        assert_eq!(published_label(Locale::En, "2020-01-02"), "Jan 2, 2020");
        assert_eq!(
            published_label(Locale::Ja, "2024-05-12T03:00:11-07:00"),
            "2024年5月12日"
        );
        assert_eq!(published_label(Locale::En, "2 days ago"), "2 days ago");
        assert_eq!(published_label(Locale::Ja, "3 年前"), "3 年前");
        assert_eq!(published_label(Locale::En, "2024-13-01"), "2024-13-01");
        assert_eq!(published_label(Locale::En, "2024-05-123"), "2024-05-123");
    }

    #[test]
    fn bare_view_counts_are_grouped_and_labelled() {
        assert_eq!(views_label(Locale::Ja, "123456"), "123,456 回視聴");
        assert_eq!(views_label(Locale::En, "1234567"), "1,234,567 views");
        assert_eq!(views_label(Locale::En, "999"), "999 views");
        assert_eq!(views_label(Locale::En, "1"), "1 view");
        assert_eq!(views_label(Locale::En, "1.2M views"), "1.2M views");
        assert_eq!(views_label(Locale::Ja, "+12"), "+12");
    }

    #[test]
    fn chapter_at_finds_the_chapter_playing_at_a_position() {
        let chapter = |title: &str, start_ms| Chapter {
            title: title.into(),
            start_ms,
            end_ms: None,
            thumbnail_url: None,
        };
        let chapters = [
            chapter("Main", 60_000),
            chapter("Intro", 0),
            chapter("Outro", 90_000),
        ];
        let title_at =
            |position| chapter_at(&chapters, position).map(|chapter| chapter.title.as_str());
        assert_eq!(title_at(0), Some("Intro"));
        assert_eq!(title_at(59_999), Some("Intro"));
        assert_eq!(title_at(60_000), Some("Main"));
        assert_eq!(title_at(600_000), Some("Outro"));
        assert_eq!(chapter_at(&chapters[..1], 1_000), None);
    }

    #[test]
    fn engine_status_lines_are_japanese_in_the_japanese_ui() {
        assert_eq!(
            engine_message(Locale::Ja, "Buffering video…"),
            "映像をバッファ中…"
        );
        assert_eq!(
            engine_message(Locale::En, "Buffering video…"),
            "Buffering video…"
        );
        assert_eq!(
            engine_message(Locale::Ja, "backend error: 503"),
            "backend error: 503"
        );
    }

    #[test]
    fn every_translated_engine_status_is_still_emitted_by_the_video_engine() {
        let engine = include_str!("../video.rs");
        for (english, _) in ENGINE_MESSAGES_JA {
            assert!(
                engine.contains(&format!("\"{english}\"")),
                "video.rs no longer reports {english:?}; update ENGINE_MESSAGES_JA"
            );
        }
    }
}

#[cfg(test)]
mod watch_key_tests {
    use super::{Locale, caption_language, shelf_title};
    use rytm_core::CaptionTrack;

    #[test]
    fn fallback_titles_follow_the_ui_language_without_reloading_the_feed() {
        for key in ["Music Live & 4K", "Acoustic Sessions", "Tech Documentaries"] {
            assert_ne!(shelf_title(key, Locale::Ja), key);
            assert_eq!(shelf_title(key, Locale::En), key);
        }
        assert_eq!(shelf_title("My channel", Locale::Ja), "My channel");
    }

    #[test]
    fn caption_shortcut_prefers_localized_human_tracks_with_regional_codes() {
        let tracks = [
            CaptionTrack::default(),
            CaptionTrack {
                lang_code: "en".into(),
                ..Default::default()
            },
            CaptionTrack {
                lang_code: "ja".into(),
                is_asr: true,
                ..Default::default()
            },
            CaptionTrack {
                lang_code: "ja-JP".into(),
                ..Default::default()
            },
        ];
        assert_eq!(caption_language(&tracks, "ja"), Some("ja-JP"));
        assert_eq!(caption_language(&tracks[..3], "ja"), Some("ja"));
        assert_eq!(caption_language(&tracks, "en"), Some("en"));
        assert_eq!(caption_language(&tracks[..1], "en"), None);
    }
}
