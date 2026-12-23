//! The volume rail shared by the Music dock and the YouTube cinema controls.
//!
//! A click, a drag and a wheel notch each become an [`Intent`]. [`Relay`] keeps one `set_volume`
//! call in flight and folds everything that arrives meanwhile into a single queued wish, so the
//! backend ends on the last value the user chose and a late reply cannot reorder it. While a wish
//! is unconfirmed the rail shows the wish ([`Shown`]) instead of the snapshot, which may still
//! describe an older value.

use std::{
    fmt,
    time::{Duration, Instant},
};

use gpui::{
    App, Bounds, Context, CursorStyle, DispatchPhase, Global, Hitbox, HitboxBehavior, Hsla,
    IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Rgba,
    ScrollDelta, ScrollEvent, ScrollSource, SharedString, StrikethroughStyle, Styled, TextAlign,
    TextRun, TouchPhase, WeakEntity, Window, canvas, point, px, rgb, size,
};
use rytm_core::PlaybackSnapshot;

use super::dock::rounded_quad;
use crate::{app::UltraFastApp, icons::IconName, theme::RytmThemePalette};

/// A call that never answers must not freeze the rail for good.
const STALL: Duration = Duration::from_secs(5);
/// A pause this long ends a wheel gesture, so a stray fraction of a notch is not kept for later.
const WHEEL_IDLE: Duration = Duration::from_millis(400);
/// More than this in one event is a driver burst or inertia, not a deliberate spin.
const MAX_STEPS_PER_EVENT: i32 = 5;
/// Trackpads report distance. A swipe about this long counts as one wheel notch.
const PIXELS_PER_NOTCH: f32 = 48.0;

const RAIL_W: f32 = 76.0;
const COMPACT_RAIL_W: f32 = 60.0;
pub(crate) const DOCK_RAIL_W: f32 = 88.0;
const RAIL_H: f32 = 22.0;
const TRACK_H: f32 = 4.0;
const KNOB_REST: f32 = 8.0;
const KNOB_HOT: f32 = 11.0;
/// Half the larger knob, so the knob centre can sit under the pointer at 0% and at 100%.
const KNOB_PAD: f32 = KNOB_HOT / 2.0;
const LABEL_GAP: f32 = 6.0;
const LABEL_W: f32 = 32.0;
const CANVAS_WIDTH: f32 = RAIL_W + LABEL_GAP + LABEL_W;
const LABEL_SIZE: f32 = 12.0;
const LABEL_LINE: f32 = 14.0;

/// Whole percent: the unit the user reads and the wheel steps in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Percent(u8);

impl Percent {
    const MIN: Self = Self(0);
    const HALF: Self = Self(50);

    fn from_ratio(ratio: f32) -> Self {
        if ratio.is_finite() {
            Self((ratio.clamp(0.0, 1.0) * 100.0).round() as u8)
        } else {
            Self::MIN
        }
    }

    fn ratio(self) -> f32 {
        f32::from(self.0) / 100.0
    }

    fn stepped(self, steps: i32) -> Self {
        Self(i32::from(self.0).saturating_add(steps).clamp(0, 100) as u8)
    }
}

impl fmt::Display for Percent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}%", self.0)
    }
}

/// What the user asked of the backend.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Intent {
    level: Percent,
    /// A click or drag also lifts the mute. The wheel never does.
    unmute: bool,
}

impl Intent {
    /// Folds an earlier wish into this one: the level of the newer wish wins, an unmute is kept.
    fn after(self, earlier: Option<Self>) -> Self {
        Self {
            unmute: self.unmute || earlier.is_some_and(|earlier| earlier.unmute),
            ..self
        }
    }

    /// The `set_volume(volume, muted, rate)` arguments. Only a click or drag speaks for the mute
    /// flag; for the wheel it stays whatever the backend has.
    fn arguments(self) -> (Option<f32>, Option<bool>, Option<f32>) {
        (Some(self.level.ratio()), self.unmute.then_some(false), None)
    }
}

/// What the rail and the volume icons show right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Shown {
    level: Percent,
    muted: bool,
}

impl Shown {
    fn of(pb: &PlaybackSnapshot) -> Self {
        Self {
            level: Percent::from_ratio(pb.volume),
            muted: pb.muted,
        }
    }

    /// Nothing reaches the speakers: muted, or turned all the way down.
    pub(crate) fn silent(self) -> bool {
        self.muted || self.level == Percent::MIN
    }

    pub(crate) fn percent(self) -> u8 {
        self.level.0
    }

    pub(crate) fn is_muted(self) -> bool {
        self.muted
    }
}

pub(crate) fn icon_for(shown: Shown) -> IconName {
    if shown.silent() {
        IconName::VolumeX
    } else if shown.level < Percent::HALF {
        IconName::Volume1
    } else {
        IconName::Volume2
    }
}

/// One `set_volume` call to make. `epoch` tells its reply apart from the replies of calls given
/// up on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Dispatch {
    epoch: u64,
    intent: Intent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Landed {
    /// The reply belongs to a call that was given up on.
    Stale,
    /// Wishes arrived while the call was out. This one carries the newest.
    Next(Dispatch),
    Idle,
}

#[derive(Clone, Copy)]
struct Flight {
    epoch: u64,
    intent: Intent,
    since: Instant,
}

/// Single flight, newest wish wins.
#[derive(Default)]
struct Relay {
    flight: Option<Flight>,
    queued: Option<Intent>,
    epoch: u64,
}

impl Relay {
    /// Records the newest wish. A call is returned only when none is out.
    fn submit(&mut self, intent: Intent, now: Instant) -> Option<Dispatch> {
        let abandoned = self
            .flight
            .take_if(|flight| now.saturating_duration_since(flight.since) >= STALL);
        let intent = intent
            .after(self.queued)
            .after(abandoned.map(|flight| flight.intent));
        if self.flight.is_some() {
            self.queued = Some(intent);
            return None;
        }
        self.queued = None;
        Some(self.start(intent, now))
    }

    /// Takes the reply of call `epoch`, failed or not, and hands out the next call if a wish
    /// is waiting.
    fn land(&mut self, epoch: u64, now: Instant) -> Landed {
        if !self.flight.is_some_and(|flight| flight.epoch == epoch) {
            return Landed::Stale;
        }
        self.flight = None;
        match self.queued.take() {
            Some(next) => Landed::Next(self.start(next, now)),
            None => Landed::Idle,
        }
    }

    fn start(&mut self, intent: Intent, now: Instant) -> Dispatch {
        self.epoch += 1;
        self.flight = Some(Flight {
            epoch: self.epoch,
            intent,
            since: now,
        });
        Dispatch {
            epoch: self.epoch,
            intent,
        }
    }

    fn wish(&self) -> Option<Intent> {
        self.queued.or(self.flight.map(|flight| flight.intent))
    }

    fn unmuting(&self) -> bool {
        self.queued.is_some_and(|intent| intent.unmute)
            || self.flight.is_some_and(|flight| flight.intent.unmute)
    }

    /// The snapshot's values, unless a wish the backend has not confirmed yet overrules them.
    fn shown(&self, volume: f32, muted: bool) -> Shown {
        match self.wish() {
            Some(wish) => Shown {
                level: wish.level,
                muted: muted && !self.unmuting(),
            },
            None => Shown {
                level: Percent::from_ratio(volume),
                muted,
            },
        }
    }
}

/// How far one wheel notch moves the level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WheelStep {
    /// 1%, for the Music dock and the mini player.
    Fine,
    /// 10%, as on the YouTube volume control.
    Coarse,
}

impl WheelStep {
    fn percent(self) -> i32 {
        match self {
            Self::Fine => 1,
            Self::Coarse => 10,
        }
    }

    /// YouTube's control keeps moving the stored level while muted. The Music rail stands still,
    /// so scrolling past it cannot change what the next unmute brings back.
    fn moves_while_muted(self) -> bool {
        self == Self::Coarse
    }
}

/// How large the rail is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RailSize {
    /// For a row without room to spare. The level shows above the rail instead of beside it.
    Compact,
    /// For the dock and the mini player, longer. The level shows above it too, so the row ends
    /// where the rail ends.
    Dock,
    Regular,
    /// One and a half times, beside the large controls of a fullscreen video.
    Big,
}

impl RailSize {
    fn scale(self) -> f32 {
        match self {
            Self::Compact | Self::Dock | Self::Regular => 1.0,
            Self::Big => 1.5,
        }
    }

    /// Length of the rail before it is scaled.
    fn rail(self) -> f32 {
        match self {
            Self::Compact => COMPACT_RAIL_W,
            Self::Dock => DOCK_RAIL_W,
            Self::Regular | Self::Big => RAIL_W,
        }
    }

    /// Width a row needs for the rail and its level.
    pub(crate) fn width(self) -> f32 {
        match self {
            Self::Compact | Self::Dock => self.rail(),
            Self::Regular | Self::Big => CANVAS_WIDTH * self.scale(),
        }
    }

    /// Pointer offset from the rail's left edge to the percent under the knob centre.
    fn percent_at(self, offset: f32) -> Percent {
        Percent::from_ratio((offset / self.scale() - KNOB_PAD) / (self.rail() - 2.0 * KNOB_PAD))
    }

    /// The knob centre before scaling.
    fn knob_offset(self, level: Percent) -> f32 {
        KNOB_PAD + level.ratio() * (self.rail() - 2.0 * KNOB_PAD)
    }
}

/// Turns scroll events into whole 1% steps. A wheel notch is `step` however many lines the
/// system setting makes of it. Anything finer adds up until it is a whole percent.
#[derive(Default)]
struct Wheel {
    carry: f32,
    last: Option<Instant>,
}

impl Wheel {
    /// Whole steps this event completes, positive for up.
    fn feed(
        &mut self,
        event: &ScrollEvent,
        lines_per_notch: f32,
        step: WheelStep,
        now: Instant,
    ) -> i32 {
        if event.source != ScrollSource::Pointer {
            return 0;
        }
        let per_notch = step.percent();
        let notches = match event.delta {
            ScrollDelta::Lines(lines) => lines.y / lines_per_notch,
            ScrollDelta::Pixels(distance) => f32::from(distance.y) / PIXELS_PER_NOTCH,
        } * per_notch as f32;
        let paused = self
            .last
            .is_some_and(|last| now.saturating_duration_since(last) > WHEEL_IDLE);
        let reversed = notches * self.carry < 0.0;
        if paused || reversed || event.touch_phase == TouchPhase::Started {
            self.carry = 0.0;
        }
        if notches.is_finite() && notches != 0.0 {
            self.last = Some(now);
            self.carry += notches;
        }
        let whole = self.carry.trunc();
        self.carry -= whole;
        if matches!(event.touch_phase, TouchPhase::Ended | TouchPhase::Cancelled) {
            self.carry = 0.0;
        }
        // One coarse notch is more steps than the cap and still has to go through whole.
        let most = MAX_STEPS_PER_EVENT.max(per_notch);
        (whole as i32).clamp(-most, most)
    }
}

/// Wheel lines the system turns one notch into. The wheel event arrives already multiplied by
/// this, so dividing it back out leaves exactly one notch.
#[cfg(target_os = "windows")]
fn lines_per_notch() -> f32 {
    use std::ffi::c_void;

    use windows::Win32::UI::WindowsAndMessaging::{
        SPI_GETWHEELSCROLLLINES, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
    };

    let mut lines = 0u32;
    // SAFETY: `lines` outlives the call and is the UINT that SPI_GETWHEELSCROLLLINES fills in.
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GETWHEELSCROLLLINES,
            0,
            Some((&mut lines as *mut u32).cast::<c_void>()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS::default(),
        )
    };
    if read.is_ok() && lines > 0 {
        lines as f32
    } else {
        3.0
    }
}

#[cfg(not(target_os = "windows"))]
fn lines_per_notch() -> f32 {
    1.0
}

/// The wheel moves the level and never lifts a mute.
fn wheel_intent(shown: Shown, steps: i32, wheel: WheelStep) -> Option<Intent> {
    if shown.muted && !wheel.moves_while_muted() {
        return None;
    }
    let level = shown.level.stepped(steps);
    (level != shown.level).then_some(Intent {
        level,
        unmute: false,
    })
}

/// Moves the level by `steps` percent from a key. It leaves the mute alone and also works
/// while muted, so the next unmute comes back at the new level. Returns what the rail shows
/// afterwards.
pub(crate) fn nudge(app: &mut UltraFastApp, steps: i32, cx: &mut Context<UltraFastApp>) -> Shown {
    let shown = shown_for(cx, &app.store.playback);
    let level = shown.level.stepped(steps);
    if level != shown.level {
        send(
            app,
            Intent {
                level,
                unmute: false,
            },
            cx,
        );
    }
    Shown { level, ..shown }
}

fn drag_intent(shown: Shown, level: Percent) -> Option<Intent> {
    (level != shown.level || shown.muted).then_some(Intent {
        level,
        unmute: true,
    })
}

/// What a mouse move means for a rail that may be held.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sweep {
    /// No press began on the rail, so the move is none of its business: a seek dragged across
    /// the rail leaves the volume alone.
    Ignore,
    Drag,
    /// The button went up where this window could not see it.
    Lost,
}

fn sweep(held: bool, left_down: bool) -> Sweep {
    match (held, left_down) {
        (false, _) => Sweep::Ignore,
        (true, true) => Sweep::Drag,
        (true, false) => Sweep::Lost,
    }
}

/// App-wide, because the Music dock and the cinema controls drive the same backend volume.
#[derive(Default)]
struct VolumeControl {
    relay: Relay,
    wheel: Wheel,
    /// A press began on the rail and its release has not been seen. Kept here rather than as a
    /// pointer capture, because a hitbox gets a new id every frame.
    held: bool,
}

impl Global for VolumeControl {}

pub(crate) fn shown_for(cx: &App, pb: &PlaybackSnapshot) -> Shown {
    cx.try_global::<VolumeControl>().map_or_else(
        || Shown::of(pb),
        |control| control.relay.shown(pb.volume, pb.muted),
    )
}

fn is_held(cx: &App) -> bool {
    cx.try_global::<VolumeControl>()
        .is_some_and(|control| control.held)
}

fn set_held(cx: &mut App, held: bool) {
    cx.default_global::<VolumeControl>().held = held;
}

pub(crate) fn cancel_drag(cx: &mut App) {
    if is_held(cx) {
        set_held(cx, false);
    }
}

fn send(app: &mut UltraFastApp, intent: Intent, cx: &mut Context<UltraFastApp>) {
    app.store.playback.volume = intent.level.ratio();
    if intent.unmute {
        app.store.playback.muted = false;
    }
    let call = cx
        .default_global::<VolumeControl>()
        .relay
        .submit(intent, Instant::now());
    if let Some(call) = call {
        launch(app, call, cx);
    }
    cx.notify();
}

fn launch(app: &UltraFastApp, call: Dispatch, cx: &mut Context<UltraFastApp>) {
    let Dispatch { epoch, intent } = call;
    let (volume, muted, rate) = intent.arguments();
    let job = app
        .store
        .spawn_backend(move |backend| async move { backend.set_volume(volume, muted, rate).await });
    cx.spawn(async move |view, cx| {
        let reply = match job.await {
            Ok(Ok(snapshot)) => Ok(snapshot),
            Ok(Err(error)) => Err(error.to_string()),
            Err(error) => Err(error.to_string()),
        };
        let _ = view.update(cx, |app, cx| land(app, epoch, reply, cx));
    })
    .detach();
}

fn land(
    app: &mut UltraFastApp,
    epoch: u64,
    reply: Result<PlaybackSnapshot, String>,
    cx: &mut Context<UltraFastApp>,
) {
    let landed = cx
        .default_global::<VolumeControl>()
        .relay
        .land(epoch, Instant::now());
    match (landed, reply) {
        (Landed::Stale, _) => return,
        (Landed::Next(call), reply) => {
            if let Err(message) = reply {
                app.store.toast("error", message);
            }
            launch(app, call, cx);
        }
        (Landed::Idle, Ok(snapshot)) => app.store.set_playback(snapshot),
        (Landed::Idle, Err(message)) => {
            app.store.toast("error", message);
            app.run_backend(
                |backend| async move { backend.snapshot().await },
                |app, snapshot, _| app.store.set_playback(snapshot),
                cx,
            );
        }
    }
    cx.notify();
}

/// The colours of the rail and how large it is drawn.
struct Look {
    track: Rgba,
    accent: Rgba,
    fg: Rgba,
    muted: Rgba,
    danger: Rgba,
    size: RailSize,
}

pub(crate) fn render_volume_canvas(
    app: &UltraFastApp,
    palette: &RytmThemePalette,
    wheel: WheelStep,
    rail_size: RailSize,
    cx: &Context<UltraFastApp>,
) -> impl IntoElement {
    let shown = shown_for(cx, &app.store.playback);
    let held = is_held(cx);
    let look = Look {
        track: rgb(palette.border),
        accent: rgb(palette.accent),
        fg: rgb(palette.foreground),
        muted: rgb(palette.muted_text),
        danger: rgb(palette.danger),
        size: rail_size,
    };
    let entity = cx.entity().downgrade();

    canvas(
        move |bounds, window, _cx| {
            let length = px(rail_size.rail() * rail_size.scale());
            let rail = Bounds::new(bounds.origin, size(length, bounds.size.height));
            window.insert_hitbox(rail, HitboxBehavior::Normal)
        },
        move |bounds, hitbox, window, cx| {
            paint(bounds, &hitbox, shown, held, &look, window, cx);
            window.set_cursor_style(CursorStyle::PointingHand, &hitbox);
            listen(window, (bounds.origin.x, rail_size), hitbox, wheel, entity);
        },
    )
    .w(px(rail_size.width()))
    .h(px(RAIL_H * rail_size.scale()))
    .flex_none()
}

fn paint(
    bounds: Bounds<Pixels>,
    hitbox: &Hitbox,
    shown: Shown,
    held: bool,
    look: &Look,
    window: &mut Window,
    cx: &mut App,
) {
    // A held rail stays lit when the drag strays off it, so the knob and the readout stay put.
    let hot = held || hitbox.is_hovered(window);
    let scaled = |length: f32| px(length * look.size.scale());
    let left = bounds.origin.x;
    let mid = bounds.origin.y + bounds.size.height * 0.5;
    let level_color = if shown.muted { look.muted } else { look.accent };

    let track = Bounds::new(
        point(left, mid - scaled(TRACK_H * 0.5)),
        size(scaled(look.size.rail()), scaled(TRACK_H)),
    );
    window.paint_quad(rounded_quad(track, scaled(TRACK_H * 0.5), look.track));
    let knob_x = left + scaled(look.size.knob_offset(shown.level));
    if shown.level > Percent::MIN {
        let filled = Bounds::new(track.origin, size(knob_x - left, scaled(TRACK_H)));
        window.paint_quad(rounded_quad(filled, scaled(TRACK_H * 0.5), level_color));
    }
    let d = if hot { KNOB_HOT } else { KNOB_REST };
    let knob = Bounds::new(
        point(knob_x - scaled(d * 0.5), mid - scaled(d * 0.5)),
        size(scaled(d), scaled(d)),
    );
    window.paint_quad(rounded_quad(
        knob,
        scaled(d * 0.5),
        if hot { look.fg } else { level_color },
    ));

    if hot {
        let color = if shown.muted {
            look.danger
        } else if held {
            look.accent
        } else {
            look.fg
        };
        paint_label(shown, color, bounds, look.size, window, cx);
    }
}

fn paint_label(
    shown: Shown,
    color: Rgba,
    rail: Bounds<Pixels>,
    size: RailSize,
    window: &mut Window,
    cx: &mut App,
) {
    let scaled = |length: f32| px(length * size.scale());
    let color = Hsla::from(color);
    let text = SharedString::from(shown.level.to_string());
    let run = TextRun {
        len: text.len(),
        font: window.text_style().font(),
        color,
        background_color: None,
        underline: None,
        strikethrough: shown.muted.then_some(StrikethroughStyle {
            thickness: px(1.0),
            color: Some(color),
        }),
    };
    let line = window
        .text_system()
        .shape_line(text, scaled(LABEL_SIZE), &[run], None);
    let origin = match size {
        RailSize::Compact | RailSize::Dock => point(
            rail.center().x - line.width * 0.5,
            rail.top() - scaled(LABEL_LINE),
        ),
        RailSize::Regular | RailSize::Big => point(
            rail.left() + scaled(RAIL_W + LABEL_GAP),
            rail.center().y - scaled(LABEL_LINE) * 0.5,
        ),
    };
    let _ = line.paint(
        origin,
        scaled(LABEL_LINE),
        TextAlign::Left,
        None,
        window,
        cx,
    );
}

/// Pointer handling for one painted frame. A drag belongs to the rail only if the press began on
/// it, so a seek dragged across the rail leaves the volume alone. `rail` is the left edge of the
/// rail and the size it is drawn at.
fn listen(
    window: &mut Window,
    rail: (Pixels, RailSize),
    hitbox: Hitbox,
    wheel: WheelStep,
    entity: WeakEntity<UltraFastApp>,
) {
    let (left, size) = rail;
    let level_at = move |x: Pixels| size.percent_at(f32::from(x - left));
    window.on_mouse_event({
        let (hitbox, entity) = (hitbox.clone(), entity.clone());
        move |event: &MouseDownEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble || event.button != MouseButton::Left {
                return;
            }
            if !hitbox.is_hovered(window) {
                if is_held(cx) {
                    set_held(cx, false);
                    let _ = entity.update(cx, |_, cx| cx.notify());
                }
                return;
            }
            set_held(cx, true);
            let level = level_at(event.position.x);
            let _ = entity.update(cx, |app, cx| {
                let press = Intent {
                    level,
                    unmute: true,
                };
                send(app, press, cx);
            });
            cx.stop_propagation();
        }
    });

    window.on_mouse_event({
        let entity = entity.clone();
        move |event: &MouseMoveEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble {
                return;
            }
            let left_down =
                window.is_window_active() && event.pressed_button == Some(MouseButton::Left);
            match sweep(is_held(cx), left_down) {
                Sweep::Ignore => {}
                Sweep::Lost => {
                    set_held(cx, false);
                    let _ = entity.update(cx, |_, cx| cx.notify());
                }
                Sweep::Drag => {
                    let level = level_at(event.position.x);
                    let _ = entity.update(cx, |app, cx| {
                        let shown = shown_for(cx, &app.store.playback);
                        if let Some(intent) = drag_intent(shown, level) {
                            send(app, intent, cx);
                        }
                    });
                }
            }
        }
    });

    window.on_mouse_event({
        let entity = entity.clone();
        move |event: &MouseUpEvent, phase, _window, cx| {
            if phase == DispatchPhase::Bubble && event.button == MouseButton::Left && is_held(cx) {
                set_held(cx, false);
                let _ = entity.update(cx, |_, cx| cx.notify());
            }
        }
    });

    window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
        if phase != DispatchPhase::Bubble || !hitbox.should_handle_scroll(window) {
            return;
        }
        cx.stop_propagation();
        if is_held(cx) {
            return;
        }
        let steps = cx.default_global::<VolumeControl>().wheel.feed(
            event,
            lines_per_notch(),
            wheel,
            Instant::now(),
        );
        if steps == 0 {
            return;
        }
        let _ = entity.update(cx, |app, cx| {
            let shown = shown_for(cx, &app.store.playback);
            if let Some(intent) = wheel_intent(shown, steps, wheel) {
                send(app, intent, cx);
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use gpui::{ScrollDelta, ScrollEvent, ScrollSource, TouchPhase, point, px};

    use super::{
        Dispatch, Intent, KNOB_PAD, Landed, MAX_STEPS_PER_EVENT, PIXELS_PER_NOTCH, Percent,
        RailSize, Relay, STALL, Shown, Sweep, WHEEL_IDLE, Wheel, WheelStep, drag_intent, icon_for,
        sweep, wheel_intent,
    };
    use crate::icons::IconName;

    fn pct(value: u8) -> Percent {
        Percent(value)
    }

    fn shown(value: u8, muted: bool) -> Shown {
        Shown {
            level: pct(value),
            muted,
        }
    }

    fn wish(value: u8, unmute: bool) -> Intent {
        Intent {
            level: pct(value),
            unmute,
        }
    }

    fn lines(y: f32) -> ScrollEvent {
        ScrollEvent {
            delta: ScrollDelta::Lines(point(0.0, y)),
            ..Default::default()
        }
    }

    fn pixels(y: f32) -> ScrollEvent {
        ScrollEvent {
            delta: ScrollDelta::Pixels(point(px(0.0), px(y))),
            ..Default::default()
        }
    }

    fn dispatched(call: Option<Dispatch>) -> Dispatch {
        call.expect("a call should go out")
    }

    #[test]
    fn percent_rounds_clamps_and_survives_the_backend_ratio() {
        assert_eq!(Percent::from_ratio(0.474), pct(47));
        assert_eq!(Percent::from_ratio(-3.0), pct(0));
        assert_eq!(Percent::from_ratio(7.0), pct(100));
        assert_eq!(Percent::from_ratio(f32::NAN), pct(0));
        assert_eq!(pct(47).to_string(), "47%");
        assert_eq!(pct(98).stepped(5), pct(100));
        assert_eq!(pct(2).stepped(-5), pct(0));
        assert_eq!(pct(50).stepped(i32::MAX), pct(100));
        for value in 0..=100 {
            assert_eq!(Percent::from_ratio(pct(value).ratio()), pct(value));
        }
    }

    #[test]
    fn the_knob_sits_under_the_pointer_at_every_percent() {
        for size in [
            RailSize::Compact,
            RailSize::Dock,
            RailSize::Regular,
            RailSize::Big,
        ] {
            let at = |offset: f32| size.percent_at(offset * size.scale());
            for value in 0..=100 {
                let knob = size.knob_offset(pct(value));
                assert_eq!(at(knob), pct(value), "{size:?}");
            }
            assert_eq!(at(-40.0), pct(0));
            assert_eq!(at(KNOB_PAD), pct(0));
            assert_eq!(at(size.rail() - KNOB_PAD), pct(100));
            assert_eq!(at(size.rail() + 40.0), pct(100));
            assert_eq!(at(f32::NAN), pct(0));
        }
    }

    #[test]
    fn a_windows_notch_is_one_percent_whatever_the_line_setting() {
        for setting in [1.0, 3.0, 5.0, 10.0, u32::MAX as f32] {
            let now = Instant::now();
            assert_eq!(
                Wheel::default().feed(&lines(setting), setting, WheelStep::Fine, now),
                1
            );
            assert_eq!(
                Wheel::default().feed(&lines(-setting), setting, WheelStep::Fine, now),
                -1
            );
        }
    }

    #[test]
    fn a_coarse_notch_is_ten_percent_and_finer_scrolling_moves_in_single_percents() {
        let now = Instant::now();
        let coarse =
            |event: &ScrollEvent| Wheel::default().feed(event, 3.0, WheelStep::Coarse, now);
        assert_eq!(coarse(&lines(3.0)), 10);
        assert_eq!(coarse(&lines(-3.0)), -10);
        assert_eq!(coarse(&pixels(PIXELS_PER_NOTCH / 2.0)), 5);
        assert_eq!(
            coarse(&lines(90.0)),
            10,
            "one event moves one notch at most"
        );

        let mut wheel = Wheel::default();
        let quarter = pixels(PIXELS_PER_NOTCH / 4.0);
        let steps = [0, 8].map(|ms| {
            wheel.feed(
                &quarter,
                3.0,
                WheelStep::Coarse,
                now + Duration::from_millis(ms),
            )
        });
        assert_eq!(
            steps,
            [2, 3],
            "the half percent left over is paid out with the next swipe"
        );
    }

    #[test]
    fn fine_wheel_events_add_up_to_a_notch() {
        let mut wheel = Wheel::default();
        let start = Instant::now();
        let steps: Vec<i32> = (0..8)
            .map(|i| {
                wheel.feed(
                    &lines(0.75),
                    3.0,
                    WheelStep::Fine,
                    start + Duration::from_millis(i * 10),
                )
            })
            .collect();
        assert_eq!(steps, [0, 0, 0, 1, 0, 0, 0, 1]);
    }

    #[test]
    fn pixel_swipes_need_a_deliberate_distance() {
        let mut wheel = Wheel::default();
        let start = Instant::now();
        let mut total = 0;
        for i in 0..4 {
            total += wheel.feed(
                &pixels(10.0),
                3.0,
                WheelStep::Fine,
                start + Duration::from_millis(i * 8),
            );
        }
        assert_eq!(total, 0, "40px is less than a notch");
        let step = wheel.feed(
            &pixels(10.0),
            3.0,
            WheelStep::Fine,
            start + Duration::from_millis(40),
        );
        assert_eq!(step, 1);
        let up = wheel.feed(
            &pixels(PIXELS_PER_NOTCH),
            3.0,
            WheelStep::Fine,
            start + Duration::from_millis(48),
        );
        assert_eq!(up, 1);
    }

    #[test]
    fn reversing_or_pausing_drops_the_leftover() {
        let start = Instant::now();
        let mut wheel = Wheel::default();
        assert_eq!(wheel.feed(&lines(2.7), 3.0, WheelStep::Fine, start), 0);
        assert_eq!(
            wheel.feed(
                &lines(-3.0),
                3.0,
                WheelStep::Fine,
                start + Duration::from_millis(20)
            ),
            -1,
            "the 0.9 notch up must not eat into the notch down"
        );

        let mut wheel = Wheel::default();
        assert_eq!(wheel.feed(&lines(2.7), 3.0, WheelStep::Fine, start), 0);
        let later = start + WHEEL_IDLE + Duration::from_millis(1);
        assert_eq!(wheel.feed(&lines(0.6), 3.0, WheelStep::Fine, later), 0);
    }

    #[test]
    fn a_finished_touch_gesture_leaves_nothing_behind() {
        let start = Instant::now();
        let mut wheel = Wheel::default();
        assert_eq!(wheel.feed(&lines(1.5), 3.0, WheelStep::Fine, start), 0);
        let end = ScrollEvent {
            touch_phase: TouchPhase::Ended,
            ..lines(0.0)
        };
        assert_eq!(
            wheel.feed(&end, 3.0, WheelStep::Fine, start + Duration::from_millis(5)),
            0
        );
        assert_eq!(
            wheel.feed(
                &lines(1.8),
                3.0,
                WheelStep::Fine,
                start + Duration::from_millis(10)
            ),
            0
        );
    }

    #[test]
    fn touch_pans_and_sideways_scrolls_never_move_the_volume() {
        let now = Instant::now();
        let touch = ScrollEvent {
            source: ScrollSource::Touch,
            ..lines(30.0)
        };
        assert_eq!(Wheel::default().feed(&touch, 3.0, WheelStep::Fine, now), 0);
        let sideways = ScrollEvent {
            delta: ScrollDelta::Lines(point(30.0, 0.0)),
            ..Default::default()
        };
        assert_eq!(
            Wheel::default().feed(&sideways, 3.0, WheelStep::Fine, now),
            0
        );
        assert_eq!(
            Wheel::default().feed(&lines(f32::NAN), 3.0, WheelStep::Fine, now),
            0
        );
        assert_eq!(
            Wheel::default().feed(&lines(3.0), 0.0, WheelStep::Fine, now),
            0
        );
    }

    #[test]
    fn a_burst_in_one_event_is_capped() {
        let mut wheel = Wheel::default();
        let now = Instant::now();
        assert_eq!(
            wheel.feed(&lines(90.0), 3.0, WheelStep::Fine, now),
            MAX_STEPS_PER_EVENT
        );
        assert_eq!(
            wheel.feed(
                &lines(0.0),
                3.0,
                WheelStep::Fine,
                now + Duration::from_millis(5)
            ),
            0,
            "the excess is dropped, not paid out later"
        );
    }

    #[test]
    fn the_first_wish_goes_out_and_the_rest_collapse_into_the_newest() {
        let mut relay = Relay::default();
        let now = Instant::now();
        let first = dispatched(relay.submit(wish(51, false), now));
        for level in 52..=60 {
            assert_eq!(relay.submit(wish(level, false), now), None);
        }
        let Landed::Next(second) = relay.land(first.epoch, now) else {
            panic!("a wish was waiting");
        };
        assert_eq!(second.intent, wish(60, false));
        assert_eq!(relay.land(second.epoch, now), Landed::Idle);
        assert_eq!(relay.land(second.epoch, now), Landed::Stale);
    }

    #[test]
    fn an_unmute_is_not_lost_when_wishes_collapse() {
        let mut relay = Relay::default();
        let now = Instant::now();
        let first = dispatched(relay.submit(wish(40, false), now));
        assert_eq!(relay.submit(wish(41, true), now), None);
        assert_eq!(relay.submit(wish(42, false), now), None);
        let Landed::Next(second) = relay.land(first.epoch, now) else {
            panic!("a wish was waiting");
        };
        assert_eq!(second.intent, wish(42, true));
    }

    #[test]
    fn the_rail_shows_the_wish_not_a_stale_snapshot() {
        let mut relay = Relay::default();
        let now = Instant::now();
        assert_eq!(relay.shown(0.51, false), shown(51, false));

        let first = dispatched(relay.submit(wish(51, false), now));
        relay.submit(wish(55, false), now);
        assert_eq!(
            relay.shown(0.51, false),
            shown(55, false),
            "the reply to the first call still says 51"
        );

        let Landed::Next(second) = relay.land(first.epoch, now) else {
            panic!("a wish was waiting");
        };
        assert_eq!(relay.shown(0.51, false), shown(55, false));
        assert_eq!(relay.land(second.epoch, now), Landed::Idle);
        assert_eq!(relay.shown(0.55, false), shown(55, false));
    }

    #[test]
    fn an_unconfirmed_unmute_shows_as_unmuted() {
        let mut relay = Relay::default();
        let now = Instant::now();
        let call = dispatched(relay.submit(wish(30, true), now));
        assert_eq!(relay.shown(0.9, true), shown(30, false));
        relay.land(call.epoch, now);
        assert_eq!(relay.shown(0.3, true), shown(30, true));

        dispatched(relay.submit(wish(31, false), now));
        assert_eq!(relay.shown(0.3, true), shown(31, true));
    }

    #[test]
    fn a_call_that_never_answers_is_given_up_on() {
        let mut relay = Relay::default();
        let start = Instant::now();
        let lost = dispatched(relay.submit(wish(20, true), start));
        assert_eq!(relay.submit(wish(21, false), start + STALL / 2), None);

        let later = start + STALL + Duration::from_millis(1);
        let retry = dispatched(relay.submit(wish(22, false), later));
        assert_eq!(
            retry.intent,
            wish(22, true),
            "the lost unmute is carried over"
        );
        assert_ne!(retry.epoch, lost.epoch);
        assert_eq!(relay.land(lost.epoch, later), Landed::Stale);
        assert_eq!(relay.land(retry.epoch, later), Landed::Idle);
    }

    #[test]
    fn the_wheel_only_moves_the_level_and_stands_still_while_muted() {
        let fine = |shown, steps| wheel_intent(shown, steps, WheelStep::Fine);
        assert_eq!(fine(shown(50, false), 1), Some(wish(51, false)));
        assert_eq!(fine(shown(50, false), -3), Some(wish(47, false)));
        assert_eq!(fine(shown(50, true), 1), None);
        assert_eq!(fine(shown(50, true), -1), None);
        assert_eq!(fine(shown(100, false), 1), None);
        assert_eq!(fine(shown(0, false), -1), None);
        assert_eq!(fine(shown(0, false), 1), Some(wish(1, false)));
    }

    #[test]
    fn the_youtube_wheel_moves_the_level_under_a_mute_and_leaves_the_mute_on() {
        use rytm_server::{MockBackend, RytmBackend as _};

        let coarse = |shown, steps| wheel_intent(shown, steps, WheelStep::Coarse);
        assert_eq!(coarse(shown(50, true), -10), Some(wish(40, false)));
        assert_eq!(coarse(shown(95, true), 10), Some(wish(100, false)));
        assert_eq!(coarse(shown(100, true), 10), None);
        assert_eq!(coarse(shown(50, false), 10), Some(wish(60, false)));

        // Muted at 50%, one notch down, then unmuted: the level that comes back is 40%.
        let runtime = tokio::runtime::Runtime::new().expect("a runtime");
        let backend = MockBackend::new(std::env::temp_dir());
        let set = |volume, muted| {
            runtime
                .block_on(backend.set_volume(volume, muted, None))
                .expect("the mock backend accepts any volume")
        };
        set(Some(0.5), Some(true));
        let mut relay = Relay::default();
        let now = Instant::now();
        let notch = coarse(relay.shown(0.5, true), -10).expect("room to fall");
        let call = dispatched(relay.submit(notch, now));
        assert_eq!(relay.shown(0.5, true), shown(40, true));
        let (volume, muted, _) = call.intent.arguments();
        let wheeled = set(volume, muted);
        assert!(wheeled.muted, "the wheel must not lift a mute");
        let unmuted = set(None, Some(false));
        assert!((unmuted.volume - 0.4).abs() < 1e-6);
        assert!(!unmuted.muted);
    }

    #[test]
    fn clicks_and_drags_adjust_and_unmute() {
        assert_eq!(drag_intent(shown(40, false), pct(40)), None);
        assert_eq!(drag_intent(shown(40, false), pct(41)), Some(wish(41, true)));
        assert_eq!(drag_intent(shown(40, true), pct(40)), Some(wish(40, true)));
    }

    #[test]
    fn the_icon_follows_silence_and_level() {
        assert!(matches!(icon_for(shown(0, false)), IconName::VolumeX));
        assert!(matches!(icon_for(shown(80, true)), IconName::VolumeX));
        assert!(matches!(icon_for(shown(1, false)), IconName::Volume1));
        assert!(matches!(icon_for(shown(49, false)), IconName::Volume1));
        assert!(matches!(icon_for(shown(50, false)), IconName::Volume2));
        assert!(matches!(icon_for(shown(100, false)), IconName::Volume2));
    }

    #[test]
    fn only_a_press_that_began_on_the_rail_drags_it() {
        assert_eq!(sweep(false, true), Sweep::Ignore, "a seek dragged across");
        assert_eq!(sweep(false, false), Sweep::Ignore);
        assert_eq!(sweep(true, true), Sweep::Drag);
        assert_eq!(sweep(true, false), Sweep::Lost);
    }

    #[test]
    fn a_spin_leaves_the_real_backend_on_the_last_value_and_only_a_click_lifts_the_mute() {
        use rytm_server::{MockBackend, RytmBackend as _};

        let runtime = tokio::runtime::Runtime::new().expect("a runtime");
        let backend = MockBackend::new(std::env::temp_dir());
        let send = |intent: Intent| {
            let (volume, muted, rate) = intent.arguments();
            runtime
                .block_on(backend.set_volume(volume, muted, rate))
                .expect("the mock backend accepts any volume")
        };
        send(wish(40, false));
        runtime
            .block_on(backend.set_volume(None, Some(true), None))
            .expect("mute");

        // The rail may not know yet about a mute made elsewhere, and still must not undo it.
        let mut relay = Relay::default();
        let now = Instant::now();
        let mut calls = Vec::new();
        for _ in 0..25 {
            let intent =
                wheel_intent(relay.shown(0.4, false), 1, WheelStep::Fine).expect("room to rise");
            calls.extend(relay.submit(intent, now));
        }
        assert_eq!(
            calls.len(),
            1,
            "24 of the 25 notches wait for the first call"
        );
        send(calls[0].intent);
        let Landed::Next(newest) = relay.land(calls[0].epoch, now) else {
            panic!("notches were waiting");
        };
        let snapshot = send(newest.intent);
        assert_eq!(relay.land(newest.epoch, now), Landed::Idle);
        assert!((snapshot.volume - 0.65).abs() < 1e-6);
        assert!(snapshot.muted, "the wheel must not lift a mute");

        let clicked = send(wish(30, true));
        assert!((clicked.volume - 0.3).abs() < 1e-6);
        assert!(!clicked.muted);
    }
}
