//! Press gestures on the video, with the timings of the desktop YouTube player.
//!
//! A click toggles play and pause 200 ms later, so that a second click can take it back. A double
//! click toggles fullscreen. A press held for 500 ms plays at 2x until it is released.

use std::time::{Duration, Instant};

pub(super) const HOLD_DELAY: Duration = Duration::from_millis(500);
pub(super) const HOLD_RATE: f32 = 2.0;
pub(super) const CLICK_TOGGLE_DELAY: Duration = Duration::from_millis(200);
/// A pointer that travels this far before the hold starts is no longer a hold.
const HOLD_CANCEL_DISTANCE: f32 = 10.0;

/// What a hold has to undo when it ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Held {
    pub saved_rate: f32,
    pub was_paused: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Press {
    #[default]
    Idle,
    Pressed {
        started: Instant,
        /// Where the pointer went down. The Space key has none.
        origin: Option<(f32, f32)>,
        generation: u64,
        /// Cleared once the pointer strays. The press can still end as a click.
        may_hold: bool,
    },
    Holding(Held),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Released {
    /// Nothing was down.
    Nothing,
    Click,
    HoldEnded(Held),
}

/// One press at a time from one source: the mouse button on the video, or the Space key.
#[derive(Default)]
pub(super) struct Gesture {
    press: Press,
    generation: u64,
}

impl Gesture {
    /// The button or key went down. The generation names this press to its hold timer. A hold
    /// that a lost release left behind ends first.
    pub(super) fn press(
        &mut self,
        now: Instant,
        origin: Option<(f32, f32)>,
    ) -> (u64, Option<Held>) {
        let interrupted = self.cancel();
        self.generation += 1;
        self.press = Press::Pressed {
            started: now,
            origin,
            generation: self.generation,
            may_hold: true,
        };
        (self.generation, interrupted)
    }

    pub(super) fn moved(&mut self, to: (f32, f32)) {
        if let Press::Pressed {
            origin: Some(origin),
            may_hold,
            ..
        } = &mut self.press
            && (to.0 - origin.0).hypot(to.1 - origin.1) >= HOLD_CANCEL_DISTANCE
        {
            *may_hold = false;
        }
    }

    /// The hold timer of press `generation` fired. True when 2x starts now. `rate` and `paused`
    /// describe playback right before it.
    pub(super) fn hold(&mut self, generation: u64, now: Instant, rate: f32, paused: bool) -> bool {
        let Press::Pressed {
            started,
            generation: current,
            may_hold: true,
            ..
        } = self.press
        else {
            return false;
        };
        if current != generation || now.saturating_duration_since(started) < HOLD_DELAY {
            return false;
        }
        self.press = Press::Holding(Held {
            saved_rate: rate,
            was_paused: paused,
        });
        true
    }

    pub(super) fn release(&mut self) -> Released {
        match std::mem::take(&mut self.press) {
            Press::Idle => Released::Nothing,
            Press::Pressed { .. } => Released::Click,
            Press::Holding(held) => Released::HoldEnded(held),
        }
    }

    /// Ends the gesture without a click: blur, Escape, a new video, a release off the video.
    pub(super) fn cancel(&mut self) -> Option<Held> {
        match std::mem::take(&mut self.press) {
            Press::Holding(held) => Some(held),
            Press::Idle | Press::Pressed { .. } => None,
        }
    }

    pub(super) fn is_down(&self) -> bool {
        self.press != Press::Idle
    }

    pub(super) fn is_holding(&self) -> bool {
        matches!(self.press, Press::Holding(_))
    }

    /// The press can still become a hold, and travel of the pointer would take that away.
    /// No other state has a use for where the pointer goes.
    pub(super) fn follows_pointer(&self) -> bool {
        matches!(
            self.press,
            Press::Pressed {
                origin: Some(_),
                may_hold: true,
                ..
            }
        )
    }
}

/// What one click on the video does to the delayed play and pause toggle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Click {
    /// Show the bezel now and toggle when the timer of `generation` fires at `due`.
    Armed { generation: u64, due: Instant },
    /// A second click took the pending toggle back. Hide its bezel.
    Cancelled,
}

#[derive(Default)]
struct ClickToggle {
    pending: Option<(u64, Instant)>,
    generation: u64,
}

impl ClickToggle {
    fn click(&mut self, now: Instant) -> Click {
        if self.pending.take().is_some() {
            return Click::Cancelled;
        }
        self.generation += 1;
        let due = now + CLICK_TOGGLE_DELAY;
        self.pending = Some((self.generation, due));
        Click::Armed {
            generation: self.generation,
            due,
        }
    }

    fn fire(&mut self, generation: u64, now: Instant) -> bool {
        self.pending
            .take_if(|(pending, due)| *pending == generation && now >= *due)
            .is_some()
    }
}

/// What a release of the mouse button on the video asks of the player.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct PointerUp {
    pub hold_ended: Option<Held>,
    pub click: Option<Click>,
    pub fullscreen: bool,
}

/// The pointer on the video: its press, the delayed click toggle, and double clicks.
#[derive(Default)]
pub(super) struct StagePointer {
    gesture: Gesture,
    toggle: ClickToggle,
    /// Serial of the last left press that landed on the video.
    last_press: Option<u64>,
    /// The press that is down completes a double click.
    double: bool,
}

impl StagePointer {
    /// A left press landed on the video. `serial` numbers every left press in the window and
    /// `click_count` is the window's own count, which knows time and distance but not which
    /// element was hit. A double click therefore needs the press right before this one to have
    /// landed here too.
    pub(super) fn press(
        &mut self,
        now: Instant,
        at: (f32, f32),
        serial: u64,
        click_count: usize,
    ) -> (u64, Option<Held>) {
        let follows_stage_press = serial
            .checked_sub(1)
            .is_some_and(|previous| self.last_press == Some(previous));
        self.double = follows_stage_press && click_count >= 2 && click_count.is_multiple_of(2);
        self.last_press = Some(serial);
        self.gesture.press(now, Some(at))
    }

    pub(super) fn moved(&mut self, to: (f32, f32)) {
        self.gesture.moved(to);
    }

    pub(super) fn follows_pointer(&self) -> bool {
        self.gesture.follows_pointer()
    }

    pub(super) fn hold(&mut self, generation: u64, now: Instant, rate: f32, paused: bool) -> bool {
        self.gesture.hold(generation, now, rate, paused)
    }

    pub(super) fn release(&mut self, now: Instant) -> PointerUp {
        match self.gesture.release() {
            Released::Nothing => PointerUp::default(),
            Released::HoldEnded(held) => PointerUp {
                hold_ended: Some(held),
                ..PointerUp::default()
            },
            Released::Click => PointerUp {
                hold_ended: None,
                click: Some(self.toggle.click(now)),
                fullscreen: self.double,
            },
        }
    }

    /// Ends the press without a click. A toggle that an earlier click armed stays armed.
    pub(super) fn cancel(&mut self) -> Option<Held> {
        self.gesture.cancel()
    }

    /// The click timer of `generation` fired. True when play and pause must toggle now.
    pub(super) fn fire_toggle(&mut self, generation: u64, now: Instant) -> bool {
        self.toggle.fire(generation, now)
    }

    /// Takes back the toggle a click armed, because a menu or an overlay opened over the video
    /// before its 200 ms were up. True when one was pending.
    pub(super) fn cancel_toggle(&mut self) -> bool {
        self.toggle.pending.take().is_some()
    }

    /// Another video or another view, where nothing of the old one may fire any more.
    pub(super) fn forget(&mut self) -> Option<Held> {
        self.toggle.pending = None;
        self.last_press = None;
        self.gesture.cancel()
    }

    pub(super) fn is_down(&self) -> bool {
        self.gesture.is_down()
    }

    pub(super) fn is_holding(&self) -> bool {
        self.gesture.is_holding()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: (f32, f32) = (100.0, 100.0);

    fn ms(millis: u64) -> Duration {
        Duration::from_millis(millis)
    }

    /// Clicks at the given press times, each released 40 ms later, with every click timer fired
    /// when due. Returns the play and pause toggles and the fullscreen toggles.
    fn click_at(times: &[u64], counts: &[usize]) -> (usize, usize) {
        let start = Instant::now();
        let mut pointer = StagePointer::default();
        let mut armed: Vec<(u64, Instant)> = Vec::new();
        let (mut toggles, mut fullscreen) = (0, 0);
        for (index, (&at, &count)) in times.iter().zip(counts).enumerate() {
            let now = start + ms(at);
            for (generation, due) in armed.extract_if(.., |(_, due)| *due <= now) {
                toggles += usize::from(pointer.fire_toggle(generation, due));
            }
            pointer.press(now, AT, index as u64 + 1, count);
            let up = pointer.release(now + ms(40));
            fullscreen += usize::from(up.fullscreen);
            if let Some(Click::Armed { generation, due }) = up.click {
                armed.push((generation, due));
            }
        }
        for (generation, due) in armed {
            toggles += usize::from(pointer.fire_toggle(generation, due));
        }
        (toggles, fullscreen)
    }

    #[test]
    fn a_single_click_toggles_once_200_ms_after_the_release() {
        let start = Instant::now();
        let mut pointer = StagePointer::default();
        pointer.press(start, AT, 1, 1);
        let up = pointer.release(start + ms(40));
        let Some(Click::Armed { generation, due }) = up.click else {
            panic!("a click arms the toggle, got {up:?}");
        };
        assert_eq!(due, start + ms(240));
        assert!(!up.fullscreen);
        assert!(!pointer.fire_toggle(generation, start + ms(239)));
        assert!(pointer.fire_toggle(generation, due));
        assert!(!pointer.fire_toggle(generation, due + ms(1)));
    }

    #[test]
    fn a_fast_double_click_goes_fullscreen_without_touching_play_and_pause() {
        assert_eq!(click_at(&[0, 68], &[1, 2]), (0, 1));
    }

    #[test]
    fn a_slow_double_click_toggles_twice_and_still_goes_fullscreen() {
        assert_eq!(click_at(&[0, 300], &[1, 2]), (2, 1));
    }

    #[test]
    fn a_double_click_needs_both_presses_on_the_video() {
        let start = Instant::now();
        let mut pointer = StagePointer::default();
        // Press 1 hit a menu item over the video, so only press 2 reaches the pointer.
        pointer.press(start, AT, 2, 2);
        let up = pointer.release(start + ms(40));
        assert!(!up.fullscreen);
        assert!(matches!(up.click, Some(Click::Armed { .. })));

        // An older press on the video does not pair with a press two serials later.
        let mut pointer = StagePointer::default();
        pointer.press(start, AT, 1, 1);
        pointer.release(start + ms(40));
        pointer.press(start + ms(90), AT, 3, 2);
        assert!(!pointer.release(start + ms(130)).fullscreen);
    }

    #[test]
    fn a_new_video_forgets_the_pending_toggle_and_the_first_half_of_a_double_click() {
        let start = Instant::now();
        let mut pointer = StagePointer::default();
        pointer.press(start, AT, 1, 1);
        let Some(Click::Armed { generation, due }) = pointer.release(start + ms(40)).click else {
            panic!("a click arms the toggle");
        };
        assert_eq!(pointer.forget(), None);
        assert!(!pointer.fire_toggle(generation, due));
        pointer.press(start + ms(90), AT, 2, 2);
        assert!(!pointer.release(start + ms(130)).fullscreen);
    }

    #[test]
    fn a_menu_that_opens_within_200_ms_takes_the_click_back() {
        let start = Instant::now();
        let mut pointer = StagePointer::default();
        assert!(!pointer.cancel_toggle());
        pointer.press(start, AT, 1, 1);
        let Some(Click::Armed { generation, due }) = pointer.release(start + ms(40)).click else {
            panic!("a click arms the toggle");
        };
        // A right click 60 ms later opens the context menu.
        assert!(pointer.cancel_toggle());
        assert!(!pointer.cancel_toggle());
        assert!(!pointer.fire_toggle(generation, due));
        // The next click is a first click again, and not the one that takes a toggle back.
        pointer.press(start + ms(900), AT, 2, 1);
        assert!(matches!(
            pointer.release(start + ms(940)).click,
            Some(Click::Armed { .. })
        ));
    }

    #[test]
    fn a_press_becomes_a_hold_at_500_ms_and_not_before() {
        let start = Instant::now();
        let mut gesture = Gesture::default();
        let (generation, interrupted) = gesture.press(start, Some(AT));
        assert_eq!(interrupted, None);
        assert!(!gesture.hold(generation, start + ms(499), 1.0, false));
        assert!(!gesture.is_holding());
        assert!(gesture.hold(generation, start + ms(500), 1.0, false));
        assert!(gesture.is_holding());
        assert!(!gesture.hold(generation, start + ms(900), 2.0, false));
    }

    #[test]
    fn releasing_a_hold_restores_the_exact_rate_and_never_clicks() {
        let start = Instant::now();
        let mut pointer = StagePointer::default();
        let (generation, _) = pointer.press(start, AT, 1, 1);
        assert!(pointer.hold(generation, start + ms(500), 1.15, false));
        assert_eq!(
            pointer.release(start + ms(2_000)),
            PointerUp {
                hold_ended: Some(Held {
                    saved_rate: 1.15,
                    was_paused: false,
                }),
                click: None,
                fullscreen: false,
            }
        );
        assert_eq!(pointer.release(start + ms(2_001)), PointerUp::default());
    }

    #[test]
    fn a_hold_on_a_paused_video_asks_for_the_pause_back() {
        let start = Instant::now();
        let mut gesture = Gesture::default();
        let (generation, _) = gesture.press(start, None);
        assert!(gesture.hold(generation, start + ms(500), 1.0, true));
        assert_eq!(
            gesture.release(),
            Released::HoldEnded(Held {
                saved_rate: 1.0,
                was_paused: true,
            })
        );
        assert_eq!(gesture.release(), Released::Nothing);
    }

    #[test]
    fn ten_pixels_of_travel_cancel_the_hold_but_keep_the_click() {
        let start = Instant::now();
        let mut gesture = Gesture::default();
        let (generation, _) = gesture.press(start, Some(AT));
        gesture.moved((109.0, 100.0));
        gesture.moved((107.0, 107.0));
        assert!(gesture.hold(generation, start + ms(500), 1.0, false));
        gesture.release();

        // Six across and eight down is ten away.
        let (generation, _) = gesture.press(start, Some(AT));
        gesture.moved((106.0, 108.0));
        assert!(!gesture.hold(generation, start + ms(500), 1.0, false));
        assert_eq!(gesture.release(), Released::Click);

        // Travel during the hold does not end it.
        let (generation, _) = gesture.press(start, Some(AT));
        assert!(gesture.hold(generation, start + ms(500), 1.0, false));
        gesture.moved((400.0, 300.0));
        assert!(gesture.is_holding());
    }

    #[test]
    fn the_pointer_is_followed_only_while_a_press_can_still_become_a_hold() {
        let start = Instant::now();
        let mut pointer = StagePointer::default();
        assert!(!pointer.follows_pointer());
        pointer.press(start, AT, 1, 1);
        assert!(pointer.follows_pointer());
        // Strayed: still a click when released, but no longer a hold, so nothing to follow.
        pointer.moved((120.0, 100.0));
        assert!(!pointer.follows_pointer());
        pointer.release(start + ms(40));
        assert!(!pointer.follows_pointer());

        let (generation, _) = pointer.press(start + ms(900), AT, 2, 1);
        assert!(pointer.follows_pointer());
        assert!(pointer.hold(generation, start + ms(1_400), 1.0, false));
        assert!(!pointer.follows_pointer());
        pointer.release(start + ms(2_000));
        assert!(!pointer.follows_pointer());

        // The Space key has no pointer to follow.
        let mut space = Gesture::default();
        space.press(start, None);
        assert!(!space.follows_pointer());
    }

    #[test]
    fn a_timer_from_an_earlier_press_cannot_start_a_hold() {
        let start = Instant::now();
        let mut gesture = Gesture::default();
        let (first, _) = gesture.press(start, Some(AT));
        assert_eq!(gesture.release(), Released::Click);
        let (second, _) = gesture.press(start + ms(450), Some(AT));
        assert!(!gesture.hold(first, start + ms(500), 1.0, false));
        assert!(gesture.hold(second, start + ms(950), 1.0, false));
    }

    #[test]
    fn an_interruption_ends_a_hold_and_drops_a_press_without_a_click() {
        let start = Instant::now();
        let mut gesture = Gesture::default();
        let (generation, _) = gesture.press(start, Some(AT));
        assert_eq!(gesture.cancel(), None);
        assert_eq!(gesture.release(), Released::Nothing);
        assert!(!gesture.hold(generation, start + ms(500), 1.0, false));

        let (generation, _) = gesture.press(start, Some(AT));
        assert!(gesture.hold(generation, start + ms(500), 1.75, true));
        let held = Held {
            saved_rate: 1.75,
            was_paused: true,
        };
        // A press that arrives while a lost release left the hold running ends it first.
        assert_eq!(gesture.press(start + ms(900), Some(AT)).1, Some(held));
        assert_eq!(gesture.cancel(), None);
        assert!(!gesture.is_down());
    }

    #[test]
    fn ending_a_hold_keeps_the_toggle_an_earlier_click_armed() {
        let start = Instant::now();
        let mut pointer = StagePointer::default();
        pointer.press(start, AT, 1, 1);
        let Some(Click::Armed { generation, due }) = pointer.release(start + ms(40)).click else {
            panic!("a click arms the toggle");
        };
        pointer.press(start + ms(100), AT, 2, 1);
        assert_eq!(pointer.cancel(), None);
        assert!(pointer.fire_toggle(generation, due));
    }
}
