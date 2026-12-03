//! Thread-safe audio output engine.
//!
//! [`AudioEngine`] owns a `cpal` output stream fed through a bounded ring
//! buffer by background decoder threads ([`DecodedSource`]), applies the DSP
//! chain ([`EqProcessor`]) and a volume/mute stage inside the real-time
//! callback, and exposes a [`SpectrumAnalyzer`] tap plus [`AudioMetrics`]
//! snapshots. When no output device is available it falls back to a silent
//! headless clock so state transitions, seeking and spectrum still work in
//! tests and headless deployments.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use parking_lot::{Condvar, Mutex, RwLock};
use rytm_core::{EqSettings, PlaybackStatus};

use crate::decoder::DecodedSource;
use crate::dsp::EqProcessor;
use crate::fft::SpectrumAnalyzer;
use crate::AudioError;

const STATUS_STOPPED: u8 = 0;
const STATUS_LOADING: u8 = 1;
const STATUS_PLAYING: u8 = 2;
const STATUS_PAUSED: u8 = 3;

/// Engine always plays interleaved stereo internally.
const STEREO: usize = 2;
/// Ring buffer capacity, in milliseconds at the output rate.
const RING_CAPACITY_MS: usize = 1_200;
/// Amount of audio buffered before a source reports `Playing`.
const PREFILL_MS: usize = 120;
/// Decoder chunk size, in milliseconds of stereo audio.
const DECODER_CHUNK_MS: usize = 10;
/// Sample rate used until a device (or the headless fallback) is set up.
const DEFAULT_RATE: u32 = 48_000;
/// Initial volume, matching `rytm_core::PlaybackSnapshot`.
const DEFAULT_VOLUME: f32 = 0.85;

#[inline]
fn f32_bits(v: f32) -> u32 {
    v.to_bits()
}

#[inline]
fn bits_f32(bits: u32) -> f32 {
    f32::from_bits(bits)
}

/// What the engine should play.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AudioInput {
    /// A local audio file (Symphonia first, ffmpeg fallback).
    File(PathBuf),
    /// A remote/streaming URL, or a `file://` URL / plain local path.
    Url(String),
}

/// A consistent snapshot of the engine state.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioMetrics {
    pub status: PlaybackStatus,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub codec_info: String,
    pub volume: f32,
    pub muted: bool,
    pub playback_rate: f32,
}

/// Bounded single-producer / single-consumer ring of interleaved samples.
///
/// The producer (decoder thread) reserves space via [`RingBuffer::wait_for_free`]
/// and pushes without blocking; the consumer (audio callback / headless clock)
/// pops without blocking and wakes the producer through the condition variable.
struct RingBuffer {
    shared: Mutex<RingShared>,
    space_cv: Condvar,
}

struct RingShared {
    buf: Vec<f32>,
    head: usize,
    len: usize,
    closed: bool,
}

impl RingBuffer {
    fn new(cap_samples: usize) -> Self {
        RingBuffer {
            shared: Mutex::new(RingShared {
                buf: vec![0.0; cap_samples],
                head: 0,
                len: 0,
                closed: false,
            }),
            space_cv: Condvar::new(),
        }
    }

    fn len(&self) -> usize {
        self.shared.lock().len
    }

    fn free(&self) -> usize {
        let g = self.shared.lock();
        g.buf.len() - g.len
    }

    /// Drop all buffered audio and reopen the ring.
    fn clear(&self) {
        let mut g = self.shared.lock();
        g.head = 0;
        g.len = 0;
        g.closed = false;
        self.space_cv.notify_all();
    }

    /// Mark the ring closed so producers stop waiting on it.
    fn close(&self) {
        let mut g = self.shared.lock();
        g.closed = true;
        self.space_cv.notify_all();
    }

    /// Push as many samples as fit. Non-blocking; the caller reserved space.
    fn push(&self, samples: &[f32]) -> usize {
        let mut g = self.shared.lock();
        if g.closed {
            return 0;
        }
        let cap = g.buf.len();
        let n = samples.len().min(cap - g.len);
        if n == 0 {
            return 0;
        }
        let tail = (g.head + g.len) % cap;
        let first = n.min(cap - tail);
        g.buf[tail..tail + first].copy_from_slice(&samples[..first]);
        let second = n - first;
        if second > 0 {
            g.buf[..second].copy_from_slice(&samples[first..first + second]);
        }
        g.len += n;
        n
    }

    /// Pop up to `out.len()` samples into `out`. Non-blocking.
    fn pop(&self, out: &mut [f32]) -> usize {
        let mut g = self.shared.lock();
        let n = out.len().min(g.len);
        if n == 0 {
            return 0;
        }
        let cap = g.buf.len();
        let first = n.min(cap - g.head);
        out[..first].copy_from_slice(&g.buf[g.head..g.head + first]);
        let second = n - first;
        if second > 0 {
            out[first..first + second].copy_from_slice(&g.buf[..second]);
        }
        g.head = (g.head + n) % cap;
        g.len -= n;
        drop(g);
        self.space_cv.notify_all();
        n
    }

    /// Block until at least `min_free` samples of space exist (or the ring
    /// closes / the timeout elapses).
    fn wait_for_free(&self, min_free: usize, timeout: Duration) {
        let mut g = self.shared.lock();
        while g.buf.len() - g.len < min_free && !g.closed {
            let _ = self.space_cv.wait_for(&mut g, timeout);
        }
    }
}

/// Playback-rate adapter sitting between the ring buffer and the output.
///
/// Consumes stereo samples from the ring and produces output frames at
/// `output_rate` while advancing the *source* position at `playback_rate`
/// through linear interpolation. Also owns the position accumulator so that
/// both the real callback and the headless clock report identical positions.
struct RateAdapter {
    rate: f64,
    frac: f64,
    prev: [f32; 2],
    cur: [f32; 2],
    started: bool,
    discontinuity: bool,
    buffered: VecDeque<f32>,
    stage: Vec<f32>,
    /// Source frames consumed since the last reset (drives `position_ms`).
    src_frames_total: f64,
}

impl RateAdapter {
    fn new() -> Self {
        RateAdapter {
            rate: 1.0,
            frac: 0.0,
            prev: [0.0; STEREO],
            cur: [0.0; STEREO],
            started: false,
            discontinuity: false,
            buffered: VecDeque::new(),
            stage: Vec::new(),
            src_frames_total: 0.0,
        }
    }

    fn set_rate(&mut self, rate: f32) {
        self.rate = f64::from(rate.clamp(0.25, 4.0));
    }

    /// Clear interpolation and buffer state (play / seek / stop).
    fn reset(&mut self) {
        self.frac = 0.0;
        self.prev = [0.0; STEREO];
        self.cur = [0.0; STEREO];
        self.started = false;
        self.discontinuity = false;
        self.buffered.clear();
        self.src_frames_total = 0.0;
    }

    /// Pull up to `out.len()/2` output frames from `ring` into `out`.
    /// Returns the number of frames actually filled (the remainder of `out`
    /// is zero-filled).
    fn pull(&mut self, ring: &RingBuffer, out: &mut [f32]) -> usize {
        let frames = out.len() / STEREO;
        if frames == 0 {
            return 0;
        }
        if self.discontinuity {
            self.started = false;
            self.discontinuity = false;
            self.frac = 0.0;
        }

        // Top up the internal queue with roughly what this call needs.
        let need_samples =
            ((frames as f64 * self.rate).ceil() as usize + 2) * STEREO;
        if self.stage.len() < 4_096 * STEREO {
            self.stage.resize(4_096 * STEREO, 0.0);
        }
        while self.buffered.len() < need_samples {
            let got = ring.pop(&mut self.stage);
            if got == 0 {
                break;
            }
            self.buffered.extend(&self.stage[..got]);
        }

        let mut w = 0;
        while w < frames {
            if !self.started {
                if self.buffered.len() < STEREO {
                    break;
                }
                let l = self.buffered.pop_front().unwrap_or(0.0);
                let r = self.buffered.pop_front().unwrap_or(0.0);
                self.prev = [l, r];
                self.cur = [l, r];
                self.started = true;
            }
            let mut ran_dry = false;
            while self.frac >= 1.0 {
                if self.buffered.len() < STEREO {
                    ran_dry = true;
                    break;
                }
                let l = self.buffered.pop_front().unwrap_or(0.0);
                let r = self.buffered.pop_front().unwrap_or(0.0);
                self.prev = self.cur;
                self.cur = [l, r];
                self.frac -= 1.0;
            }
            if ran_dry {
                break;
            }
            let t = self.frac as f32;
            out[w * STEREO] = self.prev[0] + (self.cur[0] - self.prev[0]) * t;
            out[w * STEREO + 1] = self.prev[1] + (self.cur[1] - self.prev[1]) * t;
            w += 1;
            self.frac += self.rate;
            self.src_frames_total += self.rate;
        }
        for s in &mut out[w * STEREO..] {
            *s = 0.0;
        }
        if w < frames && ring.len() == 0 {
            // Producer is gone or slow: restart cleanly next time.
            self.discontinuity = true;
        }
        w
    }
}

/// Everything shared between the API, the decoder threads, the audio callback
/// and the headless clock. All fields are `Send + Sync`.
struct Inner {
    // Real-time control surfaces.
    volume_bits: AtomicU32,
    muted: AtomicBool,
    rate_bits: AtomicU32,
    eq: RwLock<EqSettings>,
    status: AtomicU8,
    // Session state.
    generation: AtomicU64,
    seek_base_ms: AtomicU64,
    duration_hint_ms: AtomicU64,
    decoded_duration_ms: AtomicU64,
    codec_info: RwLock<String>,
    error: Mutex<Option<String>>,
    eof: AtomicBool,
    output_rate: AtomicU32,
    device_channels: AtomicU32,
    headless: AtomicBool,
    underruns: AtomicU64,
    // Buffers and DSP.
    ring: RingBuffer,
    eq_proc: Mutex<EqProcessor>,
    analyzer: Mutex<SpectrumAnalyzer>,
    adapter: Mutex<RateAdapter>,
    seek_req: Mutex<Option<u64>>,
    pump: Mutex<()>,
    pump_cv: Condvar,
    // The live cpal stream; kept alive for the lifetime of the engine.
    stream: Mutex<Option<cpal::Stream>>,
}

impl Inner {
    fn set_error(&self, msg: String) {
        *self.error.lock() = Some(msg);
    }

    fn current_position_ms(&self) -> u64 {
        let base = self.seek_base_ms.load(Ordering::Relaxed);
        let rate = self.output_rate.load(Ordering::Relaxed).max(1);
        let src_frames = self.adapter.lock().src_frames_total;
        base + (src_frames * 1000.0 / rate as f64) as u64
    }

    fn finalize_at_eof(&self, position_ms: u64) {
        if self.decoded_duration_ms.load(Ordering::Relaxed) == 0 && position_ms > 0 {
            self.decoded_duration_ms
                .store(position_ms, Ordering::Relaxed);
        }
        self.status.store(STATUS_STOPPED, Ordering::Release);
        self.pump_cv.notify_all();
    }
}

#[inline]
fn next_tpdf_lsb(rng: &mut u64) -> f64 {
    let mut draw = || {
        let mut x = *rng;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        *rng = x;
        let v = x.wrapping_mul(0x2545_F491_4F6C_DD1D);
        ((v >> 40) as f64) * (1.0 / 16_777_216.0)
    };
    draw() - draw()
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
        self[idx] = sample_f32.clamp(-1.0, 1.0);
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
        let clamped = f64::from(sample_f32.clamp(-1.0, 1.0));
        let dithered = (clamped * 32_767.0 + next_tpdf_lsb(rng)).round();
        self[idx] = dithered.clamp(-32_768.0, 32_767.0) as i16;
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
        let clamped = f64::from(sample_f32.clamp(-1.0, 1.0));
        let dithered = ((clamped * 0.5 + 0.5) * 65_535.0 + next_tpdf_lsb(rng)).round();
        self[idx] = dithered.clamp(0.0, 65_535.0) as u16;
    }
    fn silence_all(&mut self) {
        self.fill(32_768);
    }
}

/// The realtime audio callback: pull -> EQ/limiter -> spectrum tap -> volume -> TPDF dither.
fn audio_callback<S: SampleSink>(inner: &Inner, mut data: S) {
    let device_channels = (inner.device_channels.load(Ordering::Relaxed) as usize).max(1);
    let frames = data.len() / device_channels;
    if frames == 0 {
        return;
    }

    thread_local! {
        static CB_STEREO: RefCell<Vec<f32>> = const { RefCell::new(Vec::new()) };
        static CB_DITHER: std::cell::Cell<u64> = const { std::cell::Cell::new(0x9E37_79B9_7F4A_7C15) };
    }

    CB_STEREO.with(|cell| {
        let mut stereo = cell.borrow_mut();
        stereo.clear();
        stereo.resize(frames * STEREO, 0.0);

        let status = inner.status.load(Ordering::Acquire);
        let mut played = 0usize;
        if status == STATUS_PLAYING {
            let mut adapter = inner.adapter.lock();
            played = adapter.pull(&inner.ring, &mut stereo[..]);
            if played < frames && inner.ring.len() == 0 {
                inner.underruns.fetch_add(1, Ordering::Relaxed);
            }
        }

        // DSP chain over the produced portion only.
        if played > 0 {
            let eq_settings = inner.eq.read().clone();
            {
                let mut eq_proc = inner.eq_proc.lock();
                eq_proc.apply_settings(&eq_settings);
                eq_proc.process(&mut stereo[..played * STEREO]);
            }
            inner.analyzer.lock().analyze(&stereo[..played * STEREO]);
        } else {
            // Keep the visualizer decaying while paused / stopped.
            inner.analyzer.lock().analyze(&stereo[..frames * STEREO]);
        }

        // Volume / mute / final clamp + TPDF dither on active integer output.
        let volume = bits_f32(inner.volume_bits.load(Ordering::Relaxed));
        let muted = inner.muted.load(Ordering::Relaxed);
        let gain = if muted { 0.0 } else { volume };

        data.silence_all();
        if played > 0 && gain > 0.0 {
            CB_DITHER.with(|seed| {
                let mut rng = seed.get();
                match device_channels {
                    1 => {
                        for i in 0..frames {
                            let mix = (stereo[i * 2] + stereo[i * 2 + 1]) * 0.5 * gain;
                            data.write_sample(i, mix, &mut rng);
                        }
                    }
                    2 => {
                        for i in 0..frames * STEREO {
                            data.write_sample(i, stereo[i] * gain, &mut rng);
                        }
                    }
                    ch => {
                        for i in 0..frames {
                            data.write_sample(i * ch, stereo[i * 2] * gain, &mut rng);
                            data.write_sample(i * ch + 1, stereo[i * 2 + 1] * gain, &mut rng);
                        }
                    }
                }
                seed.set(rng);
            });
        }

        // Natural end of stream.
        if status == STATUS_PLAYING
            && inner.eof.load(Ordering::Acquire)
            && inner.ring.len() == 0
            && played < frames
        {
            let pos = inner.current_position_ms();
            inner.finalize_at_eof(pos);
        }
    });
}

/// Silent realtime clock used when no output device is available. Advances the
/// position exactly like the real callback would, so tests and headless runs
/// behave identically.
fn headless_clock(inner: Arc<Inner>) {
    let mut last = Instant::now();
    let mut buf: Vec<f32> = Vec::new();
    loop {
        std::thread::sleep(Duration::from_millis(5));
        let now = Instant::now();
        let elapsed = now.duration_since(last);
        last = now;
        if inner.status.load(Ordering::Acquire) != STATUS_PLAYING {
            continue;
        }
        let output_rate = inner.output_rate.load(Ordering::Relaxed).max(1) as f64;
        let rate = bits_f32(inner.rate_bits.load(Ordering::Relaxed)) as f64;
        let frames =
            ((elapsed.as_secs_f64() * output_rate * rate).ceil() as usize).clamp(1, 8_192);
        buf.clear();
        buf.resize(frames * STEREO, 0.0);
        let played = {
            let mut adapter = inner.adapter.lock();
            adapter.pull(&inner.ring, &mut buf)
        };
        if played > 0 {
            inner.analyzer.lock().analyze(&buf[..played * STEREO]);
        }
        if inner.eof.load(Ordering::Acquire) && inner.ring.len() == 0 && played < frames {
            let pos = inner.current_position_ms();
            inner.finalize_at_eof(pos);
        }
    }
}

/// Wait (with timeout) until the decoder is nudged to re-evaluate its loop.
fn wait_pump(inner: &Inner, timeout: Duration) {
    let mut guard = inner.pump.lock();
    let _ = inner.pump_cv.wait_for(&mut guard, timeout);
}

/// Background decoder: opens the source, prefills the ring and pumps it until
/// the generation changes, the stream ends, or a fatal error occurs.
fn decoder_thread(inner: Arc<Inner>, my_generation: u64, source: AudioInput) {
    let output_rate = inner.output_rate.load(Ordering::Relaxed).max(1);
    let mut source = match match &source {
        AudioInput::File(path) => DecodedSource::open_file(path, output_rate),
        AudioInput::Url(url) => DecodedSource::open_url(url, output_rate),
    } {
        Ok(src) => src,
        Err(e) => {
            tracing::warn!(error = %e, "failed to open audio source");
            inner.set_error(e.to_string());
            inner.status.store(STATUS_STOPPED, Ordering::Release);
            inner.pump_cv.notify_all();
            return;
        }
    };

    // Surface decoder-provided metadata without clobbering caller bitrate labels.
    let decoded_duration = source.duration_ms();
    if decoded_duration > 0 {
        inner
            .decoded_duration_ms
            .store(decoded_duration, Ordering::Relaxed);
    }
    let src_codec = source.codec_info().to_string();
    {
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

    let chunk = (output_rate as usize * STEREO * DECODER_CHUNK_MS / 1_000).max(STEREO * 2);
    let prefill = (output_rate as usize * STEREO * PREFILL_MS / 1_000).max(chunk);
    let mut scratch = vec![0.0_f32; chunk];
    let mut stream_done = false;

    loop {
        if inner.generation.load(Ordering::Acquire) != my_generation {
            break;
        }
        // Handle a pending seek request.
        let seek = inner.seek_req.lock().take();
        if let Some(ms) = seek {
            stream_done = false;
            inner.eof.store(false, Ordering::Release);
            if let Err(e) = source.seek_ms(ms) {
                tracing::warn!(error = %e, "seek failed");
                inner.set_error(format!("seek: {e}"));
            }
        }
        if stream_done {
            wait_pump(&inner, Duration::from_millis(50));
            continue;
        }
        let status = inner.status.load(Ordering::Acquire);
        if status != STATUS_PLAYING && status != STATUS_LOADING {
            wait_pump(&inner, Duration::from_millis(25));
            continue;
        }
        if inner.ring.free() < chunk {
            inner.ring.wait_for_free(chunk, Duration::from_millis(10));
            continue;
        }

        let read = source.read(&mut scratch);
        if inner.generation.load(Ordering::Acquire) != my_generation {
            break;
        }
        if inner.seek_req.lock().is_some() {
            // A seek arrived mid-read: drop this (stale) chunk.
            continue;
        }
        if let Some(e) = source.take_error() {
            tracing::error!(error = %e, "decoder failed");
            inner.set_error(e.to_string());
            inner.status.store(STATUS_STOPPED, Ordering::Release);
            inner.pump_cv.notify_all();
            break;
        }
        if read == 0 {
            stream_done = true;
            inner.eof.store(true, Ordering::Release);
            if status == STATUS_LOADING {
                if inner.ring.len() == 0 {
                    if inner.error.lock().is_none() {
                        inner.set_error("audio stream ended with no decodable frames".into());
                    }
                    inner.status.store(STATUS_STOPPED, Ordering::Release);
                } else {
                    inner.status.store(STATUS_PLAYING, Ordering::Release);
                }
            }
            inner.pump_cv.notify_all();
            continue;
        }
        inner.ring.push(&scratch[..read]);
        if status == STATUS_LOADING
            && (inner.ring.len() >= prefill || source.is_eof())
        {
            inner.status.store(STATUS_PLAYING, Ordering::Release);
            inner.pump_cv.notify_all();
        }
    }
}

fn format_decoder_rate_suffix(codec_str: &str, output_rate: u32) -> String {
    if let Some((left, right)) = codec_str.split_once(" -> ") {
        if let (Some(from_khz), Some(to_khz)) = (extract_khz_label(left), extract_khz_label(right)) {
            let from_num = from_khz.trim_end_matches("kHz");
            return format!("{from_num}→{to_khz} Rubato");
        }
    }
    let rate_label = extract_khz_label(codec_str)
        .unwrap_or_else(|| format_rate_khz(output_rate));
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
                    move |err: cpal::Error| {
                        tracing::error!(error = %err, "cpal stream error");
                        err_inner.set_error(format!("output stream: {err}"));
                    },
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
                    move |err: cpal::Error| {
                        tracing::error!(error = %err, "cpal stream error");
                        err_inner.set_error(format!("output stream: {err}"));
                    },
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
                    move |err: cpal::Error| {
                        tracing::error!(error = %err, "cpal stream error");
                        err_inner.set_error(format!("output stream: {err}"));
                    },
                    None,
                )
                .map_err(|e| AudioError::OutputStream(format!("{e}")))
        }
        other => Err(AudioError::OutputStream(format!(
            "unsupported output sample format: {other:?}"
        ))),
    }
}

/// Open the cpal output stream: stereo `f32` at the device rate first, then
/// the device's default sample format and configuration as a fallback.
/// `inner` rate/channels/DSP state are committed before `stream.play()`.
fn open_output_stream(
    inner: Arc<Inner>,
) -> Result<(u32, u16, cpal::Stream), AudioError> {
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .ok_or_else(|| AudioError::NoOutputDevice("no default output device".into()))?;
    let supported = device
        .default_output_config()
        .map_err(|e| AudioError::NoOutputDevice(format!("default output config: {e}")))?;
    let device_rate: u32 = supported.sample_rate();
    let default_fmt = supported.sample_format();

    let stereo_f32_cfg = cpal::StreamConfig {
        channels: STEREO as u16,
        sample_rate: device_rate,
        buffer_size: cpal::BufferSize::Default,
    };

    let (stream, rate, channels) = match build_cpal_stream(
        &device,
        stereo_f32_cfg,
        cpal::SampleFormat::F32,
        Arc::clone(&inner),
    ) {
        Ok(stream) => (stream, device_rate, STEREO as u16),
        Err(first_err) => {
            tracing::warn!(error = %first_err, "stereo f32 stream failed; falling back to device default config");
            let fallback: cpal::StreamConfig = supported.into();
            let channels = fallback.channels;
            let rate = fallback.sample_rate;
            let stream = build_cpal_stream(&device, fallback, default_fmt, Arc::clone(&inner))
                .map_err(|e| AudioError::OutputStream(format!("{first_err}; {e}")))?;
            (stream, rate, channels)
        }
    };

    inner.output_rate.store(rate, Ordering::Relaxed);
    inner.device_channels.store(channels as u32, Ordering::Relaxed);
    *inner.eq_proc.lock() = EqProcessor::new(rate);
    *inner.analyzer.lock() = SpectrumAnalyzer::new(rate);

    stream
        .play()
        .map_err(|e| AudioError::OutputStream(format!("stream.play: {e}")))?;
    Ok((rate, channels, stream))
}

/// Thread-safe, cloneable audio playback engine.
pub struct AudioEngine {
    inner: Arc<Inner>,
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
            .field("output_rate", &self.inner.output_rate.load(Ordering::Relaxed))
            .field("headless", &self.inner.headless.load(Ordering::Relaxed))
            .finish()
    }
}

impl Clone for AudioEngine {
    fn clone(&self) -> Self {
        AudioEngine {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl AudioEngine {
    /// Create the engine, opening the default output device when available and
    /// falling back to a silent headless clock otherwise.
    pub fn new() -> Self {
        let inner = Arc::new(Inner {
            volume_bits: AtomicU32::new(f32_bits(DEFAULT_VOLUME)),
            muted: AtomicBool::new(false),
            rate_bits: AtomicU32::new(f32_bits(1.0)),
            eq: RwLock::new(EqSettings::default()),
            status: AtomicU8::new(STATUS_STOPPED),
            generation: AtomicU64::new(0),
            seek_base_ms: AtomicU64::new(0),
            duration_hint_ms: AtomicU64::new(0),
            decoded_duration_ms: AtomicU64::new(0),
            codec_info: RwLock::new("Idle".to_string()),
            error: Mutex::new(None),
            eof: AtomicBool::new(false),
            output_rate: AtomicU32::new(DEFAULT_RATE),
            device_channels: AtomicU32::new(STEREO as u32),
            headless: AtomicBool::new(false),
            underruns: AtomicU64::new(0),
            ring: RingBuffer::new(
                DEFAULT_RATE as usize * STEREO * RING_CAPACITY_MS / 1_000,
            ),
            eq_proc: Mutex::new(EqProcessor::new(DEFAULT_RATE)),
            analyzer: Mutex::new(SpectrumAnalyzer::new(DEFAULT_RATE)),
            adapter: Mutex::new(RateAdapter::new()),
            seek_req: Mutex::new(None),
            pump: Mutex::new(()),
            pump_cv: Condvar::new(),
            stream: Mutex::new(None),
        });

        match open_output_stream(Arc::clone(&inner)) {
            Ok((rate, channels, stream)) => {
                *inner.stream.lock() = Some(stream);
                tracing::info!(rate, channels, "audio output opened");
            }
            Err(e) => {
                tracing::warn!(error = %e, "no audio output device; headless clock fallback");
                inner.headless.store(true, Ordering::Relaxed);
                let clock_inner = Arc::clone(&inner);
                let _ = std::thread::Builder::new()
                    .name("rytm-audio-clock".into())
                    .spawn(move || headless_clock(clock_inner));
            }
        }

        AudioEngine { inner }
    }

    /// Start playing `source`. Returns immediately; playback progress and
    /// errors are visible through [`AudioEngine::snapshot_metrics`].
    pub fn play_source(
        &self,
        source: AudioInput,
        duration_hint_ms: u64,
        codec_info: String,
    ) -> Result<(), AudioError> {
        // Cheap synchronous validation.
        let valid = match &source {
            AudioInput::File(path) => path.is_file(),
            AudioInput::Url(url) => !url.trim().is_empty(),
        };
        if !valid {
            return Err(match &source {
                AudioInput::File(path) => AudioError::InvalidInput(format!(
                    "file not found: {}",
                    path.display()
                )),
                AudioInput::Url(url) => {
                    AudioError::InvalidInput(format!("empty URL: {url:?}"))
                }
            });
        }

        let generation_id = self.inner.generation.fetch_add(1, Ordering::AcqRel) + 1;
        self.inner.ring.clear();
        self.inner.adapter.lock().reset();
        self.inner.eq_proc.lock().reset_state();
        self.inner.analyzer.lock().reset();
        self.inner.eof.store(false, Ordering::Release);
        self.inner.decoded_duration_ms.store(0, Ordering::Relaxed);
        self.inner.duration_hint_ms.store(duration_hint_ms, Ordering::Relaxed);
        self.inner.seek_base_ms.store(0, Ordering::Relaxed);
        *self.inner.codec_info.write() = if codec_info.trim().is_empty() {
            "Loading".to_string()
        } else {
            codec_info
        };
        *self.inner.error.lock() = None;
        *self.inner.seek_req.lock() = None;
        self.inner.status.store(STATUS_LOADING, Ordering::Release);
        self.inner.pump_cv.notify_all();

        let inner = Arc::clone(&self.inner);
        std::thread::Builder::new()
            .name("rytm-audio-decoder".into())
            .spawn(move || decoder_thread(inner, generation_id, source))
            .map_err(|e| AudioError::Decode(format!("spawn decoder thread: {e}")))?;
        Ok(())
    }

    /// Pause playback (position freezes, output goes silent).
    pub fn pause(&self) {
        for from in [STATUS_PLAYING, STATUS_LOADING] {
            if self
                .inner
                .status
                .compare_exchange(from, STATUS_PAUSED, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                break;
            }
        }
        self.inner.pump_cv.notify_all();
    }

    /// Resume from a pause.
    pub fn resume(&self) {
        let _ = self.inner.status.compare_exchange(
            STATUS_PAUSED,
            STATUS_PLAYING,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
        self.inner.pump_cv.notify_all();
    }

    /// Stop playback entirely and drop the current source.
    pub fn stop(&self) {
        let _ = self.inner.generation.fetch_add(1, Ordering::AcqRel) + 1;
        self.inner.ring.clear();
        self.inner.adapter.lock().reset();
        {
            let mut eq = self.inner.eq_proc.lock();
            eq.set_track_loudness_lkfs(None);
            eq.reset_state();
        }
        self.inner.analyzer.lock().reset();
        self.inner.eof.store(false, Ordering::Release);
        self.inner.decoded_duration_ms.store(0, Ordering::Relaxed);
        self.inner.duration_hint_ms.store(0, Ordering::Relaxed);
        self.inner.seek_base_ms.store(0, Ordering::Relaxed);
        *self.inner.codec_info.write() = "Idle".to_string();
        self.inner.status.store(STATUS_STOPPED, Ordering::Release);
        self.inner.pump_cv.notify_all();
    }

    /// Seek into the current source. While `Stopped` this is a no-op.
    pub fn seek_ms(&self, pos_ms: u64) {
        if self.inner.status.load(Ordering::Acquire) == STATUS_STOPPED {
            return;
        }
        *self.inner.seek_req.lock() = Some(pos_ms);
        self.inner.ring.clear();
        self.inner.adapter.lock().reset();
        self.inner.eq_proc.lock().reset_state();
        self.inner.analyzer.lock().reset();
        self.inner.eof.store(false, Ordering::Release);
        self.inner.seek_base_ms.store(pos_ms, Ordering::Relaxed);
        self.inner.pump_cv.notify_all();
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

    /// Set the playback rate (`0.25..=4.0`); affects both audio tempo and the
    /// reported position advance.
    pub fn set_playback_rate(&self, rate: f32) {
        self.inner
            .rate_bits
            .store(f32_bits(rate.clamp(0.25, 4.0)), Ordering::Relaxed);
        self.inner.adapter.lock().set_rate(rate);
    }

    /// Replace the EQ settings; applied on the next output buffer.
    pub fn set_eq(&self, eq: EqSettings) {
        *self.inner.eq.write() = eq;
    }

    /// Supply static track loudness in LKFS for the current stream (or `None`).
    pub fn set_track_loudness_lkfs(&self, lkfs: Option<f32>) {
        self.inner.eq_proc.lock().set_track_loudness_lkfs(lkfs);
    }

    /// Current EQ settings.
    pub fn eq(&self) -> EqSettings {
        self.inner.eq.read().clone()
    }

    /// Consistent snapshot of playback state.
    pub fn snapshot_metrics(&self) -> AudioMetrics {
        let inner = &self.inner;
        let status_byte = inner.status.load(Ordering::Acquire);
        let error = inner.error.lock().clone();
        let status = match (&error, status_byte) {
            (Some(msg), _) => PlaybackStatus::Error(msg.clone()),
            (None, STATUS_LOADING) => PlaybackStatus::Loading,
            (None, STATUS_PLAYING) => PlaybackStatus::Playing,
            (None, STATUS_PAUSED) => PlaybackStatus::Paused,
            _ => PlaybackStatus::Stopped,
        };
        let decoded = inner.decoded_duration_ms.load(Ordering::Relaxed);
        AudioMetrics {
            status,
            position_ms: inner.current_position_ms(),
            duration_ms: if decoded > 0 { decoded } else { inner.duration_hint_ms.load(Ordering::Relaxed) },
            codec_info: inner.codec_info.read().clone(),
            volume: bits_f32(inner.volume_bits.load(Ordering::Relaxed)),
            muted: inner.muted.load(Ordering::Relaxed),
            playback_rate: bits_f32(inner.rate_bits.load(Ordering::Relaxed)),
        }
    }

    /// Current spectrum bands and peak, both `0.0..=1.0`.
    pub fn spectrum(&self) -> (Vec<f32>, f32) {
        self.inner.analyzer.lock().spectrum()
    }

    /// The output sample rate the engine decodes for.
    pub fn output_sample_rate(&self) -> u32 {
        self.inner.output_rate.load(Ordering::Relaxed)
    }

    /// True when running on the silent headless clock (no output device).
    pub fn is_headless(&self) -> bool {
        self.inner.headless.load(Ordering::Relaxed)
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        // Invalidate decoder threads and close the ring so they exit promptly.
        let _ = self.inner.generation.fetch_add(1, Ordering::AcqRel);
        self.inner.ring.close();
        self.inner.pump_cv.notify_all();
        // Dropping the stream stops the cpal callback.
        *self.inner.stream.lock() = None;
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
        let err = engine
            .play_source(
                AudioInput::File(PathBuf::from("Z:/no/such/file.wav")),
                0,
                String::new(),
            )
            .err()
            .expect("missing file must be rejected");
        assert!(matches!(err, AudioError::InvalidInput(_)));
        let err = engine
            .play_source(AudioInput::Url(String::new()), 0, String::new())
            .err()
            .expect("empty URL must be rejected");
        assert!(matches!(err, AudioError::InvalidInput(_)));
    }

    #[test]
    fn play_pause_resume_stop_transitions() {
        let engine = AudioEngine::new();
        let path = temp_wav("engine_440_2s.wav");
        write_sine_wav(&path, 440.0, SR, 2.0).expect("write wav");

        engine
            .play_source(AudioInput::File(path.clone()), 2_000, "test-wav".into())
            .expect("play_source");
        assert!(
            wait_for_status(&engine, PlaybackStatus::Playing, Duration::from_secs(3)),
            "engine never reached Playing; metrics={:?}",
            engine.snapshot_metrics()
        );

        let metrics = engine.snapshot_metrics();
        assert_eq!(metrics.duration_ms, 2_000, "duration hint should surface");
        assert!(metrics.codec_info.contains("pcm"), "codec info: {}", metrics.codec_info);

        // Position advances while playing.
        std::thread::sleep(Duration::from_millis(150));
        let p1 = position_of(&engine);
        assert!(p1 > 0, "position did not advance (headless={})", engine.is_headless());

        // Pause freezes the position.
        engine.pause();
        assert!(
            wait_for_status(&engine, PlaybackStatus::Paused, Duration::from_secs(1)),
            "never Paused"
        );
        let p2 = position_of(&engine);
        std::thread::sleep(Duration::from_millis(150));
        let p3 = position_of(&engine);
        assert!(
            p3 <= p2 + 60,
            "position advanced while paused: {p2} -> {p3}"
        );

        // Resume continues from there.
        engine.resume();
        assert!(
            wait_for_status(&engine, PlaybackStatus::Playing, Duration::from_secs(1)),
            "never resumed"
        );
        std::thread::sleep(Duration::from_millis(150));
        assert!(position_of(&engine) > p3, "position did not advance after resume");

        // Stop resets everything.
        engine.stop();
        assert!(
            wait_for_status(&engine, PlaybackStatus::Stopped, Duration::from_secs(1)),
            "never Stopped"
        );
        let m = engine.snapshot_metrics();
        assert_eq!(m.position_ms, 0);
        assert_eq!(m.duration_ms, 0);
        assert_eq!(m.codec_info, "Idle");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn seek_moves_position_forward() {
        let engine = AudioEngine::new();
        let path = temp_wav("engine_seek_3s.wav");
        write_sine_wav(&path, 880.0, SR, 3.0).expect("write wav");
        engine
            .play_source(AudioInput::File(path.clone()), 3_000, "test-wav".into())
            .expect("play_source");
        assert!(
            wait_for_status(&engine, PlaybackStatus::Playing, Duration::from_secs(3)),
            "never reached Playing"
        );
        engine.seek_ms(1_500);
        // Allow a buffer or two of the new position to flow.
        std::thread::sleep(Duration::from_millis(120));
        let pos = position_of(&engine);
        assert!(
            (1_400..2_000).contains(&pos),
            "position after seek should be near 1500ms, got {pos}"
        );
        engine.stop();
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn playback_rate_speeds_up_position() {
        let engine = AudioEngine::new();
        let path = temp_wav("engine_rate_4s.wav");
        write_sine_wav(&path, 440.0, SR, 4.0).expect("write wav");
        engine
            .play_source(AudioInput::File(path.clone()), 4_000, "test-wav".into())
            .expect("play_source");
        assert!(
            wait_for_status(&engine, PlaybackStatus::Playing, Duration::from_secs(3)),
            "never reached Playing"
        );
        engine.set_playback_rate(1.0);
        std::thread::sleep(Duration::from_millis(60));
        let p1 = position_of(&engine);
        std::thread::sleep(Duration::from_millis(300));
        let p2 = position_of(&engine);
        let normal_delta = p2.saturating_sub(p1) as f64;

        engine.set_playback_rate(2.0);
        std::thread::sleep(Duration::from_millis(60));
        let p3 = position_of(&engine);
        std::thread::sleep(Duration::from_millis(300));
        let p4 = position_of(&engine);
        let fast_delta = p4.saturating_sub(p3) as f64;

        let ratio = fast_delta / normal_delta.max(1.0);
        assert!(
            (1.5..=3.2).contains(&ratio),
            "rate 2.0 advanced {fast_delta}ms vs {normal_delta}ms at 1.0 (ratio {ratio})"
        );
        engine.set_playback_rate(1.0);
        engine.stop();
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn engine_is_send_sync_and_cloneable() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<AudioEngine>();
        let engine = AudioEngine::new();
        let clone = engine.clone();
        clone.set_volume(0.11);
        // Clones share state.
        assert_eq!(engine.snapshot_metrics().volume, 0.11);
    }

    #[test]
    fn spectrum_tap_produces_bands() {
        let engine = AudioEngine::new();
        let path = temp_wav("engine_spectrum_1s.wav");
        write_sine_wav(&path, 4_000.0, SR, 1.0).expect("write wav");
        engine
            .play_source(AudioInput::File(path.clone()), 1_000, "test-wav".into())
            .expect("play_source");
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut peak = 0.0_f32;
        while Instant::now() < deadline {
            let (bands, p) = engine.spectrum();
            peak = peak.max(p);
            if p > 0.2 {
                // A 4 kHz tone should light up the upper-middle region.
                let argmax = bands
                    .iter()
                    .enumerate()
                    .max_by(|a, b| a.1.partial_cmp(b.1).unwrap())
                    .unwrap()
                    .0;
                let expected = crate::fft::band_index_for(4_000.0, SR);
                assert!(
                    argmax.abs_diff(expected) <= 2,
                    "spectrum peak at band {argmax}, expected ~{expected}"
                );
                engine.stop();
                let _ = std::fs::remove_file(&path);
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("spectrum never lit up (peak {peak}, headless={})", engine.is_headless());
    }
}
