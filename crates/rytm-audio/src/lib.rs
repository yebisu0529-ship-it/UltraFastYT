//! `rytm-audio` — the pure-Rust audiophile audio engine for UltraFastYT / RustYouTubeMusic.
//!
//! Components:
//! * [`dsp`] — 10-band stereo peaking EQ (RBJ biquads), bass-boost shelf,
//!   Auto-Headroom, BS2B crossfeed, −14 LUFS loudness normalization, and
//!   4x oversampled True-Peak limiter.
//! * [`meter`] — real-time post-DSP / pre-volume ITU-R BS.1770-4 Momentary &
//!   Short-Term LUFS + 4x Catmull-Rom True-Peak dBTP metering.
//! * [`gapless`] — standby `SourceTap` (~613 KiB ring), 0-ms bit-exact seam
//!   splicing, and equal-power crossfading.
//! * [`fft`] — 2048-point Hann-windowed spectrum analyzer with 64 log-spaced
//!   bands for the visualizer.
//! * [`decoder`] — Symphonia + `rusty-opus` SIMD + Rubato FFT64 decoding with
//!   2 MiB HTTP Range lookahead prefetch and seamless 403/410 URL refresh.
//! * [`wasapi_excl`] — opt-in Windows WASAPI Exclusive Mode output driver with
//!   automatic Shared Mode fallback.
//! * [`engine`] — thread-safe output engine with live device switching,
//!   seeking, volume/mute/EQ/playback-rate control, SignalPath & sync clock.

pub mod decoder;
pub mod dsp;
mod endpoint;
pub mod engine;
mod eq_advice;
pub mod fft;
pub mod gapless;
pub mod meter;
pub mod mix;
pub(crate) mod time_stretch;
pub mod vocal_map;
pub mod wasapi_excl;
pub mod waveform;

pub use decoder::{DecodedSource, DecoderDescription, ResamplerKind, UrlRefreshFn};
pub use dsp::{BiquadFilter, EqProcessor};
pub use engine::{volume_to_linear_gain, AudioEngine, AudioInput, AudioMetrics};
pub use fft::SpectrumAnalyzer;
pub use gapless::{GaplessPromotion, SourceTap};
pub use meter::{LoudnessMeter, METER_TAP_LABEL};

/// Errors surfaced by the audio engine and decoders.
#[derive(Debug, thiserror::Error)]
pub enum AudioError {
    #[error("no audio output device available: {0}")]
    NoOutputDevice(String),
    #[error("audio output stream error: {0}")]
    OutputStream(String),
    #[error("unsupported input or codec: {0}")]
    Unsupported(String),
    #[error("decode error: {0}")]
    Decode(String),
    #[cfg_attr(windows, error("ffmpeg not found on PATH or %USERPROFILE%\\.raea\\bin"))]
    #[cfg_attr(not(windows), error("ffmpeg not found on PATH or in common install locations"))]
    FfmpegUnavailable,
    #[error("ffmpeg failed: {0}")]
    Ffmpeg(String),
    #[error("i/o error: {0}")]
    Io(String),
    #[error("invalid input: {0}")]
    InvalidInput(String),
    /// The requested position has no audio at or behind it.
    #[error("no audio from this position on")]
    PastEnd,
}
