//! Pure domain state for the rytm player engine.
//!
//! [`PlayerEngineState`] owns a [`PlaybackSnapshot`] and every mutation goes
//! through a deterministic reducer method: no I/O, no threads, no wall-clock
//! reads. The only hidden state is the shuffle playback order plus a tiny
//! xorshift PRNG seeded at construction, so shuffle sequences are
//! reproducible in tests.

use crate::types::{
    AdaptivePalette, AppAxis, EqSettings, HandoffPayload, PlaybackSnapshot, PlaybackStatus,
    RepeatMode, Track, VideoItem,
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
    /// rebuild the internal invariants from it.
    pub fn from_snapshot(snapshot: PlaybackSnapshot, seed: u64) -> Self {
        let mut state = Self {
            snapshot,
            shuffle_order: Vec::new(),
            last_removal: None,
            rng: if seed == 0 { FALLBACK_SEED } else { seed },
        };
        state.rebuild_order();
        state
    }

    // ---------------------------------------------------------------- axis

    /// Switch the active axis directly. The media belonging to the *other*
    /// axis is dropped; the queue is kept. Use [`Self::trigger_handoff`] for
    /// a continuity-preserving switch.
    pub fn set_axis(&mut self, axis: AppAxis) {
        self.snapshot.axis = axis;
        match axis {
            AppAxis::Music => self.snapshot.current_video = None,
            AppAxis::YouTube => self.snapshot.current_track = None,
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
        self.snapshot.axis = to_axis;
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
        } else if !preserve_media && to_axis == AppAxis::Music {
            self.snapshot.current_video = None;
        }
    }

    // --------------------------------------------------------------- media

    /// Start playing a track.
    ///
    /// * If a queue item with the same id exists it is focused (metadata
    ///   refreshed) instead of duplicated.
    /// * Otherwise the track is inserted right after the current item
    ///   ("play next" semantics; appended when nothing is focused) and
    ///   focused.
    ///
    /// Returns `true` when a new queue entry was added. Switches the axis to
    /// [`AppAxis::Music`], drops any loaded video and resets transport state.
    pub fn play_track(&mut self, track: Track) -> bool {
        let existing = self
            .snapshot
            .queue
            .items
            .iter()
            .position(|item| item.id == track.id);
        let added = match existing {
            Some(index) => {
                self.snapshot.queue.current_index = Some(index);
                self.snapshot.queue.items[index] = track.clone();
                false
            }
            None => {
                let insert_at = match self.snapshot.queue.current_index {
                    Some(current) => current + 1,
                    None => self.snapshot.queue.items.len(),
                };
                self.snapshot.queue.items.insert(insert_at, track.clone());
                self.snapshot.queue.current_index = Some(insert_at);
                true
            }
        };
        self.snapshot.axis = AppAxis::Music;
        self.snapshot.current_video = None;
        self.snapshot.duration_ms = track.duration_ms;
        self.snapshot.current_track = Some(track);
        self.reset_transport();
        self.snapshot.status = PlaybackStatus::Loading;
        if added || self.snapshot.queue.shuffle {
            self.queue_edited();
        }
        self.rebuild_order();
        added
    }

    /// Start playing a video. Switches the axis to [`AppAxis::YouTube`],
    /// drops the loaded track (the music queue itself is preserved for a
    /// later return) and resets transport state. Always returns `true`
    /// (videos are not queued).
    pub fn play_video(&mut self, video: VideoItem) -> bool {
        self.snapshot.axis = AppAxis::YouTube;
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
                        let mut rest: Vec<usize> =
                            (0..queue_len).filter(|&index| index != current).collect();
                        let mut rng = self.rng;
                        Self::shuffle_slice_with_rng(&mut rng, &mut rest);
                        rest.first().copied()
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
                    let index = self.shuffle_order[1];
                    self.jump_to(index)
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

    /// Set the repeat mode.
    pub fn set_repeat(&mut self, mode: RepeatMode) {
        self.snapshot.queue.repeat = mode;
    }

    /// Toggle YouTube-Music style autoplay radio after the queue drains.
    pub fn set_autoplay_radio(&mut self, on: bool) {
        self.snapshot.queue.autoplay_radio = on;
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

    /// Append a track to the end of the queue without focusing it.
    /// Returns the new item's index.
    ///
    /// With shuffle on and a playback order already built, the played prefix
    /// of the order (up to and including the focused item) is kept untouched
    /// and only the unplayed suffix is reshuffled together with the new item,
    /// so an append (e.g. autoplay radio) never makes already played tracks
    /// immediately reappear.
    pub fn enqueue(&mut self, track: Track) -> usize {
        self.queue_edited();
        self.snapshot.queue.items.push(track);
        let index = self.snapshot.queue.items.len() - 1;
        self.append_to_shuffle_order(index);
        index
    }

    /// Insert directly after the current track in both queue and playback order.
    pub fn enqueue_next(&mut self, track: Track) -> usize {
        self.queue_edited();
        let current = self.snapshot.queue.current_index;
        let index = current.map_or(0, |i| i + 1);
        self.snapshot.queue.items.insert(index, track);
        if !self.snapshot.queue.shuffle {
            self.rebuild_order();
            return index;
        }

        let next_position = current
            .and_then(|i| self.shuffle_order.iter().position(|&queued| queued == i))
            .map_or(0, |position| position + 1);
        for queued in &mut self.shuffle_order {
            if *queued >= index {
                *queued += 1;
            }
        }
        self.shuffle_order.insert(next_position, index);
        index
    }

    /// Move a queue item from `from` to `to` (final position). Keeps the
    /// focused item focused. Out-of-range indices or a no-op move are
    /// rejected with `false`.
    pub fn reorder_queue(&mut self, from: usize, to: usize) -> bool {
        let len = self.snapshot.queue.items.len();
        if from >= len || to >= len || from == to {
            return false;
        }
        self.queue_edited();
        let item = self.snapshot.queue.items.remove(from);
        self.snapshot.queue.items.insert(to, item);
        if let Some(current) = self.snapshot.queue.current_index {
            let adjusted = if current == from {
                to
            } else {
                let mut adjusted = current;
                if from < current {
                    adjusted -= 1;
                }
                if to <= adjusted {
                    adjusted += 1;
                }
                adjusted
            };
            self.snapshot.queue.current_index = Some(adjusted);
        }
        self.rebuild_order();
        true
    }

    /// Remove a queue item by index. Removing the focused item focuses its
    /// successor (the previous item when it was last) and clears the player
    /// when the queue becomes empty. Returns `false` for out-of-range
    /// indices.
    pub fn remove_queue_item(&mut self, index: usize) -> bool {
        let len = self.snapshot.queue.items.len();
        if index >= len {
            return false;
        }
        let was_current = self.snapshot.queue.current_index == Some(index);
        self.queue_edited();
        if self.shuffle_order.len() != len {
            self.rebuild_order();
        }
        let order_slot = self.shuffle_order.iter().position(|&i| i == index);
        let track = self.snapshot.queue.items.remove(index);
        if let Some(order_slot) = order_slot {
            self.shuffle_order.remove(order_slot);
            for item in &mut self.shuffle_order {
                if *item > index {
                    *item -= 1;
                }
            }
            self.last_removal = Some(RemovedItem {
                index,
                track,
                order_slot,
                was_current,
            });
        } else {
            self.rebuild_order();
        }
        match self.snapshot.queue.current_index {
            Some(current) if current > index => {
                self.snapshot.queue.current_index = Some(current - 1);
            }
            Some(_) if was_current => {
                let new_len = self.snapshot.queue.items.len();
                if new_len == 0 {
                    self.snapshot.queue.current_index = None;
                    self.snapshot.current_track = None;
                    self.snapshot.status = PlaybackStatus::Stopped;
                    self.snapshot.position_ms = 0;
                    self.snapshot.duration_ms = 0;
                } else {
                    let focus = index.min(new_len - 1);
                    self.snapshot.queue.current_index = Some(focus);
                    self.load_current();
                    self.snapshot.position_ms = 0;
                }
            }
            _ => {}
        }
        true
    }

    fn queue_edited(&mut self) {
        self.snapshot.queue.revision = self.snapshot.queue.revision.wrapping_add(1);
        self.last_removal = None;
    }

    /// Undo only the most recent removal. Playback stays on the current
    /// track, even when a different occurrence of the same song is restored.
    pub fn undo_queue_removal(&mut self, revision: u64) -> bool {
        let Some(removal) = &self.last_removal else {
            return false;
        };
        if revision != self.snapshot.queue.revision
            || removal.index > self.queue_len()
            || removal.order_slot > self.shuffle_order.len()
        {
            return false;
        }
        let RemovedItem {
            index,
            track,
            order_slot,
            was_current,
        } = self.last_removal.take().expect("removal checked above");
        self.queue_edited();
        for item in &mut self.shuffle_order {
            if *item >= index {
                *item += 1;
            }
        }
        self.shuffle_order.insert(order_slot, index);
        let queue = &mut self.snapshot.queue;
        queue.items.insert(index, track);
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
        self.snapshot.axis = AppAxis::Music;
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
                self.snapshot.axis = AppAxis::Music;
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
        self.snapshot.axis = to_axis;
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

    /// Rebuild the shuffle playback order. With shuffle on, the focused item
    /// stays first and the rest is shuffled with the internal PRNG; with
    /// shuffle off the order is the identity permutation.
    fn rebuild_order(&mut self) {
        let len = self.snapshot.queue.items.len();
        if len == 0 {
            self.shuffle_order.clear();
            return;
        }
        if !self.snapshot.queue.shuffle {
            self.shuffle_order = (0..len).collect();
            return;
        }
        let current = self
            .snapshot
            .queue
            .current_index
            .filter(|&index| index < len);
        let mut rest: Vec<usize> = (0..len).filter(|&index| Some(index) != current).collect();
        self.shuffle_slice(&mut rest);
        let mut order = Vec::with_capacity(len);
        if let Some(current) = current {
            order.push(current);
        }
        order.extend(rest);
        self.shuffle_order = order;
    }

    /// Integrate the freshly appended items `added_start..items.len()` into
    /// the playback order without disturbing what has already been played.
    ///
    /// * Shuffle off: the identity order simply grows by the new indices.
    /// * Shuffle on with a focused item inside the pre-existing items:
    ///   `shuffle_order[..=current_pos]` is kept untouched and the unplayed
    ///   suffix is reshuffled together with the new indices right after the
    ///   focused slot.
    /// * Shuffle on without such a focus: the existing order is kept and the
    ///   new indices are shuffled onto its end.
    ///
    /// Falls back to [`Self::rebuild_order`] when the stored order does not
    /// cover exactly the pre-append items.
    fn append_to_shuffle_order(&mut self, added_start: usize) {
        let total_len = self.snapshot.queue.items.len();
        if self.shuffle_order.len() != added_start {
            // The stored order does not match the pre-append items; rebuild
            // it from scratch instead of corrupting it.
            self.rebuild_order();
            return;
        }
        if !self.snapshot.queue.shuffle {
            self.shuffle_order.push(added_start);
            return;
        }
        let focused_before = self
            .snapshot
            .queue
            .current_index
            .filter(|&current| current < added_start);
        let focus_position = focused_before.and_then(|current| {
            self.shuffle_order
                .iter()
                .position(|&index| index == current)
        });
        if focused_before.is_some() && focus_position.is_none() {
            // Focused item missing from the stored order: start over.
            self.rebuild_order();
            return;
        }
        let mut tail: Vec<usize> = match focus_position {
            Some(position) => {
                // Keep everything up to and including the focused slot, then
                // reshuffle the unplayed suffix together with the new items
                // right after it.
                let mut tail = self.shuffle_order[position + 1..].to_vec();
                self.shuffle_order.truncate(position + 1);
                tail.extend(added_start..total_len);
                tail
            }
            None => {
                // Nothing focused ahead of the append: keep the existing
                // order and shuffle the new items onto its end.
                (added_start..total_len).collect()
            }
        };
        self.shuffle_slice(&mut tail);
        self.shuffle_order.extend(tail);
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

    /// In-place Fisher-Yates shuffle driven by [`Self::next_rand`].
    fn shuffle_slice(&mut self, slice: &mut [usize]) {
        Self::shuffle_slice_with_rng(&mut self.rng, slice);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::MediaSource;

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
        state.play_track(track("b", 10_000));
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
        state.play_track(track("c", 120_000)); // focus the last item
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
        state.play_track(track("c", 120_000));
        state.set_repeat(RepeatMode::All);
        match state.advance_next_user() {
            NextOutcome::Advanced(advanced) => assert_eq!(advanced.id, "a"),
            other => panic!("expected Advanced, got {other:?}"),
        }

        // Repeat Off stops at the end and keeps the last media visible.
        let mut state = playing_queue(50);
        state.play_track(track("c", 120_000));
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
            vec![track("dup", 10_000), track("mid", 10_000), track("dup", 10_000)],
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
}
