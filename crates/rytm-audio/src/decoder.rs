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

use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex};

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

/// Streaming stereo linear-interpolation resampler (`from` Hz -> `to` Hz).
///
/// Consumes interleaved stereo frames via [`LinearResampler::push`] and emits
/// resampled interleaved stereo via [`LinearResampler::pull`]. When both rates
/// match it becomes a straight copy.
#[derive(Debug)]
pub(crate) struct LinearResampler {
    from: u32,
    step: f64,
    frac: f64,
    prev: [f32; 2],
    cur: [f32; 2],
    started: bool,
    queue: Vec<f32>,
    q_head: usize,
}

impl LinearResampler {
    pub(crate) fn new(from: u32, to: u32) -> Self {
        let (from, to) = (from.max(1), to.max(1));
        LinearResampler {
            from,
            step: f64::from(from) / f64::from(to),
            frac: 0.0,
            prev: [0.0; 2],
            cur: [0.0; 2],
            started: false,
            queue: Vec::with_capacity(4_096),
            q_head: 0,
        }
    }

    /// Queue raw interleaved stereo frames at the input rate.
    pub(crate) fn push(&mut self, stereo: &[f32]) {
        self.queue.extend_from_slice(stereo);
    }

    /// Number of source frames still queued.
    pub(crate) fn queued_frames(&self) -> usize {
        (self.queue.len() - self.q_head) / 2
    }

    /// Clear all state (seek / restart).
    pub(crate) fn reset(&mut self) {
        self.queue.clear();
        self.q_head = 0;
        self.started = false;
        self.frac = 0.0;
        self.prev = [0.0; 2];
        self.cur = [0.0; 2];
    }

    fn next_frame(&mut self) -> Option<[f32; 2]> {
        if self.q_head + 2 > self.queue.len() {
            return None;
        }
        let frame = [self.queue[self.q_head], self.queue[self.q_head + 1]];
        self.q_head += 2;
        Some(frame)
    }

    fn compact(&mut self) {
        if self.q_head >= self.queue.len() {
            self.queue.clear();
            self.q_head = 0;
        } else if self.q_head > 4_096 {
            self.queue.drain(0..self.q_head);
            self.q_head = 0;
        }
    }

    /// Write up to `out.len()` interleaved stereo samples at the output rate.
    /// Returns the number of samples written (a multiple of 2); `0` means the
    /// queue is exhausted for now.
    pub(crate) fn pull(&mut self, out: &mut [f32]) -> usize {
        let pairs = out.len() / 2;
        if pairs == 0 {
            return 0;
        }
        self.compact();

        if (self.step - 1.0).abs() < 1e-12 {
            // Straight copy path.
            let available = self.queue.len() - self.q_head;
            let n = available.min(pairs * 2);
            out[..n].copy_from_slice(&self.queue[self.q_head..self.q_head + n]);
            self.q_head += n;
            return n;
        }

        let mut w = 0;
        while w + 2 <= out.len() {
            if !self.started {
                let Some(first) = self.next_frame() else { break };
                self.prev = first;
                self.cur = first;
                self.started = true;
            }
            // Advance the virtual read head across source frames.
            while self.frac >= 1.0 {
                match self.next_frame() {
                    Some(frame) => {
                        self.prev = self.cur;
                        self.cur = frame;
                        self.frac -= 1.0;
                    }
                    None => {
                        self.compact();
                        return w;
                    }
                }
            }
            let t = self.frac as f32;
            out[w] = self.prev[0] + (self.cur[0] - self.prev[0]) * t;
            out[w + 1] = self.prev[1] + (self.cur[1] - self.prev[1]) * t;
            w += 2;
            self.frac += self.step;
        }
        self.compact();
        w
    }
}

/// A decoded symphonia stream.
struct SymphoniaSource {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn symphonia::core::codecs::Decoder>,
    track_id: u32,
    source_rate: u32,
    sbuf: SampleBuffer<f32>,
    codec_name: String,
    duration_ms: u64,
    eof: bool,
}

impl SymphoniaSource {
    /// Probe and open `path` with symphonia.
    fn try_open(path: &Path, target_rate: u32) -> Result<Self, AudioError> {
        let file = std::fs::File::open(path).map_err(|e| AudioError::Io(format!("open {}: {e}", path.display())))?;
        Self::open_mss(
            Box::new(file),
            Some(path.to_path_buf()),
            target_rate,
        )
    }

    /// Probe and open in-memory bytes with symphonia.
    fn try_open_bytes(bytes: Vec<u8>, target_rate: u32) -> Result<Self, AudioError> {
        Self::open_mss(Box::new(std::io::Cursor::new(bytes)), None, target_rate)
    }

    fn open_mss(
        source: Box<dyn MediaSource>,
        path: Option<PathBuf>,
        _target_rate: u32,
    ) -> Result<Self, AudioError> {
        let mut hint = Hint::new();
        if let Some(p) = &path {
            if let Some(ext) = p.extension().and_then(|e| e.to_str()) {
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
        let source_rate = cp.sample_rate.ok_or_else(|| {
            AudioError::Unsupported(format!("codec {codec_name} reports no sample rate"))
        })?;
        if cp.channels.is_none() {
            return Err(AudioError::Unsupported(format!(
                "codec {codec_name} reports no channel count"
            )));
        }

        let decoder = symphonia::default::get_codecs()
            .make(&track.codec_params, &DecoderOptions::default())
            .map_err(map_symphonia("codec init"))?;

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
            sbuf: SampleBuffer::<f32>::new(16_384, symphonia::core::audio::SignalSpec::new(
                source_rate,
                symphonia::core::audio::Channels::FRONT_LEFT | symphonia::core::audio::Channels::FRONT_RIGHT,
            )),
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
            let decoded = match self.decoder.decode(&packet) {
                Ok(d) => d,
                Err(SymphoniaError::ResetRequired) => {
                    self.decoder.reset();
                    continue;
                }
                Err(e) => return Err(map_symphonia("decode")(e)),
            };

            let spec = decoded.spec();
            let channels = spec.channels.count();
            let frames = decoded.frames() as usize;
            if frames == 0 || channels == 0 {
                continue;
            }
            let need_samples = u64::try_from(frames)
                .unwrap_or(u64::MAX)
                .saturating_mul(channels as u64);
            if self.sbuf.capacity() < need_samples as usize {
                self.sbuf = SampleBuffer::<f32>::new(need_samples.max(16_384), *spec);
            }
            self.sbuf.copy_interleaved_ref(decoded);
            let samples = &self.sbuf.samples()[..frames * channels];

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
                        let r = samples[base + half..base + n].iter().sum::<f32>() / (n - half) as f32;
                        out.push(l);
                        out.push(r);
                    }
                }
            }
            return Ok(false);
        }
    }

    fn seek_ms(&mut self, ms: u64) -> Result<(), AudioError> {
        let time = Time::from(ms as f64 / 1000.0);
        self.format
            .seek(SeekMode::Coarse, SeekTo::Time { time, track_id: Some(self.track_id) })
            .map_err(map_symphonia("seek"))?;
        self.decoder.reset();
        self.eof = false;
        Ok(())
    }
}

/// An `ffmpeg` child-process PCM source (`f32le` stereo at the target rate).
struct FfmpegPcmSource {
    child: Option<Child>,
    stdout: Option<BufReader<ChildStdout>>,
    byte_scratch: Vec<u8>,
    sample_scratch: Vec<f32>,
    target_rate: u32,
    input_desc: String,
    stderr_tail: Arc<Mutex<String>>,
    eof: bool,
}

/// A freshly spawned ffmpeg process with its PCM stdout and stderr capture.
struct SpawnedFfmpeg {
    child: Child,
    stdout: BufReader<ChildStdout>,
    stderr_tail: Arc<Mutex<String>>,
}

/// Spawn ffmpeg for `input` (a path or URL) producing `f32le` stereo at
/// `target_rate` on stdout.
fn spawn_ffmpeg(
    input: &str,
    target_rate: u32,
    ss_ms: Option<u64>,
) -> Result<SpawnedFfmpeg, AudioError> {
    let exe = FfmpegPcmSource::find_ffmpeg().ok_or(AudioError::FfmpegUnavailable)?;
    let mut cmd = Command::new(&exe);
    cmd.arg("-hide_banner")
        .arg("-loglevel")
        .arg("error")
        .arg("-nostdin");
    if let Some(ms) = ss_ms {
        cmd.arg("-ss").arg(format!("{:.3}", ms as f64 / 1000.0));
    }
    cmd.arg("-i")
        .arg(input)
        .arg("-vn")
        .arg("-sn")
        .arg("-dn")
        .arg("-f")
        .arg("f32le")
        .arg("-ac")
        .arg("2")
        .arg("-ar")
        .arg(target_rate.to_string())
        .arg("pipe:1")
        .stdin(Stdio::null())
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

    Ok(SpawnedFfmpeg {
        child,
        stdout: BufReader::with_capacity(FFMPEG_BLOCK_FRAMES * 2 * 4, stdout),
        stderr_tail,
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

    /// Spawn ffmpeg for `input` (a path or URL).
    fn open(input: &str, target_rate: u32, ss_ms: Option<u64>) -> Result<Self, AudioError> {
        let spawned = spawn_ffmpeg(input, target_rate, ss_ms)?;
        Ok(FfmpegPcmSource {
            child: Some(spawned.child),
            stdout: Some(spawned.stdout),
            byte_scratch: vec![0; FFMPEG_BLOCK_FRAMES * 2 * 4],
            sample_scratch: Vec::with_capacity(FFMPEG_BLOCK_FRAMES * 2),
            target_rate,
            input_desc: input.to_string(),
            stderr_tail: spawned.stderr_tail,
            eof: false,
        })
    }

    /// Replace the current child with a fresh spawn (used for seeking).
    fn respawn(&mut self, ss_ms: Option<u64>) -> Result<(), AudioError> {
        self.kill();
        let spawned = spawn_ffmpeg(&self.input_desc, self.target_rate, ss_ms)?;
        self.child = Some(spawned.child);
        self.stdout = Some(spawned.stdout);
        self.stderr_tail = spawned.stderr_tail;
        self.eof = false;
        Ok(())
    }

    fn stderr_message(&self) -> String {
        self.stderr_tail
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .lines()
            .last()
            .unwrap_or("ffmpeg exited abnormally")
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
        let scratch = &mut self.byte_scratch;
        match reader.read_exact(scratch) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                self.eof = true;
                return Ok(true);
            }
            Err(e) => {
                self.eof = true;
                return Err(AudioError::Ffmpeg(format!("read pcm: {e} ({})", self.stderr_message())));
            }
        }
        self.sample_scratch.clear();
        self.sample_scratch
            .extend(scratch.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])));
        out.extend_from_slice(&self.sample_scratch);
        Ok(false)
    }

    fn kill(&mut self) {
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
    resampler: LinearResampler,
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

impl DecodedSource {
    /// Open a local file. Symphonia is tried first; when the file exists but
    /// the codec/container is unsupported, the ffmpeg fallback takes over.
    /// Missing files are reported as errors directly.
    pub fn open_file(path: &Path, target_rate: u32) -> Result<Self, AudioError> {
        match SymphoniaSource::try_open(path, target_rate) {
            Ok(s) => {
                let rate = s.source_rate;
                let codec = format!(
                    "{} {}Hz 2ch{}",
                    s.codec_name,
                    rate,
                    if rate != target_rate { format!(" -> {target_rate}Hz") } else { String::new() }
                );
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
                let ff = FfmpegPcmSource::open(&path.to_string_lossy(), target_rate, None)?;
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
                let codec = format!(
                    "{} {}Hz 2ch{}",
                    s.codec_name,
                    rate,
                    if rate != target_rate { format!(" -> {target_rate}Hz") } else { String::new() }
                );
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
    /// [`DecodedSource::open_file`]; remote URLs stream via ffmpeg.
    pub fn open_url(url: &str, target_rate: u32) -> Result<Self, AudioError> {
        if let Some(path) = local_path_from_url(url) {
            return Self::open_file(&path, target_rate);
        }
        let ff = FfmpegPcmSource::open(url, target_rate, None)?;
        let codec = format!("ffmpeg stream f32le {target_rate}Hz 2ch");
        Ok(Self::wrap(SourceKind::Ffmpeg(ff), target_rate, target_rate, codec, 0))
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
            resampler: LinearResampler::new(source_rate, target_rate),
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
        while written < out.len() {
            let n = self.resampler.pull(&mut out[written..]);
            written += n;
            if written >= out.len() {
                break;
            }
            if n == 0 && self.resampler.queued_frames() > 0 {
                // Pull made no progress despite buffered frames: nothing more
                // can be produced without new input.
                break;
            }
            if n == 0 && self.resampler.queued_frames() == 0 {
                if self.eof {
                    break;
                }
                match self.decode_chunk() {
                    Ok(eof) => {
                        if eof && self.resampler.queued_frames() == 0 {
                            break;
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
        let ff = FfmpegPcmSource::open(&path.to_string_lossy(), SR, None).expect("spawn ffmpeg");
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
    fn linear_resampler_matches_expected_length_and_pitch() {
        // Upsample 44_100 -> 48_000: output length must scale by the ratio and
        // preserve the sine's RMS.
        let frames = 44_100;
        let mut input = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let v = (std::f32::consts::TAU * 440.0 * (i as f32) / 44_100.0).sin() * 0.5;
            input.push(v);
            input.push(v);
        }
        let mut rs = LinearResampler::new(44_100, 48_000);
        rs.push(&input);
        // 44 100 frames at 44.1 kHz -> ~48 000 frames at 48 kHz (~96 000 samples).
        let mut out = vec![0.0_f32; 96_200];
        let mut w = 0;
        while w < out.len() {
            let n = rs.pull(&mut out[w..]);
            if n == 0 {
                break;
            }
            w += n;
        }
        let expected = (frames as f64 * 48_000.0 / 44_100.0) as usize * 2;
        assert!(
            (w as i64 - expected as i64).abs() <= 8,
            "resampled length {w} != ~{expected}"
        );
        let rms = (out[..w].iter().map(|s| s * s).sum::<f32>() / w as f32).sqrt();
        assert!(
            (rms - 0.5_f32 / 2_f32.sqrt()).abs() < 0.02,
            "resampled RMS {rms}"
        );
    }

    #[test]
    fn open_missing_file_reports_error() {
        let err = DecodedSource::open_file(Path::new("Z:/definitely/not/here.wav"), SR)
            .err()
            .expect("missing file must fail");
        assert!(matches!(err, AudioError::Io(_)), "got {err:?}");
    }
}
