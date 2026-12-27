//! Gapless pre-decoding, standby `SourceTap`, 0-ms bit-exact seam splicing,
//! and equal-power crossfading for `rytm-audio`.

use std::collections::VecDeque;
use std::f64::consts::FRAC_PI_2;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use parking_lot::{Condvar, Mutex, RwLock};
use rytm_core::TrackWaveformMap;

use crate::AudioError;
use crate::decoder::{DecodedSource, DecoderDescription, UrlRefreshFn};
use crate::engine::{LiveWaveformSnapshot, WaveformCallback};
use crate::eq_advice::{EqAdvice, TonalBalance};
use crate::waveform::LiveWaveformAccumulator;

/// Stereo channel count used internally by the engine.
const STEREO: usize = 2;

/// Bounded standby PCM ring size (~613 KiB -> ~1.6 s of 48 kHz stereo f32 PCM).
pub const STANDBY_RING_BYTES: usize = 613 * 1024;
/// Bounded standby PCM ring capacity in interleaved `f32` samples (even).
pub const STANDBY_RING_SAMPLES: usize = (STANDBY_RING_BYTES / std::mem::size_of::<f32>()) & !1;

/// Maximum equal-power crossfade window the engine stages, in seconds
/// (matches the EQ UI range `0..=12`).
pub const MAX_CROSSFADE_SECS: f32 = 12.0;
/// Crossfades at or below this length keep the compact idle rings; longer
/// crossfades expand only the two taps in the crossfade window to the smallest
/// ring that can stage the full window (opt-in memory, never idle cost).
pub const CROSSFADE_RING_THRESHOLD_SECS: f32 = 1.0;
/// Pump headroom above the staged window (ms at the output rate) so decoder
/// pumps never clip a full window and the window edge stays reachable.
const CROSSFADE_RING_MARGIN_MS: usize = 25;

/// Ring capacity, in interleaved stereo `f32` samples, for a tap that must be
/// able to stage `crossfade_secs` of audio.
///
/// Taps playing without a meaningful crossfade keep the compact bounded idle
/// ring ([`STANDBY_RING_SAMPLES`], ~613 KiB). A crossfade longer than
/// [`CROSSFADE_RING_THRESHOLD_SECS`] expands the tap to the smallest capacity
/// that still stages the full requested window (bounded by
/// [`MAX_CROSSFADE_SECS`], plus a small decoder-pump margin), so a 12 s
/// crossfade is no longer truncated to the ~1.2 s fixed rings used to hold.
/// The size is fixed when the tap is created; rings are never grown while a
/// realtime consumer is attached.
#[must_use]
pub fn ring_samples_for_crossfade(crossfade_secs: f32, output_rate: u32) -> usize {
    let secs = if crossfade_secs.is_finite() {
        crossfade_secs
    } else {
        0.0
    };
    if secs <= CROSSFADE_RING_THRESHOLD_SECS {
        return STANDBY_RING_SAMPLES;
    }
    let rate = output_rate.max(1) as usize;
    let window_frames =
        (f64::from(secs.min(MAX_CROSSFADE_SECS)) * f64::from(rate as u32)).ceil() as usize;
    let margin_samples = rate * STEREO * CROSSFADE_RING_MARGIN_MS / 1_000;
    let samples = window_frames
        .saturating_mul(STEREO)
        .saturating_add(margin_samples);
    samples.max(STANDBY_RING_SAMPLES) & !1
}

/// Equal-power crossfade window length in output frames for `crossfade_secs`
/// at `output_rate` (`0` for a disabled or zero-length window).
#[inline]
#[must_use]
pub fn crossfade_window_frames(crossfade_secs: f32, output_rate: u32) -> usize {
    if !crossfade_secs.is_finite() || crossfade_secs <= 0.0 {
        return 0;
    }
    let frames = f64::from(crossfade_secs.min(MAX_CROSSFADE_SECS)) * f64::from(output_rate.max(1));
    frames.round() as usize
}

/// Decoder pump chunk size in milliseconds.
const DECODER_CHUNK_MS: usize = 10;

/// Minimum interval between decoder-thread live waveform callback pushes.
const WAVEFORM_CALLBACK_INTERVAL: Duration = Duration::from_millis(250);

/// Per-source live waveform capture state owned by [`SourceTap`] and accessed
/// exclusively by decoder threads and rare UI/backend snapshot readers.
pub(crate) struct LiveWaveformState {
    track_id: Option<String>,
    accumulator: LiveWaveformAccumulator,
    sample_rate: u32,
    duration_hint_ms: u64,
    revision: u32,
    dirty: bool,
    frozen_override: Option<TrackWaveformMap>,
    last_callback_at: Option<Instant>,
    last_callback_covered_ms: u64,
    last_callback_epoch: u64,
    last_map: Option<TrackWaveformMap>,
}

impl LiveWaveformState {
    fn new(sample_rate: u32, duration_hint_ms: u64) -> Self {
        let sr = sample_rate.max(8_000);
        Self {
            track_id: None,
            accumulator: LiveWaveformAccumulator::new(sr, duration_hint_ms),
            sample_rate: sr,
            duration_hint_ms,
            revision: 0,
            dirty: false,
            frozen_override: None,
            last_callback_at: None,
            last_callback_covered_ms: 0,
            last_callback_epoch: 0,
            last_map: None,
        }
    }

    fn set_track_id(&mut self, track_id: Option<String>) {
        self.track_id = track_id;
    }

    fn track_id(&self) -> Option<String> {
        self.track_id.clone()
    }

    fn set_duration_hint(&mut self, duration_ms: u64) {
        if duration_ms == 0 || self.duration_hint_ms == duration_ms {
            return;
        }
        self.duration_hint_ms = duration_ms;
        self.accumulator.set_duration_hint(duration_ms);
        self.dirty = true;
        self.last_map = None;
    }

    fn freeze_prefix(&mut self) {
        if !self.accumulator.is_frozen() {
            self.accumulator.freeze_prefix();
            self.dirty = true;
            self.last_map = None;
        }
    }

    fn set_frozen_override(&mut self, revision: u32, map: TrackWaveformMap) {
        self.accumulator.freeze_prefix();
        self.revision = revision;
        self.dirty = false;
        self.last_map = Some(map.clone());
        self.frozen_override = Some(map);
    }

    fn reset(&mut self, sample_rate: u32, duration_hint_ms: u64) {
        let sr = sample_rate.max(8_000);
        let effective_hint = if duration_hint_ms > 0 {
            duration_hint_ms
        } else {
            self.duration_hint_ms
        };
        let had_progress = self.accumulator.covered_ms() > 0
            || self.accumulator.is_frozen()
            || self.frozen_override.is_some()
            || self.last_callback_at.is_some();
        self.sample_rate = sr;
        self.duration_hint_ms = effective_hint;
        self.accumulator.reset(sr, effective_hint);
        self.frozen_override = None;
        self.last_callback_at = None;
        self.last_callback_covered_ms = 0;
        self.last_map = None;
        if had_progress {
            self.revision = self.revision.saturating_add(1);
            self.dirty = true;
        }
    }

    fn push_samples(
        &mut self,
        samples: &[f32],
        is_active: bool,
        epoch: u64,
        emit_cb: bool,
    ) -> Option<LiveWaveformSnapshot> {
        if samples.len() < STEREO || self.accumulator.is_frozen() {
            return None;
        }
        self.accumulator.push_interleaved_stereo(samples);
        self.dirty = true;
        self.last_map = None;
        if !emit_cb {
            return None;
        }
        self.poll_callback_snapshot(is_active, epoch)
    }

    fn poll_callback_snapshot(
        &mut self,
        is_active: bool,
        epoch: u64,
    ) -> Option<LiveWaveformSnapshot> {
        if !is_active || epoch == 0 {
            return None;
        }
        let covered = self.accumulator.covered_ms();
        if covered == 0 {
            return None;
        }
        let new_epoch = epoch != self.last_callback_epoch;
        let should_emit = if new_epoch || self.last_callback_at.is_none() {
            true
        } else {
            covered > self.last_callback_covered_ms
                && self
                    .last_callback_at
                    .is_some_and(|t| t.elapsed() >= WAVEFORM_CALLBACK_INTERVAL)
        };
        if !should_emit {
            return None;
        }
        let snap = self.snapshot(epoch);
        self.last_callback_at = Some(Instant::now());
        self.last_callback_covered_ms = snap.map.covered_ms.max(covered);
        self.last_callback_epoch = epoch;
        Some(snap)
    }

    fn snapshot(&mut self, epoch: u64) -> LiveWaveformSnapshot {
        if let Some(frozen_map) = &self.frozen_override {
            return LiveWaveformSnapshot {
                track_id: self.track_id.clone(),
                capture_epoch: epoch,
                revision: self.revision,
                map: frozen_map.clone(),
            };
        }
        if self.dirty || self.last_map.is_none() {
            if self.dirty {
                self.revision = self.revision.saturating_add(1);
                self.dirty = false;
            }
            let map = self.accumulator.snapshot(self.revision);
            self.last_map = Some(map.clone());
            LiveWaveformSnapshot {
                track_id: self.track_id.clone(),
                capture_epoch: epoch,
                revision: self.revision,
                map,
            }
        } else {
            LiveWaveformSnapshot {
                track_id: self.track_id.clone(),
                capture_epoch: epoch,
                revision: self.revision,
                map: self.last_map.as_ref().cloned().unwrap_or_default(),
            }
        }
    }
}

/// Invoke the optional waveform callback strictly after dropping any internal locks.
pub(crate) fn invoke_waveform_callback(
    slot: &RwLock<Option<WaveformCallback>>,
    snapshot: LiveWaveformSnapshot,
) {
    let cb = slot.read().clone();
    if let Some(cb) = cb {
        cb(snapshot);
    }
}

/// Bounded single-producer / single-consumer ring of interleaved `f32` samples,
/// backed by lock-free split [`rtrb`] producer/consumer halves so realtime `pop()`
/// and `try_push()` never block on producer locks or condition variables.
pub struct RingBuffer {
    producer: Mutex<rtrb::Producer<f32>>,
    consumer: Mutex<rtrb::Consumer<f32>>,
    cap: usize,
    written: AtomicU64,
    read: AtomicU64,
    closed: AtomicBool,
    space_mu: Mutex<()>,
    space_cv: Condvar,
}

impl RingBuffer {
    pub fn new(cap_samples: usize) -> Self {
        let cap = (cap_samples.max(STEREO * 2)) & !1;
        let (producer, consumer) = rtrb::RingBuffer::new(cap);
        Self {
            producer: Mutex::new(producer),
            consumer: Mutex::new(consumer),
            cap,
            written: AtomicU64::new(0),
            read: AtomicU64::new(0),
            closed: AtomicBool::new(false),
            space_mu: Mutex::new(()),
            space_cv: Condvar::new(),
        }
    }

    pub fn len(&self) -> usize {
        let written = self.written.load(Ordering::Acquire);
        let read = self.read.load(Ordering::Acquire);
        written.saturating_sub(read).min(self.cap as u64) as usize
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn free(&self) -> usize {
        self.cap.saturating_sub(self.len())
    }

    pub fn capacity(&self) -> usize {
        self.cap
    }

    /// Drop all buffered audio and reopen the ring. Called on non-RT control
    /// paths (seek/reset).
    pub fn clear(&self) {
        let _prod = self.producer.lock();
        let mut cons = self.consumer.lock();
        let avail = cons.slots();
        if avail > 0
            && let Ok(chunk) = cons.read_chunk(avail)
        {
            chunk.commit_all();
        }
        let written = self.written.load(Ordering::Acquire);
        self.read.store(written, Ordering::Release);
        self.closed.store(false, Ordering::Release);
        self.space_cv.notify_all();
    }

    /// Mark the ring closed so producers stop waiting on it.
    pub fn close(&self) {
        self.closed.store(true, Ordering::Release);
        self.space_cv.notify_all();
    }

    /// Push as many samples as fit. Non-blocking across consumer.
    pub fn push(&self, samples: &[f32]) -> usize {
        if self.closed.load(Ordering::Acquire) || samples.is_empty() {
            return 0;
        }
        let mut prod = self.producer.lock();
        if self.closed.load(Ordering::Acquire) {
            return 0;
        }
        self.push_locked(&mut prod, samples)
    }

    /// Push without blocking; drops samples if producer lock is contended
    /// (ideal for non-critical realtime visualizer taps).
    pub fn try_push(&self, samples: &[f32]) -> usize {
        if self.closed.load(Ordering::Acquire) || samples.is_empty() {
            return 0;
        }
        let Some(mut prod) = self.producer.try_lock() else {
            return 0;
        };
        if self.closed.load(Ordering::Acquire) {
            return 0;
        }
        self.push_locked(&mut prod, samples)
    }

    fn push_locked(&self, prod: &mut rtrb::Producer<f32>, samples: &[f32]) -> usize {
        let avail = prod.slots();
        let n = samples.len().min(avail);
        if n == 0 {
            return 0;
        }
        let Ok(mut chunk) = prod.write_chunk(n) else {
            return 0;
        };
        let (first, second) = chunk.as_mut_slices();
        let f_len = first.len();
        first.copy_from_slice(&samples[..f_len]);
        if !second.is_empty() {
            second.copy_from_slice(&samples[f_len..n]);
        }
        // Advance `written` before committing slots to the consumer so a concurrent
        // reader calling `pop()` + advancing `read` can never overtake `written`.
        self.written.fetch_add(n as u64, Ordering::Release);
        chunk.commit_all();
        n
    }

    /// Pop up to `out.len()` samples into `out` without blocking on producers
    /// or waiting locks. Safe on the realtime audio callback thread.
    pub fn pop(&self, out: &mut [f32]) -> usize {
        if out.is_empty() {
            return 0;
        }
        let Some(mut cons) = self.consumer.try_lock() else {
            return 0;
        };
        let avail = cons.slots().min(out.len());
        if avail == 0 {
            return 0;
        }
        let Ok(chunk) = cons.read_chunk(avail) else {
            return 0;
        };
        self.commit_read(chunk, &mut out[..avail]);
        avail
    }

    /// Samples the producer has committed: what [`Self::pop`] can return now.
    /// [`Self::len`] also counts a push between its `written` update and its
    /// commit. Reads `0` while the consumer is held elsewhere.
    fn readable(&self) -> usize {
        self.consumer.try_lock().map_or(0, |cons| cons.slots())
    }

    /// Pop the same whole frames from `self` into `out` and from `other` into
    /// `other_out`, bounded by what both producers have committed, so a
    /// crossfade never consumes one ring without the other.
    fn pop_paired(&self, out: &mut [f32], other: &RingBuffer, other_out: &mut [f32]) -> usize {
        let (Some(mut cons), Some(mut other_cons)) =
            (self.consumer.try_lock(), other.consumer.try_lock())
        else {
            return 0;
        };
        let n = out
            .len()
            .min(other_out.len())
            .min(cons.slots())
            .min(other_cons.slots())
            / STEREO
            * STEREO;
        if n == 0 {
            return 0;
        }
        let (Ok(chunk), Ok(other_chunk)) = (cons.read_chunk(n), other_cons.read_chunk(n)) else {
            return 0;
        };
        self.commit_read(chunk, &mut out[..n]);
        other.commit_read(other_chunk, &mut other_out[..n]);
        n
    }

    /// Copy `chunk` into `out` (same length) and hand its slots back to the
    /// producer.
    fn commit_read(&self, chunk: rtrb::chunks::ReadChunk<'_, f32>, out: &mut [f32]) {
        let (first, second) = chunk.as_slices();
        out[..first.len()].copy_from_slice(first);
        out[first.len()..].copy_from_slice(second);
        chunk.commit_all();
        self.read.fetch_add(out.len() as u64, Ordering::Release);
        self.space_cv.notify_all();
    }

    /// Block on producer thread until at least `min_free` samples of space exist
    /// (or closed/timeout).
    pub fn wait_for_free(&self, min_free: usize, timeout: Duration) {
        let deadline = Instant::now() + timeout;
        let mut guard = self.space_mu.lock();
        while self.free() < min_free && !self.closed.load(Ordering::Acquire) {
            let Some(rem) = deadline.checked_duration_since(Instant::now()) else {
                break;
            };
            if rem.is_zero() {
                break;
            }
            let _ = self
                .space_cv
                .wait_for(&mut guard, rem.min(Duration::from_millis(5)));
        }
    }
}

/// Source descriptor accepted by [`SourceTap`] pre-decoding.
#[derive(Clone)]
pub enum TapSourceSpec {
    File(std::path::PathBuf),
    Url {
        url: String,
        refresh: Option<UrlRefreshFn>,
    },
}

/// A live or standby pre-decoded audio source tap backed by a bounded PCM ring.
pub struct SourceTap {
    pub(crate) input: Option<crate::engine::AudioInput>,
    pub(crate) input_label: String,
    pub ring: Arc<RingBuffer>,
    pub eof: AtomicBool,
    pub ready: AtomicBool,
    pub failed: AtomicBool,
    pub error: Mutex<Option<String>>,
    pub decoded_duration_ms: AtomicU64,
    pub duration_hint_ms: u64,
    pub codec_info: RwLock<String>,
    pub decoder_desc: RwLock<Option<DecoderDescription>>,
    track_lkfs_bits: AtomicU32,
    track_peak_bits: AtomicU32,
    pub media_id: Option<String>,
    pub seek_req: Mutex<Option<u64>>,
    pub generation: u64,
    pump: Mutex<()>,
    pump_cv: Condvar,
    pump_wake: AtomicBool,
    pump_thread: OnceLock<std::thread::Thread>,
    active_flag: AtomicBool,
    cancelled: AtomicBool,
    capture_epoch: AtomicU64,
    waveform: Mutex<LiveWaveformState>,
    tonal_balance: Mutex<TonalBalance>,
}

impl SourceTap {
    pub fn new(
        ring_samples: usize,
        duration_hint_ms: u64,
        codec_info: String,
        track_lkfs: Option<f32>,
        media_id: Option<String>,
        generation: u64,
        is_active: bool,
    ) -> Arc<Self> {
        Self::new_with_input(
            ring_samples,
            duration_hint_ms,
            codec_info,
            track_lkfs,
            media_id,
            generation,
            is_active,
            None,
            48_000,
            if is_active { 1 } else { 0 },
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new_with_input(
        ring_samples: usize,
        duration_hint_ms: u64,
        codec_info: String,
        track_lkfs: Option<f32>,
        media_id: Option<String>,
        generation: u64,
        is_active: bool,
        input: Option<crate::engine::AudioInput>,
        output_rate: u32,
        capture_epoch: u64,
    ) -> Arc<Self> {
        Arc::new(Self {
            input,
            input_label: codec_info.clone(),
            ring: Arc::new(RingBuffer::new(ring_samples)),
            eof: AtomicBool::new(false),
            ready: AtomicBool::new(false),
            failed: AtomicBool::new(false),
            error: Mutex::new(None),
            decoded_duration_ms: AtomicU64::new(0),
            duration_hint_ms,
            codec_info: RwLock::new(codec_info),
            decoder_desc: RwLock::new(None),
            track_lkfs_bits: AtomicU32::new(
                track_lkfs
                    .filter(|v| v.is_finite())
                    .unwrap_or(f32::NAN)
                    .to_bits(),
            ),
            track_peak_bits: AtomicU32::new(f32::NAN.to_bits()),
            media_id,
            seek_req: Mutex::new(None),
            generation,
            pump: Mutex::new(()),
            pump_cv: Condvar::new(),
            pump_wake: AtomicBool::new(false),
            pump_thread: OnceLock::new(),
            active_flag: AtomicBool::new(is_active),
            cancelled: AtomicBool::new(false),
            capture_epoch: AtomicU64::new(capture_epoch),
            waveform: Mutex::new(LiveWaveformState::new(output_rate, duration_hint_ms)),
            tonal_balance: Mutex::new(TonalBalance::new(output_rate)),
        })
    }

    pub(crate) fn bind_pump_thread(&self) {
        let _ = self.pump_thread.set(std::thread::current());
    }

    #[cfg(test)]
    pub(crate) fn is_pump_thread_bound(&self) -> bool {
        self.pump_thread.get().is_some()
    }

    pub fn notify_pump(&self) {
        self.pump_wake.store(true, Ordering::Release);
        if let Some(thread) = self.pump_thread.get() {
            thread.unpark();
        }
        self.pump_cv.notify_all();
    }

    pub fn wait_pump(&self, timeout: Duration) {
        if self.pump_wake.swap(false, Ordering::AcqRel) {
            return;
        }
        if self
            .pump_thread
            .get()
            .is_some_and(|t| t.id() == std::thread::current().id())
        {
            std::thread::park_timeout(timeout);
            return;
        }
        let mut g = self.pump.lock();
        if self.pump_wake.swap(false, Ordering::AcqRel) {
            return;
        }
        let _ = self.pump_cv.wait_for(&mut g, timeout);
    }

    pub fn set_active(&self, active: bool) {
        self.active_flag.store(active, Ordering::Release);
        self.notify_pump();
    }

    pub fn is_active(&self) -> bool {
        self.active_flag.load(Ordering::Acquire)
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        self.ring.close();
        self.notify_pump();
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    fn should_stop_predecoding(&self, current_gen: &AtomicU64) -> bool {
        self.is_cancelled()
            // Promotion can race the first active check and a newer generation.
            || (!self.is_active() && current_gen.load(Ordering::Acquire) != self.generation)
                && !self.is_active()
    }

    pub fn has_buffered_frames(&self) -> bool {
        self.ring.len() >= STEREO
    }

    pub fn track_lkfs(&self) -> Option<f32> {
        let v = f32::from_bits(self.track_lkfs_bits.load(Ordering::Acquire));
        v.is_finite().then_some(v)
    }

    pub fn set_track_lkfs_if_unset(&self, lkfs: Option<f32>) {
        let Some(v) = lkfs.filter(|v| v.is_finite()) else {
            return;
        };
        let existing = f32::from_bits(self.track_lkfs_bits.load(Ordering::Acquire));
        if !existing.is_finite() {
            self.track_lkfs_bits.store(v.to_bits(), Ordering::Release);
        }
    }

    pub fn track_peak(&self) -> Option<f32> {
        let v = f32::from_bits(self.track_peak_bits.load(Ordering::Acquire));
        (v.is_finite() && v > 0.0).then_some(v)
    }

    pub fn set_track_peak(&self, peak: Option<f32>) {
        let sanitized = peak
            .filter(|p| p.is_finite() && *p > 0.0)
            .unwrap_or(f32::NAN);
        self.track_peak_bits
            .store(sanitized.to_bits(), Ordering::Release);
    }

    pub(crate) fn capture_epoch(&self) -> u64 {
        self.capture_epoch.load(Ordering::Acquire)
    }

    pub(crate) fn set_capture_epoch(&self, epoch: u64) {
        self.capture_epoch.store(epoch, Ordering::Release);
    }

    pub(crate) fn effective_duration_hint_ms(&self) -> u64 {
        let decoded = self.decoded_duration_ms.load(Ordering::Relaxed);
        if decoded > 0 {
            decoded
        } else {
            self.duration_hint_ms
        }
    }

    pub(crate) fn set_waveform_track_id(&self, track_id: Option<String>) {
        self.waveform.lock().set_track_id(track_id);
    }

    pub(crate) fn waveform_track_id(&self) -> Option<String> {
        self.waveform.lock().track_id()
    }

    pub(crate) fn set_waveform_duration_hint(&self, duration_ms: u64) {
        self.waveform.lock().set_duration_hint(duration_ms);
    }

    pub(crate) fn freeze_waveform_prefix(&self) {
        self.waveform.lock().freeze_prefix();
    }

    pub(crate) fn set_frozen_waveform_override(&self, revision: u32, map: TrackWaveformMap) {
        self.waveform.lock().set_frozen_override(revision, map);
    }

    pub(crate) fn reset_waveform(&self, sample_rate: u32, duration_hint_ms: u64) {
        self.waveform.lock().reset(sample_rate, duration_hint_ms);
    }

    pub(crate) fn push_waveform_samples(
        &self,
        samples: &[f32],
        emit_cb: bool,
    ) -> Option<LiveWaveformSnapshot> {
        let is_active = self.is_active();
        let epoch = self.capture_epoch();
        self.waveform
            .lock()
            .push_samples(samples, is_active, epoch, emit_cb)
    }

    pub(crate) fn poll_waveform_callback_snapshot(&self) -> Option<LiveWaveformSnapshot> {
        let is_active = self.is_active();
        let epoch = self.capture_epoch();
        if !is_active || epoch == 0 {
            return None;
        }
        self.waveform
            .lock()
            .poll_callback_snapshot(is_active, epoch)
    }

    pub(crate) fn live_waveform_snapshot(&self) -> LiveWaveformSnapshot {
        let epoch = self.capture_epoch();
        self.waveform.lock().snapshot(epoch)
    }

    /// Feed the decoder's raw PCM to this source's own tonal-balance analysis.
    pub(crate) fn push_tonal_balance(&self, samples: &[f32]) {
        self.tonal_balance.lock().push(samples);
    }

    /// Keep the next analysis window from spanning a seek.
    pub(crate) fn restart_tonal_balance_window(&self) {
        self.tonal_balance.lock().restart_window();
    }

    /// Continue the analysis `earlier` made of this same source.
    pub(crate) fn inherit_tonal_balance(&self, earlier: &SourceTap) {
        let totals = earlier.tonal_balance.lock().totals();
        self.tonal_balance.lock().absorb(totals);
    }

    pub(crate) fn eq_advice(&self) -> Option<EqAdvice> {
        self.tonal_balance.lock().advice()
    }
}

/// Promotion record emitted whenever the standby tap seamlessly becomes active.
#[derive(Debug, Clone, PartialEq)]
pub struct GaplessPromotion {
    pub media_id: Option<String>,
    pub duration_ms: u64,
    pub codec_info: String,
    pub track_lkfs: Option<f32>,
    pub track_peak: Option<f32>,
    pub decoder_desc: Option<DecoderDescription>,
    pub frames_already_played: u64,
}

/// Result returned by [`GaplessController::pull_interleaved`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PullResult {
    pub frames_written: usize,
    pub promoted: bool,
    pub promotion_frame_offset: usize,
    pub new_track_lkfs: Option<Option<f32>>,
    pub new_track_peak: Option<f32>,
}

/// Coordinates active playback, standby pre-decoding, 0-ms bit-exact seam
/// splicing, and equal-power crossfading on the audio thread.
pub struct GaplessController {
    active: Option<Arc<SourceTap>>,
    standby: Option<Arc<SourceTap>>,
    pending_promotions: VecDeque<(Arc<SourceTap>, u64)>,
    retired_taps: VecDeque<Arc<SourceTap>>,
    capture_epoch_counter: Arc<AtomicU64>,
    xfade_active: bool,
    xfade_pos: usize,
    xfade_len: usize,
    active_frames_pulled: u64,
}

impl Default for GaplessController {
    fn default() -> Self {
        Self::new()
    }
}

impl GaplessController {
    pub fn new() -> Self {
        Self::with_capture_epoch_counter(Arc::new(AtomicU64::new(0)))
    }

    pub(crate) fn with_capture_epoch_counter(capture_epoch_counter: Arc<AtomicU64>) -> Self {
        Self {
            active: None,
            standby: None,
            pending_promotions: VecDeque::with_capacity(16),
            retired_taps: VecDeque::with_capacity(32),
            capture_epoch_counter,
            xfade_active: false,
            xfade_pos: 0,
            xfade_len: 0,
            active_frames_pulled: 0,
        }
    }

    pub fn set_active(&mut self, tap: Option<Arc<SourceTap>>) {
        if let Some(old) = self.active.take() {
            old.cancel();
        }
        self.xfade_active = false;
        self.xfade_pos = 0;
        self.xfade_len = 0;
        self.active_frames_pulled = 0;
        if let Some(ref t) = tap {
            t.set_active(true);
        }
        self.active = tap;
    }

    pub fn active(&self) -> Option<&Arc<SourceTap>> {
        self.active.as_ref()
    }

    pub fn standby(&self) -> Option<&Arc<SourceTap>> {
        self.standby.as_ref()
    }

    pub fn set_standby(&mut self, tap: Option<Arc<SourceTap>>) {
        if let Some(old) = self.standby.take() {
            old.cancel();
        }
        if !self.xfade_active {
            self.xfade_pos = 0;
            self.xfade_len = 0;
        }
        self.standby = tap;
    }

    /// Cancel any queued standby tap safely (used on seek/stop/queue edit).
    pub fn cancel_next(&mut self) {
        if self.xfade_active {
            self.xfade_active = false;
            self.xfade_pos = 0;
            self.xfade_len = 0;
        }
        if let Some(old) = self.standby.take() {
            old.cancel();
        }
    }

    /// Reset position & crossfade state on seek of the active stream.
    pub fn on_seek(&mut self) {
        self.cancel_next();
        self.active_frames_pulled = 0;
        if let Some(act) = &self.active {
            act.ring.clear();
            act.eof.store(false, Ordering::Release);
            act.notify_pump();
        }
    }

    pub fn active_frames_pulled(&self) -> u64 {
        self.active_frames_pulled
    }

    pub fn active_ring_len(&self) -> usize {
        self.active.as_ref().map_or(0, |a| a.ring.len())
    }

    pub fn active_eof(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|a| a.eof.load(Ordering::Acquire))
    }

    /// Drain promotion events and release retired taps on the non-RT control thread.
    pub fn drain_promotions(&mut self) -> Vec<GaplessPromotion> {
        self.retired_taps.clear();
        self.pending_promotions
            .drain(..)
            .map(|(tap, frames_already_played)| {
                let decoded_dur = tap.decoded_duration_ms.load(Ordering::Relaxed);
                let duration_ms = if decoded_dur > 0 {
                    decoded_dur
                } else {
                    tap.duration_hint_ms
                };
                GaplessPromotion {
                    media_id: tap.media_id.clone(),
                    duration_ms,
                    codec_info: tap.codec_info.read().clone(),
                    track_lkfs: tap.track_lkfs(),
                    track_peak: tap.track_peak(),
                    decoder_desc: tap.decoder_desc.read().clone(),
                    frames_already_played,
                }
            })
            .collect()
    }

    fn push_retired_tap(&mut self, tap: Arc<SourceTap>) {
        if self.retired_taps.len() < self.retired_taps.capacity() {
            self.retired_taps.push_back(tap);
        }
    }

    fn record_promotion_rt(&mut self, tap: &Arc<SourceTap>, frames_already_played: u64) {
        if self.pending_promotions.len() >= self.pending_promotions.capacity() {
            let _ = self.pending_promotions.pop_front();
        }
        self.pending_promotions
            .push_back((Arc::clone(tap), frames_already_played));
    }

    fn promote_standby(
        &mut self,
        frames_already_played: u64,
    ) -> Option<(Option<f32>, Option<f32>)> {
        let next = self.standby.take()?;
        let epoch = self.capture_epoch_counter.fetch_add(1, Ordering::AcqRel) + 1;
        next.set_capture_epoch(epoch);
        next.set_active(true);
        if let Some(old) = self.active.replace(Arc::clone(&next)) {
            old.cancel();
            self.push_retired_tap(old);
        }
        self.active_frames_pulled = frames_already_played;
        self.record_promotion_rt(&next, frames_already_played);
        Some((next.track_lkfs(), next.track_peak()))
    }

    /// Longest equal-power crossfade both taps can supply right now, counted
    /// back from the end of `active`: the requested window capped by the
    /// standby audio its producer has committed. `None` while no window can
    /// open (crossfade disabled, active not at EOF, nothing committed on
    /// standby).
    fn crossfade_reach(
        &self,
        active: &SourceTap,
        crossfade_secs: f32,
        output_rate: u32,
    ) -> Option<usize> {
        let desired = crossfade_window_frames(crossfade_secs, output_rate);
        if self.xfade_active || desired == 0 {
            return None;
        }
        if !active.eof.load(Ordering::Acquire) || active.failed.load(Ordering::Acquire) {
            return None;
        }
        let staged = self.standby.as_ref()?.ring.readable() / STEREO;
        (staged > 0).then_some(desired.min(staged))
    }

    /// Open the crossfade once everything left of the active tap fits the
    /// reach, so the window ends on its last frame and promotion never leaves
    /// any of it unplayed.
    fn try_open_crossfade(
        &mut self,
        active: &Arc<SourceTap>,
        crossfade_secs: f32,
        output_rate: u32,
    ) {
        let Some(reach) = self.crossfade_reach(active, crossfade_secs, output_rate) else {
            return;
        };
        let remaining = active.ring.readable() / STEREO;
        if remaining > 0 && remaining <= reach {
            self.xfade_active = true;
            self.xfade_pos = 0;
            self.xfade_len = remaining;
        }
    }

    /// Advance an open equal-power crossfade until the window completes
    /// (standby promoted), the output buffer is full, or the rings cannot
    /// supply the next frames, which ends the window. Both rings give up the
    /// same frames and every one of them is mixed into `out`. Returns the
    /// updated write position and promotion record.
    fn step_crossfade(
        &mut self,
        active: &Arc<SourceTap>,
        out: &mut [f32],
        mut written_frames: usize,
        req_frames: usize,
    ) -> (usize, bool, usize, Option<Option<f32>>, Option<f32>) {
        const XFADE_BLOCK_FRAMES: usize = 256;
        let mut a_buf = [0.0_f32; XFADE_BLOCK_FRAMES * STEREO];
        let mut b_buf = [0.0_f32; XFADE_BLOCK_FRAMES * STEREO];
        let mut promoted = false;
        let mut promotion_frame_offset = 0usize;
        let mut new_track_lkfs = None;
        let mut new_track_peak = None;

        while self.xfade_active && written_frames < req_frames {
            let Some(sb) = self.standby.as_ref() else {
                self.xfade_active = false;
                break;
            };

            let want = (req_frames - written_frames)
                .min(XFADE_BLOCK_FRAMES)
                .min(self.xfade_len.saturating_sub(self.xfade_pos));
            let got = active.ring.pop_paired(
                &mut a_buf[..want * STEREO],
                &sb.ring,
                &mut b_buf[..want * STEREO],
            ) / STEREO;
            for i in 0..got {
                let t = (self.xfade_pos as f64 + 0.5) / self.xfade_len as f64;
                let g_a = (FRAC_PI_2 * t).cos() as f32;
                let g_b = (FRAC_PI_2 * t).sin() as f32;
                let idx = i * STEREO;
                let dst = (written_frames + i) * STEREO;
                out[dst] = a_buf[idx] * g_a + b_buf[idx] * g_b;
                out[dst + 1] = a_buf[idx + 1] * g_a + b_buf[idx + 1] * g_b;
                self.xfade_pos += 1;
            }
            written_frames += got;
            self.active_frames_pulled += got as u64;

            if self.xfade_pos >= self.xfade_len {
                self.xfade_active = false;
                let played_b = self.xfade_len as u64;
                if let Some((lkfs, peak)) = self.promote_standby(played_b) {
                    promoted = true;
                    promotion_frame_offset = written_frames;
                    new_track_lkfs = Some(lkfs);
                    new_track_peak = peak;
                }
            } else if got < want {
                self.xfade_active = false;
            }
        }

        (
            written_frames,
            promoted,
            promotion_frame_offset,
            new_track_lkfs,
            new_track_peak,
        )
    }

    /// Pull up to `out.len() / 2` stereo frames into `out`, performing bit-exact
    /// 0-ms seam splicing when `crossfade_secs <= 0.0` or equal-power
    /// `cos(pi*t/2)` / `sin(pi*t/2)` crossfading when `crossfade_secs > 0.0`.
    ///
    /// The crossfade window opens once the active tap is at EOF and its
    /// remaining audio fits both the requested window (bounded to
    /// [`MAX_CROSSFADE_SECS`]) and the standby audio already committed; plain
    /// playback stops exactly at that edge, so the window always ends on the
    /// active tap's last frame. The requested length (up to 12 s when the taps
    /// were staged with [`ring_samples_for_crossfade`]) plays in full once the
    /// standby has staged it; a shorter prefetch shortens the fade instead of
    /// dropping the end of the active tap.
    ///
    /// Zero heap allocations on the audio callback thread.
    pub fn pull_interleaved(
        &mut self,
        out: &mut [f32],
        output_rate: u32,
        crossfade_secs: f32,
    ) -> PullResult {
        let req_frames = out.len() / STEREO;
        if req_frames == 0 {
            return PullResult {
                frames_written: 0,
                promoted: false,
                promotion_frame_offset: 0,
                new_track_lkfs: None,
                new_track_peak: None,
            };
        }

        let Some(active) = self.active.as_ref().cloned() else {
            out.fill(0.0);
            return PullResult {
                frames_written: 0,
                promoted: false,
                promotion_frame_offset: 0,
                new_track_lkfs: None,
                new_track_peak: None,
            };
        };

        let mut written_frames = 0usize;
        let mut promoted = false;
        let mut promotion_frame_offset = 0usize;
        let mut new_track_lkfs = None;
        let mut new_track_peak = None;

        // Open the equal-power crossfade as soon as the active tap's remaining
        // audio already fits inside the crossfade reach (EOF reached, standby
        // audio committed), or once plain playback drains it to that edge below.
        self.try_open_crossfade(&active, crossfade_secs, output_rate);

        if self.xfade_active {
            let (w, p, off, lkfs, peak) =
                self.step_crossfade(&active, out, written_frames, req_frames);
            written_frames = w;
            promoted = p;
            promotion_frame_offset = off;
            new_track_lkfs = lkfs;
            new_track_peak = peak;
        }

        if !self.xfade_active && written_frames < req_frames && !promoted {
            // Plain playback of the active tap. While a crossfade can open,
            // stop at the edge where what is left fits the reach, so the
            // window opening below still covers the whole tail.
            let mut plain = req_frames - written_frames;
            if let Some(reach) = self.crossfade_reach(&active, crossfade_secs, output_rate) {
                plain = plain.min((active.ring.readable() / STEREO).saturating_sub(reach));
            }
            if plain > 0 {
                let got = active
                    .ring
                    .pop(&mut out[written_frames * STEREO..(written_frames + plain) * STEREO]);
                let gf = got / STEREO;
                written_frames += gf;
                self.active_frames_pulled += gf as u64;
            }

            // The plain pop just reached the edge of the reach: open now,
            // mid-buffer, so the rest of this buffer crossfades over the tail.
            self.try_open_crossfade(&active, crossfade_secs, output_rate);
            if self.xfade_active {
                let (w, p, off, lkfs, peak) =
                    self.step_crossfade(&active, out, written_frames, req_frames);
                written_frames = w;
                promoted = p;
                promotion_frame_offset = off;
                new_track_lkfs = lkfs;
                new_track_peak = peak;
            }
        }

        if !self.xfade_active && written_frames < req_frames {
            let still_active = self
                .active
                .as_ref()
                .is_some_and(|c| Arc::ptr_eq(c, &active));
            if let Some(curr) = self.active.as_ref() {
                let got = curr
                    .ring
                    .pop(&mut out[written_frames * STEREO..req_frames * STEREO]);
                let gf = got / STEREO;
                written_frames += gf;
                self.active_frames_pulled += gf as u64;
            }

            // Check natural standby handover once the original active tap is
            // exhausted and no crossfade could open.
            if still_active
                && written_frames < req_frames
                && active.eof.load(Ordering::Acquire)
                && !active.failed.load(Ordering::Acquire)
                && active.ring.len() < STEREO
            {
                let standby_failed = self.standby.as_ref().is_some_and(|sb| {
                    sb.failed.load(Ordering::Acquire) && !sb.has_buffered_frames()
                });
                if standby_failed {
                    self.xfade_active = false;
                    self.xfade_pos = 0;
                    self.xfade_len = 0;
                    if let Some(old) = self.standby.take() {
                        old.cancel();
                        self.push_retired_tap(old);
                    }
                }
                let standby_ready = self.standby.as_ref().is_some_and(|sb| {
                    sb.has_buffered_frames()
                        || (!sb.failed.load(Ordering::Acquire)
                            && sb.ready.load(Ordering::Acquire)
                            && sb.eof.load(Ordering::Acquire))
                });
                if standby_ready {
                    if let Some((lkfs, peak)) = self.promote_standby(0) {
                        promoted = true;
                        promotion_frame_offset = written_frames;
                        new_track_lkfs = Some(lkfs);
                        new_track_peak = peak;
                    }
                    if let Some(curr) = self.active.as_ref() {
                        let got2 = curr
                            .ring
                            .pop(&mut out[written_frames * STEREO..req_frames * STEREO]);
                        let gf2 = got2 / STEREO;
                        written_frames += gf2;
                        self.active_frames_pulled += gf2 as u64;
                    }
                }
            }
        }

        if written_frames < req_frames {
            out[written_frames * STEREO..].fill(0.0);
        }

        PullResult {
            frames_written: written_frames,
            promoted,
            promotion_frame_offset,
            new_track_lkfs,
            new_track_peak,
        }
    }
}

/// Feed a tap until cancelled or superseded while still on standby.
pub fn spawn_standby_predecoder(
    tap: Arc<SourceTap>,
    spec: TapSourceSpec,
    output_rate: u32,
    current_gen: Arc<AtomicU64>,
) -> Result<(), AudioError> {
    let open = move || match spec {
        TapSourceSpec::File(path) => DecodedSource::open_file(&path, output_rate),
        TapSourceSpec::Url { url, refresh } => {
            DecodedSource::open_url_with_refresh(&url, output_rate, refresh)
        }
    };
    spawn_standby_predecoder_with_hooks(tap, output_rate, current_gen, open, None, None, None)
}

pub(crate) type ActiveErrorHook = Arc<dyn Fn(&Arc<SourceTap>, String) + Send + Sync>;
pub(crate) type ActiveSeekHook =
    Arc<dyn Fn(&Arc<SourceTap>, Result<(), AudioError>) -> bool + Send + Sync>;

fn fail_predecoder(
    tap: &Arc<SourceTap>,
    message: String,
    on_active_error: Option<&ActiveErrorHook>,
) {
    *tap.error.lock() = Some(message.clone());
    tap.failed.store(true, Ordering::Release);
    if tap.is_active()
        && let Some(report) = on_active_error
    {
        report(tap, message);
    }
    tap.eof.store(true, Ordering::Release);
    tap.ready.store(true, Ordering::Release);
    tap.notify_pump();
}

pub(crate) fn spawn_standby_predecoder_with_hooks(
    tap: Arc<SourceTap>,
    output_rate: u32,
    current_gen: Arc<AtomicU64>,
    open: impl FnOnce() -> Result<DecodedSource, AudioError> + Send + 'static,
    on_active_error: Option<ActiveErrorHook>,
    on_active_seek: Option<ActiveSeekHook>,
    waveform_callback: Option<Arc<RwLock<Option<WaveformCallback>>>>,
) -> Result<(), AudioError> {
    std::thread::Builder::new()
        .name("rytm-gapless-predecode".into())
        .spawn(move || {
            tap.bind_pump_thread();
            let mut src = match open() {
                Ok(s) => s,
                Err(e) => {
                    fail_predecoder(&tap, e.to_string(), on_active_error.as_ref());
                    return;
                }
            };

            let dur = src.duration_ms();
            if dur > 0 {
                tap.decoded_duration_ms.store(dur, Ordering::Relaxed);
                tap.set_waveform_duration_hint(dur);
            }
            *tap.codec_info.write() = src.codec_info().to_string();
            *tap.decoder_desc.write() = Some(src.describe());
            tap.set_track_peak(src.track_peak());
            if let Some(lkfs) = src.track_lkfs() {
                tap.set_track_lkfs_if_unset(Some(lkfs));
            }

            let chunk = (output_rate as usize * STEREO * DECODER_CHUNK_MS / 1_000).max(STEREO * 2);
            let mut scratch = vec![0.0_f32; chunk];
            // Whether no audio has come since the last seek.
            let mut silent = false;

            loop {
                if tap.should_stop_predecoding(&current_gen) {
                    break;
                }

                if let Some(cb_lock) = waveform_callback.as_ref()
                    && tap.is_active()
                    && cb_lock.read().is_some()
                    && let Some(snap) = tap.poll_waveform_callback_snapshot()
                {
                    invoke_waveform_callback(cb_lock, snap);
                }

                // Honor seek requests once promoted to active.
                let seek = tap.seek_req.lock().take();
                if let Some(ms) = seek {
                    tap.eof.store(false, Ordering::Release);
                    tap.restart_tonal_balance_window();
                    if ms > 0 {
                        tap.freeze_waveform_prefix();
                    }
                    silent = true;
                    let result = src.seek_ms(ms);
                    if result.is_ok() && ms == 0 {
                        tap.reset_waveform(output_rate, tap.effective_duration_hint_ms());
                    }
                    if let Some(settle) = &on_active_seek {
                        if !settle(&tap, result) {
                            tap.eof.store(true, Ordering::Release);
                            tap.notify_pump();
                            break;
                        }
                    } else if let Err(e) = result {
                        if tap.seek_req.lock().is_some() {
                            continue;
                        }
                        fail_predecoder(&tap, format!("seek: {e}"), on_active_error.as_ref());
                        break;
                    }
                }

                if tap.eof.load(Ordering::Acquire) {
                    let wait = if tap.is_active() {
                        Duration::from_millis(40)
                    } else {
                        Duration::from_millis(250)
                    };
                    tap.wait_pump(wait);
                    continue;
                }

                if tap.ring.free() < chunk {
                    tap.ready.store(true, Ordering::Release);
                    if tap.is_active() {
                        tap.ring.wait_for_free(chunk, Duration::from_millis(25));
                    } else {
                        tap.wait_pump(Duration::from_millis(250));
                    }
                    continue;
                }

                let read = src.read(&mut scratch);
                if tap.should_stop_predecoding(&current_gen) {
                    break;
                }
                let seek_req = tap.seek_req.lock();
                if seek_req.is_some() {
                    continue;
                }
                if let Some(e) = src.take_error() {
                    drop(seek_req);
                    fail_predecoder(&tap, e.to_string(), on_active_error.as_ref());
                    break;
                }
                if read == 0
                    && silent
                    && let Some(settle) = &on_active_seek
                {
                    drop(seek_req);
                    if settle(&tap, Err(AudioError::PastEnd)) {
                        continue;
                    }
                    tap.eof.store(true, Ordering::Release);
                    tap.notify_pump();
                    break;
                }
                if read == 0 {
                    tap.eof.store(true, Ordering::Release);
                    tap.ready.store(true, Ordering::Release);
                    tap.notify_pump();
                    continue;
                }
                silent = false;
                let pushed = tap.ring.push(&scratch[..read]);
                let aligned = pushed & !1;
                let has_cb = waveform_callback
                    .as_ref()
                    .is_some_and(|cb| cb.read().is_some());
                let maybe_snap = if aligned > 0 {
                    tap.push_waveform_samples(&scratch[..aligned], has_cb)
                } else {
                    None
                };
                if tap.ring.len() >= chunk * 4 {
                    tap.ready.store(true, Ordering::Release);
                }
                drop(seek_req);
                tap.push_tonal_balance(&scratch[..aligned]);
                if let Some(snap) = maybe_snap
                    && let Some(cb_lock) = waveform_callback.as_ref()
                {
                    invoke_waveform_callback(cb_lock, snap);
                }
            }
        })
        .map(|_| ())
        .map_err(|e| AudioError::Decode(format!("spawn gapless predecoder: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    const SR: u32 = 48_000;

    #[test]
    fn bit_exact_zero_ms_gapless_seam_preserves_phase_and_continuity() {
        let mut ctrl = GaplessController::new();
        let tap_a = SourceTap::new(
            8_192,
            100,
            "pcm".into(),
            Some(-12.0),
            Some("A".into()),
            1,
            true,
        );
        let tap_b = SourceTap::new(
            STANDBY_RING_SAMPLES,
            100,
            "pcm".into(),
            Some(-16.0),
            Some("B".into()),
            2,
            false,
        );

        // Continuous 440 Hz stereo sine split cleanly across Track A and Track B.
        let total_frames = 2_000usize;
        let split = 1_123usize;
        let mut full = Vec::with_capacity(total_frames * 2);
        for i in 0..total_frames {
            let v = (std::f32::consts::TAU * 440.0 * (i as f32) / SR as f32).sin() * 0.5;
            full.push(v);
            full.push(v);
        }

        tap_a.ring.push(&full[..split * 2]);
        tap_a.eof.store(true, Ordering::Release);
        tap_a.ready.store(true, Ordering::Release);

        tap_b.ring.push(&full[split * 2..]);
        tap_b.eof.store(true, Ordering::Release);
        tap_b.ready.store(true, Ordering::Release);

        ctrl.set_active(Some(tap_a));
        ctrl.set_standby(Some(tap_b));

        // Pull in buffers of 512 frames so the seam lands mid-buffer!
        let mut out = Vec::new();
        let mut buf = vec![0.0_f32; 512 * 2];
        let mut promotions = Vec::new();
        while out.len() < full.len() {
            let res = ctrl.pull_interleaved(&mut buf, SR, 0.0);
            assert!(res.frames_written > 0);
            out.extend_from_slice(&buf[..res.frames_written * 2]);
            if res.promoted {
                assert_eq!(res.new_track_lkfs, Some(Some(-16.0)));
                assert!(res.promotion_frame_offset > 0 && res.promotion_frame_offset < 512);
            }
            promotions.extend(ctrl.drain_promotions());
        }

        assert_eq!(promotions.len(), 1);
        assert_eq!(promotions[0].media_id.as_deref(), Some("B"));
        assert_eq!(
            out, full,
            "0-ms gapless splice must be bit-exact across seam"
        );
    }

    #[test]
    fn equal_power_crossfade_maintains_constant_energy_and_caps_to_available_frames() {
        let mut ctrl = GaplessController::new();
        let tap_a = SourceTap::new(16_384, 200, "pcm".into(), None, Some("A".into()), 1, true);
        let tap_b = SourceTap::new(
            STANDBY_RING_SAMPLES,
            200,
            "pcm".into(),
            None,
            Some("B".into()),
            2,
            false,
        );

        // Two orthogonal signals (cos and sin at 1 kHz) with equal amplitude 0.5:
        // E[A*g_a + B*g_b]^2 = 0.5^2 * (g_a^2 + g_b^2) / 2 = constant across crossfade!
        let frames_a = 1_200usize;
        let frames_b = 1_600usize;
        let mut a = Vec::with_capacity(frames_a * 2);
        let mut b = Vec::with_capacity(frames_b * 2);
        for i in 0..frames_a {
            let v = (std::f32::consts::TAU * 1_000.0 * (i as f32) / SR as f32).cos() * 0.5;
            a.push(v);
            a.push(v);
        }
        for i in 0..frames_b {
            let v = (std::f32::consts::TAU * 1_000.0 * (i as f32) / SR as f32).sin() * 0.5;
            b.push(v);
            b.push(v);
        }
        tap_a.ring.push(&a);
        tap_a.eof.store(true, Ordering::Release);
        tap_a.ready.store(true, Ordering::Release);

        tap_b.ring.push(&b);
        tap_b.eof.store(true, Ordering::Release);
        tap_b.ready.store(true, Ordering::Release);

        ctrl.set_active(Some(tap_a));
        ctrl.set_standby(Some(tap_b));

        // Request 5.0 s crossfade -> cleanly capped to min(1200, 1600) = 1200 frames!
        let mut out = vec![0.0_f32; 2_000 * 2];
        let res = ctrl.pull_interleaved(&mut out, SR, 5.0);
        assert!(res.promoted);
        assert_eq!(res.promotion_frame_offset, 1_200);
        assert_eq!(res.frames_written, 1_600);

        let promos = ctrl.drain_promotions();
        assert_eq!(promos.len(), 1);
        assert_eq!(promos[0].frames_already_played, 1_200);

        // Check RMS energy during the crossfade stays near 0.5 / sqrt(2) (~0.3536).
        let xfade_rms = (out[..1_200 * 2]
            .iter()
            .map(|s| f64::from(*s) * f64::from(*s))
            .sum::<f64>()
            / (1_200 * 2) as f64)
            .sqrt();
        let expected_rms = 0.5_f64 / std::f64::consts::SQRT_2;
        assert!(
            (xfade_rms - expected_rms).abs() < 0.02,
            "equal-power crossfade energy drifted: {xfade_rms} vs {expected_rms}"
        );
    }

    #[test]
    fn cancel_next_and_seek_drop_standby_cleanly() {
        let mut ctrl = GaplessController::new();
        let tap_a = SourceTap::new(4_096, 100, "pcm".into(), None, Some("A".into()), 1, true);
        let tap_b = SourceTap::new(
            STANDBY_RING_SAMPLES,
            100,
            "pcm".into(),
            None,
            Some("B".into()),
            2,
            false,
        );
        tap_a.ring.push(&vec![0.25_f32; 512]);
        tap_b.ring.push(&vec![0.75_f32; 512]);
        tap_b.ready.store(true, Ordering::Release);

        ctrl.set_active(Some(tap_a));
        ctrl.set_standby(Some(tap_b));
        assert!(ctrl.standby().is_some());

        ctrl.on_seek();
        assert!(ctrl.standby().is_none());
        assert_eq!(ctrl.active_ring_len(), 0);
        assert!(!ctrl.active_eof());
        assert!(ctrl.drain_promotions().is_empty());
    }

    #[test]
    fn standby_predecoder_honors_resampler_delay_and_flushes_cleanly() {
        let dir = std::env::temp_dir().join("rytm-gapless-tests");
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("standby_44k1.wav");
        let rate = 44_100_u32;
        let frames = (rate as f32 * 0.25) as usize;
        let mut pcm = Vec::with_capacity(frames * 4);
        for i in 0..frames {
            let v = (std::f32::consts::TAU * 440.0 * (i as f32) / rate as f32).sin() * 0.5;
            let s = (v * 32_767.0) as i16;
            pcm.extend_from_slice(&s.to_le_bytes());
            pcm.extend_from_slice(&s.to_le_bytes());
        }
        {
            let mut file = std::fs::File::create(&path).expect("create wav");
            let data_len = pcm.len() as u32;
            file.write_all(b"RIFF").unwrap();
            file.write_all(&(36 + data_len).to_le_bytes()).unwrap();
            file.write_all(b"WAVE").unwrap();
            file.write_all(b"fmt ").unwrap();
            file.write_all(&16_u32.to_le_bytes()).unwrap();
            file.write_all(&1_u16.to_le_bytes()).unwrap();
            file.write_all(&2_u16.to_le_bytes()).unwrap();
            file.write_all(&rate.to_le_bytes()).unwrap();
            file.write_all(&(rate * 4).to_le_bytes()).unwrap();
            file.write_all(&4_u16.to_le_bytes()).unwrap();
            file.write_all(&16_u16.to_le_bytes()).unwrap();
            file.write_all(b"data").unwrap();
            file.write_all(&data_len.to_le_bytes()).unwrap();
            file.write_all(&pcm).unwrap();
        }

        let curr_gen = Arc::new(AtomicU64::new(10));
        let tap = SourceTap::new(
            STANDBY_RING_SAMPLES,
            250,
            "wav".into(),
            Some(-14.0),
            Some("next-id".into()),
            10,
            false,
        );
        spawn_standby_predecoder(
            Arc::clone(&tap),
            TapSourceSpec::File(path.clone()),
            SR,
            Arc::clone(&curr_gen),
        )
        .expect("spawn predecoder");

        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while !tap.eof.load(Ordering::Acquire) {
            assert!(std::time::Instant::now() < deadline, "predecoder timed out");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(tap.error.lock().is_none(), "error: {:?}", *tap.error.lock());
        assert!(tap.ready.load(Ordering::Acquire));
        assert!(tap.ring.len() > 20_000, "ring len {}", tap.ring.len());
        let desc = tap.decoder_desc.read().clone().expect("decoder desc");
        assert_eq!(desc.source_rate, 44_100);
        assert_eq!(desc.target_rate, 48_000);
        assert_eq!(
            desc.resampler_mode,
            crate::decoder::ResamplerKind::RubatoSinc64
        );

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn failed_standby_predecode_does_not_promote_empty_tap() {
        let mut ctrl = GaplessController::new();
        let tap_a = SourceTap::new(256, 50, "wav".into(), None, Some("a".into()), 1, true);
        tap_a.ring.push(&[0.25, 0.25]);
        tap_a.eof.store(true, Ordering::Release);
        tap_a.ready.store(true, Ordering::Release);

        let tap_b = SourceTap::new(256, 50, "wav".into(), None, Some("b".into()), 1, false);
        *tap_b.error.lock() = Some("open failed".into());
        tap_b.failed.store(true, Ordering::Release);
        tap_b.eof.store(true, Ordering::Release);
        tap_b.ready.store(true, Ordering::Release);

        ctrl.set_active(Some(tap_a));
        ctrl.set_standby(Some(tap_b));

        let mut out = vec![0.0_f32; 8];
        let res = ctrl.pull_interleaved(&mut out, SR, 0.0);
        assert!(!res.promoted);
        assert_eq!(res.frames_written, 1);
        assert!(ctrl.standby().is_none());
        assert!(ctrl.drain_promotions().is_empty());
    }

    #[test]
    fn rtrb_ring_and_deferred_tap_retirement_work_without_blocking() {
        let mut ctrl = GaplessController::new();
        let tap_a = SourceTap::new(64, 50, "wav".into(), None, Some("a".into()), 1, true);
        assert_eq!(tap_a.ring.push(&[0.5, 0.5, 0.25, -0.25]), 4);
        tap_a.eof.store(true, Ordering::Release);
        tap_a.ready.store(true, Ordering::Release);

        let tap_b = SourceTap::new(64, 50, "wav".into(), None, Some("b".into()), 1, true);
        assert_eq!(tap_b.ring.push(&[-0.5, 0.5, 0.75, -0.75]), 4);
        tap_b.eof.store(true, Ordering::Release);
        tap_b.ready.store(true, Ordering::Release);

        let strong_a_before = Arc::strong_count(&tap_a);
        assert_eq!(strong_a_before, 1);

        ctrl.set_active(Some(Arc::clone(&tap_a)));
        ctrl.set_standby(Some(tap_b));
        drop(tap_a);

        let mut out = vec![0.0_f32; 8];
        let res = ctrl.pull_interleaved(&mut out, SR, 0.0);
        assert!(res.promoted);
        assert_eq!(res.frames_written, 4);
        assert_eq!(out, vec![0.5, 0.5, 0.25, -0.25, -0.5, 0.5, 0.75, -0.75]);
        assert_eq!(
            ctrl.retired_taps.len(),
            1,
            "old tap drop must defer off RT thread"
        );

        let promotions = ctrl.drain_promotions();
        assert_eq!(promotions.len(), 1);
        assert_eq!(promotions[0].media_id.as_deref(), Some("b"));
        assert!(ctrl.retired_taps.is_empty());
    }

    #[test]
    fn concurrent_ring_push_pop_never_underflows_len() {
        let ring = Arc::new(RingBuffer::new(128));
        let stop = Arc::new(AtomicBool::new(false));
        let prod_ring = Arc::clone(&ring);
        let prod_stop = Arc::clone(&stop);
        let producer = std::thread::spawn(move || {
            let chunk = [0.25_f32; 16];
            for _ in 0..50_000 {
                if prod_stop.load(Ordering::Acquire) {
                    break;
                }
                let _ = prod_ring.push(&chunk);
                let _ = prod_ring.len();
            }
        });

        let mut scratch = [0.0_f32; 12];
        for _ in 0..60_000 {
            let len = ring.len();
            assert!(
                len <= ring.capacity(),
                "ring len underflowed or exceeded capacity: {len} > {}",
                ring.capacity()
            );
            let _ = ring.pop(&mut scratch);
        }
        stop.store(true, Ordering::Release);
        producer.join().expect("producer thread");
    }

    #[test]
    fn clear_keeps_counters_monotonic_and_never_inflates_len() {
        let ring = Arc::new(RingBuffer::new(128));
        let stop = Arc::new(AtomicBool::new(false));
        let reader_ring = Arc::clone(&ring);
        let reader_stop = Arc::clone(&stop);
        let reader = std::thread::spawn(move || {
            while !reader_stop.load(Ordering::Acquire) {
                let len = reader_ring.len();
                assert!(
                    len <= 16,
                    "concurrent clear inflated ring len beyond pushed chunk: {len}"
                );
            }
        });

        let chunk = [0.5_f32; 16];
        for _ in 0..5_000 {
            assert_eq!(ring.push(&chunk), 16);
            ring.clear();
        }
        stop.store(true, Ordering::Release);
        reader.join().expect("reader thread");

        let written = ring.written.load(Ordering::Acquire);
        let read = ring.read.load(Ordering::Acquire);
        assert_eq!(written, read);
        assert!(written >= 5_000 * 16);
        assert_eq!(ring.len(), 0);
        assert_eq!(ring.free(), ring.capacity());
    }

    #[test]
    fn standby_promotion_propagates_track_peak_and_clears_stale_peak() {
        let mut ctrl = GaplessController::new();
        let tap_a = SourceTap::new(64, 50, "wav".into(), Some(-18.0), Some("a".into()), 1, true);
        tap_a.set_track_peak(Some(0.75));
        assert_eq!(tap_a.ring.push(&[0.1, 0.1]), 2);
        tap_a.eof.store(true, Ordering::Release);
        tap_a.ready.store(true, Ordering::Release);

        let tap_b = SourceTap::new(
            64,
            50,
            "wav".into(),
            Some(-20.0),
            Some("b".into()),
            1,
            false,
        );
        tap_b.set_track_peak(Some(0.625));
        assert_eq!(tap_b.ring.push(&[0.2, 0.2]), 2);
        tap_b.eof.store(true, Ordering::Release);
        tap_b.ready.store(true, Ordering::Release);

        ctrl.set_active(Some(tap_a));
        ctrl.set_standby(Some(tap_b));

        let mut out = vec![0.0_f32; 8];
        let res = ctrl.pull_interleaved(&mut out, SR, 0.0);
        assert!(res.promoted);
        assert_eq!(res.new_track_lkfs, Some(Some(-20.0)));
        assert_eq!(res.new_track_peak, Some(0.625));

        let promos = ctrl.drain_promotions();
        assert_eq!(promos.len(), 1);
        assert_eq!(promos[0].track_peak, Some(0.625));
    }

    #[test]
    fn standby_predecoder_accumulates_waveform_before_and_after_promotion() {
        let wav_path = std::env::temp_dir().join("rytm_gapless_waveform_predecode.wav");
        {
            let frames = SR as usize * 2;
            let mut pcm = Vec::with_capacity(frames * 4);
            for i in 0..frames {
                let s = ((std::f32::consts::TAU * 440.0 * i as f32 / SR as f32).sin()
                    * 0.4
                    * 32_767.0) as i16;
                pcm.extend_from_slice(&s.to_le_bytes());
                pcm.extend_from_slice(&s.to_le_bytes());
            }
            let mut file = std::fs::File::create(&wav_path).expect("create wav");
            let data_len = pcm.len() as u32;
            file.write_all(b"RIFF").unwrap();
            file.write_all(&(36 + data_len).to_le_bytes()).unwrap();
            file.write_all(b"WAVEfmt ").unwrap();
            file.write_all(&16_u32.to_le_bytes()).unwrap();
            file.write_all(&1_u16.to_le_bytes()).unwrap();
            file.write_all(&2_u16.to_le_bytes()).unwrap();
            file.write_all(&SR.to_le_bytes()).unwrap();
            file.write_all(&(SR * 4).to_le_bytes()).unwrap();
            file.write_all(&4_u16.to_le_bytes()).unwrap();
            file.write_all(&16_u16.to_le_bytes()).unwrap();
            file.write_all(b"data").unwrap();
            file.write_all(&data_len.to_le_bytes()).unwrap();
            file.write_all(&pcm).unwrap();
        }

        let cb_slot: Arc<RwLock<Option<WaveformCallback>>> = Arc::new(RwLock::new(None));
        let received = Arc::new(Mutex::new(Vec::<LiveWaveformSnapshot>::new()));
        let rec_clone = Arc::clone(&received);
        *cb_slot.write() = Some(Arc::new(move |snap| {
            rec_clone.lock().push(snap);
        }));

        let current_gen = Arc::new(AtomicU64::new(1));
        let tap_a = SourceTap::new(64, 50, "wav".into(), None, Some("a".into()), 1, true);
        assert_eq!(tap_a.ring.push(&[0.1, 0.1]), 2);
        tap_a.eof.store(true, Ordering::Release);
        tap_a.ready.store(true, Ordering::Release);

        let tap_b = SourceTap::new_with_input(
            STANDBY_RING_SAMPLES,
            0,
            "wav".into(),
            None,
            Some("b".into()),
            1,
            false,
            None,
            SR,
            0,
        );
        let open_path = wav_path.clone();
        spawn_standby_predecoder_with_hooks(
            Arc::clone(&tap_b),
            SR,
            Arc::clone(&current_gen),
            move || DecodedSource::open_file(&open_path, SR),
            None,
            None,
            Some(Arc::clone(&cb_slot)),
        )
        .expect("spawn standby");

        let deadline = Instant::now() + Duration::from_secs(3);
        while !tap_b.ready.load(Ordering::Acquire) || !tap_b.has_buffered_frames() {
            assert!(Instant::now() < deadline, "standby never predecoded");
            std::thread::sleep(Duration::from_millis(5));
        }

        assert!(
            received.lock().is_empty(),
            "standby tap must not emit waveform callbacks before promotion"
        );
        let pre_snap = tap_b.live_waveform_snapshot();
        assert_eq!(pre_snap.capture_epoch, 0);
        assert!(pre_snap.map.covered_ms > 0);
        assert!(!pre_snap.map.peaks.is_empty());

        let mut ctrl = GaplessController::new();
        ctrl.set_active(Some(tap_a));
        ctrl.set_standby(Some(Arc::clone(&tap_b)));

        let mut out = vec![0.0_f32; 2_048];
        let res = ctrl.pull_interleaved(&mut out, SR, 0.0);
        assert!(res.promoted, "expected seamless promotion to tap_b");

        let promo_snap = tap_b.live_waveform_snapshot();
        assert!(
            promo_snap.capture_epoch > 0,
            "promotion must bump capture_epoch"
        );
        assert!(promo_snap.map.covered_ms >= pre_snap.map.covered_ms);
        assert!(!promo_snap.map.peaks.is_empty());

        let cb_deadline = Instant::now() + Duration::from_secs(2);
        while received.lock().is_empty() {
            assert!(
                Instant::now() < cb_deadline,
                "promoted gapless tap never emitted callback"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        let first_cb = received.lock()[0].clone();
        assert_eq!(first_cb.capture_epoch, promo_snap.capture_epoch);
        assert!(!first_cb.map.peaks.is_empty());

        ctrl.set_active(None);
        let _ = std::fs::remove_file(&wav_path);
    }

    #[test]
    fn inactive_full_standby_waits_on_pump_and_wakes_promptly_on_activate_or_cancel() {
        let wav_path = std::env::temp_dir().join("rytm_gapless_standby_idle_wait.wav");
        {
            let frames = SR as usize * 5 / 2;
            let mut pcm = Vec::with_capacity(frames * 4);
            for i in 0..frames {
                let s = ((std::f32::consts::TAU * 330.0 * i as f32 / SR as f32).sin()
                    * 0.4
                    * 32_767.0) as i16;
                pcm.extend_from_slice(&s.to_le_bytes());
                pcm.extend_from_slice(&s.to_le_bytes());
            }
            let mut file = std::fs::File::create(&wav_path).expect("create wav");
            let data_len = pcm.len() as u32;
            file.write_all(b"RIFF").unwrap();
            file.write_all(&(36 + data_len).to_le_bytes()).unwrap();
            file.write_all(b"WAVEfmt ").unwrap();
            file.write_all(&16_u32.to_le_bytes()).unwrap();
            file.write_all(&1_u16.to_le_bytes()).unwrap();
            file.write_all(&2_u16.to_le_bytes()).unwrap();
            file.write_all(&SR.to_le_bytes()).unwrap();
            file.write_all(&(SR * 4).to_le_bytes()).unwrap();
            file.write_all(&4_u16.to_le_bytes()).unwrap();
            file.write_all(&16_u16.to_le_bytes()).unwrap();
            file.write_all(b"data").unwrap();
            file.write_all(&data_len.to_le_bytes()).unwrap();
            file.write_all(&pcm).unwrap();
        }

        let chunk = (SR as usize * STEREO * DECODER_CHUNK_MS / 1_000).max(STEREO * 2);
        let curr_gen = Arc::new(AtomicU64::new(1));
        let tap = SourceTap::new(
            STANDBY_RING_SAMPLES,
            2_500,
            "wav".into(),
            None,
            Some("sb-idle".into()),
            1,
            false,
        );
        spawn_standby_predecoder(
            Arc::clone(&tap),
            TapSourceSpec::File(wav_path.clone()),
            SR,
            Arc::clone(&curr_gen),
        )
        .expect("spawn standby");

        let fill_deadline = Instant::now() + Duration::from_secs(3);
        while !tap.ready.load(Ordering::Acquire) || tap.ring.free() >= chunk {
            assert!(Instant::now() < fill_deadline, "standby never filled ring");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!tap.eof.load(Ordering::Acquire));
        std::thread::sleep(Duration::from_millis(15));

        let mut drain = vec![0.0_f32; 16_384];
        let pop_started = Instant::now();
        assert_eq!(tap.ring.pop(&mut drain), drain.len());
        std::thread::sleep(Duration::from_millis(20));
        if pop_started.elapsed() < Duration::from_millis(150) {
            assert!(
                tap.ring.free() >= drain.len(),
                "inactive standby should stay parked on pump_cv instead of 5ms ring polling"
            );
        }

        let activate_started = Instant::now();
        tap.set_active(true);
        while tap.ring.free() >= chunk && !tap.eof.load(Ordering::Acquire) {
            assert!(
                activate_started.elapsed() < Duration::from_millis(180),
                "set_active(true) did not wake parked standby promptly"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        tap.cancel();

        let tap_cancel = SourceTap::new(
            STANDBY_RING_SAMPLES,
            2_500,
            "wav".into(),
            None,
            Some("sb-cancel".into()),
            1,
            false,
        );
        spawn_standby_predecoder(
            Arc::clone(&tap_cancel),
            TapSourceSpec::File(wav_path.clone()),
            SR,
            Arc::clone(&curr_gen),
        )
        .expect("spawn standby cancel");
        let fill_deadline2 = Instant::now() + Duration::from_secs(3);
        while !tap_cancel.ready.load(Ordering::Acquire) || tap_cancel.ring.free() >= chunk {
            assert!(
                Instant::now() < fill_deadline2,
                "second standby never filled ring"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(15));

        let weak = Arc::downgrade(&tap_cancel);
        let cancel_started = Instant::now();
        tap_cancel.cancel();
        drop(tap_cancel);
        while weak.upgrade().is_some() {
            assert!(
                cancel_started.elapsed() < Duration::from_millis(180),
                "cancel() did not wake parked standby promptly"
            );
            std::thread::sleep(Duration::from_millis(2));
        }

        let _ = std::fs::remove_file(&wav_path);
    }
}

#[cfg(test)]
mod crossfade_tail_tests {
    use super::*;

    const SR: u32 = 48_000;
    /// Frames the current track has left when its decoder reaches EOF (800 ms).
    const TAIL_FRAMES: usize = 38_400;
    const CURRENT: f32 = 0.125;
    const NEXT: f32 = 0.25;

    /// The current track at EOF with [`TAIL_FRAMES`] left, and a next track
    /// that has prefetched `prefetch_frames`.
    fn handover(prefetch_frames: usize) -> (GaplessController, Arc<SourceTap>, Arc<SourceTap>) {
        let current = SourceTap::new(96_000, 800, "pcm".into(), None, Some("A".into()), 1, true);
        let next = SourceTap::new(
            96_000,
            9_000,
            "pcm".into(),
            None,
            Some("B".into()),
            2,
            false,
        );
        current.ring.push(&vec![CURRENT; TAIL_FRAMES * STEREO]);
        current.eof.store(true, Ordering::Release);
        current.ready.store(true, Ordering::Release);
        next.ring.push(&vec![NEXT; prefetch_frames * STEREO]);
        next.ready.store(true, Ordering::Release);
        let mut ctrl = GaplessController::new();
        ctrl.set_active(Some(Arc::clone(&current)));
        ctrl.set_standby(Some(Arc::clone(&next)));
        (ctrl, current, next)
    }

    #[test]
    fn short_prefetch_fades_over_the_tail_instead_of_dropping_it() {
        for prefetch in [960, TAIL_FRAMES] {
            let (mut ctrl, current, _next) = handover(prefetch);
            let mut out = vec![0.0_f32; TAIL_FRAMES * STEREO];

            let res = ctrl.pull_interleaved(&mut out, SR, 1.0);

            assert!(res.promoted, "prefetch {prefetch}");
            assert_eq!(
                res.promotion_frame_offset, TAIL_FRAMES,
                "prefetch {prefetch}"
            );
            assert!(
                current.ring.is_empty(),
                "prefetch {prefetch}: tail left behind"
            );
            let fade_start = TAIL_FRAMES - prefetch;
            assert!(
                out[..fade_start * STEREO].iter().all(|&s| s == CURRENT),
                "prefetch {prefetch}: the current track must play unchanged up to the fade"
            );
            let promos = ctrl.drain_promotions();
            assert_eq!(
                promos[0].frames_already_played, prefetch as u64,
                "prefetch {prefetch}"
            );
        }
    }

    #[test]
    fn callback_sized_pulls_promote_after_the_tail_for_any_prefetch() {
        const CALLBACK: usize = 256;
        // (crossfade secs, prefetched frames, refill before the second callback, fade frames)
        for (secs, prefetch, refill, fade) in [
            (0.0, 960, false, 0),
            (1.0, 960, false, 960),
            (1.0, 960, true, TAIL_FRAMES - CALLBACK),
            (1.0, TAIL_FRAMES, false, TAIL_FRAMES),
        ] {
            let case = format!("fade {secs} s, prefetch {prefetch}, refill {refill}");
            let (mut ctrl, current, next) = handover(prefetch);
            let mut out = [0.0_f32; CALLBACK * STEREO];
            let mut played = 0;
            let promoted_at = loop {
                assert!(played <= TAIL_FRAMES, "{case}: never promoted");
                if refill && played == CALLBACK {
                    next.ring
                        .push(&vec![NEXT; (TAIL_FRAMES - prefetch) * STEREO]);
                }
                let res = ctrl.pull_interleaved(&mut out, SR, secs);
                if res.promoted {
                    break played + res.promotion_frame_offset;
                }
                assert_eq!(res.frames_written, CALLBACK, "{case}: gap before promotion");
                played += CALLBACK;
            };

            assert_eq!(promoted_at, TAIL_FRAMES, "{case}");
            assert!(current.ring.is_empty(), "{case}: tail left behind");
            let promos = ctrl.drain_promotions();
            assert_eq!(promos[0].frames_already_played, fade as u64, "{case}");
        }
    }

    #[test]
    fn tail_survives_any_prefetch_refill_and_pull_size() {
        for secs in [0.25, 1.0, MAX_CROSSFADE_SECS] {
            for prefetch in [1, 960, 12_000, TAIL_FRAMES] {
                for refill_per_pull in [0, 480] {
                    for pull in [256, 441, 2_048, TAIL_FRAMES] {
                        let case = format!(
                            "fade {secs} s, prefetch {prefetch}, refill {refill_per_pull}/pull, pull {pull}"
                        );
                        let (mut ctrl, current, next) = handover(prefetch);
                        let mut out = vec![0.0_f32; pull * STEREO];
                        let mut heard = Vec::new();
                        let promoted_at = loop {
                            assert!(
                                heard.len() <= TAIL_FRAMES * STEREO,
                                "{case}: never promoted"
                            );
                            let res = ctrl.pull_interleaved(&mut out, SR, secs);
                            if res.promoted {
                                heard
                                    .extend_from_slice(&out[..res.promotion_frame_offset * STEREO]);
                                break heard.len() / STEREO;
                            }
                            assert_eq!(res.frames_written, pull, "{case}: gap before promotion");
                            heard.extend_from_slice(&out);
                            next.ring.push(&vec![NEXT; refill_per_pull * STEREO]);
                        };

                        assert_eq!(promoted_at, TAIL_FRAMES, "{case}");
                        assert!(current.ring.is_empty(), "{case}: tail left behind");
                        let fade = ctrl.drain_promotions()[0].frames_already_played as usize;
                        assert!(
                            fade <= crossfade_window_frames(secs, SR).min(TAIL_FRAMES),
                            "{case}: fade {fade}"
                        );
                        assert!(
                            heard[..(TAIL_FRAMES - fade) * STEREO]
                                .iter()
                                .all(|&s| s == CURRENT),
                            "{case}: the current track must play unchanged up to the fade"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn push_counted_but_not_committed_is_neither_mixed_nor_lost() {
        let current = SourceTap::new(4_096, 100, "pcm".into(), None, Some("A".into()), 1, true);
        let next = SourceTap::new(4_096, 100, "pcm".into(), None, Some("B".into()), 2, false);
        current.ring.push(&[CURRENT; 512]);
        current.eof.store(true, Ordering::Release);
        current.ready.store(true, Ordering::Release);
        let mut ctrl = GaplessController::new();
        ctrl.set_active(Some(Arc::clone(&current)));
        ctrl.set_standby(Some(Arc::clone(&next)));

        // Hold the next track's producer where `push_locked` has counted the
        // samples in `written` but not committed them.
        let mut producer = next.ring.producer.lock();
        let mut chunk = producer.write_chunk(512).expect("free slots");
        let (first, second) = chunk.as_mut_slices();
        first.fill(NEXT);
        second.fill(NEXT);
        next.ring.written.fetch_add(512, Ordering::Release);

        let mut during = [0.0_f32; 512];
        let held = ctrl.pull_interleaved(&mut during, SR, 1.0);
        chunk.commit_all();
        drop(producer);
        let mut after = [0.0_f32; 512];
        let resumed = ctrl.pull_interleaved(&mut after, SR, 1.0);

        assert_eq!(held.frames_written, 256);
        assert!(
            during.iter().all(|&s| s == CURRENT),
            "the current track must play whole while the next one has nothing committed"
        );
        assert!(!held.promoted && resumed.promoted);
        assert_eq!(resumed.promotion_frame_offset, 0);
        assert_eq!(resumed.frames_written, 256);
        assert!(
            after.iter().all(|&s| s == NEXT),
            "the committed push must play whole"
        );
        assert!(current.ring.is_empty() && next.ring.is_empty());
    }

    #[test]
    fn next_track_swapped_mid_fade_gives_up_frames_only_with_the_current_one() {
        let current = SourceTap::new(4_096, 100, "pcm".into(), None, Some("A".into()), 1, true);
        let next = SourceTap::new(4_096, 100, "pcm".into(), None, Some("B".into()), 2, false);
        current.ring.push(&[CURRENT; 2_000]);
        current.eof.store(true, Ordering::Release);
        current.ready.store(true, Ordering::Release);
        next.ring.push(&[NEXT; 2_000]);
        let mut ctrl = GaplessController::new();
        ctrl.set_active(Some(Arc::clone(&current)));
        ctrl.set_standby(Some(next));
        let mut out = [0.0_f32; 512];
        let first = ctrl.pull_interleaved(&mut out, SR, 1.0);
        assert!(
            out.iter().any(|&s| s != CURRENT),
            "the fade over the 1000-frame tail must already be open"
        );

        // The replacement has 100 frames committed and 100 more counted in
        // `written` but not committed yet.
        let replacement =
            SourceTap::new(4_096, 100, "pcm".into(), None, Some("C".into()), 3, false);
        replacement.ring.push(&[0.5; 200]);
        ctrl.set_standby(Some(Arc::clone(&replacement)));
        let mut producer = replacement.ring.producer.lock();
        let mut chunk = producer.write_chunk(200).expect("free slots");
        let (head, tail) = chunk.as_mut_slices();
        head.fill(0.5);
        tail.fill(0.5);
        replacement.ring.written.fetch_add(200, Ordering::Release);

        let second = ctrl.pull_interleaved(&mut out, SR, 1.0);
        chunk.commit_all();
        drop(producer);

        assert_eq!(
            current.ring.len() / STEREO,
            1_000 - first.frames_written - second.frames_written,
            "every frame heard must take exactly one frame of the current track"
        );
    }

    #[test]
    fn pre_wait_notify_and_set_active_wake_wait_pump_immediately() {
        let tap = SourceTap::new(1_024, 100, "pcm".into(), None, Some("W".into()), 1, false);
        let tap_notify = Arc::clone(&tap);
        let elapsed_notify = std::thread::spawn(move || {
            tap_notify.bind_pump_thread();
            tap_notify.notify_pump();
            let start = Instant::now();
            tap_notify.wait_pump(Duration::from_millis(250));
            start.elapsed()
        })
        .join()
        .unwrap();
        assert!(
            elapsed_notify < Duration::from_millis(40),
            "notify_pump before wait_pump slept {elapsed_notify:?}"
        );

        let tap2 = SourceTap::new(1_024, 100, "pcm".into(), None, Some("W2".into()), 2, false);
        let tap2_active = Arc::clone(&tap2);
        let elapsed_active = std::thread::spawn(move || {
            tap2_active.bind_pump_thread();
            tap2_active.set_active(true);
            let start = Instant::now();
            tap2_active.wait_pump(Duration::from_millis(250));
            start.elapsed()
        })
        .join()
        .unwrap();
        assert!(
            elapsed_active < Duration::from_millis(40),
            "set_active before wait_pump slept {elapsed_active:?}"
        );
    }
}
