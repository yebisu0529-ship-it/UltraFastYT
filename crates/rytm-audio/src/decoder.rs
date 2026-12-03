//! Audio decoding for `rytm-audio`.
//!
//! [`DecodedSource`] turns local files, in-memory bytes or remote/streaming URLs
//! into a continuous stream of interleaved stereo `f32` PCM at the engine's
//! output sample rate:
//!
//! * Primary path: `symphonia` (MP4/AAC, MP3, FLAC, Ogg/Vorbis, WAV, MKV/WebM
//!   where supported), with a linear-interpolation resampler when the source
//!   sample rate differs from the output rate.
//! * Fallback path: an `ffmpeg` child process producing raw `f32le` stereo PCM
//!   on stdout (discovered on `PATH` or `%USERPROFILE%\.raea\bin\ffmpeg.exe`),
//!   used for codecs/container combinations Symphonia cannot decode (WebM/Opus)
//!   and for remote/streaming URLs.

use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::io::{BufReader, ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{
    Async, Fft, FixedAsync, FixedSync, Indexing, Resampler, SincInterpolationParameters,
    SincInterpolationType, WindowFunction,
};
use rusty_opus::OpusDecoder as RustyOpusDecoder;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{
    CodecType, DecoderOptions, CODEC_TYPE_AAC, CODEC_TYPE_FLAC, CODEC_TYPE_MP3, CODEC_TYPE_NULL,
    CODEC_TYPE_OPUS, CODEC_TYPE_PCM_S16BE, CODEC_TYPE_PCM_S16LE, CODEC_TYPE_PCM_S24BE,
    CODEC_TYPE_PCM_S24LE, CODEC_TYPE_PCM_S32BE, CODEC_TYPE_PCM_S32LE, CODEC_TYPE_PCM_S8,
    CODEC_TYPE_PCM_U8, CODEC_TYPE_VORBIS,
};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo};
use symphonia::core::io::{MediaSource, MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use symphonia::core::units::Time;

use crate::AudioError;

/// Human-friendly codec name; `CodecType`'s own Display is just a hex id.
fn codec_display_name(codec: CodecType) -> String {
    match codec {
        CODEC_TYPE_AAC => "aac".into(),
        CODEC_TYPE_OPUS => "opus".into(),
        CODEC_TYPE_MP3 => "mp3".into(),
        CODEC_TYPE_FLAC => "flac".into(),
        CODEC_TYPE_VORBIS => "vorbis".into(),
        CODEC_TYPE_PCM_S16LE => "pcm_s16le".into(),
        CODEC_TYPE_PCM_S16BE => "pcm_s16be".into(),
        CODEC_TYPE_PCM_S24LE => "pcm_s24le".into(),
        CODEC_TYPE_PCM_S24BE => "pcm_s24be".into(),
        CODEC_TYPE_PCM_S32LE => "pcm_s32le".into(),
        CODEC_TYPE_PCM_S32BE => "pcm_s32be".into(),
        CODEC_TYPE_PCM_U8 => "pcm_u8".into(),
        CODEC_TYPE_PCM_S8 => "pcm_s8".into(),
        other => other.to_string(),
    }
}

/// Internal block size for the ffmpeg raw PCM pump.
const FFMPEG_BLOCK_FRAMES: usize = 2_048;
/// Cap for the collected ffmpeg stderr tail used in error messages.
const FFMPEG_STDERR_CAP: usize = 4_096;
/// HTTP Range fetch chunk size (1 MiB).
const HTTP_CHUNK_SIZE: usize = 1024 * 1024;
/// Maximum cached HTTP Range chunks (32 * 1 MiB = 32 MiB).
const HTTP_MAX_CACHED_CHUNKS: usize = 32;
/// Maximum full response size buffered when an HTTP origin ignores `Range`.
const HTTP_MAX_FULL_BYTES: usize = 64 * 1024 * 1024;
/// User-Agent used for pure-Rust HTTP audio streaming.
const HTTP_AUDIO_UA: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36";

/// Seekable, bounded-cache HTTP Range `MediaSource` for Symphonia streaming.
///
/// Fetches 256 KiB byte ranges on demand so remote audio streams (fMP4/AAC, MP3,
/// FLAC, Ogg, WAV) decode and seek in pure Rust without downloading the entire
/// track upfront or requiring external `ffmpeg`.
struct HttpRangeMediaSource {
    client: reqwest::blocking::Client,
    url: String,
    pos: u64,
    total_len: Option<u64>,
    content_type: String,
    chunks: HashMap<u64, Vec<u8>>,
    chunk_order: VecDeque<u64>,
    full_body: Option<Vec<u8>>,
}

impl HttpRangeMediaSource {
    fn open(url: &str) -> Result<Self, AudioError> {
        let client = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(20))
            .user_agent(HTTP_AUDIO_UA)
            .build()
            .map_err(|e| AudioError::Io(format!("http client init: {e}")))?;

        let end = HTTP_CHUNK_SIZE as u64 - 1;
        let range_val = format!("bytes=0-{end}");

        let mut last_err = None;
        let mut resp_opt = None;
        for attempt in 0..3 {
            match client
                .get(url)
                .header(reqwest::header::RANGE, &range_val)
                .send()
            {
                Ok(r) => {
                    resp_opt = Some(r);
                    break;
                }
                Err(e) => {
                    last_err = Some(e);
                    if attempt < 2 {
                        std::thread::sleep(Duration::from_millis(100 * (attempt as u64 + 1)));
                    }
                }
            }
        }
        let mut resp = resp_opt.ok_or_else(|| {
            AudioError::Io(format!(
                "HTTP connect failed: {}",
                last_err.map(|e| e.to_string()).unwrap_or_default()
            ))
        })?;

        let status = resp.status();
        let content_type = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();

        if !status.is_success() {
            return Err(AudioError::Io(format!(
                "HTTP {} opening audio stream",
                status.as_u16()
            )));
        }

        if status == reqwest::StatusCode::PARTIAL_CONTENT {
            let content_range = resp
                .headers()
                .get(reqwest::header::CONTENT_RANGE)
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned);
            let mut total_len = content_range.as_deref().and_then(parse_content_range_total);

            let mut first_chunk = Vec::with_capacity(HTTP_CHUNK_SIZE);
            resp.read_to_end(&mut first_chunk)
                .map_err(|e| AudioError::Io(format!("read initial HTTP chunk: {e}")))?;

            if total_len.is_none() && first_chunk.len() < HTTP_CHUNK_SIZE {
                total_len = Some(first_chunk.len() as u64);
            }

            let mut chunks = HashMap::new();
            let mut chunk_order = VecDeque::new();
            chunks.insert(0, first_chunk);
            chunk_order.push_back(0);

            Ok(Self {
                client,
                url: url.to_string(),
                pos: 0,
                total_len,
                content_type,
                chunks,
                chunk_order,
                full_body: None,
            })
        } else {
            // Origin returned 200 OK instead of 206 Partial Content: buffer bounded response.
            let mut body = Vec::new();
            let mut limited = resp.take((HTTP_MAX_FULL_BYTES + 1) as u64);
            limited
                .read_to_end(&mut body)
                .map_err(|e| AudioError::Io(format!("read full HTTP audio response: {e}")))?;
            if body.len() > HTTP_MAX_FULL_BYTES {
                return Err(AudioError::Io(
                    "HTTP audio stream without Range support exceeds 64 MiB limit".into(),
                ));
            }
            let len = body.len() as u64;
            Ok(Self {
                client,
                url: url.to_string(),
                pos: 0,
                total_len: Some(len),
                content_type,
                chunks: HashMap::new(),
                chunk_order: VecDeque::new(),
                full_body: Some(body),
            })
        }
    }

    fn extension_hint(&self) -> Option<&'static str> {
        ext_hint_from_mime(&self.content_type).or_else(|| ext_hint_from_url(&self.url))
    }

    fn fetch_chunk(&mut self, chunk_idx: u64) -> std::io::Result<()> {
        if self.chunks.contains_key(&chunk_idx) {
            return Ok(());
        }
        let start = chunk_idx * HTTP_CHUNK_SIZE as u64;
        if let Some(total) = self.total_len {
            if start >= total {
                return Ok(());
            }
        }
        let end = match self.total_len {
            Some(total) => (start + HTTP_CHUNK_SIZE as u64 - 1).min(total - 1),
            None => start + HTTP_CHUNK_SIZE as u64 - 1,
        };
        let range_header = format!("bytes={start}-{end}");

        let mut last_err: Option<std::io::Error> = None;
        for attempt in 0..3 {
            let mut resp = match self
                .client
                .get(&self.url)
                .header(reqwest::header::RANGE, &range_header)
                .send()
            {
                Ok(r) => r,
                Err(e) => {
                    last_err = Some(std::io::Error::new(ErrorKind::Other, e.to_string()));
                    if attempt < 2 {
                        std::thread::sleep(Duration::from_millis(100 * (attempt as u64 + 1)));
                    }
                    continue;
                }
            };

            let status = resp.status();
            if status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
                if let Some(total) = resp
                    .headers()
                    .get(reqwest::header::CONTENT_RANGE)
                    .and_then(|v| v.to_str().ok())
                    .and_then(parse_content_range_total)
                {
                    self.total_len = Some(total);
                }
                return Ok(());
            }
            if !status.is_success() {
                return Err(std::io::Error::new(
                    ErrorKind::Other,
                    format!("HTTP {} reading range {range_header}", status.as_u16()),
                ));
            }
            if status == reqwest::StatusCode::PARTIAL_CONTENT {
                if self.total_len.is_none() {
                    if let Some(total) = resp
                        .headers()
                        .get(reqwest::header::CONTENT_RANGE)
                        .and_then(|v| v.to_str().ok())
                        .and_then(parse_content_range_total)
                    {
                        self.total_len = Some(total);
                    }
                }
                let mut data = Vec::with_capacity(HTTP_CHUNK_SIZE);
                match resp.read_to_end(&mut data) {
                    Ok(_) => {
                        if self.total_len.is_none() && data.len() < HTTP_CHUNK_SIZE {
                            self.total_len = Some(start + data.len() as u64);
                        }
                        self.insert_chunk(chunk_idx, data);
                        return Ok(());
                    }
                    Err(e) => {
                        last_err = Some(e);
                        if attempt < 2 {
                            std::thread::sleep(Duration::from_millis(100 * (attempt as u64 + 1)));
                        }
                    }
                }
            } else {
                // Unexpected 200 OK during range read: take full body if small enough.
                let mut body = Vec::new();
                resp.take((HTTP_MAX_FULL_BYTES + 1) as u64)
                    .read_to_end(&mut body)?;
                if body.len() > HTTP_MAX_FULL_BYTES {
                    return Err(std::io::Error::new(
                        ErrorKind::Other,
                        "HTTP stream exceeded 64 MiB fallback limit",
                    ));
                }
                self.total_len = Some(body.len() as u64);
                self.full_body = Some(body);
                return Ok(());
            }
        }
        Err(last_err.unwrap_or_else(|| std::io::Error::new(ErrorKind::Other, "range read failed")))
    }

    fn insert_chunk(&mut self, idx: u64, data: Vec<u8>) {
        if self.chunks.contains_key(&idx) {
            return;
        }
        if self.chunks.len() >= HTTP_MAX_CACHED_CHUNKS {
            if let Some(evicted) = self.chunk_order.pop_front() {
                self.chunks.remove(&evicted);
            }
        }
        self.chunks.insert(idx, data);
        self.chunk_order.push_back(idx);
    }
}

impl Read for HttpRangeMediaSource {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        if let Some(full) = &self.full_body {
            let total = full.len() as u64;
            if self.pos >= total {
                return Ok(0);
            }
            let start = self.pos as usize;
            let n = buf.len().min(full.len() - start);
            buf[..n].copy_from_slice(&full[start..start + n]);
            self.pos += n as u64;
            return Ok(n);
        }

        if let Some(total) = self.total_len {
            if self.pos >= total {
                return Ok(0);
            }
        }

        let chunk_idx = self.pos / HTTP_CHUNK_SIZE as u64;
        let offset = (self.pos % HTTP_CHUNK_SIZE as u64) as usize;
        self.fetch_chunk(chunk_idx)?;

        if let Some(full) = &self.full_body {
            let start = self.pos as usize;
            if start >= full.len() {
                return Ok(0);
            }
            let n = buf.len().min(full.len() - start);
            buf[..n].copy_from_slice(&full[start..start + n]);
            self.pos += n as u64;
            return Ok(n);
        }

        let Some(chunk) = self.chunks.get(&chunk_idx) else {
            return Ok(0);
        };
        if offset >= chunk.len() {
            return Ok(0);
        }
        let n = buf.len().min(chunk.len() - offset);
        buf[..n].copy_from_slice(&chunk[offset..offset + n]);
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for HttpRangeMediaSource {
    fn seek(&mut self, style: SeekFrom) -> std::io::Result<u64> {
        let new_pos: Option<u64> = match style {
            SeekFrom::Start(p) => Some(p),
            SeekFrom::Current(off) => {
                if off >= 0 {
                    self.pos.checked_add(off as u64)
                } else {
                    self.pos.checked_sub(off.unsigned_abs())
                }
            }
            SeekFrom::End(off) => {
                let total = self.total_len.ok_or_else(|| {
                    std::io::Error::new(
                        ErrorKind::Unsupported,
                        "cannot SeekFrom::End on stream with unknown length",
                    )
                })?;
                if off >= 0 {
                    total.checked_add(off as u64)
                } else {
                    total.checked_sub(off.unsigned_abs())
                }
            }
        };
        let target = new_pos.ok_or_else(|| {
            std::io::Error::new(ErrorKind::InvalidInput, "seek position overflow or negative")
        })?;
        self.pos = target;
        Ok(target)
    }
}

impl MediaSource for HttpRangeMediaSource {
    fn is_seekable(&self) -> bool {
        self.total_len.is_some()
    }

    fn byte_len(&self) -> Option<u64> {
        self.total_len
    }
}

fn parse_content_range_total(header: &str) -> Option<u64> {
    let (_, total_part) = header.trim().split_once('/')?;
    let total_part = total_part.trim();
    if total_part == "*" {
        return None;
    }
    total_part.parse::<u64>().ok()
}

fn ext_hint_from_mime(mime: &str) -> Option<&'static str> {
    let lower = mime.to_ascii_lowercase();
    if lower.contains("mp4") || lower.contains("m4a") || lower.contains("aac") {
        Some("m4a")
    } else if lower.contains("mpeg") || lower.contains("mp3") {
        Some("mp3")
    } else if lower.contains("ogg") || lower.contains("vorbis") {
        Some("ogg")
    } else if lower.contains("flac") {
        Some("flac")
    } else if lower.contains("wav") || lower.contains("wave") {
        Some("wav")
    } else if lower.contains("webm") || lower.contains("matroska") {
        Some("webm")
    } else {
        None
    }
}

fn ext_hint_from_url(url: &str) -> Option<&'static str> {
    let query = url.split_once('?')?.1;
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == "mime" {
                let decoded = v.replace("%2F", "/").replace("%2f", "/");
                if let Some(ext) = ext_hint_from_mime(&decoded) {
                    return Some(ext);
                }
            }
        }
    }
    None
}

/// Streaming stereo audiophile resampler (`from` Hz -> `to` Hz) powered by
/// `rubato` 64-bit FFT / Windowed-Sinc resampling.
///
/// When `from == to`, operates in bit-exact pass-through mode with zero
/// latency and zero sample modification. When sample rates differ (e.g.
/// `44.1 kHz` -> `48 kHz`), uses 64-bit `BlackmanHarris2` FFT resampling
/// (`rubato::Fft<f64>`) with startup-delay trimming and proper EOF flushing.
pub(crate) struct HiFiResampler {
    mode: ResamplerMode,
    in_queue: VecDeque<f32>,
    out_queue: VecDeque<f32>,
}

enum ResamplerMode {
    PassThrough,
    Rubato {
        resampler: Box<dyn Resampler<f64>>,
        chunk_in: usize,
        in_f64: Vec<f64>,
        out_f64: Vec<f64>,
        delay_remaining: usize,
        ratio: f64,
        input_frames_total: u64,
        emitted_frames_total: u64,
        finished: bool,
    },
}

impl fmt::Debug for HiFiResampler {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HiFiResampler")
            .field("passthrough", &self.is_passthrough())
            .field("in_frames", &(self.in_queue.len() / 2))
            .field("out_frames", &(self.out_queue.len() / 2))
            .finish()
    }
}

impl HiFiResampler {
    pub(crate) fn new(from: u32, to: u32) -> Self {
        let (from, to) = (from.max(1), to.max(1));
        if from == to {
            return Self {
                mode: ResamplerMode::PassThrough,
                in_queue: VecDeque::new(),
                out_queue: VecDeque::with_capacity(8_192),
            };
        }

        let ratio = f64::from(to) / f64::from(from);
        let resampler: Box<dyn Resampler<f64>> =
            match Fft::<f64>::new(from as usize, to as usize, 1024, 2, FixedSync::Input) {
                Ok(fft) => Box::new(fft),
                Err(_) => {
                    let params = SincInterpolationParameters {
                        sinc_len: 256,
                        f_cutoff: Some(0.95),
                        interpolation: SincInterpolationType::Cubic,
                        oversampling_factor: 256,
                        window: WindowFunction::BlackmanHarris2,
                    };
                    let sinc = Async::<f64>::new_sinc(ratio, 1.0, &params, 1024, 2, FixedAsync::Input)
                        .expect("valid Sinc resampler parameters");
                    Box::new(sinc)
                }
            };

        let chunk_in = resampler.input_frames_next().max(1);
        let max_out = resampler.output_frames_max().max(chunk_in);
        let delay_remaining = resampler.output_delay();

        Self {
            mode: ResamplerMode::Rubato {
                resampler,
                chunk_in,
                in_f64: vec![0.0_f64; chunk_in * 2],
                out_f64: vec![0.0_f64; max_out * 2],
                delay_remaining,
                ratio,
                input_frames_total: 0,
                emitted_frames_total: 0,
                finished: false,
            },
            in_queue: VecDeque::with_capacity(chunk_in * 4),
            out_queue: VecDeque::with_capacity(max_out * 4),
        }
    }

    pub(crate) fn is_passthrough(&self) -> bool {
        matches!(self.mode, ResamplerMode::PassThrough)
    }

    /// Queue interleaved stereo frames at the input rate.
    pub(crate) fn push(&mut self, stereo: &[f32]) {
        if stereo.is_empty() {
            return;
        }
        let even_samples = stereo.len() & !1;
        if even_samples == 0 {
            return;
        }
        match &mut self.mode {
            ResamplerMode::PassThrough => {
                self.out_queue.extend(stereo[..even_samples].iter().copied());
            }
            ResamplerMode::Rubato {
                input_frames_total, ..
            } => {
                self.in_queue.extend(stereo[..even_samples].iter().copied());
                *input_frames_total += (even_samples / 2) as u64;
                self.drain_full_chunks();
            }
        }
    }

    fn drain_full_chunks(&mut self) {
        self.process_chunks_inner(false);
    }

    fn push_out_frames(
        out_queue: &mut VecDeque<f32>,
        delay_remaining: &mut usize,
        emitted_frames_total: &mut u64,
        buf_out: &[f64],
        out_frames: usize,
        cap_limit: Option<u64>,
    ) {
        let skip = out_frames.min(*delay_remaining);
        *delay_remaining -= skip;
        let mut take = out_frames.saturating_sub(skip);
        if let Some(limit) = cap_limit {
            take = take.min(limit.saturating_sub(*emitted_frames_total) as usize);
        }
        for f in skip..(skip + take) {
            out_queue.push_back(buf_out[f * 2] as f32);
            out_queue.push_back(buf_out[f * 2 + 1] as f32);
        }
        *emitted_frames_total += take as u64;
    }

    fn process_chunks_inner(&mut self, flush: bool) {
        let ResamplerMode::Rubato {
            resampler,
            chunk_in,
            in_f64,
            out_f64,
            delay_remaining,
            ratio,
            input_frames_total,
            emitted_frames_total,
            finished,
        } = &mut self.mode
        else {
            return;
        };

        loop {
            *chunk_in = resampler.input_frames_next().max(1);
            let need_samples = *chunk_in * 2;
            if self.in_queue.len() < need_samples {
                break;
            }
            if in_f64.len() < need_samples {
                in_f64.resize(need_samples, 0.0);
            }
            for dst in in_f64[..need_samples].iter_mut() {
                *dst = f64::from(self.in_queue.pop_front().unwrap_or(0.0));
            }
            let max_out = resampler.output_frames_max().max(1);
            if out_f64.len() < max_out * 2 {
                out_f64.resize(max_out * 2, 0.0);
            }
            let Ok(in_ad) = InterleavedSlice::new(&in_f64[..need_samples], 2, *chunk_in) else {
                break;
            };
            let Ok(mut out_ad) = InterleavedSlice::new_mut(&mut out_f64[..max_out * 2], 2, max_out) else {
                break;
            };
            if let Ok((_used, produced)) = resampler.process_into_buffer(&in_ad, &mut out_ad, None) {
                Self::push_out_frames(
                    &mut self.out_queue,
                    delay_remaining,
                    emitted_frames_total,
                    &out_f64[..],
                    produced,
                    None,
                );
            } else {
                break;
            }
        }

        if !flush || *finished {
            return;
        }
        *finished = true;

        let expected_total = (*input_frames_total as f64 * *ratio).round() as u64;
        let rem_frames = self.in_queue.len() / 2;
        if rem_frames > 0 {
            *chunk_in = resampler.input_frames_next().max(rem_frames);
            let need_samples = *chunk_in * 2;
            in_f64.resize(need_samples, 0.0);
            in_f64.fill(0.0);
            for dst in in_f64[..rem_frames * 2].iter_mut() {
                *dst = f64::from(self.in_queue.pop_front().unwrap_or(0.0));
            }
            let max_out = resampler.output_frames_max().max(1);
            if out_f64.len() < max_out * 2 {
                out_f64.resize(max_out * 2, 0.0);
            }
            let indexing = Indexing {
                partial_len: Some(rem_frames),
                ..Default::default()
            };
            if let (Ok(in_ad), Ok(mut out_ad)) = (
                InterleavedSlice::new(&in_f64[..need_samples], 2, *chunk_in),
                InterleavedSlice::new_mut(&mut out_f64[..max_out * 2], 2, max_out),
            ) {
                if let Ok((_, produced)) =
                    resampler.process_into_buffer(&in_ad, &mut out_ad, Some(&indexing))
                {
                    Self::push_out_frames(
                        &mut self.out_queue,
                        delay_remaining,
                        emitted_frames_total,
                        &out_f64[..],
                        produced,
                        Some(expected_total),
                    );
                }
            }
        }

        for _ in 0..8 {
            if *emitted_frames_total >= expected_total {
                break;
            }
            *chunk_in = resampler.input_frames_next().max(1);
            let need_samples = *chunk_in * 2;
            in_f64.resize(need_samples, 0.0);
            in_f64.fill(0.0);
            let max_out = resampler.output_frames_max().max(1);
            if out_f64.len() < max_out * 2 {
                out_f64.resize(max_out * 2, 0.0);
            }
            let indexing = Indexing {
                partial_len: Some(0),
                ..Default::default()
            };
            if let (Ok(in_ad), Ok(mut out_ad)) = (
                InterleavedSlice::new(&in_f64[..need_samples], 2, *chunk_in),
                InterleavedSlice::new_mut(&mut out_f64[..max_out * 2], 2, max_out),
            ) {
                if let Ok((_, produced)) =
                    resampler.process_into_buffer(&in_ad, &mut out_ad, Some(&indexing))
                {
                    if produced == 0 {
                        break;
                    }
                    Self::push_out_frames(
                        &mut self.out_queue,
                        delay_remaining,
                        emitted_frames_total,
                        &out_f64[..],
                        produced,
                        Some(expected_total),
                    );
                } else {
                    break;
                }
            } else {
                break;
            }
        }
    }

    /// Flush remaining buffered input and filter tail at end of stream.
    pub(crate) fn finish(&mut self) {
        self.process_chunks_inner(true);
    }

    pub(crate) fn has_ready_output(&self) -> bool {
        self.out_queue.len() >= 2
    }

    /// Number of source + output frames still queued.
    pub(crate) fn queued_frames(&self) -> usize {
        self.in_queue.len() / 2 + self.out_queue.len() / 2
    }

    /// Clear all state (seek / restart).
    pub(crate) fn reset(&mut self) {
        self.in_queue.clear();
        self.out_queue.clear();
        if let ResamplerMode::Rubato {
            resampler,
            chunk_in,
            delay_remaining,
            input_frames_total,
            emitted_frames_total,
            finished,
            ..
        } = &mut self.mode
        {
            resampler.reset();
            *chunk_in = resampler.input_frames_next().max(1);
            *delay_remaining = resampler.output_delay();
            *input_frames_total = 0;
            *emitted_frames_total = 0;
            *finished = false;
        }
    }

    /// Write up to `out.len()` interleaved stereo samples at the output rate.
    pub(crate) fn pull(&mut self, out: &mut [f32]) -> usize {
        let pairs = out.len() / 2;
        if pairs == 0 {
            return 0;
        }
        let avail_pairs = self.out_queue.len() / 2;
        let take_samples = pairs.min(avail_pairs) * 2;
        for dst in out[..take_samples].iter_mut() {
            *dst = self.out_queue.pop_front().unwrap_or(0.0);
        }
        take_samples
    }
}

/// Parse an RFC 7845 `OpusHead` extradata header returning
/// `(channels, pre_skip_samples, output_gain_linear)`.
pub(crate) fn parse_opus_head(extra: &[u8]) -> Option<(usize, usize, f32)> {
    if extra.len() < 19 || &extra[0..8] != b"OpusHead" {
        return None;
    }
    let channels = usize::from(extra[9]).clamp(1, 2);
    let pre_skip = usize::from(u16::from_le_bytes([extra[10], extra[11]]));
    let gain_q78 = i16::from_le_bytes([extra[16], extra[17]]);
    let gain_linear = if gain_q78 == 0 {
        1.0
    } else {
        10f32.powf(f32::from(gain_q78) / 5_120.0)
    };
    Some((channels, pre_skip, gain_linear))
}

enum PacketDecoder {
    Symphonia {
        decoder: Box<dyn symphonia::core::codecs::Decoder>,
        sbuf: Option<SampleBuffer<f32>>,
        sbuf_channels: usize,
        sbuf_rate: u32,
    },
    Opus {
        decoder: RustyOpusDecoder,
        pcm: Vec<f32>,
        channels: usize,
        pre_skip_initial: usize,
        pre_skip_remaining: usize,
        output_gain_linear: f32,
    },
}

/// A decoded symphonia container stream (with native pure-Rust SIMD Opus via
/// `rusty-opus` whenever a WebM/Ogg track carries `CODEC_TYPE_OPUS`).
struct SymphoniaSource {
    format: Box<dyn FormatReader>,
    decoder: PacketDecoder,
    track_id: u32,
    source_rate: u32,
    codec_name: String,
    duration_ms: u64,
    eof: bool,
}

impl SymphoniaSource {
    /// Probe and open `path` with symphonia.
    fn try_open(path: &Path, target_rate: u32) -> Result<Self, AudioError> {
        let file = std::fs::File::open(path).map_err(|e| AudioError::Io(format!("open {}: {e}", path.display())))?;
        let ext = path.extension().and_then(|e| e.to_str());
        Self::open_mss(Box::new(file), ext, target_rate)
    }

    /// Probe and open in-memory bytes with symphonia.
    fn try_open_bytes(bytes: Vec<u8>, target_rate: u32) -> Result<Self, AudioError> {
        Self::open_mss(Box::new(std::io::Cursor::new(bytes)), None, target_rate)
    }

    fn open_mss(
        source: Box<dyn MediaSource>,
        ext_hint: Option<&str>,
        _target_rate: u32,
    ) -> Result<Self, AudioError> {
        let mut hint = Hint::new();
        if let Some(ext) = ext_hint {
            if !ext.trim().is_empty() {
                hint.with_extension(ext);
            }
        }
        let mss = MediaSourceStream::new(source, MediaSourceStreamOptions::default());
        let probed = symphonia::default::get_probe()
            .format(&hint, mss, &FormatOptions::default(), &MetadataOptions::default())
            .map_err(map_symphonia("probe"))?;
        let format = probed.format;

        let track = format
            .tracks()
            .iter()
            .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
            .cloned()
            .ok_or_else(|| AudioError::Unsupported("no decodable audio track".into()))?;

        let cp = &track.codec_params;
        let codec_name = codec_display_name(cp.codec);

        let (source_rate, decoder) = if cp.codec == CODEC_TYPE_OPUS {
            let head = cp.extra_data.as_deref().and_then(parse_opus_head);
            let channels = head
                .map(|(ch, _, _)| ch)
                .or_else(|| cp.channels.map(|c| c.count()))
                .unwrap_or(2)
                .clamp(1, 2);
            let pre_skip = head
                .map(|(_, ps, _)| ps)
                .or_else(|| cp.delay.map(|d| d as usize))
                .unwrap_or(0);
            let gain_linear = head.map(|(_, _, g)| g).unwrap_or(1.0);
            let opus = RustyOpusDecoder::new(48_000, channels)
                .map_err(|e| AudioError::Decode(format!("opus init: {e}")))?;
            (
                48_000,
                PacketDecoder::Opus {
                    decoder: opus,
                    pcm: vec![0.0_f32; 5_760 * channels],
                    channels,
                    pre_skip_initial: pre_skip,
                    pre_skip_remaining: pre_skip,
                    output_gain_linear: gain_linear,
                },
            )
        } else {
            let source_rate = cp.sample_rate.ok_or_else(|| {
                AudioError::Unsupported(format!("codec {codec_name} reports no sample rate"))
            })?;
            if cp.channels.is_none() {
                return Err(AudioError::Unsupported(format!(
                    "codec {codec_name} reports no channel count"
                )));
            }
            let dec = symphonia::default::get_codecs()
                .make(&track.codec_params, &DecoderOptions::default())
                .map_err(map_symphonia("codec init"))?;
            (
                source_rate,
                PacketDecoder::Symphonia {
                    decoder: dec,
                    sbuf: None,
                    sbuf_channels: 0,
                    sbuf_rate: 0,
                },
            )
        };

        // Estimate the duration from frame count + time base when the container
        // provides both.
        let duration_ms = match (cp.n_frames, cp.time_base) {
            (Some(frames), Some(tb)) => {
                (frames as u128 * u128::from(tb.numer) * 1_000 / u128::from(tb.denom)) as u64
            }
            _ => 0,
        };

        Ok(SymphoniaSource {
            format,
            decoder,
            track_id: track.id,
            source_rate,
            codec_name,
            duration_ms,
            eof: false,
        })
    }

    /// Decode the next packet into `out` (interleaved stereo, source rate).
    /// Returns `true` when the stream ended.
    fn decode_next(&mut self, out: &mut Vec<f32>) -> Result<bool, AudioError> {
        loop {
            if self.eof {
                return Ok(true);
            }
            let packet = match self.format.next_packet() {
                Ok(p) => p,
                Err(SymphoniaError::IoError(io_err))
                    if io_err.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    self.eof = true;
                    return Ok(true);
                }
                Err(e) => return Err(map_symphonia("read packet")(e)),
            };
            if packet.track_id() != self.track_id {
                continue; // skip other tracks (e.g. album art)
            }

            match &mut self.decoder {
                PacketDecoder::Opus {
                    decoder,
                    pcm,
                    channels,
                    pre_skip_remaining,
                    output_gain_linear,
                    ..
                } => {
                    if packet.data.is_empty() {
                        continue;
                    }
                    let need = 5_760 * *channels;
                    if pcm.len() < need {
                        pcm.resize(need, 0.0);
                    }
                    let frames = decoder
                        .decode(&packet.data, 5_760, pcm)
                        .map_err(|e| AudioError::Decode(format!("opus decode: {e}")))?;
                    let skip = frames.min(*pre_skip_remaining);
                    *pre_skip_remaining -= skip;
                    if skip >= frames {
                        continue;
                    }
                    let gain = *output_gain_linear;
                    let apply_gain = (gain - 1.0).abs() > 1e-6;
                    let ch = *channels;
                    out.reserve((frames - skip) * 2);
                    if ch == 1 {
                        for f in skip..frames {
                            let v = if apply_gain { pcm[f] * gain } else { pcm[f] };
                            out.push(v);
                            out.push(v);
                        }
                    } else if apply_gain {
                        for &s in &pcm[skip * 2..frames * 2] {
                            out.push(s * gain);
                        }
                    } else {
                        out.extend_from_slice(&pcm[skip * 2..frames * 2]);
                    }
                    return Ok(false);
                }
                PacketDecoder::Symphonia {
                    decoder,
                    sbuf,
                    sbuf_channels,
                    sbuf_rate,
                } => {
                    let decoded = match decoder.decode(&packet) {
                        Ok(d) => d,
                        Err(SymphoniaError::ResetRequired) => {
                            decoder.reset();
                            continue;
                        }
                        Err(e) => return Err(map_symphonia("decode")(e)),
                    };

                    let spec = *decoded.spec();
                    let channels = spec.channels.count();
                    let frames = decoded.frames() as usize;
                    if frames == 0 || channels == 0 {
                        continue;
                    }
                    let need_samples = frames.saturating_mul(channels);
                    let realloc = match sbuf {
                        None => true,
                        Some(sb) => {
                            sb.capacity() < need_samples
                                || *sbuf_channels != channels
                                || *sbuf_rate != spec.rate
                        }
                    };
                    if realloc {
                        *sbuf = Some(SampleBuffer::<f32>::new(
                            (need_samples as u64).max(16_384),
                            spec,
                        ));
                        *sbuf_channels = channels;
                        *sbuf_rate = spec.rate;
                    }
                    let buf = sbuf.as_mut().expect("allocated SampleBuffer");
                    buf.copy_interleaved_ref(decoded);
                    let samples = &buf.samples()[..frames * channels];

                    // Downmix / expand to interleaved stereo.
                    out.reserve(frames * 2);
                    match channels {
                        1 => {
                            for f in 0..frames {
                                let v = samples[f];
                                out.push(v);
                                out.push(v);
                            }
                        }
                        2 => out.extend_from_slice(samples),
                        n => {
                            let half = n / 2;
                            for f in 0..frames {
                                let base = f * n;
                                let l = samples[base..base + half].iter().sum::<f32>() / half as f32;
                                let r =
                                    samples[base + half..base + n].iter().sum::<f32>() / (n - half) as f32;
                                out.push(l);
                                out.push(r);
                            }
                        }
                    }
                    return Ok(false);
                }
            }
        }
    }

    fn seek_ms(&mut self, ms: u64) -> Result<(), AudioError> {
        let time = Time::from(ms as f64 / 1000.0);
        self.format
            .seek(SeekMode::Coarse, SeekTo::Time { time, track_id: Some(self.track_id) })
            .map_err(map_symphonia("seek"))?;
        match &mut self.decoder {
            PacketDecoder::Symphonia { decoder, .. } => decoder.reset(),
            PacketDecoder::Opus {
                decoder,
                channels,
                pre_skip_initial,
                pre_skip_remaining,
                ..
            } => {
                *decoder = RustyOpusDecoder::new(48_000, *channels)
                    .map_err(|e| AudioError::Decode(format!("opus reinit on seek: {e}")))?;
                *pre_skip_remaining = if ms == 0 { *pre_skip_initial } else { 0 };
            }
        }
        self.eof = false;
        Ok(())
    }
}

/// An `ffmpeg` child-process PCM source (`f32le` stereo at the target rate).
struct FfmpegPcmSource {
    child: Option<Child>,
    stdout: Option<BufReader<ChildStdout>>,
    pump_stop: Arc<std::sync::atomic::AtomicBool>,
    byte_scratch: Vec<u8>,
    sample_scratch: Vec<f32>,
    target_rate: u32,
    input_desc: String,
    piped_url: bool,
    stderr_tail: Arc<Mutex<String>>,
    total_bytes_read: u64,
    eof: bool,
}

/// A freshly spawned ffmpeg process with its PCM stdout and stderr capture.
struct SpawnedFfmpeg {
    child: Child,
    stdout: BufReader<ChildStdout>,
    stderr_tail: Arc<Mutex<String>>,
    pump_stop: Arc<std::sync::atomic::AtomicBool>,
}

/// Spawn ffmpeg for `input` (a path or URL) producing `f32le` stereo at
/// `target_rate` on stdout. When `piped_url` is true, Rust fetches the URL via
/// `reqwest::blocking` and streams it into `ffmpeg -i pipe:0` so `ffmpeg` builds
/// without `http`/`https` protocol support still decode supported containers.
fn spawn_ffmpeg(
    input: &str,
    target_rate: u32,
    ss_ms: Option<u64>,
    piped_url: bool,
) -> Result<SpawnedFfmpeg, AudioError> {
    let exe = FfmpegPcmSource::find_ffmpeg().ok_or(AudioError::FfmpegUnavailable)?;
    let mut cmd = Command::new(&exe);
    cmd.arg("-hide_banner")
        .arg("-loglevel")
        .arg("error")
        .arg("-nostdin");
    if !piped_url {
        if let Some(ms) = ss_ms {
            cmd.arg("-ss").arg(format!("{:.3}", ms as f64 / 1000.0));
        }
        cmd.arg("-i").arg(input);
    } else {
        cmd.arg("-i").arg("pipe:0");
        if let Some(ms) = ss_ms {
            cmd.arg("-ss").arg(format!("{:.3}", ms as f64 / 1000.0));
        }
    }
    cmd.arg("-vn")
        .arg("-sn")
        .arg("-dn")
        .arg("-f")
        .arg("f32le")
        .arg("-ac")
        .arg("2")
        .arg("-ar")
        .arg(target_rate.to_string())
        .arg("pipe:1")
        .stdin(if piped_url { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| AudioError::Ffmpeg(format!("spawn ffmpeg: {e}")))?;
    let stdout = child.stdout.take().expect("ffmpeg stdout is piped");
    let stderr = child.stderr.take().expect("ffmpeg stderr is piped");
    let stdin = child.stdin.take();

    // Drain stderr on a side thread so the pipe never blocks the decoder,
    // keeping a small tail for error messages.
    let stderr_tail: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
    let tail_handle = Arc::clone(&stderr_tail);
    std::thread::Builder::new()
        .name("ffmpeg-stderr".into())
        .spawn(move || {
            let mut buf = [0_u8; 512];
            let mut reader = std::io::BufReader::new(stderr);
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let mut tail = tail_handle.lock().unwrap_or_else(|p| p.into_inner());
                        let chunk = String::from_utf8_lossy(&buf[..n]);
                        tail.push_str(&chunk);
                        let len = tail.len();
                        if len > FFMPEG_STDERR_CAP {
                            tail.drain(0..len - FFMPEG_STDERR_CAP);
                        }
                    }
                }
            }
        })
        .map_err(|e| AudioError::Ffmpeg(format!("stderr thread: {e}")))?;

    let pump_stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    if piped_url {
        if let Some(mut stdin_pipe) = stdin {
            let url_copy = input.to_string();
            let stop_flag = Arc::clone(&pump_stop);
            let tail_for_http = Arc::clone(&stderr_tail);
            std::thread::Builder::new()
                .name("ffmpeg-http-pump".into())
                .spawn(move || {
                    let client = reqwest::blocking::Client::builder()
                        .timeout(Duration::from_secs(30))
                        .user_agent(HTTP_AUDIO_UA)
                        .build();
                    let resp = client.and_then(|c| c.get(&url_copy).send());
                    match resp {
                        Ok(mut r) if r.status().is_success() => {
                            let mut buf = [0_u8; 64 * 1024];
                            loop {
                                if stop_flag.load(std::sync::atomic::Ordering::Acquire) {
                                    break;
                                }
                                match r.read(&mut buf) {
                                    Ok(0) => break,
                                    Ok(n) => {
                                        if stdin_pipe.write_all(&buf[..n]).is_err() {
                                            break;
                                        }
                                    }
                                    Err(e) => {
                                        let mut t = tail_for_http.lock().unwrap_or_else(|p| p.into_inner());
                                        t.push_str(&format!("\nhttp pump read: {e}\n"));
                                        break;
                                    }
                                }
                            }
                        }
                        Ok(r) => {
                            let mut t = tail_for_http.lock().unwrap_or_else(|p| p.into_inner());
                            t.push_str(&format!("\nhttp status {}\n", r.status().as_u16()));
                        }
                        Err(e) => {
                            let mut t = tail_for_http.lock().unwrap_or_else(|p| p.into_inner());
                            t.push_str(&format!("\nhttp connect: {e}\n"));
                        }
                    }
                    drop(stdin_pipe);
                })
                .map_err(|e| AudioError::Ffmpeg(format!("http pump thread: {e}")))?;
        }
    }

    Ok(SpawnedFfmpeg {
        child,
        stdout: BufReader::with_capacity(FFMPEG_BLOCK_FRAMES * 2 * 4, stdout),
        stderr_tail,
        pump_stop,
    })
}

impl FfmpegPcmSource {
    /// Locate `ffmpeg` on `PATH` or at `%USERPROFILE%\.raea\bin\ffmpeg.exe`.
    pub fn find_ffmpeg() -> Option<PathBuf> {
        if let Ok(path_var) = std::env::var("PATH") {
            let exe = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
            let sep = if cfg!(windows) { ';' } else { ':' };
            for dir in path_var.split(sep) {
                if dir.is_empty() {
                    continue;
                }
                let candidate = Path::new(dir).join(exe);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
        // Canonical fallback: the raea tool bin.
        if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
            let home = std::path::PathBuf::from(home);
            let candidate = home.join(".raea").join("bin").join("ffmpeg.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
            let candidate = home.join(".raea").join("bin").join("ffmpeg");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        None
    }

    /// Spawn ffmpeg for a local file or piped HTTP URL.
    fn open(input: &str, target_rate: u32, ss_ms: Option<u64>, piped_url: bool) -> Result<Self, AudioError> {
        let spawned = spawn_ffmpeg(input, target_rate, ss_ms, piped_url)?;
        Ok(FfmpegPcmSource {
            child: Some(spawned.child),
            stdout: Some(spawned.stdout),
            pump_stop: spawned.pump_stop,
            byte_scratch: vec![0; FFMPEG_BLOCK_FRAMES * 2 * 4],
            sample_scratch: Vec::with_capacity(FFMPEG_BLOCK_FRAMES * 2),
            target_rate,
            input_desc: input.to_string(),
            piped_url,
            stderr_tail: spawned.stderr_tail,
            total_bytes_read: 0,
            eof: false,
        })
    }

    /// Replace the current child with a fresh spawn (used for seeking).
    fn respawn(&mut self, ss_ms: Option<u64>) -> Result<(), AudioError> {
        self.kill();
        let spawned = spawn_ffmpeg(&self.input_desc, self.target_rate, ss_ms, self.piped_url)?;
        self.child = Some(spawned.child);
        self.stdout = Some(spawned.stdout);
        self.pump_stop = spawned.pump_stop;
        self.stderr_tail = spawned.stderr_tail;
        self.total_bytes_read = 0;
        self.eof = false;
        Ok(())
    }

    fn stderr_message(&self) -> String {
        let tail = self.stderr_tail.lock().unwrap_or_else(|p| p.into_inner());
        tail.lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("ffmpeg exited abnormally")
            .trim()
            .to_string()
    }

    /// Read the next block of PCM into `out`; returns `true` at end of stream.
    fn decode_next(&mut self, out: &mut Vec<f32>) -> Result<bool, AudioError> {
        if self.eof {
            return Ok(true);
        }
        let Some(reader) = self.stdout.as_mut() else {
            self.eof = true;
            return Ok(true);
        };

        let mut filled = 0usize;
        while filled < self.byte_scratch.len() {
            match reader.read(&mut self.byte_scratch[filled..]) {
                Ok(0) => break,
                Ok(n) => filled += n,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => {
                    self.eof = true;
                    return Err(AudioError::Ffmpeg(format!(
                        "read pcm: {e} ({})",
                        self.stderr_message()
                    )));
                }
            }
        }

        if filled > 0 {
            self.total_bytes_read += filled as u64;
            // Only convert complete stereo f32 frames (8 bytes each).
            let aligned = filled - (filled % 8);
            self.sample_scratch.clear();
            self.sample_scratch.extend(
                self.byte_scratch[..aligned]
                    .chunks_exact(4)
                    .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])),
            );
            out.extend_from_slice(&self.sample_scratch);
            return Ok(false);
        }

        // EOF on stdout (0 bytes read this round): inspect child exit status.
        self.eof = true;
        self.pump_stop
            .store(true, std::sync::atomic::Ordering::Release);
        let status = self.child.as_mut().and_then(|c| c.wait().ok());
        let ok_exit = status.map(|s| s.success()).unwrap_or(false);
        if !ok_exit || self.total_bytes_read == 0 {
            return Err(AudioError::Ffmpeg(self.stderr_message()));
        }
        Ok(true)
    }

    fn kill(&mut self) {
        self.pump_stop
            .store(true, std::sync::atomic::Ordering::Release);
        if let Some(child) = self.child.as_mut() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.child = None;
        self.stdout = None;
        self.eof = true;
    }
}

impl Drop for FfmpegPcmSource {
    fn drop(&mut self) {
        self.kill();
    }
}

/// The engine-facing decoded audio source: interleaved stereo `f32` PCM at the
/// target sample rate, from any supported input.
pub struct DecodedSource {
    kind: SourceKind,
    resampler: HiFiResampler,
    target_rate: u32,
    codec_info: String,
    duration_ms: u64,
    eof: bool,
    error: Option<AudioError>,
}

enum SourceKind {
    Symphonia(SymphoniaSource),
    Ffmpeg(FfmpegPcmSource),
}

fn format_decoded_codec(codec_name: &str, rate: u32, target_rate: u32) -> String {
    if rate == target_rate {
        format!("{codec_name} {rate}Hz 2ch (1:1)")
    } else {
        format!("{codec_name} {rate}Hz 2ch -> {target_rate}Hz (Rubato FFT64)")
    }
}

impl DecodedSource {
    /// Open a local file. Symphonia (with pure-Rust SIMD `rusty-opus` for Opus)
    /// is tried first; when unsupported, the ffmpeg fallback takes over.
    /// Missing files are reported as errors directly.
    pub fn open_file(path: &Path, target_rate: u32) -> Result<Self, AudioError> {
        match SymphoniaSource::try_open(path, target_rate) {
            Ok(s) => {
                let rate = s.source_rate;
                let codec = format_decoded_codec(&s.codec_name, rate, target_rate);
                let duration = s.duration_ms;
                Ok(Self::wrap(
                    SourceKind::Symphonia(s),
                    rate,
                    target_rate,
                    codec,
                    duration,
                ))
            }
            Err(err @ AudioError::Io(_)) => Err(err),
            Err(err) => {
                tracing::debug!(path = %path.display(), error = %err, "symphonia failed; falling back to ffmpeg");
                let ff = FfmpegPcmSource::open(&path.to_string_lossy(), target_rate, None, false)?;
                let codec = format!("ffmpeg f32le {target_rate}Hz 2ch");
                Ok(Self::wrap(SourceKind::Ffmpeg(ff), target_rate, target_rate, codec, 0))
            }
        }
    }

    /// Open in-memory audio bytes.
    pub fn open_bytes(bytes: Vec<u8>, target_rate: u32) -> Result<Self, AudioError> {
        match SymphoniaSource::try_open_bytes(bytes, target_rate) {
            Ok(s) => {
                let rate = s.source_rate;
                let codec = format_decoded_codec(&s.codec_name, rate, target_rate);
                let duration = s.duration_ms;
                Ok(Self::wrap(
                    SourceKind::Symphonia(s),
                    rate,
                    target_rate,
                    codec,
                    duration,
                ))
            }
            Err(err) => {
                tracing::debug!(error = %err, "symphonia failed on bytes; no ffmpeg fallback for memory input");
                Err(err)
            }
        }
    }

    /// Open a URL. Local paths (plain or `file://`) route through
    /// [`DecodedSource::open_file`]; `http://` and `https://` streams decode
    /// in pure Rust via HTTP Range + Symphonia (including SIMD `rusty-opus`
    /// for 48 kHz WebM/Opus), falling back to piped `ffmpeg` only if unsupported.
    pub fn open_url(url: &str, target_rate: u32) -> Result<Self, AudioError> {
        if let Some(path) = local_path_from_url(url) {
            return Self::open_file(&path, target_rate);
        }
        let trimmed = url.trim();
        let lower = trimmed.to_ascii_lowercase();
        if !lower.starts_with("http://") && !lower.starts_with("https://") {
            return Err(AudioError::InvalidInput(format!(
                "unsupported audio URL scheme: {trimmed}"
            )));
        }
        let http_src = HttpRangeMediaSource::open(trimmed)?;
        let ext_hint = http_src.extension_hint();
        match SymphoniaSource::open_mss(Box::new(http_src), ext_hint, target_rate) {
            Ok(s) => {
                let rate = s.source_rate;
                let codec = format_decoded_codec(&s.codec_name, rate, target_rate);
                let duration = s.duration_ms;
                Ok(Self::wrap(
                    SourceKind::Symphonia(s),
                    rate,
                    target_rate,
                    codec,
                    duration,
                ))
            }
            Err(AudioError::Unsupported(reason)) => {
                tracing::debug!(error = %reason, "symphonia does not support stream codec; falling back to piped ffmpeg");
                let ff = FfmpegPcmSource::open(trimmed, target_rate, None, true)?;
                let codec = format!("ffmpeg stream f32le {target_rate}Hz 2ch");
                Ok(Self::wrap(SourceKind::Ffmpeg(ff), target_rate, target_rate, codec, 0))
            }
            Err(err) => Err(err),
        }
    }

    fn wrap(
        kind: SourceKind,
        source_rate: u32,
        target_rate: u32,
        codec_info: String,
        duration_ms: u64,
    ) -> Self {
        DecodedSource {
            kind,
            resampler: HiFiResampler::new(source_rate, target_rate),
            target_rate,
            codec_info,
            duration_ms,
            eof: false,
            error: None,
        }
    }

    /// Output (target) sample rate.
    pub fn sample_rate(&self) -> u32 {
        self.target_rate
    }

    /// Output channel count (always 2 — stereo).
    pub fn channels(&self) -> u16 {
        2
    }

    /// Human-readable codec summary.
    pub fn codec_info(&self) -> &str {
        &self.codec_info
    }

    /// Container-reported duration in ms (0 when unknown; the engine falls back
    /// to the caller's hint).
    pub fn duration_ms(&self) -> u64 {
        self.duration_ms
    }

    /// True once the stream is exhausted.
    pub fn is_eof(&self) -> bool {
        self.eof
    }

    /// Read up to `out.len()` interleaved stereo samples at the target rate.
    /// Returns the number of samples written; `0` only at end of stream (or
    /// after a fatal decode error, which is retained for
    /// [`DecodedSource::take_error`]).
    pub fn read(&mut self, out: &mut [f32]) -> usize {
        let mut written = 0;
        while written + 2 <= out.len() {
            let n = self.resampler.pull(&mut out[written..]);
            written += n;
            if written + 2 > out.len() {
                break;
            }
            if !self.resampler.has_ready_output() {
                if self.eof {
                    break;
                }
                match self.decode_chunk() {
                    Ok(eof) => {
                        if eof {
                            self.eof = true;
                            self.resampler.finish();
                            if !self.resampler.has_ready_output() {
                                break;
                            }
                        }
                    }
                    Err(e) => {
                        self.error = Some(e);
                        break;
                    }
                }
            }
        }
        written
    }

    /// Seek to `ms` into the stream. Symphonia uses coarse container seeks;
    /// ffmpeg respawns the child with `-ss`. Some coarse seeks may land
    /// slightly past the requested position.
    pub fn seek_ms(&mut self, ms: u64) -> Result<(), AudioError> {
        self.resampler.reset();
        self.eof = false;
        self.error = None;
        match &mut self.kind {
            SourceKind::Symphonia(s) => s.seek_ms(ms),
            SourceKind::Ffmpeg(f) => f.respawn(Some(ms)),
        }
    }

    /// Take a fatal error produced during [`DecodedSource::read`], if any.
    pub fn take_error(&mut self) -> Option<AudioError> {
        self.error.take()
    }

    /// Decode one more packet/block into the resampler queue. Returns `true`
    /// at end of stream.
    fn decode_chunk(&mut self) -> Result<bool, AudioError> {
        match &mut self.kind {
            SourceKind::Symphonia(s) => {
                let mut scratch = Vec::with_capacity(8_192);
                let eof = s.decode_next(&mut scratch)?;
                if !scratch.is_empty() {
                    self.resampler.push(&scratch);
                }
                Ok(eof)
            }
            SourceKind::Ffmpeg(f) => {
                let mut scratch = Vec::with_capacity(FFMPEG_BLOCK_FRAMES * 2);
                let eof = f.decode_next(&mut scratch)?;
                if !scratch.is_empty() {
                    self.resampler.push(&scratch);
                }
                Ok(eof)
            }
        }
    }

    /// Frames still buffered in the resampler queue (diagnostics).
    pub fn buffered_frames(&self) -> usize {
        self.resampler.queued_frames()
    }
}

/// Map a URL (or bare path) to a local file path when applicable.
fn local_path_from_url(url: &str) -> Option<PathBuf> {
    if let Some(rest) = url.strip_prefix("file://") {
        // file:///C:/foo/bar -> C:/foo/bar on Windows.
        let rest = if cfg!(windows)
            && rest.len() > 2
            && rest.starts_with('/')
            && rest.as_bytes()[2].is_ascii_alphabetic()
            && rest.as_bytes()[1] == b':'
        {
            &rest[1..]
        } else {
            rest
        };
        return Some(PathBuf::from(rest));
    }
    if !url.contains("://") {
        let p = PathBuf::from(url);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

fn map_symphonia(
    stage: &'static str,
) -> impl Fn(SymphoniaError) -> AudioError + 'static {
    move |e| match e {
        SymphoniaError::Unsupported(msg) => AudioError::Unsupported(format!("{stage}: {msg}")),
        SymphoniaError::LimitError(msg) => AudioError::Decode(format!("{stage}: {msg}")),
        SymphoniaError::ResetRequired => AudioError::Decode(format!("{stage}: reset required")),
        SymphoniaError::DecodeError(msg) => AudioError::Decode(format!("{stage}: {msg}")),
        SymphoniaError::SeekError(kind) => AudioError::Decode(format!("{stage}: {kind:?}")),
        SymphoniaError::IoError(err) => AudioError::Io(format!("{stage}: {err}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    const SR: u32 = 48_000;

    /// Write a 16-bit PCM WAV file with a sine at `freq`, stereo, `secs` long.
    fn write_sine_wav(path: &Path, freq: f32, rate: u32, secs: f32, amp: f32) -> std::io::Result<()> {
        let frames = (rate as f32 * secs) as usize;
        let mut pcm = Vec::with_capacity(frames * 4);
        for i in 0..frames {
            let v = (std::f32::consts::TAU * freq * (i as f32) / rate as f32).sin() * amp;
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
        file.write_all(&1_u16.to_le_bytes())?; // PCM
        file.write_all(&2_u16.to_le_bytes())?; // stereo
        file.write_all(&rate.to_le_bytes())?;
        file.write_all(&(rate * 4).to_le_bytes())?; // byte rate
        file.write_all(&4_u16.to_le_bytes())?; // block align
        file.write_all(&16_u16.to_le_bytes())?; // bits
        file.write_all(b"data")?;
        file.write_all(&data_len.to_le_bytes())?;
        file.write_all(&pcm)?;
        Ok(())
    }

    fn temp_wav(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join("rytm-audio-tests");
        let _ = std::fs::create_dir_all(&dir);
        dir.join(name)
    }

    #[test]
    fn decodes_wav_to_interleaved_stereo_at_target_rate() {
        let path = temp_wav("sine440_48k.wav");
        write_sine_wav(&path, 440.0, 48_000, 0.5, 0.5).expect("write wav");
        let mut src = DecodedSource::open_file(&path, SR).expect("open wav");
        assert_eq!(src.sample_rate(), SR);
        assert_eq!(src.channels(), 2);
        assert_eq!(src.duration_ms(), 500);
        assert!(src.codec_info().contains("pcm"), "codec info: {}", src.codec_info());

        let mut buf = vec![0.0_f32; SR as usize]; // one second
        let mut total = 0;
        let mut last_error = None;
        loop {
            let start = total.min(buf.len());
            let n = src.read(&mut buf[start..]);
            if n == 0 {
                last_error = src.take_error();
                break;
            }
            total += n;
            if total >= buf.len() {
                break;
            }
        }
        assert_eq!(total, buf.len(), "expected a full second of PCM");
        assert!(last_error.is_none(), "unexpected decode error {last_error:?}");

        // Sanity: the decoded signal is a sine with roughly the requested amplitude.
        let rms = (buf.iter().map(|s| s * s).sum::<f32>() / buf.len() as f32).sqrt();
        assert!(
            (rms - 0.5_f32 / 2_f32.sqrt()).abs() < 0.05,
            "decoded RMS {rms} not a 0.5 sine"
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn decodes_bytes_via_symphonia() {
        let path = temp_wav("sine880_44k1.wav");
        write_sine_wav(&path, 880.0, 44_100, 0.4, 0.6).expect("write wav");
        let bytes = std::fs::read(&path).expect("read wav");
        let mut src = DecodedSource::open_bytes(bytes, SR).expect("open bytes");
        assert_eq!(src.sample_rate(), SR, "must resample to the target rate");
        assert!(src.codec_info().contains("pcm"));
        // 0.4 s @ 44.1 kHz = ~19 200 resampled samples: request 16 000.
        let mut buf = vec![0.0_f32; 16_000];
        let mut total = 0;
        loop {
            let n = src.read(&mut buf[total..]);
            if n == 0 {
                break;
            }
            total += n;
            if total >= buf.len() {
                break;
            }
        }
        assert_eq!(total, buf.len());
        let rms = (buf.iter().map(|s| s * s).sum::<f32>() / buf.len() as f32).sqrt();
        assert!((rms - 0.6_f32 / 2_f32.sqrt()).abs() < 0.06, "decoded RMS {rms}");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn seek_then_read_returns_later_samples() {
        let path = temp_wav("sine440_seek.wav");
        write_sine_wav(&path, 440.0, 48_000, 2.0, 0.5).expect("write wav");
        let mut src = DecodedSource::open_file(&path, SR).expect("open wav");

        // First second.
        let mut buf = vec![0.0_f32; SR as usize];
        let mut read_total = 0;
        while read_total < buf.len() {
            let n = src.read(&mut buf[read_total..]);
            if n == 0 {
                panic!("premature EOF at {read_total}");
            }
            read_total += n;
        }
        assert!(!src.is_eof(), "source should not be at EOF yet");

        src.seek_ms(1_500).expect("seek");
        // Only half a second remains after seeking to 1.5 s in a 2 s file.
        let mut buf2 = vec![0.0_f32; SR as usize / 2];
        let mut read_total = 0;
        while read_total < buf2.len() {
            let n = src.read(&mut buf2[read_total..]);
            if n == 0 {
                panic!("premature EOF after seek at {read_total}");
            }
            read_total += n;
        }
        // The two windows must not be identical copies of each other.
        let diff: f32 = buf
            .iter()
            .zip(buf2.iter())
            .map(|(a, b)| (a - b).abs())
            .sum();
        assert!(diff > 1.0, "seek produced the same audio window: diff={diff}");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn ffmpeg_fallback_decodes_when_available() {
        if FfmpegPcmSource::find_ffmpeg().is_none() {
            eprintln!("skipping: ffmpeg not available");
            return;
        }
        let path = temp_wav("sine440_ffmpeg.wav");
        write_sine_wav(&path, 440.0, 44_100, 0.5, 0.5).expect("write wav");
        let ff = FfmpegPcmSource::open(&path.to_string_lossy(), SR, None, false).expect("spawn ffmpeg");
        let mut src = DecodedSource::wrap(SourceKind::Ffmpeg(ff), SR, SR, "ffmpeg test".into(), 0);
        let mut buf = vec![0.0_f32; SR as usize / 2];
        let mut total = 0;
        loop {
            let n = src.read(&mut buf[total..]);
            if n == 0 {
                break;
            }
            total += n;
            if total >= buf.len() {
                break;
            }
        }
        assert_eq!(total, buf.len(), "ffmpeg produced a full half second");
        let rms = (buf.iter().map(|s| s * s).sum::<f32>() / buf.len() as f32).sqrt();
        assert!(
            (rms - 0.5_f32 / 2_f32.sqrt()).abs() < 0.06,
            "ffmpeg-decoded RMS {rms}"
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn hifi_resampler_matches_expected_length_and_pitch() {
        // Upsample 44_100 -> 48_000 via 64-bit rubato FFT: preserve length,
        // fundamental RMS, and 1:1 pass-through identity.
        let frames = 44_100;
        let mut input = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let v = (std::f32::consts::TAU * 440.0 * (i as f32) / 44_100.0).sin() * 0.5;
            input.push(v);
            input.push(v);
        }
        let mut rs = HiFiResampler::new(44_100, 48_000);
        assert!(!rs.is_passthrough());
        rs.push(&input);
        rs.finish();

        let mut out = vec![0.0_f32; 98_000];
        let mut w = 0;
        while w < out.len() {
            let n = rs.pull(&mut out[w..]);
            if n == 0 {
                break;
            }
            w += n;
        }
        let expected = (frames as f64 * 48_000.0 / 44_100.0).round() as usize * 2;
        assert!(
            (w as i64 - expected as i64).abs() <= 4,
            "resampled length {w} != ~{expected}"
        );
        let rms = (out[..w].iter().map(|s| s * s).sum::<f32>() / w as f32).sqrt();
        assert!(
            (rms - 0.5_f32 / 2_f32.sqrt()).abs() < 0.02,
            "resampled RMS {rms}"
        );

        let mut pt = HiFiResampler::new(48_000, 48_000);
        assert!(pt.is_passthrough());
        let src = vec![0.125_f32, -0.25, 0.5, -0.75];
        pt.push(&src);
        let mut pt_out = vec![0.0_f32; 4];
        assert_eq!(pt.pull(&mut pt_out), 4);
        assert_eq!(pt_out, src);
    }

    #[test]
    fn rusty_opus_roundtrip_decodes_48khz_stereo_float() {
        let mut enc =
            rusty_opus::OpusEncoder::new(48_000, 2, rusty_opus::Application::Audio)
                .expect("opus encoder");
        enc.bitrate_bps = 192_000;
        let mut dec = RustyOpusDecoder::new(48_000, 2).expect("opus decoder");

        let frame_size = 960; // 20 ms @ 48 kHz
        let mut pcm_in = vec![0.0_f32; frame_size * 2];
        let mut packet = vec![0_u8; 4_000];
        let mut decoded_tail = Vec::new();
        let mut sample_idx = 0_usize;

        for block in 0..25 {
            for f in 0..frame_size {
                let s = (std::f32::consts::TAU * 440.0 * (sample_idx as f32) / 48_000.0).sin() * 0.5;
                pcm_in[f * 2] = s;
                pcm_in[f * 2 + 1] = s;
                sample_idx += 1;
            }
            let enc_len = enc.encode(&pcm_in, frame_size, &mut packet).expect("opus encode");
            let mut pcm_out = vec![0.0_f32; 5_760 * 2];
            let dec_frames = dec
                .decode(&packet[..enc_len], 5_760, &mut pcm_out)
                .expect("opus decode");
            assert_eq!(dec_frames, frame_size);
            if block >= 10 {
                decoded_tail.extend_from_slice(&pcm_out[..dec_frames * 2]);
            }
        }
        let rms = (decoded_tail.iter().map(|s| s * s).sum::<f32>() / decoded_tail.len() as f32).sqrt();
        assert!(
            (rms - 0.5_f32 / 2_f32.sqrt()).abs() < 0.06,
            "opus decoded RMS {rms}"
        );
    }

    #[test]
    fn parse_opus_head_extracts_channels_preskip_and_gain() {
        let mut head = [0_u8; 19];
        head[0..8].copy_from_slice(b"OpusHead");
        head[8] = 1; // version
        head[9] = 2; // stereo channels
        head[10..12].copy_from_slice(&312_u16.to_le_bytes());
        head[16..18].copy_from_slice(&(-512_i16).to_le_bytes()); // -2.0 dB Q7.8
        let (ch, pre_skip, gain) = parse_opus_head(&head).expect("valid OpusHead");
        assert_eq!(ch, 2);
        assert_eq!(pre_skip, 312);
        assert!((gain - 10f32.powf(-2.0 / 20.0)).abs() < 1e-4);
        assert!(parse_opus_head(b"NotOpus").is_none());
    }

    #[test]
    fn open_missing_file_reports_error() {
        let err = DecodedSource::open_file(Path::new("Z:/definitely/not/here.wav"), SR)
            .err()
            .expect("missing file must fail");
        assert!(matches!(err, AudioError::Io(_)), "got {err:?}");
    }

    #[test]
    fn open_url_streams_and_seeks_http_range_via_symphonia() {
        use std::io::BufRead;
        use std::net::TcpListener;

        let path = temp_wav("http_range_48k.wav");
        write_sine_wav(&path, 440.0, 48_000, 1.5, 0.5).expect("write wav");
        let wav_bytes = std::fs::read(&path).expect("read wav");
        let _ = std::fs::remove_file(&path);

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind http test server");
        let port = listener.local_addr().unwrap().port();
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop_srv = Arc::clone(&stop);

        let server = std::thread::spawn(move || {
            let _ = listener.set_nonblocking(true);
            while !stop_srv.load(std::sync::atomic::Ordering::Acquire) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let mut reader = BufReader::new(stream.try_clone().expect("clone tcp"));
                        let mut req_line = String::new();
                        let _ = reader.read_line(&mut req_line);
                        let mut range_hdr: Option<String> = None;
                        loop {
                            let mut line = String::new();
                            if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                                break;
                            }
                            if let Some((k, v)) = line.split_once(':') {
                                if k.trim().eq_ignore_ascii_case("range") {
                                    range_hdr = Some(v.trim().to_string());
                                }
                            }
                        }
                        if req_line.contains("/missing") {
                            let resp = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                            let _ = stream.write_all(resp.as_bytes());
                            continue;
                        }
                        let total = wav_bytes.len();
                        if let Some(rh) = range_hdr.and_then(|r| r.strip_prefix("bytes=").map(str::to_owned)) {
                            let (s, e) = rh.split_once('-').unwrap();
                            let start: usize = s.parse().unwrap_or(0);
                            let end: usize = e.parse().unwrap_or(total - 1).min(total - 1);
                            let slice = &wav_bytes[start..=end];
                            let hdr = format!(
                                "HTTP/1.1 206 Partial Content\r\nContent-Type: audio/wav\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\nConnection: close\r\n\r\n",
                                slice.len(),
                                start,
                                end,
                                total
                            );
                            let _ = stream.write_all(hdr.as_bytes());
                            let _ = stream.write_all(slice);
                        } else {
                            let hdr = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: audio/wav\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                total
                            );
                            let _ = stream.write_all(hdr.as_bytes());
                            let _ = stream.write_all(&wav_bytes);
                        }
                    }
                    Err(e) if e.kind() == ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        let ok_url = format!("http://127.0.0.1:{port}/audio.wav");
        let mut src = DecodedSource::open_url(&ok_url, SR).expect("open http wav via symphonia");
        assert!(
            src.codec_info().contains("pcm"),
            "expected Symphonia pcm codec (not ffmpeg), got: {}",
            src.codec_info()
        );

        let mut buf1 = vec![0.0_f32; SR as usize / 2];
        let mut total = 0;
        while total < buf1.len() {
            let n = src.read(&mut buf1[total..]);
            if n == 0 {
                panic!("premature HTTP EOF at {total}: {:?}", src.take_error());
            }
            total += n;
        }

        // Seek to 1.0 s and read remaining 0.5 s until clean EOF.
        src.seek_ms(1_000).expect("seek HTTP Range source");
        let mut buf2 = Vec::new();
        let mut scratch = vec![0.0_f32; 8_192];
        loop {
            let n = src.read(&mut scratch);
            if n == 0 {
                assert!(src.take_error().is_none(), "unexpected HTTP decode error");
                break;
            }
            buf2.extend_from_slice(&scratch[..n]);
        }
        assert!(buf2.len() >= SR as usize / 2, "expected tail samples after seek, got {}", buf2.len());

        // 404 URL must fail immediately without treating empty response as EOF.
        let miss_url = format!("http://127.0.0.1:{port}/missing");
        let err = DecodedSource::open_url(&miss_url, SR)
            .err()
            .expect("HTTP 404 must error");
        assert!(err.to_string().contains("404"), "unexpected error: {err}");

        stop.store(true, std::sync::atomic::Ordering::Release);
        let _ = server.join();
    }
}
