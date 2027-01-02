use std::{
    io::Read,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use anyhow::{Result, bail};
use gpui::{Bounds, Pixels, RenderImage, Window};
use parking_lot::Mutex;
use rytm_core::{SponsorSegment, VideoFormatInfo, VideoStreamCatalog};
use url::Url;

const RESEEK_MS: u64 = 450;
const FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(10);
const NO_VIDEO_DECODER: &str =
    "Install libmpv or an FFmpeg build with HTTP input to enable native video playback.";
const FRAME_TOLERANCE_MS: u64 = 35;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum VideoBackendKind {
    Mpv,
    FfmpegNative,
    #[default]
    Stub,
}

#[derive(Debug, Default, Clone)]
pub struct VideoTelemetry {
    pub decoder_label: &'static str,
    pub backend_kind: VideoBackendKind,
    pub frame_width: Option<u32>,
    pub frame_height: Option<u32>,
    pub frame_pts_ms: Option<u64>,
    pub source_width: Option<u32>,
    pub source_height: Option<u32>,
    pub source_fps: Option<u32>,
    pub source_itag: Option<u32>,
    pub source_bitrate: Option<u64>,
    pub source_mime: Option<String>,
}

#[derive(Clone)]
pub struct VideoFrame {
    pub session_id: u64,
    pub position_ms: u64,
    pub width: u32,
    pub height: u32,
    pub image: Arc<RenderImage>,
}

pub struct DirectVideoSource<'a> {
    pub url: &'a str,
    pub user_agent: Option<&'a str>,
}

pub trait NativeVideoEngine {
    fn label(&self) -> &'static str;
    fn backend_kind(&self) -> VideoBackendKind;
    fn telemetry(&self) -> VideoTelemetry {
        VideoTelemetry {
            decoder_label: self.label(),
            backend_kind: self.backend_kind(),
            ..Default::default()
        }
    }
    fn load(
        &mut self,
        streams: &VideoStreamCatalog,
        local_base_url: &str,
        api_token: &str,
        position_ms: u64,
    ) -> Result<()>;
    fn play(&mut self) -> Result<()>;
    fn pause(&mut self) -> Result<()>;
    fn seek(&mut self, position_ms: u64) -> Result<()>;
    fn set_speed(&mut self, speed: f32);
    fn set_viewport_rect(&mut self, bounds: Bounds<Pixels>, window: &mut Window);
    fn sync_clock(&mut self, position_ms: u64, playing: bool, speed: f32, window: &mut Window);
    fn set_caption_vtt(&mut self, vtt: Option<&str>);
    fn active_caption(&self, position_ms: u64) -> Option<String>;
    fn stop(&mut self, window: Option<&mut Window>);
    fn current_frame(&self) -> Option<VideoFrame>;
    fn is_loaded(&self) -> bool;

    fn load_preferred(
        &mut self,
        streams: &VideoStreamCatalog,
        local_base_url: &str,
        api_token: &str,
        position_ms: u64,
        _quality: &str,
        _direct: Option<DirectVideoSource<'_>>,
    ) -> Result<()> {
        self.load(streams, local_base_url, api_token, position_ms)
    }

    fn status(&self) -> Option<&str> {
        None
    }

    fn needs_frame_poll(&self) -> bool {
        false
    }

    fn viewport_hidden(&self) -> bool {
        false
    }

    fn retry_decoder_discovery(&mut self) {}
}

#[derive(Default)]
pub struct StubVideoEngine;

impl StubVideoEngine {
    pub const LABEL: &str = "Native video unavailable";
}

impl NativeVideoEngine for StubVideoEngine {
    fn label(&self) -> &'static str {
        Self::LABEL
    }

    fn backend_kind(&self) -> VideoBackendKind {
        VideoBackendKind::Stub
    }

    fn load(&mut self, _: &VideoStreamCatalog, _: &str, _: &str, _: u64) -> Result<()> {
        bail!("no native video decoder is installed")
    }

    fn play(&mut self) -> Result<()> {
        bail!("no native video decoder is installed")
    }

    fn pause(&mut self) -> Result<()> {
        Ok(())
    }

    fn seek(&mut self, _: u64) -> Result<()> {
        bail!("no native video decoder is installed")
    }

    fn set_speed(&mut self, _: f32) {}

    fn set_viewport_rect(&mut self, _: Bounds<Pixels>, _: &mut Window) {}

    fn sync_clock(&mut self, _: u64, _: bool, _: f32, _: &mut Window) {}

    fn set_caption_vtt(&mut self, _: Option<&str>) {}

    fn active_caption(&self, _: u64) -> Option<String> {
        None
    }

    fn stop(&mut self, _: Option<&mut Window>) {}

    fn current_frame(&self) -> Option<VideoFrame> {
        None
    }

    fn is_loaded(&self) -> bool {
        false
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptionCue {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

pub fn parse_webvtt(vtt: &str) -> Vec<CaptionCue> {
    let vtt = vtt
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let lines = vtt.lines().collect::<Vec<_>>();
    let mut cues = Vec::new();
    for block in lines
        .split(|line| line.trim().is_empty())
        .filter(|block| !block.is_empty())
    {
        let first = block[0].trim();
        if first == "NOTE"
            || first.starts_with("NOTE ")
            || first.starts_with("NOTE\t")
            || matches!(first, "STYLE" | "REGION")
            || first.starts_with("WEBVTT")
        {
            continue;
        }
        let timing = usize::from(!first.contains("-->"));
        let Some((start, end)) = block.get(timing).and_then(|line| line.split_once("-->")) else {
            continue;
        };
        let Some(start_ms) = caption_timestamp(start.trim()) else {
            continue;
        };
        let Some(end_ms) = end.split_whitespace().next().and_then(caption_timestamp) else {
            continue;
        };
        let text = strip_caption_tags(&block[timing + 1..].join("\n"));
        if end_ms > start_ms && !text.trim().is_empty() {
            cues.push(CaptionCue {
                start_ms,
                end_ms,
                text,
            });
        }
    }
    cues.sort_by_key(|cue| cue.start_ms);
    cues
}

fn caption_timestamp(value: &str) -> Option<u64> {
    let (whole, fraction) = value.split_once('.')?;
    if fraction.len() != 3 || !fraction.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let (minutes, seconds) = whole.rsplit_once(':')?;
    let (hours, minutes) = minutes.split_once(':').unwrap_or(("00", minutes));
    if hours.len() < 2
        || minutes.len() != 2
        || seconds.len() != 2
        || [hours, minutes, seconds]
            .iter()
            .any(|part| !part.bytes().all(|byte| byte.is_ascii_digit()))
    {
        return None;
    }
    let hours = hours.parse::<u64>().ok()?;
    let minutes = minutes.parse::<u64>().ok()?;
    let seconds = seconds.parse::<u64>().ok()?;
    if minutes >= 60 || seconds >= 60 {
        return None;
    }
    hours
        .checked_mul(3_600_000)?
        .checked_add(minutes * 60_000 + seconds * 1000 + fraction.parse::<u64>().ok()?)
}

fn strip_caption_tags(mut text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    while let Some((before, tag)) = text.split_once('<') {
        plain.push_str(before);
        if let Some((_, rest)) = tag.split_once('>') {
            text = rest;
        } else {
            plain.push('<');
            text = tag;
            break;
        }
    }
    plain.push_str(text);
    plain
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", "\u{a0}")
        .replace("&lrm;", "\u{200e}")
        .replace("&rlm;", "\u{200f}")
        .replace("&amp;", "&")
}

pub fn active_caption(cues: &[CaptionCue], position_ms: u64) -> Option<String> {
    let next = cues.partition_point(|cue| cue.start_ms <= position_ms);
    let mut active = cues[..next]
        .iter()
        .filter(|cue| position_ms < cue.end_ms)
        .map(|cue| cue.text.as_str());
    let mut text = active.next()?.to_owned();
    for cue in active {
        text.push('\n');
        text.push_str(cue);
    }
    Some(text)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AvDriftDecision {
    Present,
    Wait,
    Drop,
    Reseek,
}

pub fn compute_av_drift_decision(frame_pts_ms: u64, audio_pts_ms: u64) -> AvDriftDecision {
    if frame_pts_ms.abs_diff(audio_pts_ms) > RESEEK_MS {
        AvDriftDecision::Reseek
    } else if frame_pts_ms > audio_pts_ms.saturating_add(FRAME_TOLERANCE_MS) {
        AvDriftDecision::Wait
    } else if audio_pts_ms > frame_pts_ms.saturating_add(FRAME_TOLERANCE_MS) {
        AvDriftDecision::Drop
    } else {
        AvDriftDecision::Present
    }
}

pub fn next_sponsor_skip_target(
    position_ms: u64,
    segments: &[SponsorSegment],
    enabled_categories: &[String],
) -> Option<u64> {
    let eligible = |segment: &&SponsorSegment| {
        (segment.action_type.is_empty() || segment.action_type.eq_ignore_ascii_case("skip"))
            && enabled_categories.contains(&segment.category)
    };
    let mut target = position_ms;
    while let Some(end) = segments
        .iter()
        .filter(eligible)
        .filter(|segment| segment.start_ms <= target && target < segment.end_ms)
        .map(|segment| segment.end_ms)
        .max()
    {
        target = end;
    }
    (target > position_ms).then_some(target)
}

pub fn select_video_format_for_quality<'a>(
    formats: &'a [VideoFormatInfo],
    preferred_quality: &str,
) -> Option<&'a VideoFormatInfo> {
    let quality = preferred_quality.trim().to_ascii_lowercase();
    let cap = match quality.as_str() {
        "4k" | "uhd" | "2160p 4k" => 2160,
        value => value
            .trim_end_matches('p')
            .parse::<u32>()
            .ok()
            .filter(|height| *height > 0)
            .unwrap_or(2160),
    };
    formats
        .iter()
        .filter(|format| format.width > 0 && format.height > 0 && format.itag != 0)
        .max_by_key(|format| {
            (
                format.height <= cap,
                if format.height <= cap {
                    format.height
                } else {
                    u32::MAX - format.height
                },
                format.fps,
                !format.is_muxed,
                format.bitrate,
            )
        })
}

pub(crate) fn stream_endpoint(base: &str, id: &str, token: &str, itag: u32) -> Option<Url> {
    if token.is_empty() || id.is_empty() || matches!(id, "." | "..") {
        return None;
    }
    let mut url = Url::parse(base).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || !matches!(url.host(), Some(url::Host::Ipv4(ip)) if ip.is_loopback())
            && !matches!(url.host(), Some(url::Host::Ipv6(ip)) if ip.is_loopback())
    {
        return None;
    }
    url.set_query(None);
    url.set_fragment(None);
    url.path_segments_mut()
        .ok()?
        .clear()
        .extend(["api", "stream", "video", id]);
    url.query_pairs_mut()
        .append_pair("token", token)
        .append_pair("itag", &itag.to_string());
    Some(url)
}

fn validate_direct_url(raw: &str) -> Option<Url> {
    let url = Url::parse(raw).ok()?;
    crate::http_client::validate_external_url(&url)
        .ok()
        .map(|()| url)
}

#[derive(Clone)]
struct Source {
    url: Url,
    user_agent: Option<String>,
    format: VideoFormatInfo,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum FfmpegProbeState {
    Pending,
    Ready(Option<PathBuf>),
}

static FFMPEG_PROBE: OnceLock<Arc<Mutex<FfmpegProbeState>>> = OnceLock::new();

struct ProbeCompletionGuard<'a> {
    state: &'a Mutex<FfmpegProbeState>,
    completed: bool,
}

impl Drop for ProbeCompletionGuard<'_> {
    fn drop(&mut self) {
        if !self.completed {
            *self.state.lock() = FfmpegProbeState::Ready(None);
        }
    }
}

fn run_background_ffmpeg_probe<F, S>(
    state: Arc<Mutex<FfmpegProbeState>>,
    probe_fn: F,
    spawn_fn: S,
) -> Arc<Mutex<FfmpegProbeState>>
where
    F: FnOnce() -> Option<PathBuf> + Send + 'static,
    S: FnOnce(Box<dyn FnOnce() + Send>) -> std::io::Result<()>,
{
    let worker_state = Arc::clone(&state);
    let task: Box<dyn FnOnce() + Send> = Box::new(move || {
        let mut guard = ProbeCompletionGuard {
            state: &worker_state,
            completed: false,
        };
        let found = probe_fn();
        *worker_state.lock() = FfmpegProbeState::Ready(found);
        guard.completed = true;
    });
    if spawn_fn(task).is_err() {
        *state.lock() = FfmpegProbeState::Ready(None);
    }
    state
}

fn spawn_ffmpeg_probe(state: Arc<Mutex<FfmpegProbeState>>) -> Arc<Mutex<FfmpegProbeState>> {
    run_background_ffmpeg_probe(state, resolve_ffmpeg, |task| {
        thread::Builder::new()
            .name("cinema-ffmpeg-probe".into())
            .spawn(task)
            .map(|_| ())
    })
}

fn start_background_ffmpeg_probe() -> Arc<Mutex<FfmpegProbeState>> {
    Arc::clone(
        FFMPEG_PROBE
            .get_or_init(|| spawn_ffmpeg_probe(Arc::new(Mutex::new(FfmpegProbeState::Pending)))),
    )
}

pub fn create_native_video_engine() -> Box<dyn NativeVideoEngine> {
    let probe = start_background_ffmpeg_probe();
    let ffmpeg = match &*probe.lock() {
        FfmpegProbeState::Ready(Some(path)) => Some(FfmpegFrameBackend::new(path.clone())),
        _ => None,
    };
    Box::new(HybridVideoEngine {
        mpv: mpv::MpvBackend::probe(),
        ffmpeg,
        ffmpeg_probe: probe,
        active: None,
        source: None,
        captions: Vec::new(),
        status: None,
        position: 0,
        playing: false,
        speed: 1.0,
        viewport: None,
    })
}

pub struct HybridVideoEngine {
    mpv: Option<mpv::MpvBackend>,
    ffmpeg: Option<FfmpegFrameBackend>,
    ffmpeg_probe: Arc<Mutex<FfmpegProbeState>>,
    active: Option<VideoBackendKind>,
    source: Option<Source>,
    captions: Vec<CaptionCue>,
    status: Option<&'static str>,
    position: u64,
    playing: bool,
    speed: f32,
    viewport: Option<Bounds<Pixels>>,
}

impl HybridVideoEngine {
    fn adopt_probed_ffmpeg(&mut self) {
        if self.ffmpeg.is_some() {
            return;
        }
        match &*self.ffmpeg_probe.lock() {
            FfmpegProbeState::Ready(Some(path)) => {
                self.ffmpeg = Some(FfmpegFrameBackend::new(path.clone()));
                if self.active == Some(VideoBackendKind::Stub) {
                    self.active = Some(VideoBackendKind::FfmpegNative);
                }
            }
            FfmpegProbeState::Ready(None)
                if self.active == Some(VideoBackendKind::Stub) && self.source.is_some() =>
            {
                self.status = Some(NO_VIDEO_DECODER)
            }
            _ => {}
        }
    }

    fn ffmpeg_probe_pending(&self) -> bool {
        self.ffmpeg.is_none() && matches!(&*self.ffmpeg_probe.lock(), FfmpegProbeState::Pending)
    }

    fn select_backend(&mut self) {
        self.adopt_probed_ffmpeg();
        self.active = Some(if self.mpv.is_some() {
            VideoBackendKind::Mpv
        } else if self.ffmpeg.is_some() {
            VideoBackendKind::FfmpegNative
        } else {
            VideoBackendKind::Stub
        });
    }

    fn fallback(&mut self) {
        if let Some(mpv) = &mut self.mpv {
            mpv.stop();
        }
        self.active = Some(if self.ffmpeg.is_some() {
            VideoBackendKind::FfmpegNative
        } else {
            VideoBackendKind::Stub
        });
        self.status = Some(if self.ffmpeg.is_some() {
            "Starting FFmpeg video…"
        } else {
            "libmpv could not open the video. Install FFmpeg for fallback playback."
        });
    }

    fn present(&mut self, window: &mut Window, allow_seek: bool) {
        self.adopt_probed_ffmpeg();
        let Some(source) = self.source.as_ref() else {
            return;
        };
        if self.active == Some(VideoBackendKind::Stub) && self.ffmpeg.is_some() {
            self.active = Some(VideoBackendKind::FfmpegNative);
        }
        if self.active == Some(VideoBackendKind::Mpv) {
            let Some(bounds) = self.viewport else { return };
            let mpv = self.mpv.as_mut().expect("selected mpv backend");
            match mpv.sync(
                source,
                bounds,
                self.position,
                self.playing,
                self.speed,
                window,
            ) {
                Ok(ready) => {
                    self.status = (!ready).then_some("Buffering video…");
                    return;
                }
                Err(_) => self.fallback(),
            }
        }
        if self.active != Some(VideoBackendKind::FfmpegNative) {
            return;
        }
        let Some(bounds) = self.viewport else { return };
        if bounds.size.width <= Pixels::ZERO || bounds.size.height <= Pixels::ZERO {
            return;
        }
        let ffmpeg = self.ffmpeg.as_mut().expect("selected FFmpeg backend");
        ffmpeg.clear_retired(window);
        let source = self.source.as_ref().expect("active source");
        let dimensions = decode_size(&source.format, bounds, window.scale_factor());
        self.status = match ffmpeg.sync(
            source,
            dimensions,
            self.position,
            self.playing,
            self.speed,
            allow_seek,
            |image| {
                let _ = window.drop_image(image);
            },
        ) {
            Ok(true) => None,
            Ok(false) => Some("Buffering video…"),
            Err(_) => Some("FFmpeg could not decode this stream."),
        };
    }
}

impl NativeVideoEngine for HybridVideoEngine {
    fn telemetry(&self) -> VideoTelemetry {
        let source = self.source.as_ref().map(|s| &s.format);
        let frame = self.current_frame();
        VideoTelemetry {
            decoder_label: self.label(),
            backend_kind: self.backend_kind(),
            frame_width: frame.as_ref().map(|f| f.width),
            frame_height: frame.as_ref().map(|f| f.height),
            frame_pts_ms: frame.map(|f| f.position_ms),
            source_width: source.map(|s| s.width),
            source_height: source.map(|s| s.height),
            source_fps: source.map(|s| s.fps),
            source_itag: source.map(|s| s.itag),
            source_bitrate: source.map(|s| s.bitrate),
            source_mime: source.map(|s| s.mime_type.clone()),
        }
    }

    fn label(&self) -> &'static str {
        match self.backend_kind() {
            VideoBackendKind::Mpv => "libmpv · Hardware video",
            VideoBackendKind::FfmpegNative => "FFmpeg · Native video",
            VideoBackendKind::Stub if self.ffmpeg_probe_pending() => {
                "Detecting native video decoder…"
            }
            VideoBackendKind::Stub => StubVideoEngine::LABEL,
        }
    }

    fn backend_kind(&self) -> VideoBackendKind {
        self.active
            .filter(|_| self.source.is_some())
            .unwrap_or_else(|| {
                if self.mpv.is_some() {
                    VideoBackendKind::Mpv
                } else if self.ffmpeg.is_some()
                    || matches!(&*self.ffmpeg_probe.lock(), FfmpegProbeState::Ready(Some(_)))
                {
                    VideoBackendKind::FfmpegNative
                } else {
                    VideoBackendKind::Stub
                }
            })
    }

    fn load(
        &mut self,
        streams: &VideoStreamCatalog,
        base: &str,
        token: &str,
        position: u64,
    ) -> Result<()> {
        self.load_preferred(streams, base, token, position, "auto", None)
    }

    fn load_preferred(
        &mut self,
        streams: &VideoStreamCatalog,
        base: &str,
        token: &str,
        position: u64,
        quality: &str,
        direct: Option<DirectVideoSource<'_>>,
    ) -> Result<()> {
        self.stop(None);
        self.select_backend();
        if self.active == Some(VideoBackendKind::Stub) {
            if self.ffmpeg_probe_pending() {
                // Allow background probe to complete on upcoming ticks; preserve source load cleanly.
                let format = select_video_format_for_quality(&streams.formats, quality)
                    .ok_or_else(|| anyhow::anyhow!("No playable video formats are available."))?;
                let (url, user_agent) =
                    stream_endpoint(base, &streams.video_id, token, format.itag)
                        .map(|url| (url, None))
                        .or_else(|| {
                            let direct = direct?;
                            let url = validate_direct_url(direct.url)?;
                            let user_agent = direct
                                .user_agent
                                .map(str::trim)
                                .filter(|agent| {
                                    !agent.is_empty() && !agent.chars().any(char::is_control)
                                })
                                .map(str::to_owned);
                            Some((url, user_agent))
                        })
                        .ok_or_else(|| {
                            anyhow::anyhow!("The video stream endpoint is unavailable.")
                        })?;
                self.source = Some(Source {
                    url,
                    user_agent,
                    format: format.clone(),
                });
                self.position = position;
                self.status = Some("Detecting native video decoder…");
                return Ok(());
            }
            bail!(NO_VIDEO_DECODER);
        }
        let format = select_video_format_for_quality(&streams.formats, quality)
            .ok_or_else(|| anyhow::anyhow!("No playable video formats are available."))?;
        let (url, user_agent) = stream_endpoint(base, &streams.video_id, token, format.itag)
            .map(|url| (url, None))
            .or_else(|| {
                let direct = direct?;
                let url = validate_direct_url(direct.url)?;
                let user_agent = direct
                    .user_agent
                    .map(str::trim)
                    .filter(|agent| !agent.is_empty() && !agent.chars().any(char::is_control))
                    .map(str::to_owned);
                Some((url, user_agent))
            })
            .ok_or_else(|| anyhow::anyhow!("The video stream endpoint is unavailable."))?;
        self.source = Some(Source {
            url,
            user_agent,
            format: format.clone(),
        });
        self.position = position;
        self.status = Some("Buffering video…");
        Ok(())
    }

    fn play(&mut self) -> Result<()> {
        self.playing = true;
        Ok(())
    }

    fn pause(&mut self) -> Result<()> {
        self.playing = false;
        Ok(())
    }

    fn seek(&mut self, position_ms: u64) -> Result<()> {
        self.position = position_ms;
        if let Some(mpv) = &mut self.mpv {
            mpv.request_seek(position_ms);
        }
        if let Some(ffmpeg) = &mut self.ffmpeg {
            ffmpeg.restart = true;
        }
        Ok(())
    }

    fn set_speed(&mut self, speed: f32) {
        let speed = rytm_core::state::clamp_playback_rate(speed);
        if speed != self.speed
            && let Some(ffmpeg) = &mut self.ffmpeg
        {
            // The picture may be small because the decoder could not keep up with the old speed.
            if ffmpeg.downscale_fallback
                && let Some(decoder) = &mut ffmpeg.decoder
            {
                decoder.restore_full_size = !exceeds_720p(decoder.dimensions);
            }
            if let (Some(source), Some(decoder)) = (&self.source, &mut ffmpeg.decoder) {
                let target_fps = effective_decode_fps(source.format.fps, speed);
                if decoder.decode_fps != target_fps {
                    if decoder.decode_fps < target_fps {
                        decoder.restore_full_size = true;
                    }
                    ffmpeg.failed_resize = None;
                    ffmpeg.resize_pending = true;
                }
            }
            ffmpeg.downscale_fallback = false;
            ffmpeg.consecutive_reseeks = 0;
        }
        self.speed = speed;
    }

    fn set_viewport_rect(&mut self, bounds: Bounds<Pixels>, window: &mut Window) {
        self.viewport = Some(bounds);
        self.adopt_probed_ffmpeg();
        if self.active == Some(VideoBackendKind::Stub) && self.ffmpeg.is_some() {
            self.active = Some(VideoBackendKind::FfmpegNative);
        }
        if self.active == Some(VideoBackendKind::Mpv) {
            self.present(window, false);
        } else if self.viewport_hidden() {
            if let Some(engine) = &mut self.ffmpeg {
                engine.resize_pending = false;
                engine.standby = None;
                engine.standby_pending = None;
            }
        } else if let (Some(source), Some(engine)) = (&self.source, &mut self.ffmpeg) {
            let target = engine.target_dimensions(decode_size(
                &source.format,
                bounds,
                window.scale_factor(),
            ));
            engine.resize_pending = engine.needs_resize(target)
                || engine.needs_fps_change(source.format.fps, self.speed, target);
        }
    }

    fn sync_clock(&mut self, position: u64, playing: bool, speed: f32, window: &mut Window) {
        if let Some(ffmpeg) = &mut self.ffmpeg {
            ffmpeg.clear_retired(window);
        }
        self.position = position;
        self.playing = playing;
        self.set_speed(speed);
        self.present(window, true);
    }

    fn set_caption_vtt(&mut self, vtt: Option<&str>) {
        self.captions = vtt.map(parse_webvtt).unwrap_or_default();
    }

    fn active_caption(&self, position_ms: u64) -> Option<String> {
        active_caption(&self.captions, position_ms)
    }

    fn stop(&mut self, window: Option<&mut Window>) {
        self.source = None;
        self.viewport = None;
        self.playing = false;
        self.status = None;
        if let Some(mpv) = &mut self.mpv {
            mpv.stop();
        }
        if let Some(ffmpeg) = &mut self.ffmpeg {
            ffmpeg.stop(window);
        }
    }

    fn current_frame(&self) -> Option<VideoFrame> {
        if self.active != Some(VideoBackendKind::FfmpegNative) || self.source.is_none() {
            return None;
        }
        self.ffmpeg.as_ref()?.current.clone()
    }

    fn is_loaded(&self) -> bool {
        self.source.is_some()
    }

    fn status(&self) -> Option<&str> {
        self.status
    }

    fn viewport_hidden(&self) -> bool {
        self.viewport.is_some_and(|bounds| {
            bounds.size.width <= Pixels::ZERO || bounds.size.height <= Pixels::ZERO
        })
    }

    fn needs_frame_poll(&self) -> bool {
        self.source.is_some()
            && !self.viewport_hidden()
            && match self.active {
                Some(VideoBackendKind::FfmpegNative) => {
                    self.ffmpeg.as_ref().is_some_and(|engine| {
                        !engine.failed
                            && (engine.current.is_none()
                                || engine.standby.is_some()
                                || engine.resize_pending
                                || engine.restart)
                    })
                }
                Some(VideoBackendKind::Mpv) => self.status.is_some(),
                _ => self.status == Some("Detecting native video decoder…"),
            }
    }

    fn retry_decoder_discovery(&mut self) {
        if self.mpv.is_none() && self.ffmpeg.is_none() {
            self.mpv = mpv::MpvBackend::probe();
            let mut probe = self.ffmpeg_probe.lock();
            if self.mpv.is_none() && *probe == FfmpegProbeState::Ready(None) {
                *probe = FfmpegProbeState::Pending;
                drop(probe);
                spawn_ffmpeg_probe(Arc::clone(&self.ffmpeg_probe));
            }
        }
    }
}

const FFMPEG_CANDIDATE_PROBE_TIMEOUT: Duration = Duration::from_millis(1500);
const FFMPEG_DISCOVERY_DEADLINE: Duration = Duration::from_secs(5);

fn raw_ffmpeg_candidates(
    configured: Option<PathBuf>,
    path_var: Option<&std::ffi::OsStr>,
    home: Option<&std::ffi::OsStr>,
    userprofile: Option<&std::ffi::OsStr>,
) -> Vec<PathBuf> {
    let exe = if cfg!(windows) {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    };
    let mut raw = Vec::new();
    if let Some(configured) = configured.filter(|p| p.is_absolute()) {
        raw.push(configured);
    }
    if let Some(path_var) = path_var {
        for dir in std::env::split_paths(path_var) {
            if dir.as_os_str().is_empty() || !dir.is_absolute() {
                continue;
            }
            raw.push(dir.join(exe));
        }
    }
    #[cfg(unix)]
    {
        for p in ["/opt/homebrew/bin/ffmpeg", "/usr/local/bin/ffmpeg"] {
            raw.push(PathBuf::from(p));
        }
        if let Some(home) = home.map(PathBuf::from).filter(|p| p.is_absolute()) {
            raw.push(home.join(".local/bin/ffmpeg"));
        }
        raw.push(PathBuf::from("/usr/bin/ffmpeg"));
    }
    if let Some(home) = userprofile
        .or(home)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    {
        raw.push(home.join(".raea").join("bin").join("ffmpeg.exe"));
        raw.push(home.join(".raea").join("bin").join("ffmpeg"));
    }
    raw
}

fn filter_and_dedup_ffmpeg_candidates(raw: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    let mut seen = Vec::new();
    for path in raw {
        if !path.is_absolute() || !path.is_file() {
            continue;
        }
        let canon = path.canonicalize().unwrap_or_else(|_| path.clone());
        if !seen.contains(&canon) {
            seen.push(canon);
            candidates.push(path);
        }
    }
    candidates
}

fn ffmpeg_candidates() -> Vec<PathBuf> {
    let raw = raw_ffmpeg_candidates(
        std::env::var_os("RYTM_FFMPEG_PATH").map(PathBuf::from),
        std::env::var_os("PATH").as_deref(),
        std::env::var_os("HOME").as_deref(),
        std::env::var_os("USERPROFILE").as_deref(),
    );
    filter_and_dedup_ffmpeg_candidates(raw)
}

fn resolve_ffmpeg() -> Option<PathBuf> {
    let deadline = Instant::now() + FFMPEG_DISCOVERY_DEADLINE;
    ffmpeg_candidates().into_iter().find(|path| {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return false;
        }
        ffmpeg_supports_streams_with_timeout(path, remaining.min(FFMPEG_CANDIDATE_PROBE_TIMEOUT))
    })
}

fn ffmpeg_supports_streams_with_timeout(path: &Path, timeout: Duration) -> bool {
    let Ok(mut child) = ffmpeg_command(path)
        .args(["-hide_banner", "-protocols"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    let Some(mut stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return false;
    };
    let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(1);
    if thread::Builder::new()
        .name("cinema-ffmpeg-protocols".into())
        .spawn(move || {
            let mut buf = Vec::with_capacity(16 * 1024);
            let _ = stdout.by_ref().take(256 * 1024).read_to_end(&mut buf);
            let _ = tx.send(buf);
        })
        .is_err()
    {
        let _ = child.kill();
        let _ = child.wait();
        return false;
    }
    let deadline = Instant::now() + timeout;
    let exited_ok = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
            Ok(None) => thread::sleep(Duration::from_millis(10)),
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    let out = if exited_ok {
        rx.recv_timeout(Duration::from_millis(250))
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let protocols = String::from_utf8_lossy(&out);
    let inputs = protocols
        .split_once("Output:")
        .map_or(protocols.as_ref(), |(inputs, _)| inputs);
    exited_ok
        && ["http", "https", "pipe"]
            .iter()
            .all(|name| inputs.lines().any(|line| line.trim() == *name))
}

const PROXY_ENV_VARS: &[&str] = &[
    "http_proxy",
    "HTTP_PROXY",
    "https_proxy",
    "HTTPS_PROXY",
    "all_proxy",
    "ALL_PROXY",
    "no_proxy",
    "NO_PROXY",
];

fn ffmpeg_command(binary: &Path) -> Command {
    let mut command = Command::new(binary);
    for key in PROXY_ENV_VARS {
        command.env_remove(key);
    }
    command.env("no_proxy", "*").env("NO_PROXY", "*");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    command.stdin(Stdio::null());
    command
}

#[allow(dead_code)]
fn trusted_unix_mpv_candidates() -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    #[cfg(target_os = "macos")]
    {
        if let Some(dir) = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Path::to_path_buf))
        {
            candidates.push(dir.join("../Frameworks/libmpv.2.dylib"));
            candidates.push(dir.join("libmpv.2.dylib"));
        }
        candidates.push(PathBuf::from("/opt/homebrew/lib/libmpv.2.dylib"));
        candidates.push(PathBuf::from("/usr/local/lib/libmpv.2.dylib"));
    }
    #[cfg(not(target_os = "macos"))]
    {
        if let Some(dir) = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Path::to_path_buf))
        {
            candidates.push(dir.join("libmpv.so.2"));
        }
        candidates.push(PathBuf::from("/usr/lib/x86_64-linux-gnu/libmpv.so.2"));
        candidates.push(PathBuf::from("/usr/lib/aarch64-linux-gnu/libmpv.so.2"));
        candidates.push(PathBuf::from("/usr/lib64/libmpv.so.2"));
        candidates.push(PathBuf::from("/usr/lib/libmpv.so.2"));
        candidates.push(PathBuf::from("/usr/local/lib/libmpv.so.2"));
    }
    candidates
}

fn decode_size(format: &VideoFormatInfo, bounds: Bounds<Pixels>, scale_factor: f32) -> (u32, u32) {
    let (max_w, max_h) = if format.fps > 30 {
        (1920.0, 1080.0)
    } else {
        (2560.0, 1440.0)
    };
    let viewport_width = f64::from((f32::from(bounds.size.width) * scale_factor).clamp(2.0, max_w));
    let viewport_height =
        f64::from((f32::from(bounds.size.height) * scale_factor).clamp(2.0, max_h));
    let even = |size: f64| ((size / 2.0).floor() as u32 * 2).max(2);
    if format.width == 0 || format.height == 0 {
        let w = viewport_width.min(viewport_height * (16.0 / 9.0));
        let h = w * (9.0 / 16.0);
        return (even(w), even(h));
    }
    let width = f64::from(format.width);
    let height = f64::from(format.height);
    let scale = (viewport_width / width)
        .min(viewport_height / height)
        .min(1.0);
    (even(width * scale), even(height * scale))
}

fn build_video_filter_graph(
    width: u32,
    height: u32,
    fps: u32,
    source_width: u32,
    source_height: u32,
) -> String {
    let scaling_down = source_width > width || source_height > height;
    let mut filters = if width <= 1920 && height <= 1080 {
        let mut f = format!("scale={width}:{height}:flags=lanczos+accurate_rnd+full_chroma_int");
        if scaling_down && width >= 640 {
            f.push_str(",unsharp=3:3:0.22:3:3:0.0");
        }
        f
    } else {
        format!("scale={width}:{height}:flags=bicubic+accurate_rnd")
    };
    filters.push_str(&format!(",fps={fps}"));
    filters
}

static NEXT_DECODER_SESSION: AtomicU64 = AtomicU64::new(1);
const DECODER_FRAME_QUEUE_CAP: usize = 4;

fn effective_decode_fps(source_fps: u32, speed: f32) -> u32 {
    let base_fps = if source_fps == 0 {
        30
    } else {
        source_fps.min(60)
    };
    if !speed.is_finite() || speed <= 1.25 {
        return base_fps;
    }
    let capped = ((60.0 / f64::from(speed)).floor() as u32).max(12);
    capped.min(base_fps)
}

struct RawFrame {
    session_id: u64,
    pts_ms: u64,
    pixels: Vec<u8>,
}

struct Decoder {
    session_id: u64,
    child: Option<Child>,
    receiver: Option<mpsc::Receiver<RawFrame>>,
    recycle: Option<mpsc::SyncSender<Vec<u8>>>,
    reader: Option<JoinHandle<()>>,
    dimensions: (u32, u32),
    decode_fps: u32,
    restore_full_size: bool,
    started: Instant,
    first_frame_at: Option<Instant>,
    exhausted: bool,
}

impl Decoder {
    fn recycle_buffer(&self, buf: Vec<u8>) {
        if buf.capacity() > 0
            && let Some(recycle) = &self.recycle
        {
            let _ = recycle.try_send(buf);
        }
    }

    fn try_frame(&mut self, now: Instant) -> Option<RawFrame> {
        let rx = self.receiver.as_ref()?;
        let recycle = self.recycle.as_ref();
        loop {
            match rx.try_recv() {
                Ok(frame) if frame.session_id == self.session_id => {
                    self.first_frame_at.get_or_insert(now);
                    return Some(frame);
                }
                Ok(stale) => {
                    if stale.pixels.capacity() > 0
                        && let Some(tx) = recycle
                    {
                        let _ = tx.try_send(stale.pixels);
                    }
                    continue;
                }
                Err(mpsc::TryRecvError::Empty) => {
                    if self.first_frame_at.is_none()
                        && now.saturating_duration_since(self.started) >= FIRST_FRAME_TIMEOUT
                    {
                        self.exhausted = true;
                    }
                    return None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.exhausted = true;
                    return None;
                }
            }
        }
    }

    fn start(
        binary: &Path,
        source: &Source,
        dimensions: (u32, u32),
        position: u64,
        speed: f32,
        hardware: bool,
    ) -> Result<Self> {
        let session_id = NEXT_DECODER_SESSION.fetch_add(1, Ordering::Relaxed);
        let (width, height) = dimensions;
        let fps = effective_decode_fps(source.format.fps, speed);
        let frame_bytes = width as usize * height as usize * 4;
        let seconds = format_seconds(position);
        let filters = build_video_filter_graph(
            width,
            height,
            fps,
            source.format.width,
            source.format.height,
        );
        let mut command = ffmpeg_command(binary);
        command.args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-nostdin",
            "-filter_threads",
            "4",
            "-threads",
            "4",
        ]);
        if hardware {
            command.args(["-hwaccel", "auto"]);
        }
        command.args([
            "-protocol_whitelist",
            "http,https,tcp,tls,crypto",
            "-rw_timeout",
            "10000000",
            "-multiple_requests",
            "0",
        ]);
        if source.url.scheme() == "https" {
            command.args(["-tls_verify", "1"]);
        }
        if let Some(user_agent) = &source.user_agent {
            command.args(["-user_agent", user_agent]);
        }
        if position > 0 {
            command.args(["-ss", &seconds]);
        }
        let mut child = command
            .args([
                "-i",
                source.url.as_str(),
                "-map",
                "0:v:0",
                "-an",
                "-sn",
                "-dn",
                "-vf",
                &filters,
                "-pix_fmt",
                "bgra",
                "-f",
                "rawvideo",
                "pipe:1",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut stdout = child.stdout.take().expect("piped FFmpeg output");
        let (sender, receiver) = mpsc::sync_channel(DECODER_FRAME_QUEUE_CAP);
        let (recycle_tx, recycle_rx) = mpsc::sync_channel::<Vec<u8>>(DECODER_FRAME_QUEUE_CAP);
        let reader = match thread::Builder::new()
            .name("cinema-ffmpeg".into())
            .spawn(move || {
                for index in 0_u64.. {
                    let mut pixels = match recycle_rx.try_recv() {
                        Ok(mut buf) => {
                            if buf.len() != frame_bytes {
                                buf.resize(frame_bytes, 0);
                            }
                            buf
                        }
                        Err(_) => vec![0; frame_bytes],
                    };
                    if stdout.read_exact(&mut pixels).is_err() {
                        break;
                    }
                    let pts_ms =
                        position.saturating_add(index.saturating_mul(1000) / u64::from(fps));
                    if sender
                        .send(RawFrame {
                            session_id,
                            pts_ms,
                            pixels,
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            }) {
            Ok(reader) => reader,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error.into());
            }
        };
        Ok(Self {
            session_id,
            child: Some(child),
            receiver: Some(receiver),
            recycle: Some(recycle_tx),
            reader: Some(reader),
            dimensions,
            decode_fps: fps,
            restore_full_size: false,
            started: Instant::now(),
            first_frame_at: None,
            exhausted: false,
        })
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        self.recycle = None;
        let receiver = self.receiver.take();
        let child = self.child.take();
        let reader = self.reader.take();
        if let Some(mut child) = child {
            let _ = child.kill();
            if let Err(error) = thread::Builder::new()
                .name("cinema-ffmpeg-reaper".into())
                .spawn(move || {
                    drop(receiver);
                    let _ = child.wait();
                    if let Some(reader) = reader {
                        let _ = reader.join();
                    }
                })
            {
                tracing::warn!(%error, "could not spawn FFmpeg reaper thread");
            }
        } else {
            drop(receiver);
            if let Some(reader) = reader {
                let _ = thread::Builder::new()
                    .name("cinema-ffmpeg-reaper".into())
                    .spawn(move || {
                        let _ = reader.join();
                    });
            }
        }
    }
}

fn exceeds_720p((width, height): (u32, u32)) -> bool {
    width > 1280 || height > 720
}

fn cap_dimensions_720p(dimensions: (u32, u32)) -> (u32, u32) {
    let (w, h) = dimensions;
    if w == 0 || h == 0 || !exceeds_720p(dimensions) {
        return dimensions;
    }
    let scale = (1280.0 / f64::from(w)).min(720.0 / f64::from(h));
    let even = |val: f64| ((val / 2.0).floor() as u32 * 2).max(2);
    (even(f64::from(w) * scale), even(f64::from(h) * scale))
}

fn frame_replaces_current(current: Option<(u64, u64)>, session_id: u64, pts_ms: u64) -> bool {
    !matches!(current, Some((cur_session, cur_pts)) if cur_session == session_id && cur_pts > pts_ms)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MidstreamReconnect {
    Unarmed,
    Ready,
    Spent,
}

struct FfmpegFrameBackend {
    binary: PathBuf,
    decoder: Option<Decoder>,
    pending: Option<RawFrame>,
    standby: Option<Decoder>,
    standby_pending: Option<RawFrame>,
    failed_resize: Option<(u32, u32)>,
    resize_pending: bool,
    current: Option<VideoFrame>,
    retired: Vec<Arc<RenderImage>>,
    restart: bool,
    last_clock: Option<(Instant, u64)>,
    consecutive_reseeks: u8,
    downscale_fallback: bool,
    hardware: bool,
    midstream_reconnect: MidstreamReconnect,
    paused_since: Option<Instant>,
    hibernated_while_paused: bool,
    /// One more start is owed to the decoder that follows a start-up a restart cut short. A
    /// start right after such a cut has been seen to fail where the same start a moment later
    /// worked. A start that fails on its own gets no second try, which would only double the
    /// wait for a stream that is not there.
    spare_start: bool,
    failed: bool,
}

impl FfmpegFrameBackend {
    fn new(binary: PathBuf) -> Self {
        Self {
            binary,
            decoder: None,
            pending: None,
            standby: None,
            standby_pending: None,
            failed_resize: None,
            resize_pending: false,
            current: None,
            retired: Vec::new(),
            restart: false,
            last_clock: None,
            consecutive_reseeks: 0,
            downscale_fallback: false,
            hardware: true,
            midstream_reconnect: MidstreamReconnect::Unarmed,
            paused_since: None,
            hibernated_while_paused: false,
            spare_start: false,
            failed: false,
        }
    }

    fn clear_retired(&mut self, window: &mut Window) {
        for image in self.retired.drain(..) {
            let _ = window.drop_image(image);
        }
    }

    fn stop(&mut self, window: Option<&mut Window>) {
        self.decoder = None;
        self.pending = None;
        self.standby = None;
        self.standby_pending = None;
        self.failed_resize = None;
        self.resize_pending = false;
        if let Some(frame) = self.current.take() {
            self.retired.push(frame.image);
        }
        if let Some(window) = window {
            self.clear_retired(window);
        }
        self.restart = false;
        self.last_clock = None;
        self.consecutive_reseeks = 0;
        self.downscale_fallback = false;
        self.hardware = true;
        self.midstream_reconnect = MidstreamReconnect::Unarmed;
        self.paused_since = None;
        self.hibernated_while_paused = false;
        self.spare_start = false;
        self.failed = false;
    }

    /// Drops every decoder and the picture, for a start at another position.
    fn begin_restart(&mut self, mut retire_image: impl FnMut(Arc<RenderImage>)) {
        // A decoder without a picture was still starting, and this restart cuts it short.
        let cut_short = [&self.decoder, &self.standby]
            .into_iter()
            .flatten()
            .any(|decoder| decoder.first_frame_at.is_none());
        self.spare_start |= cut_short;
        self.midstream_reconnect = MidstreamReconnect::Unarmed;
        self.paused_since = None;
        self.hibernated_while_paused = false;
        self.failed_resize = None;
        self.decoder = None;
        self.pending = None;
        self.standby = None;
        self.standby_pending = None;
        self.restart = false;
        self.failed = false;
        self.consecutive_reseeks = 0;
        if let Some(frame) = self.current.take() {
            retire_image(frame.image);
        }
    }

    /// A decoder ended without a picture. True when another one may start in its place: first
    /// without hardware decoding, then with the start a cut-short start-up is owed.
    fn may_start_again(&mut self) -> bool {
        std::mem::take(&mut self.hardware) || std::mem::take(&mut self.spare_start)
    }

    fn target_dimensions(&self, dimensions: (u32, u32)) -> (u32, u32) {
        if self.downscale_fallback {
            cap_dimensions_720p(dimensions)
        } else {
            dimensions
        }
    }

    fn needs_resize(&self, target: (u32, u32)) -> bool {
        self.failed_resize != Some(target)
            && self.decoder.as_ref().is_some_and(|decoder| {
                let (width, height) = decoder.dimensions;
                width.abs_diff(target.0) >= 128
                    || height.abs_diff(target.1) >= 128
                    || (decoder.restore_full_size && exceeds_720p(target))
            })
    }

    fn needs_fps_change(&self, source_fps: u32, speed: f32, target: (u32, u32)) -> bool {
        self.failed_resize != Some(target)
            && self.decoder.as_ref().is_some_and(|decoder| {
                decoder.decode_fps != effective_decode_fps(source_fps, speed)
            })
    }

    fn poll_standby(&mut self, now: Instant) {
        let Some(standby) = self.standby.as_mut() else {
            return;
        };
        if self.standby_pending.is_none() {
            self.standby_pending = standby.try_frame(now);
        }
        if standby.exhausted && standby.first_frame_at.is_none() {
            self.failed_resize = Some(standby.dimensions);
            self.standby = None;
            self.standby_pending = None;
        }
    }

    fn reseek_dimensions(&mut self, dimensions: (u32, u32), now: Instant) -> Option<(u32, u32)> {
        if self.standby.as_ref().is_some_and(|standby| {
            now.saturating_duration_since(standby.started) <= Duration::from_secs(3)
        }) {
            return None;
        }
        self.consecutive_reseeks = self.consecutive_reseeks.saturating_add(1);
        if self.consecutive_reseeks >= 2 && exceeds_720p(dimensions) {
            self.downscale_fallback = true;
        }
        Some(self.target_dimensions(dimensions))
    }

    #[allow(clippy::too_many_arguments)]
    fn sync(
        &mut self,
        source: &Source,
        dimensions: (u32, u32),
        position: u64,
        playing: bool,
        speed: f32,
        allow_seek: bool,
        retire_image: impl FnMut(Arc<RenderImage>),
    ) -> Result<bool> {
        self.sync_at(
            source,
            dimensions,
            position,
            playing,
            speed,
            allow_seek,
            Instant::now(),
            retire_image,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn sync_at(
        &mut self,
        source: &Source,
        dimensions: (u32, u32),
        position: u64,
        playing: bool,
        speed: f32,
        allow_seek: bool,
        now: Instant,
        mut retire_image: impl FnMut(Arc<RenderImage>),
    ) -> Result<bool> {
        let jump = allow_seek
            && self.last_clock.is_some_and(|(when, previous)| {
                let elapsed = (now.saturating_duration_since(when).as_secs_f64()
                    * 1000.0
                    * f64::from(speed)) as u64;
                position < previous.saturating_sub(150)
                    || position > previous.saturating_add(elapsed + RESEEK_MS)
            });
        if allow_seek {
            self.last_clock = Some((now, position));
        }
        if self.restart || jump {
            self.begin_restart(&mut retire_image);
        }
        if self.failed {
            bail!("FFmpeg failed to open the video stream");
        }
        if playing {
            self.paused_since = None;
            self.hibernated_while_paused = false;
        } else if self.hibernated_while_paused && self.current.is_some() && !jump && !self.restart {
            return Ok(true);
        } else if self.current.is_some() && self.decoder.is_some() {
            let since = *self.paused_since.get_or_insert(now);
            if now.saturating_duration_since(since) >= Duration::from_secs(5) {
                self.decoder = None;
                self.pending = None;
                self.standby = None;
                self.standby_pending = None;
                self.resize_pending = false;
                self.hibernated_while_paused = true;
                return Ok(true);
            }
        }
        let target_dims = self.target_dimensions(dimensions);
        let target_fps = effective_decode_fps(source.format.fps, speed);
        if self.failed_resize != Some(target_dims) {
            self.failed_resize = None;
        }
        if self
            .standby
            .as_ref()
            .is_some_and(|s| s.dimensions != target_dims || s.decode_fps != target_fps)
        {
            self.standby = None;
            self.standby_pending = None;
        }
        self.poll_standby(now);

        if self.decoder.is_none() {
            if self.standby.is_some() {
                self.decoder = self.standby.take();
                self.pending = self.standby_pending.take();
            } else {
                match Decoder::start(
                    &self.binary,
                    source,
                    target_dims,
                    position,
                    speed,
                    self.hardware,
                ) {
                    Ok(decoder) => self.decoder = Some(decoder),
                    Err(error) => {
                        // The next call starts it once more.
                        if std::mem::take(&mut self.spare_start) {
                            return Ok(self.current.is_some());
                        }
                        self.failed = true;
                        return Err(error);
                    }
                }
            }
        } else if (self.needs_resize(target_dims)
            || self.needs_fps_change(source.format.fps, speed, target_dims))
            && self.standby.is_none()
            && self.decoder.as_ref().is_some_and(|decoder| {
                now.saturating_duration_since(decoder.started) >= Duration::from_millis(350)
            })
        {
            self.standby_pending = None;
            self.standby = Decoder::start(
                &self.binary,
                source,
                target_dims,
                position,
                speed,
                self.hardware,
            )
            .ok();
            if self.standby.is_none() {
                self.failed_resize = Some(target_dims);
                self.resize_pending = false;
            }
            self.poll_standby(now);
        }

        if self
            .standby
            .as_ref()
            .is_some_and(|s| s.first_frame_at.is_some() && self.standby_pending.is_some())
        {
            self.decoder = self.standby.take();
            self.pending = self.standby_pending.take();
            self.resize_pending = false;
        }

        let decoder = self.decoder.as_mut().expect("active FFmpeg decoder");
        if decoder.exhausted {
            if decoder
                .child
                .as_mut()
                .and_then(|c| c.try_wait().ok().flatten())
                .is_some_and(|status| !status.success())
            {
                let had_frame = decoder.first_frame_at.is_some();
                self.decoder = None;
                if had_frame && self.midstream_reconnect == MidstreamReconnect::Ready {
                    self.midstream_reconnect = MidstreamReconnect::Spent;
                    return Ok(self.current.is_some());
                }
                if self.hardware {
                    self.hardware = false;
                    return Ok(self.current.is_some());
                }
                self.failed = true;
                bail!("FFmpeg stopped before the stream ended");
            }
            return Ok(self.current.is_some());
        }
        let mut candidate: Option<RawFrame> = None;
        for _ in 0..32 {
            if self.pending.is_none() {
                let Some(frame) = decoder.try_frame(now) else {
                    break;
                };
                self.pending = Some(frame);
            }
            let frame_pts = self.pending.as_ref().expect("pending frame").pts_ms;
            if frame_pts > position {
                break;
            }
            if let Some(skipped) = candidate.replace(self.pending.take().expect("pending frame")) {
                decoder.recycle_buffer(skipped.pixels);
            }
        }
        if decoder.first_frame_at.is_some() {
            self.spare_start = false;
            if self.midstream_reconnect == MidstreamReconnect::Unarmed {
                self.midstream_reconnect = MidstreamReconnect::Ready;
            }
        } else if decoder.exhausted {
            self.decoder = None;
            self.standby = None;
            self.standby_pending = None;
            if self.may_start_again() {
                return Ok(false);
            }
            self.failed = true;
            bail!("FFmpeg did not produce a video frame");
        }
        if let Some(frame) = candidate {
            let drift = compute_av_drift_decision(frame.pts_ms, position);
            if playing
                && allow_seek
                && !decoder.exhausted
                && decoder.first_frame_at.is_some_and(|first| {
                    now.saturating_duration_since(first) > Duration::from_millis(2500)
                })
                && drift == AvDriftDecision::Reseek
            {
                decoder.recycle_buffer(frame.pixels);
                if let Some(next_dims) = self.reseek_dimensions(dimensions, now) {
                    self.standby = None;
                    self.standby_pending = None;
                    self.standby = Decoder::start(
                        &self.binary,
                        source,
                        next_dims,
                        position,
                        speed,
                        self.hardware,
                    )
                    .ok();
                }
                return Ok(self.current.is_some());
            }
            if drift != AvDriftDecision::Reseek {
                self.consecutive_reseeks = 0;
            }
            let current_key = self
                .current
                .as_ref()
                .map(|current| (current.session_id, current.position_ms));
            if frame_replaces_current(current_key, decoder.session_id, frame.pts_ms) {
                let (width, height) = decoder.dimensions;
                let pixels = image::RgbaImage::from_raw(width, height, frame.pixels)
                    .expect("fixed-size BGRA frame");
                let image = Arc::new(RenderImage::new([image::Frame::new(pixels)]));
                let old = self.current.replace(VideoFrame {
                    session_id: decoder.session_id,
                    position_ms: frame.pts_ms,
                    width,
                    height,
                    image,
                });
                if let Some(old) = old {
                    retire_image(old.image);
                }
            } else {
                decoder.recycle_buffer(frame.pixels);
            }
        }
        if !playing && self.current.is_some() && self.decoder.is_some() {
            self.paused_since.get_or_insert(now);
        }
        Ok(self.current.is_some())
    }
}

fn format_seconds(milliseconds: u64) -> String {
    format!("{}.{:03}", milliseconds / 1000, milliseconds % 1000)
}

mod mpv {
    use super::{AvDriftDecision, Source, compute_av_drift_decision, format_seconds};
    use std::{
        ffi::{CStr, CString, c_char, c_int, c_void},
        ptr,
        sync::Arc,
        thread,
        time::{Duration, Instant},
    };

    use anyhow::{Result, bail};
    use gpui::{Bounds, Pixels, Window};

    #[cfg(windows)]
    mod platform {
        use super::*;
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use std::{os::windows::ffi::OsStrExt, path::PathBuf};
        use windows::{
            Win32::{
                Foundation::HWND,
                UI::WindowsAndMessaging::{
                    CreateWindowExW, DestroyWindow, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE,
                    SWP_NOZORDER, SetWindowPos, ShowWindow, WINDOW_EX_STYLE, WS_CHILD,
                    WS_CLIPSIBLINGS, WS_DISABLED,
                },
            },
            core::w,
        };

        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
            fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
            fn FreeLibrary(module: *mut c_void) -> c_int;
        }

        pub(super) struct Library(*mut c_void);

        unsafe impl Send for Library {}
        unsafe impl Sync for Library {}

        static RETIRED_HWNDS: parking_lot::Mutex<Vec<usize>> = parking_lot::Mutex::new(Vec::new());

        pub(super) fn retire_hwnd_from_worker(raw: usize) {
            RETIRED_HWNDS.lock().push(raw);
        }

        pub(super) fn drain_retired_surfaces() {
            let pending = std::mem::take(&mut *RETIRED_HWNDS.lock());
            for raw in pending {
                // HWND was created on the Win32 UI thread and is destroyed on the Win32 UI thread after mpv termination.
                let _ = unsafe { DestroyWindow(HWND(raw as *mut c_void)) };
            }
        }

        impl Library {
            pub(super) fn open() -> Option<Self> {
                let application = std::env::current_exe().ok()?.parent()?.to_path_buf();
                let local = std::env::var_os("LOCALAPPDATA")
                    .map(|path| PathBuf::from(path).join("RustYouTubeMusic").join("bin"));
                [Some(application), local]
                    .into_iter()
                    .flatten()
                    .filter(|dir| dir.is_absolute())
                    .flat_map(|dir| [dir.join("libmpv-2.dll"), dir.join("mpv-2.dll")])
                    .filter(|path| path.is_file())
                    .find_map(|path| {
                        let absolute = path.canonicalize().ok()?;
                        let wide = absolute
                            .as_os_str()
                            .encode_wide()
                            .chain([0])
                            .collect::<Vec<_>>();
                        const SEARCH_DLL_LOAD_DIR: u32 = 0x100;
                        const SEARCH_APPLICATION_DIR: u32 = 0x200;
                        const SEARCH_SYSTEM32: u32 = 0x800;
                        let module = unsafe {
                            LoadLibraryExW(
                                wide.as_ptr(),
                                ptr::null_mut(),
                                SEARCH_DLL_LOAD_DIR | SEARCH_APPLICATION_DIR | SEARCH_SYSTEM32,
                            )
                        };
                        (!module.is_null()).then_some(Self(module))
                    })
            }

            pub(super) fn symbol(&self, name: &CStr) -> Option<*mut c_void> {
                let symbol = unsafe { GetProcAddress(self.0, name.as_ptr()) };
                (!symbol.is_null()).then_some(symbol)
            }
        }

        impl Drop for Library {
            fn drop(&mut self) {
                unsafe { FreeLibrary(self.0) };
            }
        }

        pub(super) struct Surface {
            hwnd: Option<HWND>,
            rect: Option<(i32, i32, i32, i32)>,
        }

        impl Surface {
            pub(super) fn new(window: &mut Window) -> Result<Self> {
                let handle = HasWindowHandle::window_handle(window)
                    .map_err(|_| anyhow::anyhow!("the native window handle is unavailable"))?;
                let RawWindowHandle::Win32(parent) = handle.as_raw() else {
                    bail!("a Win32 video surface is unavailable");
                };
                let parent = HWND(parent.hwnd.get() as *mut c_void);
                let hwnd = unsafe {
                    CreateWindowExW(
                        WINDOW_EX_STYLE(0),
                        w!("STATIC"),
                        w!(""),
                        WS_CHILD | WS_DISABLED | WS_CLIPSIBLINGS,
                        0,
                        0,
                        1,
                        1,
                        Some(parent),
                        None,
                        None,
                        None,
                    )
                }?;
                Ok(Self {
                    hwnd: Some(hwnd),
                    rect: None,
                })
            }

            pub(super) fn id(&self) -> usize {
                self.hwnd.map_or(0, |h| h.0 as u32 as usize)
            }

            pub(super) fn take_raw_hwnd(&mut self) -> Option<usize> {
                self.hwnd.take().map(|h| h.0 as usize)
            }

            pub(super) fn resize(&mut self, rect: (i32, i32, i32, i32)) -> Result<()> {
                if self.rect == Some(rect) {
                    return Ok(());
                }
                let Some(hwnd) = self.hwnd else {
                    return Ok(());
                };
                let (x, y, width, height) = rect;
                unsafe {
                    SetWindowPos(
                        hwnd,
                        None,
                        x,
                        y,
                        width,
                        height,
                        SWP_NOACTIVATE | SWP_NOZORDER,
                    )
                }?;
                self.rect = Some(rect);
                Ok(())
            }

            pub(super) fn show(&self, visible: bool) {
                if let Some(hwnd) = self.hwnd {
                    let _ = unsafe {
                        ShowWindow(hwnd, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE })
                    };
                }
            }
        }

        impl Drop for Surface {
            fn drop(&mut self) {
                if let Some(hwnd) = self.hwnd.take() {
                    let _ = unsafe { DestroyWindow(hwnd) };
                }
            }
        }
    }

    #[cfg(unix)]
    mod platform {
        use super::*;

        #[cfg_attr(any(target_os = "linux", target_os = "android"), link(name = "dl"))]
        unsafe extern "C" {
            fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
            fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
            fn dlclose(handle: *mut c_void) -> c_int;
        }

        pub(super) struct Library(*mut c_void);

        unsafe impl Send for Library {}
        unsafe impl Sync for Library {}

        #[cfg(unix)]
        pub(super) fn drain_retired_surfaces() {}

        impl Library {
            pub(super) fn named(name: &CStr) -> Option<Self> {
                let handle = unsafe { dlopen(name.as_ptr(), 2) };
                (!handle.is_null()).then_some(Self(handle))
            }

            pub(super) fn open() -> Option<Self> {
                for candidate in super::super::trusted_unix_mpv_candidates() {
                    if !candidate.is_absolute() || !candidate.is_file() {
                        continue;
                    }
                    let Ok(canonical) = candidate.canonicalize() else {
                        continue;
                    };
                    let Ok(c_path) =
                        std::ffi::CString::new(canonical.as_os_str().as_encoded_bytes())
                    else {
                        continue;
                    };
                    if let Some(lib) = Self::named(&c_path) {
                        return Some(lib);
                    }
                }
                None
            }

            pub(super) fn symbol(&self, name: &CStr) -> Option<*mut c_void> {
                let symbol = unsafe { dlsym(self.0, name.as_ptr()) };
                (!symbol.is_null()).then_some(symbol)
            }
        }

        impl Drop for Library {
            fn drop(&mut self) {
                unsafe { dlclose(self.0) };
            }
        }

        #[cfg(not(target_os = "macos"))]
        pub(super) use self::x11::Surface;

        #[cfg(not(target_os = "macos"))]
        mod x11 {
            use super::*;
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            use std::ffi::{c_uint, c_ulong};

            type WindowOp = unsafe extern "C" fn(*mut c_void, c_ulong) -> c_int;
            type DisplayOp = unsafe extern "C" fn(*mut c_void) -> c_int;
            type MoveResize =
                unsafe extern "C" fn(*mut c_void, c_ulong, c_int, c_int, c_uint, c_uint) -> c_int;

            pub(in crate::video::mpv) struct Surface {
                display: *mut c_void,
                window: c_ulong,
                rect: Option<(i32, i32, i32, i32)>,
                map: WindowOp,
                unmap: WindowOp,
                move_resize: MoveResize,
                flush: DisplayOp,
                close: DisplayOp,
                _xlib: Library,
            }

            unsafe impl Send for Surface {}

            impl Surface {
                pub(in crate::video::mpv) fn new(window: &mut Window) -> Result<Self> {
                    let handle = HasWindowHandle::window_handle(window)
                        .map_err(|_| anyhow::anyhow!("the native window handle is unavailable"))?;
                    let parent = match handle.as_raw() {
                        RawWindowHandle::Xlib(handle) => handle.window,
                        RawWindowHandle::Xcb(handle) => c_ulong::from(handle.window.get()),
                        _ => bail!("this window does not provide an X11 embedding surface"),
                    };
                    let library = Library::named(c"libX11.so.6")
                        .ok_or_else(|| anyhow::anyhow!("Xlib is unavailable"))?;
                    macro_rules! symbol {
                        ($name:expr, $kind:ty) => {{
                            let pointer = library.symbol($name).ok_or_else(|| {
                                anyhow::anyhow!("required Xlib symbol is unavailable")
                            })?;
                            unsafe { std::mem::transmute::<*mut c_void, $kind>(pointer) }
                        }};
                    }
                    let open = symbol!(
                        c"XOpenDisplay",
                        unsafe extern "C" fn(*const c_char) -> *mut c_void
                    );
                    let create = symbol!(
                        c"XCreateSimpleWindow",
                        unsafe extern "C" fn(
                            *mut c_void,
                            c_ulong,
                            c_int,
                            c_int,
                            c_uint,
                            c_uint,
                            c_uint,
                            c_ulong,
                            c_ulong,
                        ) -> c_ulong
                    );
                    let map = symbol!(c"XMapWindow", WindowOp);
                    let unmap = symbol!(c"XUnmapWindow", WindowOp);
                    let move_resize = symbol!(c"XMoveResizeWindow", MoveResize);
                    let flush = symbol!(c"XFlush", DisplayOp);
                    let close = symbol!(c"XCloseDisplay", DisplayOp);
                    let display = unsafe { open(ptr::null()) };
                    if display.is_null() {
                        bail!("the X11 display is unavailable")
                    }
                    let window = unsafe { create(display, parent, 0, 0, 1, 1, 0, 0, 0) };
                    if window == 0 {
                        unsafe { close(display) };
                        bail!("could not create an X11 video surface");
                    }
                    unsafe { flush(display) };
                    Ok(Self {
                        display,
                        window,
                        rect: None,
                        map,
                        unmap,
                        move_resize,
                        flush,
                        close,
                        _xlib: library,
                    })
                }

                pub(in crate::video::mpv) fn id(&self) -> usize {
                    self.window as usize
                }

                pub(in crate::video::mpv) fn resize(
                    &mut self,
                    rect: (i32, i32, i32, i32),
                ) -> Result<()> {
                    if self.rect == Some(rect) {
                        return Ok(());
                    }
                    let (x, y, width, height) = rect;
                    unsafe {
                        (self.move_resize)(
                            self.display,
                            self.window,
                            x,
                            y,
                            width as c_uint,
                            height as c_uint,
                        );
                        (self.flush)(self.display);
                    }
                    self.rect = Some(rect);
                    Ok(())
                }

                pub(in crate::video::mpv) fn show(&self, visible: bool) {
                    let action = if visible { self.map } else { self.unmap };
                    unsafe {
                        action(self.display, self.window);
                        (self.flush)(self.display);
                    }
                }
            }

            impl Drop for Surface {
                fn drop(&mut self) {
                    unsafe {
                        (self.close)(self.display);
                    }
                }
            }
        }

        #[cfg(target_os = "macos")]
        pub(super) use self::appkit::Surface;

        #[cfg(target_os = "macos")]
        mod appkit {
            use super::*;
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};

            type Object = *mut c_void;

            #[link(name = "objc")]
            unsafe extern "C" {
                fn objc_getClass(name: *const c_char) -> Object;
                fn sel_registerName(name: *const c_char) -> Object;
                fn objc_msgSend();
            }

            macro_rules! send {
                ($receiver:expr, $selector:expr, $result:ty $(, $arg:expr => $kind:ty)*) => {{
                    let method = std::mem::transmute::<unsafe extern "C" fn(),
                        unsafe extern "C" fn(Object, Object $(, $kind)*) -> $result>(objc_msgSend);
                    method($receiver, sel_registerName($selector.as_ptr()) $(, $arg)*)
                }};
            }

            #[repr(C)]
            struct Rect {
                x: f64,
                y: f64,
                width: f64,
                height: f64,
            }

            #[repr(C)]
            struct RenderParam {
                kind: c_int,
                data: *mut c_void,
            }

            impl RenderParam {
                fn new<T>(kind: c_int, data: &mut T) -> Self {
                    Self {
                        kind,
                        data: ptr::from_mut(data).cast(),
                    }
                }
                fn end() -> Self {
                    Self {
                        kind: 0,
                        data: ptr::null_mut(),
                    }
                }
            }

            #[repr(C)]
            struct GlInit {
                lookup: unsafe extern "C" fn(Object, *const c_char) -> Object,
                context: Object,
            }

            #[repr(C)]
            struct Framebuffer {
                id: c_int,
                width: c_int,
                height: c_int,
                internal_format: c_int,
            }

            struct Renderer {
                context: Object,
                update: unsafe extern "C" fn(Object) -> u64,
                render: unsafe extern "C" fn(Object, *mut RenderParam) -> c_int,
                swap: unsafe extern "C" fn(Object),
                free: unsafe extern "C" fn(Object),
                _gl: Library,
            }

            unsafe extern "C" fn gl_symbol(library: Object, name: *const c_char) -> Object {
                unsafe { dlsym(library, name) }
            }

            pub(in crate::video::mpv) struct Surface {
                parent: Object,
                view: Object,
                gl_context: Object,
                renderer: Option<Renderer>,
                rect: Option<(i32, i32, i32, i32)>,
                redraw: bool,
            }

            impl Surface {
                pub(in crate::video::mpv) fn new(window: &mut Window) -> Result<Self> {
                    let handle = HasWindowHandle::window_handle(window)
                        .map_err(|_| anyhow::anyhow!("the native window handle is unavailable"))?;
                    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
                        bail!("an AppKit video surface is unavailable")
                    };
                    let parent = handle.ns_view.as_ptr();
                    const ATTRIBUTES: [u32; 7] = [99, 0x3200, 73, 5, 8, 24, 0];
                    let view = unsafe {
                        let pixel_format = send!(
                            objc_getClass(c"NSOpenGLPixelFormat".as_ptr()),
                            c"alloc",
                            Object
                        );
                        let pixel_format = send!(pixel_format, c"initWithAttributes:", Object, ATTRIBUTES.as_ptr() => *const u32);
                        if pixel_format.is_null() {
                            bail!("AppKit could not create an accelerated OpenGL pixel format")
                        }
                        let view = send!(objc_getClass(c"NSOpenGLView".as_ptr()), c"alloc", Object);
                        let frame = Rect {
                            x: 0.0,
                            y: 0.0,
                            width: 1.0,
                            height: 1.0,
                        };
                        let view = send!(view, c"initWithFrame:pixelFormat:", Object, frame => Rect, pixel_format => Object);
                        send!(pixel_format, c"release", ());
                        view
                    };
                    if view.is_null() {
                        bail!("AppKit could not create the embedded video view")
                    }
                    let mut surface = Self {
                        parent,
                        view,
                        gl_context: ptr::null_mut(),
                        renderer: None,
                        rect: None,
                        redraw: true,
                    };
                    unsafe {
                        send!(view, c"setWantsBestResolutionOpenGLSurface:", (), true => bool);
                        send!(view, c"setHidden:", (), true => bool);
                        send!(parent, c"addSubview:", (), view => Object);
                        surface.gl_context = send!(view, c"openGLContext", Object);
                    }
                    if surface.gl_context.is_null() {
                        bail!("AppKit could not create the OpenGL context")
                    }
                    Ok(surface)
                }

                pub(in crate::video::mpv) fn initialize(
                    &mut self,
                    handle: Handle,
                    library: &Library,
                ) -> Result<()> {
                    macro_rules! symbol {
                        ($name:expr, $kind:ty) => {{
                            let pointer = library.symbol($name).ok_or_else(|| {
                                anyhow::anyhow!("libmpv's render API is unavailable")
                            })?;
                            unsafe { std::mem::transmute::<*mut c_void, $kind>(pointer) }
                        }};
                    }
                    let gl = Library::named(c"/System/Library/Frameworks/OpenGL.framework/OpenGL")
                        .ok_or_else(|| {
                            anyhow::anyhow!("the macOS OpenGL framework is unavailable")
                        })?;
                    let create = symbol!(
                        c"mpv_render_context_create",
                        unsafe extern "C" fn(*mut Object, Handle, *mut RenderParam) -> c_int
                    );
                    let mut renderer = Renderer {
                        context: ptr::null_mut(),
                        update: symbol!(
                            c"mpv_render_context_update",
                            unsafe extern "C" fn(Object) -> u64
                        ),
                        render: symbol!(
                            c"mpv_render_context_render",
                            unsafe extern "C" fn(Object, *mut RenderParam) -> c_int
                        ),
                        swap: symbol!(
                            c"mpv_render_context_report_swap",
                            unsafe extern "C" fn(Object)
                        ),
                        free: symbol!(c"mpv_render_context_free", unsafe extern "C" fn(Object)),
                        _gl: gl,
                    };
                    let mut gl_init = GlInit {
                        lookup: gl_symbol,
                        context: renderer._gl.0,
                    };
                    let mut params = [
                        RenderParam {
                            kind: 1,
                            data: c"opengl".as_ptr().cast_mut().cast(),
                        },
                        RenderParam::new(2, &mut gl_init),
                        RenderParam::end(),
                    ];
                    let status = unsafe {
                        send!(self.gl_context, c"makeCurrentContext", ());
                        let status = create(&mut renderer.context, handle, params.as_mut_ptr());
                        send!(
                            objc_getClass(c"NSOpenGLContext".as_ptr()),
                            c"clearCurrentContext",
                            ()
                        );
                        status
                    };
                    super::super::check(status)?;
                    self.renderer = Some(renderer);
                    Ok(())
                }

                pub(in crate::video::mpv) fn resize(
                    &mut self,
                    rect: (i32, i32, i32, i32),
                    window: &Window,
                ) {
                    if self.rect == Some(rect) {
                        return;
                    }
                    let (x, y, width, height) = rect;
                    let scale = f64::from(window.scale_factor());
                    let height = f64::from(height) / scale;
                    let mut y = f64::from(y) / scale;
                    unsafe {
                        if !send!(self.parent, c"isFlipped", bool) {
                            y = f64::from(f32::from(window.viewport_size().height)) - y - height;
                        }
                        let frame = Rect {
                            x: f64::from(x) / scale,
                            y,
                            width: f64::from(width) / scale,
                            height,
                        };
                        send!(self.view, c"setFrame:", (), frame => Rect);
                        send!(self.gl_context, c"update", ());
                    }
                    self.rect = Some(rect);
                    self.redraw = true;
                }

                pub(in crate::video::mpv) fn show(&self, visible: bool) {
                    unsafe {
                        send!(self.view, c"setHidden:", (), !visible => bool);
                    }
                }

                pub(in crate::video::mpv) fn render(&mut self) -> Result<()> {
                    let (Some(renderer), Some((_, _, width, height))) = (&self.renderer, self.rect)
                    else {
                        return Ok(());
                    };
                    unsafe {
                        send!(self.gl_context, c"makeCurrentContext", ());
                        let update = (renderer.update)(renderer.context);
                        let status = if self.redraw || update & 1 != 0 {
                            let mut buffer = Framebuffer {
                                id: 0,
                                width,
                                height,
                                internal_format: 0,
                            };
                            let mut flip: c_int = 1;
                            let mut block: c_int = 0;
                            let mut params = [
                                RenderParam::new(3, &mut buffer),
                                RenderParam::new(4, &mut flip),
                                RenderParam::new(12, &mut block),
                                RenderParam::end(),
                            ];
                            let status = (renderer.render)(renderer.context, params.as_mut_ptr());
                            if status >= 0 {
                                send!(self.gl_context, c"flushBuffer", ());
                                (renderer.swap)(renderer.context);
                                self.redraw = false;
                            }
                            status
                        } else {
                            0
                        };
                        send!(
                            objc_getClass(c"NSOpenGLContext".as_ptr()),
                            c"clearCurrentContext",
                            ()
                        );
                        super::super::check(status)
                    }
                }

                pub(in crate::video::mpv) fn release_renderer(&mut self) {
                    if let Some(renderer) = self.renderer.take() {
                        unsafe {
                            send!(self.gl_context, c"makeCurrentContext", ());
                            (renderer.free)(renderer.context);
                            send!(
                                objc_getClass(c"NSOpenGLContext".as_ptr()),
                                c"clearCurrentContext",
                                ()
                            );
                        }
                    }
                }
            }

            impl Drop for Surface {
                fn drop(&mut self) {
                    self.release_renderer();
                    unsafe {
                        send!(self.view, c"removeFromSuperview", ());
                        send!(self.view, c"release", ());
                    }
                }
            }
        }
    }

    use platform::{Library, Surface};

    type Handle = *mut c_void;
    type Create = unsafe extern "C" fn() -> Handle;
    type SetString = unsafe extern "C" fn(Handle, *const c_char, *const c_char) -> c_int;
    type HandleOp = unsafe extern "C" fn(Handle) -> c_int;
    type Command = unsafe extern "C" fn(Handle, *const *const c_char) -> c_int;
    type GetProperty = unsafe extern "C" fn(Handle, *const c_char, c_int, *mut c_void) -> c_int;
    type WaitEvent = unsafe extern "C" fn(Handle, f64) -> *const Event;
    type Terminate = unsafe extern "C" fn(Handle);

    #[repr(C)]
    struct Event {
        id: c_int,
        error: c_int,
        reply_userdata: u64,
        data: *const c_void,
    }

    struct Api {
        library: Arc<Library>,
        create: Create,
        set_option: SetString,
        initialize: HandleOp,
        command: Command,
        set_property: SetString,
        get_property: GetProperty,
        wait_event: WaitEvent,
        terminate: Terminate,
    }

    impl Api {
        fn open() -> Option<Self> {
            let library = Arc::new(Library::open()?);
            macro_rules! symbol {
                ($name:expr, $kind:ty) => {{
                    let pointer = library.symbol($name)?;
                    unsafe { std::mem::transmute::<*mut c_void, $kind>(pointer) }
                }};
            }
            Some(Self {
                create: symbol!(c"mpv_create", Create),
                set_option: symbol!(c"mpv_set_option_string", SetString),
                initialize: symbol!(c"mpv_initialize", HandleOp),
                command: symbol!(c"mpv_command", Command),
                set_property: symbol!(c"mpv_set_property_string", SetString),
                get_property: symbol!(c"mpv_get_property", GetProperty),
                wait_event: symbol!(c"mpv_wait_event", WaitEvent),
                terminate: symbol!(c"mpv_terminate_destroy", Terminate),
                library,
            })
        }
    }

    struct Player {
        handle: Handle,
        terminate: Terminate,
        library: Arc<Library>,
        surface: Option<Surface>,
        ready: bool,
        visible: bool,
        playing: bool,
        speed: f32,
        last_seek: Instant,
        next_clock_check: Instant,
    }

    impl Drop for Player {
        fn drop(&mut self) {
            if let Some(surface) = &mut self.surface {
                surface.show(false);
                #[cfg(target_os = "macos")]
                surface.release_renderer();
            }
            let handle_addr = self.handle as usize;
            let terminate = self.terminate;
            let library = Arc::clone(&self.library);
            #[cfg(windows)]
            let retired_hwnd = self.surface.as_mut().and_then(Surface::take_raw_hwnd);
            #[cfg(all(unix, not(target_os = "macos")))]
            let x11_surface = self.surface.take();

            let spawned = thread::Builder::new()
                .name("cinema-mpv-reaper".into())
                .spawn(move || {
                    let _lib = library;
                    unsafe { terminate(handle_addr as Handle) };
                    #[cfg(windows)]
                    if let Some(raw) = retired_hwnd {
                        platform::retire_hwnd_from_worker(raw);
                    }
                    #[cfg(all(unix, not(target_os = "macos")))]
                    drop(x11_surface);
                });
            if let Err(error) = spawned {
                tracing::warn!(%error, "failed to spawn libmpv reaper thread; terminating synchronously");
                unsafe { (self.terminate)(self.handle) };
                #[cfg(windows)]
                if let Some(raw) = retired_hwnd {
                    platform::retire_hwnd_from_worker(raw);
                    platform::drain_retired_surfaces();
                }
            }
        }
    }

    pub(super) struct MpvBackend {
        player: Option<Player>,
        api: Api,
        requested_seek: Option<u64>,
    }

    impl Drop for MpvBackend {
        fn drop(&mut self) {
            self.player = None;
            platform::drain_retired_surfaces();
        }
    }

    impl MpvBackend {
        pub(super) fn probe() -> Option<Self> {
            Some(Self {
                player: None,
                api: Api::open()?,
                requested_seek: None,
            })
        }

        fn initialize(
            &mut self,
            source: &Source,
            position: u64,
            window: &mut Window,
        ) -> Result<()> {
            platform::drain_retired_surfaces();
            let surface = Surface::new(window)?;
            let handle = unsafe { (self.api.create)() };
            if handle.is_null() {
                bail!("libmpv could not create a player")
            }
            let now = Instant::now();
            let player = Player {
                handle,
                terminate: self.api.terminate,
                library: Arc::clone(&self.api.library),
                surface: Some(surface),
                ready: false,
                visible: false,
                playing: false,
                speed: 1.0,
                last_seek: now,
                next_clock_check: now,
            };
            #[cfg(target_os = "macos")]
            let mut player = player;
            #[cfg(not(target_os = "macos"))]
            {
                let wid = CString::new(
                    player
                        .surface
                        .as_ref()
                        .expect("x11 or win32 surface")
                        .id()
                        .to_string(),
                )?;
                check(unsafe { (self.api.set_option)(handle, c"wid".as_ptr(), wid.as_ptr()) })?;
            }
            let vo = if cfg!(target_os = "macos") {
                c"libmpv"
            } else {
                c"gpu"
            };
            for (name, value) in [
                (c"hwdec", c"auto-safe"),
                (c"vo", vo),
                (c"keep-open", c"yes"),
                (c"aid", c"no"),
                (c"sid", c"no"),
                (c"pause", c"yes"),
                (c"osc", c"no"),
                (c"osd-level", c"0"),
                (c"config", c"no"),
                (c"load-scripts", c"no"),
                (c"ytdl", c"no"),
                (c"input-default-bindings", c"no"),
                (c"input-vo-keyboard", c"no"),
                (c"tls-verify", c"yes"),
                (c"network-timeout", c"10"),
            ] {
                check(unsafe { (self.api.set_option)(handle, name.as_ptr(), value.as_ptr()) })?;
            }
            if let Some(user_agent) = &source.user_agent {
                let user_agent = CString::new(user_agent.as_str())?;
                check(unsafe {
                    (self.api.set_option)(handle, c"user-agent".as_ptr(), user_agent.as_ptr())
                })?;
            }
            #[cfg(windows)]
            check(unsafe {
                (self.api.set_option)(handle, c"gpu-api".as_ptr(), c"d3d11".as_ptr())
            })?;
            check(unsafe { (self.api.initialize)(handle) })?;
            #[cfg(target_os = "macos")]
            if let Some(surface) = player.surface.as_mut() {
                surface.initialize(handle, &self.api.library)?;
            }
            let url = CString::new(source.url.as_str())?;
            let start = CString::new(format!("start={}", format_seconds(position)))?;
            if command(
                &self.api,
                handle,
                &[c"loadfile", &url, c"replace", c"-1", &start],
            )
            .is_err()
            {
                command(&self.api, handle, &[c"loadfile", &url, c"replace", &start])?;
            }
            self.player = Some(player);
            Ok(())
        }

        pub(super) fn request_seek(&mut self, position: u64) {
            self.requested_seek = Some(position);
        }

        pub(super) fn stop(&mut self) {
            self.player = None;
            self.requested_seek = None;
            platform::drain_retired_surfaces();
        }

        pub(super) fn sync(
            &mut self,
            source: &Source,
            bounds: Bounds<Pixels>,
            position: u64,
            playing: bool,
            speed: f32,
            window: &mut Window,
        ) -> Result<bool> {
            platform::drain_retired_surfaces();
            let scale = window.scale_factor();
            let px = |value: Pixels| (f32::from(value) * scale).round() as i32;
            let rect = (
                px(bounds.origin.x),
                px(bounds.origin.y),
                px(bounds.size.width),
                px(bounds.size.height),
            );
            let visible = rect.2 > 0 && rect.3 > 0;
            if self.player.is_none() && visible {
                self.initialize(source, position, window)?;
            }
            let Some(player) = &mut self.player else {
                return Ok(false);
            };
            if visible && let Some(surface) = player.surface.as_mut() {
                #[cfg(not(target_os = "macos"))]
                surface.resize(rect)?;
                #[cfg(target_os = "macos")]
                surface.resize(rect, window);
            }
            let mut just_loaded = false;
            for _ in 0..32 {
                let event = unsafe { (self.api.wait_event)(player.handle, 0.0).as_ref() };
                let Some(event) = event else { break };
                match event.id {
                    0 => break,
                    1 => bail!("libmpv shut down"),
                    7 if !event.data.is_null() => {
                        let reason = unsafe { *event.data.cast::<c_int>() };
                        if reason == 4 {
                            bail!("libmpv could not decode the stream")
                        }
                    }
                    8 => {
                        player.ready = true;
                        just_loaded = true;
                    }
                    _ => {}
                }
            }
            let show = visible && player.ready;
            if player.visible != show {
                if let Some(surface) = player.surface.as_ref() {
                    surface.show(show);
                }
                player.visible = show;
            }
            #[cfg(target_os = "macos")]
            if show && let Some(surface) = player.surface.as_mut() {
                surface.render()?;
            }
            if player.playing != playing {
                let pause = if playing { c"no" } else { c"yes" };
                check(unsafe {
                    (self.api.set_property)(player.handle, c"pause".as_ptr(), pause.as_ptr())
                })?;
                player.playing = playing;
            }
            let now = Instant::now();
            if player.ready
                && (just_loaded || self.requested_seek.is_some() || now >= player.next_clock_check)
            {
                player.next_clock_check = now + Duration::from_millis(80);
                let mut seconds = 0.0_f64;
                let queried = unsafe {
                    (self.api.get_property)(
                        player.handle,
                        c"time-pos".as_ptr(),
                        5,
                        (&mut seconds as *mut f64).cast(),
                    )
                };
                let video_position = (seconds * 1000.0) as u64;
                let drift = compute_av_drift_decision(video_position, position);
                let drifted = queried >= 0
                    && ((playing && just_loaded && drift != AvDriftDecision::Present)
                        || (player.last_seek.elapsed() > Duration::from_millis(850)
                            && drift == AvDriftDecision::Reseek));
                if let Some(target) = self.requested_seek.take().or(drifted.then_some(position)) {
                    let target = CString::new(format_seconds(target))?;
                    command(
                        &self.api,
                        player.handle,
                        &[c"seek", &target, c"absolute+exact"],
                    )?;
                    player.last_seek = now;
                }
                let correction = if playing && queried >= 0 && !drifted {
                    match drift {
                        AvDriftDecision::Drop => 1.04,
                        AvDriftDecision::Wait => 0.96,
                        _ => 1.0,
                    }
                } else {
                    1.0
                };
                let adjusted = speed * correction;
                if player.speed != adjusted {
                    let value = CString::new(adjusted.to_string())?;
                    check(unsafe {
                        (self.api.set_property)(player.handle, c"speed".as_ptr(), value.as_ptr())
                    })?;
                    player.speed = adjusted;
                }
            }
            Ok(show)
        }
    }

    fn command(api: &Api, handle: Handle, args: &[&CStr]) -> Result<()> {
        let argv = args
            .iter()
            .map(|arg| arg.as_ptr())
            .chain([ptr::null()])
            .collect::<smallvec::SmallVec<[*const c_char; 8]>>();
        check(unsafe { (api.command)(handle, argv.as_ptr()) })
    }

    fn check(status: c_int) -> Result<()> {
        if status < 0 {
            bail!("libmpv error {status}")
        }
        Ok(())
    }

    pub(super) fn drain_retired_surfaces() {
        platform::drain_retired_surfaces();
    }
}

pub(crate) fn drain_retired_surfaces() {
    mpv::drain_retired_surfaces();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn webvtt_parses_both_time_forms_multiline_cues_and_markup() {
        let cues = parse_webvtt(concat!(
            "\u{feff}WEBVTT - sample\r\n\r\nNOTE skipped\r\n00:01.000 --> 00:04.000\r\nignore\r\n\r\n",
            "intro\r\n00:01.200 --> 00:03.400 align:start\r\n<v Host><c.green>One &amp; two</c></v>\r\n",
            "<00:02.000><b>Line</b> &lt;3\r\n\r\n01:02:03.004 --> 01:02:04.567\r\n<i>Later</i>\r\n",
        ));
        assert_eq!(cues.len(), 2);
        assert_eq!(
            cues[0],
            CaptionCue {
                start_ms: 1_200,
                end_ms: 3_400,
                text: "One & two\nLine <3".into()
            }
        );
        assert_eq!(cues[1].start_ms, 3_723_004);
        assert_eq!(cues[1].end_ms, 3_724_567);
        assert!(active_caption(&cues, 1_199).is_none());
        assert_eq!(
            active_caption(&cues, 1_200).as_deref(),
            Some("One & two\nLine <3")
        );
        assert!(active_caption(&cues, 3_400).is_none());
        assert_eq!(active_caption(&cues, 3_724_000).as_deref(), Some("Later"));
    }

    #[test]
    fn webvtt_ignores_malformed_cues_and_keeps_simultaneous_captions() {
        let cues = parse_webvtt(concat!(
            "WEBVTT\n\nSTYLE\n::cue { color: lime }\n\n",
            "00:99.000 --> 01:45.000\nbad\n\n00:02.000 --> 00:01.000\nbackwards\n\n",
            "00:02.000 --> 00:03.000\nSecond\n\n00:01.000 --> 00:03.000\nFirst\n"
        ));
        assert_eq!(cues.len(), 2);
        assert_eq!(
            active_caption(&cues, 2_000).as_deref(),
            Some("First\nSecond")
        );
        assert_eq!(
            strip_caption_tags("<i>Hi</i>&nbsp;&amp;lt; <"),
            "Hi\u{a0}&lt; <"
        );
    }

    #[test]
    fn drift_distinguishes_present_wait_drop_and_reseek() {
        use AvDriftDecision::*;
        for (frame, audio, decision) in [
            (965, 1000, Present),
            (1035, 1000, Present),
            (1036, 1000, Wait),
            (964, 1000, Drop),
            (550, 1000, Drop),
            (1450, 1000, Wait),
            (549, 1000, Reseek),
            (1451, 1000, Reseek),
            (u64::MAX, u64::MAX - 1, Present),
        ] {
            assert_eq!(compute_av_drift_decision(frame, audio), decision);
        }
    }

    fn segment(category: &str, action: &str, start_ms: u64, end_ms: u64) -> SponsorSegment {
        SponsorSegment {
            uuid: start_ms.to_string(),
            category: category.into(),
            action_type: action.into(),
            start_ms,
            end_ms,
        }
    }

    #[test]
    fn sponsor_skips_chain_and_respect_categories_actions_and_boundaries() {
        let segments = vec![
            segment("outro", "skip", 17, 40),
            segment("sponsor", "skip", 10, 14),
            segment("intro", "SKIP", 13, 17),
            segment("intro", "mute", 16, 32),
            segment("sponsor", "", 17, 18),
            segment("sponsor", "chapter", 18, 20),
        ];
        let enabled = vec!["sponsor".into(), "intro".into()];
        assert_eq!(next_sponsor_skip_target(9, &segments, &enabled), None);
        assert_eq!(next_sponsor_skip_target(10, &segments, &enabled), Some(18));
        assert_eq!(next_sponsor_skip_target(14, &segments, &enabled), Some(18));
        assert_eq!(next_sponsor_skip_target(18, &segments, &enabled), None);
        assert_eq!(next_sponsor_skip_target(13, &segments, &[]), None);
        assert_eq!(
            next_sponsor_skip_target(15, &segments, &["sponsor".into()]),
            None
        );
    }

    fn format(itag: u32, height: u32, fps: u32, is_muxed: bool) -> VideoFormatInfo {
        VideoFormatInfo {
            itag,
            height,
            width: height * 16 / 9,
            fps,
            is_muxed,
            ..Default::default()
        }
    }

    #[test]
    fn quality_selects_highest_matching_format_up_to_4k() {
        let formats = vec![
            format(1, 360, 30, true),
            format(2, 480, 30, false),
            format(3, 720, 30, false),
            format(4, 1080, 30, true),
            format(5, 1080, 60, false),
            format(6, 1440, 30, false),
            format(7, 2160, 30, false),
            format(8, 4320, 30, false),
            VideoFormatInfo::default(),
        ];
        for (quality, itag) in [
            ("360p", 1),
            ("480p", 2),
            ("720p", 3),
            ("1080p", 5),
            ("1440p", 6),
            ("2160p", 7),
            ("4K", 7),
            ("auto", 7),
            ("unknown", 7),
        ] {
            assert_eq!(
                select_video_format_for_quality(&formats, quality).map(|f| f.itag),
                Some(itag)
            );
        }
        assert_eq!(
            select_video_format_for_quality(&formats[3..], "720p").map(|f| f.itag),
            Some(5)
        );
        assert!(select_video_format_for_quality(&[], "auto").is_none());
    }

    #[test]
    fn local_stream_endpoint_keeps_token_on_loopback_and_encodes_path_and_query() {
        let url = stream_endpoint(
            "http://127.0.0.1:4444/extra?discard=yes",
            "v/id?",
            "a b&c",
            137,
        )
        .unwrap();
        assert_eq!(url.path(), "/api/stream/video/v%2Fid%3F");
        assert_eq!(
            url.query_pairs().into_owned().collect::<Vec<_>>(),
            [
                ("token".into(), "a b&c".into()),
                ("itag".into(), "137".into())
            ]
        );
        assert!(stream_endpoint("http://[::1]:4444", "id", "token", 1).is_some());
        for bad in [
            "https://example.com",
            "http://127.0.0.1.example.com",
            "file:///tmp",
            "http://user@127.0.0.1",
        ] {
            assert!(stream_endpoint(bad, "id", "token", 1).is_none());
        }
        for bad in [
            "http://example.com/video.mp4",
            "https://user:password@example.com/video.mp4",
            "https://localhost/video.mp4",
            "https://127.0.0.1/video.mp4",
            "https://10.0.0.1/video.mp4",
            "https://169.254.169.254/latest/meta-data/",
            "https://[::1]/video.mp4",
        ] {
            assert!(validate_direct_url(bad).is_none(), "{bad}");
        }
        assert!(validate_direct_url("https://example.com/video.mp4").is_some());
    }

    #[test]
    fn ffmpeg_command_clears_proxy_env_vars_and_sets_no_proxy_wildcard() {
        let cmd = ffmpeg_command(Path::new("ffmpeg"));
        let envs: Vec<(String, Option<String>)> = cmd
            .get_envs()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.map(|val| val.to_string_lossy().into_owned()),
                )
            })
            .collect();
        for cleared in [
            "http_proxy",
            "HTTP_PROXY",
            "https_proxy",
            "HTTPS_PROXY",
            "all_proxy",
            "ALL_PROXY",
        ] {
            let removed = envs.iter().any(|(k, v)| {
                let name_matches = if cfg!(windows) {
                    k.eq_ignore_ascii_case(cleared)
                } else {
                    k == cleared
                };
                name_matches && v.is_none()
            });
            assert!(removed, "{cleared} must be removed from child env");
            assert!(
                !envs
                    .iter()
                    .any(|(k, v)| k.eq_ignore_ascii_case(cleared) && v.is_some()),
                "{cleared} must not keep a value in child env"
            );
        }
        if cfg!(windows) {
            assert!(
                envs.iter()
                    .any(|(k, v)| k.eq_ignore_ascii_case("no_proxy") && v.as_deref() == Some("*"))
            );
        } else {
            assert!(
                envs.iter()
                    .any(|(k, v)| k == "no_proxy" && v.as_deref() == Some("*"))
            );
            assert!(
                envs.iter()
                    .any(|(k, v)| k == "NO_PROXY" && v.as_deref() == Some("*"))
            );
        }
    }

    #[test]
    fn decode_size_supports_4k_and_hidpi_without_upscaling_small_streams() {
        let viewport = |w: f32, h: f32| {
            Bounds::new(
                gpui::point(gpui::px(0.0), gpui::px(0.0)),
                gpui::size(gpui::px(w), gpui::px(h)),
            )
        };
        let uhd_60 = format(313, 2160, 60, false);
        assert_eq!(
            decode_size(&uhd_60, viewport(1920.0, 1080.0), 2.0),
            (1920, 1080)
        );
        assert_eq!(
            decode_size(&uhd_60, viewport(2560.0, 1440.0), 1.0),
            (1920, 1080)
        );

        let uhd_30 = format(313, 2160, 30, false);
        assert_eq!(
            decode_size(&uhd_30, viewport(2560.0, 1440.0), 1.0),
            (2560, 1440)
        );
        assert_eq!(
            decode_size(&uhd_30, viewport(5120.0, 2880.0), 1.5),
            (2560, 1440)
        );

        let hd = format(136, 720, 30, false);
        assert_eq!(decode_size(&hd, viewport(3840.0, 2160.0), 1.0), (1280, 720));

        let unknown = VideoFormatInfo::default();
        assert_eq!(
            decode_size(&unknown, viewport(1000.0, 900.0), 1.0),
            (1000, 562)
        );
        assert_eq!(
            decode_size(&unknown, viewport(1920.0, 1200.0), 2.0),
            (2560, 1440)
        );
    }

    #[test]
    fn build_video_filter_graph_uses_lanczos_and_conditional_unsharp() {
        assert_eq!(
            build_video_filter_graph(1920, 1080, 30, 3840, 2160),
            "scale=1920:1080:flags=lanczos+accurate_rnd+full_chroma_int,unsharp=3:3:0.22:3:3:0.0,fps=30"
        );
        assert_eq!(
            build_video_filter_graph(640, 360, 60, 1920, 1080),
            "scale=640:360:flags=lanczos+accurate_rnd+full_chroma_int,unsharp=3:3:0.22:3:3:0.0,fps=60"
        );
        assert_eq!(
            build_video_filter_graph(480, 270, 30, 1920, 1080),
            "scale=480:270:flags=lanczos+accurate_rnd+full_chroma_int,fps=30"
        );
        assert_eq!(
            build_video_filter_graph(2560, 1440, 30, 3840, 2160),
            "scale=2560:1440:flags=bicubic+accurate_rnd,fps=30"
        );
        assert_eq!(
            build_video_filter_graph(3840, 2160, 60, 3840, 2160),
            "scale=3840:2160:flags=bicubic+accurate_rnd,fps=60"
        );
    }

    #[test]
    fn trusted_unix_mpv_candidates_are_never_relative() {
        for candidate in trusted_unix_mpv_candidates() {
            assert!(
                candidate.is_absolute() || candidate.to_string_lossy().starts_with('/'),
                "libmpv candidate must be an absolute trusted path: {:?}",
                candidate
            );
        }
    }

    fn test_engine() -> HybridVideoEngine {
        HybridVideoEngine {
            mpv: None,
            ffmpeg: None,
            ffmpeg_probe: Arc::new(Mutex::new(FfmpegProbeState::Ready(None))),
            active: None,
            source: None,
            captions: Vec::new(),
            status: None,
            position: 0,
            playing: false,
            speed: 1.0,
            viewport: None,
        }
    }

    #[test]
    fn telemetry_reports_source_without_requiring_a_decoded_frame() {
        let mut engine = test_engine();
        assert!(engine.telemetry().source_width.is_none());
        engine.active = Some(VideoBackendKind::Mpv);
        engine.source = Some(Source {
            url: stream_endpoint("http://127.0.0.1:7890", "test", "fixture", 137).unwrap(),
            user_agent: None,
            format: format(137, 1080, 24, false),
        });
        let info = engine.telemetry();
        assert_eq!(info.decoder_label, engine.label());
        assert_eq!(info.backend_kind, VideoBackendKind::Mpv);
        assert_eq!(info.source_itag, Some(137));
        assert_eq!(info.source_width, Some(1920));
        assert_eq!(info.source_height, Some(1080));
        assert_eq!(info.source_fps, Some(24));
        assert!(info.frame_pts_ms.is_none());
    }

    #[test]
    fn set_speed_matches_core_playback_rate_clamp() {
        let mut engine = test_engine();
        engine.set_speed(0.1);
        assert_eq!(engine.speed, 0.25);
        engine.set_speed(0.25);
        assert_eq!(engine.speed, 0.25);
        engine.set_speed(2.5);
        assert_eq!(engine.speed, 2.5);
        engine.set_speed(4.0);
        assert_eq!(engine.speed, 4.0);
        engine.set_speed(10.0);
        assert_eq!(engine.speed, 4.0);
        engine.set_speed(f32::NAN);
        assert_eq!(engine.speed, 1.0);
        engine.set_speed(f32::INFINITY);
        assert_eq!(engine.speed, 1.0);
    }

    #[test]
    fn covered_video_suspends_frame_polling_until_the_viewport_returns() {
        let mut engine = test_engine();
        engine.active = Some(VideoBackendKind::FfmpegNative);
        engine.source = Some(Source {
            url: stream_endpoint("http://127.0.0.1:7890", "test", "fixture", 137).unwrap(),
            user_agent: None,
            format: format(137, 1080, 24, false),
        });
        let mut backend = FfmpegFrameBackend::new(PathBuf::new());
        backend.resize_pending = true;
        engine.ffmpeg = Some(backend);
        for (width, height, poll) in [
            (970., 544., true),
            (0., 0., false),
            (970., 0., false),
            (970., 544., true),
        ] {
            engine.viewport = Some(Bounds::new(
                gpui::Point::default(),
                gpui::size(gpui::px(width), gpui::px(height)),
            ));
            assert_eq!(engine.needs_frame_poll(), poll);
        }
    }

    #[test]
    fn unsuccessful_decoder_discovery_stops_waiting_even_with_a_pending_video() {
        let mut engine = test_engine();
        engine.active = Some(VideoBackendKind::Stub);
        engine.status = Some("Detecting native video decoder…");
        engine.source = Some(Source {
            url: stream_endpoint("http://127.0.0.1:7890", "test", "fixture", 137).unwrap(),
            user_agent: None,
            format: format(137, 1080, 24, false),
        });
        assert!(engine.needs_frame_poll());
        engine.adopt_probed_ffmpeg();
        assert!(!engine.needs_frame_poll());
        assert_eq!(engine.status(), Some(NO_VIDEO_DECODER));
    }

    fn test_decoder(started: Instant, dimensions: (u32, u32)) -> (mpsc::Sender<RawFrame>, Decoder) {
        let (tx, rx) = mpsc::channel();
        (
            tx,
            Decoder {
                session_id: 8,
                child: None,
                receiver: Some(rx),
                recycle: None,
                reader: None,
                dimensions,
                decode_fps: 30,
                restore_full_size: false,
                started,
                first_frame_at: None,
                exhausted: false,
            },
        )
    }

    #[test]
    fn waiting_for_a_reseek_does_not_reduce_quality_until_another_attempt() -> Result<()> {
        let dimensions = (1920, 1080);
        let source = Source {
            url: stream_endpoint("http://127.0.0.1:7890", "test", "fixture", 137).unwrap(),
            user_agent: None,
            format: format(137, 1080, 30, false),
        };
        let mut backend = FfmpegFrameBackend::new(PathBuf::new());
        let first = Instant::now() - Duration::from_secs(5);
        let (frames, mut active) = test_decoder(first, dimensions);
        active.first_frame_at = Some(first);
        backend.decoder = Some(active);

        let (hold, standby) = test_decoder(Instant::now(), dimensions);
        backend.standby = Some(standby);
        for i in 0..3 {
            let pts_ms = 2000 + i * 33;
            frames.send(RawFrame {
                session_id: 8,
                pts_ms,
                pixels: Vec::new(),
            })?;
            backend.sync(&source, dimensions, pts_ms + 1000, true, 1.0, true, |_| {})?;
        }
        assert_eq!(backend.consecutive_reseeks, 0);
        assert_eq!(backend.target_dimensions(dimensions), dimensions);
        assert!(backend.standby.is_some());
        drop(hold);

        for (pts_ms, count, target) in [(2099, 1, dimensions), (2132, 2, (1280, 720))] {
            frames.send(RawFrame {
                session_id: 8,
                pts_ms,
                pixels: Vec::new(),
            })?;
            backend.sync(&source, dimensions, pts_ms + 1000, true, 1.0, true, |_| {})?;
            assert_eq!(backend.consecutive_reseeks, count);
            assert_eq!(backend.target_dimensions(dimensions), target);
        }
        Ok(())
    }

    #[test]
    fn speed_change_restores_a_capped_decoder_below_the_resize_threshold() {
        let bounds = Bounds::new(
            gpui::point(gpui::px(0.0), gpui::px(0.0)),
            gpui::size(gpui::px(1366.0), gpui::px(768.0)),
        );
        let dimensions = decode_size(&format(137, 1080, 30, false), bounds, 1.0);
        assert_eq!(dimensions, (1364, 768));
        let mut engine = test_engine();
        engine.set_speed(2.0);
        let mut backend = FfmpegFrameBackend::new(PathBuf::new());
        let now = Instant::now();
        backend.reseek_dimensions(dimensions, now);
        let capped = backend.reseek_dimensions(dimensions, now).unwrap();
        assert_eq!(capped, (1278, 720));
        let (_tx, active) = test_decoder(now, capped);
        backend.decoder = Some(active);
        assert!(!backend.needs_resize(dimensions));
        engine.ffmpeg = Some(backend);
        engine.set_speed(1.0);
        let backend = engine.ffmpeg.as_mut().unwrap();
        let target = backend.target_dimensions(dimensions);
        assert!(backend.needs_resize(target));
        assert!(!backend.needs_resize(capped));
        backend.failed_resize = Some(target);
        assert!(!backend.needs_resize(target));
        backend.failed_resize = None;
        let (_tx2, restored) = test_decoder(now, target);
        backend.decoder = Some(restored);
        assert!(!backend.needs_resize(capped));
        assert!(!backend.needs_resize((1400, 788)));
    }

    #[test]
    fn another_speed_gives_the_picture_its_full_size_back() {
        let dimensions = (1920, 1080);
        let mut engine = test_engine();
        engine.ffmpeg = Some(FfmpegFrameBackend::new(PathBuf::new()));
        engine.set_speed(2.0);
        for _ in 0..2 {
            let ffmpeg = engine.ffmpeg.as_mut().unwrap();
            ffmpeg.reseek_dimensions(dimensions, Instant::now());
        }
        let size = |engine: &HybridVideoEngine| {
            let ffmpeg = engine.ffmpeg.as_ref().unwrap();
            ffmpeg.target_dimensions(dimensions)
        };
        engine.set_speed(2.0);
        assert_eq!(size(&engine), (1280, 720));
        engine.set_speed(1.0);
        assert_eq!(size(&engine), dimensions);
    }

    #[test]
    fn playback_speed_uses_the_media_clock_without_rescaling_frame_timestamps() -> Result<()> {
        let dimensions = (2, 2);
        let source = Source {
            url: stream_endpoint("http://127.0.0.1:7890", "test", "fixture", 137).unwrap(),
            user_agent: None,
            format: format(137, 1080, 30, false),
        };
        let first = Instant::now() - Duration::from_secs(3);
        for speed in [0.5, 1.0, 2.0] {
            let mut backend = FfmpegFrameBackend::new(PathBuf::new());
            let (frames, mut active) = test_decoder(first, dimensions);
            active.first_frame_at = Some(first);
            backend.decoder = Some(active);
            for frame in 0..120 {
                frames.send(RawFrame {
                    session_id: 8,
                    pts_ms: frame * 1000 / 30,
                    pixels: vec![0; 16],
                })?;
            }
            for tick in 0..120 {
                let position = (f64::from(tick) * f64::from(speed) * 1000.0 / 60.0) as u64;
                assert!(backend.sync(&source, dimensions, position, true, speed, true, |_| {})?);
                let pts = backend.current.as_ref().unwrap().position_ms;
                assert!(pts <= position && position - pts < 34);
            }
            assert_eq!(backend.consecutive_reseeks, 0);
        }
        Ok(())
    }

    #[test]
    fn first_frame_deadline_checks_queued_frames_before_timing_out() {
        let start = Instant::now();
        let deadline = start + FIRST_FRAME_TIMEOUT;
        let (_tx, mut stuck) = test_decoder(start, (192, 108));
        assert!(
            stuck
                .try_frame(deadline - Duration::from_millis(1))
                .is_none()
        );
        assert!(!stuck.exhausted);
        assert!(stuck.try_frame(deadline).is_none());
        assert!(stuck.exhausted);

        let (tx, mut decoder) = test_decoder(start, (192, 108));
        for session_id in [7, 8] {
            tx.send(RawFrame {
                session_id,
                pts_ms: 100_680,
                pixels: vec![],
            })
            .unwrap();
        }
        assert_eq!(decoder.try_frame(deadline).unwrap().session_id, 8);
        assert!(decoder.try_frame(deadline + FIRST_FRAME_TIMEOUT).is_none());
        assert!(!decoder.exhausted);
    }

    #[test]
    fn stalled_resize_preserves_playback_without_spawning_the_same_decoder_again() {
        let mut backend = FfmpegFrameBackend::new(PathBuf::new());
        let start = Instant::now();
        let target = (970, 544);
        let (_tx, playing) = test_decoder(start, (746, 418));
        backend.decoder = Some(playing);
        assert!(backend.needs_resize(target));
        let (_tx2, larger) = test_decoder(start, target);
        backend.standby = Some(larger);
        backend.poll_standby(start + FIRST_FRAME_TIMEOUT);
        assert!(backend.standby.is_none());
        assert!(backend.decoder.is_some());
        assert!(!backend.needs_resize(target));
        assert!(backend.needs_resize((1280, 720)));
        backend.stop(None);
        assert!(backend.failed_resize.is_none());
    }

    #[test]
    fn only_a_start_up_cut_short_by_a_restart_earns_one_more_start() -> Result<()> {
        let dimensions = (2, 2);
        let source = Source {
            url: stream_endpoint("http://127.0.0.1:7890", "test", "fixture", 137).unwrap(),
            user_agent: None,
            format: format(137, 1080, 30, false),
        };
        // A decoder that has sent no picture and never will, because its FFmpeg is gone.
        let silent = || test_decoder(Instant::now(), dimensions).1;
        // A restart that drops a decoder before its first picture, as overlapping seeks do.
        let cut_short = |backend: &mut FfmpegFrameBackend| {
            backend.decoder = Some(silent());
            backend.begin_restart(|_| {});
        };
        // No FFmpeg lives at an empty path, so a decoder the backend starts itself fails to
        // start.
        let mut backend = FfmpegFrameBackend::new(PathBuf::new());
        let sync = |backend: &mut FfmpegFrameBackend| {
            backend.sync(&source, dimensions, 0, false, 1.0, true, |_| {})
        };

        // A first load falls back from hardware to software decoding and then reports.
        backend.decoder = Some(silent());
        assert!(!sync(&mut backend)?);
        assert!(backend.decoder.is_none() && !backend.failed);
        backend.decoder = Some(silent());
        assert!(sync(&mut backend).is_err());
        assert!(backend.failed);

        // A lone seek cuts nothing short. Its decoder gets no second try, neither at its
        // first picture nor at its start.
        backend.begin_restart(|_| {});
        assert!(!backend.failed);
        backend.decoder = Some(silent());
        assert!(sync(&mut backend).is_err());
        assert!(backend.failed);
        backend.begin_restart(|_| {});
        assert!(sync(&mut backend).is_err());
        assert!(backend.failed);

        // After a start-up that was cut short, one failure is forgiven. Here the first
        // picture fails to come, and the start that follows fails for good.
        cut_short(&mut backend);
        assert!(!backend.failed);
        backend.decoder = Some(silent());
        assert!(!sync(&mut backend)?);
        assert!(backend.decoder.is_none() && !backend.failed);
        assert!(sync(&mut backend).is_err());
        assert!(backend.failed);

        // The other way round: the start fails and is tried again, and the decoder that
        // then starts sends no picture.
        cut_short(&mut backend);
        assert!(!sync(&mut backend)?);
        assert!(backend.decoder.is_none() && !backend.failed);
        backend.decoder = Some(silent());
        assert!(sync(&mut backend).is_err());
        assert!(backend.failed);

        // A picture ends the turbulence, and the spare start goes with it.
        cut_short(&mut backend);
        let (frames, alive) = test_decoder(Instant::now(), dimensions);
        backend.decoder = Some(alive);
        frames.send(RawFrame {
            session_id: 8,
            pts_ms: 0,
            pixels: vec![0; 16],
        })?;
        assert!(sync(&mut backend)?);
        backend.decoder = Some(silent());
        assert!(sync(&mut backend).is_err());
        Ok(())
    }

    fn failed_child() -> Child {
        let mut child = if cfg!(windows) {
            Command::new("cmd")
                .args(["/C", "exit", "1"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
        } else {
            Command::new("sh")
                .args(["-c", "exit 1"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
        }
        .expect("spawn failing child");
        let status = child.wait().expect("wait failing child");
        assert!(!status.success());
        child
    }

    #[test]
    fn midstream_disconnect_reconnects_once_with_hardware_preserved_before_falling_back()
    -> Result<()> {
        let dimensions = (2, 2);
        let source = Source {
            url: stream_endpoint("http://127.0.0.1:7890", "test", "fixture", 137).unwrap(),
            user_agent: None,
            format: format(137, 1080, 30, false),
        };
        let mut backend = FfmpegFrameBackend::new(PathBuf::new());
        assert!(backend.hardware && backend.midstream_reconnect == MidstreamReconnect::Unarmed);

        let (frames, mut active) = test_decoder(Instant::now(), dimensions);
        frames.send(RawFrame {
            session_id: 8,
            pts_ms: 0,
            pixels: vec![0; 16],
        })?;
        drop(frames);
        active.child = Some(failed_child());
        backend.decoder = Some(active);

        assert!(backend.sync(&source, dimensions, 0, true, 1.0, false, |_| {})?);
        assert_eq!(backend.midstream_reconnect, MidstreamReconnect::Ready);
        assert!(backend.hardware && !backend.failed);

        assert!(backend.sync(&source, dimensions, 33, true, 1.0, false, |_| {})?);
        assert!(backend.decoder.is_none());
        assert!(backend.hardware && !backend.failed);
        assert_eq!(backend.midstream_reconnect, MidstreamReconnect::Spent);

        let (tx2, mut second) = test_decoder(Instant::now(), dimensions);
        tx2.send(RawFrame {
            session_id: 8,
            pts_ms: 33,
            pixels: vec![0; 16],
        })?;
        drop(tx2);
        second.child = Some(failed_child());
        backend.decoder = Some(second);
        assert!(backend.sync(&source, dimensions, 33, true, 1.0, false, |_| {})?);
        assert_eq!(backend.midstream_reconnect, MidstreamReconnect::Spent);
        assert!(backend.sync(&source, dimensions, 66, true, 1.0, false, |_| {})?);
        assert!(backend.decoder.is_none());
        assert!(!backend.hardware && !backend.failed);

        let (tx3, mut third) = test_decoder(Instant::now(), dimensions);
        drop(tx3);
        third.exhausted = true;
        third.child = Some(failed_child());
        backend.decoder = Some(third);
        assert!(
            backend
                .sync(&source, dimensions, 99, true, 1.0, false, |_| {})
                .is_err()
        );
        assert!(backend.failed);

        backend.midstream_reconnect = MidstreamReconnect::Ready;
        backend.begin_restart(|_| {});
        assert_eq!(backend.midstream_reconnect, MidstreamReconnect::Unarmed);
        backend.midstream_reconnect = MidstreamReconnect::Spent;
        backend.stop(None);
        assert_eq!(backend.midstream_reconnect, MidstreamReconnect::Unarmed);
        assert!(backend.hardware);
        Ok(())
    }

    #[test]
    fn background_ffmpeg_probe_transitions_out_of_pending_on_spawn_failure_and_panic() {
        let spawn_err_state = Arc::new(Mutex::new(FfmpegProbeState::Pending));
        run_background_ffmpeg_probe(
            Arc::clone(&spawn_err_state),
            || Some(PathBuf::from("ffmpeg")),
            |_| Err(std::io::Error::other("spawn failed")),
        );
        assert_eq!(*spawn_err_state.lock(), FfmpegProbeState::Ready(None));

        let panic_state = Arc::new(Mutex::new(FfmpegProbeState::Pending));
        let mut handle = None;
        run_background_ffmpeg_probe(
            Arc::clone(&panic_state),
            || -> Option<PathBuf> { panic!("simulated probe panic") },
            |task| {
                handle = Some(thread::spawn(task));
                Ok(())
            },
        );
        let _ = handle.expect("worker spawned").join();
        assert_eq!(*panic_state.lock(), FfmpegProbeState::Ready(None));
    }

    #[test]
    fn ffmpeg_supports_streams_times_out_and_reaps_hanging_process() {
        let ext = if cfg!(windows) { "cmd" } else { "sh" };
        let script =
            std::env::temp_dir().join(format!("rytm_gpui_hang_probe_{}.{ext}", std::process::id()));
        let body = if cfg!(windows) {
            "@echo off\r\nping -n 6 127.0.0.1 >nul\r\n"
        } else {
            "#!/bin/sh\nsleep 5\n"
        };
        std::fs::write(&script, body).expect("write hang probe script");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = std::fs::metadata(&script).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&script, perms).unwrap();
        }
        let started = Instant::now();
        let ok = ffmpeg_supports_streams_with_timeout(&script, Duration::from_millis(150));
        let elapsed = started.elapsed();
        let _ = std::fs::remove_file(&script);
        assert!(!ok);
        assert!(elapsed < Duration::from_secs(2));
    }

    #[test]
    fn ffmpeg_candidates_reject_relative_paths_include_fallbacks_and_dedup() {
        let base =
            std::env::temp_dir().join(format!("rytm_gpui_ffmpeg_policy_{}", std::process::id(),));
        let bin_dir = base.join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        let exe_name = if cfg!(windows) {
            "ffmpeg.exe"
        } else {
            "ffmpeg"
        };
        let abs_ffmpeg = bin_dir.join(exe_name);
        std::fs::write(&abs_ffmpeg, b"stub").unwrap();

        let home_dir = base.join("home");
        let joined_path = std::env::join_paths([
            PathBuf::from("."),
            PathBuf::from("relative/bin"),
            bin_dir.clone(),
            bin_dir.join("."),
        ])
        .unwrap();

        let raw = raw_ffmpeg_candidates(
            Some(PathBuf::from("./relative-ffmpeg")),
            Some(joined_path.as_os_str()),
            Some(home_dir.as_os_str()),
            Some(home_dir.as_os_str()),
        );
        assert!(raw.iter().all(|p| p.is_absolute()), "raw: {raw:?}");
        assert!(!raw.iter().any(|p| p.ends_with("relative-ffmpeg")));

        #[cfg(unix)]
        {
            for expected in [
                PathBuf::from("/opt/homebrew/bin/ffmpeg"),
                PathBuf::from("/usr/local/bin/ffmpeg"),
                home_dir.join(".local/bin/ffmpeg"),
                PathBuf::from("/usr/bin/ffmpeg"),
            ] {
                assert!(
                    raw.contains(&expected),
                    "missing unix fallback {expected:?}"
                );
            }
        }
        assert!(raw.contains(&home_dir.join(".raea").join("bin").join("ffmpeg.exe")));
        assert!(raw.contains(&home_dir.join(".raea").join("bin").join("ffmpeg")));

        let deduped = filter_and_dedup_ffmpeg_candidates(vec![
            PathBuf::from("./ffmpeg"),
            abs_ffmpeg.clone(),
            bin_dir.join(".").join(exe_name),
        ]);
        assert_eq!(deduped, vec![abs_ffmpeg]);

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn cap_dimensions_720p_and_session_monotonicity_behave_as_expected() {
        assert_eq!(cap_dimensions_720p((1280, 720)), (1280, 720));
        assert_eq!(cap_dimensions_720p((640, 360)), (640, 360));
        assert_eq!(cap_dimensions_720p((1920, 1080)), (1280, 720));
        assert_eq!(cap_dimensions_720p((2560, 1440)), (1280, 720));
        assert_eq!(cap_dimensions_720p((1080, 1920)), (404, 720));

        assert!(frame_replaces_current(None, 1, 0));
        assert!(frame_replaces_current(Some((1, 500)), 1, 533));
        assert!(!frame_replaces_current(Some((1, 500)), 1, 450));
        assert!(frame_replaces_current(Some((1, 500)), 2, 420));
    }

    #[test]
    #[ignore = "requires a local FFmpeg build with network input and libx264"]
    fn ffmpeg_decodes_4k_over_loopback_to_timestamped_bgra() -> Result<()> {
        use std::{
            io::{BufRead as _, BufReader, Write as _},
            net::TcpListener,
            sync::atomic::{AtomicBool, Ordering},
        };

        let ffmpeg = resolve_ffmpeg().ok_or_else(|| anyhow::anyhow!("FFmpeg is unavailable"))?;
        let fixture_file =
            std::env::temp_dir().join(format!("rytm-ffmpeg-test-{}.mp4", std::process::id()));
        let generation = ffmpeg_command(&ffmpeg)
            .args([
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=red:size=3840x2160:rate=24:duration=0.5",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-g",
                "6",
                "-threads",
                "2",
                "-movflags",
                "+faststart",
            ])
            .arg(&fixture_file)
            .output()?;
        assert!(
            generation.status.success(),
            "{}",
            String::from_utf8_lossy(&generation.stderr)
        );
        let fixture = std::fs::read(&fixture_file);
        std::fs::remove_file(&fixture_file)?;
        let fixture = fixture?;
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let base = format!("http://{}", listener.local_addr()?);
        listener.set_nonblocking(true)?;
        let done = Arc::new(AtomicBool::new(false));
        let shutdown = Arc::clone(&done);
        let served = thread::spawn(move || -> Result<()> {
            let deadline = Instant::now() + Duration::from_secs(12);
            while !shutdown.load(Ordering::Relaxed) && Instant::now() < deadline {
                let socket = match listener.accept() {
                    Ok((socket, _)) => socket,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(10));
                        continue;
                    }
                    Err(error) => return Err(error.into()),
                };
                socket.set_nonblocking(false)?;
                socket.set_read_timeout(Some(Duration::from_secs(2)))?;
                let mut request = BufReader::new(socket);
                let mut line = String::new();
                loop {
                    line.clear();
                    if !request.read_line(&mut line).is_ok_and(|read| read > 0) {
                        break;
                    }
                    assert!(line.starts_with("GET /api/stream/video/test?token=fixture&itag=137 "));
                    let mut start = 0;
                    while !line.trim().is_empty() {
                        line.clear();
                        if request.read_line(&mut line)? == 0 {
                            break;
                        }
                        assert!(
                            !line.trim().eq_ignore_ascii_case("Connection: keep-alive"),
                            "a seek must not wait for the preceding response body to drain"
                        );
                        if let Some((value, _)) = line
                            .to_ascii_lowercase()
                            .strip_prefix("range: bytes=")
                            .and_then(|range| range.split_once('-'))
                        {
                            start = value.parse::<usize>()?;
                        }
                    }
                    let length = fixture.len();
                    assert!(start < length);
                    let socket = request.get_mut();
                    write!(
                        socket,
                        "HTTP/1.1 206 Partial Content\r\nContent-Type: video/mp4\r\nContent-Length: {}\r\nContent-Range: bytes {start}-{}/{length}\r\nAccept-Ranges: bytes\r\nConnection: keep-alive\r\n\r\n",
                        length - start,
                        length - 1,
                    )?;
                    if socket.write_all(&fixture[start..]).is_err() {
                        break;
                    }
                }
            }
            Ok(())
        });
        let source = Source {
            url: stream_endpoint(&base, "test", "fixture", 137).unwrap(),
            user_agent: None,
            format: format(137, 2160, 24, false),
        };
        let decoder = Decoder::start(&ffmpeg, &source, (192, 108), 0, 1.0, true)?;
        let receiver = decoder.receiver.as_ref().unwrap();
        let first = receiver.recv_timeout(Duration::from_secs(10))?;
        let second = receiver.recv_timeout(Duration::from_secs(10))?;
        assert_eq!((first.pts_ms, second.pts_ms), (0, 41));
        assert_eq!(first.pixels.len(), 192 * 108 * 4);
        let [blue, green, red, alpha] = first.pixels[..4] else {
            unreachable!()
        };
        assert!(blue < 6 && green < 6 && red > 240 && alpha == 255);
        drop(decoder);
        let decoder = Decoder::start(&ffmpeg, &source, (192, 108), 125, 1.0, false)?;
        let frame = decoder
            .receiver
            .as_ref()
            .unwrap()
            .recv_timeout(Duration::from_secs(10))?;
        assert_eq!(frame.pts_ms, 125);
        drop(decoder);
        done.store(true, Ordering::Relaxed);
        served.join().expect("loopback fixture panicked")?;
        Ok(())
    }

    #[test]
    fn effective_decode_fps_caps_high_speed_playback_without_exceeding_source_fps() {
        for (speed, expected_30, expected_60) in [
            (1.0_f32, 30, 60),
            (1.25, 30, 60),
            (2.0, 30, 30),
            (3.0, 20, 20),
        ] {
            assert_eq!(
                effective_decode_fps(30, speed),
                expected_30,
                "30fps @{speed}x"
            );
            assert_eq!(
                effective_decode_fps(60, speed),
                expected_60,
                "60fps @{speed}x"
            );
            if speed > 1.25 {
                assert!(f64::from(expected_30) * f64::from(speed) <= 60.0);
                assert!(f64::from(expected_60) * f64::from(speed) <= 60.0);
            }
        }
        assert_eq!(effective_decode_fps(60, 4.0), 15);
        assert_eq!(effective_decode_fps(60, 8.0), 12);
        assert_eq!(effective_decode_fps(10, 3.0), 10);
        assert_eq!(effective_decode_fps(0, 1.0), 30);
        assert_eq!(effective_decode_fps(0, 3.0), 20);
        assert_eq!(effective_decode_fps(60, f32::NAN), 60);
        assert_eq!(effective_decode_fps(60, f32::INFINITY), 60);

        let mut engine = test_engine();
        engine.source = Some(Source {
            url: stream_endpoint("http://127.0.0.1:7890", "test", "fixture", 299).unwrap(),
            user_agent: None,
            format: format(299, 720, 60, false),
        });
        let mut backend = FfmpegFrameBackend::new(PathBuf::new());
        let (_tx, mut active) = test_decoder(Instant::now(), (1280, 720));
        active.decode_fps = 30;
        backend.decoder = Some(active);
        engine.speed = 2.0;
        engine.ffmpeg = Some(backend);

        engine.set_speed(1.0);
        let backend = engine.ffmpeg.as_ref().unwrap();
        assert!(backend.resize_pending);
        assert!(backend.decoder.as_ref().unwrap().restore_full_size);
        assert!(backend.needs_fps_change(60, 1.0, (1280, 720)));
        assert!(!backend.needs_fps_change(60, 2.0, (1280, 720)));

        // Speed increases (1x -> 4x) also schedule replacement to apply the lower FPS cap without forcing full-size restore.
        let backend = engine.ffmpeg.as_mut().unwrap();
        backend.resize_pending = false;
        backend.decoder.as_mut().unwrap().decode_fps = 60;
        backend.decoder.as_mut().unwrap().restore_full_size = false;
        engine.set_speed(4.0);
        let backend = engine.ffmpeg.as_ref().unwrap();
        assert!(backend.resize_pending);
        assert!(!backend.decoder.as_ref().unwrap().restore_full_size);
        assert!(backend.needs_fps_change(60, 4.0, (1280, 720)));
        assert!(!backend.needs_fps_change(60, 1.0, (1280, 720)));

        // Stepping 4x (15fps) -> 2x (30fps) -> 1x (60fps) detects every change in either direction.
        let backend = engine.ffmpeg.as_mut().unwrap();
        backend.resize_pending = false;
        backend.decoder.as_mut().unwrap().decode_fps = 15;
        engine.set_speed(2.0);
        let backend = engine.ffmpeg.as_ref().unwrap();
        assert!(backend.resize_pending);
        assert!(backend.decoder.as_ref().unwrap().restore_full_size);
        assert!(backend.needs_fps_change(60, 2.0, (1280, 720)));
        assert!(!backend.needs_fps_change(60, 4.0, (1280, 720)));

        let backend = engine.ffmpeg.as_mut().unwrap();
        backend.resize_pending = false;
        backend.decoder.as_mut().unwrap().decode_fps = 30;
        engine.set_speed(1.0);
        let backend = engine.ffmpeg.as_ref().unwrap();
        assert!(backend.resize_pending);
        assert!(backend.needs_fps_change(60, 1.0, (1280, 720)));
    }

    #[test]
    fn pause_hibernation_drops_decoder_after_five_seconds_and_resumes_cleanly() -> Result<()> {
        let dimensions = (2, 2);
        let source = Source {
            url: stream_endpoint("http://127.0.0.1:7890", "test", "fixture", 137).unwrap(),
            user_agent: None,
            format: format(137, 1080, 30, false),
        };
        let t0 = Instant::now();
        let mut backend = FfmpegFrameBackend::new(PathBuf::new());
        let (frames, active) = test_decoder(t0, dimensions);
        backend.decoder = Some(active);
        frames.send(RawFrame {
            session_id: 8,
            pts_ms: 1_000,
            pixels: vec![0xff; 16],
        })?;

        let mut retired = 0usize;
        assert!(
            backend.sync_at(&source, dimensions, 1_000, true, 1.0, true, t0, |_| {
                retired += 1;
            })?
        );
        assert_eq!(backend.current.as_ref().map(|f| f.position_ms), Some(1_000));
        assert!(backend.paused_since.is_none() && !backend.hibernated_while_paused);

        let t_pause = t0 + Duration::from_secs(1);
        assert!(backend.sync_at(
            &source,
            dimensions,
            1_000,
            false,
            1.0,
            true,
            t_pause,
            |_| {
                retired += 1;
            }
        )?);
        assert_eq!(backend.paused_since, Some(t_pause));
        assert!(backend.decoder.is_some() && !backend.hibernated_while_paused);

        assert!(backend.sync_at(
            &source,
            dimensions,
            1_000,
            false,
            1.0,
            true,
            t_pause + Duration::from_millis(4_999),
            |_| retired += 1,
        )?);
        assert!(backend.decoder.is_some() && !backend.hibernated_while_paused);

        assert!(backend.sync_at(
            &source,
            dimensions,
            1_000,
            false,
            1.0,
            true,
            t_pause + Duration::from_secs(5),
            |_| retired += 1,
        )?);
        assert!(backend.decoder.is_none());
        assert!(backend.hibernated_while_paused);
        assert!(backend.hardware);
        assert_eq!(retired, 0);
        assert_eq!(backend.current.as_ref().map(|f| f.position_ms), Some(1_000));

        // Staying paused must not respawn `Decoder::start` (which would fail on empty `binary`).
        assert!(backend.sync_at(
            &source,
            dimensions,
            1_000,
            false,
            1.0,
            true,
            t_pause + Duration::from_secs(9),
            |_| retired += 1,
        )?);
        assert!(backend.decoder.is_none() && !backend.failed);
        assert_eq!(backend.current.as_ref().map(|f| f.position_ms), Some(1_000));

        // Resuming clears hibernation state and advances to fresh frames cleanly.
        let t_resume = t_pause + Duration::from_secs(10);
        let (resume_tx, mut resumed) = test_decoder(t_resume, dimensions);
        resumed.session_id = 9;
        resume_tx.send(RawFrame {
            session_id: 9,
            pts_ms: 1_033,
            pixels: vec![0x7f; 16],
        })?;
        backend.standby = Some(resumed);
        assert!(backend.sync_at(
            &source,
            dimensions,
            1_033,
            true,
            1.0,
            true,
            t_resume,
            |_| retired += 1,
        )?);
        assert!(backend.paused_since.is_none() && !backend.hibernated_while_paused);
        assert!(backend.decoder.is_some());
        assert_eq!(backend.current.as_ref().map(|f| f.position_ms), Some(1_033));
        assert_eq!(retired, 1);
        Ok(())
    }

    #[test]
    fn recycle_buffer_round_trips_and_never_panics_or_blocks_when_full() -> Result<()> {
        let now = Instant::now();
        let (frames, mut active) = test_decoder(now, (2, 2));
        let (recycle_tx, recycle_rx) = mpsc::sync_channel::<Vec<u8>>(DECODER_FRAME_QUEUE_CAP);
        active.recycle = Some(recycle_tx);

        let buf = vec![0xab_u8; 16];
        let orig_ptr = buf.as_ptr();
        active.recycle_buffer(buf);
        let recycled = recycle_rx.try_recv().expect("recycled frame buffer");
        assert_eq!(recycled.as_ptr(), orig_ptr);

        for i in 0..(DECODER_FRAME_QUEUE_CAP + 3) {
            active.recycle_buffer(vec![i as u8; 16]);
        }
        let mut drained = 0usize;
        while recycle_rx.try_recv().is_ok() {
            drained += 1;
        }
        assert_eq!(drained, DECODER_FRAME_QUEUE_CAP);

        let source = Source {
            url: stream_endpoint("http://127.0.0.1:7890", "test", "fixture", 137).unwrap(),
            user_agent: None,
            format: format(137, 1080, 30, false),
        };
        let mut backend = FfmpegFrameBackend::new(PathBuf::new());
        backend.decoder = Some(active);
        for pts_ms in [0_u64, 33, 66, 100] {
            frames.send(RawFrame {
                session_id: 8,
                pts_ms,
                pixels: vec![0x11; 16],
            })?;
        }
        assert!(backend.sync_at(&source, (2, 2), 100, true, 1.0, false, now, |_| {})?);
        assert_eq!(backend.current.as_ref().map(|f| f.position_ms), Some(100));
        let mut catchup_recycled = 0usize;
        while recycle_rx.try_recv().is_ok() {
            catchup_recycled += 1;
        }
        assert_eq!(catchup_recycled, 3);

        drop(recycle_rx);
        backend
            .decoder
            .as_ref()
            .unwrap()
            .recycle_buffer(vec![0x22; 16]);
        Ok(())
    }
}
