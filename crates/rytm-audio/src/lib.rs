//! `rytm-audio` — the pure-Rust audiophile audio engine for RustYouTubeMusic.
//!
//! Components:
//! * [`dsp`] — 10-band stereo peaking EQ (RBJ biquads), bass-boost shelf,
//!   −14 LUFS loudness approximation and a `tanh` soft-clipping limiter.
//! * [`fft`] — 2048-point Hann-windowed spectrum analyzer with 64 log-spaced
//!   bands for the visualizer.
//! * [`decoder`] — Symphonia-based decoding of files/bytes to interleaved
//!   stereo `f32` PCM with resampling, plus an `ffmpeg` child-process fallback
//!   for WebM/Opus and streaming URLs.
//! * [`engine`] — thread-safe `cpal` output engine with a bounded ring buffer,
//!   seeking, volume/mute/EQ/playback-rate control, metrics snapshots and a
//!   headless clock fallback.

pub mod decoder;
pub mod dsp;
pub mod engine;
pub mod fft;

pub use decoder::DecodedSource;
pub use dsp::{BiquadFilter, EqProcessor};
pub use engine::{AudioEngine, AudioInput, AudioMetrics};
pub use fft::SpectrumAnalyzer;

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
    #[error("ffmpeg not found on PATH or %USERPROFILE%\\.raea\\bin")]
    FfmpegUnavailable,
    #[error("ffmpeg failed: {0}")]
    Ffmpeg(String),
    #[error("i/o error: {0}")]
    Io(String),
    #[error("invalid input: {0}")]
    InvalidInput(String),
}
