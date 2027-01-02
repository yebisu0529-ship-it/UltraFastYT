//! Pure domain state for the rytm player engine.
//!
//! [`PlayerEngineState`] owns a [`PlaybackSnapshot`] and every mutation goes
//! through a deterministic reducer method: no I/O, no threads, no wall-clock
//! reads. The only hidden state is the shuffle playback order plus a tiny
//! xorshift PRNG seeded at construction, so shuffle sequences are
//! reproducible in tests.

use crate::recording::RecordingKey;
use crate::types::{
    AdaptivePalette, AppAxis, EqSettings, HandoffPayload, MediaSource, PlaybackSnapshot,
    PlaybackStatus, QueueState, RepeatMode, Track, VideoItem,
};

/// Position of the current track beyond which [`PlayerEngineState::prev`]
/// restarts the track instead of stepping back in the queue.
const RESTART_THRESHOLD_MS: u64 = 3000;

/// Non-zero fallback seed so the xorshift PRNG never locks up.
const FALLBACK_SEED: u64 = 0x9E37_79B9_7F4A_7C15;

pub const PLAYBACK_RATE_MIN: f32 = 0.25;
pub const PLAYBACK_RATE_MAX: f32 = 4.0;

pub fn clamp_playback_rate(rate: f32) -> f32 {
    if !rate.is_finite() {
        1.0
    } else {
        rate.clamp(PLAYBACK_RATE_MIN, PLAYBACK_RATE_MAX)
    }
}

/// Outcome of a transport transition ([`PlayerEngineState::next`] /
/// [`PlayerEngineState::prev`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Advance {
    /// Moved to a different queue item.
    Advanced,
    /// Restarted the current item.
    Restarted,
    /// Nothing to play any more: the queue is empty or the end was reached
    /// with [`RepeatMode::Off`]. The snapshot keeps the last media shown but
    /// reports [`PlaybackStatus::Stopped`].
    Stopped,
}

/// Outcome of an advance that reports the media it landed on
/// ([`PlayerEngineState::advance_next_user`]).
///
/// Callers use [`NextOutcome::Advanced`] to load a new piece of media and
/// [`NextOutcome::Restarted`] to seek the current one back to zero.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NextOutcome {
    /// Moved to a different queue item; carries the newly focused track.
    Advanced(Track),
    /// Restarted the current item (including a wrap that lands back on it);
    /// carries the restarted track.
    Restarted(Track),
    /// Nothing to play any more: the queue is empty or the end was reached
    /// with [`RepeatMode::Off`]. The snapshot keeps the last media shown but
    /// reports [`PlaybackStatus::Stopped`].
    Stopped,
}

/// Pure reducer over the player's [`PlaybackSnapshot`].
///
/// Invariants maintained after every call:
/// * `queue.current_index` is either `None` (nothing focused) or points at a
///   valid `queue.items` entry.
/// * `snapshot.current_track` mirrors the focused queue item whenever a music
///   track is loaded; `snapshot.duration_ms` mirrors that track's duration.
/// * Starting a new piece of media resets position/buffer/AB-loop and puts
///   the engine into [`PlaybackStatus::Loading`]; the caller promotes it to
///   [`PlaybackStatus::Playing`] once audio actually starts.
#[derive(Debug, Clone)]
pub struct PlayerEngineState {
    /// The full observable playback state.
    pub snapshot: PlaybackSnapshot,
    /// Playback order when shuffle is on: a permutation of the queue indices
    /// with the focused item first. Identity when shuffle is off.
    shuffle_order: Vec<usize>,
    rng: u64,
    last_removal: Option<RemovedItem>,
}

#[derive(Debug, Clone)]
struct RemovedItem {
    index: usize,
    track: Track,
    order_slot: usize,
    was_current: bool,
    was_chosen: bool,
    /// Queue revision right after the removal.
    revision: u64,
}

impl Default for PlayerEngineState {
    fn default() -> Self {
        Self::new(FALLBACK_SEED)
    }
}

impl PlayerEngineState {
    /// Create a fresh engine state with a deterministic PRNG seed.
    /// A seed of `0` is replaced by a fixed non-zero constant.
    pub fn new(seed: u64) -> Self {
        Self::from_snapshot(PlaybackSnapshot::default(), seed)
    }

    /// Adopt an existing snapshot (e.g. restored from persistence) and
    /// rebuild the internal invariants from it. A saved playing order goes on
    /// where it was.
    pub fn from_snapshot(mut snapshot: PlaybackSnapshot, seed: u64) -> Self {
        let saved_order = std::mem::take(&mut snapshot.queue.order);
        let mut state = Self {
            snapshot,
            shuffle_order: Vec::new(),
            last_removal: None,
            rng: if seed == 0 { FALLBACK_SEED } else { seed },
        };
        state.set_chosen_len(state.chosen_len());
        let mut covered = saved_order.clone();
        covered.sort_unstable();
        if state.snapshot.queue.shuffle && covered.into_iter().eq(0..state.queue_len()) {
            state.shuffle_order = saved_order;
        } else {
            state.rebuild_order();
        }
        state
    }

    // ---------------------------------------------------------------- axis

    /// Switch the active axis directly. The media belonging to the *other*
    /// axis is dropped; the queue is kept. Use [`Self::trigger_handoff`] for
    /// a continuity-preserving switch.
    pub fn set_axis(&mut self, axis: AppAxis) {
        self.show_axis(axis);
        match axis {
            AppAxis::Music => self.snapshot.current_video = None,
            AppAxis::YouTube => self.snapshot.current_track = None,
        }
    }

    /// Go over to the other axis and leave everything that is loaded alone.
    pub fn show_axis(&mut self, axis: AppAxis) {
        if self.snapshot.axis != axis {
            self.snapshot.axis = axis;
            self.snapshot.axis_revision += 1;
        }
    }

    /// Switch axes while preserving session state (`current_track`, `ab_loop`,
    /// `position_ms`, and `queue`) and optionally attaching the opposite media
    /// metadata for same-ID Music <-> YouTube handoffs.
    pub fn switch_axis_preserve_session(
        &mut self,
        to_axis: AppAxis,
        video: Option<VideoItem>,
        track: Option<Track>,
        preserve_media: bool,
    ) {
        self.show_axis(to_axis);
        if let Some(track) = track {
            if self.snapshot.duration_ms == 0 {
                self.snapshot.duration_ms = track.duration_ms;
            }
            self.snapshot.current_track = Some(track);
        } else if !preserve_media && to_axis == AppAxis::YouTube {
            self.snapshot.current_track = None;
        }

        if let Some(video) = video {
            if self.snapshot.duration_ms == 0 {
                self.snapshot.duration_ms = video.duration_ms;
            }
            self.snapshot.current_video = Some(video);
            self.snapshot.axis_revision += 1;
        } else if !preserve_media && to_axis == AppAxis::Music {
            self.snapshot.current_video = None;
        }
    }

    // --------------------------------------------------------------- media

    /// Makes a track the listener picked the current queue item, see
    /// [`Self::play_track`]. The transport stays as it is, for a track that
    /// already sounds: a video that goes on as music.
    pub fn focus_picked(&mut self, track: Track) -> bool {
        let same_id = |item: &Track| item.id == track.id;
        let current = self.snapshot.queue.current_index;
        if let Some(item) = current
            .and_then(|index| self.snapshot.queue.items.get_mut(index))
            .filter(|item| same_id(item))
        {
            let searchable_changed = item.title != track.title
                || item.artist != track.artist
                || item.album != track.album;
            *item = track;
            if searchable_changed {
                self.snapshot.queue.revision = self.snapshot.queue.revision.wrapping_add(1);
            }
            return false;
        }
        self.drop_upcoming_radio();
        let existing = self.snapshot.queue.items.iter().position(same_id);
        if let Some(index) = existing {
            self.queue_edited();
            self.take_item(index);
        }
        let index = self.enqueue_next(track);
        self.snapshot.queue.current_index = Some(index);
        existing.is_none()
    }

    /// Start playing a single track the listener picked.
    ///
    /// It goes right after the current item and becomes the current one, so
    /// tracks the listener queued stay next. The radio songs that were still to
    /// come belonged to the previous pick and are dropped. An entry with the
    /// same id moves here instead of being duplicated, and picking the track
    /// that is already current just restarts it.
    ///
    /// Returns `true` when a new queue entry was added. Switches the axis to
    /// [`AppAxis::Music`], drops any loaded video and resets transport state.
    pub fn play_track(&mut self, track: Track) -> bool {
        let added = self.focus_picked(track.clone());
        self.show_axis(AppAxis::Music);
        self.snapshot.current_video = None;
        self.snapshot.duration_ms = track.duration_ms;
        self.snapshot.current_track = Some(track);
        self.reset_transport();
        self.snapshot.status = PlaybackStatus::Loading;
        added
    }

    /// Start playing a video. Switches the axis to [`AppAxis::YouTube`],
    /// drops the loaded track (the music queue itself is preserved for a
    /// later return) and resets transport state. Always returns `true`
    /// (videos are not queued).
    pub fn play_video(&mut self, video: VideoItem) -> bool {
        // Counts also from one video to the next.
        self.snapshot.axis = AppAxis::YouTube;
        self.snapshot.axis_revision += 1;
        self.snapshot.current_track = None;
        self.snapshot.duration_ms = video.duration_ms;
        self.snapshot.current_video = Some(video);
        self.reset_transport();
        self.snapshot.status = PlaybackStatus::Loading;
        true
    }

    /// Observe a status transition reported by the audio engine (or UI).
    pub fn set_status(&mut self, status: PlaybackStatus) {
        self.snapshot.status = status;
    }

    // ----------------------------------------------------------- transport

    /// Non-mutating lookahead returning the queue index that [`Self::next`]
    /// would select, honouring `repeat`, `shuffle`, and the queue cursor.
    pub fn peek_next_index(&self) -> Option<usize> {
        let queue_len = self.snapshot.queue.items.len();
        if queue_len == 0 {
            return None;
        }
        let focused = self.snapshot.queue.current_index;
        if self.snapshot.current_track.is_none() {
            if focused.is_none() && self.snapshot.current_video.is_none() {
                return Some(0);
            }
            return None;
        }
        let current = focused?;
        if self.snapshot.queue.repeat == RepeatMode::One {
            return (current < queue_len).then_some(current);
        }
        let target = if self.snapshot.queue.shuffle {
            let position = self
                .shuffle_order
                .iter()
                .position(|&index| index == current)
                .unwrap_or(0);
            self.shuffle_order.get(position + 1).copied()
        } else {
            current.checked_add(1).filter(|&index| index < queue_len)
        };
        match target {
            Some(index) => Some(index),
            None => match self.snapshot.queue.repeat {
                RepeatMode::All => {
                    if self.snapshot.queue.shuffle && queue_len > 1 {
                        let mut rng = self.rng;
                        self.fresh_order(&mut rng)
                            .into_iter()
                            .find(|&index| index != current)
                    } else {
                        Some(0)
                    }
                }
                _ => None,
            },
        }
    }

    /// Non-mutating lookahead returning the next track that [`Self::next`]
    /// would select, honouring `repeat`, `shuffle`, and the queue cursor.
    pub fn peek_next(&self) -> Option<Track> {
        let next_index = self.peek_next_index()?;
        self.snapshot.queue.items.get(next_index).cloned()
    }

    /// Non-mutating lookahead returning the queue index that [`Self::prev`]
    /// would select (ignoring the 3-second restart-current threshold), honouring
    /// `repeat`, `shuffle`, and the queue cursor.
    pub fn peek_prev_index(&self) -> Option<usize> {
        let queue_len = self.snapshot.queue.items.len();
        if queue_len == 0 || self.snapshot.current_track.is_none() {
            return None;
        }
        let current = self.snapshot.queue.current_index?;
        let target = if self.snapshot.queue.shuffle {
            let position = self
                .shuffle_order
                .iter()
                .position(|&index| index == current)?;
            if position == 0 {
                None
            } else {
                self.shuffle_order.get(position - 1).copied()
            }
        } else if current == 0 {
            None
        } else {
            Some(current - 1)
        };
        match target {
            Some(index) => Some(index),
            None => match self.snapshot.queue.repeat {
                RepeatMode::All => {
                    if self.snapshot.queue.shuffle {
                        self.shuffle_order.last().copied()
                    } else {
                        Some(queue_len - 1)
                    }
                }
                _ => None,
            },
        }
    }

    /// Non-mutating lookahead returning the previous track that [`Self::prev`]
    /// would select (ignoring the 3-second restart-current threshold), honouring
    /// `repeat`, `shuffle`, and the queue cursor.
    pub fn peek_prev(&self) -> Option<Track> {
        let prev_index = self.peek_prev_index()?;
        self.snapshot.queue.items.get(prev_index).cloned()
    }

    /// Clone the current snapshot with neighbor track IDs and queue indices
    /// populated from [`Self::peek_prev_index`] and [`Self::peek_next_index`].
    pub fn snapshot_with_neighbors(&self) -> PlaybackSnapshot {
        let mut snap = self.snapshot.clone();
        let prev_index = self.peek_prev_index();
        let next_index = self.peek_next_index();
        snap.prev_queue_index = prev_index;
        snap.next_queue_index = next_index;
        snap.prev_track_id = prev_index
            .and_then(|idx| self.snapshot.queue.items.get(idx))
            .map(|t| t.id.clone());
        snap.next_track_id = next_index
            .and_then(|idx| self.snapshot.queue.items.get(idx))
            .map(|t| t.id.clone());
        snap
    }

    /// Advance to the next queue item (automatic transition, e.g. at
    /// end-of-track).
    ///
    /// * [`RepeatMode::One`]: restarts the current track.
    /// * [`RepeatMode::All`]: wraps at the end (reshuffling first when
    ///   shuffle is on so the new cycle differs from the last one).
    /// * [`RepeatMode::Off`]: stops at the end.
    /// * Shuffle is honoured through the internally maintained playback
    ///   order.
    /// * With a loaded queue but nothing focused (and no video on screen)
    ///   the first queue item starts playing.
    pub fn next(&mut self) -> Advance {
        self.advance_next_internal(false)
    }

    /// Advance to the next queue item on an explicit user action (Next
    /// button).
    ///
    /// Unlike [`Self::next`] — which restarts the current track for automatic
    /// end-of-track transitions under [`RepeatMode::One`] — an explicit Next
    /// always moves past the focused item: it steps to the following track in
    /// playback order and wraps around to the first one at the end of the
    /// queue under [`RepeatMode::One`] and [`RepeatMode::All`]
    /// ([`RepeatMode::Off`] still stops at the end). Shuffle, the
    /// nothing-focused startup path and the video-occupied guard behave
    /// exactly as in [`Self::next`].
    ///
    /// Landing back on the same item (a one-track queue) reports
    /// [`NextOutcome::Restarted`] instead of a media reload.
    pub fn advance_next_user(&mut self) -> NextOutcome {
        let before = self.snapshot.queue.current_index;
        let advance = self.advance_next_internal(true);
        let landed_on_same = before.is_some() && before == self.snapshot.queue.current_index;
        let focused = self.snapshot.current_track.clone();
        match (advance, landed_on_same, focused) {
            (Advance::Stopped, _, _) | (_, _, None) => NextOutcome::Stopped,
            (_, true, Some(track)) => {
                // Wrapped back onto the same item (one-track queue): the
                // track restarts instead of a new piece of media loading.
                NextOutcome::Restarted(track)
            }
            (Advance::Advanced, _, Some(track)) => NextOutcome::Advanced(track),
            (Advance::Restarted, _, Some(track)) => NextOutcome::Restarted(track),
        }
    }

    /// Shared body of [`Self::next`] and [`Self::advance_next_user`].
    /// `user_initiated` lifts the [`RepeatMode::One`] restart in favour of a
    /// real advance that still wraps around at the end of the queue.
    fn advance_next_internal(&mut self, user_initiated: bool) -> Advance {
        let queue_len = self.snapshot.queue.items.len();
        if queue_len == 0 {
            return Advance::Stopped;
        }
        let focused = self.snapshot.queue.current_index;
        if self.snapshot.current_track.is_none() {
            if focused.is_none() && self.snapshot.current_video.is_none() {
                return self.jump_to(0);
            }
            return Advance::Stopped;
        }
        let Some(current) = focused else {
            return Advance::Stopped;
        };
        if self.snapshot.queue.repeat == RepeatMode::One && !user_initiated {
            return self.restart_current();
        }
        let wrap_at_end = match self.snapshot.queue.repeat {
            RepeatMode::All => true,
            RepeatMode::One => user_initiated,
            RepeatMode::Off => false,
        };
        let target = if self.snapshot.queue.shuffle {
            let position = self
                .shuffle_order
                .iter()
                .position(|&index| index == current)
                .unwrap_or(0);
            self.shuffle_order.get(position + 1).copied()
        } else {
            current.checked_add(1).filter(|&index| index < queue_len)
        };
        match target {
            Some(index) => self.jump_to(index),
            None if wrap_at_end => {
                if self.snapshot.queue.shuffle && queue_len > 1 {
                    self.queue_edited();
                    self.rebuild_order();
                    let index = self.shuffle_order.iter().find(|&&index| index != current);
                    self.jump_to(index.copied().unwrap_or(0))
                } else {
                    self.jump_to(0)
                }
            }
            None => {
                self.snapshot.status = PlaybackStatus::Stopped;
                self.snapshot.position_ms = 0;
                Advance::Stopped
            }
        }
    }

    /// Step back in the queue. Beyond [`RESTART_THRESHOLD_MS`] into the
    /// current track this restarts the track instead (standard player
    /// behaviour). At the very beginning it wraps to the last item under
    /// [`RepeatMode::All`], otherwise it restarts the current track.
    pub fn prev(&mut self) -> Advance {
        let queue_len = self.snapshot.queue.items.len();
        if queue_len == 0 {
            return Advance::Stopped;
        }
        let focused = self.snapshot.queue.current_index;
        if self.snapshot.current_track.is_none() {
            if focused.is_none() && self.snapshot.current_video.is_none() {
                return self.jump_to(0);
            }
            return Advance::Stopped;
        }
        let Some(current) = focused else {
            return Advance::Stopped;
        };
        if self.snapshot.position_ms > RESTART_THRESHOLD_MS {
            return self.restart_current();
        }
        let target = if self.snapshot.queue.shuffle {
            let position = self
                .shuffle_order
                .iter()
                .position(|&index| index == current)
                .unwrap_or(0);
            if position == 0 {
                None
            } else {
                self.shuffle_order.get(position - 1).copied()
            }
        } else if current == 0 {
            None
        } else {
            Some(current - 1)
        };
        match target {
            Some(index) => self.jump_to(index),
            None => match self.snapshot.queue.repeat {
                RepeatMode::All => {
                    let index = if self.snapshot.queue.shuffle {
                        self.shuffle_order[queue_len - 1]
                    } else {
                        queue_len - 1
                    };
                    self.jump_to(index)
                }
                _ => self.restart_current(),
            },
        }
    }

    /// Toggle shuffle playback order.
    pub fn set_shuffle(&mut self, on: bool) {
        if self.snapshot.queue.shuffle != on {
            self.queue_edited();
            self.snapshot.queue.shuffle = on;
            self.rebuild_order();
        }
    }

    /// Set the repeat mode. Repeating everything means repeating what the
    /// listener chose, so the radio songs still to come make way.
    pub fn set_repeat(&mut self, mode: RepeatMode) {
        self.snapshot.queue.repeat = mode;
        if mode == RepeatMode::All {
            self.drop_upcoming_radio();
        }
    }

    /// Switch whether similar music follows the queue. Switching it off also
    /// drops the radio songs still to come.
    pub fn set_autoplay_radio(&mut self, on: bool) {
        self.snapshot.queue.autoplay_radio = on;
        if !on {
            self.drop_upcoming_radio();
        }
    }

    /// Set output volume, clamped to `0.0..=1.0`.
    pub fn set_volume(&mut self, volume: f32) {
        self.snapshot.volume = volume.clamp(0.0, 1.0);
    }

    /// Toggle mute.
    pub fn set_muted(&mut self, muted: bool) {
        self.snapshot.muted = muted;
    }

    /// Compute the effective playback position for a seek without mutating state.
    pub fn preview_seek_effective(&self, position_ms: u64) -> u64 {
        if let Some((start, end)) = self.snapshot.ab_loop {
            if end > start && position_ms >= end {
                return start;
            }
        }
        if self.snapshot.duration_ms > 0 {
            position_ms.min(self.snapshot.duration_ms)
        } else {
            position_ms
        }
    }

    /// Update the playback position. Clamped to the track duration and, when
    /// an AB loop is active, wrapped back to the loop start at the loop end.
    pub fn set_position(&mut self, position_ms: u64) {
        self.snapshot.position_ms = self.preview_seek_effective(position_ms);
    }

    /// Alias of [`Self::set_position`] for seek actions.
    pub fn seek(&mut self, position_ms: u64) {
        self.set_position(position_ms);
    }

    /// Seek via [`Self::set_position`] and return the resulting effective position.
    pub fn seek_effective(&mut self, position_ms: u64) -> u64 {
        self.set_position(position_ms);
        self.snapshot.position_ms
    }

    // --------------------------------------------------------------- queue

    /// Add a track behind everything the listener chose, without focusing it.
    /// Returns the new item's index.
    ///
    /// Radio songs still to come stay behind it. While one of them is playing,
    /// the new track is next. With shuffle on it lands somewhere among the
    /// listener's tracks still to come, and the played ones never reappear.
    pub fn enqueue(&mut self, track: Track) -> usize {
        self.ensure_order();
        let after_current = self.current_index().map_or(0, |current| current + 1);
        let index = self.chosen_len().max(after_current);
        let slot = self.upcoming_slot(index);
        self.insert_chosen(track, index, slot);
        index
    }

    /// Insert directly after the current track in both queue and playback order.
    pub fn enqueue_next(&mut self, track: Track) -> usize {
        self.ensure_order();
        let index = self.current_index().map_or(0, |current| current + 1);
        let slot = self.focus_slot().map_or(0, |slot| slot + 1);
        self.insert_chosen(track, index, slot);
        index
    }

    // ---------------------------------------------------------- radio tail

    /// Whether similar music has to be lined up now: it is switched on, nothing
    /// repeats, and at most one track is left after the current one.
    pub fn wants_radio(&self) -> bool {
        let queue = &self.snapshot.queue;
        queue.autoplay_radio
            && queue.repeat == RepeatMode::Off
            && self.snapshot.current_track.is_some()
            && queue.current_index.is_some()
            && self.queue_tail().len() <= 2
    }

    /// The track the radio follows on from: the last one the listener chose, in
    /// the order they hear it. Local files are passed over, nothing online
    /// resembles them.
    pub fn radio_seed(&self) -> Option<&Track> {
        let chosen = self.chosen_len();
        let order = self.shuffle_order.iter().rev();
        order
            .filter(|&&index| index < chosen)
            .filter_map(|&index| self.snapshot.queue.items.get(index))
            .find(|track| track.source != MediaSource::Local)
    }

    /// Append songs the app picked itself. They start the radio tail or make it
    /// longer. Nothing before them moves, so a removal can still be undone.
    pub fn append_radio(&mut self, tracks: Vec<Track>) {
        if tracks.is_empty() {
            return;
        }
        self.ensure_order();
        let queue = &mut self.snapshot.queue;
        let start = queue.items.len();
        queue.radio_from.get_or_insert(start);
        queue.items.extend(tracks);
        queue.revision = queue.revision.wrapping_add(1);
        self.shuffle_order.extend(start..queue.items.len());
    }

    /// Drop the radio songs still to come. Those heard already stay behind the
    /// current one, so Previous still reaches them.
    pub fn drop_upcoming_radio(&mut self) {
        let Some(from) = self.snapshot.queue.radio_from else {
            return;
        };
        let keep = from.max(self.current_index().map_or(0, |current| current + 1));
        if keep >= self.queue_len() {
            return;
        }
        self.queue_edited();
        self.snapshot.queue.items.truncate(keep);
        self.shuffle_order.retain(|&index| index < keep);
        self.set_chosen_len(from);
    }

    /// How many items, from the front, the listener chose.
    fn chosen_len(&self) -> usize {
        let len = self.queue_len();
        self.snapshot
            .queue
            .radio_from
            .map_or(len, |from| from.min(len))
    }

    fn set_chosen_len(&mut self, chosen: usize) {
        self.snapshot.queue.radio_from = (chosen < self.queue_len()).then_some(chosen);
    }

    /// Radio songs still to come make way for the same recording at `index`.
    fn drop_radio_copies(&mut self, index: usize) {
        let upcoming = self.current_index().map_or(0, |current| current + 1);
        let first = self.chosen_len().max(upcoming).max(index + 1);
        let len = self.queue_len();
        if first >= len {
            return;
        }
        let key = RecordingKey::of(&self.snapshot.queue.items[index]);
        for copy in (first..len).rev() {
            if RecordingKey::of(&self.snapshot.queue.items[copy]) == key {
                self.take_item(copy);
            }
        }
    }

    /// Put a track the listener chose at `index` in the queue and at `slot` in
    /// the playback order. Radio songs in front of it have been heard, or were
    /// put there by the listener, and count as chosen from now on.
    fn insert_chosen(&mut self, track: Track, index: usize, slot: usize) {
        self.queue_edited();
        let chosen = self.chosen_len().max(index) + 1;
        self.snapshot.queue.items.insert(index, track);
        if let Some(current) = &mut self.snapshot.queue.current_index
            && *current >= index
        {
            *current += 1;
        }
        for queued in &mut self.shuffle_order {
            if *queued >= index {
                *queued += 1;
            }
        }
        let slot = if self.snapshot.queue.shuffle {
            slot
        } else {
            index
        };
        self.shuffle_order.insert(slot, index);
        self.set_chosen_len(chosen);
        self.drop_radio_copies(index);
    }

    /// Take an item out of the queue and the playback order. Returns it with
    /// its former slot in that order. The caller moves the focus when it was on
    /// this item.
    fn take_item(&mut self, index: usize) -> (Track, usize) {
        self.ensure_order();
        let chosen = self.chosen_len();
        let slot = self
            .shuffle_order
            .iter()
            .position(|&queued| queued == index)
            .expect("the order covers every item");
        self.shuffle_order.remove(slot);
        for queued in &mut self.shuffle_order {
            if *queued > index {
                *queued -= 1;
            }
        }
        if let Some(current) = &mut self.snapshot.queue.current_index
            && *current > index
        {
            *current -= 1;
        }
        let track = self.snapshot.queue.items.remove(index);
        self.set_chosen_len(chosen - usize::from(index < chosen));
        (track, slot)
    }

    fn focus_slot(&self) -> Option<usize> {
        let current = self.current_index()?;
        self.shuffle_order
            .iter()
            .position(|&index| index == current)
    }

    /// A slot for a new item among the listener's tracks still to come: a random
    /// one, or the last while nothing plays. `upcoming_radio` is where the radio
    /// songs still to come start in the queue.
    fn upcoming_slot(&mut self, upcoming_radio: usize) -> usize {
        let end = self
            .shuffle_order
            .iter()
            .position(|&index| index >= upcoming_radio)
            .unwrap_or(self.shuffle_order.len());
        match self.focus_slot() {
            Some(focus) if self.snapshot.queue.shuffle => {
                let first = (focus + 1).min(end);
                first + self.random_below(end - first + 1)
            }
            _ => end,
        }
    }

    /// Move a queue item from `from` to `to` (final position). Keeps the
    /// focused item focused. Out-of-range indices or a no-op move are
    /// rejected with `false`.
    pub fn reorder_queue(&mut self, from: usize, to: usize) -> bool {
        let len = self.snapshot.queue.items.len();
        if from >= len || to >= len || from == to {
            return false;
        }
        self.ensure_order();
        self.queue_edited();
        let chosen = self.chosen_len();
        let item = self.snapshot.queue.items.remove(from);
        self.snapshot.queue.items.insert(to, item);
        let moved = |index: usize| {
            if index == from {
                return to;
            }
            let index = index - usize::from(from < index);
            index + usize::from(to <= index)
        };
        let queue = &mut self.snapshot.queue;
        queue.current_index = queue.current_index.map(moved);
        let picked_from_radio = from >= chosen && to < chosen;
        self.set_chosen_len(match (from >= chosen, to >= chosen) {
            (true, false) => chosen + 1,
            // A track of the listener's in between radio songs: they put it there, so
            // the ones before it are part of what they want to hear.
            (false, true) => to + 1,
            _ => chosen,
        });
        if !self.snapshot.queue.shuffle {
            self.rebuild_order();
            return true;
        }
        for index in &mut self.shuffle_order {
            *index = moved(*index);
        }
        // Shuffle leaves the radio in the order of the list.
        let chosen = self.chosen_len();
        self.shuffle_order.retain(|&index| index < chosen);
        if picked_from_radio && self.current_index() != Some(to) {
            self.shuffle_order.retain(|&index| index != to);
            let slot = self.upcoming_slot(chosen);
            self.shuffle_order.insert(slot, to);
        }
        self.shuffle_order.extend(chosen..len);
        true
    }

    /// Remove a queue item by index. Removing the focused item focuses the one
    /// that plays after it (the one before when it was last) and clears the
    /// player when the queue becomes empty. Returns `false` for out-of-range
    /// indices.
    pub fn remove_queue_item(&mut self, index: usize) -> bool {
        let len = self.snapshot.queue.items.len();
        if index >= len {
            return false;
        }
        let was_current = self.snapshot.queue.current_index == Some(index);
        let was_chosen = index < self.chosen_len();
        self.queue_edited();
        let (track, order_slot) = self.take_item(index);
        self.last_removal = Some(RemovedItem {
            index,
            track,
            order_slot,
            was_current,
            was_chosen,
            revision: self.snapshot.queue.revision,
        });
        if was_current {
            self.reset_transport();
            let new_len = self.snapshot.queue.items.len();
            if new_len == 0 {
                self.snapshot.queue.current_index = None;
                self.snapshot.current_track = None;
                self.snapshot.status = PlaybackStatus::Stopped;
                self.snapshot.duration_ms = 0;
            } else {
                let focus = self.shuffle_order[order_slot.min(new_len - 1)];
                self.snapshot.queue.current_index = Some(focus);
                self.load_current();
            }
        }
        true
    }

    fn queue_edited(&mut self) {
        self.snapshot.queue.revision = self.snapshot.queue.revision.wrapping_add(1);
        self.last_removal = None;
    }

    /// Whether the last removal can still be undone by a caller who saw the
    /// queue at `revision`. Radio songs added since then do not stand in the way.
    pub fn can_undo_removal(&self, revision: u64) -> bool {
        self.last_removal.as_ref().is_some_and(|removal| {
            (removal.revision..=self.snapshot.queue.revision).contains(&revision)
                && removal.index <= self.queue_len()
                && removal.order_slot <= self.shuffle_order.len()
        })
    }

    /// Undo only the most recent removal. Playback stays on the current
    /// track, even when a different occurrence of the same song is restored.
    pub fn undo_queue_removal(&mut self, revision: u64) -> bool {
        if !self.can_undo_removal(revision) {
            return false;
        }
        let RemovedItem {
            index,
            track,
            order_slot,
            was_current,
            was_chosen,
            revision: _,
        } = self.last_removal.take().expect("removal checked above");
        let chosen = self.chosen_len() + usize::from(was_chosen);
        self.queue_edited();
        for item in &mut self.shuffle_order {
            if *item >= index {
                *item += 1;
            }
        }
        self.shuffle_order.insert(order_slot, index);
        self.snapshot.queue.items.insert(index, track);
        self.set_chosen_len(chosen);
        let queue = &mut self.snapshot.queue;
        if let Some(current) = &mut queue.current_index {
            if *current >= index {
                *current += 1;
            }
        } else if was_current && queue.items.len() == 1 {
            queue.current_index = Some(0);
            if self.snapshot.current_video.is_none() {
                self.load_current();
            }
        }
        self.drop_radio_copies(index);
        true
    }

    /// Focus `index` in the existing queue and start loading it without
    /// rebuilding `shuffle_order` when the queue items are unchanged.
    pub fn jump_to_index(&mut self, index: usize) -> Option<Track> {
        let len = self.snapshot.queue.items.len();
        if index >= len {
            return None;
        }
        self.snapshot.queue.current_index = Some(index);
        if self.shuffle_order.len() != len || !self.shuffle_order.contains(&index) {
            self.rebuild_order();
        }
        self.show_axis(AppAxis::Music);
        self.snapshot.current_video = None;
        let track = self.snapshot.queue.items[index].clone();
        self.snapshot.duration_ms = track.duration_ms;
        self.snapshot.current_track = Some(track.clone());
        self.reset_transport();
        self.snapshot.status = PlaybackStatus::Loading;
        self.snapshot.next_queue_index = self.peek_next_index();
        self.snapshot.prev_queue_index = self.peek_prev_index();
        self.snapshot.next_track_id = self
            .snapshot
            .next_queue_index
            .and_then(|i| self.snapshot.queue.items.get(i))
            .map(|t| t.id.clone());
        self.snapshot.prev_track_id = self
            .snapshot
            .prev_queue_index
            .and_then(|i| self.snapshot.queue.items.get(i))
            .map(|t| t.id.clone());
        Some(track)
    }

    /// Replace the whole queue with `tracks` and start playing the item at
    /// `start_index` (clamped to the last item when out of range).
    ///
    /// Every previous item is dropped wholesale, so no stale entries or
    /// duplicates survive. `queue.current_index` is the only queue cursor and
    /// is set explicitly, clearing any stale focus. The shuffle playback
    /// order is rebuilt honouring `queue.shuffle`. The selected track is
    /// loaded with position 0 and the engine reports
    /// [`PlaybackStatus::Loading`] until audio actually starts; with an empty
    /// `tracks` the engine stops instead.
    ///
    /// Returns the selected track, or `None` when the replacement queue is
    /// empty.
    pub fn replace_queue(&mut self, tracks: Vec<Track>, start_index: usize) -> Option<Track> {
        self.queue_edited();
        self.snapshot.queue.items = tracks;
        self.snapshot.queue.radio_from = None;
        let selected = if self.snapshot.queue.items.is_empty() {
            self.snapshot.queue.current_index = None;
            None
        } else {
            let index = start_index.min(self.snapshot.queue.items.len() - 1);
            self.snapshot.queue.current_index = Some(index);
            Some(self.snapshot.queue.items[index].clone())
        };
        self.rebuild_order();
        match selected {
            Some(track) => {
                self.show_axis(AppAxis::Music);
                self.snapshot.current_video = None;
                self.snapshot.duration_ms = track.duration_ms;
                self.snapshot.current_track = Some(track.clone());
                self.reset_transport();
                self.snapshot.status = PlaybackStatus::Loading;
                Some(track)
            }
            None => {
                self.snapshot.current_track = None;
                self.snapshot.duration_ms = 0;
                self.reset_transport();
                self.snapshot.status = PlaybackStatus::Stopped;
                None
            }
        }
    }

    /// Remove every queue item and stop cleanly: the focus cursor and the
    /// loaded track are dropped, transport state resets and the engine
    /// reports [`PlaybackStatus::Stopped`]. Queue settings (`shuffle`,
    /// `repeat`, `autoplay_radio`) and any loaded video on the other axis are
    /// kept.
    pub fn clear_queue(&mut self) {
        self.queue_edited();
        self.snapshot.queue.items.clear();
        self.snapshot.queue.radio_from = None;
        self.snapshot.queue.current_index = None;
        self.shuffle_order.clear();
        self.snapshot.next_track_id = None;
        self.snapshot.prev_track_id = None;
        self.snapshot.next_queue_index = None;
        self.snapshot.prev_queue_index = None;
        self.snapshot.current_track = None;
        self.snapshot.duration_ms = 0;
        self.reset_transport();
        self.snapshot.status = PlaybackStatus::Stopped;
    }

    /// Where a list of `len` tracks starts when the listener named no track:
    /// anywhere with shuffle on, at the top otherwise.
    pub fn opening_index(&mut self, len: usize) -> usize {
        if self.snapshot.queue.shuffle && len > 0 {
            self.random_below(len)
        } else {
            0
        }
    }

    /// Number of queue items.
    pub fn queue_len(&self) -> usize {
        self.snapshot.queue.items.len()
    }

    /// Current item through the end of this pass, before repeat or radio can start a new one.
    pub fn queue_tail(&self) -> &[usize] {
        let start = self
            .snapshot
            .queue
            .current_index
            .and_then(|index| self.shuffle_order.iter().position(|&i| i == index))
            .unwrap_or(0);
        &self.shuffle_order[start..]
    }

    /// Focused queue index, if any.
    pub fn current_index(&self) -> Option<usize> {
        self.snapshot.queue.current_index
    }

    /// The queue as it has to be saved, with the playing order that a running
    /// player keeps to itself.
    pub fn queue_to_save(&self) -> QueueState {
        let mut queue = self.snapshot.queue.clone();
        if queue.shuffle {
            queue.order.clone_from(&self.shuffle_order);
        }
        queue
    }

    /// The internal playback order (queue indices). Identity when shuffle is
    /// off; the focused item is first when shuffle is on.
    pub fn shuffle_order(&self) -> &[usize] {
        &self.shuffle_order
    }

    // ------------------------------------------------------------ settings

    /// Set the AB loop. Equal points clear the loop; reversed points are
    /// normalised to `(start, end)`.
    pub fn set_ab_loop(&mut self, ab_loop: Option<(u64, u64)>) {
        self.snapshot.ab_loop = match ab_loop {
            Some((a, b)) if a != b => Some((a.min(b), a.max(b))),
            _ => None,
        };
    }

    /// Replace the equaliser settings.
    pub fn apply_eq(&mut self, eq: EqSettings) {
        self.snapshot.eq = eq;
    }

    /// Install a palette extracted from the current cover art.
    pub fn set_palette(&mut self, palette: AdaptivePalette) {
        self.snapshot.palette = palette;
    }

    // ------------------------------------------------------------- handoff

    /// Produce the payload for handing the current media over to the other
    /// axis (Music <-> YouTube) and flip the axis. The media objects and the
    /// queue are preserved so the receiving side can resume via
    /// [`Self::play_track`] / [`Self::play_video`]; the engine reports
    /// [`PlaybackStatus::Loading`] while the handoff is in flight. Returns
    /// `None` when nothing is loaded on the active axis.
    pub fn trigger_handoff(&mut self) -> Option<HandoffPayload> {
        let (media_id, to_axis) = match self.snapshot.axis {
            AppAxis::Music => {
                let id = self.snapshot.current_track.as_ref()?.id.clone();
                (id, AppAxis::YouTube)
            }
            AppAxis::YouTube => {
                let id = self.snapshot.current_video.as_ref()?.id.clone();
                (id, AppAxis::Music)
            }
        };
        let payload = HandoffPayload {
            from_axis: self.snapshot.axis,
            to_axis,
            media_id,
            position_ms: self.snapshot.position_ms,
            was_playing: self.snapshot.status == PlaybackStatus::Playing,
        };
        self.show_axis(to_axis);
        self.snapshot.status = PlaybackStatus::Loading;
        Some(payload)
    }

    // ------------------------------------------------------------ internals

    /// Reset transport bookkeeping for freshly loaded media.
    fn reset_transport(&mut self) {
        self.snapshot.position_ms = 0;
        self.snapshot.buffered_ms = 0;
        self.snapshot.cache_hit = false;
        self.snapshot.ab_loop = None;
    }

    /// Sync `current_track` and `duration_ms` from the focused queue item.
    fn load_current(&mut self) {
        if let Some(index) = self.snapshot.queue.current_index {
            if let Some(track) = self.snapshot.queue.items.get(index) {
                self.snapshot.duration_ms = track.duration_ms;
                self.snapshot.current_track = Some(track.clone());
                return;
            }
            // Dangling index: drop it and the loaded media with it.
            self.snapshot.queue.current_index = None;
        }
        self.snapshot.current_track = None;
    }

    /// Focus a queue item and start playing it.
    fn jump_to(&mut self, index: usize) -> Advance {
        self.snapshot.queue.current_index = Some(index);
        self.load_current();
        self.reset_transport();
        self.snapshot.status = PlaybackStatus::Playing;
        Advance::Advanced
    }

    /// Restart the focused track without a reload.
    fn restart_current(&mut self) -> Advance {
        self.load_current();
        self.snapshot.position_ms = 0;
        self.snapshot.status = PlaybackStatus::Playing;
        Advance::Restarted
    }

    /// Rebuild the playback order from scratch.
    fn rebuild_order(&mut self) {
        let mut rng = self.rng;
        self.shuffle_order = self.fresh_order(&mut rng);
        self.rng = rng;
    }

    /// A new playback order. Shuffle mixes what the listener chose, with the
    /// focused item first, and the radio tail follows as it is. Without shuffle,
    /// or once playback has reached the radio, the order is the list itself.
    fn fresh_order(&self, rng: &mut u64) -> Vec<usize> {
        let len = self.queue_len();
        let chosen = self.chosen_len();
        let current = self.current_index().filter(|&index| index < len);
        if !self.snapshot.queue.shuffle || current.is_some_and(|index| index >= chosen) {
            return (0..len).collect();
        }
        let mut rest: Vec<usize> = (0..chosen)
            .filter(|&index| Some(index) != current)
            .collect();
        Self::shuffle_slice_with_rng(rng, &mut rest);
        current.into_iter().chain(rest).chain(chosen..len).collect()
    }

    /// Rebuild the playback order when it does not cover the queue, for example
    /// after a restored queue was swapped in.
    fn ensure_order(&mut self) {
        let focus_missing = self.current_index().is_some() && self.focus_slot().is_none();
        if self.shuffle_order.len() != self.queue_len() || focus_missing {
            self.rebuild_order();
        }
    }

    /// Next xorshift64* value; never zero for a non-zero state.
    fn next_rand_from(rng: &mut u64) -> u64 {
        let mut x = *rng;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        *rng = x;
        x
    }

    /// In-place Fisher-Yates shuffle driven by a PRNG state.
    fn shuffle_slice_with_rng(rng: &mut u64, slice: &mut [usize]) {
        for i in (1..slice.len()).rev() {
            let j = (Self::next_rand_from(rng) % (i as u64 + 1)) as usize;
            slice.swap(i, j);
        }
    }

    /// A random number in `0..bound`. `bound` must not be zero.
    fn random_below(&mut self, bound: usize) -> usize {
        (Self::next_rand_from(&mut self.rng) % bound as u64) as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: &str, duration_ms: u64) -> Track {
        Track {
            id: id.to_string(),
            title: format!("Title {id}"),
            artist: "Artist".to_string(),
            artist_id: None,
            artists: Vec::new(),
            album: None,
            album_id: None,
            duration_ms,
            thumbnail_url: String::new(),
            is_explicit: false,
            is_liked: false,
            is_cached: false,
            source: MediaSource::YouTubeMusic,
            local_path: None,
        }
    }

    fn video(id: &str, duration_ms: u64) -> VideoItem {
        VideoItem {
            id: id.to_string(),
            title: format!("Video {id}"),
            channel: "Channel".to_string(),
            channel_id: None,
            channel_avatar: None,
            duration_ms,
            view_count_text: None,
            published_text: None,
            thumbnail_url: String::new(),
            description: None,
            is_short: false,
            chapters: Vec::new(),
        }
    }

    fn playing_queue(seed: u64) -> PlayerEngineState {
        let mut state = PlayerEngineState::new(seed);
        state.play_track(track("a", 100_000));
        state.set_status(PlaybackStatus::Playing);
        state.enqueue(track("b", 110_000));
        state.enqueue(track("c", 120_000));
        state
    }

    #[test]
    fn play_track_starts_empty_queue() {
        let mut state = PlayerEngineState::new(1);
        let added = state.play_track(track("a", 90_000));
        assert!(added);
        assert_eq!(state.queue_len(), 1);
        assert_eq!(state.current_index(), Some(0));
        assert_eq!(state.snapshot.axis, AppAxis::Music);
        assert_eq!(state.snapshot.status, PlaybackStatus::Loading);
        assert_eq!(state.snapshot.duration_ms, 90_000);
        assert_eq!(state.snapshot.position_ms, 0);
        assert!(state.snapshot.current_track.is_some());
    }

    #[test]
    fn only_a_real_change_of_side_counts() {
        let mut state = PlayerEngineState::new(1);
        let count = |state: &PlayerEngineState, what: &str, changed: bool, seen: &mut u64| {
            assert_eq!(state.snapshot.axis_revision > *seen, changed, "{what}");
            *seen = state.snapshot.axis_revision;
        };
        let mut seen = 0;
        state.play_track(track("a", 1));
        count(&state, "a song while music is up", false, &mut seen);
        state.play_video(video("v", 1));
        count(&state, "a video", true, &mut seen);
        state.play_video(video("v", 1));
        count(&state, "the same video from the top", true, &mut seen);
        state.set_position(1);
        state.set_status(PlaybackStatus::Paused);
        count(&state, "a pause", false, &mut seen);
        state.show_axis(AppAxis::Music);
        count(&state, "back to music", true, &mut seen);
        state.show_axis(AppAxis::Music);
        count(&state, "music again", false, &mut seen);
        assert_eq!(state.snapshot.current_video.as_ref().unwrap().id, "v");
        state.show_axis(AppAxis::YouTube);
        count(
            &state,
            "browsing videos while the song goes on",
            true,
            &mut seen,
        );
        state.switch_axis_preserve_session(AppAxis::YouTube, Some(video("a", 1)), None, true);
        count(&state, "the song goes on as its video", true, &mut seen);
        state.jump_to_index(0);
        count(&state, "a song from the queue", true, &mut seen);
    }

    #[test]
    fn play_track_focuses_existing_id_without_duplicate() {
        let mut state = playing_queue(2);
        let len_before = state.queue_len();
        let added = state.play_track(track("b", 110_000));
        assert!(!added);
        assert_eq!(state.queue_len(), len_before);
        assert_eq!(state.current_index(), Some(1));
        assert_eq!(state.snapshot.status, PlaybackStatus::Loading);
    }

    #[test]
    fn play_track_inserts_after_current() {
        let mut state = playing_queue(3);
        // Focused on "a" (0); playing "x" must land at index 1.
        let added = state.play_track(track("x", 80_000));
        assert!(added);
        assert_eq!(state.queue_len(), 4);
        assert_eq!(state.current_index(), Some(1));
        assert_eq!(state.snapshot.queue.items[1].id, "x");
        assert_eq!(state.snapshot.queue.items[0].id, "a");
    }

    #[test]
    fn play_video_switches_axis_and_clears_track_but_keeps_queue() {
        let mut state = playing_queue(4);
        let played = state.play_video(video("v1", 55_000));
        assert!(played);
        assert_eq!(state.snapshot.axis, AppAxis::YouTube);
        assert!(state.snapshot.current_video.is_some());
        assert!(state.snapshot.current_track.is_none());
        assert_eq!(state.snapshot.duration_ms, 55_000);
        assert_eq!(state.snapshot.status, PlaybackStatus::Loading);
        // Music queue survives for a later return.
        assert_eq!(state.queue_len(), 3);
        // Transport must not hijack the music queue while a video is loaded.
        assert_eq!(state.next(), Advance::Stopped);
    }

    #[test]
    fn next_advances_and_syncs_snapshot() {
        let mut state = playing_queue(5);
        assert_eq!(state.next(), Advance::Advanced);
        assert_eq!(state.current_index(), Some(1));
        assert_eq!(state.snapshot.current_track.as_ref().unwrap().id, "b");
        assert_eq!(state.snapshot.duration_ms, 110_000);
        assert_eq!(state.snapshot.status, PlaybackStatus::Playing);
        assert_eq!(state.snapshot.position_ms, 0);
    }

    #[test]
    fn next_at_end_repeat_off_stops() {
        let mut state = PlayerEngineState::new(6);
        for id in ["a", "b"] {
            state.enqueue(track(id, 10_000));
        }
        state.jump_to_index(1);
        state.set_status(PlaybackStatus::Playing);
        assert_eq!(state.next(), Advance::Stopped);
        assert_eq!(state.snapshot.status, PlaybackStatus::Stopped);
        assert_eq!(state.snapshot.position_ms, 0);
        // The last media stays visible for the UI.
        assert_eq!(state.snapshot.current_track.as_ref().unwrap().id, "b");
    }

    #[test]
    fn next_at_end_repeat_all_wraps() {
        let mut state = playing_queue(7);
        state.set_repeat(RepeatMode::All);
        state.next(); // a -> b
        state.next(); // b -> c
        assert_eq!(state.next(), Advance::Advanced); // c -> a
        assert_eq!(state.current_index(), Some(0));
    }

    #[test]
    fn next_repeat_one_restarts_current() {
        let mut state = playing_queue(8);
        state.set_repeat(RepeatMode::One);
        state.set_position(50_000);
        assert_eq!(state.next(), Advance::Restarted);
        assert_eq!(state.snapshot.current_track.as_ref().unwrap().id, "a");
        assert_eq!(state.snapshot.position_ms, 0);
        assert_eq!(state.snapshot.status, PlaybackStatus::Playing);
        assert_eq!(state.current_index(), Some(0));
    }

    #[test]
    fn prev_restarts_after_three_seconds() {
        let mut state = playing_queue(9);
        state.next(); // a -> b
        state.set_position(3_001);
        assert_eq!(state.prev(), Advance::Restarted);
        assert_eq!(state.snapshot.current_track.as_ref().unwrap().id, "b");
        assert_eq!(state.snapshot.position_ms, 0);
    }

    #[test]
    fn prev_steps_back_before_threshold() {
        let mut state = playing_queue(10);
        state.next(); // a -> b
        state.set_position(2_999);
        assert_eq!(state.prev(), Advance::Advanced);
        assert_eq!(state.current_index(), Some(0));
    }

    #[test]
    fn prev_at_start_repeat_all_wraps_to_last() {
        let mut state = playing_queue(11);
        state.set_repeat(RepeatMode::All);
        assert_eq!(state.prev(), Advance::Advanced);
        assert_eq!(state.current_index(), Some(2));
    }

    #[test]
    fn prev_at_start_repeat_off_restarts() {
        let mut state = playing_queue(12);
        state.set_position(1_000);
        assert_eq!(state.prev(), Advance::Restarted);
        assert_eq!(state.current_index(), Some(0));
        assert_eq!(state.snapshot.position_ms, 0);
    }

    #[test]
    fn shuffle_order_is_permutation_with_current_first() {
        let mut state = playing_queue(13);
        state.set_shuffle(true);
        let order = state.shuffle_order().to_vec();
        assert_eq!(order.first(), Some(&0));
        let mut sorted = order.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, vec![0, 1, 2]);
        // Deterministic for the same seed and history.
        let mut state2 = PlayerEngineState::new(13);
        state2.play_track(track("a", 100_000));
        state2.set_status(PlaybackStatus::Playing);
        state2.enqueue(track("b", 110_000));
        state2.enqueue(track("c", 120_000));
        state2.set_shuffle(true);
        assert_eq!(state2.shuffle_order(), order.as_slice());
    }

    #[test]
    fn queue_tail_reports_exactly_what_is_left_in_this_pass() {
        for shuffle in [false, true] {
            for seed in 1..=12 {
                let mut state = playing_queue(seed);
                state.enqueue(track("b", 111_000));
                state.set_shuffle(shuffle);
                let order = state.queue_tail().to_vec();
                assert_eq!(order.len(), 4);
                for (pos, index) in order.iter().enumerate() {
                    assert_eq!(state.current_index(), Some(*index));
                    assert_eq!(state.queue_tail(), &order[pos..]);
                    assert_eq!(state.peek_next_index(), order.get(pos + 1).copied());
                    state.next();
                }
                state.clear_queue();
                assert!(state.queue_tail().is_empty());
            }
        }
    }

    #[test]
    fn shuffle_repeat_off_visits_every_track_then_stops() {
        let mut state = PlayerEngineState::new(14);
        for id in ["a", "b", "c", "d"] {
            state.enqueue(track(id, 10_000));
        }
        state.play_track(track("d", 10_000));
        state.set_status(PlaybackStatus::Playing);
        state.set_shuffle(true);
        let mut visited = vec![state.snapshot.current_track.as_ref().unwrap().id.clone()];
        for _ in 0..3 {
            assert_eq!(state.next(), Advance::Advanced);
            visited.push(state.snapshot.current_track.as_ref().unwrap().id.clone());
        }
        let mut unique = visited.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), 4);
        assert_eq!(state.next(), Advance::Stopped);
    }

    #[test]
    fn reorder_queue_keeps_current_focused() {
        // Case 1: moving the current item itself.
        let mut state = playing_queue(15);
        state.next(); // focus b (1)
        assert!(state.reorder_queue(1, 0));
        assert_eq!(state.current_index(), Some(0));
        assert_eq!(state.snapshot.current_track.as_ref().unwrap().id, "b");

        // Case 2: moving an item from before the current one.
        let mut state = playing_queue(16);
        state.next(); // focus b (1)
        assert!(state.reorder_queue(0, 2));
        assert_eq!(state.current_index(), Some(0));
        assert_eq!(state.snapshot.queue.items[2].id, "a");

        // Case 3: moving an item from after the current one to the front.
        let mut state = playing_queue(17);
        state.next(); // focus b (1)
        assert!(state.reorder_queue(2, 0));
        assert_eq!(state.current_index(), Some(2));
        assert_eq!(state.snapshot.queue.items[2].id, "b");
    }

    #[test]
    fn reorder_rejects_out_of_range_and_noops() {
        let mut state = playing_queue(18);
        assert!(!state.reorder_queue(0, 3));
        assert!(!state.reorder_queue(5, 0));
        assert!(!state.reorder_queue(1, 1));
        assert_eq!(state.current_index(), Some(0));
    }

    #[test]
    fn remove_item_before_current_shifts_index() {
        let mut state = playing_queue(19);
        state.next(); // focus b (1)
        assert!(state.remove_queue_item(0));
        assert_eq!(state.queue_len(), 2);
        assert_eq!(state.current_index(), Some(0));
        assert_eq!(state.snapshot.current_track.as_ref().unwrap().id, "b");
    }

    #[test]
    fn remove_current_advances_to_next() {
        let mut state = playing_queue(20);
        state.next(); // focus b (1)
        state.set_status(PlaybackStatus::Playing);
        assert!(state.remove_queue_item(1));
        assert_eq!(state.current_index(), Some(1));
        assert_eq!(state.snapshot.current_track.as_ref().unwrap().id, "c");
        assert_eq!(state.snapshot.status, PlaybackStatus::Playing);
        assert_eq!(state.snapshot.position_ms, 0);
        assert_eq!(state.snapshot.duration_ms, 120_000);
    }

    #[test]
    fn removing_the_song_that_plays_goes_on_in_playing_order() {
        for seed in 1..=40 {
            let mut state = PlayerEngineState::new(seed);
            state.set_shuffle(true);
            let list = ["a", "b", "c", "d"].map(|id| track(id, 1)).to_vec();
            state.replace_queue(list, 0);
            state.append_radio(vec![track("r1", 1)]);
            for _ in 0..4 {
                let next = state.peek_next().unwrap().id;
                assert!(state.remove_queue_item(state.current_index().unwrap()));
                let now = state.snapshot.current_track.clone().unwrap().id;
                assert_eq!(now, next, "seed {seed}");
            }
            assert_eq!(
                ids(&state),
                "| [r1]",
                "every chosen song came before the radio"
            );
        }
    }

    #[test]
    fn remove_last_item_clears_state() {
        let mut state = PlayerEngineState::new(21);
        state.play_track(track("a", 10_000));
        state.set_status(PlaybackStatus::Playing);
        assert!(state.remove_queue_item(0));
        assert_eq!(state.queue_len(), 0);
        assert_eq!(state.current_index(), None);
        assert!(state.snapshot.current_track.is_none());
        assert_eq!(state.snapshot.status, PlaybackStatus::Stopped);
    }

    #[test]
    fn undo_queue_removal_preserves_duplicates_shuffle_cursor_and_timing() {
        for shuffle in [false, true] {
            for index in 0..5 {
                let mut state = PlayerEngineState::new(121);
                let songs = vec![
                    track("a", 10),
                    track("dup", 20),
                    track("b", 30),
                    track("dup", 40),
                    track("c", 50),
                ];
                state.replace_queue(songs.clone(), 3);
                state.set_shuffle(shuffle);
                state.set_status(PlaybackStatus::Playing);
                let order = state.shuffle_order().to_vec();
                let rev = state.snapshot.queue.revision;
                assert!(state.remove_queue_item(index));
                assert!(!state.undo_queue_removal(rev));
                let revision = state.snapshot.queue.revision;
                state.set_position(4);
                let current = state.snapshot.current_track.clone();
                assert!(state.undo_queue_removal(revision));
                assert_eq!(state.snapshot.queue.items, songs);
                assert_eq!(state.shuffle_order(), order);
                assert_eq!(state.snapshot.current_track, current);
                assert_eq!(
                    state.snapshot.current_track.as_ref(),
                    songs.get(state.current_index().unwrap())
                );
                assert_eq!(state.snapshot.position_ms, 4);
                assert_eq!(state.snapshot.status, PlaybackStatus::Playing);
                assert!(!state.undo_queue_removal(revision));
            }
        }
    }

    #[test]
    fn undo_queue_removal_expires_on_edits_even_if_ids_and_count_match() {
        let mut state = playing_queue(22);
        state.remove_queue_item(1);
        let revision = state.snapshot.queue.revision;
        let mut copy = state.clone();
        copy.enqueue_next(track("b", 110_000));
        copy.remove_queue_item(1);
        assert!(!copy.undo_queue_removal(revision));
        assert!(copy.undo_queue_removal(copy.snapshot.queue.revision));
        for edit in 0..5 {
            let mut changed = state.clone();
            match edit {
                0 => {
                    changed.reorder_queue(0, 1);
                }
                1 => {
                    changed.enqueue(track("extra", 5));
                }
                2 => {
                    changed.clear_queue();
                }
                3 => {
                    changed.replace_queue(changed.snapshot.queue.items.clone(), 0);
                }
                _ => changed.set_shuffle(true),
            }
            assert!(!changed.undo_queue_removal(revision));
            assert!(!changed.undo_queue_removal(changed.snapshot.queue.revision));
        }
    }

    #[test]
    fn undo_queue_removal_of_the_last_song_does_not_start_playback() {
        let mut state = PlayerEngineState::default();
        state.play_track(track("last", 1_000));
        state.remove_queue_item(0);
        assert!(state.undo_queue_removal(state.snapshot.queue.revision));
        assert_eq!(state.snapshot.status, PlaybackStatus::Stopped);
        assert_eq!(state.current_index(), Some(0));
        assert_eq!(state.snapshot.duration_ms, 1000);
    }

    #[test]
    fn remove_rejects_out_of_range() {
        let mut state = playing_queue(22);
        assert!(!state.remove_queue_item(3));
        assert_eq!(state.queue_len(), 3);
    }

    #[test]
    fn enqueue_appends_without_focusing() {
        let mut state = playing_queue(23);
        let index = state.enqueue(track("z", 5_000));
        assert_eq!(index, 3);
        assert_eq!(state.current_index(), Some(0));
        assert_eq!(state.snapshot.queue.items[3].id, "z");
    }

    #[test]
    fn ab_loop_normalization() {
        let mut state = playing_queue(24);
        state.set_ab_loop(Some((40_000, 10_000)));
        assert_eq!(state.snapshot.ab_loop, Some((10_000, 40_000)));
        state.set_ab_loop(Some((7_000, 7_000)));
        assert_eq!(state.snapshot.ab_loop, None);
        state.set_ab_loop(Some((1_000, 2_000)));
        state.set_ab_loop(None);
        assert_eq!(state.snapshot.ab_loop, None);
    }

    #[test]
    fn apply_eq_and_set_palette_update_snapshot() {
        let mut state = playing_queue(25);
        let mut eq = EqSettings::default();
        eq.preset = "Bass Boost".to_string();
        eq.bands_db[0] = 6.0;
        eq.enabled = false;
        state.apply_eq(eq.clone());
        assert_eq!(state.snapshot.eq, eq);
        let palette = AdaptivePalette {
            ambient_primary: "oklch(0.3 0.1 30)".to_string(),
            ..AdaptivePalette::default()
        };
        state.set_palette(palette.clone());
        assert_eq!(state.snapshot.palette, palette);
    }

    #[test]
    fn handoff_from_music_payload_and_axis_flip() {
        let mut state = playing_queue(26);
        state.set_status(PlaybackStatus::Playing);
        state.set_position(42_000);
        let payload = state.trigger_handoff().expect("handoff payload");
        assert_eq!(payload.from_axis, AppAxis::Music);
        assert_eq!(payload.to_axis, AppAxis::YouTube);
        assert_eq!(payload.media_id, "a");
        assert_eq!(payload.position_ms, 42_000);
        assert!(payload.was_playing);
        assert_eq!(state.snapshot.axis, AppAxis::YouTube);
        assert_eq!(state.snapshot.status, PlaybackStatus::Loading);
        // Media survives the flip so the other axis can resume it.
        assert!(state.snapshot.current_track.is_some());
    }

    #[test]
    fn handoff_from_video_payload_and_back() {
        let mut state = PlayerEngineState::new(27);
        state.play_video(video("v9", 65_000));
        // Paused media hands off with was_playing = false.
        state.set_status(PlaybackStatus::Paused);
        state.set_position(12_345);
        let payload = state.trigger_handoff().expect("handoff payload");
        assert_eq!(payload.from_axis, AppAxis::YouTube);
        assert_eq!(payload.to_axis, AppAxis::Music);
        assert_eq!(payload.media_id, "v9");
        assert_eq!(payload.position_ms, 12_345);
        assert!(!payload.was_playing);
        assert_eq!(state.snapshot.axis, AppAxis::Music);
        // The flipped state has no track loaded, so a further handoff is a no-op.
        assert_eq!(state.trigger_handoff(), None);
    }

    #[test]
    fn handoff_without_media_returns_none() {
        let mut state = PlayerEngineState::new(28);
        assert_eq!(state.trigger_handoff(), None);
        // On the video axis with no video loaded either.
        state.set_axis(AppAxis::YouTube);
        assert_eq!(state.trigger_handoff(), None);
    }

    #[test]
    fn set_axis_clears_opposite_media() {
        let mut state = playing_queue(29);
        state.play_video(video("v1", 5_000));
        state.set_axis(AppAxis::YouTube);
        assert!(state.snapshot.current_track.is_none());
        state.set_axis(AppAxis::Music);
        assert!(state.snapshot.current_video.is_none());
        assert_eq!(state.snapshot.axis, AppAxis::Music);
    }

    #[test]
    fn set_position_clamps_to_duration() {
        let mut state = playing_queue(30);
        state.set_status(PlaybackStatus::Playing);
        state.set_position(500_000);
        assert_eq!(state.snapshot.position_ms, 100_000);
    }

    #[test]
    fn set_position_wraps_within_ab_loop() {
        let mut state = playing_queue(31);
        state.set_status(PlaybackStatus::Playing);
        state.set_ab_loop(Some((10_000, 20_000)));
        state.set_position(19_999);
        assert_eq!(state.snapshot.position_ms, 19_999);
        state.set_position(20_000);
        assert_eq!(state.snapshot.position_ms, 10_000);
    }

    #[test]
    fn volume_is_clamped() {
        let mut state = playing_queue(32);
        state.set_volume(2.0);
        assert!((state.snapshot.volume - 1.0).abs() < f32::EPSILON);
        state.set_volume(-1.0);
        assert!(state.snapshot.volume.abs() < f32::EPSILON);
        state.set_muted(true);
        assert!(state.snapshot.muted);
    }

    #[test]
    fn next_on_empty_queue_stops() {
        let mut state = PlayerEngineState::new(33);
        assert_eq!(state.next(), Advance::Stopped);
        assert_eq!(state.prev(), Advance::Stopped);
    }

    #[test]
    fn next_starts_first_item_when_nothing_focused() {
        let mut state = PlayerEngineState::new(34);
        state.enqueue(track("a", 10_000));
        state.enqueue(track("b", 20_000));
        assert_eq!(state.next(), Advance::Advanced);
        assert_eq!(state.current_index(), Some(0));
        assert_eq!(state.snapshot.status, PlaybackStatus::Playing);
    }

    #[test]
    fn peek_next_honors_repeat_and_shuffle_without_mutating() {
        let empty = PlayerEngineState::new(35);
        assert_eq!(empty.peek_next(), None);

        let mut unstarted = PlayerEngineState::new(36);
        unstarted.enqueue(track("a", 10_000));
        unstarted.enqueue(track("b", 20_000));
        assert_eq!(
            unstarted.peek_next().as_ref().map(|t| t.id.as_str()),
            Some("a")
        );
        assert_eq!(unstarted.current_index(), None);

        let mut seq = playing_queue(37);
        assert_eq!(seq.peek_next().as_ref().map(|t| t.id.as_str()), Some("b"));
        assert_eq!(seq.current_index(), Some(0));
        assert_eq!(seq.next(), Advance::Advanced);
        assert_eq!(seq.peek_next().as_ref().map(|t| t.id.as_str()), Some("c"));
        assert_eq!(seq.next(), Advance::Advanced);
        assert_eq!(seq.peek_next(), None);

        seq.set_repeat(RepeatMode::All);
        assert_eq!(seq.peek_next().as_ref().map(|t| t.id.as_str()), Some("a"));

        seq.set_repeat(RepeatMode::One);
        assert_eq!(seq.peek_next().as_ref().map(|t| t.id.as_str()), Some("c"));

        let mut shuffled = playing_queue(38);
        shuffled.set_shuffle(true);
        shuffled.set_repeat(RepeatMode::All);
        for _ in 0..8 {
            let peeked = shuffled.peek_next().expect("peeked track under repeat all");
            assert_eq!(shuffled.next(), Advance::Advanced);
            assert_eq!(
                shuffled.snapshot.current_track.as_ref().map(|t| &t.id),
                Some(&peeked.id)
            );
        }

        let mut on_video = playing_queue(39);
        on_video.play_video(video("v1", 30_000));
        assert_eq!(on_video.peek_next(), None);
    }

    #[test]
    fn switch_axis_preserve_session_keeps_media_queue_position_and_ab_loop() {
        let mut state = playing_queue(40);
        state.set_status(PlaybackStatus::Playing);
        state.set_position(42_000);
        state.set_ab_loop(Some((10_000, 60_000)));
        let queue_before = state.snapshot.queue.clone();

        state.switch_axis_preserve_session(AppAxis::YouTube, Some(video("a", 100_000)), None, true);
        assert_eq!(state.snapshot.axis, AppAxis::YouTube);
        assert_eq!(
            state.snapshot.current_track.as_ref().map(|t| t.id.as_str()),
            Some("a")
        );
        assert_eq!(
            state.snapshot.current_video.as_ref().map(|v| v.id.as_str()),
            Some("a")
        );
        assert_eq!(state.snapshot.position_ms, 42_000);
        assert_eq!(state.snapshot.ab_loop, Some((10_000, 60_000)));
        assert_eq!(state.snapshot.queue, queue_before);

        state.switch_axis_preserve_session(AppAxis::Music, None, None, false);
        assert_eq!(state.snapshot.axis, AppAxis::Music);
        assert!(state.snapshot.current_video.is_none());
        assert_eq!(
            state.snapshot.current_track.as_ref().map(|t| t.id.as_str()),
            Some("a")
        );
        assert_eq!(state.snapshot.position_ms, 42_000);
        assert_eq!(state.snapshot.ab_loop, Some((10_000, 60_000)));
        assert_eq!(state.snapshot.queue, queue_before);
    }

    // ------------------------------------------------- replace_queue tests

    #[test]
    fn replace_queue_replaces_items_and_focuses_start_index() {
        let mut state = playing_queue(41);
        state.next(); // focus "b"
        state.set_position(12_345);

        let selected = state.replace_queue(
            vec![
                track("n1", 30_000),
                track("n2", 40_000),
                track("n3", 50_000),
            ],
            1,
        );
        let selected = selected.expect("a track is selected");
        assert_eq!(selected.id, "n2");
        assert_eq!(state.queue_len(), 3);
        assert_eq!(state.current_index(), Some(1));
        // No stale old items or duplicates survive the replacement.
        for item in &state.snapshot.queue.items {
            assert!(item.id.starts_with('n'));
        }
        assert_eq!(state.snapshot.current_track.as_ref().unwrap().id, "n2");
        assert_eq!(state.snapshot.duration_ms, 40_000);
        assert_eq!(state.snapshot.position_ms, 0);
        assert_eq!(state.snapshot.status, PlaybackStatus::Loading);
        assert_eq!(state.snapshot.axis, AppAxis::Music);
        assert!(state.snapshot.current_video.is_none());
        assert!(state.snapshot.ab_loop.is_none());
    }

    #[test]
    fn replace_queue_clamps_out_of_range_start_index() {
        let mut state = PlayerEngineState::new(42);
        let selected = state.replace_queue(vec![track("n1", 30_000), track("n2", 40_000)], 9);
        assert_eq!(selected.as_ref().map(|t| t.id.as_str()), Some("n2"));
        assert_eq!(state.current_index(), Some(1));
        assert_eq!(state.shuffle_order(), &[0, 1]); // identity while shuffle is off
    }

    #[test]
    fn replace_queue_rebuilds_shuffle_order_honoring_flag() {
        let mut state = PlayerEngineState::new(43);
        state.set_shuffle(true);
        let selected = state.replace_queue(vec![track("n1", 30_000), track("n2", 40_000)], 1);
        assert_eq!(selected.as_ref().map(|t| t.id.as_str()), Some("n2"));
        assert_eq!(state.current_index(), Some(1));
        let order = state.shuffle_order().to_vec();
        let mut sorted = order.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, vec![0, 1]);
        // The rebuilt order honours shuffle and keeps the focused item first.
        assert_eq!(order.first(), Some(&1));
    }

    #[test]
    fn replace_queue_empty_stops_cleanly() {
        let mut state = playing_queue(44);
        state.set_shuffle(true);
        state.set_status(PlaybackStatus::Playing);
        state.set_position(7_000);

        assert_eq!(state.replace_queue(Vec::new(), 0), None);
        assert_eq!(state.queue_len(), 0);
        assert_eq!(state.current_index(), None);
        assert!(state.snapshot.current_track.is_none());
        assert_eq!(state.snapshot.duration_ms, 0);
        assert_eq!(state.snapshot.position_ms, 0);
        assert_eq!(state.snapshot.status, PlaybackStatus::Stopped);
        assert!(state.shuffle_order().is_empty());
    }

    #[test]
    fn replace_queue_keeps_next_working_after_replacement() {
        let mut state = PlayerEngineState::new(45);
        let selected = state
            .replace_queue(vec![track("n1", 10_000), track("n2", 20_000)], 0)
            .expect("selected");
        state.set_status(PlaybackStatus::Playing);
        assert_eq!(selected.id, "n1");
        assert_eq!(state.next(), Advance::Advanced);
        assert_eq!(state.snapshot.current_track.as_ref().unwrap().id, "n2");
    }

    #[test]
    fn clear_queue_stops_cleanly_and_keeps_settings() {
        let mut state = playing_queue(46);
        state.next();
        state.set_repeat(RepeatMode::All);
        state.set_shuffle(true);
        state.set_autoplay_radio(true);
        state.set_status(PlaybackStatus::Playing);
        state.set_position(9_000);

        state.clear_queue();
        assert_eq!(state.queue_len(), 0);
        assert_eq!(state.current_index(), None);
        assert!(state.snapshot.current_track.is_none());
        assert_eq!(state.snapshot.duration_ms, 0);
        assert_eq!(state.snapshot.position_ms, 0);
        assert_eq!(state.snapshot.status, PlaybackStatus::Stopped);
        assert!(state.shuffle_order().is_empty());
        // Only the items are cleared; user settings survive.
        assert!(state.snapshot.queue.shuffle);
        assert_eq!(state.snapshot.queue.repeat, RepeatMode::All);
        assert!(state.snapshot.queue.autoplay_radio);
    }

    // ------------------------------------------- advance_next_user tests

    #[test]
    fn advance_next_user_leaves_current_under_repeat_one() {
        let mut state = playing_queue(47);
        state.set_repeat(RepeatMode::One);
        state.set_position(50_000);
        // The automatic next still restarts under Repeat One.
        assert_eq!(state.next(), Advance::Restarted);
        assert_eq!(state.current_index(), Some(0));
        // ... while an explicit Next moves on to the next track.
        state.set_position(50_000);
        match state.advance_next_user() {
            NextOutcome::Advanced(advanced) => {
                assert_eq!(advanced.id, "b");
                assert_eq!(state.current_index(), Some(1));
                assert_eq!(state.snapshot.current_track.as_ref().unwrap().id, "b");
                assert_eq!(state.snapshot.position_ms, 0);
                assert_eq!(state.snapshot.status, PlaybackStatus::Playing);
            }
            other => panic!("expected Advanced, got {other:?}"),
        }
    }

    #[test]
    fn advance_next_user_wraps_at_end_under_repeat_one_and_all_but_off_stops() {
        // Repeat One on the last track wraps to the first.
        let mut state = playing_queue(48);
        state.jump_to_index(2);
        state.set_repeat(RepeatMode::One);
        match state.advance_next_user() {
            NextOutcome::Advanced(advanced) => {
                assert_eq!(advanced.id, "a");
                assert_eq!(state.current_index(), Some(0));
            }
            other => panic!("expected Advanced, got {other:?}"),
        }

        // Repeat All wraps as before.
        let mut state = playing_queue(49);
        state.jump_to_index(2);
        state.set_repeat(RepeatMode::All);
        match state.advance_next_user() {
            NextOutcome::Advanced(advanced) => assert_eq!(advanced.id, "a"),
            other => panic!("expected Advanced, got {other:?}"),
        }

        // Repeat Off stops at the end and keeps the last media visible.
        let mut state = playing_queue(50);
        state.jump_to_index(2);
        assert_eq!(state.advance_next_user(), NextOutcome::Stopped);
        assert_eq!(state.snapshot.status, PlaybackStatus::Stopped);
        assert_eq!(state.current_index(), Some(2));
        assert_eq!(state.snapshot.current_track.as_ref().unwrap().id, "c");
    }

    #[test]
    fn advance_next_user_single_track_reports_restarted() {
        let mut state = PlayerEngineState::new(51);
        state.play_track(track("a", 10_000));
        state.set_repeat(RepeatMode::One);
        match state.advance_next_user() {
            NextOutcome::Restarted(restarted) => {
                assert_eq!(restarted.id, "a");
                assert_eq!(state.current_index(), Some(0));
            }
            other => panic!("expected Restarted, got {other:?}"),
        }
    }

    #[test]
    fn advance_next_user_starts_queue_when_nothing_focused() {
        let mut state = PlayerEngineState::new(52);
        state.enqueue(track("a", 10_000));
        state.enqueue(track("b", 20_000));
        match state.advance_next_user() {
            NextOutcome::Advanced(advanced) => {
                assert_eq!(advanced.id, "a");
                assert_eq!(state.current_index(), Some(0));
                assert_eq!(state.snapshot.status, PlaybackStatus::Playing);
            }
            other => panic!("expected Advanced, got {other:?}"),
        }
    }

    // ---------------------------------------------------------- radio tail

    fn ids(state: &PlayerEngineState) -> String {
        let queue = &state.snapshot.queue;
        let mut out = Vec::new();
        for (index, item) in queue.items.iter().enumerate() {
            if queue.radio_from == Some(index) {
                out.push("|".to_owned());
            }
            let current = queue.current_index == Some(index);
            out.push(if current {
                format!("[{}]", item.id)
            } else {
                item.id.clone()
            });
        }
        out.join(" ")
    }

    /// `x` playing, then three songs the app lined up.
    fn song_with_radio(seed: u64) -> PlayerEngineState {
        let mut state = PlayerEngineState::new(seed);
        state.set_autoplay_radio(true);
        state.play_track(track("x", 10_000));
        assert!(state.wants_radio());
        state.append_radio(["r1", "r2", "r3"].map(|id| track(id, 10_000)).to_vec());
        assert!(!state.wants_radio());
        assert_eq!(ids(&state), "[x] | r1 r2 r3");
        state
    }

    #[test]
    fn queued_songs_play_before_the_radio_and_survive_a_new_pick() {
        let mut state = song_with_radio(60);
        state.enqueue(track("m1", 10_000));
        state.enqueue(track("m2", 10_000));
        state.enqueue_next(track("m0", 10_000));
        assert_eq!(ids(&state), "[x] m0 m1 m2 | r1 r2 r3");
        assert_eq!(state.radio_seed().unwrap().id, "m2");

        state.play_track(track("y", 10_000));
        assert_eq!(ids(&state), "x [y] m0 m1 m2");
        // A queued song that is picked directly moves up instead of skipping the others.
        state.play_track(track("m2", 10_000));
        assert_eq!(ids(&state), "x y [m2] m0 m1");
        // The song that is on already only restarts.
        state.append_radio(vec![track("r4", 10_000)]);
        state.play_track(track("m2", 10_000));
        assert_eq!(ids(&state), "x y [m2] m0 m1 | r4");
    }

    #[test]
    fn songs_queued_while_nothing_plays_follow_the_first_pick() {
        let mut state = PlayerEngineState::new(61);
        state.enqueue(track("a", 10_000));
        state.enqueue(track("b", 10_000));
        state.play_track(track("y", 10_000));
        assert_eq!(ids(&state), "[y] a b");
    }

    #[test]
    fn a_pick_made_during_the_radio_keeps_previous_working() {
        let mut state = song_with_radio(62);
        state.next();
        state.next();
        assert_eq!(ids(&state), "x | r1 [r2] r3");
        state.enqueue(track("m", 10_000));
        assert_eq!(ids(&state), "x r1 [r2] m | r3");
        state.play_track(track("y", 10_000));
        assert_eq!(ids(&state), "x r1 r2 [y] m");
        state.prev();
        assert_eq!(state.snapshot.current_track.as_ref().unwrap().id, "r2");
    }

    #[test]
    fn radio_is_wanted_only_near_the_end_and_never_while_repeating() {
        let mut state = song_with_radio(63);
        state.jump_to_index(1);
        assert!(!state.wants_radio(), "two songs are left");
        state.next();
        assert!(state.wants_radio(), "one song is left");
        assert_eq!(state.radio_seed().unwrap().id, "x");
        state.set_repeat(RepeatMode::One);
        assert!(!state.wants_radio());
        state.set_repeat(RepeatMode::Off);
        state.set_autoplay_radio(false);
        assert_eq!(
            ids(&state),
            "x | r1 [r2]",
            "switching it off ends the music here"
        );
        assert!(!state.wants_radio());
        state.set_autoplay_radio(true);
        assert!(state.wants_radio());

        let mut state = song_with_radio(64);
        state.set_repeat(RepeatMode::All);
        assert_eq!(ids(&state), "[x]");
        assert_eq!(state.next(), Advance::Advanced);
        assert_eq!(state.current_index(), Some(0));

        let mut state = PlayerEngineState::new(65);
        state.set_autoplay_radio(true);
        assert!(!state.wants_radio(), "nothing to follow on from");
    }

    #[test]
    fn a_list_replaces_the_radio_and_clearing_forgets_it() {
        let mut state = song_with_radio(66);
        state.replace_queue(vec![track("a", 1), track("b", 2)], 1);
        assert_eq!(ids(&state), "a [b]");
        state.append_radio(vec![track("r9", 3)]);
        state.clear_queue();
        assert_eq!(state.snapshot.queue.radio_from, None);
        state.play_track(track("z", 4));
        assert_eq!(ids(&state), "[z]");
    }

    #[test]
    fn shuffle_mixes_the_listeners_songs_and_leaves_the_radio_last() {
        for seed in 1..40 {
            let mut state = PlayerEngineState::new(seed);
            let list = ["a", "b", "c", "d", "e"].map(|id| track(id, 1)).to_vec();
            state.replace_queue(list, 2);
            state.append_radio(vec![track("r1", 1), track("r2", 1)]);
            state.set_shuffle(true);
            state.enqueue(track("m", 1));
            let mut heard = vec![state.snapshot.current_track.clone().unwrap().id];
            while state.next() == Advance::Advanced {
                heard.push(state.snapshot.current_track.clone().unwrap().id);
            }
            assert_eq!(heard[0], "c");
            assert_eq!(&heard[6..], ["r1", "r2"], "{heard:?}");
            heard.sort();
            assert_eq!(heard, ["a", "b", "c", "d", "e", "m", "r1", "r2"]);
            // Reached with shuffle on, the radio goes on where it is.
            state.set_shuffle(false);
            state.jump_to_index(6);
            state.set_shuffle(true);
            assert_eq!(state.peek_next().unwrap().id, "r2");
        }
    }

    #[test]
    fn a_shuffled_list_does_not_always_open_with_its_first_song() {
        let mut state = PlayerEngineState::new(67);
        assert_eq!(state.opening_index(8), 0);
        state.set_shuffle(true);
        let starts: std::collections::HashSet<_> =
            (0..50).map(|_| state.opening_index(8)).collect();
        assert!(starts.len() > 4 && starts.iter().all(|&start| start < 8));
        assert_eq!(state.opening_index(0), 0);
    }

    #[test]
    fn a_removal_can_be_undone_after_the_radio_grew() {
        let mut state = PlayerEngineState::new(68);
        state.play_track(track("x", 1));
        state.enqueue(track("m", 1));
        state.remove_queue_item(1);
        let revision = state.snapshot.queue.revision;
        state.append_radio(vec![track("r1", 1), track("r2", 1)]);
        assert!(state.can_undo_removal(revision));
        assert!(state.undo_queue_removal(revision));
        assert_eq!(ids(&state), "[x] m | r1 r2");
        assert_eq!(state.shuffle_order(), &[0, 1, 2, 3]);
    }

    #[test]
    fn a_song_the_listener_queues_leaves_the_radio() {
        let mut state = song_with_radio(70);
        let mut other_upload = track("r2-video", 10_000);
        other_upload.title = "Title r2 【MV】".into();
        assert_eq!(state.enqueue_next(other_upload), 1);
        assert_eq!(ids(&state), "[x] r2-video | r1 r3");
        assert_eq!(state.enqueue(track("r1", 10_000)), 2);
        assert_eq!(ids(&state), "[x] r2-video r1 | r3");
        // Queueing the same song twice by hand is a choice.
        state.enqueue_next(track("r1", 10_000));
        assert_eq!(ids(&state), "[x] r1 r2-video r1 | r3");

        // What the radio already played stays reachable with Previous.
        let mut state = song_with_radio(71);
        state.next();
        state.next();
        state.enqueue(track("r1", 10_000));
        assert_eq!(ids(&state), "x r1 [r2] r1 | r3");
    }

    #[test]
    fn undoing_a_removal_does_not_double_a_song_the_radio_added_meanwhile() {
        for removed in ["m", "r1"] {
            let mut state = PlayerEngineState::new(72);
            state.play_track(track("x", 1));
            state.enqueue(track("m", 1));
            state.append_radio(vec![track("r1", 1), track("r2", 1)]);
            let index = if removed == "m" { 1 } else { 2 };
            state.remove_queue_item(index);
            let revision = state.snapshot.queue.revision;
            state.append_radio(vec![track(removed, 1), track("r3", 1)]);
            assert!(state.undo_queue_removal(revision));
            assert_eq!(ids(&state), "[x] m | r1 r2 r3");
        }
    }

    #[test]
    fn a_restart_goes_on_with_the_shuffled_order() {
        for seed in 1..=40 {
            let mut state = PlayerEngineState::new(seed);
            state.set_shuffle(true);
            let list = ["a", "b", "c", "d", "e"].map(|id| track(id, 1)).to_vec();
            state.replace_queue(list, 2);
            state.append_radio(vec![track("r1", 1), track("r2", 1)]);
            state.next();
            state.next();
            let saved = PlaybackSnapshot {
                queue: state.queue_to_save(),
                current_track: state.snapshot.current_track.clone(),
                ..PlaybackSnapshot::default()
            };
            let mut reopened = PlayerEngineState::from_snapshot(saved.clone(), seed + 1);
            assert_eq!(reopened.shuffle_order(), state.shuffle_order());
            assert_eq!(reopened.snapshot.queue, state.snapshot.queue);
            assert_eq!(reopened.peek_next(), state.peek_next());
            assert_eq!(reopened.peek_prev(), state.peek_prev());

            // An order that does not fit the list is made anew.
            for order in [vec![0, 1], vec![0; 7], vec![0, 1, 2, 3, 4, 5, 9]] {
                let mut damaged = saved.clone();
                damaged.queue.order = order;
                let reopened = PlayerEngineState::from_snapshot(damaged, seed);
                let mut order = reopened.shuffle_order().to_vec();
                order.sort_unstable();
                assert!(order.into_iter().eq(0..7));
            }
            reopened.set_shuffle(false);
            assert!(reopened.queue_to_save().order.is_empty());
        }
    }

    #[test]
    fn a_saved_queue_with_an_impossible_boundary_still_loads() {
        let mut snapshot = song_with_radio(69).snapshot;
        let restored = PlayerEngineState::from_snapshot(snapshot.clone(), 0);
        assert_eq!(ids(&restored), "[x] | r1 r2 r3");
        snapshot.queue.radio_from = Some(9);
        let restored = PlayerEngineState::from_snapshot(snapshot, 0);
        assert_eq!(ids(&restored), "[x] r1 r2 r3");
    }

    /// Whatever the listener does to the queue, their songs never end up in the part that a
    /// new pick throws away, and they play before it.
    #[test]
    fn no_edit_puts_a_listeners_song_into_the_radio() {
        for seed in 1..=400u64 {
            let mut dice = seed;
            let mut roll = |bound: usize| {
                (PlayerEngineState::next_rand_from(&mut dice) % bound as u64) as usize
            };
            let mut state = song_with_radio(seed);
            for step in 0..30 {
                let len = state.queue_len();
                let edit = roll(11);
                match edit {
                    0 => drop(state.enqueue(track(&format!("m{step}"), 1))),
                    1 => drop(state.enqueue_next(track(&format!("n{step}"), 1))),
                    2 if len > 1 => {
                        let from = roll(len);
                        let to = roll(len);
                        let moved = state.snapshot.queue.items[from].clone();
                        if state.reorder_queue(from, to) {
                            assert_eq!(state.snapshot.queue.items[to], moved);
                        }
                    }
                    3 if len > 1 => {
                        let before = state.snapshot.queue.clone();
                        let order = state.shuffle_order().to_vec();
                        state.remove_queue_item(roll(len));
                        if roll(2) == 0 {
                            assert!(state.undo_queue_removal(state.snapshot.queue.revision));
                            assert_eq!(state.snapshot.queue.items, before.items);
                            assert_eq!(state.snapshot.queue.radio_from, before.radio_from);
                            assert_eq!(state.shuffle_order(), order);
                        }
                    }
                    4 => state.set_shuffle(roll(2) == 0),
                    5 => state.append_radio(vec![track(&format!("r{seed}-{step}"), 1)]),
                    6 => drop(state.play_track(track(&format!("p{step}"), 1))),
                    7 if len > 0 => drop(state.jump_to_index(roll(len))),
                    8 => drop(state.advance_next_user()),
                    9 => drop(state.prev()),
                    _ => state.set_repeat([RepeatMode::Off, RepeatMode::All][roll(2)]),
                }
                let queue = &state.snapshot.queue;
                let from = queue.radio_from.unwrap_or(queue.items.len());
                let shown = ids(&state);
                assert!(queue.radio_from.is_none_or(|from| from < queue.items.len()));
                assert!(
                    queue.items[from..]
                        .iter()
                        .all(|item| item.id.starts_with('r')),
                    "seed {seed} step {step} edit {edit}: {shown}"
                );
                let mut order = state.shuffle_order().to_vec();
                order.sort_unstable();
                assert!(order.into_iter().eq(0..queue.items.len()), "{shown}");
                let first_radio = state.queue_tail().iter().position(|&index| index >= from);
                let after_radio = &state.queue_tail()[first_radio.unwrap_or(0)..];
                assert!(
                    first_radio.is_none() || after_radio.iter().all(|&index| index >= from),
                    "seed {seed} step {step} edit {edit}: {shown} {:?}",
                    state.shuffle_order()
                );
            }
        }
    }

    // ------------------------------------ shuffle prefix preservation tests

    #[test]
    fn enqueue_shuffle_preserves_played_prefix() {
        let mut state = PlayerEngineState::new(53);
        for id in ["a", "b", "c", "d", "e"] {
            state.enqueue(track(id, 10_000));
        }
        state.play_track(track("a", 10_000));
        state.set_status(PlaybackStatus::Playing);
        state.set_shuffle(true);
        // Advance twice so two shuffle slots are already played.
        assert_eq!(state.next(), Advance::Advanced);
        assert_eq!(state.next(), Advance::Advanced);

        let before = state.shuffle_order().to_vec();
        let current = state.current_index().expect("focused item");
        let current_pos = before
            .iter()
            .position(|&index| index == current)
            .expect("focused item in shuffle order");
        assert!(current_pos >= 1, "precondition: a prefix was played");

        let first_added = state.enqueue(track("x", 10_000));
        let second_added = state.enqueue(track("y", 10_000));
        assert_eq!(first_added, 5);
        assert_eq!(second_added, 6);

        let after = state.shuffle_order().to_vec();
        // The played prefix up to and including the focused slot is untouched.
        assert_eq!(&after[..=current_pos], &before[..=current_pos]);
        // The result is still a permutation of every queue index.
        let mut sorted = after.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, (0..7).collect::<Vec<usize>>());
        // No already-played item reappears in the unplayed suffix.
        for &played in &before[..current_pos] {
            assert!(!after[current_pos + 1..].contains(&played));
        }
        // The new items only show up after the focused slot.
        for new_index in [first_added, second_added] {
            assert!(!after[..=current_pos].contains(&new_index));
        }
        // The focused item is still focused and its media untouched.
        assert_eq!(state.current_index(), Some(current));
        assert_eq!(
            state.snapshot.current_track.as_ref().unwrap().id,
            state.snapshot.queue.items[current].id
        );
    }

    #[test]
    fn enqueue_shuffle_without_focus_keeps_order_and_appends() {
        let mut state = PlayerEngineState::new(54);
        for id in ["a", "b", "c"] {
            state.enqueue(track(id, 10_000));
        }
        state.set_shuffle(true);
        let before = state.shuffle_order().to_vec();
        assert_eq!(before.len(), 3);

        state.enqueue(track("x", 10_000));
        let after = state.shuffle_order().to_vec();
        // The untouched order stays as the prefix; the new item is appended.
        assert_eq!(&after[..3], &before[..]);
        let mut sorted = after.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, vec![0, 1, 2, 3]);
    }

    #[test]
    fn play_next_inserts_at_front_without_a_current_track() {
        let mut state = PlayerEngineState::new(50);
        state.set_shuffle(true);
        assert_eq!(state.enqueue_next(track("a", 10_000)), 0);
        assert_eq!(state.enqueue_next(track("b", 10_000)), 0);
        assert_eq!(state.shuffle_order(), &[0, 1]);
        assert_eq!(state.current_index(), None);
        assert!(state.snapshot.current_track.is_none());
        assert_eq!(state.peek_next().unwrap().id, "b");
        assert_eq!(state.next(), Advance::Advanced);
        assert_eq!(state.snapshot.current_track.unwrap().id, "b");
    }

    #[test]
    fn play_next_inserts_after_focus_in_linear_and_shuffled_order() {
        for shuffle in [false, true] {
            let mut state = playing_queue(53);
            state.set_shuffle(shuffle);
            assert_eq!(state.next(), Advance::Advanced);
            let current = state.current_index().unwrap();
            let current_id = state.snapshot.current_track.as_ref().unwrap().id.clone();
            let former_next = state.peek_next().unwrap().id;
            let insert_at = state.enqueue_next(track("x", 10_000));

            assert_eq!(insert_at, current + 1);
            assert_eq!(state.current_index(), Some(current));
            assert_eq!(state.snapshot.queue.items[insert_at].id, "x");
            assert_eq!(
                state.snapshot.current_track.as_ref().unwrap().id,
                current_id
            );
            assert_eq!(state.peek_next().unwrap().id, "x");
            assert_eq!(state.next(), Advance::Advanced);
            assert_eq!(state.snapshot.current_track.as_ref().unwrap().id, "x");
            assert_eq!(state.peek_next().unwrap().id, former_next);
            assert_eq!(state.prev(), Advance::Advanced);
            assert_eq!(state.snapshot.current_track.unwrap().id, current_id);
        }
    }

    #[test]
    fn enqueue_without_shuffle_keeps_identity_order() {
        let mut state = playing_queue(55);
        state.enqueue(track("z", 5_000));
        assert_eq!(state.shuffle_order(), &[0, 1, 2, 3]);
    }

    #[test]
    fn a_loop_goes_together_with_the_song_it_was_set_in() {
        let mut state = PlayerEngineState::new(7);
        state.replace_queue(vec![track("a", 5_000), track("b", 5_000)], 0);
        state.set_ab_loop(Some((500, 1_400)));
        assert!(state.remove_queue_item(0));
        assert_eq!(state.snapshot.current_track.as_ref().unwrap().id, "b");
        assert_eq!(state.snapshot.ab_loop, None);
    }

    #[test]
    fn jump_to_index_preserves_shuffle_order_and_queue_items() {
        for shuffle in [false, true] {
            let mut state = playing_queue(77);
            state.set_shuffle(shuffle);
            let order_before = state.shuffle_order().to_vec();
            let items_before: Vec<String> = state
                .snapshot
                .queue
                .items
                .iter()
                .map(|t| t.id.clone())
                .collect();

            let jumped = state.jump_to_index(2).expect("valid index");
            assert_eq!(jumped.id, "c");
            assert_eq!(state.current_index(), Some(2));
            assert_eq!(
                state.snapshot.current_track.as_ref().map(|t| t.id.as_str()),
                Some("c")
            );
            assert_eq!(state.snapshot.status, PlaybackStatus::Loading);
            assert_eq!(state.shuffle_order(), order_before.as_slice());
            let items_after: Vec<String> = state
                .snapshot
                .queue
                .items
                .iter()
                .map(|t| t.id.clone())
                .collect();
            assert_eq!(items_after, items_before);
            assert!(state.jump_to_index(99).is_none());
        }
    }

    #[test]
    fn peek_prev_follows_shuffle_order_and_repeat_mode() {
        let mut state = playing_queue(36);
        state.set_shuffle(true);
        assert_eq!(state.shuffle_order(), &[0, 2, 1]);
        assert!(state.peek_prev().is_none());

        state.set_repeat(RepeatMode::All);
        assert_eq!(state.peek_prev().as_ref().map(|t| t.id.as_str()), Some("b"));

        state.set_repeat(RepeatMode::Off);
        assert_eq!(state.next(), Advance::Advanced);
        assert_eq!(state.current_index(), Some(2));
        assert_eq!(state.peek_prev().as_ref().map(|t| t.id.as_str()), Some("a"));
    }

    #[test]
    fn peek_indices_and_snapshot_with_neighbors_cover_linear_and_shuffle() {
        let mut state = playing_queue(36);
        let snap = state.snapshot_with_neighbors();
        assert_eq!(snap.prev_queue_index, None);
        assert_eq!(snap.prev_track_id, None);
        assert_eq!(snap.next_queue_index, Some(1));
        assert_eq!(snap.next_track_id.as_deref(), Some("b"));

        state.set_repeat(RepeatMode::All);
        let snap = state.snapshot_with_neighbors();
        assert_eq!(snap.prev_queue_index, Some(2));
        assert_eq!(snap.prev_track_id.as_deref(), Some("c"));
        assert_eq!(snap.next_queue_index, Some(1));
        assert_eq!(snap.next_track_id.as_deref(), Some("b"));

        state.set_shuffle(true);
        assert_eq!(state.shuffle_order(), &[0, 2, 1]);
        let snap = state.snapshot_with_neighbors();
        assert_eq!(snap.prev_queue_index, Some(1));
        assert_eq!(snap.prev_track_id.as_deref(), Some("b"));
        assert_eq!(snap.next_queue_index, Some(2));
        assert_eq!(snap.next_track_id.as_deref(), Some("c"));

        state.clear_queue();
        let snap = state.snapshot_with_neighbors();
        assert_eq!(snap.prev_queue_index, None);
        assert_eq!(snap.next_queue_index, None);
        assert_eq!(snap.prev_track_id, None);
        assert_eq!(snap.next_track_id, None);
    }

    #[test]
    fn seek_effective_returns_clamped_and_ab_wrapped_position() {
        let mut state = playing_queue(12);
        assert_eq!(state.seek_effective(150_000), 100_000);
        state.set_ab_loop(Some((2_000, 6_000)));
        assert_eq!(state.seek_effective(6_500), 2_000);
    }

    #[test]
    fn clamp_playback_rate_handles_bounds_and_non_finite() {
        assert_eq!(clamp_playback_rate(0.1), PLAYBACK_RATE_MIN);
        assert_eq!(clamp_playback_rate(10.0), PLAYBACK_RATE_MAX);
        assert_eq!(clamp_playback_rate(2.5), 2.5);
        assert_eq!(clamp_playback_rate(f32::NAN), 1.0);
        assert_eq!(clamp_playback_rate(f32::INFINITY), 1.0);
    }

    #[test]
    fn replace_queue_on_nonempty_queue_with_duplicates_and_clear() {
        let mut state = playing_queue(19);
        let selected = state.replace_queue(
            vec![
                track("dup", 10_000),
                track("mid", 10_000),
                track("dup", 10_000),
            ],
            0,
        );
        assert_eq!(selected.as_ref().map(|t| t.id.as_str()), Some("dup"));
        assert_eq!(state.current_index(), Some(0));
        assert_eq!(state.queue_len(), 3);
        let snap = state.snapshot_with_neighbors();
        assert_eq!(snap.next_queue_index, Some(1));
        assert_eq!(snap.next_track_id.as_deref(), Some("mid"));

        state.clear_queue();
        assert_eq!(state.queue_len(), 0);
        assert_eq!(state.current_index(), None);
        assert_eq!(state.snapshot.next_queue_index, None);
        assert_eq!(state.snapshot.prev_queue_index, None);
    }

    #[test]
    fn drop_radio_copies_skips_when_no_upcoming_radio_and_dedups_upcoming_tail() {
        let mut state = PlayerEngineState::new(91);
        state.play_track(track("a", 10_000));
        state.enqueue(track("a-copy", 10_000));
        assert_eq!(state.queue_len(), 2);

        state.append_radio(vec![track("r1", 10_000), track("r2", 10_000)]);
        state.next();
        state.next();
        assert_eq!(ids(&state), "a a-copy | [r1] r2");

        state.enqueue(track("r1", 10_000));
        assert_eq!(ids(&state), "a a-copy [r1] r1 | r2");

        state.enqueue(track("r2", 10_000));
        assert_eq!(ids(&state), "a a-copy [r1] r1 r2");
    }

    #[test]
    fn focus_picked_advances_queue_revision_only_when_searchable_metadata_changes() {
        let mut state = PlayerEngineState::new(92);
        let base = Track {
            id: "same".into(),
            title: "Original".into(),
            artist: "Artist A".into(),
            album: Some("Album 1".into()),
            duration_ms: 10_000,
            ..Default::default()
        };
        state.play_track(base.clone());
        let initial_rev = state.snapshot.queue.revision;

        let mut duration_only = base.clone();
        duration_only.duration_ms = 20_000;
        assert!(!state.focus_picked(duration_only));
        assert_eq!(state.snapshot.queue.revision, initial_rev);

        let mut retitled = base.clone();
        retitled.title = "Updated Title".into();
        assert!(!state.focus_picked(retitled.clone()));
        assert_eq!(state.snapshot.queue.revision, initial_rev.wrapping_add(1));

        let mut reartisted = retitled.clone();
        reartisted.artist = "Artist B".into();
        assert!(!state.focus_picked(reartisted.clone()));
        assert_eq!(state.snapshot.queue.revision, initial_rev.wrapping_add(2));

        let mut realbumed = reartisted;
        realbumed.album = Some("Album 2".into());
        assert!(!state.focus_picked(realbumed));
        assert_eq!(state.snapshot.queue.revision, initial_rev.wrapping_add(3));
    }
}
