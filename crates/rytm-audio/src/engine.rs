//! Thread-safe audio output engine.
//!
//! [`AudioEngine`] owns either a `cpal` shared output stream or an opt-in
//! Windows WASAPI Exclusive stream ([`crate::wasapi_excl`]), fed through bounded
//! ring buffers by background decoder threads ([`DecodedSource`] / [`crate::gapless`]).
//! The realtime render path applies the DSP chain ([`EqProcessor`]), post-DSP /
//! pre-volume BS.1770-4 metering ([`LoudnessMeter`]), and lock-free spectrum tap
//! forwarding with zero heap allocations, zero FFT, and zero heavy locks.

use std::cell::RefCell;
use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use cpal::Sample;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use parking_lot::{Condvar, Mutex, RwLock};
use rytm_core::{
    AudioDeviceInfo, EqSettings, LoudnessMeterSnapshot, OutputFormat, PlaybackStatus, SignalPath,
    SignalStage, TrackWaveformMap, VideoSyncFrame,
};

use crate::AudioError;
use crate::decoder::{
    DecodedSource, DecoderDescription, ResamplerKind, UrlRefreshFn, UrlRefreshWithHeadersFn,
};
use crate::dsp::EqProcessor;
use crate::fft::SpectrumAnalyzer;
use crate::gapless::{
    GaplessController, GaplessPromotion, PullResult, RingBuffer, SourceTap,
    invoke_waveform_callback, ring_samples_for_crossfade, spawn_standby_predecoder_with_hooks,
};
use crate::meter::{LoudnessMeter, METER_TAP_LABEL, MeterTelemetry};
use crate::time_stretch::WsolaTimeStretcher;
use crate::wasapi_excl::{
    self, ExclusiveStreamHandle, quantize_i16_tpdf, quantize_i24_tpdf, quantize_i32_tpdf,
    quantize_u16_tpdf, sanitize_unit_f32,
};

pub use crate::eq_advice::EqAdvice;

mod bluetooth;
#[cfg(test)]
mod route_tests;
pub use bluetooth::OutputRefresh;

const STATUS_STOPPED: u8 = 0;
const STATUS_LOADING: u8 = 1;
const STATUS_PLAYING: u8 = 2;
const STATUS_PAUSED: u8 = 3;

/// Engine always plays interleaved stereo internally.
const STEREO: usize = 2;
/// Amount of audio buffered before a source reports `Playing`.
const PREFILL_MS: usize = 120;
/// Decoder chunk size, in milliseconds of stereo audio.
const DECODER_CHUNK_MS: usize = 10;
/// Sample rate used until a device (or the headless fallback) is set up.
const DEFAULT_RATE: u32 = 48_000;
/// Fallback output buffer latency (ms) when a live OS shared stream reports `BufferSize::Default`.
const DEFAULT_SHARED_OUTPUT_LATENCY_MS: u32 = 35;
/// Upper bound on compensated output buffer latency (ms).
const MAX_OUTPUT_LATENCY_MS: u32 = 250;
/// A position nearer than this (ms) to a song's stated length is its end. Catalogs
/// state whole seconds, and files state a little more than they hold.
const SONG_END_SLACK_MS: u64 = 1_000;
/// Initial volume, matching `rytm_core::PlaybackSnapshot`.
const DEFAULT_VOLUME: f32 = 0.85;
/// Capacity of the non-blocking visualizer tap ring (in stereo samples).
const VIZ_RING_SAMPLES: usize = 16_384;
/// Maximum stereo frames rendered per realtime audio chunk.
const MAX_CB_FRAMES: usize = 8_192;
/// Worst-case `RateAdapter` scratch/queue sample count (`4.0x` rate at `MAX_CB_FRAMES` + margin).
const RATE_ADAPTER_MAX_SAMPLES: usize = (MAX_CB_FRAMES * 4 + 4) * STEREO;

#[inline]
fn f32_bits(v: f32) -> u32 {
    v.to_bits()
}

#[inline]
fn bits_f32(bits: u32) -> f32 {
    f32::from_bits(bits)
}

/// Perceptual ~60 dB logarithmic volume taper (`0.0 -> 0.0`, `1.0 -> 1.0`,
/// `(10^(3*v) - 1) / 999`).
#[inline]
pub fn volume_to_linear_gain(v: f32) -> f32 {
    if !v.is_finite() || v <= 0.0 {
        0.0
    } else if v >= 1.0 {
        1.0
    } else {
        (10_f32.powf(3.0 * v) - 1.0) / 999.0
    }
}

/// What the engine should play.
#[derive(Clone)]
pub enum AudioInput {
    #[cfg(test)]
    MockPcm(String),
    /// A local audio file (Symphonia first, ffmpeg fallback).
    File(PathBuf),
    /// A remote/streaming URL, or a `file://` URL / plain local path.
    Url(String),
    /// A remote/streaming URL with a refresh callback invoked on HTTP 403/410.
    UrlWithRefresh { url: String, refresh: UrlRefreshFn },
    /// A remote/streaming URL with an optional User-Agent, refresh callback, and allowed local origin.
    UrlWithHeaders {
        url: String,
        user_agent: Option<String>,
        refresh: Option<UrlRefreshWithHeadersFn>,
        allowed_origin: Option<String>,
    },
}

impl fmt::Debug for AudioInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::File(p) => f.debug_tuple("File").field(p).finish(),
            #[cfg(test)]
            Self::MockPcm(_) => f.write_str("MockPcm"),
            Self::Url(u) => f.debug_tuple("Url").field(u).finish(),
            Self::UrlWithRefresh { url, .. } => f
                .debug_struct("UrlWithRefresh")
                .field("url", url)
                .field("refresh", &"<fn>")
                .finish(),
            Self::UrlWithHeaders {
                url, user_agent, ..
            } => f
                .debug_struct("UrlWithHeaders")
                .field("url", url)
                .field("user_agent", user_agent)
                .finish_non_exhaustive(),
        }
    }
}

impl AudioInput {
    fn validate(&self) -> Result<(), AudioError> {
        match self {
            #[cfg(test)]
            Self::MockPcm(_) => Ok(()),
            Self::File(path) => {
                if path.is_file() {
                    Ok(())
                } else {
                    Err(AudioError::InvalidInput(format!(
                        "file not found: {}",
                        path.display()
                    )))
                }
            }
            Self::Url(url)
            | Self::UrlWithRefresh { url, .. }
            | Self::UrlWithHeaders { url, .. } => {
                if !url.trim().is_empty() {
                    Ok(())
                } else {
                    Err(AudioError::InvalidInput(format!("empty URL: {url:?}")))
                }
            }
        }
    }

    fn open(self, output_rate: u32) -> Result<DecodedSource, AudioError> {
        match self {
            #[cfg(test)]
            Self::MockPcm(url) => crate::decoder::tests::mock_pcm_source(&url, output_rate),
            Self::File(path) => DecodedSource::open_file(&path, output_rate),
            Self::Url(url) => DecodedSource::open_url(&url, output_rate),
            Self::UrlWithRefresh { url, refresh } => {
                DecodedSource::open_url_with_refresh(&url, output_rate, Some(refresh))
            }
            Self::UrlWithHeaders {
                url,
                user_agent,
                refresh,
                allowed_origin,
            } => DecodedSource::open_url_with_headers_and_origin(
                url,
                user_agent,
                refresh,
                allowed_origin,
                output_rate,
            ),
        }
    }
}

/// Snapshot of whether a standby pre-decoded tap is present, whether it has
/// decoded initial audio (`ready`), and whether its pre-decoder has failed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StandbyHealth {
    pub present: bool,
    pub ready: bool,
    pub failed: bool,
}

/// Result of a media-scoped seek attempt on [`AudioEngine`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaSeekResult {
    Applied,
    Stopped,
    MediaMismatch,
}

/// Incremental live waveform snapshot captured on the decoder thread for an
/// active playback session (`capture_epoch`).
#[derive(Debug, Clone)]
pub struct LiveWaveformSnapshot {
    pub track_id: Option<String>,
    pub capture_epoch: u64,
    pub revision: u32,
    pub map: TrackWaveformMap,
}

/// Callback invoked on decoder threads (throttled to at most once every 250 ms)
/// whenever the active track's captured waveform advances.
pub type WaveformCallback = Arc<dyn Fn(LiveWaveformSnapshot) + Send + Sync>;

/// A consistent snapshot of the engine state.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioMetrics {
    pub status: PlaybackStatus,
    /// Last confirmed position if this error interrupted a seek.
    pub seek_rollback_ms: Option<u64>,
    pub position_ms: u64,
    pub raw_position_ms: u64,
    /// Whether any audio has been rendered since the last start or seek.
    pub sounded: bool,
    pub duration_ms: u64,
    pub codec_info: String,
    pub volume: f32,
    pub muted: bool,
    pub playback_rate: f32,
}

/// Pitch-preserving playback-rate adapter sitting between [`GaplessController`] and the output.
///
/// Consumes stereo frames from `gapless` and produces output frames at
/// `output_rate` while advancing the *source* position at `playback_rate` via
/// Joint-Stereo WSOLA time-stretching (`0.25x..=4.0x`). At `rate == 1.0`,
/// operates in bit-exact 1:1 pass-through mode without processing.
struct RateAdapter {
    rate: f64,
    stretcher: WsolaTimeStretcher,
    stage: Vec<f32>,
    /// Source frames consumed since the last reset / track promotion.
    src_frames_total: f64,
}

impl RateAdapter {
    fn new() -> Self {
        Self {
            rate: 1.0,
            stretcher: WsolaTimeStretcher::new(),
            stage: vec![0.0; RATE_ADAPTER_MAX_SAMPLES],
            src_frames_total: 0.0,
        }
    }

    fn set_rate(&mut self, rate: f32) {
        self.rate = f64::from(rate.clamp(0.25, 4.0));
    }

    /// Clear stretcher state (play / seek / stop).
    fn reset(&mut self) {
        self.stretcher.reset();
        self.src_frames_total = 0.0;
    }

    /// Pull up to `out.len()/2` output frames from `gapless` into `out`, chunking
    /// by `MAX_CB_FRAMES` so `stage` and stretcher buffers never reallocate on the RT thread.
    fn pull_from_gapless(
        &mut self,
        gapless: &mut GaplessController,
        out: &mut [f32],
        output_rate: u32,
        crossfade_secs: f32,
    ) -> PullResult {
        let even_len = out.len() & !1;
        if even_len == 0 {
            return PullResult {
                frames_written: 0,
                promoted: false,
                promotion_frame_offset: 0,
                new_track_lkfs: None,
                new_track_peak: None,
            };
        }
        if even_len <= MAX_CB_FRAMES * STEREO {
            return self.pull_chunk_from_gapless(
                gapless,
                &mut out[..even_len],
                output_rate,
                crossfade_secs,
            );
        }

        let mut total_written = 0usize;
        let mut any_promoted = false;
        let mut first_promo_offset = 0usize;
        let mut last_lkfs = None;
        let mut last_peak = None;
        for chunk in out[..even_len].chunks_mut(MAX_CB_FRAMES * STEREO) {
            let chunk_frames = chunk.len() / STEREO;
            let res = self.pull_chunk_from_gapless(gapless, chunk, output_rate, crossfade_secs);
            if res.promoted && !any_promoted {
                any_promoted = true;
                first_promo_offset = total_written + res.promotion_frame_offset;
            }
            if res.new_track_lkfs.is_some() {
                last_lkfs = res.new_track_lkfs;
            }
            if res.new_track_peak.is_some() {
                last_peak = res.new_track_peak;
            }
            total_written += res.frames_written;
            if res.frames_written < chunk_frames {
                break;
            }
        }
        if total_written * STEREO < even_len {
            out[total_written * STEREO..even_len].fill(0.0);
        }
        PullResult {
            frames_written: total_written,
            promoted: any_promoted,
            promotion_frame_offset: first_promo_offset,
            new_track_lkfs: last_lkfs,
            new_track_peak: last_peak,
        }
    }

    fn pull_chunk_from_gapless(
        &mut self,
        gapless: &mut GaplessController,
        out: &mut [f32],
        output_rate: u32,
        crossfade_secs: f32,
    ) -> PullResult {
        let frames = (out.len() / STEREO).min(MAX_CB_FRAMES);
        if frames == 0 {
            return PullResult {
                frames_written: 0,
                promoted: false,
                promotion_frame_offset: 0,
                new_track_lkfs: None,
                new_track_peak: None,
            };
        }

        // Bit-exact 1:1 pass-through when rate == 1.0 (after smoothly draining any prior stretch tail).
        if (self.rate - 1.0).abs() <= 1e-6 {
            let mut w = 0usize;
            if self.stretcher.has_pending() {
                w = self
                    .stretcher
                    .drain_to_passthrough(output_rate, &mut out[..frames * STEREO]);
                self.src_frames_total += w as f64;
            }

            if w < frames && !self.stretcher.has_pending() {
                let res = gapless.pull_interleaved(
                    &mut out[w * STEREO..frames * STEREO],
                    output_rate,
                    crossfade_secs,
                );
                if res.promoted {
                    self.src_frames_total = gapless.active_frames_pulled() as f64;
                } else {
                    self.src_frames_total += res.frames_written as f64;
                }
                return PullResult {
                    frames_written: w + res.frames_written,
                    promoted: res.promoted,
                    promotion_frame_offset: if res.promoted {
                        w + res.promotion_frame_offset
                    } else {
                        0
                    },
                    new_track_lkfs: res.new_track_lkfs,
                    new_track_peak: res.new_track_peak,
                };
            }
            return PullResult {
                frames_written: w,
                promoted: false,
                promotion_frame_offset: 0,
                new_track_lkfs: None,
                new_track_peak: None,
            };
        }

        let mut promoted = false;
        let mut promotion_frame_offset = 0usize;
        let mut new_track_lkfs = None;
        let mut new_track_peak = None;
        let mut w = 0usize;
        let mut gapless_exhausted = false;
        let stage_max_frames = self.stage.len() / STEREO;

        self.stretcher.ensure_sample_rate(output_rate);

        while w < frames {
            self.stretcher.process(output_rate, self.rate, frames - w);
            w += self
                .stretcher
                .pop_output(&mut out[w * STEREO..frames * STEREO]);
            if w >= frames {
                break;
            }

            if !gapless_exhausted {
                let pull_frames = self
                    .stretcher
                    .max_push_frames()
                    .min(stage_max_frames)
                    .min(2_048);
                if pull_frames > 0 {
                    let res = gapless.pull_interleaved(
                        &mut self.stage[..pull_frames * STEREO],
                        output_rate,
                        crossfade_secs,
                    );
                    if res.promoted && !promoted {
                        promoted = true;
                        promotion_frame_offset = (w
                            + (res.promotion_frame_offset as f64 / self.rate).round() as usize)
                            .min(frames);
                        new_track_lkfs = res.new_track_lkfs;
                        new_track_peak = res.new_track_peak;
                    }
                    if res.frames_written > 0 {
                        let _ = self
                            .stretcher
                            .push_input(&self.stage[..res.frames_written * STEREO]);
                        self.stretcher.process(output_rate, self.rate, frames - w);
                        continue;
                    }
                    gapless_exhausted = true;
                }
            }

            if gapless_exhausted
                && gapless.active_eof()
                && gapless.active_ring_len() == 0
                && gapless.standby().is_none()
            {
                self.stretcher.flush_eof(output_rate, self.rate);
                let after = self
                    .stretcher
                    .pop_output(&mut out[w * STEREO..frames * STEREO]);
                w += after;
                if after == 0 && !self.stretcher.has_pending() {
                    break;
                }
                if after == 0 {
                    break;
                }
            } else {
                let before_out = self.stretcher.out_frames_len();
                self.stretcher.process(output_rate, self.rate, frames - w);
                let after = self
                    .stretcher
                    .pop_output(&mut out[w * STEREO..frames * STEREO]);
                w += after;
                if after == 0 && self.stretcher.out_frames_len() == before_out {
                    break;
                }
            }
        }

        if promoted {
            self.src_frames_total = (gapless.active_frames_pulled() as f64
                - self.stretcher.pending_source_frames(self.rate))
            .max(0.0);
        } else {
            self.src_frames_total += w as f64 * self.rate;
        }

        if w < frames {
            out[w * STEREO..frames * STEREO].fill(0.0);
        }

        PullResult {
            frames_written: w,
            promoted,
            promotion_frame_offset,
            new_track_lkfs,
            new_track_peak,
        }
    }
}

struct PlaybackFault {
    message: String,
    seek_rollback_ms: Option<u64>,
}

struct PlaybackPipeline {
    adapter: RateAdapter,
    gapless: GaplessController,
    /// The confirmed position to restore while a requested seek has not landed
    /// yet. `None` once the active decoder confirms it or its audio plays.
    seek_fallback_ms: Option<u64>,
}

/// Everything shared between the API, decoder threads, audio callbacks, and
/// headless clock. All fields are `Send + Sync`.
struct Inner {
    // Real-time control surfaces (atomically readable on the audio callback thread).
    volume_bits: AtomicU32,
    volume_gain_cur_bits: AtomicU32,
    gain_has_audio: AtomicBool,
    muted: AtomicBool,
    sleep_fade_target_bits: AtomicU32,
    sleep_fade_current_bits: AtomicU32,
    last_sample_bits: [AtomicU32; 2],
    pause_fade_pos: AtomicU32,
    pause_fade_total: AtomicU32,
    resume_fade_pos: AtomicU32,
    resume_fade_total: AtomicU32,
    rate_bits: AtomicU32,
    crossfade_secs_bits: AtomicU32,
    pending_lkfs_bits: AtomicU32,
    lkfs_dirty: AtomicBool,
    pending_peak_bits: AtomicU32,
    peak_dirty: AtomicBool,
    eq: RwLock<EqSettings>,
    eq_dirty: AtomicBool,
    eq_stages: RwLock<Vec<SignalStage>>,
    status: AtomicU8,
    // Session & continuity state.
    generation: AtomicU64,
    standby_generation: Arc<AtomicU64>,
    seek_base_ms: AtomicU64,
    src_frames_bits: AtomicU64,
    duration_hint_ms: AtomicU64,
    decoded_duration_ms: AtomicU64,
    codec_info: RwLock<String>,
    active_media_id: RwLock<Option<String>>,
    active_decoder_desc: RwLock<Option<DecoderDescription>>,
    sync_epoch: AtomicU64,
    sync_seq: AtomicU64,
    error: Mutex<Option<PlaybackFault>>,
    stream_error: Mutex<Option<String>>,
    output_rate: AtomicU32,
    output_latency_ms: AtomicU32,
    output_switching: AtomicBool,
    output_bit_depth: AtomicU32,
    device_channels: AtomicU32,
    output_format: RwLock<Option<OutputFormat>>,
    bluetooth_music_mode: AtomicBool,
    bluetooth_headroom: AtomicBool,
    headless: AtomicBool,
    clock_enabled: AtomicBool,
    headless_thread_started: AtomicBool,
    clock_mu: Mutex<()>,
    clock_cv: Condvar,
    silent_frames_fed: AtomicU32,
    idle_telemetry_reset: AtomicBool,
    handles: AtomicUsize,
    shutdown: AtomicBool,
    underruns: AtomicU64,
    // Active output device state.
    active_device_id: RwLock<Option<String>>,
    active_device_name: RwLock<String>,
    output_format_label: RwLock<String>,
    shared_backend_label: RwLock<String>,
    wasapi_exclusive_active: AtomicBool,
    // Audio pipeline, DSP, metering, and non-blocking visualizer tap.
    pipeline: Mutex<PlaybackPipeline>,
    eq_proc: Mutex<EqProcessor>,
    meter: Mutex<LoudnessMeter>,
    telemetry: Arc<MeterTelemetry>,
    viz_ring: RingBuffer,
    analyzer: Mutex<SpectrumAnalyzer>,
    viz_scratch: Mutex<Vec<f32>>,
    waveform_capture_epoch: Arc<AtomicU64>,
    waveform_callback: Arc<RwLock<Option<WaveformCallback>>>,
    active_waveform_track_id: RwLock<Option<String>>,
    /// Every tap given a decoder, so `eq_advice` finds the active one by its
    /// capture epoch without taking the pipeline lock the audio callback uses.
    advice_taps: Mutex<Vec<Weak<SourceTap>>>,
    // Live streams (dropped on switch or engine drop).
    stream: Mutex<Option<cpal::Stream>>,
    exclusive_stream: Mutex<Option<ExclusiveStreamHandle>>,
}

impl Inner {
    fn register_advice_tap(&self, tap: &Arc<SourceTap>) {
        let mut taps = self.advice_taps.lock();
        taps.retain(|weak| weak.strong_count() > 0);
        taps.push(Arc::downgrade(tap));
    }

    fn report_active_tap_error(&self, tap: &Arc<SourceTap>, message: String) {
        let mut pipe = self.pipeline.lock();
        if pipe
            .gapless
            .active()
            .is_some_and(|active| Arc::ptr_eq(active, tap))
        {
            self.stop_on_error(&mut pipe, message);
        }
    }

    fn stop_on_error(&self, pipe: &mut PlaybackPipeline, message: String) {
        // Opening a resumed source can fail before the decoder ever attempts the seek.
        pipe.seek_fallback_ms = None;
        self.stop_with_fault(message, None);
    }

    fn stop_with_fault(&self, message: String, seek_rollback_ms: Option<u64>) {
        if let Some(fallback_ms) = seek_rollback_ms {
            self.seek_base_ms.store(fallback_ms, Ordering::Relaxed);
            self.src_frames_bits
                .store(0.0_f64.to_bits(), Ordering::Relaxed);
            self.sync_epoch.fetch_add(1, Ordering::AcqRel);
        }
        *self.error.lock() = Some(PlaybackFault {
            message,
            seek_rollback_ms,
        });
        self.status.store(STATUS_STOPPED, Ordering::Release);
    }

    /// Whether the position that was asked for is the end of `tap`'s song, so
    /// that finding nothing to play there is no failure. If nobody knows the
    /// length, the missing audio is what tells the end.
    fn asked_for_the_end(&self, tap: &SourceTap) -> bool {
        let position = self.seek_base_ms.load(Ordering::Relaxed);
        let length = tap.effective_duration_hint_ms();
        position > 0 && (length == 0 || position.abs_diff(length) < SONG_END_SLACK_MS)
    }

    /// Settles the seek that `tap`'s decoder just ran and returns whether that
    /// decoder should keep decoding. A newer request supersedes the outcome.
    /// Success confirms the target. If the decoder then finds no audio at all,
    /// it comes back with [`AudioError::PastEnd`], as it does after a start.
    /// At the end of the song that leaves `tap` at its end, from where one can
    /// still seek back. Failure stops playback, because the decoder would
    /// otherwise resume from wherever the failed seek left it.
    fn settle_seek(&self, tap: &Arc<SourceTap>, result: Result<(), AudioError>) -> bool {
        let mut pipe = self.pipeline.lock();
        if !pipe
            .gapless
            .active()
            .is_some_and(|active| Arc::ptr_eq(active, tap))
        {
            return false;
        }
        if tap.seek_req.lock().is_some() {
            return true;
        }
        match result {
            Ok(()) => {
                pipe.seek_fallback_ms = None;
                true
            }
            Err(AudioError::PastEnd) if self.asked_for_the_end(tap) => {
                pipe.seek_fallback_ms = None;
                tap.eof.store(true, Ordering::Release);
                tap.ready.store(true, Ordering::Release);
                self.leave_loading();
                true
            }
            Err(error) => {
                tracing::warn!(%error, "seek failed");
                self.stop_with_fault(format!("seek: {error}"), pipe.seek_fallback_ms.take());
                false
            }
        }
    }

    fn finish_loading(&self, tap: &Arc<SourceTap>) {
        let pipe = self.pipeline.lock();
        if pipe
            .gapless
            .active()
            .is_some_and(|active| Arc::ptr_eq(active, tap))
        {
            self.leave_loading();
        }
    }

    fn notify_clock(&self) {
        let _guard = self.clock_mu.lock();
        self.clock_cv.notify_all();
    }

    fn leave_loading(&self) {
        if self
            .status
            .compare_exchange(
                STATUS_LOADING,
                STATUS_PLAYING,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
        {
            self.notify_clock();
        }
    }

    fn current_position_ms(&self) -> u64 {
        let base = self.seek_base_ms.load(Ordering::Relaxed);
        let rate = self.output_rate.load(Ordering::Relaxed).max(1);
        let src_frames = f64::from_bits(self.src_frames_bits.load(Ordering::Relaxed));
        let clean_frames = if src_frames.is_finite() && src_frames >= 0.0 {
            src_frames
        } else {
            0.0
        };
        base.saturating_add((clean_frames * 1000.0 / rate as f64) as u64)
    }

    fn compensated_position_ms(&self) -> u64 {
        let pos = self.current_position_ms();
        if self.status.load(Ordering::Acquire) == STATUS_PLAYING
            && !self.headless.load(Ordering::Acquire)
            && !self.output_switching.load(Ordering::Acquire)
            && !self.clock_enabled.load(Ordering::Acquire)
        {
            let latency_ms = self.output_latency_ms.load(Ordering::Relaxed);
            let rate = bits_f32(self.rate_bits.load(Ordering::Relaxed));
            let rate_f64 = if rate.is_finite() && rate > 0.0 {
                f64::from(rate)
            } else {
                1.0
            };
            let latency = (f64::from(latency_ms) * rate_f64).round() as u64;
            let base = self.seek_base_ms.load(Ordering::Relaxed);
            pos.saturating_sub(latency).max(base)
        } else {
            pos
        }
    }

    fn finalize_at_eof(&self, position_ms: u64, active: Option<&Arc<SourceTap>>) {
        if let Some(act) = active {
            let Some(tap_error) = act.error.try_lock() else {
                return;
            };
            if let Some(message) = tap_error.as_ref() {
                let Some(mut error) = self.error.try_lock() else {
                    return;
                };
                error.get_or_insert_with(|| PlaybackFault {
                    message: message.clone(),
                    seek_rollback_ms: None,
                });
            }
        }
        if self.decoded_duration_ms.load(Ordering::Relaxed) == 0 && position_ms > 0 {
            self.decoded_duration_ms
                .store(position_ms, Ordering::Relaxed);
        }
        self.status.store(STATUS_STOPPED, Ordering::Release);
        if let Some(act) = active {
            act.notify_pump();
        }
    }

    fn reset_idle_silence_gate(&self) {
        self.silent_frames_fed.store(0, Ordering::Relaxed);
        self.idle_telemetry_reset.store(false, Ordering::Relaxed);
    }

    fn publish_output_format(&self, format: Option<OutputFormat>) {
        *self.output_format.write() = format;
        let guard = format.is_some_and(|out| out.bluetooth && !out.voice)
            && self.bluetooth_music_mode.load(Ordering::Acquire);
        if self.bluetooth_headroom.swap(guard, Ordering::AcqRel) != guard {
            self.eq_dirty.store(true, Ordering::Release);
            self.refresh_eq_stages_snapshot();
        }
    }

    fn refresh_eq_stages_snapshot(&self) {
        let eq = self.eq.read().clone();
        let lkfs = self.telemetry.snapshot().track_lkfs;
        let peak_raw = f32::from_bits(self.pending_peak_bits.load(Ordering::Relaxed));
        let peak = (peak_raw.is_finite() && peak_raw > 0.0).then_some(peak_raw);
        let rate = self.output_rate.load(Ordering::Relaxed).max(8_000);
        let mut tmp = EqProcessor::new(rate);
        tmp.set_track_loudness_with_peak(lkfs, peak);
        tmp.apply_settings(&eq);
        tmp.set_bluetooth_headroom(self.bluetooth_headroom.load(Ordering::Acquire));
        *self.eq_stages.write() = tmp.describe();
    }
}

trait SampleSink {
    fn len(&self) -> usize;
    fn write_sample(&mut self, idx: usize, sample_f32: f32, rng: &mut u64);
    fn silence_all(&mut self);
}

impl SampleSink for &mut [f32] {
    fn len(&self) -> usize {
        <[f32]>::len(self)
    }
    fn write_sample(&mut self, idx: usize, sample_f32: f32, _rng: &mut u64) {
        self[idx] = sanitize_unit_f32(sample_f32);
    }
    fn silence_all(&mut self) {
        self.fill(0.0);
    }
}

impl SampleSink for &mut [i16] {
    fn len(&self) -> usize {
        <[i16]>::len(self)
    }
    fn write_sample(&mut self, idx: usize, sample_f32: f32, rng: &mut u64) {
        self[idx] = quantize_i16_tpdf(sample_f32, rng);
    }
    fn silence_all(&mut self) {
        self.fill(0);
    }
}

impl SampleSink for &mut [u16] {
    fn len(&self) -> usize {
        <[u16]>::len(self)
    }
    fn write_sample(&mut self, idx: usize, sample_f32: f32, rng: &mut u64) {
        self[idx] = quantize_u16_tpdf(sample_f32, rng);
    }
    fn silence_all(&mut self) {
        self.fill(32_768);
    }
}

impl SampleSink for &mut [cpal::I24] {
    fn len(&self) -> usize {
        <[cpal::I24]>::len(self)
    }
    fn write_sample(&mut self, idx: usize, sample_f32: f32, rng: &mut u64) {
        let q = quantize_i24_tpdf(sample_f32, rng);
        self[idx] = cpal::I24::new(q).unwrap_or(cpal::I24::EQUILIBRIUM);
    }
    fn silence_all(&mut self) {
        self.fill(cpal::I24::EQUILIBRIUM);
    }
}

impl SampleSink for &mut [i32] {
    fn len(&self) -> usize {
        <[i32]>::len(self)
    }
    fn write_sample(&mut self, idx: usize, sample_f32: f32, rng: &mut u64) {
        self[idx] = quantize_i32_tpdf(sample_f32, rng);
    }
    fn silence_all(&mut self) {
        self.fill(0);
    }
}

/// Core realtime render step shared across cpal, WASAPI Exclusive, and headless
/// clock: pull (with gapless splice/crossfade) -> DSP -> post-DSP/pre-volume
/// loudness meter -> non-blocking visualizer tap. Zero heap allocations, zero FFT,
/// and strictly non-blocking (`try_lock` / `try_read` only).
fn render_stereo(inner: &Inner, stereo: &mut [f32]) -> usize {
    let frames = stereo.len() / STEREO;
    if frames == 0 {
        return 0;
    }

    let status = inner.status.load(Ordering::Acquire);
    let crossfade_secs = bits_f32(inner.crossfade_secs_bits.load(Ordering::Relaxed));

    let mut pull_res = PullResult {
        frames_written: 0,
        promoted: false,
        promotion_frame_offset: 0,
        new_track_lkfs: None,
        new_track_peak: None,
    };

    if status == STATUS_PLAYING {
        if let Some(mut pipe) = inner.pipeline.try_lock() {
            if inner.output_switching.load(Ordering::Acquire) {
                stereo.fill(0.0);
                return 0;
            }
            let output_rate = inner.output_rate.load(Ordering::Relaxed).max(1);
            let PlaybackPipeline {
                adapter,
                gapless,
                seek_fallback_ms,
            } = &mut *pipe;
            pull_res = adapter.pull_from_gapless(gapless, stereo, output_rate, crossfade_secs);
            if pull_res.frames_written > 0 || pull_res.promoted {
                // A seek empties the ring, so audio played since then comes from its
                // target. A promotion also starts a fresh source clock.
                *seek_fallback_ms = None;
            }
            inner
                .src_frames_bits
                .store(adapter.src_frames_total.to_bits(), Ordering::Relaxed);
            if pull_res.frames_written < frames && gapless.active_ring_len() == 0 {
                inner.underruns.fetch_add(1, Ordering::Relaxed);
            }
            if pull_res.promoted {
                inner.seek_base_ms.store(0, Ordering::Relaxed);
                inner.sync_epoch.fetch_add(1, Ordering::AcqRel);
                if let Some(act) = gapless.active() {
                    let dur = act.decoded_duration_ms.load(Ordering::Relaxed);
                    inner.decoded_duration_ms.store(dur, Ordering::Relaxed);
                    inner
                        .duration_hint_ms
                        .store(act.duration_hint_ms, Ordering::Relaxed);
                }
            }

            // Check natural EOF once active & standby rings are exhausted.
            if gapless.active_eof()
                && gapless.active_ring_len() == 0
                && (gapless.standby().is_none()
                    || gapless
                        .active()
                        .is_some_and(|tap| tap.failed.load(Ordering::Acquire)))
                && pull_res.frames_written < frames
            {
                let base = inner.seek_base_ms.load(Ordering::Relaxed);
                let eof_pos = base.saturating_add(
                    (adapter.src_frames_total * 1000.0 / output_rate as f64) as u64,
                );
                inner.finalize_at_eof(eof_pos, gapless.active());
            }
        } else {
            stereo.fill(0.0);
        }
    } else {
        stereo.fill(0.0);
    }

    let played = pull_res.frames_written;
    let resume_total = inner.resume_fade_total.load(Ordering::Acquire);
    let resume_pos = inner.resume_fade_pos.load(Ordering::Acquire);
    let resume_fade_active =
        status == STATUS_PLAYING && resume_total > 0 && resume_pos < resume_total;

    let mut pause_fade = None;
    if played == 0 && status == STATUS_PAUSED {
        let total = inner.pause_fade_total.load(Ordering::Acquire);
        let pos = inner.pause_fade_pos.load(Ordering::Acquire);
        if total > 0 && pos < total {
            let last_l = bits_f32(inner.last_sample_bits[0].load(Ordering::Relaxed));
            let last_r = bits_f32(inner.last_sample_bits[1].load(Ordering::Relaxed));
            if (last_l != 0.0 || last_r != 0.0) && last_l.is_finite() && last_r.is_finite() {
                let fade_frames = frames.min((total - pos) as usize);
                pause_fade = Some((total, pos, last_l, last_r, fade_frames));
            } else {
                inner.pause_fade_pos.store(total, Ordering::Release);
            }
        }
    }

    if played > 0 {
        inner.reset_idle_silence_gate();
        if let Some(mut eq_proc) = inner.eq_proc.try_lock() {
            if inner.eq_dirty.load(Ordering::Acquire)
                && let Some(guard) = inner.eq.try_read()
            {
                inner.eq_dirty.store(false, Ordering::Release);
                eq_proc.apply_settings(&guard);
                eq_proc.set_bluetooth_headroom(inner.bluetooth_headroom.load(Ordering::Acquire));
            }
            if inner.lkfs_dirty.swap(false, Ordering::AcqRel)
                || inner.peak_dirty.swap(false, Ordering::AcqRel)
            {
                let raw_lkfs = f32::from_bits(inner.pending_lkfs_bits.load(Ordering::Relaxed));
                let lkfs = if raw_lkfs.is_finite() {
                    Some(raw_lkfs)
                } else {
                    None
                };
                let raw_peak = f32::from_bits(inner.pending_peak_bits.load(Ordering::Relaxed));
                let peak = (raw_peak.is_finite() && raw_peak > 0.0).then_some(raw_peak);
                eq_proc.set_track_loudness_with_peak(lkfs, peak);
            }
            if pull_res.promoted {
                let split = (pull_res.promotion_frame_offset.min(played)) * STEREO;
                if split > 0 {
                    eq_proc.process(&mut stereo[..split]);
                }
                if pull_res.new_track_lkfs.is_some() || pull_res.new_track_peak.is_some() {
                    let lkfs = pull_res.new_track_lkfs.flatten();
                    let peak = pull_res.new_track_peak;
                    eq_proc.set_track_loudness_with_peak(lkfs, peak);
                    inner.telemetry.set_track_lkfs(lkfs);
                    inner
                        .pending_lkfs_bits
                        .store(lkfs.unwrap_or(f32::NAN).to_bits(), Ordering::Relaxed);
                    inner
                        .pending_peak_bits
                        .store(peak.unwrap_or(f32::NAN).to_bits(), Ordering::Relaxed);
                }
                if split < played * STEREO {
                    eq_proc.process(&mut stereo[split..played * STEREO]);
                }
            } else {
                eq_proc.process(&mut stereo[..played * STEREO]);
            }
        }
        if let Some(mut meter) = inner.meter.try_lock() {
            meter.process_stereo_and_publish(&stereo[..played * STEREO], &inner.telemetry);
        }
        let _ = inner.viz_ring.try_push(&stereo[..played * STEREO]);
    } else {
        let cur_status = inner.status.load(Ordering::Acquire);
        let output_rate = inner.output_rate.load(Ordering::Relaxed).max(1);
        let (feed_silence, finish_idle_reset) = if pause_fade.is_some() || resume_fade_active {
            inner.reset_idle_silence_gate();
            (true, false)
        } else {
            let fed = inner.silent_frames_fed.load(Ordering::Relaxed);
            let next_fed = fed.saturating_add(frames as u32);
            inner.silent_frames_fed.store(next_fed, Ordering::Relaxed);
            let should_feed = cur_status == STATUS_PLAYING || fed < output_rate;
            let should_reset = cur_status != STATUS_PLAYING
                && next_fed >= output_rate
                && !inner.idle_telemetry_reset.swap(true, Ordering::Relaxed);
            (should_feed, should_reset)
        };
        if feed_silence {
            if let Some(mut meter) = inner.meter.try_lock() {
                meter.process_stereo_and_publish(&stereo[..frames * STEREO], &inner.telemetry);
            }
            let _ = inner.viz_ring.try_push(&stereo[..frames * STEREO]);
        }
        if finish_idle_reset {
            inner.telemetry.request_reset();
        }
    }

    if status == STATUS_PLAYING && played > 0 {
        let idx = (played - 1) * STEREO;
        inner.last_sample_bits[0].store(f32_bits(stereo[idx]), Ordering::Relaxed);
        inner.last_sample_bits[1].store(f32_bits(stereo[idx + 1]), Ordering::Relaxed);
        return played;
    }

    if let Some((total, pos, last_l, last_r, fade_frames)) = pause_fade {
        for f in 0..fade_frames {
            let t = (total.saturating_sub(pos + f as u32 + 1)) as f32 / total as f32;
            stereo[f * STEREO] = last_l * t;
            stereo[f * STEREO + 1] = last_r * t;
        }
        if fade_frames < frames {
            stereo[fade_frames * STEREO..].fill(0.0);
        }
        let next_pos = pos.saturating_add(fade_frames as u32);
        inner.pause_fade_pos.store(next_pos, Ordering::Release);
        if next_pos >= total {
            inner.last_sample_bits[0].store(f32_bits(0.0), Ordering::Relaxed);
            inner.last_sample_bits[1].store(f32_bits(0.0), Ordering::Relaxed);
        }
        return fade_frames;
    }

    played
}

/// Apply perceptual ~60 dB logarithmic volume curve (smoothly ramped per-sample
/// on interactive volume drags and mute toggles) and per-sample ramped sleep-timer
/// fade-out gain in place. Returns `true` when non-silent audio should be written
/// to the device sink.
fn apply_output_gain_and_sleep_fade(inner: &Inner, stereo: &mut [f32], played: usize) -> bool {
    let frames = stereo.len() / STEREO;
    let volume = bits_f32(inner.volume_bits.load(Ordering::Relaxed));
    let muted = inner.muted.load(Ordering::Relaxed);
    let target_base = if muted {
        0.0
    } else {
        volume_to_linear_gain(volume)
    };
    let target_sleep = bits_f32(inner.sleep_fade_target_bits.load(Ordering::Relaxed));
    let cur_sleep = bits_f32(inner.sleep_fade_current_bits.load(Ordering::Relaxed));

    let active_frames = played.min(frames);
    if active_frames == 0 {
        inner
            .sleep_fade_current_bits
            .store(f32_bits(target_sleep), Ordering::Relaxed);
        return false;
    }

    let mut cur_base = if !inner.gain_has_audio.swap(true, Ordering::AcqRel) {
        target_base
    } else {
        bits_f32(inner.volume_gain_cur_bits.load(Ordering::Relaxed))
    };
    if !cur_base.is_finite() {
        cur_base = target_base;
    }

    if (target_base <= 0.0 && cur_base <= 0.0) || (target_sleep <= 0.0 && cur_sleep <= 0.0) {
        inner
            .volume_gain_cur_bits
            .store(f32_bits(target_base), Ordering::Relaxed);
        inner
            .sleep_fade_current_bits
            .store(f32_bits(target_sleep), Ordering::Relaxed);
        return false;
    }

    if (target_base - cur_base).abs() <= 1e-6 {
        cur_base = target_base;
    }

    let resume_total = inner.resume_fade_total.load(Ordering::Acquire);
    let resume_pos = inner.resume_fade_pos.load(Ordering::Acquire);
    let resume_active = resume_total > 0 && resume_pos < resume_total;

    let base_settled = (target_base - cur_base).abs() <= 1e-6 && !resume_active;
    let sleep_settled = (target_sleep - cur_sleep).abs() <= 1e-6;

    if base_settled && sleep_settled {
        inner
            .volume_gain_cur_bits
            .store(f32_bits(target_base), Ordering::Relaxed);
        let total_gain = target_base * target_sleep;
        if total_gain <= 0.0 {
            return false;
        }
        if (total_gain - 1.0).abs() > 1e-6 {
            for s in &mut stereo[..active_frames * STEREO] {
                *s *= total_gain;
            }
        }
    } else {
        let output_rate = inner.output_rate.load(Ordering::Relaxed).max(8_000) as f64;
        // 3.5 ms one-pole smoothing (~15 ms to settle) removes zipper clicks on rapid volume drags.
        let vol_coef = (1.0 - (-1.0 / (0.0035 * output_rate)).exp()) as f32;
        let sleep_step = if sleep_settled {
            0.0
        } else {
            (target_sleep - cur_sleep) / active_frames as f32
        };

        for f in 0..active_frames {
            if (target_base - cur_base).abs() <= 1e-6 {
                cur_base = target_base;
            } else {
                cur_base += vol_coef * (target_base - cur_base);
            }
            let sleep_g = if sleep_settled {
                target_sleep
            } else {
                (cur_sleep + sleep_step * (f as f32 + 1.0)).clamp(0.0, 1.0)
            };
            let resume_g = if resume_active {
                let step = resume_pos.saturating_add(f as u32 + 1);
                (step as f32 / resume_total as f32).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let g = cur_base * sleep_g * resume_g;
            stereo[f * STEREO] *= g;
            stereo[f * STEREO + 1] *= g;
        }
        if resume_active {
            let next_pos = resume_pos
                .saturating_add(active_frames as u32)
                .min(resume_total);
            inner.resume_fade_pos.store(next_pos, Ordering::Release);
        }
        if (target_base - cur_base).abs() <= 1e-6 {
            cur_base = target_base;
        }
        inner
            .volume_gain_cur_bits
            .store(f32_bits(cur_base), Ordering::Relaxed);
        inner
            .sleep_fade_current_bits
            .store(f32_bits(target_sleep), Ordering::Relaxed);
    }

    if active_frames < frames {
        stereo[active_frames * STEREO..].fill(0.0);
    }
    true
}

/// The realtime cpal callback: render -> perceptual volume & sleep fade -> TPDF dither.
fn audio_callback<S: SampleSink>(inner: &Inner, mut data: S) {
    if inner.output_switching.load(Ordering::Acquire) {
        data.silence_all();
        return;
    }
    let device_channels = (inner.device_channels.load(Ordering::Relaxed) as usize).max(1);
    let total_frames = data.len() / device_channels;
    if total_frames == 0 {
        return;
    }

    thread_local! {
        static CB_STEREO: RefCell<Vec<f32>> = RefCell::new(vec![0.0_f32; MAX_CB_FRAMES * STEREO]);
        static CB_DITHER: std::cell::Cell<u64> = const { std::cell::Cell::new(0x9E37_79B9_7F4A_7C15) };
    }

    data.silence_all();
    CB_STEREO.with(|cell| {
        let mut stereo = cell.borrow_mut();
        let mut frame_offset = 0usize;
        while frame_offset < total_frames {
            let chunk_frames = (total_frames - frame_offset).min(MAX_CB_FRAMES);
            let slice = &mut stereo[..chunk_frames * STEREO];
            let played = render_stereo(inner, slice);
            if apply_output_gain_and_sleep_fade(inner, slice, played) {
                CB_DITHER.with(|seed| {
                    let mut rng = seed.get();
                    match device_channels {
                        1 => {
                            for i in 0..chunk_frames {
                                let mix = (slice[i * 2] + slice[i * 2 + 1]) * 0.5;
                                data.write_sample(frame_offset + i, mix, &mut rng);
                            }
                        }
                        2 => {
                            let dst_base = frame_offset * STEREO;
                            for i in 0..chunk_frames * STEREO {
                                data.write_sample(dst_base + i, slice[i], &mut rng);
                            }
                        }
                        ch => {
                            for i in 0..chunk_frames {
                                let dst = (frame_offset + i) * ch;
                                data.write_sample(dst, slice[i * 2], &mut rng);
                                data.write_sample(dst + 1, slice[i * 2 + 1], &mut rng);
                            }
                        }
                    }
                    seed.set(rng);
                });
            }
            frame_offset += chunk_frames;
        }
    });
}

/// Silent realtime clock used when no output device is available. Gated by
/// `clock_enabled` so switching to a live output device never double-consumes
/// the ring buffer.
fn headless_clock(inner: Arc<Inner>) {
    let mut last = Instant::now();
    let mut buf: Vec<f32> = Vec::with_capacity(MAX_CB_FRAMES * STEREO);
    while !inner.shutdown.load(Ordering::Acquire) {
        if !inner.clock_enabled.load(Ordering::Acquire)
            || inner.status.load(Ordering::Acquire) != STATUS_PLAYING
        {
            if inner.clock_enabled.load(Ordering::Acquire) {
                inner.telemetry.request_reset();
                buf.clear();
                buf.resize(MAX_CB_FRAMES * STEREO, 0.0);
                let _ = inner.viz_ring.try_push(&buf);
            }
            let mut guard = inner.clock_mu.lock();
            while !inner.shutdown.load(Ordering::Acquire)
                && (!inner.clock_enabled.load(Ordering::Acquire)
                    || inner.status.load(Ordering::Acquire) != STATUS_PLAYING)
            {
                let _ = inner
                    .clock_cv
                    .wait_for(&mut guard, Duration::from_millis(500));
            }
            drop(guard);
            if inner.shutdown.load(Ordering::Acquire) {
                break;
            }
            last = Instant::now();
        }
        std::thread::sleep(Duration::from_millis(5));
        if inner.shutdown.load(Ordering::Acquire) {
            break;
        }
        if !inner.clock_enabled.load(Ordering::Acquire)
            || inner.status.load(Ordering::Acquire) != STATUS_PLAYING
        {
            continue;
        }
        let now = Instant::now();
        let elapsed = now.duration_since(last);
        last = now;
        let output_rate = inner.output_rate.load(Ordering::Relaxed).max(1) as f64;
        let frames =
            ((elapsed.as_secs_f64() * output_rate).ceil() as usize).clamp(1, MAX_CB_FRAMES);
        buf.clear();
        buf.resize(frames * STEREO, 0.0);
        let _ = render_stereo(&inner, &mut buf[..]);
    }
}

fn ensure_headless_clock_running(inner: &Arc<Inner>) {
    inner.headless.store(true, Ordering::Release);
    inner.clock_enabled.store(true, Ordering::Release);
    inner.notify_clock();
    if !inner.headless_thread_started.swap(true, Ordering::AcqRel) {
        let clock_inner = Arc::clone(inner);
        let _ = std::thread::Builder::new()
            .name("rytm-audio-clock".into())
            .spawn(move || headless_clock(clock_inner));
    }
}

/// Background decoder: opens the active source, prefills `tap.ring`, and pumps
/// it until generation changes, stream ends, or a fatal error occurs.
fn decoder_thread(
    inner: Arc<Inner>,
    tap: Arc<SourceTap>,
    source: AudioInput,
    output_rate: u32,
    start_ms: u64,
) {
    tap.bind_pump_thread();
    let my_generation = tap.generation;
    let mut decoded = match source.open(output_rate).and_then(|src| src.for_tap(&tap)) {
        Ok(src) => src,
        Err(e) => {
            tracing::warn!(error = %e, "failed to open audio source");
            if inner.generation.load(Ordering::Acquire) == my_generation {
                inner.report_active_tap_error(&tap, e.to_string());
            }
            tap.eof.store(true, Ordering::Release);
            tap.notify_pump();
            return;
        }
    };

    let duration = decoded.duration_ms();
    if duration > 0 {
        tap.decoded_duration_ms.store(duration, Ordering::Relaxed);
    }
    if start_ms > 0 && !inner.settle_seek(&tap, decoded.seek_ms(start_ms)) {
        tap.eof.store(true, Ordering::Release);
        tap.notify_pump();
        return;
    }

    {
        let mut pipe = inner.pipeline.lock();
        if !pipe
            .gapless
            .active()
            .is_some_and(|active| Arc::ptr_eq(active, &tap))
        {
            return;
        }
        if tap.seek_req.lock().is_none() {
            // A reopen starts at the target of a seek still in flight, so landing
            // on `start_ms` confirms that seek.
            pipe.seek_fallback_ms = None;
        }
        let peak = decoded.track_peak();
        tap.set_track_peak(peak);
        if let Some(p) = peak {
            inner
                .pending_peak_bits
                .store(p.to_bits(), Ordering::Relaxed);
            inner.peak_dirty.store(true, Ordering::Release);
        }
        let container_lkfs = decoded.track_lkfs();
        if let Some(lkfs) = container_lkfs {
            tap.set_track_lkfs_if_unset(Some(lkfs));
            let existing = f32::from_bits(inner.pending_lkfs_bits.load(Ordering::Relaxed));
            if !existing.is_finite() {
                inner
                    .pending_lkfs_bits
                    .store(lkfs.to_bits(), Ordering::Relaxed);
                inner.lkfs_dirty.store(true, Ordering::Release);
                inner.telemetry.set_track_lkfs(Some(lkfs));
            }
        }
        if duration > 0 {
            inner.decoded_duration_ms.store(duration, Ordering::Relaxed);
        }
        let desc = decoded.describe();
        *tap.decoder_desc.write() = Some(desc.clone());
        *inner.active_decoder_desc.write() = Some(desc);
        let src_codec = decoded.codec_info().to_string();
        *tap.codec_info.write() = src_codec.clone();
        let mut codec_guard = inner.codec_info.write();
        let existing = codec_guard.trim();
        let has_caller_label = !existing.is_empty()
            && existing != "Idle"
            && existing != "Loading"
            && existing != "Resolving...";
        let keep_caller = has_caller_label
            && (src_codec.starts_with("ffmpeg")
                || existing.contains("kbps")
                || existing.starts_with("Cached"));
        if keep_caller {
            if !existing.contains("kHz") && !existing.contains("Hz") {
                let rate_label = format_decoder_rate_suffix(&src_codec, output_rate);
                *codec_guard = format!("{existing} · {rate_label}");
            }
        } else {
            *codec_guard = src_codec;
        }
    }
    if duration > 0 {
        tap.set_waveform_duration_hint(duration);
    }

    let chunk = (output_rate as usize * STEREO * DECODER_CHUNK_MS / 1_000).max(STEREO * 2);
    let prefill = (output_rate as usize * STEREO * PREFILL_MS / 1_000).max(chunk);
    let mut scratch = vec![0.0_f32; chunk];
    // Whether no audio has come since the last start or seek.
    let mut silent = true;

    loop {
        if tap.is_cancelled() || inner.generation.load(Ordering::Acquire) != my_generation {
            break;
        }
        if inner.waveform_callback.read().is_some()
            && let Some(snap) = tap.poll_waveform_callback_snapshot()
        {
            invoke_waveform_callback(&inner.waveform_callback, snap);
        }
        let seek = tap.seek_req.lock().take();
        if let Some(ms) = seek {
            tap.eof.store(false, Ordering::Release);
            tap.restart_tonal_balance_window();
            if ms > 0 {
                tap.freeze_waveform_prefix();
            }
            silent = true;
            let result = decoded.seek_ms(ms);
            if result.is_ok() && ms == 0 {
                tap.reset_waveform(output_rate, tap.effective_duration_hint_ms());
            }
            if !inner.settle_seek(&tap, result) {
                tap.eof.store(true, Ordering::Release);
                tap.notify_pump();
                break;
            }
        }
        if tap.eof.load(Ordering::Acquire) {
            if tap.is_cancelled() || inner.generation.load(Ordering::Acquire) != my_generation {
                break;
            }
            if tap.seek_req.lock().is_some() {
                continue;
            }
            tap.wait_pump(Duration::from_millis(50));
            continue;
        }
        let status = inner.status.load(Ordering::Acquire);
        if status != STATUS_PLAYING && status != STATUS_LOADING {
            if tap.is_cancelled() || inner.generation.load(Ordering::Acquire) != my_generation {
                break;
            }
            if tap.seek_req.lock().is_some() {
                continue;
            }
            tap.wait_pump(Duration::from_millis(25));
            continue;
        }
        if tap.ring.free() < chunk {
            if tap.is_cancelled() || inner.generation.load(Ordering::Acquire) != my_generation {
                break;
            }
            if tap.seek_req.lock().is_some() {
                continue;
            }
            tap.ring.wait_for_free(chunk, Duration::from_millis(10));
            continue;
        }

        let read = decoded.read(&mut scratch);
        if tap.is_cancelled() || inner.generation.load(Ordering::Acquire) != my_generation {
            break;
        }
        let seek_req = tap.seek_req.lock();
        if seek_req.is_some() {
            continue;
        }
        if let Some(e) = decoded.take_error() {
            drop(seek_req);
            tracing::error!(error = %e, "decoder failed");
            inner.report_active_tap_error(&tap, e.to_string());
            tap.eof.store(true, Ordering::Release);
            tap.notify_pump();
            break;
        }
        if read == 0 && silent {
            drop(seek_req);
            if inner.settle_seek(&tap, Err(AudioError::PastEnd)) {
                continue;
            }
            tap.eof.store(true, Ordering::Release);
            tap.notify_pump();
            break;
        }
        if read == 0 {
            tap.eof.store(true, Ordering::Release);
            tap.ready.store(true, Ordering::Release);
            drop(seek_req);
            if status == STATUS_LOADING {
                inner.finish_loading(&tap);
            }
            tap.notify_pump();
            continue;
        }
        silent = false;
        let pushed = tap.ring.push(&scratch[..read]);
        let aligned = pushed & !1;
        let has_cb = inner.waveform_callback.read().is_some();
        let maybe_snap = if aligned > 0 {
            tap.push_waveform_samples(&scratch[..aligned], has_cb)
        } else {
            None
        };
        if status == STATUS_LOADING && (tap.ring.len() >= prefill || decoded.is_eof()) {
            tap.ready.store(true, Ordering::Release);
            drop(seek_req);
            inner.finish_loading(&tap);
            tap.notify_pump();
        } else {
            drop(seek_req);
        }
        tap.push_tonal_balance(&scratch[..aligned]);
        if let Some(snap) = maybe_snap {
            invoke_waveform_callback(&inner.waveform_callback, snap);
        }
    }
}

fn format_decoder_rate_suffix(codec_str: &str, output_rate: u32) -> String {
    if let Some((left, right)) = codec_str.split_once(" -> ") {
        if let (Some(from_khz), Some(to_khz)) = (extract_khz_label(left), extract_khz_label(right))
        {
            let from_num = from_khz.trim_end_matches("kHz");
            return format!("{from_num}→{to_khz} Rubato");
        }
    }
    let rate_label = extract_khz_label(codec_str).unwrap_or_else(|| format_rate_khz(output_rate));
    if codec_str.contains("(1:1)") {
        format!("{rate_label} (1:1)")
    } else {
        rate_label
    }
}

fn format_rate_khz(rate_hz: u32) -> String {
    if rate_hz % 1000 == 0 {
        format!("{}kHz", rate_hz / 1000)
    } else {
        format!("{:.1}kHz", rate_hz as f64 / 1000.0)
    }
}

fn extract_khz_label(codec_str: &str) -> Option<String> {
    for tok in codec_str.split_whitespace() {
        if let Some(num) = tok.strip_suffix("Hz") {
            if let Ok(hz) = num.parse::<u32>() {
                return Some(format_rate_khz(hz));
            }
        }
    }
    None
}

fn report_shared_stream_error(inner: &Inner, err: cpal::Error) {
    if matches!(
        err.kind(),
        cpal::ErrorKind::RealtimeDenied | cpal::ErrorKind::Xrun
    ) {
        tracing::warn!(error = %err, "output stream is still running");
        return;
    }
    tracing::error!(error = %err, "cpal stream error");
    *inner.stream_error.lock() = Some(format!("output stream: {err}"));
}

fn build_cpal_stream(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    fmt: cpal::SampleFormat,
    inner: Arc<Inner>,
) -> Result<cpal::Stream, AudioError> {
    match fmt {
        cpal::SampleFormat::F32 => {
            let cb_inner = Arc::clone(&inner);
            let err_inner = Arc::clone(&inner);
            device
                .build_output_stream::<f32, _, _>(
                    config,
                    move |data: &mut [f32], _| audio_callback(&cb_inner, data),
                    move |err| report_shared_stream_error(&err_inner, err),
                    None,
                )
                .map_err(|e| AudioError::OutputStream(format!("{e}")))
        }
        cpal::SampleFormat::I16 => {
            let cb_inner = Arc::clone(&inner);
            let err_inner = Arc::clone(&inner);
            device
                .build_output_stream::<i16, _, _>(
                    config,
                    move |data: &mut [i16], _| audio_callback(&cb_inner, data),
                    move |err| report_shared_stream_error(&err_inner, err),
                    None,
                )
                .map_err(|e| AudioError::OutputStream(format!("{e}")))
        }
        cpal::SampleFormat::U16 => {
            let cb_inner = Arc::clone(&inner);
            let err_inner = Arc::clone(&inner);
            device
                .build_output_stream::<u16, _, _>(
                    config,
                    move |data: &mut [u16], _| audio_callback(&cb_inner, data),
                    move |err| report_shared_stream_error(&err_inner, err),
                    None,
                )
                .map_err(|e| AudioError::OutputStream(format!("{e}")))
        }
        cpal::SampleFormat::I24 => {
            let cb_inner = Arc::clone(&inner);
            let err_inner = Arc::clone(&inner);
            device
                .build_output_stream::<cpal::I24, _, _>(
                    config,
                    move |data: &mut [cpal::I24], _| audio_callback(&cb_inner, data),
                    move |err| report_shared_stream_error(&err_inner, err),
                    None,
                )
                .map_err(|e| AudioError::OutputStream(format!("{e}")))
        }
        cpal::SampleFormat::I32 => {
            let cb_inner = Arc::clone(&inner);
            let err_inner = Arc::clone(&inner);
            device
                .build_output_stream::<i32, _, _>(
                    config,
                    move |data: &mut [i32], _| audio_callback(&cb_inner, data),
                    move |err| report_shared_stream_error(&err_inner, err),
                    None,
                )
                .map_err(|e| AudioError::OutputStream(format!("{e}")))
        }
        other => Err(AudioError::OutputStream(format!(
            "unsupported output sample format: {other:?}"
        ))),
    }
}

fn find_cpal_output_device(
    host: &cpal::Host,
    device_id: Option<&str>,
) -> Result<(cpal::Device, String, String), AudioError> {
    if let Some(target_id) = device_id.map(str::trim).filter(|s| !s.is_empty()) {
        if let Ok(devices) = host.output_devices() {
            for dev in devices {
                let id = dev.id().map(|d| d.to_string()).unwrap_or_default();
                let raw_id = id.split_once(':').map_or(id.as_str(), |(_, rest)| rest);
                let name = dev
                    .description()
                    .map(|d| d.name().to_string())
                    .unwrap_or_else(|_| "Audio output".to_string());
                if id == target_id
                    || raw_id.eq_ignore_ascii_case(target_id)
                    || name.eq_ignore_ascii_case(target_id)
                {
                    return Ok((dev, id, name));
                }
            }
        }
        return Err(AudioError::NoOutputDevice(format!(
            "output device not found: {target_id}"
        )));
    }

    let device = host
        .default_output_device()
        .ok_or_else(|| AudioError::NoOutputDevice("no default output device".into()))?;
    // WASAPI's virtual default follows the OS immediately, before we can
    // pause a disconnected headset. Only open the concrete endpoint.
    #[cfg(windows)]
    let device = {
        let id = device
            .id()
            .map_err(|e| AudioError::NoOutputDevice(e.to_string()))?;
        host.device_by_id(&id).ok_or_else(|| {
            AudioError::NoOutputDevice(
                "default audio endpoint disconnected during selection".into(),
            )
        })?
    };
    let id = device.id().map(|d| d.to_string()).unwrap_or_default();
    let name = device
        .description()
        .map(|d| d.name().to_string())
        .unwrap_or_else(|_| "Default Output".to_string());
    Ok((device, id, name))
}

fn commit_output_rate_change(inner: &Inner, new_rate: u32) {
    let old_rate = inner.output_rate.swap(new_rate, Ordering::AcqRel);
    if old_rate != new_rate {
        let eq = inner.eq.read().clone();
        let lkfs = inner.telemetry.snapshot().track_lkfs;
        let peak_raw = f32::from_bits(inner.pending_peak_bits.load(Ordering::Relaxed));
        let peak = (peak_raw.is_finite() && peak_raw > 0.0).then_some(peak_raw);
        let mut new_eq = EqProcessor::new(new_rate);
        new_eq.set_track_loudness_with_peak(lkfs, peak);
        new_eq.apply_settings(&eq);
        new_eq.set_bluetooth_headroom(inner.bluetooth_headroom.load(Ordering::Acquire));
        *inner.eq_proc.lock() = new_eq;
        *inner.meter.lock() = LoudnessMeter::new(new_rate);
        *inner.analyzer.lock() = SpectrumAnalyzer::new(new_rate);
        inner.viz_ring.clear();
        inner.refresh_eq_stages_snapshot();
    }
}

fn format_cpal_shared_label(fmt: cpal::SampleFormat, host_name: &str) -> (u32, String) {
    match fmt {
        cpal::SampleFormat::F32 => (32, format!("32-bit Float ({host_name} Shared)")),
        cpal::SampleFormat::F64 => (64, format!("64-bit Float ({host_name} Shared)")),
        cpal::SampleFormat::I32 => (32, format!("32-bit PCM ({host_name} Shared)")),
        cpal::SampleFormat::I24 => (24, format!("24-bit PCM ({host_name} Shared)")),
        cpal::SampleFormat::I16 => (16, format!("16-bit PCM ({host_name} Shared)")),
        cpal::SampleFormat::U16 => (16, format!("16-bit Unsigned PCM ({host_name} Shared)")),
        other => (
            other.bits_per_sample(),
            format!("{other:?} ({host_name} Shared)"),
        ),
    }
}

fn latency_ms_from_frames(frames: u32, sample_rate: u32) -> u32 {
    if frames == 0 || sample_rate == 0 {
        return 0;
    }
    ((u64::from(frames) * 1000) / u64::from(sample_rate)).min(u64::from(MAX_OUTPUT_LATENCY_MS))
        as u32
}

fn cpal_output_latency_ms(buffer_size: cpal::BufferSize, sample_rate: u32) -> u32 {
    match buffer_size {
        cpal::BufferSize::Fixed(frames) => latency_ms_from_frames(frames, sample_rate),
        cpal::BufferSize::Default => DEFAULT_SHARED_OUTPUT_LATENCY_MS,
    }
}

struct SharedOutput {
    pcm: OutputFormat,
    bit_depth: u32,
    latency_ms: u32,
    id: String,
    name: String,
    format: String,
    backend: String,
    stream: Option<cpal::Stream>,
}

/// Open a cpal shared output stream for `device_id` (or default device if `None`).
fn open_cpal_output_stream(
    device_id: Option<&str>,
    inner: Arc<Inner>,
    rate_override: Option<u32>,
) -> Result<SharedOutput, AudioError> {
    let host = cpal::default_host();
    let host_name = host.id().name();
    let shared_backend = format!("{host_name} Shared");
    let (device, resolved_id, resolved_name) = find_cpal_output_device(&host, device_id)?;
    let supported = device
        .default_output_config()
        .map_err(|e| AudioError::NoOutputDevice(format!("default output config: {e}")))?;
    let mix = bluetooth::Mix::for_device(&resolved_id, &device, &supported);
    let prefer_music = inner.bluetooth_music_mode.load(Ordering::Acquire);
    if mix.try_music_output(prefer_music, device_id.is_some())
        && let Some((id, _)) = bluetooth::stereo_sibling(&host, &resolved_id)
    {
        // Resolve and open by ID. A disconnect or profile change between
        // enumeration and opening must still leave the original route usable.
        if let Ok(mut out) = open_cpal_output_stream(Some(&id), Arc::clone(&inner), None)
            && out.id == id
            && out.pcm.bluetooth
            && out.pcm.sample_rate_hz >= 44_100
            && out.pcm.channels == 2
        {
            out.pcm.stereo_preferred = true;
            return Ok(out);
        }
    }
    let device_rate = mix.shared_rate(rate_override);
    let default_fmt = supported.sample_format();

    let float_cfg = cpal::StreamConfig {
        channels: if mix.voice() { 1 } else { STEREO as u16 },
        sample_rate: device_rate,
        buffer_size: cpal::BufferSize::Default,
    };

    let (stream, rate, channels, bit_depth, latency_ms, fmt_label) = match build_cpal_stream(
        &device,
        float_cfg,
        cpal::SampleFormat::F32,
        Arc::clone(&inner),
    ) {
        Ok(stream) => {
            let (bits, lbl) = format_cpal_shared_label(cpal::SampleFormat::F32, host_name);
            let latency_ms = cpal_output_latency_ms(float_cfg.buffer_size, device_rate);
            (
                stream,
                device_rate,
                float_cfg.channels,
                bits,
                latency_ms,
                lbl,
            )
        }
        Err(first_err) => {
            tracing::warn!(error = %first_err, "f32 stream failed; falling back to device default config");
            let mut fallback: cpal::StreamConfig = supported.into();
            fallback.sample_rate = device_rate;
            let channels = fallback.channels;
            let rate = fallback.sample_rate;
            let latency_ms = cpal_output_latency_ms(fallback.buffer_size, rate);
            let stream = build_cpal_stream(&device, fallback, default_fmt, Arc::clone(&inner))
                .map_err(|e| AudioError::OutputStream(format!("{first_err}; {e}")))?;
            let (bits, lbl) = format_cpal_shared_label(default_fmt, host_name);
            (stream, rate, channels, bits, latency_ms, lbl)
        }
    };

    stream
        .play()
        .map_err(|e| AudioError::OutputStream(format!("stream.play: {e}")))?;
    Ok(SharedOutput {
        pcm: mix.shared_output(rate, channels),
        bit_depth,
        latency_ms,
        id: resolved_id,
        name: resolved_name,
        format: fmt_label,
        backend: shared_backend,
        stream: Some(stream),
    })
}

/// Thread-safe, cloneable audio playback engine.
pub struct AudioEngine {
    inner: Arc<Inner>,
    allow_silent_clock: bool,
}

impl Default for AudioEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for AudioEngine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let status = self.inner.status.load(Ordering::Relaxed);
        f.debug_struct("AudioEngine")
            .field("status", &status)
            .field(
                "output_rate",
                &self.inner.output_rate.load(Ordering::Relaxed),
            )
            .field("headless", &self.inner.headless.load(Ordering::Relaxed))
            .field(
                "wasapi_exclusive",
                &self.inner.wasapi_exclusive_active.load(Ordering::Relaxed),
            )
            .finish()
    }
}

impl Clone for AudioEngine {
    fn clone(&self) -> Self {
        let prev = self.inner.handles.fetch_add(1, Ordering::Relaxed);
        if cfg!(debug_assertions) {
            assert!(prev > 0, "cloned AudioEngine after final handle dropped");
        }
        AudioEngine {
            inner: Arc::clone(&self.inner),
            allow_silent_clock: self.allow_silent_clock,
        }
    }
}

impl AudioEngine {
    /// Create the engine, opening the default output device when available and
    /// falling back to a silent headless clock otherwise.
    pub fn new() -> Self {
        let engine = Self::without_output();
        let mut stream = engine.inner.stream.lock();
        match open_cpal_output_stream(None, Arc::clone(&engine.inner), None) {
            Ok(output) => {
                tracing::info!(rate = output.pcm.sample_rate_hz, channels = output.pcm.channels, device = %output.name, "audio output opened");
                engine.install_shared_output(output, &mut stream);
            }
            Err(e) => {
                tracing::warn!(error = %e, "no audio output device; headless clock fallback");
                engine.install_headless_output();
            }
        }
        drop(stream);
        engine
    }

    /// A desktop player must preserve the playhead when no endpoint is available.
    pub fn for_playback(
        device: Option<String>,
        exclusive: bool,
        bluetooth_music_mode: bool,
    ) -> Self {
        let engine = Self::standby(bluetooth_music_mode);
        if let Err(error) = engine.set_output_device(device, exclusive) {
            tracing::warn!(%error, "could not open playback output");
            engine.install_headless_output();
        }
        engine
    }

    /// Keep the native renderer idle while a browser owns playback.
    pub fn standby(bluetooth_music_mode: bool) -> Self {
        let mut engine = Self::without_output();
        engine.allow_silent_clock = false;
        engine
            .inner
            .bluetooth_music_mode
            .store(bluetooth_music_mode, Ordering::Release);
        engine.install_headless_output();
        engine
    }

    /// Release the endpoint, including any exclusive lock, after stopping playback.
    pub fn release_output(&self) {
        let mut stream = self.inner.stream.lock();
        self.begin_output_switch(&mut stream);
        *self.inner.stream_error.lock() = None;
        self.install_headless_output();
    }

    /// Run the normal decoder and mixer on a silent realtime clock without opening a device.
    pub fn new_headless() -> Self {
        let engine = Self::without_output();
        engine.install_headless_output();
        engine
    }

    fn without_output() -> Self {
        let eq_default = EqSettings::default();
        let initial_proc = EqProcessor::new(DEFAULT_RATE);
        let initial_stages = initial_proc.describe();
        let default_backend = if cfg!(windows) {
            "WASAPI Shared"
        } else {
            "Shared Output"
        };
        let waveform_capture_epoch = Arc::new(AtomicU64::new(0));

        let inner = Arc::new(Inner {
            volume_bits: AtomicU32::new(f32_bits(DEFAULT_VOLUME)),
            volume_gain_cur_bits: AtomicU32::new(f32_bits(volume_to_linear_gain(DEFAULT_VOLUME))),
            gain_has_audio: AtomicBool::new(false),
            muted: AtomicBool::new(false),
            sleep_fade_target_bits: AtomicU32::new(f32_bits(1.0)),
            sleep_fade_current_bits: AtomicU32::new(f32_bits(1.0)),
            last_sample_bits: [AtomicU32::new(f32_bits(0.0)), AtomicU32::new(f32_bits(0.0))],
            pause_fade_pos: AtomicU32::new(0),
            pause_fade_total: AtomicU32::new(0),
            resume_fade_pos: AtomicU32::new(0),
            resume_fade_total: AtomicU32::new(0),
            rate_bits: AtomicU32::new(f32_bits(1.0)),
            crossfade_secs_bits: AtomicU32::new(f32_bits(eq_default.crossfade_secs)),
            pending_lkfs_bits: AtomicU32::new(f32::NAN.to_bits()),
            lkfs_dirty: AtomicBool::new(false),
            pending_peak_bits: AtomicU32::new(f32::NAN.to_bits()),
            peak_dirty: AtomicBool::new(false),
            eq: RwLock::new(eq_default),
            eq_dirty: AtomicBool::new(false),
            eq_stages: RwLock::new(initial_stages),
            status: AtomicU8::new(STATUS_STOPPED),
            generation: AtomicU64::new(0),
            standby_generation: Arc::new(AtomicU64::new(0)),
            seek_base_ms: AtomicU64::new(0),
            src_frames_bits: AtomicU64::new(0.0_f64.to_bits()),
            duration_hint_ms: AtomicU64::new(0),
            decoded_duration_ms: AtomicU64::new(0),
            codec_info: RwLock::new("Idle".to_string()),
            active_media_id: RwLock::new(None),
            active_decoder_desc: RwLock::new(None),
            sync_epoch: AtomicU64::new(1),
            sync_seq: AtomicU64::new(0),
            error: Mutex::new(None),
            stream_error: Mutex::new(None),
            output_rate: AtomicU32::new(DEFAULT_RATE),
            output_latency_ms: AtomicU32::new(0),
            output_switching: AtomicBool::new(true),
            output_bit_depth: AtomicU32::new(32),
            device_channels: AtomicU32::new(STEREO as u32),
            output_format: RwLock::new(None),
            bluetooth_music_mode: AtomicBool::new(true),
            bluetooth_headroom: AtomicBool::new(false),
            headless: AtomicBool::new(false),
            clock_enabled: AtomicBool::new(false),
            headless_thread_started: AtomicBool::new(false),
            clock_mu: Mutex::new(()),
            clock_cv: Condvar::new(),
            silent_frames_fed: AtomicU32::new(0),
            idle_telemetry_reset: AtomicBool::new(false),
            handles: AtomicUsize::new(1),
            shutdown: AtomicBool::new(false),
            underruns: AtomicU64::new(0),
            active_device_id: RwLock::new(None),
            active_device_name: RwLock::new("Default Output".to_string()),
            output_format_label: RwLock::new("32-bit Float (Shared)".to_string()),
            shared_backend_label: RwLock::new(default_backend.to_string()),
            wasapi_exclusive_active: AtomicBool::new(false),
            pipeline: Mutex::new(PlaybackPipeline {
                adapter: RateAdapter::new(),
                gapless: GaplessController::with_capture_epoch_counter(Arc::clone(
                    &waveform_capture_epoch,
                )),
                seek_fallback_ms: None,
            }),
            eq_proc: Mutex::new(initial_proc),
            meter: Mutex::new(LoudnessMeter::new(DEFAULT_RATE)),
            telemetry: Arc::new(MeterTelemetry::new()),
            viz_ring: RingBuffer::new(VIZ_RING_SAMPLES),
            analyzer: Mutex::new(SpectrumAnalyzer::new(DEFAULT_RATE)),
            viz_scratch: Mutex::new(vec![0.0; 4_096]),
            waveform_capture_epoch,
            waveform_callback: Arc::new(RwLock::new(None)),
            active_waveform_track_id: RwLock::new(None),
            advice_taps: Mutex::new(Vec::new()),
            stream: Mutex::new(None),
            exclusive_stream: Mutex::new(None),
        });
        Self {
            inner,
            allow_silent_clock: true,
        }
    }

    /// Start playing `source`. Returns immediately; playback progress and
    /// errors are visible through [`AudioEngine::snapshot_metrics`].
    pub fn play_source(
        &self,
        source: AudioInput,
        duration_hint_ms: u64,
        codec_info: String,
    ) -> Result<(), AudioError> {
        source.validate()?;
        let _output = self.inner.stream.lock();

        let generation_id = self.inner.generation.fetch_add(1, Ordering::AcqRel) + 1;
        let _ = self.inner.standby_generation.fetch_add(1, Ordering::AcqRel);
        let output_rate = self.inner.output_rate.load(Ordering::Relaxed).max(1);
        let crossfade_secs = self.inner.eq.read().crossfade_secs;
        let ring_samples = ring_samples_for_crossfade(crossfade_secs, output_rate).max(4_096);
        let label = if codec_info.trim().is_empty() {
            "Loading".to_string()
        } else {
            codec_info
        };
        let media_id = self.inner.active_media_id.read().clone();
        let waveform_track_id = self
            .inner
            .active_waveform_track_id
            .read()
            .clone()
            .or_else(|| media_id.clone());
        let lkfs = self.inner.telemetry.snapshot().track_lkfs;
        let capture_epoch = self
            .inner
            .waveform_capture_epoch
            .fetch_add(1, Ordering::AcqRel)
            + 1;
        let tap = SourceTap::new_with_input(
            ring_samples,
            duration_hint_ms,
            label.clone(),
            lkfs,
            media_id,
            generation_id,
            true,
            Some(source.clone()),
            output_rate,
            capture_epoch,
        );
        tap.set_waveform_track_id(waveform_track_id);

        {
            let mut pipe = self.inner.pipeline.lock();
            pipe.adapter.reset();
            pipe.gapless.cancel_next();
            pipe.gapless.set_active(Some(Arc::clone(&tap)));
            pipe.seek_fallback_ms = None;
        }
        self.inner.eq_proc.lock().reset_state();
        self.inner.reset_idle_silence_gate();
        self.inner.telemetry.request_reset();
        self.inner.viz_ring.clear();
        self.inner.analyzer.lock().reset();
        self.inner.decoded_duration_ms.store(0, Ordering::Relaxed);
        self.inner
            .duration_hint_ms
            .store(duration_hint_ms, Ordering::Relaxed);
        self.inner.seek_base_ms.store(0, Ordering::Relaxed);
        self.inner
            .src_frames_bits
            .store(0.0_f64.to_bits(), Ordering::Relaxed);
        self.inner.sync_epoch.fetch_add(1, Ordering::AcqRel);
        *self.inner.active_decoder_desc.write() = None;
        *self.inner.codec_info.write() = label;
        *self.inner.error.lock() = None;
        self.inner.status.store(STATUS_LOADING, Ordering::Release);
        tap.notify_pump();

        self.spawn_active_decoder(tap, source, output_rate, 0)
    }

    /// Pre-decode the next track into a bounded standby `SourceTap` (~613 KiB)
    /// for 0-ms gapless splicing or equal-power crossfading.
    pub fn prepare_next(
        &self,
        source: AudioInput,
        duration_hint_ms: u64,
        codec_info: String,
        track_lkfs: Option<f32>,
    ) -> Result<(), AudioError> {
        self.prepare_next_with_id(source, duration_hint_ms, codec_info, track_lkfs, None)
    }

    /// Pre-decode the next track with an optional `media_id` tag for continuity.
    pub fn prepare_next_with_id(
        &self,
        source: AudioInput,
        duration_hint_ms: u64,
        codec_info: String,
        track_lkfs: Option<f32>,
        media_id: Option<String>,
    ) -> Result<(), AudioError> {
        source.validate()?;
        let _output = self.inner.stream.lock();
        let output_rate = self.inner.output_rate.load(Ordering::Relaxed).max(1);
        let crossfade_secs = self.inner.eq.read().crossfade_secs;
        let ring_samples = ring_samples_for_crossfade(crossfade_secs, output_rate).max(4_096);
        let label = if codec_info.trim().is_empty() {
            "Preloading".to_string()
        } else {
            codec_info
        };
        let sb_gen = self.inner.standby_generation.fetch_add(1, Ordering::AcqRel) + 1;
        let mut tap = SourceTap::new_with_input(
            ring_samples,
            duration_hint_ms,
            label,
            track_lkfs,
            media_id.clone(),
            sb_gen,
            false,
            Some(source.clone()),
            output_rate,
            0,
        );
        tap.set_waveform_track_id(media_id);
        let mut pipe = self.inner.pipeline.lock();
        if self.inner.standby_generation.load(Ordering::Acquire) != sb_gen {
            let refreshed = self.inner.standby_generation.fetch_add(1, Ordering::AcqRel) + 1;
            if let Some(inner_tap) = Arc::get_mut(&mut tap) {
                inner_tap.generation = refreshed;
            }
        }
        self.start_standby(&mut pipe, tap, source, output_rate)
    }

    fn spawn_active_decoder(
        &self,
        tap: Arc<SourceTap>,
        source: AudioInput,
        output_rate: u32,
        start_ms: u64,
    ) -> Result<(), AudioError> {
        self.inner.register_advice_tap(&tap);
        let inner = Arc::clone(&self.inner);
        std::thread::Builder::new()
            .name("rytm-audio-decoder".into())
            .spawn(move || decoder_thread(inner, tap, source, output_rate, start_ms))
            .map_err(|e| AudioError::Decode(format!("spawn decoder thread: {e}")))?;
        Ok(())
    }

    fn start_standby(
        &self,
        pipe: &mut PlaybackPipeline,
        tap: Arc<SourceTap>,
        source: AudioInput,
        output_rate: u32,
    ) -> Result<(), AudioError> {
        pipe.gapless.set_standby(Some(Arc::clone(&tap)));
        self.inner.register_advice_tap(&tap);
        let inner = Arc::downgrade(&self.inner);
        let for_seek = inner.clone();
        let decoder_tap = Arc::clone(&tap);
        let result = spawn_standby_predecoder_with_hooks(
            tap,
            output_rate,
            Arc::clone(&self.inner.standby_generation),
            move || source.open(output_rate)?.for_tap(&decoder_tap),
            Some(Arc::new(move |tap, message| {
                if let Some(inner) = inner.upgrade() {
                    inner.report_active_tap_error(tap, message);
                }
            })),
            Some(Arc::new(move |tap, result| {
                for_seek
                    .upgrade()
                    .is_some_and(|inner| inner.settle_seek(tap, result))
            })),
            Some(Arc::clone(&self.inner.waveform_callback)),
        );
        if result.is_err() {
            pipe.gapless.cancel_next();
        }
        result
    }

    /// Cancel any standby pre-decoded track safely.
    pub fn cancel_next(&self) {
        let mut pipe = self.inner.pipeline.lock();
        let _ = self.inner.standby_generation.fetch_add(1, Ordering::AcqRel);
        pipe.gapless.cancel_next();
    }

    /// Return a lightweight snapshot of whether a standby pre-decoded tap is
    /// present, ready, and whether its pre-decoder has failed.
    pub fn standby_health(&self) -> StandbyHealth {
        let pipe = self.inner.pipeline.lock();
        match pipe.gapless.standby() {
            Some(tap) => {
                // Pair with fail_predecoder's Release stores (failed before ready) so a failed tap is never observed as ready without failed.
                let ready = tap.ready.load(Ordering::Acquire);
                let failed = tap.failed.load(Ordering::Acquire);
                StandbyHealth {
                    present: true,
                    ready: ready && !failed,
                    failed,
                }
            }
            None => StandbyHealth::default(),
        }
    }

    /// Drain gapless track promotions recorded on the realtime audio thread and
    /// synchronize engine metadata (`active_media_id`, `codec_info`, `decoder_desc`).
    pub fn drain_promotions(&self) -> Vec<GaplessPromotion> {
        let mut pipe = self.inner.pipeline.lock();
        let promotions = pipe.gapless.drain_promotions();
        if let Some(last) = promotions.last() {
            if let Some(ref id) = last.media_id {
                *self.inner.active_media_id.write() = Some(id.clone());
            }
            let promoted_wf_tid = pipe
                .gapless
                .active()
                .and_then(|t| t.waveform_track_id())
                .or_else(|| last.media_id.clone());
            *self.inner.active_waveform_track_id.write() = promoted_wf_tid;
            if last.duration_ms > 0 {
                self.inner
                    .decoded_duration_ms
                    .store(last.duration_ms, Ordering::Relaxed);
            }
            if last
                .decoder_desc
                .as_ref()
                .is_none_or(|desc| desc.target_rate == self.output_sample_rate())
            {
                *self.inner.codec_info.write() = last.codec_info.clone();
                if let Some(desc) = &last.decoder_desc {
                    *self.inner.active_decoder_desc.write() = Some(desc.clone());
                }
            }
            self.inner.refresh_eq_stages_snapshot();
        }
        promotions
    }

    /// Pause playback (position freezes, 15ms click-free fade-out to silence).
    pub fn pause(&self) {
        let rate = self.inner.output_rate.load(Ordering::Relaxed).max(8_000);
        let fade_frames = (rate * 15 / 1_000).max(1);
        for from in [STATUS_PLAYING, STATUS_LOADING] {
            if self
                .inner
                .status
                .compare_exchange(from, STATUS_PAUSED, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                self.inner.resume_fade_total.store(0, Ordering::Release);
                self.inner.pause_fade_pos.store(0, Ordering::Release);
                self.inner
                    .pause_fade_total
                    .store(fade_frames, Ordering::Release);
                break;
            }
        }
        if let Some(act) = self.inner.pipeline.lock().gapless.active() {
            act.notify_pump();
        }
    }

    /// Resume from a pause with a click-free 15ms gain ramp-in.
    pub fn resume(&self) {
        let rate = self.inner.output_rate.load(Ordering::Relaxed).max(8_000);
        let fade_frames = (rate * 15 / 1_000).max(1);
        if self
            .inner
            .status
            .compare_exchange(
                STATUS_PAUSED,
                STATUS_PLAYING,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
        {
            self.inner.pause_fade_total.store(0, Ordering::Release);
            self.inner.resume_fade_pos.store(0, Ordering::Release);
            self.inner
                .resume_fade_total
                .store(fade_frames, Ordering::Release);
            self.inner.notify_clock();
        }
        if let Some(act) = self.inner.pipeline.lock().gapless.active() {
            act.notify_pump();
        }
    }

    /// Stop playback entirely and drop active + standby sources.
    pub fn stop(&self) {
        let _output = self.inner.stream.lock();
        let _ = self.inner.generation.fetch_add(1, Ordering::AcqRel);
        let _ = self.inner.standby_generation.fetch_add(1, Ordering::AcqRel);
        let active_tap = {
            let mut pipe = self.inner.pipeline.lock();
            let active = pipe.gapless.active().cloned();
            pipe.adapter.reset();
            pipe.gapless.cancel_next();
            pipe.gapless.set_active(None);
            pipe.seek_fallback_ms = None;
            active
        };
        {
            let mut eq = self.inner.eq_proc.lock();
            eq.set_track_loudness_with_peak(None, None);
            eq.reset_state();
        }
        self.inner
            .pending_lkfs_bits
            .store(f32::NAN.to_bits(), Ordering::Relaxed);
        self.inner
            .pending_peak_bits
            .store(f32::NAN.to_bits(), Ordering::Relaxed);
        self.inner.pause_fade_total.store(0, Ordering::Release);
        self.inner.resume_fade_total.store(0, Ordering::Release);
        self.inner.reset_idle_silence_gate();
        self.inner.telemetry.set_track_lkfs(None);
        self.inner.telemetry.request_reset();
        self.inner.viz_ring.clear();
        self.inner.analyzer.lock().reset();
        self.inner.decoded_duration_ms.store(0, Ordering::Relaxed);
        self.inner.duration_hint_ms.store(0, Ordering::Relaxed);
        self.inner.seek_base_ms.store(0, Ordering::Relaxed);
        self.inner
            .src_frames_bits
            .store(0.0_f64.to_bits(), Ordering::Relaxed);
        self.inner.gain_has_audio.store(false, Ordering::Release);
        self.inner.sync_epoch.fetch_add(1, Ordering::AcqRel);
        *self.inner.active_media_id.write() = None;
        *self.inner.active_waveform_track_id.write() = None;
        *self.inner.active_decoder_desc.write() = None;
        *self.inner.codec_info.write() = "Idle".to_string();
        *self.inner.error.lock() = None;
        self.inner.status.store(STATUS_STOPPED, Ordering::Release);
        if let Some(act) = active_tap.as_ref() {
            act.notify_pump();
        }
        self.inner.refresh_eq_stages_snapshot();
    }

    /// Seek into the current source. While `Stopped` this is a no-op.
    pub fn seek_ms(&self, pos_ms: u64) -> MediaSeekResult {
        self.seek_ms_impl(None, pos_ms)
    }

    /// Seek into the current source only if both the pipeline's active tap
    /// (when labeled) and `active_media_id` match `expected_media_id`.
    pub fn seek_ms_for_media(&self, expected_media_id: &str, pos_ms: u64) -> MediaSeekResult {
        self.seek_ms_impl(Some(expected_media_id), pos_ms)
    }

    fn seek_ms_impl(&self, expected_media_id: Option<&str>, pos_ms: u64) -> MediaSeekResult {
        let _output = self.inner.stream.lock();
        {
            let mut pipe = self.inner.pipeline.lock();
            // Under the pipeline lock, where a failing decoder stops playback.
            if self.inner.status.load(Ordering::Acquire) == STATUS_STOPPED {
                return MediaSeekResult::Stopped;
            }
            if let Some(expected) = expected_media_id {
                let tap_media_id = pipe
                    .gapless
                    .active()
                    .and_then(|tap| tap.media_id.as_deref());
                let engine_media_id = self.inner.active_media_id.read();
                if tap_media_id.is_some_and(|id| id != expected)
                    || engine_media_id.as_deref() != Some(expected)
                {
                    return MediaSeekResult::MediaMismatch;
                }
            }
            let _ = self.inner.standby_generation.fetch_add(1, Ordering::AcqRel);
            if pipe.seek_fallback_ms.is_none() {
                pipe.seek_fallback_ms = Some(self.inner.current_position_ms());
            }
            pipe.adapter.reset();
            let tap = pipe.gapless.active().cloned();
            let mut seek_req = tap.as_ref().map(|act| act.seek_req.lock());
            pipe.gapless.on_seek();
            if let Some(req) = seek_req.as_deref_mut() {
                *req = Some(pos_ms);
            }
            drop(seek_req);
            if let Some(act) = tap.as_ref() {
                if pos_ms == 0 {
                    let hint = act.effective_duration_hint_ms();
                    let rate = self.inner.output_rate.load(Ordering::Relaxed).max(8_000);
                    act.reset_waveform(rate, hint);
                } else {
                    act.freeze_waveform_prefix();
                }
                act.notify_pump();
            }
            self.inner.seek_base_ms.store(pos_ms, Ordering::Relaxed);
            self.inner
                .src_frames_bits
                .store(0.0_f64.to_bits(), Ordering::Relaxed);
        }
        self.inner.eq_proc.lock().reset_state();
        self.inner.reset_idle_silence_gate();
        self.inner.telemetry.request_reset();
        self.inner.viz_ring.clear();
        self.inner.analyzer.lock().reset();
        self.inner.sync_epoch.fetch_add(1, Ordering::AcqRel);
        MediaSeekResult::Applied
    }

    /// Set output volume, clamped to `0.0..=1.0`.
    pub fn set_volume(&self, vol: f32) {
        self.inner
            .volume_bits
            .store(f32_bits(vol.clamp(0.0, 1.0)), Ordering::Relaxed);
    }

    /// Mute or unmute the output.
    pub fn set_muted(&self, muted: bool) {
        self.inner.muted.store(muted, Ordering::Relaxed);
    }

    /// Set the Sleep Timer fade multiplier (`0.0..=1.0`), smoothly ramped per
    /// sample on the realtime render thread to avoid zipper noise.
    pub fn set_sleep_fade_gain(&self, gain: f32) {
        let clamped = if gain.is_finite() {
            gain.clamp(0.0, 1.0)
        } else {
            1.0
        };
        self.inner
            .sleep_fade_target_bits
            .store(f32_bits(clamped), Ordering::Relaxed);
    }

    /// Current target Sleep Timer fade multiplier (`0.0..=1.0`).
    pub fn sleep_fade_gain(&self) -> f32 {
        bits_f32(self.inner.sleep_fade_target_bits.load(Ordering::Relaxed))
    }

    /// Set the playback rate (`0.25..=4.0`); affects both audio tempo and the
    /// reported position advance.
    pub fn set_playback_rate(&self, rate: f32) {
        self.inner
            .rate_bits
            .store(f32_bits(rate.clamp(0.25, 4.0)), Ordering::Relaxed);
        self.inner.pipeline.lock().adapter.set_rate(rate);
    }

    /// Replace the EQ settings; applied cleanly on the next output buffer.
    pub fn set_eq(&self, eq: EqSettings) {
        self.inner
            .crossfade_secs_bits
            .store(f32_bits(eq.crossfade_secs), Ordering::Relaxed);
        *self.inner.eq.write() = eq;
        self.inner.eq_dirty.store(true, Ordering::Release);
        self.inner.refresh_eq_stages_snapshot();
    }

    /// Supply static track loudness in LKFS for the current stream (or `None`).
    pub fn set_track_loudness_lkfs(&self, lkfs: Option<f32>) {
        self.set_track_loudness_with_peak(lkfs, None);
    }

    /// Supply static track loudness (LKFS) and ReplayGain peak amplitude for the current stream.
    pub fn set_track_loudness_with_peak(&self, lkfs: Option<f32>, peak: Option<f32>) {
        let cleaned = lkfs.filter(|v| v.is_finite());
        let cleaned_peak = peak.filter(|p| p.is_finite() && *p > 0.0);
        self.inner
            .pending_lkfs_bits
            .store(cleaned.unwrap_or(f32::NAN).to_bits(), Ordering::Relaxed);
        self.inner.pending_peak_bits.store(
            cleaned_peak.unwrap_or(f32::NAN).to_bits(),
            Ordering::Relaxed,
        );
        self.inner.lkfs_dirty.store(true, Ordering::Release);
        self.inner.peak_dirty.store(true, Ordering::Release);
        self.inner.telemetry.set_track_lkfs(cleaned);
        self.inner.refresh_eq_stages_snapshot();
    }

    /// Current EQ settings.
    pub fn eq(&self) -> EqSettings {
        self.inner.eq.read().clone()
    }

    /// Set the active `media_id` carried by this engine (for zero-gap Music <-> Cinema continuity).
    pub fn set_active_media_id(&self, media_id: Option<String>) {
        let mut guard = self.inner.active_media_id.write();
        if *guard != media_id {
            *guard = media_id;
            self.inner.sync_epoch.fetch_add(1, Ordering::AcqRel);
        }
    }

    /// True if the engine is currently carrying `media_id` in Loading/Playing/Paused state.
    pub fn is_carrying(&self, media_id: &str) -> bool {
        let status = self.inner.status.load(Ordering::Acquire);
        if status == STATUS_STOPPED {
            return false;
        }
        self.inner
            .active_media_id
            .read()
            .as_deref()
            .is_some_and(|id| id == media_id)
    }

    /// Current clock synchronization frame for Zero-Gap Synced Cinema.
    pub fn sync_clock(&self) -> VideoSyncFrame {
        let status = self.inner.status.load(Ordering::Acquire);
        let media_id = self
            .inner
            .active_media_id
            .read()
            .clone()
            .unwrap_or_default();
        VideoSyncFrame {
            media_id,
            sync_epoch: self.inner.sync_epoch.load(Ordering::Acquire),
            seq: self.inner.sync_seq.fetch_add(1, Ordering::AcqRel) + 1,
            media_pts_ms: self.inner.compensated_position_ms(),
            rate: bits_f32(self.inner.rate_bits.load(Ordering::Relaxed)),
            running: status == STATUS_PLAYING,
        }
    }

    /// Lock-free post-DSP / pre-volume BS.1770-4 loudness & True-Peak snapshot.
    pub fn loudness(&self) -> LoudnessMeterSnapshot {
        self.inner.telemetry.snapshot()
    }

    /// Explicit tap point label for the loudness meter.
    pub fn loudness_tap_label(&self) -> &'static str {
        METER_TAP_LABEL
    }

    /// Full audiophile signal path telemetry for the inspector HUD.
    pub fn signal_path(&self) -> SignalPath {
        let output_rate = self.inner.output_rate.load(Ordering::Relaxed);
        let output_bits = self.inner.output_bit_depth.load(Ordering::Relaxed);
        let dev_name = self.inner.active_device_name.read().clone();
        let fmt_label = self.inner.output_format_label.read().clone();
        let shared_backend = self.inner.shared_backend_label.read().clone();
        let exclusive = self.inner.wasapi_exclusive_active.load(Ordering::Relaxed);
        let headless = self.inner.headless.load(Ordering::Relaxed);
        let desc_opt = self.inner.active_decoder_desc.read().clone();
        let dsp_stages = self.inner.eq_stages.read().clone();
        let eq_snapshot = self.inner.eq.read().clone();
        let mut output = *self.inner.output_format.read();
        if let Some(format) = &mut output {
            format.bluetooth_headroom = self.inner.bluetooth_headroom.load(Ordering::Acquire)
                && eq_snapshot.enabled
                && !eq_snapshot.pure_direct
                && eq_snapshot.true_peak_limiter;
        }
        let bluetooth = output.is_some_and(|f| f.bluetooth);

        let mut stages = Vec::new();
        let (source_summary, is_lossless_src, is_1to1) = if let Some(desc) = desc_opt {
            let src_sum = format!(
                "{} · {} Hz ({:.1} kHz) · {}ch · {}",
                desc.codec,
                desc.source_rate,
                f64::from(desc.source_rate) / 1000.0,
                desc.source_channels,
                desc.bit_note
            );
            let lossless_src = desc.bit_note.contains("Lossless") || desc.bit_note.contains("PCM");
            stages.push(SignalStage {
                name: format!("Source ({})", desc.codec),
                detail: src_sum.clone(),
                quality_tier: if lossless_src {
                    "lossless".into()
                } else {
                    "source".into()
                },
            });
            let decoder_name = match desc.codec.as_str() {
                "opus" => "rusty-opus SIMD",
                "ffmpeg" => "FFmpeg",
                _ => "Symphonia",
            };
            stages.push(SignalStage {
                name: format!("Decoder ({decoder_name})"),
                detail: format!(
                    "{decoder_name} · {} -> 32-bit float PCM · {} Hz · {}ch",
                    desc.bit_note, desc.source_rate, desc.source_channels
                ),
                quality_tier: if lossless_src {
                    "lossless".into()
                } else {
                    "high".into()
                },
            });
            let passthrough = desc.resampler_mode == ResamplerKind::PassThrough1To1;
            let (resampler_name, resampler_detail) = match desc.resampler_mode {
                ResamplerKind::PassThrough1To1 => (
                    "Resampler (Bypass 1:1)".to_string(),
                    format!(
                        "Bypass · {} Hz -> {output_rate} Hz (1:1 bit-transparent)",
                        desc.source_rate
                    ),
                ),
                ResamplerKind::RubatoSinc64 => (
                    "Resampler (Rubato Sinc64)".to_string(),
                    format!(
                        "Sinc · {} Hz -> {output_rate} Hz (64-bit Windowed-Sinc)",
                        desc.source_rate
                    ),
                ),
                ResamplerKind::RubatoFft64 => (
                    "Resampler (Rubato FFT64)".to_string(),
                    format!(
                        "FFT64 · {} Hz -> {output_rate} Hz (64-bit FFT)",
                        desc.source_rate
                    ),
                ),
            };
            stages.push(SignalStage {
                name: resampler_name,
                detail: resampler_detail,
                quality_tier: if passthrough {
                    "lossless".into()
                } else {
                    "enhanced".into()
                },
            });
            (src_sum, lossless_src, passthrough)
        } else {
            let codec = self.inner.codec_info.read().clone();
            stages.push(SignalStage {
                name: "Source".into(),
                detail: codec.clone(),
                quality_tier: "source".into(),
            });
            stages.push(SignalStage {
                name: "Resampler (Standby Bypass)".into(),
                detail: format!("Bypass · {output_rate} Hz target (1:1 when matched)"),
                quality_tier: "lossless".into(),
            });
            (codec, false, true)
        };

        let is_pure_direct = dsp_stages
            .first()
            .is_some_and(|s| s.name == "Pure Direct Bypass");
        stages.extend(dsp_stages);

        let playback_rate = bits_f32(self.inner.rate_bits.load(Ordering::Relaxed));
        if (playback_rate - 1.0).abs() > 1e-6 {
            stages.push(SignalStage {
                name: "Time-Stretch (WSOLA)".into(),
                detail: format!("{playback_rate:.2}x · Pitch-Preserved Joint-Stereo WSOLA"),
                quality_tier: "enhanced".into(),
            });
        }

        let (mode_label, output_stage_name) = if headless {
            (
                "Headless Clock".to_string(),
                "Output (Headless Clock)".to_string(),
            )
        } else if exclusive {
            (
                "WASAPI Exclusive".to_string(),
                "WASAPI Exclusive".to_string(),
            )
        } else if shared_backend.to_ascii_lowercase().contains("wasapi") {
            (shared_backend.clone(), shared_backend)
        } else {
            (shared_backend.clone(), format!("Output ({shared_backend})"))
        };
        let pure_direct_state = if eq_snapshot.pure_direct {
            "On"
        } else if !eq_snapshot.enabled {
            "Bypass"
        } else {
            "Off"
        };
        let route = if bluetooth { " · Bluetooth PCM" } else { "" };
        let output_summary = format!(
            "{mode_label}{route} · {dev_name} · {output_rate} Hz ({:.1} kHz) · {output_bits}-bit · {fmt_label} · Pure Direct: {pure_direct_state}",
            f64::from(output_rate) / 1000.0
        );
        stages.push(SignalStage {
            name: output_stage_name,
            detail: output_summary.clone(),
            quality_tier: if exclusive && !bluetooth {
                "lossless".into()
            } else {
                "high".into()
            },
        });

        let overall_tier =
            if is_lossless_src && is_1to1 && is_pure_direct && exclusive && !bluetooth {
                "lossless"
            } else if !is_pure_direct {
                "enhanced"
            } else if exclusive || is_1to1 {
                "high"
            } else {
                "source"
            };

        SignalPath {
            overall_tier: overall_tier.to_string(),
            source_summary,
            output_summary,
            output,
            stages,
        }
    }

    /// Enumerate available output audio devices (using `cpal 0.18` `description()?.name()`
    /// and `id()`, plus Windows WASAPI Exclusive probing).
    pub fn list_output_devices(&self) -> Vec<AudioDeviceInfo> {
        let host = cpal::default_host();
        let default_id = host
            .default_output_device()
            .and_then(|d| d.id().ok())
            .map(|id| id.to_string());

        let mut out = Vec::new();
        if let Ok(devices) = host.output_devices() {
            for dev in devices {
                let Ok(device_id) = dev.id() else { continue };
                let id = device_id.to_string();
                let name = dev
                    .description()
                    .map(|d| d.name().to_string())
                    .unwrap_or_else(|_| "Audio output".to_string());
                let is_default = default_id.as_deref() == Some(id.as_str());

                let mut rates = Vec::new();
                if let Ok(cfgs) = dev.supported_output_configs() {
                    for cfg in cfgs {
                        for cand in [44_100_u32, 48_000, 88_200, 96_000, 192_000] {
                            if cand >= cfg.min_sample_rate()
                                && cand <= cfg.max_sample_rate()
                                && !rates.contains(&cand)
                            {
                                rates.push(cand);
                            }
                        }
                    }
                }
                let mix = dev.default_output_config().ok();
                let mix_rate_hz = mix.as_ref().map_or(0, |fmt| fmt.sample_rate());
                let mix_channels = mix.as_ref().map_or(0, |fmt| fmt.channels());
                if mix_rate_hz != 0 && !rates.contains(&mix_rate_hz) {
                    rates.push(mix_rate_hz);
                }
                let bluetooth = bluetooth::is_bluetooth(&dev, &id);

                let (supports_exclusive, excl_rates) =
                    wasapi_excl::probe_exclusive_support(Some(&id));
                for r in excl_rates {
                    if !rates.contains(&r) {
                        rates.push(r);
                    }
                }
                rates.sort_unstable();

                out.push(AudioDeviceInfo {
                    id,
                    name,
                    is_default,
                    supported_rates: rates,
                    supports_exclusive,
                    device_kind: String::new(),
                    interface_kind: if bluetooth {
                        "bluetooth".into()
                    } else {
                        String::new()
                    },
                    mix_rate_hz,
                    mix_channels,
                });
            }
        }
        let default = out
            .iter()
            .find(|d| d.is_default)
            .cloned()
            .unwrap_or_default();
        out.insert(
            0,
            AudioDeviceInfo {
                id: "default".into(),
                name: "System Default".into(),
                is_default: true,
                device_kind: "system".into(),
                interface_kind: if cfg!(windows) { "wasapi" } else { "system" }.into(),
                ..default
            },
        );
        out
    }

    /// Update the limiter in place. A changed default endpoint preference
    /// only needs a re-open when switching to or from a separate music route.
    pub fn set_bluetooth_music_mode(&self, enabled: bool) -> bool {
        let _switch = self.inner.stream.lock();
        if self
            .inner
            .bluetooth_music_mode
            .swap(enabled, Ordering::AcqRel)
            == enabled
        {
            return false;
        }
        let format = *self.inner.output_format.read();
        self.inner.publish_output_format(format);
        format
            .is_some_and(|f| !f.exclusive && (f.voice && enabled || f.stereo_preferred && !enabled))
    }

    /// Take and clear the latest asynchronous output stream error, if any.
    pub fn take_stream_error(&self) -> Option<String> {
        self.inner.stream_error.lock().take()
    }

    /// Whether the active tap already has PCM available for output.
    pub fn has_buffered_frames(&self) -> bool {
        self.inner.pipeline.lock().gapless.active_ring_len() >= STEREO
    }

    /// Recover a failed output stream using a shared device.
    pub fn recover_output_stream(&self) -> Result<(), AudioError> {
        self.recover_output_route().map(drop)
    }

    /// Returns true if recovery left the previous Bluetooth accessory.
    pub fn recover_output_route(&self) -> Result<bool, AudioError> {
        let mut stream_guard = self.inner.stream.lock();
        // Recover an automatically selected stereo endpoint via the default
        // policy, so it remains switchable when music mode is turned off.
        let via_default = self
            .inner
            .output_format
            .read()
            .is_some_and(|f| f.stereo_preferred);
        let preferred_id = if via_default {
            None
        } else {
            self.inner.active_device_id.read().clone()
        };
        let was_exclusive = self.begin_output_switch(&mut stream_guard);
        *self.inner.stream_error.lock() = None;
        let target = preferred_id.as_deref();
        let rate_override = (!was_exclusive
            && self.inner.status.load(Ordering::Acquire) != STATUS_STOPPED)
            .then(|| self.output_sample_rate());
        let open = self
            .open_shared_output(target, rate_override)
            .or_else(|error| {
                if rate_override.is_some() {
                    self.open_shared_output(target, None)
                } else {
                    Err(error)
                }
            });
        match open {
            Ok((output, _)) => {
                tracing::info!(rate = output.pcm.sample_rate_hz, device = %output.name, "shared audio output recovered");
                let changed = self.pause_on_wireless_handoff(Some(&output.id));
                self.install_shared_output(output, &mut stream_guard);
                Ok(changed)
            }
            Err(error) => {
                self.pause_on_wireless_handoff(None);
                self.install_headless_output();
                Err(error)
            }
        }
    }

    /// Re-evaluate after OS notifications without probing exclusive support
    /// or interrupting audio when an unrelated endpoint changed.
    pub fn output_refresh(
        &self,
        pin: Option<&str>,
        default_changed: bool,
        failed: bool,
    ) -> OutputRefresh {
        let host = cpal::default_host();
        let (current, _, exclusive) = self.active_output_info();
        let active = *self.inner.output_format.read();
        let target =
            bluetooth::resolve_preference(pin, |id| find_cpal_output_device(&host, id).ok());
        let mut changed_mix = false;
        let wanted = target.map(|((device, id, _), pinned)| {
            if !exclusive && let Ok(config) = device.default_output_config() {
                let mix = bluetooth::Mix::for_device(&id, &device, &config);
                let prefer = self.inner.bluetooth_music_mode.load(Ordering::Acquire);
                if mix.try_music_output(prefer, pinned)
                    && let Some((stereo, stereo_mix)) = bluetooth::stereo_sibling(&host, &id)
                {
                    changed_mix = active.is_some_and(|f| stereo_mix.changed(f));
                    return stereo;
                }
                changed_mix = active.is_some_and(|f| mix.changed(f));
            }
            id
        });

        let lost_headphones = active.is_some_and(|f| f.bluetooth)
            && current != wanted
            && current.as_deref().is_some_and(|id| {
                find_cpal_output_device(&host, Some(id)).is_err()
                    && !wanted
                        .as_deref()
                        .is_some_and(|next| crate::endpoint::same_physical_device(id, next))
            });
        let reopen = failed || changed_mix || (exclusive && pin.is_none() && default_changed);
        // Exclusive mode follows the Windows multimedia role. Its ID can
        // legitimately differ from the shared-mode console default.
        if exclusive && pin.is_none() && !reopen && !lost_headphones && wanted.is_some() {
            return OutputRefresh::Keep;
        }
        bluetooth::refresh_plan(
            current.as_deref(),
            wanted.as_deref(),
            reopen,
            lost_headphones,
        )
    }

    /// Active output endpoint `(device_id, device_name, wasapi_exclusive_active)`.
    pub fn active_output_info(&self) -> (Option<String>, String, bool) {
        (
            self.inner.active_device_id.read().clone(),
            self.inner.active_device_name.read().clone(),
            self.inner.wasapi_exclusive_active.load(Ordering::Relaxed),
        )
    }

    /// Switch the active output device and WASAPI Exclusive mode live without
    /// crashing. Falls back safely to WASAPI Shared Mode (or default device /
    /// headless clock) if exclusive mode is busy, unsupported, or unplugged.
    pub fn set_output_device(
        &self,
        device_id: Option<String>,
        exclusive: bool,
    ) -> Result<(String, bool), AudioError> {
        self.switch_output_device(device_id, exclusive, true)
            .map(|(name, exclusive, _)| (name, exclusive))
    }

    /// An OS-initiated switch can resolve to a different output between
    /// enumeration and open. Check the device while rendering is still gated.
    pub fn refresh_output_device(
        &self,
        device_id: Option<String>,
        exclusive: bool,
    ) -> Result<bool, AudioError> {
        self.apply_output_preference(device_id, exclusive, false)
    }

    /// A user's explicit endpoint selection may continue playback. A settings
    /// edit or fallback to an unexpected endpoint must not grant that consent.
    pub fn apply_output_preference(
        &self,
        device_id: Option<String>,
        exclusive: bool,
        selected_by_user: bool,
    ) -> Result<bool, AudioError> {
        self.switch_output_device(device_id, exclusive, selected_by_user)
            .map(|(_, _, paused)| paused)
    }

    fn pause_on_wireless_handoff(&self, opened: Option<&str>) -> bool {
        if !self.inner.output_format.read().is_some_and(|f| f.bluetooth) {
            return false;
        }
        let previous = self.inner.active_device_id.read().clone();
        if let (Some(old), Some(new)) = (previous.as_deref(), opened)
            && !old.is_empty()
            && (old == new || crate::endpoint::same_physical_device(old, new))
        {
            return false;
        }
        let running = matches!(
            self.inner.status.load(Ordering::Acquire),
            STATUS_PLAYING | STATUS_LOADING
        );
        self.pause();
        // A normal pause intentionally emits the last sample for another 15 ms.
        self.inner.pause_fade_total.store(0, Ordering::Release);
        running
    }

    fn switch_output_device(
        &self,
        device_id: Option<String>,
        exclusive: bool,
        selected_by_user: bool,
    ) -> Result<(String, bool, bool), AudioError> {
        let mut stream_guard = self.inner.stream.lock();
        self.begin_output_switch(&mut stream_guard);
        let old_rate = self.output_sample_rate();

        let target_id = device_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("default"));

        if exclusive {
            let cb_inner = Arc::clone(&self.inner);
            let err_inner = Arc::clone(&self.inner);
            let render_cb: wasapi_excl::ExclusiveRenderCallback = Box::new(move |stereo| {
                let even_len = stereo.len() & !1;
                for chunk in stereo[..even_len].chunks_mut(MAX_CB_FRAMES * STEREO) {
                    let played = render_stereo(&cb_inner, chunk);
                    if !apply_output_gain_and_sleep_fade(&cb_inner, chunk, played) {
                        chunk.fill(0.0);
                    }
                }
                if even_len < stereo.len() {
                    stereo[even_len..].fill(0.0);
                }
            });
            let error_cb: wasapi_excl::ExclusiveErrorCallback = Box::new(move |msg| {
                tracing::warn!(error = %msg, "WASAPI Exclusive stream error");
                *err_inner.stream_error.lock() = Some(msg);
            });

            match wasapi_excl::open_exclusive_stream(target_id, old_rate, render_cb, error_cb) {
                Ok((new_rate, channels, fmt, handle)) => {
                    self.inner
                        .device_channels
                        .store(channels as u32, Ordering::Relaxed);
                    self.inner
                        .output_bit_depth
                        .store(u32::from(fmt.bit_depth()), Ordering::Relaxed);
                    self.change_output_rate(new_rate);
                    let latency_ms = latency_ms_from_frames(handle.buffer_frames(), new_rate);
                    self.inner
                        .output_latency_ms
                        .store(latency_ms, Ordering::Relaxed);

                    let opened_id = handle.device_id.as_deref().or(target_id);
                    let (resolved_id, resolved_name, bluetooth) =
                        match find_cpal_output_device(&cpal::default_host(), opened_id) {
                            Ok((device, id, name)) => {
                                let bluetooth = bluetooth::is_bluetooth(&device, &id);
                                (Some(id), name, bluetooth)
                            }
                            Err(_) => (
                                opened_id.map(str::to_owned),
                                "WASAPI Exclusive".to_string(),
                                opened_id.is_some_and(crate::endpoint::is_bluetooth),
                            ),
                        };
                    let paused =
                        !selected_by_user && self.pause_on_wireless_handoff(resolved_id.as_deref());
                    self.inner.publish_output_format(Some(OutputFormat {
                        sample_rate_hz: new_rate,
                        channels,
                        bluetooth,
                        voice: bluetooth && channels == 1 && (8_000..=24_000).contains(&new_rate),
                        exclusive: true,
                        ..OutputFormat::default()
                    }));

                    *self.inner.active_device_id.write() = resolved_id;
                    *self.inner.active_device_name.write() = resolved_name.clone();
                    *self.inner.output_format_label.write() = fmt.label().to_string();
                    self.inner
                        .wasapi_exclusive_active
                        .store(true, Ordering::Release);
                    self.inner.headless.store(false, Ordering::Release);
                    *self.inner.exclusive_stream.lock() = Some(handle);
                    *self.inner.stream_error.lock() = None;
                    self.inner.output_switching.store(false, Ordering::Release);
                    return Ok((resolved_name, true, paused));
                }
                Err(e) => {
                    tracing::warn!(
                        error = %e,
                        device = ?target_id,
                        "WASAPI Exclusive failed; falling back automatically to Shared Mode"
                    );
                }
            }
        }

        match self.open_shared_output(target_id, None) {
            Ok((output, fallback)) => {
                let paused = (fallback || !selected_by_user)
                    && self.pause_on_wireless_handoff(Some(&output.id));
                Ok((
                    self.install_shared_output(output, &mut stream_guard),
                    false,
                    paused,
                ))
            }
            Err(e) => {
                let paused = self.pause_on_wireless_handoff(None);
                tracing::warn!(error = %e, "no live audio device available");
                self.install_headless_output();
                Ok(("Headless Clock".to_string(), false, paused))
            }
        }
    }

    fn begin_output_switch(&self, stream: &mut Option<cpal::Stream>) -> bool {
        self.inner.output_switching.store(true, Ordering::Release);
        self.inner.pause_fade_total.store(0, Ordering::Release);
        self.inner.clock_enabled.store(false, Ordering::Release);
        self.inner.output_latency_ms.store(0, Ordering::Relaxed);
        *stream = None;
        *self.inner.exclusive_stream.lock() = None;
        self.inner
            .wasapi_exclusive_active
            .swap(false, Ordering::AcqRel)
    }

    fn open_shared_output(
        &self,
        target: Option<&str>,
        rate_override: Option<u32>,
    ) -> Result<(SharedOutput, bool), AudioError> {
        open_cpal_output_stream(target, Arc::clone(&self.inner), rate_override)
            .map(|output| (output, false)).or_else(|error| {
            if target.is_some() {
                tracing::warn!(%error, "requested shared output unavailable; trying default device");
                open_cpal_output_stream(None, Arc::clone(&self.inner), None).map(|output| (output, true))
            } else {
                Err(error)
            }
        })
    }

    fn install_shared_output(
        &self,
        output: SharedOutput,
        stream: &mut Option<cpal::Stream>,
    ) -> String {
        self.change_output_rate(output.pcm.sample_rate_hz);
        self.inner.publish_output_format(Some(output.pcm));
        self.inner
            .device_channels
            .store(u32::from(output.pcm.channels), Ordering::Relaxed);
        self.inner
            .output_bit_depth
            .store(output.bit_depth, Ordering::Relaxed);
        self.inner
            .output_latency_ms
            .store(output.latency_ms, Ordering::Relaxed);
        *self.inner.active_device_id.write() = Some(output.id);
        *self.inner.active_device_name.write() = output.name.clone();
        *self.inner.output_format_label.write() = output.format;
        *self.inner.shared_backend_label.write() = output.backend;
        self.inner.headless.store(false, Ordering::Release);
        *self.inner.stream_error.lock() = None;
        *stream = output.stream;
        self.inner.output_switching.store(false, Ordering::Release);
        output.name
    }

    fn install_headless_output(&self) {
        self.inner.publish_output_format(None);
        self.inner.output_bit_depth.store(32, Ordering::Relaxed);
        self.inner.output_latency_ms.store(0, Ordering::Relaxed);
        *self.inner.active_device_id.write() = None;
        *self.inner.active_device_name.write() = "Headless Clock".to_string();
        *self.inner.output_format_label.write() = "Headless PCM Clock".to_string();
        if self.allow_silent_clock {
            ensure_headless_clock_running(&self.inner);
        } else {
            self.inner.headless.store(true, Ordering::Release);
        }
        self.inner.output_switching.store(false, Ordering::Release);
    }

    fn change_output_rate(&self, new_rate: u32) {
        if new_rate == self.output_sample_rate() {
            return;
        }

        let inner = &self.inner;
        let mut pipe = inner.pipeline.lock();
        let position = inner.current_position_ms();
        let active = pipe.gapless.active().cloned();
        let standby = pipe.gapless.standby().cloned();
        let generation = inner.generation.fetch_add(1, Ordering::AcqRel) + 1;
        let standby_generation = inner.standby_generation.fetch_add(1, Ordering::AcqRel) + 1;

        pipe.gapless.cancel_next();
        pipe.gapless.set_active(None);
        pipe.adapter.reset();
        inner.seek_base_ms.store(position, Ordering::Relaxed);
        inner
            .src_frames_bits
            .store(0.0_f64.to_bits(), Ordering::Relaxed);
        inner.sync_epoch.fetch_add(1, Ordering::AcqRel);
        *inner.active_decoder_desc.write() = None;
        commit_output_rate_change(inner, new_rate);
        inner.reset_idle_silence_gate();
        inner.telemetry.request_reset();

        let ring_samples =
            ring_samples_for_crossfade(inner.eq.read().crossfade_secs, new_rate).max(4_096);
        if inner.status.load(Ordering::Acquire) != STATUS_STOPPED
            && let Some(previous) = active
            && let Some(source) = previous.input.clone()
        {
            let prev_snapshot = if position > 0 {
                previous.freeze_waveform_prefix();
                Some(previous.live_waveform_snapshot())
            } else {
                None
            };
            let capture_epoch = inner.waveform_capture_epoch.fetch_add(1, Ordering::AcqRel) + 1;
            let tap = SourceTap::new_with_input(
                ring_samples,
                previous.duration_hint_ms,
                previous.input_label.clone(),
                previous.track_lkfs(),
                previous.media_id.clone(),
                generation,
                true,
                Some(source.clone()),
                new_rate,
                capture_epoch,
            );
            tap.set_waveform_track_id(
                previous
                    .waveform_track_id()
                    .or_else(|| previous.media_id.clone()),
            );
            if let Some(snap) = prev_snapshot {
                tap.set_frozen_waveform_override(snap.revision, snap.map);
            }
            tap.inherit_tonal_balance(&previous);
            *inner.codec_info.write() = tap.input_label.clone();
            pipe.gapless.set_active(Some(Arc::clone(&tap)));
            let _ = inner.status.compare_exchange(
                STATUS_PLAYING,
                STATUS_LOADING,
                Ordering::AcqRel,
                Ordering::Acquire,
            );
            if let Err(error) = self.spawn_active_decoder(tap, source, new_rate, position) {
                inner.stop_on_error(&mut pipe, error.to_string());
                pipe.gapless.set_active(None);
            }
        }

        if let Some(previous) = standby
            && let Some(source) = previous.input.clone()
        {
            let tap = SourceTap::new_with_input(
                ring_samples,
                previous.duration_hint_ms,
                previous.input_label.clone(),
                previous.track_lkfs(),
                previous.media_id.clone(),
                standby_generation,
                false,
                Some(source.clone()),
                new_rate,
                0,
            );
            tap.set_waveform_track_id(
                previous
                    .waveform_track_id()
                    .or_else(|| previous.media_id.clone()),
            );
            if let Err(error) = self.start_standby(&mut pipe, tap, source, new_rate) {
                tracing::warn!(%error, "could not rebuild the standby audio decoder");
            }
        }
    }

    /// Consistent snapshot of playback state.
    pub fn snapshot_metrics(&self) -> AudioMetrics {
        let inner = &self.inner;
        let status_byte = inner.status.load(Ordering::Acquire);
        let (status, seek_rollback_ms) = match (inner.error.lock().as_ref(), status_byte) {
            (Some(fault), _) => (
                PlaybackStatus::Error(fault.message.clone()),
                fault.seek_rollback_ms,
            ),
            (None, STATUS_LOADING) => (PlaybackStatus::Loading, None),
            (None, STATUS_PLAYING) => (PlaybackStatus::Playing, None),
            (None, STATUS_PAUSED) => (PlaybackStatus::Paused, None),
            _ => (PlaybackStatus::Stopped, None),
        };
        let decoded = inner.decoded_duration_ms.load(Ordering::Relaxed);
        AudioMetrics {
            status,
            seek_rollback_ms,
            position_ms: inner.compensated_position_ms(),
            raw_position_ms: inner.current_position_ms(),
            sounded: f64::from_bits(inner.src_frames_bits.load(Ordering::Relaxed)) > 0.0,
            duration_ms: if decoded > 0 {
                decoded
            } else {
                inner.duration_hint_ms.load(Ordering::Relaxed)
            },
            codec_info: inner.codec_info.read().clone(),
            volume: bits_f32(inner.volume_bits.load(Ordering::Relaxed)),
            muted: inner.muted.load(Ordering::Relaxed),
            playback_rate: bits_f32(inner.rate_bits.load(Ordering::Relaxed)),
        }
    }

    /// Current spectrum bands and peak, both `0.0..=1.0`.
    /// Drains the non-blocking audio tap and runs the FFT on the caller's thread,
    /// keeping the realtime audio callback completely FFT-free.
    pub fn spectrum(&self) -> (Vec<f32>, f32) {
        let mut scratch = self.inner.viz_scratch.lock();
        let cap = scratch.len().max(4_096);
        if scratch.len() != cap {
            scratch.resize(cap, 0.0);
        }
        let mut analyzer = self.inner.analyzer.lock();
        loop {
            let n = self.inner.viz_ring.pop(&mut scratch);
            if n == 0 {
                break;
            }
            analyzer.analyze(&scratch[..n]);
        }
        analyzer.spectrum()
    }

    /// Latest live waveform capture snapshot for the currently active source.
    ///
    /// Returns `None` when stopped/idle. Computed strictly from the decoder
    /// thread's pre-EQ/pre-volume accumulator, never blocking the audio callback.
    pub fn live_waveform_snapshot(&self) -> Option<LiveWaveformSnapshot> {
        let active_tap = {
            let pipe = self.inner.pipeline.lock();
            pipe.gapless.active().cloned()
        }?;
        Some(active_tap.live_waveform_snapshot())
    }

    /// Conservative 10-band EQ correction candidate for the source now
    /// playing, measured on its decoder thread from its own pre-EQ /
    /// pre-volume PCM, so the volume, the applied EQ and neighbouring
    /// tracks never shape it.
    ///
    /// `None` before the first track and after [`AudioEngine::stop`], until
    /// three seconds of audible audio have been decoded, and for silent
    /// sources. Never takes the pipeline lock the audio callback uses.
    pub fn eq_advice(&self) -> Option<EqAdvice> {
        self.read_eq_advice(None)
    }

    /// Require the decoder and playback metadata to refer to the same source,
    /// including the interval before a gapless promotion has been acknowledged.
    pub fn eq_advice_for_media(&self, media_id: &str) -> Option<EqAdvice> {
        self.read_eq_advice(Some(media_id))
    }

    fn read_eq_advice(&self, expected: Option<&str>) -> Option<EqAdvice> {
        let epoch = self.inner.waveform_capture_epoch.load(Ordering::Acquire);
        if epoch == 0 {
            return None;
        }
        let active = self
            .inner
            .advice_taps
            .lock()
            .iter()
            .filter_map(Weak::upgrade)
            .find(|tap| tap.capture_epoch() == epoch && !tap.is_cancelled())?;
        if expected
            .is_some_and(|id| active.media_id.as_deref() != Some(id) || !self.is_carrying(id))
        {
            return None;
        }
        let advice = active.eq_advice()?;
        (self.inner.waveform_capture_epoch.load(Ordering::Acquire) == epoch
            && !active.is_cancelled())
        .then_some(advice)
    }

    /// Register (or clear) a callback invoked from decoder threads at most once
    /// every 250 ms whenever the active source's captured waveform advances.
    pub fn set_waveform_callback(
        &self,
        cb: Option<Arc<dyn Fn(LiveWaveformSnapshot) + Send + Sync>>,
    ) {
        *self.inner.waveform_callback.write() = cb;
    }

    /// Stamp the active source (and future `play_source` calls) with the exact
    /// waveform `track_id` used to guard live snapshot delivery across races.
    pub fn set_active_waveform_track_id(&self, track_id: Option<String>) {
        *self.inner.active_waveform_track_id.write() = track_id.clone();
        let pipe = self.inner.pipeline.lock();
        if let Some(active) = pipe.gapless.active() {
            active.set_waveform_track_id(track_id);
        }
    }

    /// Stamp the queued gapless standby source with its waveform `track_id`.
    pub fn set_standby_waveform_track_id(&self, track_id: Option<String>) {
        let pipe = self.inner.pipeline.lock();
        if let Some(standby) = pipe.gapless.standby() {
            standby.set_waveform_track_id(track_id);
        }
    }

    /// The output sample rate the engine decodes for.
    pub fn output_sample_rate(&self) -> u32 {
        self.inner.output_rate.load(Ordering::Relaxed)
    }

    pub fn output_unavailable(&self) -> bool {
        !self.allow_silent_clock
            && self.is_headless()
            && !self.inner.output_switching.load(Ordering::Acquire)
    }

    /// True when no hardware output is open, including deliberate silent playback.
    pub fn is_headless(&self) -> bool {
        self.inner.headless.load(Ordering::Relaxed)
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        if self.inner.handles.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.inner.shutdown.store(true, Ordering::Release);
            self.inner.output_switching.store(true, Ordering::Release);
            self.inner.status.store(STATUS_STOPPED, Ordering::Release);
            let _ = self.inner.generation.fetch_add(1, Ordering::AcqRel);
            let _ = self.inner.standby_generation.fetch_add(1, Ordering::AcqRel);
            self.inner.clock_enabled.store(false, Ordering::Release);
            self.inner.notify_clock();
            *self.inner.stream.lock() = None;
            *self.inner.exclusive_stream.lock() = None;
            {
                let mut pipe = self.inner.pipeline.lock();
                pipe.gapless.cancel_next();
                pipe.gapless.set_active(None);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::path::Path;

    const SR: u32 = 48_000;

    /// Write a 16-bit PCM WAV with a sine tone, stereo.
    fn write_sine_wav(path: &Path, freq: f32, rate: u32, secs: f32) -> std::io::Result<()> {
        let frames = (rate as f32 * secs) as usize;
        let mut pcm = Vec::with_capacity(frames * 4);
        for i in 0..frames {
            let v = (std::f32::consts::TAU * freq * (i as f32) / rate as f32).sin() * 0.5;
            let s = (v * 32_767.0) as i16;
            pcm.extend_from_slice(&s.to_le_bytes());
            pcm.extend_from_slice(&s.to_le_bytes());
        }
        let mut file = std::fs::File::create(path)?;
        let data_len = pcm.len() as u32;
        file.write_all(b"RIFF")?;
        file.write_all(&(36 + data_len).to_le_bytes())?;
        file.write_all(b"WAVE")?;
        file.write_all(b"fmt ")?;
        file.write_all(&16_u32.to_le_bytes())?;
        file.write_all(&1_u16.to_le_bytes())?;
        file.write_all(&2_u16.to_le_bytes())?;
        file.write_all(&rate.to_le_bytes())?;
        file.write_all(&(rate * 4).to_le_bytes())?;
        file.write_all(&4_u16.to_le_bytes())?;
        file.write_all(&16_u16.to_le_bytes())?;
        file.write_all(b"data")?;
        file.write_all(&data_len.to_le_bytes())?;
        file.write_all(&pcm)?;
        Ok(())
    }

    fn temp_wav(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join("rytm-audio-engine-tests");
        let _ = std::fs::create_dir_all(&dir);
        dir.join(name)
    }

    fn wait_for_status(engine: &AudioEngine, want: PlaybackStatus, timeout: Duration) -> bool {
        let start = Instant::now();
        loop {
            if engine.snapshot_metrics().status == want {
                return true;
            }
            if start.elapsed() > timeout {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn position_of(engine: &AudioEngine) -> u64 {
        engine.snapshot_metrics().position_ms
    }

    fn manually_clocked_engine() -> AudioEngine {
        let engine = AudioEngine::new();
        engine.inner.clock_enabled.store(false, Ordering::Release);
        engine.inner.output_latency_ms.store(0, Ordering::Relaxed);
        *engine.inner.stream.lock() = None;
        engine
    }

    fn test_wav(engine: &AudioEngine, name: &str, seconds: f32) -> PathBuf {
        let path = temp_wav(name);
        write_sine_wav(&path, 440.0, engine.output_sample_rate(), seconds).unwrap();
        path
    }

    fn stage_gapless_tracks(engine: &AudioEngine, first: &Path, second: AudioInput) {
        engine
            .play_source(AudioInput::File(first.to_owned()), 0, String::new())
            .unwrap();
        engine
            .prepare_next_with_id(second, 0, String::new(), None, Some("second".into()))
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            if engine
                .inner
                .pipeline
                .lock()
                .gapless
                .standby()
                .is_some_and(|tap| tap.ready.load(Ordering::Acquire) && tap.has_buffered_frames())
            {
                break;
            }
            assert!(Instant::now() < deadline, "second track never buffered");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn render_until(engine: &AudioEngine, mut done: impl FnMut() -> bool) -> usize {
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut rendered = 0;
        let mut output = [0.0; 2_048];
        while !done() {
            assert!(
                Instant::now() < deadline,
                "playback stalled: {:?}",
                engine.snapshot_metrics()
            );
            let frames = render_stereo(&engine.inner, &mut output);
            rendered += frames;
            if frames == 0 {
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        rendered
    }

    #[test]
    fn gapless_promoted_track_survives_prepare_next_for_track_3() {
        let engine = manually_clocked_engine();
        let first = test_wav(&engine, "prepare3_first.wav", 0.25);
        let second = test_wav(&engine, "prepare3_second.wav", 4.0);
        let third = test_wav(&engine, "prepare3_third.wav", 0.25);
        stage_gapless_tracks(&engine, &first, AudioInput::File(second.clone()));

        let mut frames = render_until(&engine, || {
            engine
                .drain_promotions()
                .iter()
                .any(|p| p.media_id.as_deref() == Some("second"))
        });
        assert!(!engine.inner.pipeline.lock().gapless.active_eof());
        engine
            .prepare_next_with_id(
                AudioInput::File(third.clone()),
                0,
                String::new(),
                None,
                Some("third".into()),
            )
            .unwrap();
        frames += render_until(&engine, || {
            engine
                .drain_promotions()
                .iter()
                .any(|p| p.media_id.as_deref() == Some("third"))
        });
        frames += render_until(&engine, || {
            engine.snapshot_metrics().status == PlaybackStatus::Stopped
        });
        assert_eq!(frames, engine.output_sample_rate() as usize * 9 / 2);

        engine.stop();
        for path in [first, second, third] {
            let _ = std::fs::remove_file(path);
        }
    }

    #[test]
    fn gapless_promoted_track_survives_seek_and_cancel_next() {
        let engine = manually_clocked_engine();
        let first = test_wav(&engine, "promoted_seek_first.wav", 0.25);
        let second = test_wav(&engine, "promoted_seek_second.wav", 4.0);
        stage_gapless_tracks(&engine, &first, AudioInput::File(second.clone()));
        render_until(&engine, || !engine.drain_promotions().is_empty());

        engine
            .prepare_next(AudioInput::File(first.clone()), 0, String::new(), None)
            .unwrap();
        engine.cancel_next();
        engine.seek_ms(100);
        render_until(&engine, || {
            engine.snapshot_metrics().status == PlaybackStatus::Stopped
        });
        assert!(position_of(&engine) >= 3_950, "seeked track stopped early");
        assert!(engine.drain_promotions().is_empty());

        engine.stop();
        let _ = std::fs::remove_file(first);
        let _ = std::fs::remove_file(second);
    }

    #[test]
    fn gapless_promoted_track_propagates_midstream_error_to_engine() {
        use crate::decoder::tests::RangeWavServer;

        let engine = manually_clocked_engine();
        let first = test_wav(&engine, "promoted_error_first.wav", 0.25);
        let network_wav = temp_wav("promoted_error_stream.wav");
        write_sine_wav(&network_wav, 440.0, SR, 13.0).unwrap();
        let server = RangeWavServer::new(std::fs::read(&network_wav).unwrap());
        std::fs::remove_file(network_wav).unwrap();
        stage_gapless_tracks(&engine, &first, AudioInput::Url(server.url("broken")));
        render_until(&engine, || !engine.drain_promotions().is_empty());

        engine
            .prepare_next(AudioInput::File(first.clone()), 0, String::new(), None)
            .unwrap();
        render_until(&engine, || {
            engine.snapshot_metrics().status != PlaybackStatus::Playing
        });
        let metrics = engine.snapshot_metrics();
        assert!(
            matches!(metrics.status, PlaybackStatus::Error(msg) if msg.contains("HTTP chunk truncated"))
        );
        assert!(metrics.position_ms >= 9_000);
        assert!(
            engine.drain_promotions().is_empty(),
            "promoted past an active decoder error"
        );
        engine.stop();
        let _ = std::fs::remove_file(first);
    }

    #[test]
    fn output_rate_change_reopens_promoted_active_and_standby_at_current_position() {
        let engine = manually_clocked_engine();
        let old_rate = engine.output_sample_rate();
        let new_rate = if old_rate == 44_100 { 48_000 } else { 44_100 };
        let first = test_wav(&engine, "rate_switch_first.wav", 0.25);
        let active = test_wav(&engine, "rate_switch_active.wav", 4.0);
        let standby = test_wav(&engine, "rate_switch_standby.wav", 1.0);
        stage_gapless_tracks(&engine, &first, AudioInput::File(active.clone()));
        render_until(&engine, || {
            engine
                .drain_promotions()
                .iter()
                .any(|event| event.media_id.as_deref() == Some("second"))
        });
        render_until(&engine, || position_of(&engine) >= 130);
        engine.pause();
        let position = position_of(&engine);
        engine
            .prepare_next_with_id(
                AudioInput::File(standby.clone()),
                1_000,
                String::new(),
                None,
                Some("third".into()),
            )
            .unwrap();

        engine.change_output_rate(new_rate);
        assert_eq!(engine.output_sample_rate(), new_rate);
        assert_eq!(engine.snapshot_metrics().status, PlaybackStatus::Paused);
        assert_eq!(position_of(&engine), position);
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let pipe = engine.inner.pipeline.lock();
            let active = pipe.gapless.active().unwrap();
            let standby = pipe.gapless.standby().unwrap();
            assert_eq!(active.media_id.as_deref(), Some("second"));
            assert_eq!(standby.media_id.as_deref(), Some("third"));
            let has_new_rate = |tap: &SourceTap| {
                tap.decoder_desc
                    .read()
                    .as_ref()
                    .is_some_and(|desc| desc.target_rate == new_rate)
            };
            if has_new_rate(active) && has_new_rate(standby) {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "decoders did not reopen at {new_rate} Hz"
            );
            drop(pipe);
            std::thread::sleep(Duration::from_millis(2));
        }
        engine.resume();
        let rendered = render_until(&engine, || position_of(&engine) >= position + 100);
        let rendered_ms = rendered as u64 * 1_000 / u64::from(new_rate);
        assert!(
            (100..=125).contains(&rendered_ms),
            "rendered {rendered_ms} ms"
        );
        let position = position_of(&engine);
        engine.change_output_rate(old_rate);
        assert_eq!(position_of(&engine), position);
        assert!(wait_for_status(
            &engine,
            PlaybackStatus::Playing,
            Duration::from_secs(3),
        ));
        engine.stop();
        for path in [first, active, standby] {
            let _ = std::fs::remove_file(path);
        }
    }

    #[test]
    fn exclusive_output_error_recovers_to_shared_or_headless() {
        let engine = manually_clocked_engine();
        let shared_device_available = !engine.is_headless();
        let wav = test_wav(&engine, "exclusive_recovery.wav", 4.0);
        engine
            .play_source(AudioInput::File(wav.clone()), 0, String::new())
            .unwrap();
        render_until(&engine, || position_of(&engine) >= 100);
        engine.pause();
        let position = position_of(&engine);
        engine
            .inner
            .wasapi_exclusive_active
            .store(true, Ordering::Release);
        *engine.inner.active_device_id.write() = Some("unplugged-exclusive-test-device".into());
        *engine.inner.stream_error.lock() = Some("exclusive device invalidated".into());

        let recovered = engine.recover_output_stream();
        if shared_device_available {
            assert!(recovered.is_ok(), "shared recovery failed: {recovered:?}");
        }
        let (device_id, device_name, exclusive) = engine.active_output_info();
        assert!(!exclusive);
        assert!(engine.inner.exclusive_stream.lock().is_none());
        assert_ne!(
            device_id.as_deref(),
            Some("unplugged-exclusive-test-device")
        );
        assert!(engine.take_stream_error().is_none());
        if recovered.is_ok() {
            assert!(device_id.is_some());
            assert!(engine.inner.stream.lock().is_some());
        } else {
            assert_eq!(device_name, "Headless Clock");
            assert!(engine.is_headless());
        }
        assert_eq!(engine.snapshot_metrics().status, PlaybackStatus::Paused);
        assert_eq!(position_of(&engine), position);
        engine.resume();
        render_until(&engine, || position_of(&engine) > position);
        engine.stop();
        let _ = std::fs::remove_file(wav);
    }

    #[test]
    fn shared_output_recovery_preserves_active_playback() {
        let engine = manually_clocked_engine();
        let wav = test_wav(&engine, "recover_output.wav", 4.0);
        engine
            .play_source(AudioInput::File(wav.clone()), 0, String::new())
            .unwrap();
        render_until(&engine, || position_of(&engine) >= 100);
        engine.pause();
        let before = engine.snapshot_metrics();
        let tap = Arc::clone(engine.inner.pipeline.lock().gapless.active().unwrap());
        let rate = engine.output_sample_rate();
        *engine.inner.active_device_id.write() = Some("disconnected-test-device".into());
        *engine.inner.stream_error.lock() = Some("test output failure".into());

        if engine.recover_output_stream().is_ok() {
            assert!(!engine.is_headless());
            assert!(engine.inner.stream.lock().is_some());
            assert_ne!(
                engine.active_output_info().0.as_deref(),
                Some("disconnected-test-device")
            );
            assert!(engine.take_stream_error().is_none());
        }
        assert_eq!(engine.snapshot_metrics(), before);
        assert_eq!(engine.output_sample_rate(), rate);
        assert!(Arc::ptr_eq(
            engine.inner.pipeline.lock().gapless.active().unwrap(),
            &tap
        ));

        engine.stop();
        let _ = std::fs::remove_file(wav);
    }

    #[test]
    fn rate_adapter_at_1_0_does_not_duplicate_frame_zero() {
        let mut gapless = GaplessController::new();
        let tap = SourceTap::new(1_024, 100, "pcm".into(), None, None, 1, true);
        let input: Vec<f32> = (0..16).flat_map(|i| [i as f32, -(i as f32)]).collect();
        tap.ring.push(&input);
        tap.eof.store(true, Ordering::Release);
        gapless.set_active(Some(tap));

        let mut adapter = RateAdapter::new();
        adapter.set_rate(1.0);
        let mut out = vec![0.0_f32; 32];
        let res = adapter.pull_from_gapless(&mut gapless, &mut out, SR, 0.0);
        assert_eq!(res.frames_written, 16);
        assert_eq!(out, input, "frame 0 duplicated or altered at rate == 1.0");
    }

    #[test]
    fn engine_starts_cleanly() {
        let engine = AudioEngine::new();
        let m = engine.snapshot_metrics();
        assert_eq!(m.status, PlaybackStatus::Stopped);
        assert_eq!(m.position_ms, 0);
        assert_eq!(m.playback_rate, 1.0);
        assert!((0.0..=1.0).contains(&m.volume));
        assert!(!m.muted);
        assert!(engine.spectrum().0.len() == crate::fft::NUM_BANDS);
        assert_eq!(engine.loudness_tap_label(), "post-DSP / pre-volume");
    }

    #[test]
    fn headless_playback_consumes_the_wav_without_a_device_stream() {
        let engine = AudioEngine::new_headless();
        let wav = test_wav(&engine, "headless-eof.wav", 0.25);
        engine
            .play_source(AudioInput::File(wav.clone()), 0, "wav".into())
            .unwrap();
        assert!(wait_for_status(
            &engine,
            PlaybackStatus::Stopped,
            Duration::from_secs(5)
        ));
        let metrics = engine.snapshot_metrics();
        assert_eq!(metrics.raw_position_ms, 250);
        assert!(engine.is_headless());
        assert!(engine.inner.stream.lock().is_none());
        assert!(engine.inner.exclusive_stream.lock().is_none());
        let _ = std::fs::remove_file(wav);
    }

    #[test]
    fn volume_mute_rate_and_eq_state_roundtrip() {
        let engine = AudioEngine::new();
        engine.set_volume(0.5);
        assert_eq!(engine.snapshot_metrics().volume, 0.5);
        engine.set_volume(-1.0);
        assert_eq!(engine.snapshot_metrics().volume, 0.0, "volume clamps at 0");
        engine.set_volume(2.0);
        assert_eq!(engine.snapshot_metrics().volume, 1.0, "volume clamps at 1");
        engine.set_muted(true);
        assert!(engine.snapshot_metrics().muted);
        engine.set_muted(false);
        assert!(!engine.snapshot_metrics().muted);
        engine.set_playback_rate(2.0);
        assert_eq!(engine.snapshot_metrics().playback_rate, 2.0);
        engine.set_playback_rate(99.0);
        assert_eq!(
            engine.snapshot_metrics().playback_rate,
            4.0,
            "rate clamps at 4.0"
        );
        let mut eq = EqSettings::default();
        eq.bands_db = [3.0; 10];
        eq.bass_boost = 4.0;
        engine.set_eq(eq.clone());
        assert_eq!(engine.eq(), eq);
        engine.set_playback_rate(1.0);
        engine.set_volume(0.85);
        engine.set_muted(false);
    }

    #[test]
    fn play_invalid_input_returns_error() {
        let engine = AudioEngine::new();
        let missing = std::env::temp_dir().join("rytm-audio-engine-missing-file.wav");
        let err = engine
            .play_source(AudioInput::File(missing), 0, String::new())
            .err()
            .expect("missing file must be rejected");
        assert!(matches!(err, AudioError::InvalidInput(_)));
        let err = engine
            .play_source(AudioInput::Url(String::new()), 0, String::new())
            .err()
            .expect("empty URL must be rejected");
        assert!(matches!(err, AudioError::InvalidInput(_)));
    }

    fn render_frames(engine: &AudioEngine, output: &mut [f32]) {
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut samples_rendered = 0;
        while samples_rendered < output.len() {
            assert!(
                Instant::now() < deadline,
                "playback stalled: {:?}",
                engine.snapshot_metrics()
            );
            let frames = render_stereo(&engine.inner, &mut output[samples_rendered..]);
            samples_rendered += frames * STEREO;
            if frames == 0 {
                std::thread::park_timeout(Duration::from_millis(2));
            }
        }
    }

    #[test]
    fn play_pause_resume_stop_transitions_and_continuity_helpers() {
        let engine = manually_clocked_engine();
        let path = test_wav(&engine, "engine_440_2s.wav", 2.0);
        let mut output = vec![0.0; engine.output_sample_rate() as usize / 10 * STEREO];

        engine.set_active_media_id(Some("track-440".into()));
        engine
            .play_source(AudioInput::File(path.clone()), 2_000, "test-wav".into())
            .expect("play_source");
        assert!(engine.is_carrying("track-440"));
        assert!(!engine.is_carrying("other-track"));

        assert!(
            wait_for_status(&engine, PlaybackStatus::Playing, Duration::from_secs(3)),
            "engine never reached Playing; metrics={:?}",
            engine.snapshot_metrics()
        );

        let metrics = engine.snapshot_metrics();
        assert_eq!(metrics.duration_ms, 2_000, "duration hint should surface");
        assert!(
            metrics.codec_info.contains("pcm"),
            "codec info: {}",
            metrics.codec_info
        );

        let sp = engine.signal_path();
        assert!(!sp.stages.is_empty());
        assert!(sp.source_summary.contains("pcm"));

        // Position advances while playing.
        render_frames(&engine, &mut output);
        let p1 = position_of(&engine);
        assert!(
            p1 > 0,
            "position did not advance (headless={})",
            engine.is_headless()
        );

        let clock = engine.sync_clock();
        assert_eq!(clock.media_id, "track-440");
        assert!(clock.running);
        assert!(clock.seq >= 1);

        // Pause freezes the position.
        engine.pause();
        assert!(
            wait_for_status(&engine, PlaybackStatus::Paused, Duration::from_secs(1)),
            "never Paused"
        );
        let p2 = position_of(&engine);
        render_stereo(&engine.inner, &mut output);
        let p3 = position_of(&engine);
        assert!(p3 <= p2, "position advanced while paused: {p2} -> {p3}");

        // Resume continues from there.
        engine.resume();
        assert!(
            wait_for_status(&engine, PlaybackStatus::Playing, Duration::from_secs(1)),
            "never resumed"
        );
        render_frames(&engine, &mut output);
        assert!(
            position_of(&engine) > p3,
            "position did not advance after resume"
        );

        // Stop resets everything.
        engine.stop();
        assert!(
            wait_for_status(&engine, PlaybackStatus::Stopped, Duration::from_secs(1)),
            "never Stopped"
        );
        assert!(!engine.is_carrying("track-440"));
        let m = engine.snapshot_metrics();
        assert_eq!(m.position_ms, 0);
        assert_eq!(m.duration_ms, 0);
        assert_eq!(m.codec_info, "Idle");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn seek_moves_position_forward() {
        let engine = manually_clocked_engine();
        let path = test_wav(&engine, "engine_seek_3s.wav", 3.0);
        let mut output = vec![0.0; engine.output_sample_rate() as usize / 10 * STEREO];
        engine
            .play_source(AudioInput::File(path.clone()), 3_000, "test-wav".into())
            .expect("play_source");
        assert!(
            wait_for_status(&engine, PlaybackStatus::Playing, Duration::from_secs(3)),
            "never reached Playing"
        );
        engine.seek_ms(1_500);
        render_frames(&engine, &mut output);
        let pos = position_of(&engine);
        assert!(
            (1_400..2_000).contains(&pos),
            "position after seek should be near 1500ms, got {pos}"
        );
        engine.stop();
        let _ = std::fs::remove_file(&path);
    }

    fn mock_pipe() -> (std::net::TcpListener, AudioInput) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        (listener, AudioInput::MockPcm(url))
    }

    fn mock_response(listener: &std::net::TcpListener, mode: u8) -> std::net::TcpStream {
        use std::io::Read;
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut socket = loop {
            match listener.accept() {
                Ok((socket, _)) => break socket,
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline =>
                {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(e) => panic!("mock FFmpeg request missing: {e}"),
            }
        };
        socket.set_nonblocking(false).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            socket.read_exact(&mut byte).unwrap();
            request.push(byte[0]);
        }
        let length = if mode == b'h' { 1024 } else { 2 };
        write!(
            socket,
            "HTTP/1.1 200 OK\r\nContent-Length: {length}\r\n\r\n"
        )
        .unwrap();
        socket.write_all(&[mode]).unwrap();
        socket
    }

    fn await_pcm_condition(mut done: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(2);
        while !done() {
            assert!(Instant::now() < deadline, "PCM decoder did not settle");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn ffmpeg_blocked_pcm_seek_switch_and_stop_interrupt_only_the_old_child() {
        let engine = AudioEngine::without_output();
        let (listener, input) = mock_pipe();
        engine.play_source(input.clone(), 0, String::new()).unwrap();
        let active = || Arc::clone(engine.inner.pipeline.lock().gapless.active().unwrap());
        let blocked = || {
            let mut socket = mock_response(&listener, b'h');
            await_pcm_condition(|| active().ring.len() > 15_000);
            for _ in 0..3 {
                std::thread::sleep(Duration::from_millis(20));
                socket.write_all(b"x").unwrap();
            }
            socket
        };
        let _first = blocked();
        assert_eq!(engine.seek_ms(100), MediaSeekResult::Applied);
        let _second = blocked();
        let old = Arc::downgrade(&active());
        engine.play_source(input, 0, String::new()).unwrap();
        let _third = blocked();
        await_pcm_condition(|| old.upgrade().is_none() && active().ready.load(Ordering::Acquire));
        let last = Arc::downgrade(&active());
        engine.stop();
        await_pcm_condition(|| last.upgrade().is_none());
        assert_eq!(engine.snapshot_metrics().status, PlaybackStatus::Stopped);
    }

    #[test]
    fn ffmpeg_pcm_clean_exit_distinguishes_timeout_from_complete_body() {
        for complete in [false, true] {
            let engine = AudioEngine::without_output();
            let (listener, input) = mock_pipe();
            engine.play_source(input, 0, String::new()).unwrap();
            let mut socket = mock_response(&listener, b'p');
            let tap = Arc::clone(engine.inner.pipeline.lock().gapless.active().unwrap());
            await_pcm_condition(|| tap.has_buffered_frames());
            if complete {
                socket.write_all(b"x").unwrap();
                await_pcm_condition(|| tap.eof.load(Ordering::Acquire));
                assert!(!matches!(
                    engine.snapshot_metrics().status,
                    PlaybackStatus::Error(_)
                ));
            } else {
                assert!(matches!(wait_for_error(&engine).status,
                    PlaybackStatus::Error(message) if message.contains("http pump error")));
            }
            engine.stop();
        }
    }

    fn wait_for_error(engine: &AudioEngine) -> AudioMetrics {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let metrics = engine.snapshot_metrics();
            if matches!(metrics.status, PlaybackStatus::Error(_)) {
                return metrics;
            }
            assert!(Instant::now() < deadline, "no error surfaced: {metrics:?}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Renders `callbacks` output callbacks with a pause after each, so a live
    /// decoder could refill, and returns (frames played, samples above -40 dBFS).
    fn render_callbacks(engine: &AudioEngine, callbacks: usize) -> (usize, usize) {
        let mut output = [0.0_f32; 2_048];
        let (mut frames, mut audible) = (0, 0);
        for _ in 0..callbacks {
            output.fill(0.0);
            frames += render_stereo(&engine.inner, &mut output);
            audible += output.iter().filter(|sample| sample.abs() > 0.01).count();
            std::thread::sleep(Duration::from_millis(2));
        }
        (frames, audible)
    }

    #[test]
    fn failed_seek_goes_silent_at_the_position_last_played() {
        let engine = manually_clocked_engine();
        let wav = test_wav(&engine, "failed_seek_silent.wav", 2.0);
        engine
            .play_source(AudioInput::File(wav.clone()), 4_000, String::new())
            .unwrap();
        render_until(&engine, || position_of(&engine) >= 100);
        let played = engine.snapshot_metrics().raw_position_ms;

        // The duration hint promises 4 s, but the file ends at 2 s.
        engine.seek_ms(3_000);
        let failed = wait_for_error(&engine);
        assert!(
            matches!(&failed.status, PlaybackStatus::Error(message) if message.starts_with("seek:")),
            "{failed:?}"
        );
        assert_eq!(failed.raw_position_ms, played);
        assert_eq!(failed.seek_rollback_ms, Some(played));
        assert_eq!(failed.position_ms, played);
        assert_eq!(
            render_callbacks(&engine, 10),
            (0, 0),
            "audio kept playing after the seek error"
        );
        assert_eq!(engine.snapshot_metrics().raw_position_ms, played);

        engine
            .play_source(AudioInput::File(wav.clone()), 4_000, String::new())
            .unwrap();
        engine.seek_ms(failed.position_ms);
        render_until(&engine, || position_of(&engine) >= played + 100);
        assert_eq!(engine.snapshot_metrics().status, PlaybackStatus::Playing);

        engine.stop();
        let _ = std::fs::remove_file(wav);
    }

    #[test]
    fn failed_seek_while_paused_stays_silent_after_resume() {
        let engine = manually_clocked_engine();
        let wav = test_wav(&engine, "failed_seek_paused.wav", 2.0);
        engine
            .play_source(AudioInput::File(wav.clone()), 4_000, String::new())
            .unwrap();
        render_until(&engine, || position_of(&engine) >= 100);
        engine.pause();
        let paused_at = engine.snapshot_metrics().raw_position_ms;

        engine.seek_ms(3_000);
        assert_eq!(wait_for_error(&engine).raw_position_ms, paused_at);
        engine.resume();
        assert_eq!(
            render_callbacks(&engine, 10),
            (0, 0),
            "resume played audio after the seek error"
        );
        assert!(matches!(
            engine.snapshot_metrics().status,
            PlaybackStatus::Error(_)
        ));

        engine.stop();
        let _ = std::fs::remove_file(wav);
    }

    /// Songs, what the catalog says about their length, and where they end for the listener. The
    /// first length is rounded up. The second song can be opened at its end but has nothing left
    /// there. The third one is like a song from YouTube: its stated length reaches 7 ms beyond the
    /// last packet. Nobody knows the length of the fourth one. FFmpeg plays the fifth one.
    fn songs_with_their_ends(engine: &AudioEngine, name: &str) -> Vec<(PathBuf, u64, u64)> {
        let wav = |ending: &str| test_wav(engine, &format!("{name}_{ending}.wav"), 2.0);
        let webm = |ending: &str, bytes: &[u8]| {
            let path = temp_wav(&format!("{name}_{ending}.webm"));
            std::fs::write(&path, bytes).unwrap();
            path
        };
        let silence = include_bytes!("../tests/data/silence.webm");
        let mut unstated = silence.to_vec();
        let length = silence.windows(3).position(|id| id == [0x44, 0x89, 0x88]);
        let void = [0xEC, 0x89, 0x00];
        unstated[length.unwrap()..][..void.len()].copy_from_slice(&void);
        let mut songs = vec![
            (wav("rounded"), 2_500, 2_500),
            (wav("exact"), 2_000, 2_000),
            (webm("youtube", silence), 3_021, 3_021),
            (webm("unstated", &unstated), 0, 9_000),
        ];
        songs.extend(song_for_ffmpeg(name).map(|song| (song, 2_500, 2_500)));
        songs
    }

    /// Two silent seconds in a format that only FFmpeg reads here, if this PC has it.
    fn song_for_ffmpeg(name: &str) -> Option<PathBuf> {
        let length = 2 * SR * 4;
        let mut au = b".snd".to_vec();
        for field in [24, length, 3, SR, 2] {
            au.extend(field.to_be_bytes());
        }
        au.resize(24 + length as usize, 0);
        let path = temp_wav(&format!("{name}.au"));
        std::fs::write(&path, au).unwrap();
        let opened = crate::DecodedSource::open_file(&path, SR);
        if let Err(error) = &opened {
            eprintln!("Skipping the song for FFmpeg: {error}");
        }
        opened.is_ok().then_some(path)
    }

    fn play_until(engine: &AudioEngine, song: &Path, length_ms: u64, position_ms: u64) {
        engine
            .play_source(AudioInput::File(song.to_owned()), length_ms, String::new())
            .unwrap();
        render_until(engine, || position_of(engine) >= position_ms);
    }

    /// Renders what is left and checks that the song is over, not broken.
    fn assert_ends_at(engine: &AudioEngine, end_ms: u64) {
        render_until(engine, || {
            !matches!(
                engine.snapshot_metrics().status,
                PlaybackStatus::Playing | PlaybackStatus::Loading
            )
        });
        let over = engine.snapshot_metrics();
        assert_eq!(over.status, PlaybackStatus::Stopped, "{end_ms}");
        assert_eq!(over.seek_rollback_ms, None);
        assert_eq!(over.raw_position_ms, end_ms);
        assert!(!over.sounded);
    }

    fn wait_until_the_seek_is_settled(engine: &AudioEngine) {
        let deadline = Instant::now() + Duration::from_secs(3);
        while engine.inner.pipeline.lock().seek_fallback_ms.is_some() {
            let metrics = engine.snapshot_metrics();
            assert!(Instant::now() < deadline, "never settled: {metrics:?}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn a_seek_to_the_end_ends_the_song() {
        let engine = manually_clocked_engine();
        for (song, length_ms, end_ms) in songs_with_their_ends(&engine, "seek_to_end") {
            play_until(&engine, &song, length_ms, 100);
            engine.seek_ms(end_ms);
            assert_ends_at(&engine, end_ms);

            // Before the first sound, as when a song goes on where another device left it.
            engine
                .play_source(AudioInput::File(song.clone()), length_ms, String::new())
                .unwrap();
            engine.seek_ms(end_ms);
            assert_ends_at(&engine, end_ms);
            let _ = std::fs::remove_file(song);
        }
    }

    #[test]
    fn a_paused_song_waits_at_its_end_and_can_go_back() {
        let engine = manually_clocked_engine();
        let old_rate = engine.output_sample_rate();
        let new_rate = if old_rate == 44_100 { 48_000 } else { 44_100 };
        for (song, length_ms, end_ms) in songs_with_their_ends(&engine, "paused_at_end") {
            play_until(&engine, &song, length_ms, 100);
            engine.pause();
            engine.seek_ms(end_ms);
            wait_until_the_seek_is_settled(&engine);
            let waiting = engine.snapshot_metrics();
            assert_eq!(waiting.status, PlaybackStatus::Paused);
            assert_eq!(waiting.raw_position_ms, end_ms);

            engine.seek_ms(500);
            engine.resume();
            render_until(&engine, || position_of(&engine) >= 600);
            assert_eq!(engine.snapshot_metrics().status, PlaybackStatus::Playing);

            // Another output opens the song anew, at the same place.
            engine.pause();
            engine.seek_ms(end_ms);
            wait_until_the_seek_is_settled(&engine);
            engine.change_output_rate(new_rate);
            engine.resume();
            assert_ends_at(&engine, end_ms);
            engine.change_output_rate(old_rate);
            let _ = std::fs::remove_file(song);
        }
    }

    #[test]
    fn a_seek_to_the_end_ends_a_gapless_promoted_track_too() {
        let engine = manually_clocked_engine();
        let first = test_wav(&engine, "promoted_seek_to_end_first.wav", 0.25);
        for (song, _, end_ms) in songs_with_their_ends(&engine, "promoted_seek_to_end") {
            stage_gapless_tracks(&engine, &first, AudioInput::File(song.clone()));
            render_until(&engine, || !engine.drain_promotions().is_empty());
            render_until(&engine, || position_of(&engine) >= 100);
            engine.seek_ms(end_ms);
            assert_ends_at(&engine, end_ms);
            let _ = std::fs::remove_file(song);
        }
        let _ = std::fs::remove_file(first);
    }

    #[test]
    fn a_song_that_lacks_audio_before_its_end_has_not_ended() {
        let engine = manually_clocked_engine();
        // Two of the eight seconds that its header promises.
        let short_wav = test_wav(&engine, "lacks_audio.wav", 8.0);
        let bytes = std::fs::read(&short_wav).unwrap();
        std::fs::write(&short_wav, &bytes[..bytes.len() / 4]).unwrap();
        let songs = [Some(short_wav), song_for_ffmpeg("lacks_audio")];
        for song in songs.into_iter().flatten() {
            for heard_ms in [100, 0, 100, 0, 100, 0] {
                play_until(&engine, &song, 8_000, heard_ms);
                engine.seek_ms(4_000);
                render_until(&engine, || {
                    !matches!(
                        engine.snapshot_metrics().status,
                        PlaybackStatus::Playing | PlaybackStatus::Loading
                    )
                });
                let refused = engine.snapshot_metrics();
                assert!(
                    matches!(refused.status, PlaybackStatus::Error(_)),
                    "{refused:?}"
                );
                assert_eq!(refused.raw_position_ms, 4_000);
            }
            engine.stop();
            let _ = std::fs::remove_file(song);
        }
    }

    #[test]
    fn a_slow_last_millisecond_counts_as_sound() {
        let engine = manually_clocked_engine();
        let song = test_wav(&engine, "last_millisecond.wav", 2.0);
        engine.set_playback_rate(0.5);
        play_until(&engine, &song, 2_000, 100);
        engine.seek_ms(1_999);
        assert!(!engine.snapshot_metrics().sounded);
        render_until(&engine, || {
            engine.snapshot_metrics().status == PlaybackStatus::Stopped
        });
        assert!(engine.snapshot_metrics().sounded);
        engine.stop();
        let _ = std::fs::remove_file(song);
    }

    #[test]
    fn failed_seek_falls_back_to_the_seek_the_decoder_completed() {
        let engine = manually_clocked_engine();
        let wav = test_wav(&engine, "failed_seek_after_landed.wav", 2.0);
        engine
            .play_source(AudioInput::File(wav.clone()), 4_000, String::new())
            .unwrap();
        engine.seek_ms(1_000);
        // The seek emptied the ring, so buffered audio means the decoder landed it.
        let deadline = Instant::now() + Duration::from_secs(3);
        while !engine.has_buffered_frames() {
            assert!(Instant::now() < deadline, "the 1 s seek never landed");
            std::thread::sleep(Duration::from_millis(2));
        }

        engine.seek_ms(3_000);
        assert_eq!(wait_for_error(&engine).raw_position_ms, 1_000);

        engine.stop();
        let _ = std::fs::remove_file(wav);
    }

    #[test]
    fn next_track_right_after_a_failing_seek_plays_from_its_start() {
        let engine = manually_clocked_engine();
        let first = test_wav(&engine, "failing_seek_then_next_a.wav", 2.0);
        let second = test_wav(&engine, "failing_seek_then_next_b.wav", 2.0);
        engine
            .play_source(AudioInput::File(first.clone()), 4_000, String::new())
            .unwrap();
        render_until(&engine, || position_of(&engine) >= 100);

        engine.seek_ms(3_000);
        engine
            .play_source(AudioInput::File(second.clone()), 2_000, String::new())
            .unwrap();
        let rendered = render_until(&engine, || position_of(&engine) >= 200);
        let metrics = engine.snapshot_metrics();
        assert_eq!(metrics.status, PlaybackStatus::Playing);
        assert_eq!(
            metrics.raw_position_ms,
            rendered as u64 * 1_000 / u64::from(engine.output_sample_rate())
        );

        engine.stop();
        let _ = std::fs::remove_file(first);
        let _ = std::fs::remove_file(second);
    }

    #[test]
    fn output_rate_change_during_a_failing_seek_keeps_the_played_position() {
        let engine = manually_clocked_engine();
        let old_rate = engine.output_sample_rate();
        let wav = test_wav(&engine, "failing_seek_rate_switch.wav", 2.0);
        engine
            .play_source(AudioInput::File(wav.clone()), 4_000, String::new())
            .unwrap();
        render_until(&engine, || position_of(&engine) >= 100);
        let played = engine.snapshot_metrics().raw_position_ms;

        engine.seek_ms(3_000);
        engine.change_output_rate(if old_rate == 44_100 { 48_000 } else { 44_100 });
        assert_eq!(wait_for_error(&engine).raw_position_ms, played);
        assert_eq!(render_callbacks(&engine, 10), (0, 0));

        engine.stop();
        let _ = std::fs::remove_file(wav);
    }

    #[test]
    fn failed_seek_on_a_gapless_promoted_track_keeps_its_played_position() {
        let engine = manually_clocked_engine();
        let first = test_wav(&engine, "promoted_failing_seek_first.wav", 0.25);
        let second = test_wav(&engine, "promoted_failing_seek_second.wav", 2.0);
        stage_gapless_tracks(&engine, &first, AudioInput::File(second.clone()));
        render_until(&engine, || !engine.drain_promotions().is_empty());
        render_until(&engine, || position_of(&engine) >= 100);
        let played = engine.snapshot_metrics().raw_position_ms;

        engine.seek_ms(3_000);
        assert_eq!(wait_for_error(&engine).raw_position_ms, played);
        assert_eq!(render_callbacks(&engine, 10), (0, 0));

        engine.stop();
        let _ = std::fs::remove_file(first);
        let _ = std::fs::remove_file(second);
    }

    #[test]
    fn promoted_decoder_confirms_a_seek_even_before_the_next_render() {
        let engine = manually_clocked_engine();
        let first = test_wav(&engine, "promoted_confirm_first.wav", 0.25);
        let second = test_wav(&engine, "promoted_confirm_second.wav", 2.0);
        stage_gapless_tracks(&engine, &first, AudioInput::File(second.clone()));
        render_until(&engine, || !engine.drain_promotions().is_empty());
        engine.seek_ms(1_000);
        let deadline = Instant::now() + Duration::from_secs(3);
        while !engine.has_buffered_frames() {
            assert!(Instant::now() < deadline, "promoted decoder never landed");
            std::thread::sleep(Duration::from_millis(2));
        }
        engine.seek_ms(3_000);
        assert_eq!(wait_for_error(&engine).raw_position_ms, 1_000);
        engine.stop();
        let _ = std::fs::remove_file(first);
        let _ = std::fs::remove_file(second);
    }

    #[test]
    fn open_failure_during_resume_preserves_the_requested_position_for_recovery() {
        let engine = manually_clocked_engine();
        let path = temp_wav("removed-before-resume").join("gone.wav");
        assert!(!path.exists());
        let generation = engine.inner.generation.load(Ordering::Acquire);
        let tap = SourceTap::new(4_096, 3_000, "wav".into(), None, None, generation, true);
        engine
            .inner
            .pipeline
            .lock()
            .gapless
            .set_active(Some(tap.clone()));
        engine.inner.status.store(STATUS_LOADING, Ordering::Release);
        engine.seek_ms(1_500);
        decoder_thread(
            engine.inner.clone(),
            tap,
            AudioInput::File(path),
            engine.output_sample_rate(),
            0,
        );
        let metrics = engine.snapshot_metrics();
        assert!(matches!(metrics.status, PlaybackStatus::Error(_)));
        assert_eq!(metrics.seek_rollback_ms, None);
        assert_eq!(metrics.raw_position_ms, 1_500);
    }

    #[test]
    fn a_failed_seek_yields_to_a_newer_request() {
        let engine = manually_clocked_engine();
        // No decoder thread: the test acts as the decoder, so the two seeks
        // overlap the same way on every run.
        let tap = SourceTap::new(4_096, 0, "pcm".into(), None, None, 1, true);
        engine
            .inner
            .pipeline
            .lock()
            .gapless
            .set_active(Some(Arc::clone(&tap)));
        engine.inner.status.store(STATUS_PLAYING, Ordering::Release);
        let ten_ms = engine.output_sample_rate() as usize / 100;
        tap.ring.push(&vec![0.25; ten_ms * STEREO]);
        render_until(&engine, || position_of(&engine) >= 10);
        let played = engine.snapshot_metrics().raw_position_ms;
        let out_of_range = || Err(AudioError::Decode("seek: OutOfRange".into()));

        engine.seek_ms(3_000);
        assert_eq!(tap.seek_req.lock().take(), Some(3_000));
        engine.seek_ms(1_000);
        assert!(engine.inner.settle_seek(&tap, out_of_range()));
        let superseded = engine.snapshot_metrics();
        assert_eq!(superseded.status, PlaybackStatus::Playing);
        assert_eq!(superseded.raw_position_ms, 1_000);

        assert_eq!(tap.seek_req.lock().take(), Some(1_000));
        assert!(!engine.inner.settle_seek(&tap, out_of_range()));
        let failed = engine.snapshot_metrics();
        assert!(
            matches!(failed.status, PlaybackStatus::Error(_)),
            "{failed:?}"
        );
        assert_eq!(failed.raw_position_ms, played);

        engine.stop();
    }

    #[test]
    fn a_song_with_nothing_left_yields_to_a_newer_seek() {
        let engine = manually_clocked_engine();
        // The test acts as the decoder here too.
        let tap = SourceTap::new(4_096, 2_000, "pcm".into(), None, None, 1, true);
        engine
            .inner
            .pipeline
            .lock()
            .gapless
            .set_active(Some(Arc::clone(&tap)));
        engine.inner.status.store(STATUS_LOADING, Ordering::Release);
        engine.seek_ms(2_000);
        assert_eq!(tap.seek_req.lock().take(), Some(2_000));
        assert!(engine.inner.settle_seek(&tap, Ok(())));

        // Nothing is there, and the listener goes back before the decoder could say so.
        engine.seek_ms(500);
        assert!(engine.inner.settle_seek(&tap, Err(AudioError::PastEnd)));
        assert_eq!(engine.snapshot_metrics().status, PlaybackStatus::Loading);
        assert_eq!(tap.seek_req.lock().take(), Some(500));
        engine.stop();
    }

    #[test]
    fn playback_rate_speeds_up_position() {
        let engine = manually_clocked_engine();
        let path = test_wav(&engine, "engine_rate_4s.wav", 4.0);
        engine
            .play_source(AudioInput::File(path.clone()), 4_000, "test-wav".into())
            .expect("play_source");

        let measure_advance = |rate| {
            engine.set_playback_rate(rate);
            let start = position_of(&engine);
            let deadline = Instant::now() + Duration::from_secs(20);
            let mut remaining = engine.output_sample_rate() as usize / 2;
            let mut output = [0.0; 2_048];
            while remaining > 0 {
                assert!(Instant::now() < deadline, "playback stalled at {rate}x");
                let samples = (remaining * STEREO).min(output.len());
                let played = render_stereo(&engine.inner, &mut output[..samples]);
                remaining -= played;
                if played == 0 {
                    std::thread::yield_now();
                }
            }
            position_of(&engine).saturating_sub(start) as f64
        };
        let normal_delta = measure_advance(1.0);
        let fast_delta = measure_advance(2.0);
        engine.stop();
        let _ = std::fs::remove_file(&path);

        assert!(normal_delta > 0.0, "position did not advance at 1.0x");
        let ratio = fast_delta / normal_delta;
        assert!(
            (1.6..=2.4).contains(&ratio),
            "rate 2.0 advanced {fast_delta}ms vs {normal_delta}ms at 1.0 (ratio {ratio})"
        );
    }

    #[test]
    fn engine_is_send_sync_and_cloneable() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<AudioEngine>();
        let engine = AudioEngine::new();
        let clone = engine.clone();
        clone.set_volume(0.11);
        assert_eq!(engine.snapshot_metrics().volume, 0.11);
    }

    #[test]
    fn spectrum_and_loudness_tap_produce_readings() {
        let engine = manually_clocked_engine();
        let sample_rate = engine.output_sample_rate();
        let path = temp_wav("engine_spectrum_1s.wav");
        write_sine_wav(&path, 4_000.0, sample_rate, 1.0).expect("write wav");
        engine
            .play_source(AudioInput::File(path.clone()), 1_000, "test-wav".into())
            .expect("play_source");
        assert!(
            wait_for_status(&engine, PlaybackStatus::Playing, Duration::from_secs(3)),
            "never reached Playing"
        );
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut buf = [0.0; 2_048];
        let mut frames = 0;
        let (mut bands, mut peak) = engine.spectrum();
        while peak <= 0.2 && frames < 2 * sample_rate as usize {
            if Instant::now() >= deadline
                || engine.snapshot_metrics().status != PlaybackStatus::Playing
            {
                break;
            }
            let played = render_stereo(&engine.inner, &mut buf);
            frames += played;
            (bands, peak) = engine.spectrum();
            if played == 0 {
                std::thread::yield_now();
            }
        }
        let lufs = engine.loudness();
        engine.stop();
        let _ = std::fs::remove_file(&path);

        assert!(peak > 0.2, "spectrum never lit up (peak {peak})");
        let argmax = bands
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.partial_cmp(b.1).unwrap())
            .unwrap()
            .0;
        let expected = crate::fft::band_index_for(4_000.0, sample_rate);
        assert!(
            argmax.abs_diff(expected) <= 2,
            "spectrum peak at band {argmax}, expected ~{expected}"
        );
        assert!(
            lufs.momentary_lufs > -40.0,
            "loudness meter silent: {lufs:?}"
        );
    }

    #[test]
    fn device_enumeration_and_safe_output_fallback_never_crash() {
        let engine = AudioEngine::new();
        let devices = engine.list_output_devices();
        let (_id, name, excl) = engine.active_output_info();
        assert!(!name.is_empty());
        assert!(!excl);

        // Unknown device ID + exclusive=true must safely fall back without panicking.
        let res = engine
            .set_output_device(Some("nonexistent-device-id-xyz".into()), true)
            .expect("fallback must succeed safely");
        assert!(!res.0.is_empty());
        assert!(!res.1, "exclusive cannot be active for nonexistent device");
        let _ = devices;
    }

    #[test]
    fn engine_gapless_prepare_next_and_drain_promotions_seamlessly() {
        let engine = manually_clocked_engine();
        let rate = engine.output_sample_rate();
        let path_a = temp_wav("engine_gapless_a.wav");
        let path_b = temp_wav("engine_gapless_b.wav");
        write_sine_wav(&path_a, 440.0, rate, 0.40).expect("write wav a");
        write_sine_wav(&path_b, 880.0, rate, 1.50).expect("write wav b");

        engine.set_active_media_id(Some("media-a".into()));
        engine
            .play_source(AudioInput::File(path_a.clone()), 400, "wav-a".into())
            .expect("play a");
        engine
            .prepare_next_with_id(
                AudioInput::File(path_b.clone()),
                1_500,
                "wav-b".into(),
                Some(-16.0),
                Some("media-b".into()),
            )
            .expect("prepare_next");

        let mut promoted = Vec::new();
        render_until(&engine, || {
            promoted.extend(engine.drain_promotions());
            !promoted.is_empty()
        });
        assert_eq!(promoted.len(), 1);
        assert_eq!(promoted[0].media_id.as_deref(), Some("media-b"));
        assert_eq!(promoted[0].track_lkfs, Some(-16.0));
        assert!(engine.is_carrying("media-b"));

        engine.stop();
        let _ = std::fs::remove_file(&path_a);
        let _ = std::fs::remove_file(&path_b);
    }

    #[test]
    fn logarithmic_volume_curve_and_sleep_fade_ramp_per_sample() {
        assert_eq!(volume_to_linear_gain(0.0), 0.0);
        assert_eq!(volume_to_linear_gain(-0.5), 0.0);
        assert_eq!(volume_to_linear_gain(1.0), 1.0);
        assert_eq!(volume_to_linear_gain(2.0), 1.0);
        // Midpoint 0.5 -> ~ -30 dB (~0.03065), strictly less than linear 0.5.
        let mid = volume_to_linear_gain(0.5);
        assert!(
            (mid - 0.030_65).abs() < 1e-3,
            "unexpected midpoint taper: {mid}"
        );

        let engine = AudioEngine::new();
        engine.set_volume(1.0);
        engine.set_muted(false);
        engine.set_sleep_fade_gain(1.0);
        assert_eq!(engine.sleep_fade_gain(), 1.0);

        // Ramp sleep fade from 1.0 -> 0.5 across a 100-frame callback buffer.
        engine.set_sleep_fade_gain(0.5);
        assert_eq!(engine.sleep_fade_gain(), 0.5);

        let mut stereo = vec![1.0_f32; 100 * 2];
        assert!(apply_output_gain_and_sleep_fade(
            &engine.inner,
            &mut stereo,
            100
        ));
        // Frame 0 starts near 1.0 (not abruptly 0.5), frame 99 reaches 0.5 monotonically.
        assert!(
            stereo[0] > 0.99 && stereo[0] <= 1.0,
            "first frame {}",
            stereo[0]
        );
        assert!(
            (stereo[198] - 0.5).abs() < 1e-5,
            "last frame {}",
            stereo[198]
        );
        for f in 1..100 {
            assert!(
                stereo[f * 2] <= stereo[(f - 1) * 2] + 1e-6,
                "ramp not monotonic at frame {f}"
            );
        }

        engine.set_sleep_fade_gain(2.0);
        assert_eq!(engine.sleep_fade_gain(), 1.0);
        engine.set_sleep_fade_gain(-1.0);
        assert_eq!(engine.sleep_fade_gain(), 0.0);
    }

    #[test]
    fn default_device_entry_stream_error_and_crossfade_ring_sizing() {
        let engine = AudioEngine::new();
        let devices = engine.list_output_devices();
        assert!(!devices.is_empty());
        assert_eq!(devices[0].id, "default");
        assert_eq!(devices[0].name, "System Default");
        assert!(devices[0].is_default);

        *engine.inner.stream_error.lock() = Some("stale stream failure".to_string());
        let (name, _excl) = engine
            .set_output_device(Some("DEFAULT".into()), false)
            .expect("set_output_device default");
        assert!(!name.is_empty());
        if !engine.is_headless() {
            assert!(
                engine.take_stream_error().is_none(),
                "shared output open should clear stale stream_error"
            );
        } else {
            assert_eq!(
                engine.take_stream_error().as_deref(),
                Some("stale stream failure")
            );
        }
        assert!(engine.take_stream_error().is_none());

        let mut eq = EqSettings::default();
        eq.crossfade_secs = 12.0;
        engine.set_eq(eq);
        let path_a = temp_wav("engine_xfade_ring_a.wav");
        let path_b = temp_wav("engine_xfade_ring_b.wav");
        write_sine_wav(&path_a, 440.0, SR, 0.2).expect("write wav a");
        write_sine_wav(&path_b, 880.0, SR, 0.2).expect("write wav b");
        engine
            .play_source(AudioInput::File(path_a.clone()), 200, "wav-a".into())
            .expect("play_source");
        engine
            .prepare_next_with_id(
                AudioInput::File(path_b.clone()),
                200,
                "wav-b".into(),
                None,
                None,
            )
            .expect("prepare_next");

        let rate = engine.output_sample_rate();
        let expected_ring = ring_samples_for_crossfade(12.0, rate).max(4_096);
        {
            let pipe = engine.inner.pipeline.lock();
            let active_cap = pipe.gapless.active().expect("active tap").ring.capacity();
            let standby_cap = pipe.gapless.standby().expect("standby tap").ring.capacity();
            assert_eq!(active_cap, expected_ring);
            assert_eq!(standby_cap, expected_ring);
        }

        engine.stop();
        let _ = std::fs::remove_file(&path_a);
        let _ = std::fs::remove_file(&path_b);
    }

    #[test]
    fn volume_and_mute_ramp_smoothly_without_step_clicks() {
        let engine = AudioEngine::new();
        engine.set_volume(1.0);
        engine.set_muted(false);
        engine.set_sleep_fade_gain(1.0);

        // First active block initializes gain smoothly at 1.0 (bit-transparent unity).
        let mut init_buf = vec![0.5_f32; 64 * STEREO];
        assert!(apply_output_gain_and_sleep_fade(
            &engine.inner,
            &mut init_buf,
            64
        ));
        assert!((init_buf[0] - 0.5).abs() < 1e-6);

        // Dragging volume down to 0.3 mid-stream must ramp smoothly per-sample instead of jumping.
        engine.set_volume(0.3);
        let target_gain = volume_to_linear_gain(0.3);
        let mut ramp_buf = vec![1.0_f32; 1_024 * STEREO];
        assert!(apply_output_gain_and_sleep_fade(
            &engine.inner,
            &mut ramp_buf,
            1_024
        ));
        assert!(
            ramp_buf[0] > 0.98 && ramp_buf[0] < 1.0,
            "first sample after volume drop jumped abruptly: {}",
            ramp_buf[0]
        );
        for f in 1..1_024 {
            assert!(
                ramp_buf[f * 2] <= ramp_buf[(f - 1) * 2] + 1e-6,
                "volume ramp not monotonic at frame {f}"
            );
        }
        let end_gain = ramp_buf[1_023 * 2];
        assert!(
            (end_gain - target_gain).abs() < 0.01,
            "volume ramp did not converge toward {target_gain}: got {end_gain}"
        );

        // Mute mid-stream also ramps smoothly down rather than cutting immediately to 0.
        engine.set_muted(true);
        let mut mute_buf = vec![1.0_f32; 1_024 * STEREO];
        assert!(apply_output_gain_and_sleep_fade(
            &engine.inner,
            &mut mute_buf,
            1_024
        ));
        assert!(mute_buf[0] > 0.0, "mute must ramp down from current gain");
        assert!(
            mute_buf[1_023 * 2] < 1e-3,
            "mute did not settle near 0: {}",
            mute_buf[1_023 * 2]
        );
    }

    #[test]
    fn rate_adapter_resumes_bit_exact_passthrough_after_rate_change() {
        let mut gapless = GaplessController::new();
        let tap = SourceTap::new(16_384 * STEREO, 200, "pcm".into(), None, None, 1, true);
        let input: Vec<f32> = (0..16_384)
            .flat_map(|i| [(i as f32 * 0.005).sin(), (i as f32 * 0.007).cos()])
            .collect();
        tap.ring.push(&input);
        tap.eof.store(true, Ordering::Release);
        gapless.set_active(Some(tap));

        let mut adapter = RateAdapter::new();
        adapter.set_rate(1.37);
        let mut tmp = vec![0.0_f32; 16 * STEREO];
        let _ = adapter.pull_from_gapless(&mut gapless, &mut tmp, SR, 0.0);

        adapter.set_rate(1.0);
        let mut drain = vec![0.0_f32; 4_096 * STEREO];
        while adapter.stretcher.has_pending() {
            let _ = adapter.pull_from_gapless(&mut gapless, &mut drain, SR, 0.0);
        }
        assert!(!adapter.stretcher.has_pending());

        // Next pull at 1.0x is bit-exact pass-through against remaining ring contents.
        let mut out = vec![0.0_f32; 16 * STEREO];
        let res = adapter.pull_from_gapless(&mut gapless, &mut out, SR, 0.0);
        assert_eq!(res.frames_written, 16);
        let expected_start = input.len() - gapless.active_ring_len() - 16 * STEREO;
        assert_eq!(out, input[expected_start..expected_start + 16 * STEREO]);
    }

    #[test]
    fn signal_path_reports_rates_bit_depth_resampler_pure_direct_and_mode() {
        let engine = AudioEngine::new();
        *engine.inner.active_decoder_desc.write() = Some(DecoderDescription {
            codec: "flac".into(),
            source_rate: 44_100,
            target_rate: 48_000,
            source_channels: 2,
            bit_note: "24-bit Lossless (FLAC)".into(),
            buffered_frames: 512,
            resampler_mode: ResamplerKind::RubatoSinc64,
        });
        let mut eq = EqSettings::default();
        eq.pure_direct = true;
        engine.set_eq(eq);

        let sp = engine.signal_path();
        assert!(sp.source_summary.contains("44100 Hz"));
        assert!(sp.source_summary.contains("24-bit Lossless (FLAC)"));
        assert!(sp.output_summary.contains("Pure Direct: On"));
        assert!(sp.output_summary.contains("-bit"));
        assert!(
            sp.stages
                .iter()
                .any(|s| s.name.contains("Sinc64") && s.detail.contains("Sinc"))
        );
        assert!(sp.stages.iter().any(|s| s.name == "Pure Direct Bypass"));
        assert!(
            sp.stages
                .iter()
                .any(|s| s.name.contains("Decoder") && s.detail.contains("Symphonia"))
        );

        // Check exclusive vs shared mode telemetry toggles cleanly.
        engine
            .inner
            .wasapi_exclusive_active
            .store(true, Ordering::Release);
        engine.inner.headless.store(false, Ordering::Release);
        engine.inner.output_bit_depth.store(24, Ordering::Release);
        let sp_excl = engine.signal_path();
        assert!(sp_excl.output_summary.contains("WASAPI Exclusive"));
        assert!(sp_excl.output_summary.contains("24-bit"));
        assert_eq!(sp_excl.overall_tier, "high");

        engine
            .inner
            .wasapi_exclusive_active
            .store(false, Ordering::Release);
        engine.inner.output_bit_depth.store(32, Ordering::Release);

        // Verify 1:1 bypass telemetry and active EQ state.
        *engine.inner.active_decoder_desc.write() = Some(DecoderDescription {
            codec: "opus".into(),
            source_rate: engine.output_sample_rate(),
            target_rate: engine.output_sample_rate(),
            source_channels: 2,
            bit_note: "Lossy (Opus)".into(),
            buffered_frames: 0,
            resampler_mode: ResamplerKind::PassThrough1To1,
        });
        let mut eq2 = EqSettings::default();
        eq2.pure_direct = false;
        eq2.enabled = true;
        engine.set_eq(eq2);
        let sp2 = engine.signal_path();
        assert!(sp2.output_summary.contains("Pure Direct: Off"));
        assert!(
            sp2.stages
                .iter()
                .any(|s| s.name.contains("Bypass 1:1") && s.detail.contains("Bypass"))
        );
        assert!(
            sp2.stages
                .iter()
                .any(|s| s.name.contains("rusty-opus SIMD"))
        );
    }

    #[test]
    fn rate_adapter_does_not_reallocate_at_max_rate_and_callback_size() {
        let mut gapless = GaplessController::new();
        let total_frames = RATE_ADAPTER_MAX_SAMPLES / STEREO + 8_192;
        let tap = SourceTap::new(
            total_frames * STEREO,
            1_000,
            "pcm".into(),
            None,
            None,
            1,
            true,
        );
        let input: Vec<f32> = (0..total_frames)
            .flat_map(|i| [(i as f32 * 0.003).sin(), (i as f32 * 0.005).cos()])
            .collect();
        tap.ring.push(&input);
        tap.eof.store(true, Ordering::Release);
        gapless.set_active(Some(tap));

        let mut adapter = RateAdapter::new();
        let stage_ptr = adapter.stage.as_ptr();
        let stage_cap = adapter.stage.capacity();
        let (in_ptr, in_cap, out_ptr, out_cap) = adapter.stretcher.buffer_ptrs_and_caps();
        assert!(stage_cap >= RATE_ADAPTER_MAX_SAMPLES);

        adapter.set_rate(4.0);
        let mut out = vec![0.0_f32; MAX_CB_FRAMES * STEREO];
        let res = adapter.pull_from_gapless(&mut gapless, &mut out, SR, 0.0);
        assert_eq!(res.frames_written, MAX_CB_FRAMES);
        assert_eq!(adapter.stage.as_ptr(), stage_ptr);
        assert_eq!(adapter.stage.capacity(), stage_cap);
        assert_eq!(
            adapter.stretcher.buffer_ptrs_and_caps(),
            (in_ptr, in_cap, out_ptr, out_cap)
        );

        // Switching to 0.25x and 1.0x also keeps capacities untouched.
        adapter.set_rate(0.25);
        let _ = adapter.pull_from_gapless(&mut gapless, &mut out[..512 * STEREO], SR, 0.0);
        adapter.set_rate(1.0);
        let _ = adapter.pull_from_gapless(&mut gapless, &mut out[..512 * STEREO], SR, 0.0);
        assert_eq!(adapter.stage.as_ptr(), stage_ptr);
        assert_eq!(adapter.stage.capacity(), stage_cap);
        assert_eq!(
            adapter.stretcher.buffer_ptrs_and_caps(),
            (in_ptr, in_cap, out_ptr, out_cap)
        );
    }

    #[test]
    fn render_stereo_finalizes_natural_eof_without_secondary_pipeline_lock() {
        let engine = AudioEngine::new();
        let tap = SourceTap::new(1_024, 100, "pcm".into(), None, None, 1, true);
        tap.eof.store(true, Ordering::Release);
        {
            let mut pipe = engine.inner.pipeline.lock();
            pipe.adapter.reset();
            pipe.gapless.cancel_next();
            pipe.gapless.set_active(Some(tap));
        }
        engine.inner.status.store(STATUS_PLAYING, Ordering::Release);

        let mut out = vec![0.0_f32; 256 * STEREO];
        let played = render_stereo(&engine.inner, &mut out);
        assert_eq!(played, 0);
        assert_eq!(engine.inner.status.load(Ordering::Acquire), STATUS_STOPPED);
    }

    #[test]
    fn headless_switch_preserves_stream_error_while_recovery_clears_it() {
        let engine = manually_clocked_engine();
        *engine.inner.stream_error.lock() = Some("stale stream failure".to_string());
        {
            let mut stream_guard = engine.inner.stream.lock();
            engine.begin_output_switch(&mut stream_guard);
            engine.install_headless_output();
        }
        assert_eq!(
            engine.take_stream_error().as_deref(),
            Some("stale stream failure")
        );

        *engine.inner.stream_error.lock() = Some("exclusive device invalidated".to_string());
        let _ = engine.recover_output_stream();
        assert!(engine.take_stream_error().is_none());
    }

    #[test]
    fn latency_ms_from_frames_and_cpal_config_clamping() {
        assert_eq!(latency_ms_from_frames(0, 48_000), 0);
        assert_eq!(latency_ms_from_frames(480, 0), 0);
        assert_eq!(latency_ms_from_frames(480, 48_000), 10);
        assert_eq!(
            latency_ms_from_frames(48_000, 48_000),
            MAX_OUTPUT_LATENCY_MS
        );
        assert_eq!(
            cpal_output_latency_ms(cpal::BufferSize::Default, 48_000),
            DEFAULT_SHARED_OUTPUT_LATENCY_MS
        );
        assert_eq!(
            cpal_output_latency_ms(cpal::BufferSize::Fixed(2_400), 48_000),
            50
        );
    }

    #[test]
    fn output_latency_compensation_applies_to_live_playing_only() {
        let engine = simulated_live_engine(48_000, 35);
        engine.inner.seek_base_ms.store(0, Ordering::Relaxed);
        engine
            .inner
            .src_frames_bits
            .store(4_800.0_f64.to_bits(), Ordering::Relaxed);

        engine.inner.status.store(STATUS_LOADING, Ordering::Release);
        assert_eq!(engine.snapshot_metrics().position_ms, 100);
        assert_eq!(engine.sync_clock().media_pts_ms, 100);

        engine.inner.status.store(STATUS_PLAYING, Ordering::Release);
        assert_eq!(engine.snapshot_metrics().position_ms, 65);
        assert_eq!(engine.sync_clock().media_pts_ms, 65);

        engine.inner.status.store(STATUS_PAUSED, Ordering::Release);
        assert_eq!(engine.snapshot_metrics().position_ms, 100);
        assert_eq!(engine.sync_clock().media_pts_ms, 100);

        engine.inner.status.store(STATUS_STOPPED, Ordering::Release);
        assert_eq!(engine.snapshot_metrics().position_ms, 100);
        assert_eq!(engine.sync_clock().media_pts_ms, 100);

        engine.inner.status.store(STATUS_PLAYING, Ordering::Release);
        {
            let mut stream_guard = engine.inner.stream.lock();
            engine.begin_output_switch(&mut stream_guard);
            engine.install_headless_output();
        }
        assert_eq!(engine.inner.output_latency_ms.load(Ordering::Relaxed), 0);
        assert_eq!(engine.snapshot_metrics().position_ms, 100);
        assert_eq!(engine.sync_clock().media_pts_ms, 100);
    }

    #[test]
    fn compensated_position_is_monotonic_across_seek_transitions() {
        let engine = simulated_live_engine(48_000, 40);
        engine.inner.status.store(STATUS_PLAYING, Ordering::Release);
        engine.inner.seek_base_ms.store(10_000, Ordering::Relaxed);
        engine
            .inner
            .src_frames_bits
            .store(0.0_f64.to_bits(), Ordering::Relaxed);

        let p0 = engine.snapshot_metrics().position_ms;
        assert_eq!(p0, 10_000);

        engine
            .inner
            .src_frames_bits
            .store(960.0_f64.to_bits(), Ordering::Relaxed);
        let p1 = engine.snapshot_metrics().position_ms;
        assert_eq!(p1, 10_000);
        assert!(p1 >= p0);

        engine
            .inner
            .src_frames_bits
            .store(1_920.0_f64.to_bits(), Ordering::Relaxed);
        let p2 = engine.snapshot_metrics().position_ms;
        assert_eq!(p2, 10_000);
        assert!(p2 >= p1);

        engine
            .inner
            .src_frames_bits
            .store(4_800.0_f64.to_bits(), Ordering::Relaxed);
        let p3 = engine.snapshot_metrics().position_ms;
        assert_eq!(p3, 10_060);
        assert!(p3 > p2);
    }

    #[test]
    fn output_latency_compensation_scales_by_playback_rate() {
        let engine = simulated_live_engine(48_000, 40);
        engine.inner.status.store(STATUS_PLAYING, Ordering::Release);
        engine.inner.seek_base_ms.store(1_000, Ordering::Relaxed);
        // 48,000 source frames = 1,000 ms of uncompensated media elapsed (raw = 2,000 ms).
        engine
            .inner
            .src_frames_bits
            .store(48_000.0_f64.to_bits(), Ordering::Relaxed);

        engine
            .inner
            .rate_bits
            .store(f32_bits(2.0), Ordering::Relaxed);
        let snap_2x = engine.snapshot_metrics();
        assert_eq!(snap_2x.raw_position_ms, 2_000);
        assert_eq!(snap_2x.position_ms, 1_920);
        assert_eq!(engine.sync_clock().media_pts_ms, 1_920);

        engine
            .inner
            .rate_bits
            .store(f32_bits(0.5), Ordering::Relaxed);
        let snap_half = engine.snapshot_metrics();
        assert_eq!(snap_half.raw_position_ms, 2_000);
        assert_eq!(snap_half.position_ms, 1_980);

        // Non-finite or non-positive rate falls back to 1.0x latency scaling.
        engine
            .inner
            .rate_bits
            .store(f32_bits(f32::NAN), Ordering::Relaxed);
        assert_eq!(engine.snapshot_metrics().position_ms, 1_960);
        engine
            .inner
            .rate_bits
            .store(f32_bits(0.0), Ordering::Relaxed);
        assert_eq!(engine.snapshot_metrics().position_ms, 1_960);
    }

    #[test]
    fn current_position_ms_saturates_on_extreme_seek_base() {
        let engine = simulated_live_engine(48_000, 40);
        engine.inner.status.store(STATUS_PLAYING, Ordering::Release);
        engine
            .inner
            .seek_base_ms
            .store(u64::MAX - 10, Ordering::Relaxed);
        engine
            .inner
            .src_frames_bits
            .store(48_000.0_f64.to_bits(), Ordering::Relaxed);

        let snap = engine.snapshot_metrics();
        assert_eq!(snap.raw_position_ms, u64::MAX);
        assert_eq!(snap.position_ms, u64::MAX - 10);
    }

    #[test]
    fn standby_health_reports_failure_and_resets_on_cancel_and_seek() {
        let engine = manually_clocked_engine();
        assert_eq!(
            engine.standby_health(),
            StandbyHealth {
                present: false,
                ready: false,
                failed: false,
            }
        );

        engine
            .prepare_next(
                AudioInput::Url("ftp://invalid-standby-test".into()),
                0,
                String::new(),
                None,
            )
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline && !engine.standby_health().failed {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            engine.standby_health(),
            StandbyHealth {
                present: true,
                ready: false,
                failed: true,
            }
        );

        engine.cancel_next();
        assert_eq!(
            engine.standby_health(),
            StandbyHealth {
                present: false,
                ready: false,
                failed: false,
            }
        );

        let wav = test_wav(&engine, "standby_health_seek.wav", 0.5);
        engine
            .play_source(AudioInput::File(wav.clone()), 0, String::new())
            .unwrap();
        engine
            .prepare_next(
                AudioInput::Url("ftp://invalid-standby-test".into()),
                0,
                String::new(),
                None,
            )
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline && !engine.standby_health().failed {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            engine.standby_health(),
            StandbyHealth {
                present: true,
                ready: false,
                failed: true,
            }
        );

        engine.seek_ms(0);
        assert_eq!(
            engine.standby_health(),
            StandbyHealth {
                present: false,
                ready: false,
                failed: false,
            }
        );

        // A valid WAV standby reaches `ready: true`.
        engine
            .prepare_next(AudioInput::File(wav.clone()), 0, String::new(), None)
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline && !engine.standby_health().ready {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            engine.standby_health(),
            StandbyHealth {
                present: true,
                ready: true,
                failed: false,
            }
        );

        engine.stop();
        let _ = std::fs::remove_file(&wav);
    }

    #[test]
    fn seek_ms_for_media_rejects_mismatch_and_preserves_standby() {
        let engine = manually_clocked_engine();
        let wav = test_wav(&engine, "seek_media_mismatch.wav", 3.0);
        engine
            .play_source(AudioInput::File(wav.clone()), 1_000, String::new())
            .unwrap();
        engine.set_active_media_id(Some("track-b".into()));
        engine.seek_ms(1_500);
        engine
            .prepare_next_with_id(
                AudioInput::File(wav.clone()),
                1_000,
                String::new(),
                None,
                Some("track-c".into()),
            )
            .unwrap();

        assert_eq!(
            engine.seek_ms_for_media("track-a", 10_000),
            MediaSeekResult::MediaMismatch
        );
        assert_eq!(engine.snapshot_metrics().raw_position_ms, 1_500);
        assert!(engine.standby_health().present);

        assert_eq!(
            engine.seek_ms_for_media("track-b", 2_000),
            MediaSeekResult::Applied
        );
        assert_eq!(engine.snapshot_metrics().raw_position_ms, 2_000);
        assert!(!engine.standby_health().present);

        engine.stop();
        let _ = std::fs::remove_file(&wav);
    }

    #[test]
    fn seek_ms_for_media_rejects_undrained_gapless_promotion_mismatch() {
        let engine = manually_clocked_engine();
        let first = test_wav(&engine, "undrained_promo_a.wav", 0.25);
        let second = test_wav(&engine, "undrained_promo_b.wav", 1.0);
        let third = test_wav(&engine, "undrained_promo_c.wav", 0.5);

        engine
            .play_source(AudioInput::File(first.clone()), 0, String::new())
            .unwrap();
        engine.set_active_media_id(Some("track-a".into()));
        engine
            .prepare_next_with_id(
                AudioInput::File(second.clone()),
                0,
                String::new(),
                None,
                Some("track-b".into()),
            )
            .unwrap();

        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            if engine
                .inner
                .pipeline
                .lock()
                .gapless
                .standby()
                .is_some_and(|tap| tap.ready.load(Ordering::Acquire) && tap.has_buffered_frames())
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }

        // Render until the realtime thread promotes "track-b" to active, without calling drain_promotions().
        render_until(&engine, || {
            engine
                .inner
                .pipeline
                .lock()
                .gapless
                .active()
                .and_then(|tap| tap.media_id.as_deref())
                == Some("track-b")
        });
        assert_eq!(
            engine.inner.active_media_id.read().as_deref(),
            Some("track-a")
        );

        // Prepare a standby tap for "track-b" so we also verify it stays intact.
        engine
            .prepare_next_with_id(
                AudioInput::File(third.clone()),
                0,
                String::new(),
                None,
                Some("track-c".into()),
            )
            .unwrap();
        assert!(engine.standby_health().present);

        assert_eq!(
            engine.seek_ms_for_media("track-a", 10_000),
            MediaSeekResult::MediaMismatch
        );
        {
            let pipe = engine.inner.pipeline.lock();
            let active = pipe.gapless.active().expect("active tap");
            assert_eq!(active.media_id.as_deref(), Some("track-b"));
            assert!(active.seek_req.lock().is_none());
        }
        assert!(engine.standby_health().present);

        engine.stop();
        let _ = std::fs::remove_file(&first);
        let _ = std::fs::remove_file(&second);
        let _ = std::fs::remove_file(&third);
    }

    #[test]
    fn audio_engine_drop_breaks_stream_and_headless_cycles() {
        let engine = AudioEngine::new();
        let weak = Arc::downgrade(&engine.inner);
        assert_eq!(engine.inner.handles.load(Ordering::Relaxed), 1);

        let clone = engine.clone();
        assert_eq!(engine.inner.handles.load(Ordering::Relaxed), 2);
        drop(clone);
        assert_eq!(engine.inner.handles.load(Ordering::Relaxed), 1);
        assert!(weak.upgrade().is_some());

        drop(engine);
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline && weak.upgrade().is_some() {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            weak.upgrade().is_none(),
            "dropping final AudioEngine handle should release Inner and stream cycle"
        );

        let headless_engine = AudioEngine::new();
        let weak_headless = Arc::downgrade(&headless_engine.inner);
        {
            let mut stream_guard = headless_engine.inner.stream.lock();
            headless_engine.begin_output_switch(&mut stream_guard);
            headless_engine.install_headless_output();
        }
        assert!(headless_engine.is_headless());

        drop(headless_engine);
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline && weak_headless.upgrade().is_some() {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            weak_headless.upgrade().is_none(),
            "dropping headless AudioEngine should stop headless clock thread and release Inner"
        );
    }

    #[test]
    fn pause_and_resume_apply_click_free_15ms_gain_ramps() {
        let engine = manually_clocked_engine();
        let path = test_wav(&engine, "engine_pause_ramp.wav", 1.0);
        engine
            .play_source(AudioInput::File(path.clone()), 1_000, "test-wav".into())
            .expect("play");
        assert!(wait_for_status(
            &engine,
            PlaybackStatus::Playing,
            Duration::from_secs(3)
        ));

        let mut buf = vec![0.0_f32; 1_024 * STEREO];
        let played = render_stereo(&engine.inner, &mut buf);
        assert!(played > 0);
        assert!(apply_output_gain_and_sleep_fade(
            &engine.inner,
            &mut buf,
            played
        ));
        let idx = (played - 1) * STEREO;
        if buf[idx].abs() < 1e-4 {
            engine.inner.last_sample_bits[0].store(f32_bits(0.5), Ordering::Relaxed);
        }

        engine.pause();
        assert_eq!(engine.snapshot_metrics().status, PlaybackStatus::Paused);
        let mut paused_buf = vec![0.0_f32; 1_024 * STEREO];
        let paused_frames = render_stereo(&engine.inner, &mut paused_buf);
        assert!(paused_frames > 0, "pause should emit short fade-out tail");
        assert!(apply_output_gain_and_sleep_fade(
            &engine.inner,
            &mut paused_buf,
            paused_frames
        ));
        assert!(paused_buf[0].abs() >= paused_buf[(paused_frames - 1) * STEREO].abs());

        engine.resume();
        let mut resume_buf = vec![0.0_f32; 1_024 * STEREO];
        let resumed_frames = render_stereo(&engine.inner, &mut resume_buf);
        assert!(resumed_frames > 100);
        assert!(apply_output_gain_and_sleep_fade(
            &engine.inner,
            &mut resume_buf,
            resumed_frames
        ));
        assert!(
            resume_buf[0].abs() < 0.05,
            "resume sample 0 jumped: {}",
            resume_buf[0]
        );

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn replaygain_track_peak_caps_loudness_boost_in_engine_render() {
        let engine = manually_clocked_engine();
        let path = test_wav(&engine, "engine_rg_peak.wav", 0.5);
        engine.set_track_loudness_with_peak(Some(-24.0), Some(0.8));
        engine
            .play_source(AudioInput::File(path.clone()), 1_000, "test-wav".into())
            .expect("play");
        assert!(wait_for_status(
            &engine,
            PlaybackStatus::Playing,
            Duration::from_secs(3)
        ));

        let mut buf = vec![0.0_f32; 512 * STEREO];
        let played = render_stereo(&engine.inner, &mut buf);
        assert!(played > 0);
        // -24 -> -14 LUFS is +10 dB (3.162x), but peak=0.8 caps gain at 1.25x,
        // so an amplitude-0.5 wave stays around <= 0.63 rather than clipping near 1.0+.
        let peak = buf[..played * STEREO]
            .iter()
            .fold(0.0_f32, |m, &s| m.max(s.abs()));
        assert!(
            peak < 0.70,
            "expected peak-clamped output <= 0.65, got {peak}"
        );

        // Switching via `set_track_loudness_lkfs` resets prior peak cap cleanly.
        engine.set_track_loudness_lkfs(Some(-24.0));
        let played2 = render_stereo(&engine.inner, &mut buf);
        assert!(played2 > 0);
        let uncapped_peak = buf[..played2 * STEREO]
            .iter()
            .fold(0.0_f32, |m, &s| m.max(s.abs()));
        assert!(
            uncapped_peak > 0.85,
            "expected cleared peak cap to lift boost, got {uncapped_peak}"
        );

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn live_waveform_capture_populates_snapshot_and_invokes_throttled_callback() {
        let engine = manually_clocked_engine();
        assert!(engine.live_waveform_snapshot().is_none());

        let path = temp_wav("live_waveform_basic.wav");
        let rate = engine.output_sample_rate();
        {
            let frames = rate as usize * 2;
            let mut pcm = Vec::with_capacity(frames * 4);
            for i in 0..frames {
                let t = i as f32 / rate as f32;
                let low = (std::f32::consts::TAU * 80.0 * t).sin() * 0.25;
                let mid = (std::f32::consts::TAU * 1_000.0 * t).sin() * 0.25;
                let high = (std::f32::consts::TAU * 6_000.0 * t).sin() * 0.20;
                let l = ((low + mid + high) * 32_767.0) as i16;
                let r = ((low + mid * 0.8 + high) * 32_767.0) as i16;
                pcm.extend_from_slice(&l.to_le_bytes());
                pcm.extend_from_slice(&r.to_le_bytes());
            }
            let mut file = std::fs::File::create(&path).unwrap();
            let data_len = pcm.len() as u32;
            file.write_all(b"RIFF").unwrap();
            file.write_all(&(36 + data_len).to_le_bytes()).unwrap();
            file.write_all(b"WAVEfmt ").unwrap();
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

        let events = Arc::new(Mutex::new(Vec::<LiveWaveformSnapshot>::new()));
        let ev_clone = Arc::clone(&events);
        engine.set_waveform_callback(Some(Arc::new(move |snap| {
            ev_clone.lock().push(snap);
        })));

        engine
            .play_source(AudioInput::File(path.clone()), 2_000, "wav".into())
            .expect("play");
        assert!(wait_for_status(
            &engine,
            PlaybackStatus::Playing,
            Duration::from_secs(3)
        ));

        let deadline = Instant::now() + Duration::from_secs(3);
        while events.lock().is_empty() {
            assert!(
                Instant::now() < deadline,
                "expected initial waveform callback from t=0"
            );
            std::thread::sleep(Duration::from_millis(5));
        }

        render_until(&engine, || {
            engine
                .live_waveform_snapshot()
                .is_some_and(|s| s.map.covered_ms >= 1_800)
        });

        let snap = engine.live_waveform_snapshot().expect("active snapshot");
        assert!(snap.capture_epoch >= 1);
        assert!(snap.revision >= 1);
        assert_eq!(snap.revision, snap.map.revision);
        assert!(snap.map.duration_ms >= 1_900);
        assert!(snap.map.covered_ms >= 1_800);
        assert!(!snap.map.peaks.is_empty());
        assert_eq!(snap.map.low.len(), snap.map.peaks.len());
        assert_eq!(snap.map.mid.len(), snap.map.peaks.len());
        assert_eq!(snap.map.high.len(), snap.map.peaks.len());
        assert_eq!(snap.map.vocal.len(), snap.map.peaks.len());
        assert!(snap.map.peaks.iter().any(|&v| v > 0));
        assert!(snap.map.low.iter().any(|&v| v > 0));
        assert!(snap.map.mid.iter().any(|&v| v > 0));
        assert!(snap.map.high.iter().any(|&v| v > 0));
        assert!(snap.map.vocal.iter().any(|&v| v > 0));

        let recorded = events.lock();
        assert!(!recorded.is_empty());
        for pair in recorded.windows(2) {
            assert_eq!(pair[0].capture_epoch, pair[1].capture_epoch);
            assert!(pair[1].revision > pair[0].revision);
            assert!(pair[1].map.covered_ms > pair[0].map.covered_ms);
        }
        drop(recorded);

        engine.stop();
        assert!(engine.live_waveform_snapshot().is_none());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn live_waveform_freeze_on_nonzero_seek_and_reset_on_zero_seek() {
        let engine = manually_clocked_engine();
        let path = test_wav(&engine, "live_waveform_seek.wav", 4.0);
        engine
            .play_source(AudioInput::File(path.clone()), 4_000, "wav".into())
            .expect("play");
        assert!(wait_for_status(
            &engine,
            PlaybackStatus::Playing,
            Duration::from_secs(3)
        ));

        let deadline = Instant::now() + Duration::from_secs(3);
        let pre_seek = loop {
            if let Some(s) = engine.live_waveform_snapshot()
                && s.map.covered_ms >= 500
            {
                break s;
            }
            assert!(Instant::now() < deadline, "never captured initial prefix");
            std::thread::sleep(Duration::from_millis(5));
        };

        engine.seek_ms(2_000);
        let mut out = vec![0.0_f32; 2_048];
        for _ in 0..8 {
            let _ = render_stereo(&engine.inner, &mut out);
            std::thread::sleep(Duration::from_millis(5));
        }

        let after_nonzero = engine
            .live_waveform_snapshot()
            .expect("snapshot after nonzero seek");
        assert_eq!(after_nonzero.capture_epoch, pre_seek.capture_epoch);
        assert!(after_nonzero.revision >= pre_seek.revision);
        assert!(
            after_nonzero.map.covered_ms >= pre_seek.map.covered_ms,
            "nonzero seek must preserve captured prefix"
        );
        let frozen_covered = after_nonzero.map.covered_ms;
        let frozen_peaks = after_nonzero.map.peaks.clone();
        std::thread::sleep(Duration::from_millis(30));
        let settled_nonzero = engine.live_waveform_snapshot().expect("settled snapshot");
        assert_eq!(settled_nonzero.map.covered_ms, frozen_covered);
        assert_eq!(settled_nonzero.map.peaks, frozen_peaks);

        engine.pause();
        engine.seek_ms(0);
        let reset_snap = engine
            .live_waveform_snapshot()
            .expect("snapshot after zero seek");
        assert_eq!(reset_snap.capture_epoch, pre_seek.capture_epoch);
        assert!(reset_snap.revision > settled_nonzero.revision);
        assert_eq!(reset_snap.map.covered_ms, 0);
        assert!(reset_snap.map.peaks.is_empty());

        engine.resume();
        let repop_deadline = Instant::now() + Duration::from_secs(3);
        let repopulated = loop {
            if let Some(s) = engine.live_waveform_snapshot()
                && s.map.covered_ms >= 200
                && !s.map.peaks.is_empty()
            {
                break s;
            }
            assert!(
                Instant::now() < repop_deadline,
                "accumulator did not restart after seek(0)"
            );
            std::thread::sleep(Duration::from_millis(5));
        };
        assert!(repopulated.revision > reset_snap.revision);

        engine.stop();
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn live_waveform_gapless_promotion_carries_pre_captured_bins_and_bumps_epoch() {
        let engine = manually_clocked_engine();
        let first = test_wav(&engine, "live_wf_gapless_1.wav", 0.25);
        let second = test_wav(&engine, "live_wf_gapless_2.wav", 2.0);

        let cb_events = Arc::new(Mutex::new(Vec::<LiveWaveformSnapshot>::new()));
        let cb_clone = Arc::clone(&cb_events);
        engine.set_waveform_callback(Some(Arc::new(move |snap| {
            cb_clone.lock().push(snap);
        })));

        engine.set_active_waveform_track_id(Some("first".into()));
        stage_gapless_tracks(&engine, &first, AudioInput::File(second.clone()));

        let snap_1 = engine.live_waveform_snapshot().expect("track 1 snapshot");
        assert_eq!(snap_1.track_id.as_deref(), Some("first"));
        assert!(snap_1.capture_epoch >= 1);
        assert!(
            cb_events
                .lock()
                .iter()
                .all(|e| e.capture_epoch == snap_1.capture_epoch
                    && e.track_id.as_deref() == Some("first")),
            "standby predecode must not emit callbacks for track 2 before promotion"
        );

        render_until(&engine, || {
            engine
                .drain_promotions()
                .iter()
                .any(|p| p.media_id.as_deref() == Some("second"))
        });

        let snap_2 = engine
            .live_waveform_snapshot()
            .expect("promoted track 2 snapshot");
        assert_eq!(snap_2.track_id.as_deref(), Some("second"));
        assert!(
            snap_2.capture_epoch > snap_1.capture_epoch,
            "promotion must bump capture_epoch ({} -> {})",
            snap_1.capture_epoch,
            snap_2.capture_epoch
        );
        assert!(
            snap_2.map.covered_ms > 0 && !snap_2.map.peaks.is_empty(),
            "promoted track 2 must immediately carry pre-captured waveform bins"
        );

        let cb_deadline = Instant::now() + Duration::from_secs(2);
        while !cb_events
            .lock()
            .iter()
            .any(|e| e.capture_epoch == snap_2.capture_epoch && !e.map.peaks.is_empty())
        {
            assert!(
                Instant::now() < cb_deadline,
                "promoted track 2 never emitted waveform callback"
            );
            std::thread::sleep(Duration::from_millis(5));
        }

        engine.stop();
        let _ = std::fs::remove_file(&first);
        let _ = std::fs::remove_file(&second);
    }

    /// A 16-bit stereo WAV of `seconds` of noise shaped like a balanced mix
    /// plus `offset_db` per EQ band.
    fn shaped_wav(name: &str, rate: u32, seconds: f64, offset_db: [f64; 10]) -> PathBuf {
        use crate::eq_advice::tests::shaped_noise;
        let pcm = shaped_noise(rate, seconds, offset_db, 0.1);
        let mut data = Vec::with_capacity(pcm.len() * 2);
        for sample in pcm {
            let s = (sample * 32_767.0).round().clamp(-32_768.0, 32_767.0) as i16;
            data.extend_from_slice(&s.to_le_bytes());
        }
        let path = temp_wav(name);
        let mut file = std::fs::File::create(&path).unwrap();
        let data_len = data.len() as u32;
        file.write_all(b"RIFF").unwrap();
        file.write_all(&(36 + data_len).to_le_bytes()).unwrap();
        file.write_all(b"WAVEfmt ").unwrap();
        file.write_all(&16_u32.to_le_bytes()).unwrap();
        file.write_all(&1_u16.to_le_bytes()).unwrap();
        file.write_all(&2_u16.to_le_bytes()).unwrap();
        file.write_all(&rate.to_le_bytes()).unwrap();
        file.write_all(&(rate * 4).to_le_bytes()).unwrap();
        file.write_all(&4_u16.to_le_bytes()).unwrap();
        file.write_all(&16_u16.to_le_bytes()).unwrap();
        file.write_all(b"data").unwrap();
        file.write_all(&data_len.to_le_bytes()).unwrap();
        file.write_all(&data).unwrap();
        path
    }

    /// Advice from decoding `path` on its own, outside any engine.
    fn standalone_advice(path: &Path, rate: u32) -> EqAdvice {
        let mut source = DecodedSource::open_file(path, rate).unwrap();
        let mut balance = crate::eq_advice::TonalBalance::new(rate);
        let mut chunk = vec![0.0_f32; 4_096];
        loop {
            let read = source.read(&mut chunk);
            if read == 0 {
                break;
            }
            balance.push(&chunk[..read]);
        }
        balance.advice().expect("standalone advice")
    }

    fn active_fully_decoded(engine: &AudioEngine) -> bool {
        engine
            .inner
            .pipeline
            .lock()
            .gapless
            .active()
            .is_some_and(|tap| tap.eof.load(Ordering::Acquire))
    }

    fn within_one_step(a: &EqAdvice, b: &EqAdvice) -> bool {
        a.bands_db
            .iter()
            .zip(b.bands_db)
            .all(|(x, y)| (x - y).abs() <= 0.25)
    }

    #[test]
    fn eq_advice_follows_gapless_promotion_without_mixing_tracks() {
        use crate::eq_advice::tests::{BASS_HEAVY, BRIGHT};
        let engine = manually_clocked_engine();
        let rate = engine.output_sample_rate();
        let bass = shaped_wav("eq_advice_gapless_bass.wav", rate, 4.0, BASS_HEAVY);
        let bright = shaped_wav("eq_advice_gapless_bright.wav", rate, 5.0, BRIGHT);
        let bass_alone = standalone_advice(&bass, rate);
        let bright_alone = standalone_advice(&bright, rate);
        assert_ne!(bass_alone.bands_db, bright_alone.bands_db);
        assert_eq!(engine.eq_advice(), None);

        engine.set_active_media_id(Some("first".into()));
        stage_gapless_tracks(&engine, &bass, AudioInput::File(bright.clone()));
        render_until(&engine, || active_fully_decoded(&engine));
        assert_eq!(engine.eq_advice_for_media("first"), Some(bass_alone));
        assert_eq!(engine.eq_advice_for_media("second"), None);
        assert_eq!(
            engine.eq_advice(),
            Some(bass_alone),
            "the pre-decoding next track leaked into the current track's advice"
        );

        render_until(&engine, || {
            engine
                .inner
                .pipeline
                .lock()
                .gapless
                .active()
                .is_some_and(|tap| tap.media_id.as_deref() == Some("second"))
        });
        render_until(&engine, || active_fully_decoded(&engine));
        assert_eq!(engine.eq_advice_for_media("first"), None);
        assert_eq!(engine.eq_advice_for_media("second"), None);
        assert!(
            engine
                .drain_promotions()
                .iter()
                .any(|p| p.media_id.as_deref() == Some("second"))
        );
        assert_eq!(engine.eq_advice_for_media("second"), Some(bright_alone));
        assert_eq!(
            engine.eq_advice(),
            Some(bright_alone),
            "the previous track leaked into the promoted track's advice"
        );

        engine.stop();
        assert_eq!(engine.eq_advice(), None);
        let _ = std::fs::remove_file(&bass);
        let _ = std::fs::remove_file(&bright);
    }

    #[test]
    fn eq_advice_restarts_on_track_switch_and_ignores_volume_and_eq() {
        use crate::eq_advice::tests::{BASS_HEAVY, BRIGHT};
        let engine = manually_clocked_engine();
        let rate = engine.output_sample_rate();
        let bass = shaped_wav("eq_advice_switch_bass.wav", rate, 4.0, BASS_HEAVY);
        let bright = shaped_wav("eq_advice_switch_bright.wav", rate, 5.0, BRIGHT);
        engine.set_volume(0.15);
        engine.set_eq(EqSettings {
            bands_db: [6.0, -6.0, 6.0, -6.0, 6.0, -6.0, 6.0, -6.0, 6.0, -6.0],
            bass_boost: 6.0,
            ..EqSettings::default()
        });

        engine
            .play_source(AudioInput::File(bass.clone()), 0, String::new())
            .unwrap();
        render_until(&engine, || active_fully_decoded(&engine));
        assert_eq!(engine.eq_advice(), Some(standalone_advice(&bass, rate)));

        engine
            .play_source(AudioInput::File(bright.clone()), 0, String::new())
            .unwrap();
        assert_eq!(
            engine.eq_advice(),
            None,
            "a new track must not report the previous track's advice"
        );
        render_until(&engine, || active_fully_decoded(&engine));
        assert_eq!(engine.eq_advice(), Some(standalone_advice(&bright, rate)));

        engine.stop();
        let _ = std::fs::remove_file(&bass);
        let _ = std::fs::remove_file(&bright);
    }

    #[test]
    fn eq_advice_survives_seeks_and_a_cancelled_next_track() {
        use crate::eq_advice::tests::{BASS_HEAVY, BRIGHT};
        let engine = manually_clocked_engine();
        let rate = engine.output_sample_rate();
        let bass = shaped_wav("eq_advice_seek_bass.wav", rate, 10.0, BASS_HEAVY);
        let bright = shaped_wav("eq_advice_seek_bright.wav", rate, 4.0, BRIGHT);
        let bass_alone = standalone_advice(&bass, rate);

        stage_gapless_tracks(&engine, &bass, AudioInput::File(bright.clone()));
        engine.seek_ms(4_000);
        render_until(&engine, || engine.eq_advice().is_some());
        engine.seek_ms(500);
        render_until(&engine, || active_fully_decoded(&engine));

        let advice = engine.eq_advice().expect("advice after seeks");
        assert!(
            within_one_step(&advice, &bass_alone),
            "{advice:?} drifted from {bass_alone:?}"
        );

        engine.stop();
        let _ = std::fs::remove_file(&bass);
        let _ = std::fs::remove_file(&bright);
    }

    #[test]
    fn eq_advice_carries_over_an_output_rate_change() {
        use crate::eq_advice::tests::BASS_HEAVY;
        let engine = manually_clocked_engine();
        let rate = engine.output_sample_rate();
        let bass = shaped_wav("eq_advice_rate_bass.wav", rate, 8.0, BASS_HEAVY);
        engine
            .play_source(AudioInput::File(bass.clone()), 0, String::new())
            .unwrap();
        render_until(&engine, || engine.eq_advice().is_some());
        let before = engine.eq_advice().unwrap();

        engine.change_output_rate(if rate == 48_000 { 44_100 } else { 48_000 });
        let after = engine
            .eq_advice()
            .expect("the reopened source keeps its analysis");
        assert!(
            after.analyzed_ms >= before.analyzed_ms,
            "{after:?} vs {before:?}"
        );
        assert!(within_one_step(&after, &before), "{after:?} vs {before:?}");

        engine.stop();
        let _ = std::fs::remove_file(&bass);
    }

    fn simulated_shared_output(rate: u32, latency_ms: u32) -> SharedOutput {
        SharedOutput {
            pcm: OutputFormat {
                sample_rate_hz: rate,
                channels: STEREO as u16,
                ..OutputFormat::default()
            },
            bit_depth: 32,
            latency_ms,
            id: format!("simulated-{rate}"),
            name: "Simulated Output".into(),
            format: "32-bit Float (Simulated Shared)".into(),
            backend: "Simulated Shared".into(),
            stream: None,
        }
    }

    fn switch_simulated_live_output(engine: &AudioEngine, rate: u32, latency_ms: u32) {
        let mut stream = engine.inner.stream.lock();
        engine.begin_output_switch(&mut stream);
        engine.install_shared_output(simulated_shared_output(rate, latency_ms), &mut stream);
    }

    fn simulated_live_engine(rate: u32, latency_ms: u32) -> AudioEngine {
        let engine = AudioEngine::without_output();
        switch_simulated_live_output(&engine, rate, latency_ms);
        assert!(!engine.is_headless());
        assert!(!engine.inner.clock_enabled.load(Ordering::Acquire));
        engine
    }

    #[test]
    fn live_output_latency_compensates_only_while_playing_across_boundaries() {
        let engine = simulated_live_engine(48_000, 40);
        let wav = test_wav(&engine, "live_latency_boundaries.wav", 2.5);
        engine
            .play_source(AudioInput::File(wav.clone()), 2_500, "wav".into())
            .unwrap();
        assert!(wait_for_status(
            &engine,
            PlaybackStatus::Playing,
            Duration::from_secs(3)
        ));

        let mut hundred_ms = vec![0.0_f32; 4_800 * STEREO];
        render_frames(&engine, &mut hundred_ms);
        let playing = engine.snapshot_metrics();
        assert_eq!(playing.raw_position_ms, 100);
        assert_eq!(playing.position_ms, 60);
        assert_eq!(engine.sync_clock().media_pts_ms, 60);

        engine.pause();
        assert_eq!(engine.snapshot_metrics().position_ms, 100);
        assert_eq!(engine.sync_clock().media_pts_ms, 100);
        engine.resume();
        assert_eq!(engine.snapshot_metrics().position_ms, 60);

        {
            let mut stream = engine.inner.stream.lock();
            engine.begin_output_switch(&mut stream);
            engine.inner.output_latency_ms.store(25, Ordering::Relaxed);
            assert_eq!(
                engine.snapshot_metrics().position_ms,
                100,
                "switching boundary must not apply latency before output is active"
            );
            engine.install_shared_output(simulated_shared_output(48_000, 25), &mut stream);
        }
        assert_eq!(engine.snapshot_metrics().position_ms, 75);

        engine.seek_ms(1_000);
        let mut twenty_ms = vec![0.0_f32; 960 * STEREO];
        render_frames(&engine, &mut twenty_ms);
        assert_eq!(engine.snapshot_metrics().raw_position_ms, 1_020);
        assert_eq!(engine.snapshot_metrics().position_ms, 1_000);

        let mut eighty_ms = vec![0.0_f32; 3_840 * STEREO];
        render_frames(&engine, &mut eighty_ms);
        assert_eq!(engine.snapshot_metrics().raw_position_ms, 1_100);
        assert_eq!(engine.snapshot_metrics().position_ms, 1_075);

        engine.set_playback_rate(2.0);
        assert_eq!(engine.snapshot_metrics().position_ms, 1_050);
        assert_eq!(engine.sync_clock().media_pts_ms, 1_050);
        engine.set_playback_rate(0.5);
        assert_eq!(engine.snapshot_metrics().position_ms, 1_087);
        engine.set_playback_rate(1.0);

        {
            let mut headless_guard = engine.inner.stream.lock();
            engine.begin_output_switch(&mut headless_guard);
            engine.inner.publish_output_format(None);
            engine.inner.headless.store(true, Ordering::Release);
            engine.inner.output_latency_ms.store(30, Ordering::Relaxed);
            engine
                .inner
                .output_switching
                .store(false, Ordering::Release);
        }
        assert!(engine.is_headless());
        assert_eq!(engine.snapshot_metrics().position_ms, 1_100);

        engine.inner.headless.store(false, Ordering::Release);
        engine.inner.clock_enabled.store(true, Ordering::Release);
        assert_eq!(engine.snapshot_metrics().position_ms, 1_100);
        engine.inner.clock_enabled.store(false, Ordering::Release);

        switch_simulated_live_output(&engine, 48_000, 30);
        assert_eq!(engine.snapshot_metrics().position_ms, 1_070);

        engine.stop();
        assert_eq!(engine.snapshot_metrics().status, PlaybackStatus::Stopped);
        assert_eq!(engine.snapshot_metrics().position_ms, 0);
        let _ = std::fs::remove_file(&wav);

        let short_wav = test_wav(&engine, "live_latency_eof.wav", 0.25);
        engine
            .play_source(AudioInput::File(short_wav.clone()), 250, "wav".into())
            .unwrap();
        render_until(&engine, || {
            engine.snapshot_metrics().status == PlaybackStatus::Stopped
        });
        let ended = engine.snapshot_metrics();
        assert_eq!(ended.raw_position_ms, 250);
        assert_eq!(ended.position_ms, 250);
        let _ = std::fs::remove_file(&short_wav);
    }

    #[test]
    fn change_output_rate_prefills_through_loading_without_underrun() {
        use std::sync::Barrier;

        let engine = simulated_live_engine(48_000, 35);
        let wav = test_wav(&engine, "rate_change_prefill_underrun.wav", 2.0);
        engine
            .play_source(AudioInput::File(wav.clone()), 2_000, "wav".into())
            .unwrap();
        assert!(wait_for_status(
            &engine,
            PlaybackStatus::Playing,
            Duration::from_secs(3)
        ));

        let mut rendered = 0usize;
        let mut step = [0.0_f32; 512 * STEREO];
        let deadline = Instant::now() + Duration::from_secs(3);
        while rendered < 9_600 {
            assert!(Instant::now() < deadline, "initial playback stalled");
            let want = (9_600 - rendered).min(512);
            if engine.inner.pipeline.lock().gapless.active_ring_len() < want * STEREO {
                std::thread::sleep(Duration::from_millis(2));
                continue;
            }
            rendered += render_stereo(&engine.inner, &mut step[..want * STEREO]);
        }
        assert_eq!(engine.snapshot_metrics().raw_position_ms, 200);
        assert_eq!(engine.inner.underruns.load(Ordering::Relaxed), 0);

        let decode_gate = engine.inner.waveform_callback.write();
        switch_simulated_live_output(&engine, 44_100, 20);
        let status_after_switch = engine.snapshot_metrics().status;
        assert_eq!(engine.snapshot_metrics().position_ms, 200);
        assert!(!engine.has_buffered_frames());

        let mut cb_buf = [1.0_f32; 1_024 * STEREO];
        for _ in 0..4 {
            assert_eq!(render_stereo(&engine.inner, &mut cb_buf), 0);
            assert!(cb_buf.iter().all(|&s| s == 0.0));
        }
        assert_eq!(
            (
                status_after_switch,
                engine.inner.underruns.load(Ordering::Relaxed)
            ),
            (PlaybackStatus::Loading, 0)
        );

        drop(decode_gate);
        assert!(wait_for_status(
            &engine,
            PlaybackStatus::Playing,
            Duration::from_secs(3)
        ));
        let prefill_samples = 44_100 * STEREO * PREFILL_MS / 1_000;
        assert!(engine.inner.pipeline.lock().gapless.active_ring_len() >= prefill_samples);
        let played = render_stereo(&engine.inner, &mut cb_buf);
        assert_eq!(played, 1_024);
        assert!(cb_buf.iter().any(|s| s.abs() > 0.01));
        assert_eq!(engine.inner.underruns.load(Ordering::Relaxed), 0);

        engine.stop();
        switch_simulated_live_output(&engine, 48_000, 35);
        engine
            .play_source(AudioInput::File(wav.clone()), 2_000, "wav".into())
            .unwrap();
        assert!(wait_for_status(
            &engine,
            PlaybackStatus::Playing,
            Duration::from_secs(3)
        ));

        let old_epoch = engine.inner.waveform_capture_epoch.load(Ordering::Acquire);
        let entered = Arc::new(Barrier::new(2));
        let release = Arc::new(Barrier::new(2));
        let armed = Arc::new(AtomicBool::new(true));
        let entered_cb = Arc::clone(&entered);
        let release_cb = Arc::clone(&release);
        let armed_cb = Arc::clone(&armed);
        engine.set_waveform_callback(Some(Arc::new(move |snap| {
            if snap.capture_epoch > old_epoch && armed_cb.swap(false, Ordering::AcqRel) {
                entered_cb.wait();
                release_cb.wait();
            }
        })));

        switch_simulated_live_output(&engine, 44_100, 20);
        entered.wait();
        assert_eq!(engine.snapshot_metrics().status, PlaybackStatus::Loading);
        assert!(engine.has_buffered_frames());
        assert_eq!(render_stereo(&engine.inner, &mut cb_buf), 0);
        assert_eq!(engine.inner.underruns.load(Ordering::Relaxed), 0);

        release.wait();
        assert!(wait_for_status(
            &engine,
            PlaybackStatus::Playing,
            Duration::from_secs(3)
        ));
        assert_eq!(render_stereo(&engine.inner, &mut cb_buf), 1_024);
        assert_eq!(engine.inner.underruns.load(Ordering::Relaxed), 0);

        engine.set_waveform_callback(None);
        engine.stop();
        let _ = std::fs::remove_file(&wav);
    }

    #[test]
    fn change_output_rate_preserves_same_rate_pause_and_cancel_during_loading() {
        let engine = simulated_live_engine(48_000, 35);
        let wav = test_wav(&engine, "rate_change_pause_cancel.wav", 2.0);
        let next_wav = test_wav(&engine, "rate_change_pause_cancel_next.wav", 1.0);
        engine
            .play_source(AudioInput::File(wav.clone()), 2_000, "wav".into())
            .unwrap();
        assert!(wait_for_status(
            &engine,
            PlaybackStatus::Playing,
            Duration::from_secs(3)
        ));

        let tap_before = Arc::clone(engine.inner.pipeline.lock().gapless.active().unwrap());
        switch_simulated_live_output(&engine, 48_000, 20);
        let tap_after = Arc::clone(engine.inner.pipeline.lock().gapless.active().unwrap());
        assert!(Arc::ptr_eq(&tap_before, &tap_after));
        assert_eq!(engine.snapshot_metrics().status, PlaybackStatus::Playing);
        assert!(engine.has_buffered_frames());
        assert_eq!(engine.inner.underruns.load(Ordering::Relaxed), 0);

        let pause_gate = engine.inner.waveform_callback.write();
        switch_simulated_live_output(&engine, 44_100, 20);
        assert_eq!(engine.snapshot_metrics().status, PlaybackStatus::Loading);
        engine.pause();
        assert_eq!(engine.snapshot_metrics().status, PlaybackStatus::Paused);
        drop(pause_gate);
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(engine.snapshot_metrics().status, PlaybackStatus::Paused);

        switch_simulated_live_output(&engine, 48_000, 20);
        assert_eq!(engine.snapshot_metrics().status, PlaybackStatus::Paused);
        engine.resume();
        let mut resume_out = vec![0.0_f32; 4_800 * STEREO];
        render_frames(&engine, &mut resume_out);
        assert_eq!(engine.snapshot_metrics().status, PlaybackStatus::Playing);

        engine
            .prepare_next_with_id(
                AudioInput::File(next_wav.clone()),
                1_000,
                "wav-next".into(),
                None,
                Some("next".into()),
            )
            .unwrap();
        let cancel_next_gate = engine.inner.waveform_callback.write();
        switch_simulated_live_output(&engine, 44_100, 20);
        assert_eq!(engine.snapshot_metrics().status, PlaybackStatus::Loading);
        assert!(engine.standby_health().present);
        engine.cancel_next();
        assert!(!engine.standby_health().present);
        drop(cancel_next_gate);
        assert!(wait_for_status(
            &engine,
            PlaybackStatus::Playing,
            Duration::from_secs(3)
        ));

        let stop_gate = engine.inner.waveform_callback.write();
        switch_simulated_live_output(&engine, 48_000, 20);
        assert_eq!(engine.snapshot_metrics().status, PlaybackStatus::Loading);
        engine.stop();
        assert_eq!(engine.snapshot_metrics().status, PlaybackStatus::Stopped);
        drop(stop_gate);
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(engine.snapshot_metrics().status, PlaybackStatus::Stopped);

        let _ = std::fs::remove_file(&wav);
        let _ = std::fs::remove_file(&next_wav);
    }

    #[test]
    fn seek_ms_and_stop_wake_parked_tap_pump_immediately() {
        let engine = manually_clocked_engine();
        let tap = SourceTap::new(4_096, 2_000, "pcm".into(), None, Some("t".into()), 1, true);
        engine
            .inner
            .pipeline
            .lock()
            .gapless
            .set_active(Some(Arc::clone(&tap)));
        engine.set_active_media_id(Some("t".into()));
        engine.inner.status.store(STATUS_PAUSED, Ordering::Release);

        let parked = Arc::new(AtomicBool::new(false));
        let parked_waiter = Arc::clone(&parked);
        let tap_waiter = Arc::clone(&tap);
        let seek_waiter = std::thread::spawn(move || {
            while tap_waiter.seek_req.lock().is_none() {
                parked_waiter.store(true, Ordering::Release);
                tap_waiter.wait_pump(Duration::from_secs(2));
            }
        });
        while !parked.load(Ordering::Acquire) {
            std::thread::yield_now();
        }
        std::thread::sleep(Duration::from_millis(10));

        let seek_started = Instant::now();
        assert_eq!(engine.seek_ms(750), MediaSeekResult::Applied);
        seek_waiter.join().unwrap();
        assert!(
            seek_started.elapsed() < Duration::from_millis(250),
            "seek_ms did not wake parked pump promptly: {:?}",
            seek_started.elapsed()
        );
        assert_eq!(tap.seek_req.lock().take(), Some(750));

        let parked_stop = Arc::new(AtomicBool::new(false));
        let parked_stop_waiter = Arc::clone(&parked_stop);
        let tap_stop_waiter = Arc::clone(&tap);
        let stop_waiter = std::thread::spawn(move || {
            while !tap_stop_waiter.is_cancelled() {
                parked_stop_waiter.store(true, Ordering::Release);
                tap_stop_waiter.wait_pump(Duration::from_secs(2));
            }
        });
        while !parked_stop.load(Ordering::Acquire) {
            std::thread::yield_now();
        }
        std::thread::sleep(Duration::from_millis(10));

        let stop_started = Instant::now();
        engine.stop();
        stop_waiter.join().unwrap();
        assert!(
            stop_started.elapsed() < Duration::from_millis(250),
            "stop did not wake parked pump promptly: {:?}",
            stop_started.elapsed()
        );
        assert!(tap.is_cancelled());
    }

    #[test]
    fn headless_clock_wakes_promptly_on_status_change_without_elapsed_jump() {
        let engine = AudioEngine::new_headless();
        let wav = test_wav(&engine, "headless_wake_no_jump.wav", 2.5);
        std::thread::sleep(Duration::from_millis(40));

        let play_started = Instant::now();
        engine
            .play_source(AudioInput::File(wav.clone()), 2_500, "wav".into())
            .expect("play headless");
        assert!(wait_for_status(
            &engine,
            PlaybackStatus::Playing,
            Duration::from_secs(2)
        ));
        let wake_deadline = Instant::now() + Duration::from_millis(200);
        while engine.snapshot_metrics().raw_position_ms == 0 {
            assert!(
                Instant::now() < wake_deadline,
                "headless_clock did not wake promptly after entering Playing (elapsed {:?})",
                play_started.elapsed()
            );
            std::thread::sleep(Duration::from_millis(2));
        }

        engine.pause();
        assert_eq!(engine.snapshot_metrics().status, PlaybackStatus::Paused);
        std::thread::sleep(Duration::from_millis(20));
        let paused_pos = engine.snapshot_metrics().raw_position_ms;

        // Stay paused for 200ms while headless_clock is parked on clock_cv.
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(engine.snapshot_metrics().raw_position_ms, paused_pos);

        let resume_started = Instant::now();
        engine.resume();
        let mut resumed_pos = paused_pos;
        while resumed_pos == paused_pos {
            assert!(
                resume_started.elapsed() < Duration::from_millis(200),
                "headless_clock did not wake promptly on resume()"
            );
            std::thread::sleep(Duration::from_millis(1));
            resumed_pos = engine.snapshot_metrics().raw_position_ms;
        }
        let jump_ms = resumed_pos.saturating_sub(paused_pos);
        assert!(
            jump_ms < 100,
            "headless_clock elapsed jumped across pause ({paused_pos}ms -> {resumed_pos}ms, delta {jump_ms}ms)"
        );

        engine.stop();
        let _ = std::fs::remove_file(&wav);
    }

    #[test]
    fn silent_frames_fed_gates_idle_meter_and_viz_after_one_second() {
        let engine = manually_clocked_engine();
        let rate = engine.output_sample_rate();
        assert_eq!(engine.inner.silent_frames_fed.load(Ordering::Relaxed), 0);
        engine.inner.viz_ring.clear();

        let step_frames = 480usize;
        let mut buf = vec![0.0_f32; step_frames * STEREO];
        let mut total_fed = 0usize;
        while total_fed + step_frames < rate as usize {
            assert_eq!(render_stereo(&engine.inner, &mut buf), 0);
            total_fed += step_frames;
        }

        // The final block reaching 1s (`fed < output_rate` on entry) still feeds silence.
        engine.inner.viz_ring.clear();
        assert_eq!(render_stereo(&engine.inner, &mut buf), 0);
        total_fed += step_frames;
        assert!(total_fed >= rate as usize);
        assert_eq!(engine.inner.viz_ring.len(), step_frames * STEREO);
        assert_eq!(
            engine.inner.silent_frames_fed.load(Ordering::Relaxed),
            total_fed as u32
        );

        // Once >= 1s of silence has been fed while not playing, meter & viz_ring are gated.
        engine.inner.viz_ring.clear();
        assert_eq!(render_stereo(&engine.inner, &mut buf), 0);
        assert_eq!(
            engine.inner.viz_ring.len(),
            0,
            "idle callback past 1s silence should not push zeros to viz_ring"
        );

        // Verify saturating_add prevents u32 wraparound during multi-day idle sessions.
        engine
            .inner
            .silent_frames_fed
            .store(u32::MAX - 10, Ordering::Relaxed);
        assert_eq!(render_stereo(&engine.inner, &mut buf), 0);
        assert_eq!(
            engine.inner.silent_frames_fed.load(Ordering::Relaxed),
            u32::MAX
        );
        assert_eq!(engine.inner.viz_ring.len(), 0);

        // Active audio immediately resets silent_frames_fed to 0 and resumes viz/meter updates.
        let tap = SourceTap::new(4_096, 100, "pcm".into(), None, None, 1, true);
        tap.ring.push(&vec![0.25_f32; step_frames * STEREO]);
        engine
            .inner
            .pipeline
            .lock()
            .gapless
            .set_active(Some(Arc::clone(&tap)));
        engine.inner.status.store(STATUS_PLAYING, Ordering::Release);
        assert_eq!(render_stereo(&engine.inner, &mut buf), step_frames);
        assert_eq!(engine.inner.silent_frames_fed.load(Ordering::Relaxed), 0);
        assert_eq!(engine.inner.viz_ring.len(), step_frames * STEREO);
        let active_loud = engine.loudness();
        assert!(active_loud.true_peak_dbtp > -100.0);

        // After pausing and draining 1s of silence, telemetry resets to silence instead of freezing.
        engine.inner.status.store(STATUS_PAUSED, Ordering::Release);
        engine.inner.pipeline.lock().gapless.set_active(None);
        let mut drained = 0usize;
        while drained < rate as usize {
            assert_eq!(render_stereo(&engine.inner, &mut buf), 0);
            drained += step_frames;
        }
        let idle_loud = engine.loudness();
        assert_eq!(idle_loud.momentary_lufs, -120.0);
        assert_eq!(idle_loud.short_term_lufs, -120.0);
        assert_eq!(idle_loud.true_peak_dbtp, -120.0);

        engine.stop();
    }

    #[test]
    fn headless_clock_resets_loudness_and_viz_before_parking_on_pause() {
        let engine = manually_clocked_engine();
        engine.inner.viz_ring.clear();
        engine.inner.clock_enabled.store(true, Ordering::Release);
        engine.inner.status.store(STATUS_PAUSED, Ordering::Release);
        engine
            .inner
            .meter
            .lock()
            .process_stereo_and_publish(&vec![0.5_f32; 480 * STEREO], &engine.inner.telemetry);
        assert!(engine.loudness().true_peak_dbtp > -100.0);

        let inner_bg = Arc::clone(&engine.inner);
        let handle = std::thread::spawn(move || headless_clock(inner_bg));
        for _ in 0..100 {
            if engine.loudness().true_peak_dbtp <= -120.0 && !engine.inner.viz_ring.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let loud = engine.loudness();
        assert_eq!(loud.momentary_lufs, -120.0);
        assert_eq!(loud.short_term_lufs, -120.0);
        assert_eq!(loud.true_peak_dbtp, -120.0);
        assert!(!engine.inner.viz_ring.is_empty());

        engine.inner.shutdown.store(true, Ordering::Release);
        engine.inner.notify_clock();
        let _ = handle.join();
        engine.stop();
    }

    #[test]
    fn underrun_exceeding_one_second_still_resets_loudness_on_subsequent_pause() {
        let engine = manually_clocked_engine();
        let rate = engine.output_sample_rate();
        let step_frames = 480usize;
        let mut buf = vec![0.0_f32; step_frames * STEREO];

        let tap = SourceTap::new(4_096, 100, "pcm".into(), None, None, 1, true);
        tap.ring.push(&vec![0.5_f32; step_frames * STEREO * 4]);
        engine
            .inner
            .pipeline
            .lock()
            .gapless
            .set_active(Some(Arc::clone(&tap)));
        engine.inner.status.store(STATUS_PLAYING, Ordering::Release);
        for _ in 0..4 {
            assert_eq!(render_stereo(&engine.inner, &mut buf), step_frames);
        }
        assert!(engine.loudness().short_term_lufs > -100.0);

        let mut underrun_frames = 0usize;
        while underrun_frames < (rate as usize) + (rate as usize / 2) {
            assert_eq!(render_stereo(&engine.inner, &mut buf), 0);
            underrun_frames += step_frames;
        }
        assert!(
            engine.inner.silent_frames_fed.load(Ordering::Relaxed) >= rate,
            "underrun should push silent_frames_fed past 1s while still playing"
        );
        assert!(engine.loudness().short_term_lufs > -100.0);

        engine.inner.last_sample_bits[0].store(0.0_f32.to_bits(), Ordering::Relaxed);
        engine.inner.last_sample_bits[1].store(0.0_f32.to_bits(), Ordering::Relaxed);
        engine.inner.status.store(STATUS_PAUSED, Ordering::Release);
        assert_eq!(render_stereo(&engine.inner, &mut buf), 0);

        let idle_loud = engine.loudness();
        assert_eq!(idle_loud.momentary_lufs, -120.0);
        assert_eq!(idle_loud.short_term_lufs, -120.0);
        assert_eq!(idle_loud.true_peak_dbtp, -120.0);
        engine.stop();
    }

    #[test]
    fn active_decoder_thread_binds_pump_thread_and_wakes_immediately() {
        let engine = manually_clocked_engine();
        let wav = test_wav(&engine, "bind-pump.wav", 0.5);
        let rate = engine.output_sample_rate();
        let generation = engine.inner.generation.fetch_add(1, Ordering::AcqRel) + 1;
        let tap = SourceTap::new(
            4_096,
            500,
            "pcm".into(),
            None,
            Some("bind".into()),
            generation,
            true,
        );
        engine
            .inner
            .pipeline
            .lock()
            .gapless
            .set_active(Some(Arc::clone(&tap)));
        engine.inner.status.store(STATUS_PAUSED, Ordering::Release);

        let inner_bg = Arc::clone(&engine.inner);
        let tap_bg = Arc::clone(&tap);
        let wav_bg = wav.clone();
        let handle = std::thread::spawn(move || {
            decoder_thread(inner_bg, tap_bg, AudioInput::File(wav_bg), rate, 0);
        });
        for _ in 0..100 {
            if tap.decoder_desc.read().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(tap.decoder_desc.read().is_some());
        assert!(tap.is_pump_thread_bound());

        std::thread::sleep(Duration::from_millis(15));
        let start = Instant::now();
        tap.cancel();
        handle.join().unwrap();
        assert!(
            start.elapsed() < Duration::from_millis(250),
            "bound active decoder took {:?} to wake on cancel",
            start.elapsed()
        );
        let _ = std::fs::remove_file(&wav);
        engine.stop();
    }
}
