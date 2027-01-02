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

use std::collections::hash_map::RandomState;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fmt;
use std::future::Future;
use std::hash::{BuildHasher as _, Hasher as _};
use std::io::{BufRead, BufReader, ErrorKind, Read, Seek, SeekFrom, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::task::{Context, Poll, Waker};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use parking_lot::{Condvar as ParkingCondvar, Mutex as ParkingMutex};

use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{
    Async, Fft, FixedAsync, FixedSync, Indexing, Resampler, SincInterpolationParameters,
    SincInterpolationType, WindowFunction,
};
use rusty_opus::OpusDecoder as RustyOpusDecoder;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{
    CODEC_TYPE_AAC, CODEC_TYPE_FLAC, CODEC_TYPE_MP3, CODEC_TYPE_NULL, CODEC_TYPE_OPUS,
    CODEC_TYPE_PCM_S8, CODEC_TYPE_PCM_S16BE, CODEC_TYPE_PCM_S16LE, CODEC_TYPE_PCM_S24BE,
    CODEC_TYPE_PCM_S24LE, CODEC_TYPE_PCM_S32BE, CODEC_TYPE_PCM_S32LE, CODEC_TYPE_PCM_U8,
    CODEC_TYPE_VORBIS, CodecType, DecoderOptions,
};
use symphonia::core::errors::{Error as SymphoniaError, SeekErrorKind};
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo};
use symphonia::core::io::{MediaSource, MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::{
    MetadataOptions, MetadataRevision, StandardTagKey, Value as MetaValue,
};
use symphonia::core::probe::Hint;
use symphonia::core::units::{Time, TimeBase};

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
/// Initial HTTP Range bootstrap fetch size for rapid TTFA (256 KiB).
const HTTP_BOOTSTRAP_BYTES: usize = 256 * 1024;
/// HTTP Range fetch chunk size (2 MiB).
const HTTP_CHUNK_SIZE: usize = 2 * 1024 * 1024;
/// Minimum HTTP Range chunk size before falling back to URL refresh on 403 (256 KiB).
const HTTP_MIN_ADAPTIVE_CHUNK_SIZE: usize = 256 * 1024;
const HTTP_RANGE_TIMEOUT: Duration = Duration::from_secs(20);
// reqwest blocking 0.12 applies the client timeout separately to send and each Read.
const FFMPEG_HTTP_IDLE_TIMEOUT: Duration = Duration::from_secs(10);
/// Maximum cached HTTP Range chunks (16 * 2 MiB = 32 MiB).
const HTTP_MAX_CACHED_CHUNKS: usize = 16;
/// Maximum total cached HTTP Range bytes across variable-sized chunks (32 MiB).
const HTTP_MAX_CACHED_BYTES: usize = HTTP_MAX_CACHED_CHUNKS * HTTP_CHUNK_SIZE;
/// Verified public DNS cache TTL (30 seconds).
const DNS_CACHE_TTL: Duration = Duration::from_secs(30);
/// Maximum cached public DNS host entries.
const DNS_CACHE_MAX_HOSTS: usize = 64;
/// Maximum full response size buffered when an HTTP origin ignores `Range`.
const HTTP_MAX_FULL_BYTES: usize = 64 * 1024 * 1024;
/// Exponential retry backoff delays (ms) for transient network, 429, and 5xx errors.
#[cfg(not(test))]
const RETRY_BACKOFF_MS: [u64; 3] = [100, 400, 1_600];
#[cfg(test)]
const RETRY_BACKOFF_MS: [u64; 3] = [10, 20, 40];
/// User-Agent used for pure-Rust HTTP audio streaming.
const HTTP_AUDIO_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36";

/// Callback invoked to refresh an expired stream URL (e.g. mid-stream HTTP 403/410).
pub type UrlRefreshFn = Arc<dyn Fn() -> Option<String> + Send + Sync>;

/// The URL and request identity returned by a stream resolver.
#[derive(Clone)]
pub struct RefreshedUrl {
    pub url: String,
    pub user_agent: Option<String>,
}

pub type UrlRefreshWithHeadersFn = Arc<dyn Fn() -> Option<RefreshedUrl> + Send + Sync>;

impl RefreshedUrl {
    fn effective_user_agent(&self) -> &str {
        self.user_agent
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or(HTTP_AUDIO_UA)
    }
}

/// Resampler mode exposed for SignalPath inspection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResamplerKind {
    PassThrough1To1,
    RubatoSinc64,
    RubatoFft64,
}

/// Decoder metadata and buffering description for SignalPath telemetry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecoderDescription {
    pub codec: String,
    pub source_rate: u32,
    pub target_rate: u32,
    pub source_channels: u16,
    pub bit_note: String,
    pub buffered_frames: usize,
    pub resampler_mode: ResamplerKind,
}

struct UrlState {
    source: RefreshedUrl,
    refresh_cb: Option<UrlRefreshWithHeadersFn>,
}

struct ChunkCache {
    chunks: BTreeMap<u64, Vec<u8>>,
    chunk_order: VecDeque<u64>,
    total_cached_bytes: usize,
    total_len: Option<u64>,
    full_body: Option<Vec<u8>>,
    in_flight: Option<(u64, u64)>,
    pending_prefetch: Option<u64>,
    prefetch_spawned: bool,
    stop: bool,
}

impl ChunkCache {
    fn new() -> Self {
        Self {
            chunks: BTreeMap::new(),
            chunk_order: VecDeque::new(),
            total_cached_bytes: 0,
            total_len: None,
            full_body: None,
            in_flight: None,
            pending_prefetch: None,
            prefetch_spawned: false,
            stop: false,
        }
    }

    fn find_chunk(&self, pos: u64) -> Option<(u64, &[u8])> {
        let (&start, data) = self.chunks.range(..=pos).next_back()?;
        (pos < start.saturating_add(data.len() as u64)).then_some((start, data.as_slice()))
    }

    fn contains_pos(&self, pos: u64) -> bool {
        self.find_chunk(pos).is_some()
    }

    fn next_chunk_start_after(&self, pos: u64) -> Option<u64> {
        self.chunks
            .range(pos.saturating_add(1)..)
            .next()
            .map(|(&s, _)| s)
    }

    fn touch_chunk(&mut self, start: u64) {
        if self.chunk_order.back() != Some(&start) && self.chunks.contains_key(&start) {
            self.chunk_order.retain(|&s| s != start);
            self.chunk_order.push_back(start);
        }
    }

    fn remove_chunk(&mut self, start: u64) {
        if let Some(removed) = self.chunks.remove(&start) {
            self.total_cached_bytes = self.total_cached_bytes.saturating_sub(removed.len());
            self.chunk_order.retain(|&s| s != start);
        }
    }

    fn set_full_body(&mut self, body: Vec<u8>) {
        self.chunks.clear();
        self.chunk_order.clear();
        self.total_cached_bytes = 0;
        self.pending_prefetch = None;
        self.total_len = Some(body.len() as u64);
        self.full_body = Some(body);
    }

    fn insert_chunk(&mut self, mut start: u64, mut data: Vec<u8>) {
        if data.is_empty() || self.full_body.is_some() {
            return;
        }
        if let Some((&prev_start, prev_data)) = self.chunks.range(..=start).next_back() {
            let prev_end = prev_start.saturating_add(prev_data.len() as u64);
            let new_end = start.saturating_add(data.len() as u64);
            if prev_end >= new_end {
                return;
            }
            if prev_end > start {
                let trim = (prev_end - start) as usize;
                data.drain(..trim);
                start = prev_end;
            }
        }
        loop {
            let new_end = start.saturating_add(data.len() as u64);
            let next_overlap = self
                .chunks
                .range(start.saturating_add(1)..new_end)
                .next()
                .map(|(&ns, nd)| (ns, ns.saturating_add(nd.len() as u64)));
            let Some((next_start, next_end)) = next_overlap else {
                break;
            };
            if next_end <= new_end {
                self.remove_chunk(next_start);
            } else {
                let keep = (next_start - start) as usize;
                data.truncate(keep);
                break;
            }
        }
        if data.is_empty() {
            return;
        }
        while self.total_cached_bytes.saturating_add(data.len()) > HTTP_MAX_CACHED_BYTES {
            let Some(evicted) = self.chunk_order.pop_front() else {
                break;
            };
            if let Some(removed) = self.chunks.remove(&evicted) {
                self.total_cached_bytes = self.total_cached_bytes.saturating_sub(removed.len());
            }
        }
        self.total_cached_bytes = self.total_cached_bytes.saturating_add(data.len());
        self.chunks.insert(start, data);
        self.chunk_order.push_back(start);
    }
}

struct HttpSharedState {
    public_client: Result<reqwest::blocking::Client, String>,
    allowed_origin_client: Result<reqwest::blocking::Client, String>,
    allowed_origin: Option<String>,
    allow_loopback_for_tests: bool,
    url_state: ParkingMutex<UrlState>,
    cache: ParkingMutex<ChunkCache>,
    cv: ParkingCondvar,
    stop_flag: AtomicBool,
    adaptive_chunk_bytes: AtomicUsize,
    cooldown: rytm_core::request_policy::HostCooldown,
}

fn build_unshared_audio_http_clients(
    request_timeout: Duration,
) -> (
    Result<reqwest::blocking::Client, String>,
    Result<reqwest::blocking::Client, String>,
) {
    let apply_common = |builder: reqwest::blocking::ClientBuilder| {
        builder
            .connect_timeout(Duration::from_secs(10))
            .tcp_keepalive(Duration::from_secs(15))
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(request_timeout)
    };
    let public_client = apply_common(
        reqwest::blocking::Client::builder().dns_resolver(PublicAudioDnsResolver::shared()),
    )
    .build()
    .map_err(|e| format!("http client init: {e}"));
    let allowed_origin_client = apply_common(reqwest::blocking::Client::builder())
        .build()
        .map_err(|e| format!("allowed-origin http client init: {e}"));
    (public_client, allowed_origin_client)
}

fn build_audio_http_clients(
    request_timeout: Duration,
) -> (
    Result<reqwest::blocking::Client, String>,
    Result<reqwest::blocking::Client, String>,
) {
    static RANGE_CLIENTS: OnceLock<(
        Result<reqwest::blocking::Client, String>,
        Result<reqwest::blocking::Client, String>,
    )> = OnceLock::new();
    static FFMPEG_IDLE_CLIENTS: OnceLock<(
        Result<reqwest::blocking::Client, String>,
        Result<reqwest::blocking::Client, String>,
    )> = OnceLock::new();

    if request_timeout == HTTP_RANGE_TIMEOUT {
        return RANGE_CLIENTS
            .get_or_init(|| build_unshared_audio_http_clients(HTTP_RANGE_TIMEOUT))
            .clone();
    }
    if request_timeout == FFMPEG_HTTP_IDLE_TIMEOUT {
        return FFMPEG_IDLE_CLIENTS
            .get_or_init(|| build_unshared_audio_http_clients(FFMPEG_HTTP_IDLE_TIMEOUT))
            .clone();
    }
    build_unshared_audio_http_clients(request_timeout)
}

struct DnsCacheEntry {
    addrs: Vec<SocketAddr>,
    expires_at: Instant,
}

struct DnsCache {
    entries: HashMap<String, DnsCacheEntry>,
    order: VecDeque<String>,
    ttl: Duration,
    max_hosts: usize,
}

fn normalize_dns_host(host: &str) -> String {
    host.trim().trim_end_matches('.').to_ascii_lowercase()
}

fn validate_public_dns_addrs(
    host: &str,
    addrs: Vec<SocketAddr>,
) -> Result<Vec<SocketAddr>, String> {
    if addrs.is_empty() {
        Err(format!("no addresses resolved for `{host}`"))
    } else if addrs
        .iter()
        .any(|addr| !rytm_core::is_global_public_ip(addr.ip()))
    {
        Err(format!(
            "blocked audio host `{host}` resolving to private or local IP"
        ))
    } else {
        Ok(addrs)
    }
}

impl DnsCache {
    fn new(ttl: Duration, max_hosts: usize) -> Self {
        Self {
            entries: HashMap::with_capacity(max_hosts.min(64)),
            order: VecDeque::with_capacity(max_hosts.min(64)),
            ttl,
            max_hosts,
        }
    }

    fn purge_expired(&mut self, now: Instant) {
        self.entries.retain(|_, entry| now < entry.expires_at);
        let entries = &self.entries;
        self.order.retain(|key| entries.contains_key(key));
    }

    fn get(&mut self, host: &str, now: Instant) -> Option<Vec<SocketAddr>> {
        let key = normalize_dns_host(host);
        if key.is_empty() {
            return None;
        }
        let valid_addrs = match self.entries.get(&key) {
            Some(entry)
                if now < entry.expires_at
                    && !entry.addrs.is_empty()
                    && entry
                        .addrs
                        .iter()
                        .all(|addr| rytm_core::is_global_public_ip(addr.ip())) =>
            {
                Some(entry.addrs.clone())
            }
            Some(_) => None,
            None => return None,
        };
        if let Some(addrs) = valid_addrs {
            if self.order.back().is_none_or(|back| back != &key) {
                self.order.retain(|k| k != &key);
                self.order.push_back(key);
            }
            Some(addrs)
        } else {
            self.entries.remove(&key);
            self.order.retain(|k| k != &key);
            None
        }
    }

    fn insert(&mut self, host: &str, addrs: Vec<SocketAddr>, now: Instant) {
        let key = normalize_dns_host(host);
        if key.is_empty()
            || addrs.is_empty()
            || self.ttl.is_zero()
            || self.max_hosts == 0
            || addrs
                .iter()
                .any(|addr| !rytm_core::is_global_public_ip(addr.ip()))
        {
            return;
        }
        self.purge_expired(now);
        if self.entries.remove(&key).is_some() {
            self.order.retain(|k| k != &key);
        }
        while self.entries.len() >= self.max_hosts {
            let Some(oldest) = self.order.pop_front() else {
                self.entries.clear();
                break;
            };
            self.entries.remove(&oldest);
        }
        self.entries.insert(
            key.clone(),
            DnsCacheEntry {
                addrs,
                expires_at: now + self.ttl,
            },
        );
        self.order.push_back(key);
    }
}

struct PublicAudioDnsResolver {
    cache: Arc<ParkingMutex<DnsCache>>,
}

impl PublicAudioDnsResolver {
    fn shared() -> Arc<Self> {
        static RESOLVER: OnceLock<Arc<PublicAudioDnsResolver>> = OnceLock::new();
        Arc::clone(RESOLVER.get_or_init(|| {
            Arc::new(Self {
                cache: Arc::new(ParkingMutex::new(DnsCache::new(
                    DNS_CACHE_TTL,
                    DNS_CACHE_MAX_HOSTS,
                ))),
            })
        }))
    }
}

impl reqwest::dns::Resolve for PublicAudioDnsResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_string();
        if let Some(cached) = self.cache.lock().get(&host, Instant::now()) {
            let iter: reqwest::dns::Addrs = Box::new(cached.into_iter());
            return Box::pin(std::future::ready::<
                Result<reqwest::dns::Addrs, Box<dyn std::error::Error + Send + Sync>>,
            >(Ok(iter)));
        }
        Box::pin(BlockingDnsResolve::spawn(host, Arc::clone(&self.cache)))
    }
}

struct BlockingDnsResolve {
    state: Arc<DnsLookupSlot>,
}

struct DnsLookupSlot {
    result: Mutex<Option<Result<Vec<SocketAddr>, String>>>,
    waker: Mutex<Option<Waker>>,
}

impl BlockingDnsResolve {
    fn spawn(host: String, cache: Arc<ParkingMutex<DnsCache>>) -> Self {
        let state = Arc::new(DnsLookupSlot {
            result: Mutex::new(None),
            waker: Mutex::new(None),
        });
        let worker = Arc::clone(&state);
        if let Err(err) = std::thread::Builder::new()
            .name("rytm-audio-dns".into())
            .spawn(move || {
                let outcome = (host.as_str(), 0)
                    .to_socket_addrs()
                    .map(|iter| iter.collect::<Vec<_>>())
                    .map_err(|e| e.to_string())
                    .and_then(|addrs| validate_public_dns_addrs(&host, addrs));
                if let Ok(ref addrs) = outcome {
                    cache.lock().insert(&host, addrs.clone(), Instant::now());
                }
                *worker.result.lock().unwrap() = Some(outcome);
                if let Some(waker) = worker.waker.lock().unwrap().take() {
                    waker.wake();
                }
            })
        {
            *state.result.lock().unwrap() = Some(Err(format!("DNS resolver thread failed: {err}")));
        }
        Self { state }
    }
}

impl Future for BlockingDnsResolve {
    type Output = Result<reqwest::dns::Addrs, Box<dyn std::error::Error + Send + Sync>>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let mut guard = self.state.result.lock().unwrap();
        if let Some(res) = guard.take() {
            return Poll::Ready(match res {
                Ok(addrs) => Ok(Box::new(addrs.into_iter())),
                Err(msg) => Err(Box::new(std::io::Error::new(
                    ErrorKind::PermissionDenied,
                    msg,
                ))),
            });
        }
        *self.state.waker.lock().unwrap() = Some(cx.waker().clone());
        Poll::Pending
    }
}

fn audio_origin_matches(url: &reqwest::Url, allowed_origin: Option<&str>) -> bool {
    allowed_origin
        .is_some_and(|origin| origin.eq_ignore_ascii_case(&url.origin().ascii_serialization()))
}

fn audio_host_is_explicit_local_name(host: &str) -> bool {
    let trimmed = host.trim_end_matches('.').to_ascii_lowercase();
    trimmed == "localhost" || trimmed.ends_with(".localhost") || trimmed.ends_with(".local")
}

pub(crate) fn validate_audio_url(
    url: &reqwest::Url,
    allowed_origin: Option<&str>,
    allow_loopback_for_tests: bool,
) -> std::io::Result<()> {
    if !url.username().is_empty() || url.password().is_some() {
        return Err(std::io::Error::new(
            ErrorKind::InvalidInput,
            "audio URL must not carry credentials",
        ));
    }
    let Some(host_str) = url.host_str() else {
        return Err(std::io::Error::new(
            ErrorKind::InvalidInput,
            "audio URL missing host",
        ));
    };
    if audio_origin_matches(url, allowed_origin) {
        return if matches!(url.scheme(), "http" | "https") {
            Ok(())
        } else {
            Err(std::io::Error::new(
                ErrorKind::InvalidInput,
                "unsupported audio URL scheme",
            ))
        };
    }

    let literal_ip = host_str
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(host_str)
        .parse::<IpAddr>()
        .ok();
    let is_loopback_literal = match literal_ip {
        Some(IpAddr::V4(ip)) => ip.is_loopback(),
        Some(IpAddr::V6(ip)) => ip.to_canonical().is_loopback(),
        None => host_str.eq_ignore_ascii_case("localhost"),
    };
    if allow_loopback_for_tests && url.scheme() == "http" && is_loopback_literal {
        return Ok(());
    }
    if url.scheme() != "https" {
        return Err(std::io::Error::new(
            ErrorKind::InvalidInput,
            "audio URL must use HTTPS",
        ));
    }
    if let Some(ip) = literal_ip {
        if !rytm_core::is_global_public_ip(ip) {
            return Err(std::io::Error::new(
                ErrorKind::PermissionDenied,
                "audio URL targets non-public IP address",
            ));
        }
    } else if audio_host_is_explicit_local_name(host_str) {
        return Err(std::io::Error::new(
            ErrorKind::PermissionDenied,
            "audio URL targets restricted local hostname",
        ));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn send_guarded_audio_request(
    public_client: &Result<reqwest::blocking::Client, String>,
    allowed_origin_client: &Result<reqwest::blocking::Client, String>,
    allowed_origin: Option<&str>,
    allow_loopback_for_tests: bool,
    method: reqwest::Method,
    raw_url: &str,
    user_agent: &str,
    range_header: Option<&str>,
    stop: &AtomicBool,
) -> std::io::Result<reqwest::blocking::Response> {
    let mut current = reqwest::Url::parse(raw_url).map_err(|e| {
        std::io::Error::new(ErrorKind::InvalidInput, format!("invalid audio URL: {e}"))
    })?;

    for hop in 0..=10 {
        if stop.load(Ordering::Acquire) {
            return Err(std::io::Error::new(
                ErrorKind::Interrupted,
                "audio request stopped",
            ));
        }
        validate_audio_url(&current, allowed_origin, allow_loopback_for_tests)?;
        let use_allowed_client =
            allow_loopback_for_tests || audio_origin_matches(&current, allowed_origin);
        let client = if use_allowed_client {
            allowed_origin_client
        } else {
            public_client
        }
        .as_ref()
        .map_err(|e| {
            std::io::Error::new(
                ErrorKind::Other,
                format!("audio HTTP client unavailable: {e}"),
            )
        })?;

        let mut req = client
            .request(method.clone(), current.clone())
            .header(reqwest::header::ACCEPT_ENCODING, "identity")
            .header(reqwest::header::USER_AGENT, user_agent);
        if let Some(range) = range_header {
            req = req.header(reqwest::header::RANGE, range);
        }
        let resp = req
            .send()
            .map_err(|e| std::io::Error::new(ErrorKind::Other, e.to_string()))?;

        if matches!(
            resp.status(),
            reqwest::StatusCode::MOVED_PERMANENTLY
                | reqwest::StatusCode::FOUND
                | reqwest::StatusCode::SEE_OTHER
                | reqwest::StatusCode::TEMPORARY_REDIRECT
                | reqwest::StatusCode::PERMANENT_REDIRECT
        ) {
            if hop == 10 {
                return Err(std::io::Error::new(
                    ErrorKind::InvalidData,
                    "too many HTTP redirects reading audio stream",
                ));
            }
            let location = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| {
                    std::io::Error::new(
                        ErrorKind::InvalidData,
                        "audio redirect missing Location header",
                    )
                })?;
            current = current.join(location).map_err(|e| {
                std::io::Error::new(
                    ErrorKind::InvalidInput,
                    format!("invalid redirect URL: {e}"),
                )
            })?;
            continue;
        }
        return Ok(resp);
    }
    unreachable!()
}

fn send_guarded_audio_get(
    shared: &HttpSharedState,
    raw_url: &str,
    user_agent: &str,
    range_header: &str,
) -> std::io::Result<reqwest::blocking::Response> {
    send_guarded_audio_request(
        &shared.public_client,
        &shared.allowed_origin_client,
        shared.allowed_origin.as_deref(),
        shared.allow_loopback_for_tests,
        reqwest::Method::GET,
        raw_url,
        user_agent,
        Some(range_header),
        &shared.stop_flag,
    )
}

#[derive(Debug)]
enum RangeOutcome {
    Chunk {
        data: Vec<u8>,
        total_len: Option<u64>,
        content_type: String,
        truncated_hint: bool,
    },
    FullBody {
        body: Vec<u8>,
        content_type: String,
    },
    NotSatisfiable {
        total_len: Option<u64>,
    },
}

fn sleep_interruptible(ms: u64, stop_flag: &AtomicBool) {
    let mut rem = ms;
    while rem > 0 && !stop_flag.load(Ordering::Acquire) {
        let step = rem.min(25);
        std::thread::sleep(Duration::from_millis(step));
        rem -= step;
    }
}

/// Parse `Content-Range: bytes <start>-<end>/<total|*>` into `(start, end, total)`.
fn parse_content_range_bounds(header: &str) -> Option<(u64, u64, Option<u64>)> {
    let trimmed = header.trim();
    let rest = trimmed
        .strip_prefix("bytes ")
        .or_else(|| trimmed.strip_prefix("BYTES "))?;
    let (range_part, total_part) = rest.split_once('/')?;
    let total = match total_part.trim() {
        "*" => None,
        v => Some(v.parse::<u64>().ok()?),
    };
    let (s, e) = range_part.trim().split_once('-')?;
    let start = s.trim().parse::<u64>().ok()?;
    let end = e.trim().parse::<u64>().ok()?;
    Some((start, end, total))
}

fn check_refreshed_length(shared: &HttpSharedState, total_len: Option<u64>) -> std::io::Result<()> {
    if let (Some(prev_len), Some(new_len)) = (shared.cache.lock().total_len, total_len)
        && prev_len != new_len
    {
        return Err(std::io::Error::new(
            ErrorKind::InvalidData,
            format!("HTTP stream length changed after URL refresh ({prev_len} -> {new_len})"),
        ));
    }
    Ok(())
}

fn http_body_error(error: std::io::Error) -> std::io::Error {
    if error.kind() == ErrorKind::UnexpectedEof {
        std::io::Error::new(ErrorKind::BrokenPipe, error)
    } else {
        error
    }
}

fn fetch_range_with_retry(
    shared: &HttpSharedState,
    start: u64,
    end: u64,
) -> std::io::Result<RangeOutcome> {
    let mut target_end = end.max(start);
    let mut cursor = start;
    let mut sub_chunk = shared
        .adaptive_chunk_bytes
        .load(Ordering::Relaxed)
        .clamp(HTTP_MIN_ADAPTIVE_CHUNK_SIZE, HTTP_CHUNK_SIZE);
    let mut assembled = Vec::new();
    let mut known_total: Option<u64> = None;
    let mut last_content_type = String::new();
    let mut refreshed_source = None;
    let mut last_err: Option<std::io::Error>;
    let mut retry_idx = 0usize;

    while cursor <= target_end {
        if shared.stop_flag.load(Ordering::Acquire) {
            return Err(std::io::Error::new(
                ErrorKind::Interrupted,
                "HTTP stream stopped",
            ));
        }

        let req_end = target_end.min(cursor.saturating_add(sub_chunk as u64 - 1));
        let req_span = req_end.saturating_sub(cursor).saturating_add(1) as usize;
        let range_header = format!("bytes={cursor}-{req_end}");
        let source = refreshed_source
            .clone()
            .unwrap_or_else(|| shared.url_state.lock().source.clone());

        if let Some(host_key) = rytm_core::request_policy::cooldown_key_for_url(&source.url) {
            while let Some(wait) = shared.cooldown.remaining(&host_key) {
                if shared.stop_flag.load(Ordering::Acquire) {
                    return Err(std::io::Error::new(
                        ErrorKind::Interrupted,
                        "audio range request interrupted",
                    ));
                }
                let step_ms = u64::try_from(wait.as_millis())
                    .unwrap_or(5_000)
                    .clamp(1, 5_000);
                sleep_interruptible(step_ms, &shared.stop_flag);
            }
        }

        let resp = match send_guarded_audio_get(
            shared,
            &source.url,
            source.effective_user_agent(),
            &range_header,
        ) {
            Ok(r) => r,
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::InvalidInput | ErrorKind::PermissionDenied | ErrorKind::InvalidData
                ) =>
            {
                return Err(e);
            }
            Err(e) => {
                last_err = Some(e);
                if retry_idx < RETRY_BACKOFF_MS.len() {
                    sleep_interruptible(RETRY_BACKOFF_MS[retry_idx], &shared.stop_flag);
                    retry_idx += 1;
                    continue;
                }
                return Err(last_err.unwrap_or_else(|| {
                    std::io::Error::new(ErrorKind::Other, "HTTP range read failed")
                }));
            }
        };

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

        if status == reqwest::StatusCode::FORBIDDEN && req_span > HTTP_MIN_ADAPTIVE_CHUNK_SIZE {
            sub_chunk = (req_span / 2).max(HTTP_MIN_ADAPTIVE_CHUNK_SIZE);
            shared
                .adaptive_chunk_bytes
                .store(sub_chunk, Ordering::Relaxed);
            continue;
        }

        if status == reqwest::StatusCode::FORBIDDEN || status == reqwest::StatusCode::GONE {
            if refreshed_source.is_none() {
                let cb_opt = shared.url_state.lock().refresh_cb.clone();
                if let Some(mut new_source) = cb_opt.and_then(|cb| cb()) {
                    new_source.url = new_source.url.trim().to_owned();
                    if !new_source.url.is_empty() {
                        refreshed_source = Some(new_source);
                        continue;
                    }
                }
            }
            return Err(std::io::Error::new(
                ErrorKind::PermissionDenied,
                format!("HTTP {} reading range {range_header}", status.as_u16()),
            ));
        }

        if status == reqwest::StatusCode::TOO_MANY_REQUESTS || status.is_server_error() {
            let retry_after = resp
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| {
                    rytm_core::request_policy::parse_retry_after(v, std::time::SystemTime::now())
                });
            if let Some(host_key) = rytm_core::request_policy::cooldown_key_for_url(&source.url)
                && (status == reqwest::StatusCode::TOO_MANY_REQUESTS || retry_after.is_some())
            {
                shared.cooldown.record_retry_after(
                    &host_key,
                    retry_after.unwrap_or(Duration::from_millis(
                        RETRY_BACKOFF_MS[retry_idx.min(RETRY_BACKOFF_MS.len() - 1)],
                    )),
                );
            }
            last_err = Some(std::io::Error::new(
                ErrorKind::Other,
                format!("HTTP {} reading range {range_header}", status.as_u16()),
            ));
            if retry_idx < RETRY_BACKOFF_MS.len() {
                if retry_after.is_none() {
                    sleep_interruptible(RETRY_BACKOFF_MS[retry_idx], &shared.stop_flag);
                }
                retry_idx += 1;
                continue;
            }
            return Err(last_err.unwrap_or_else(|| {
                std::io::Error::new(ErrorKind::Other, "HTTP range read failed")
            }));
        }

        if status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
            let total_len = resp
                .headers()
                .get(reqwest::header::CONTENT_RANGE)
                .and_then(|v| v.to_str().ok())
                .and_then(parse_content_range_total);
            if refreshed_source.is_some() {
                check_refreshed_length(shared, total_len)?;
            }
            if cursor > start && !assembled.is_empty() {
                return Ok(RangeOutcome::Chunk {
                    data: assembled,
                    total_len: total_len.or(known_total).or(Some(cursor)),
                    content_type: last_content_type,
                    truncated_hint: false,
                });
            }
            if {
                let cache = shared.cache.lock();
                cache.full_body.is_none() && cache.total_len.is_some_and(|len| start < len)
            } {
                return Err(std::io::Error::new(
                    ErrorKind::BrokenPipe,
                    format!("HTTP 416 unexpected for range {range_header} before EOF"),
                ));
            }
            return Ok(RangeOutcome::NotSatisfiable { total_len });
        }

        if !status.is_success() {
            return Err(std::io::Error::new(
                ErrorKind::NotFound,
                format!("HTTP {} reading range {range_header}", status.as_u16()),
            ));
        }

        if status == reqwest::StatusCode::PARTIAL_CONTENT {
            let content_range_hdr = resp
                .headers()
                .get(reqwest::header::CONTENT_RANGE)
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned);
            let Some((cs, ce, total_len)) = content_range_hdr
                .as_deref()
                .and_then(parse_content_range_bounds)
            else {
                return Err(std::io::Error::new(
                    ErrorKind::InvalidData,
                    format!(
                        "HTTP 206 missing or malformed Content-Range for {range_header}: {:?}",
                        content_range_hdr
                    ),
                ));
            };
            if cs != cursor || ce < cs || ce > req_end || total_len.is_some_and(|t| ce >= t) {
                return Err(std::io::Error::new(
                    ErrorKind::InvalidData,
                    format!(
                        "HTTP 206 Content-Range {cs}-{ce}/{total_len:?} does not match requested {cursor}-{req_end}"
                    ),
                ));
            }
            let expected_len = usize::try_from(ce - cs + 1).map_err(|_| {
                std::io::Error::new(
                    ErrorKind::InvalidData,
                    format!("HTTP 206 Content-Range span overflows usize: {cs}-{ce}"),
                )
            })?;

            if refreshed_source.is_some() {
                check_refreshed_length(shared, total_len)?;
            }
            let mut data = Vec::with_capacity(expected_len.min(req_span));
            match resp
                .take((expected_len as u64).saturating_add(1))
                .read_to_end(&mut data)
            {
                Ok(_) => {
                    if data.len() > expected_len {
                        return Err(std::io::Error::new(
                            ErrorKind::InvalidData,
                            format!(
                                "HTTP 206 body exceeded Content-Range ({} > {expected_len} bytes)",
                                data.len()
                            ),
                        ));
                    }
                    if data.len() < expected_len {
                        last_err = Some(std::io::Error::new(
                            ErrorKind::BrokenPipe,
                            format!(
                                "HTTP chunk truncated mid-stream ({} < {expected_len} bytes)",
                                data.len()
                            ),
                        ));
                        if retry_idx < RETRY_BACKOFF_MS.len() {
                            sleep_interruptible(RETRY_BACKOFF_MS[retry_idx], &shared.stop_flag);
                            retry_idx += 1;
                            continue;
                        }
                        return Err(last_err.unwrap_or_else(|| {
                            std::io::Error::new(ErrorKind::BrokenPipe, "HTTP chunk truncated")
                        }));
                    }
                    if let Some(ref new_src) = refreshed_source {
                        shared.url_state.lock().source = new_src.clone();
                    }
                    if last_content_type.is_empty() && !content_type.is_empty() {
                        last_content_type = content_type;
                    }
                    if let Some(t) = total_len {
                        known_total = Some(t);
                        if t == 0 {
                            target_end = 0;
                        } else {
                            target_end = target_end.min(t - 1);
                        }
                    }
                    let got = data.len();
                    let short_unknown = got < req_span && known_total.is_none();
                    assembled.extend_from_slice(&data);
                    if got == 0 || short_unknown {
                        return Ok(RangeOutcome::Chunk {
                            data: assembled,
                            total_len: known_total,
                            content_type: last_content_type,
                            truncated_hint: short_unknown,
                        });
                    }
                    cursor = cursor.saturating_add(got as u64);
                    retry_idx = 0;
                    continue;
                }
                Err(e) => {
                    last_err = Some(http_body_error(e));
                    if retry_idx < RETRY_BACKOFF_MS.len() {
                        sleep_interruptible(RETRY_BACKOFF_MS[retry_idx], &shared.stop_flag);
                        retry_idx += 1;
                        continue;
                    }
                    return Err(last_err.unwrap_or_else(|| {
                        std::io::Error::new(ErrorKind::Other, "HTTP range body failed")
                    }));
                }
            }
        } else if cursor == start {
            // Origin returned 200 OK instead of 206 Partial Content: buffer bounded response.
            if refreshed_source.is_some() {
                check_refreshed_length(shared, resp.content_length())?;
            }
            let mut body = Vec::new();
            match resp
                .take((HTTP_MAX_FULL_BYTES + 1) as u64)
                .read_to_end(&mut body)
            {
                Ok(_) => {
                    if body.len() > HTTP_MAX_FULL_BYTES {
                        return Err(std::io::Error::new(
                            ErrorKind::InvalidData,
                            "HTTP audio stream without Range support exceeds 64 MiB limit",
                        ));
                    }
                    if let Some(source) = refreshed_source {
                        check_refreshed_length(shared, Some(body.len() as u64))?;
                        shared.url_state.lock().source = source;
                    }
                    return Ok(RangeOutcome::FullBody { body, content_type });
                }
                Err(e) => {
                    last_err = Some(http_body_error(e));
                    if retry_idx < RETRY_BACKOFF_MS.len() {
                        sleep_interruptible(RETRY_BACKOFF_MS[retry_idx], &shared.stop_flag);
                        retry_idx += 1;
                        continue;
                    }
                    return Err(last_err.unwrap_or_else(|| {
                        std::io::Error::new(ErrorKind::Other, "HTTP body read failed")
                    }));
                }
            }
        } else {
            return Err(std::io::Error::new(
                ErrorKind::InvalidData,
                "HTTP origin stopped honouring Range mid-chunk",
            ));
        }
    }

    if let Some(source) = refreshed_source {
        shared.url_state.lock().source = source;
    }
    Ok(RangeOutcome::Chunk {
        data: assembled,
        total_len: known_total,
        content_type: last_content_type,
        truncated_hint: false,
    })
}

fn prefetch_worker(shared: Arc<HttpSharedState>) {
    struct InFlightGuard<'a> {
        shared: &'a HttpSharedState,
        span: (u64, u64),
        active: bool,
    }

    impl<'a> InFlightGuard<'a> {
        fn new(shared: &'a HttpSharedState, span: (u64, u64)) -> Self {
            Self {
                shared,
                span,
                active: true,
            }
        }

        fn disarm(&mut self) {
            self.active = false;
        }
    }

    impl Drop for InFlightGuard<'_> {
        fn drop(&mut self) {
            if !self.active {
                return;
            }
            let mut cache = self.shared.cache.lock();
            if cache.in_flight == Some(self.span) {
                cache.in_flight = None;
            }
            self.shared.cv.notify_all();
        }
    }

    loop {
        let (start, end) = {
            let mut cache = shared.cache.lock();
            while !cache.stop && cache.pending_prefetch.is_none() {
                shared.cv.wait(&mut cache);
            }
            if cache.stop {
                break;
            }
            let Some(target_start) = cache.pending_prefetch.take() else {
                continue;
            };
            if cache.full_body.is_some()
                || cache.contains_pos(target_start)
                || cache.total_len.is_some_and(|t| target_start >= t)
            {
                continue;
            }
            let mut target_end = target_start.saturating_add(HTTP_CHUNK_SIZE as u64 - 1);
            if let Some(total) = cache.total_len {
                target_end = target_end.min(total - 1);
            }
            if let Some(next_cached) = cache.next_chunk_start_after(target_start) {
                target_end = target_end.min(next_cached.saturating_sub(1));
            }
            if target_end < target_start {
                continue;
            }
            let span = (target_start, target_end);
            cache.in_flight = Some(span);
            span
        };

        let mut in_flight_guard = InFlightGuard::new(&shared, (start, end));

        let outcome = fetch_range_with_retry(&shared, start, end);

        {
            let mut cache = shared.cache.lock();
            if cache.in_flight == Some((start, end)) {
                cache.in_flight = None;
            }
            if let Ok(res) = outcome {
                match res {
                    RangeOutcome::Chunk {
                        data,
                        total_len,
                        truncated_hint,
                        ..
                    } => {
                        if cache.full_body.is_none() {
                            if let Some(t) = total_len {
                                cache.total_len = Some(t);
                            } else if truncated_hint {
                                cache.total_len = Some(start.saturating_add(data.len() as u64));
                            }
                            cache.insert_chunk(start, data);
                        }
                    }
                    RangeOutcome::FullBody { body, .. } => {
                        cache.set_full_body(body);
                    }
                    RangeOutcome::NotSatisfiable { total_len } => {
                        if cache.full_body.is_none() {
                            if let Some(t) = total_len {
                                cache.total_len = Some(t);
                            } else if cache.total_len.is_none() {
                                cache.total_len = Some(start);
                            }
                        }
                    }
                }
            }
            in_flight_guard.disarm();
        }
        shared.cv.notify_all();
    }
}

/// Seekable, bounded-cache HTTP Range `MediaSource` for Symphonia streaming.
///
/// Bootstraps playback with a 256 KiB initial range request for fast TTFA, then
/// fetches 2 MiB byte ranges on demand with 1-chunk background lookahead
/// prefetch once past 50% of the current chunk, exponential retry backoff on
/// transient/429/5xx errors, and transparent URL refresh on mid-stream HTTP 403/410.
struct HttpRangeMediaSource {
    shared: Arc<HttpSharedState>,
    pos: u64,
    content_type: String,
}

impl Drop for HttpRangeMediaSource {
    fn drop(&mut self) {
        self.shared.stop_flag.store(true, Ordering::Release);
        {
            let mut cache = self.shared.cache.lock();
            cache.stop = true;
            cache.pending_prefetch = None;
        }
        self.shared.cv.notify_all();
    }
}

impl HttpRangeMediaSource {
    fn open_with_refresh(
        source: RefreshedUrl,
        refresh_cb: Option<UrlRefreshWithHeadersFn>,
        allowed_origin: Option<String>,
    ) -> Result<Self, AudioError> {
        let (public_client, allowed_origin_client) = build_audio_http_clients(HTTP_RANGE_TIMEOUT);

        let shared = Arc::new(HttpSharedState {
            public_client,
            allowed_origin_client,
            allowed_origin,
            allow_loopback_for_tests: cfg!(test),
            url_state: ParkingMutex::new(UrlState { source, refresh_cb }),
            cache: ParkingMutex::new(ChunkCache::new()),
            cv: ParkingCondvar::new(),
            stop_flag: AtomicBool::new(false),
            adaptive_chunk_bytes: AtomicUsize::new(HTTP_CHUNK_SIZE),
            cooldown: rytm_core::request_policy::HostCooldown::new(),
        });

        let end = HTTP_BOOTSTRAP_BYTES as u64 - 1;
        let outcome = fetch_range_with_retry(&shared, 0, end)
            .map_err(|e| AudioError::Io(format!("HTTP open failed: {e}")))?;

        let content_type = match outcome {
            RangeOutcome::Chunk {
                data,
                total_len,
                content_type,
                truncated_hint,
            } => {
                let effective_total = total_len.or_else(|| {
                    if truncated_hint {
                        Some(data.len() as u64)
                    } else {
                        None
                    }
                });
                {
                    let mut cache = shared.cache.lock();
                    cache.total_len = effective_total;
                    cache.insert_chunk(0, data);
                }
                content_type
            }
            RangeOutcome::FullBody { body, content_type } => {
                let mut cache = shared.cache.lock();
                cache.set_full_body(body);
                content_type
            }
            RangeOutcome::NotSatisfiable { .. } => {
                return Err(AudioError::Io("HTTP 416 opening initial chunk".into()));
            }
        };

        Ok(Self {
            shared,
            pos: 0,
            content_type,
        })
    }

    fn extension_hint(&self) -> Option<&'static str> {
        ext_hint_from_mime(&self.content_type)
            .or_else(|| ext_hint_from_url(&self.shared.url_state.lock().source.url))
    }

    fn schedule_lookahead(&self, next_start: u64) {
        let spawn_worker = {
            let mut cache = self.shared.cache.lock();
            if cache.stop
                || cache.full_body.is_some()
                || cache.contains_pos(next_start)
                || cache
                    .in_flight
                    .is_some_and(|(s, e)| next_start >= s && next_start <= e)
                || cache.pending_prefetch == Some(next_start)
                || cache.total_len.is_some_and(|t| next_start >= t)
            {
                return;
            }
            cache.pending_prefetch = Some(next_start);
            if !cache.prefetch_spawned {
                cache.prefetch_spawned = true;
                true
            } else {
                false
            }
        };
        if spawn_worker {
            let worker_shared = Arc::clone(&self.shared);
            if std::thread::Builder::new()
                .name("rytm-http-prefetch".into())
                .spawn(move || prefetch_worker(worker_shared))
                .is_err()
            {
                let mut cache = self.shared.cache.lock();
                cache.prefetch_spawned = false;
                cache.pending_prefetch = None;
                return;
            }
        }
        self.shared.cv.notify_all();
    }

    fn ensure_chunk_for_pos(&self, target_pos: u64) -> std::io::Result<()> {
        let (start, end) = {
            let mut cache = self.shared.cache.lock();
            while cache
                .in_flight
                .is_some_and(|(s, e)| target_pos >= s && target_pos <= e)
                && !cache.stop
            {
                self.shared.cv.wait(&mut cache);
            }
            if cache.full_body.is_some() || cache.contains_pos(target_pos) {
                return Ok(());
            }
            if let Some(total) = cache.total_len {
                if target_pos >= total {
                    return Ok(());
                }
            }
            let start = target_pos;
            let mut end = start.saturating_add(HTTP_CHUNK_SIZE as u64 - 1);
            if let Some(total) = cache.total_len {
                end = end.min(total - 1);
            }
            if let Some(next_cached) = cache.next_chunk_start_after(start) {
                end = end.min(next_cached.saturating_sub(1));
            }
            if cache
                .pending_prefetch
                .is_some_and(|p| p >= start && p <= end)
            {
                cache.pending_prefetch = None;
            }
            (start, end)
        };

        match fetch_range_with_retry(&self.shared, start, end) {
            Ok(RangeOutcome::Chunk {
                data,
                total_len,
                truncated_hint,
                ..
            }) => {
                let mut cache = self.shared.cache.lock();
                if cache.full_body.is_none() {
                    if let Some(t) = total_len {
                        cache.total_len = Some(t);
                    } else if truncated_hint {
                        cache.total_len = Some(start.saturating_add(data.len() as u64));
                    }
                    cache.insert_chunk(start, data);
                }
                Ok(())
            }
            Ok(RangeOutcome::FullBody { body, .. }) => {
                let mut cache = self.shared.cache.lock();
                cache.set_full_body(body);
                Ok(())
            }
            Ok(RangeOutcome::NotSatisfiable { total_len }) => {
                let mut cache = self.shared.cache.lock();
                if cache.full_body.is_some() {
                    return Ok(());
                }
                if let Some(t) = total_len {
                    cache.total_len = Some(t);
                } else if cache.total_len.is_none() {
                    cache.total_len = Some(start);
                }
                if cache.total_len.is_some_and(|t| self.pos >= t) {
                    Ok(())
                } else {
                    Err(std::io::Error::new(
                        ErrorKind::BrokenPipe,
                        format!("HTTP 416 unexpected at pos {}", self.pos),
                    ))
                }
            }
            Err(err) => {
                let cache = self.shared.cache.lock();
                if cache.full_body.is_some() || cache.contains_pos(target_pos) {
                    Ok(())
                } else {
                    Err(err)
                }
            }
        }
    }
}

impl Read for HttpRangeMediaSource {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }

        {
            let cache = self.shared.cache.lock();
            if let Some(full) = &cache.full_body {
                let Ok(start) = usize::try_from(self.pos) else {
                    return Ok(0);
                };
                if start >= full.len() {
                    return Ok(0);
                }
                let n = buf.len().min(full.len() - start);
                buf[..n].copy_from_slice(&full[start..start + n]);
                self.pos += n as u64;
                return Ok(n);
            }
            if cache.total_len.is_some_and(|len| self.pos >= len) {
                return Ok(0);
            }
        }

        self.ensure_chunk_for_pos(self.pos)?;

        let (n, lookahead_next) = {
            let mut cache = self.shared.cache.lock();
            if let Some(full) = &cache.full_body {
                let Ok(start) = usize::try_from(self.pos) else {
                    return Ok(0);
                };
                if start >= full.len() {
                    return Ok(0);
                }
                let n = buf.len().min(full.len() - start);
                buf[..n].copy_from_slice(&full[start..start + n]);
                self.pos += n as u64;
                return Ok(n);
            }
            if cache.total_len.is_some_and(|len| self.pos >= len) {
                return Ok(0);
            }
            let Some((chunk_start, chunk_len, n)) = (|| {
                let (start, chunk) = cache.find_chunk(self.pos)?;
                let offset = usize::try_from(self.pos - start).ok()?;
                let avail = chunk.len().checked_sub(offset)?;
                if avail == 0 {
                    return None;
                }
                let n = buf.len().min(avail);
                buf[..n].copy_from_slice(&chunk[offset..offset + n]);
                Some((start, chunk.len(), n))
            })() else {
                return Err(std::io::Error::new(
                    ErrorKind::BrokenPipe,
                    format!("HTTP chunk unavailable before EOF at offset {}", self.pos),
                ));
            };
            cache.touch_chunk(chunk_start);
            self.pos += n as u64;
            let progressed = self.pos.saturating_sub(chunk_start);
            let half = (chunk_len / 2) as u64;
            let lookahead = if progressed >= half {
                Some(chunk_start.saturating_add(chunk_len as u64))
            } else {
                None
            };
            (n, lookahead)
        };

        if let Some(next_start) = lookahead_next {
            self.schedule_lookahead(next_start);
        }
        Ok(n)
    }
}

impl Seek for HttpRangeMediaSource {
    fn seek(&mut self, style: SeekFrom) -> std::io::Result<u64> {
        let total_len = self.shared.cache.lock().total_len;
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
                let total = total_len.ok_or_else(|| {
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
            std::io::Error::new(
                ErrorKind::InvalidInput,
                "seek position overflow or negative",
            )
        })?;
        self.pos = target;
        Ok(target)
    }
}

impl MediaSource for HttpRangeMediaSource {
    fn is_seekable(&self) -> bool {
        self.shared.cache.lock().total_len.is_some()
    }

    fn byte_len(&self) -> Option<u64> {
        self.shared.cache.lock().total_len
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
/// `rubato` 64-bit Windowed-Sinc resampling.
///
/// When `from == to`, operates in bit-exact pass-through mode with zero
/// latency and zero sample modification. When sample rates differ (e.g.
/// `44.1 kHz` -> `48 kHz`), uses 64-bit 256-tap `BlackmanHarris2` Cubic
/// Windowed-Sinc resampling (`rubato::Async<f64>`) with automatic anti-aliasing
/// cutoff, startup-delay trimming, non-finite scrubbing, and soft overshoot protection.
pub(crate) struct HiFiResampler {
    mode: ResamplerMode,
    in_queue: VecDeque<f32>,
    out_queue: VecDeque<f32>,
}

enum ResamplerMode {
    PassThrough,
    Rubato {
        resampler: Box<dyn Resampler<f64>>,
        kind: ResamplerKind,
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

#[inline]
fn soft_limit_resampler_sample(x: f64) -> f32 {
    if !x.is_finite() {
        return 0.0;
    }
    const KNEE: f64 = 0.99;
    let ax = x.abs();
    if ax <= KNEE {
        x as f32
    } else {
        let u = (ax - KNEE) / (1.0 - KNEE);
        let shaped = KNEE + (1.0 - KNEE) * u.tanh();
        (if x < 0.0 { -shaped } else { shaped }) as f32
    }
}

impl fmt::Debug for HiFiResampler {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HiFiResampler")
            .field("passthrough", &self.is_passthrough())
            .field("kind", &self.kind())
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
        let params = SincInterpolationParameters {
            sinc_len: 256,
            f_cutoff: None,
            interpolation: SincInterpolationType::Cubic,
            oversampling_factor: 256,
            window: WindowFunction::BlackmanHarris2,
        };
        let (resampler, kind): (Box<dyn Resampler<f64>>, ResamplerKind) =
            match Async::<f64>::new_sinc(ratio, 1.0, &params, 1024, 2, FixedAsync::Input) {
                Ok(sinc) => (Box::new(sinc), ResamplerKind::RubatoSinc64),
                Err(_) => {
                    let fft =
                        Fft::<f64>::new(from as usize, to as usize, 1024, 2, FixedSync::Input)
                            .expect("valid FFT resampler parameters");
                    (Box::new(fft), ResamplerKind::RubatoFft64)
                }
            };

        let chunk_in = resampler.input_frames_next().max(1);
        let max_out = resampler.output_frames_max().max(chunk_in);
        let delay_remaining = resampler.output_delay();

        Self {
            mode: ResamplerMode::Rubato {
                resampler,
                kind,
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

    pub(crate) fn kind(&self) -> ResamplerKind {
        match &self.mode {
            ResamplerMode::PassThrough => ResamplerKind::PassThrough1To1,
            ResamplerMode::Rubato { kind, .. } => *kind,
        }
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
                self.out_queue.extend(
                    stereo[..even_samples]
                        .iter()
                        .map(|&s| if s.is_finite() { s } else { 0.0 }),
                );
            }
            ResamplerMode::Rubato {
                input_frames_total, ..
            } => {
                self.in_queue.extend(
                    stereo[..even_samples]
                        .iter()
                        .map(|&s| if s.is_finite() { s } else { 0.0 }),
                );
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
            out_queue.push_back(soft_limit_resampler_sample(buf_out[f * 2]));
            out_queue.push_back(soft_limit_resampler_sample(buf_out[f * 2 + 1]));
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
            ..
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
            let Ok(mut out_ad) = InterleavedSlice::new_mut(&mut out_f64[..max_out * 2], 2, max_out)
            else {
                break;
            };
            if let Ok((_used, produced)) = resampler.process_into_buffer(&in_ad, &mut out_ad, None)
            {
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

const OPUS_SEEK_PREROLL_FRAMES: usize = 3_840;
const OPUS_MAX_PACKET_FRAMES_48K: usize = 5_760;

fn opus_packet_frames(data: &[u8]) -> Option<usize> {
    let &toc = data.first()?;
    let config = (toc >> 3) & 0x1F;
    let frame_samples = match config {
        0..=11 => [480, 960, 1_920, 2_880][usize::from(config & 3)],
        12..=15 => [480, 960][usize::from(config & 1)],
        16..=31 => 120 << (config & 3),
        _ => unreachable!(),
    };
    let frame_count = match toc & 0x03 {
        0 => 1,
        1 | 2 => 2,
        3 => {
            let &count_byte = data.get(1)?;
            let count = usize::from(count_byte & 0x3F);
            if count == 0 || count > 48 {
                return None;
            }
            count
        }
        _ => unreachable!(),
    };
    let total = frame_samples * frame_count;
    (total <= OPUS_MAX_PACKET_FRAMES_48K).then_some(total)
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
fn parse_replaygain_db(val: &MetaValue) -> Option<f32> {
    match val {
        MetaValue::Float(f) => (*f).is_finite().then_some(*f as f32),
        MetaValue::String(s) => s
            .trim()
            .trim_end_matches("dB")
            .trim_end_matches("db")
            .trim()
            .parse::<f32>()
            .ok()
            .filter(|v| v.is_finite()),
        _ => None,
    }
}

fn parse_replaygain_peak(val: &MetaValue) -> Option<f32> {
    match val {
        MetaValue::Float(f) => (*f > 0.0 && f.is_finite()).then_some(*f as f32),
        MetaValue::String(s) => s
            .trim()
            .parse::<f32>()
            .ok()
            .filter(|p| p.is_finite() && *p > 0.0),
        _ => None,
    }
}

fn extract_replaygain_revision(rev: &MetadataRevision) -> (Option<f32>, Option<f32>) {
    let mut track_lkfs = None;
    let mut track_peak = None;
    let mut album_peak = None;
    for tag in rev.tags() {
        let key_upper = tag.key.to_ascii_uppercase();
        if tag.std_key == Some(StandardTagKey::ReplayGainTrackPeak)
            || key_upper == "REPLAYGAIN_TRACK_PEAK"
        {
            if let Some(p) = parse_replaygain_peak(&tag.value) {
                track_peak = Some(p);
            }
        } else if (tag.std_key == Some(StandardTagKey::ReplayGainAlbumPeak)
            || key_upper == "REPLAYGAIN_ALBUM_PEAK")
            && album_peak.is_none()
        {
            album_peak = parse_replaygain_peak(&tag.value);
        } else if (tag.std_key == Some(StandardTagKey::ReplayGainTrackGain)
            || key_upper == "REPLAYGAIN_TRACK_GAIN")
            && track_lkfs.is_none()
            && let Some(gain_db) = parse_replaygain_db(&tag.value)
        {
            // ReplayGain 1.0 reference is -18.0 LUFS.
            track_lkfs = Some((-18.0 - gain_db).clamp(-60.0, 0.0));
        }
    }
    (track_lkfs, track_peak.or(album_peak))
}

struct SymphoniaSource {
    format: Box<dyn FormatReader>,
    decoder: PacketDecoder,
    track_id: u32,
    time_base: TimeBase,
    source_rate: u32,
    source_channels: u16,
    bit_note: String,
    codec_name: String,
    duration_ms: u64,
    track_peak: Option<f32>,
    track_lkfs: Option<f32>,
    eof: bool,
    seek_skip_frames: usize,
}

impl SymphoniaSource {
    /// Probe and open `path` with symphonia.
    fn try_open(path: &Path, target_rate: u32) -> Result<Self, AudioError> {
        let file = std::fs::File::open(path)
            .map_err(|e| AudioError::Io(format!("open {}: {e}", path.display())))?;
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
        let mut probed = symphonia::default::get_probe()
            .format(
                &hint,
                mss,
                &FormatOptions::default(),
                &MetadataOptions::default(),
            )
            .map_err(map_symphonia("probe"))?;
        let (probe_lkfs, probe_peak) = probed
            .metadata
            .get()
            .as_mut()
            .and_then(|meta| meta.skip_to_latest())
            .map(extract_replaygain_revision)
            .unwrap_or((None, None));
        let mut format = probed.format;
        let (fmt_lkfs, fmt_peak) = format
            .metadata()
            .skip_to_latest()
            .map(extract_replaygain_revision)
            .unwrap_or((None, None));
        let track_lkfs = fmt_lkfs.or(probe_lkfs);
        let track_peak = fmt_peak.or(probe_peak);

        let track = format
            .tracks()
            .iter()
            .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
            .cloned()
            .ok_or_else(|| AudioError::Unsupported("no decodable audio track".into()))?;

        let cp = &track.codec_params;
        let codec_name = codec_display_name(cp.codec);

        let (source_rate, source_channels, bit_note, decoder) = if cp.codec == CODEC_TYPE_OPUS {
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
                channels as u16,
                "Lossy (Opus)".to_string(),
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
            let ch_count = cp.channels.map(|c| c.count()).ok_or_else(|| {
                AudioError::Unsupported(format!("codec {codec_name} reports no channel count"))
            })? as u16;
            let bit_note = match (cp.bits_per_sample, cp.codec) {
                (Some(bps), CODEC_TYPE_FLAC) => format!("{bps}-bit Lossless (FLAC)"),
                (Some(bps), _) if codec_name.starts_with("pcm_") => format!("{bps}-bit PCM"),
                (Some(bps), _) => format!("{bps}-bit"),
                (None, CODEC_TYPE_FLAC) => "Lossless (FLAC)".to_string(),
                (None, CODEC_TYPE_AAC) => "Lossy (AAC)".to_string(),
                (None, CODEC_TYPE_MP3) => "Lossy (MP3)".to_string(),
                (None, CODEC_TYPE_VORBIS) => "Lossy (Vorbis)".to_string(),
                _ => "Compressed".to_string(),
            };
            let dec = symphonia::default::get_codecs()
                .make(&track.codec_params, &DecoderOptions::default())
                .map_err(map_symphonia("codec init"))?;
            (
                source_rate,
                ch_count,
                bit_note,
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
            time_base: cp
                .time_base
                .unwrap_or_else(|| TimeBase::new(1, source_rate)),
            source_rate,
            source_channels,
            bit_note,
            codec_name,
            duration_ms,
            track_peak,
            track_lkfs,
            eof: false,
            seek_skip_frames: 0,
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
                    if self.seek_skip_frames > 0
                        && *pre_skip_remaining == 0
                        && let Some(pkt_frames) = opus_packet_frames(&packet.data)
                        && self.seek_skip_frames
                            > pkt_frames.saturating_add(OPUS_SEEK_PREROLL_FRAMES)
                    {
                        self.seek_skip_frames -= pkt_frames;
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
                            self.advance_seek_skip(packet.dur());
                            continue;
                        }
                        Err(e) => return Err(map_symphonia("decode")(e)),
                    };

                    let spec = *decoded.spec();
                    let channels = spec.channels.count();
                    let frames = decoded.frames() as usize;
                    if frames == 0 || channels == 0 {
                        self.advance_seek_skip(packet.dur());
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

                    // Downmix / expand to interleaved stereo using speaker positions.
                    crate::mix::downmix_interleaved_with_channels(samples, spec.channels, out);
                    return Ok(false);
                }
            }
        }
    }

    fn frames_for_timestamp(&self, timestamp: u64) -> u128 {
        u128::from(timestamp) * u128::from(self.time_base.numer) * u128::from(self.source_rate)
            / u128::from(self.time_base.denom)
    }

    fn advance_seek_skip(&mut self, duration: u64) {
        if self.seek_skip_frames > 0 {
            let frames = self.frames_for_timestamp(duration);
            self.seek_skip_frames = self
                .seek_skip_frames
                .saturating_sub(usize::try_from(frames).unwrap_or(usize::MAX));
        }
    }

    fn seek_ms(&mut self, ms: u64) -> Result<(), AudioError> {
        let time = Time::from(ms as f64 / 1000.0);
        let seeked = self
            .format
            .seek(
                SeekMode::Coarse,
                SeekTo::Time {
                    time,
                    track_id: Some(self.track_id),
                },
            )
            .map_err(map_symphonia_seek)?;
        let mut landed_frame = self.frames_for_timestamp(seeked.actual_ts);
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
                *pre_skip_remaining = if ms == 0 || seeked.actual_ts == 0 {
                    *pre_skip_initial
                } else {
                    0
                };
                // Container timestamps include the samples trimmed at the start of Opus playback.
                landed_frame = landed_frame.saturating_sub(*pre_skip_initial as u128);
            }
        }
        let requested_frame = u128::from(ms) * u128::from(self.source_rate) / 1_000;
        self.seek_skip_frames =
            usize::try_from(requested_frame.saturating_sub(landed_frame)).unwrap_or(usize::MAX);
        self.eof = false;
        Ok(())
    }
}

/// An `ffmpeg` child-process PCM source (`f32le` stereo at the target rate).
struct FfmpegPcmSource {
    exe: PathBuf,
    child: Option<Arc<Mutex<Child>>>,
    tap: Option<std::sync::Weak<crate::gapless::SourceTap>>,
    http_error: Arc<Mutex<Option<String>>>,
    stdout: Option<BufReader<ChildStdout>>,
    pump_stop: Arc<std::sync::atomic::AtomicBool>,
    byte_scratch: Vec<u8>,
    sample_scratch: Vec<f32>,
    target_rate: u32,
    input_desc: String,
    input_kind: FfmpegInput,
    stderr_tail: Arc<Mutex<String>>,
    stderr_reader: Option<JoinHandle<()>>,
    start_ms: u64,
    total_bytes_read: u64,
    eof: bool,
}

enum FfmpegInput {
    File,
    HttpLoopbackBridge {
        user_agent: String,
        allowed_origin: Option<String>,
        allow_loopback_for_tests: bool,
    },
    HttpPipe {
        user_agent: String,
        allowed_origin: Option<String>,
        allow_loopback_for_tests: bool,
    },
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

fn strip_proxy_env(cmd: &mut Command) {
    for key in PROXY_ENV_VARS {
        cmd.env_remove(key);
    }
    cmd.env("no_proxy", "*").env("NO_PROXY", "*");
}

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

const FFMPEG_PROBE_TIMEOUT: Duration = Duration::from_secs(5);

fn ffmpeg_supports_http(exe: &Path) -> bool {
    ffmpeg_supports_http_with_timeout(exe, FFMPEG_PROBE_TIMEOUT)
}

fn ffmpeg_supports_http_with_timeout(exe: &Path, timeout: Duration) -> bool {
    let mut cmd = Command::new(exe);
    strip_proxy_env(&mut cmd);
    hide_ffmpeg_window(&mut cmd);
    cmd.args(["-hide_banner", "-protocols"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let Ok(mut child) = cmd.spawn() else {
        return false;
    };
    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return false;
    };
    let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(1);
    if std::thread::Builder::new()
        .name("rytm-ffmpeg-probe".into())
        .spawn(move || {
            let mut buf = Vec::with_capacity(16 * 1024);
            let _ = stdout.take(256 * 1024).read_to_end(&mut buf);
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
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    if !exited_ok {
        return false;
    }
    let out = rx
        .recv_timeout(Duration::from_millis(250))
        .unwrap_or_default();
    String::from_utf8_lossy(&out)
        .lines()
        .skip_while(|line| line.trim() != "Input:")
        .take_while(|line| line.trim() != "Output:")
        .any(|line| line.trim().eq_ignore_ascii_case("http"))
}

fn generate_bridge_token_path() -> String {
    static NONCE: AtomicU64 = AtomicU64::new(1);
    let seq = NONCE.fetch_add(1, Ordering::Relaxed);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64;
    let mut h1 = RandomState::new().build_hasher();
    h1.write_u64(seq ^ now);
    let mut h2 = RandomState::new().build_hasher();
    h2.write_u64(now.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ seq);
    format!("/{:016x}{:016x}", h1.finish(), h2.finish())
}

fn header_clean(value: &str) -> bool {
    !value.contains('\r') && !value.contains('\n')
}

fn bridge_response_head(resp: &reqwest::blocking::Response) -> Vec<u8> {
    let status = resp.status();
    let mut head = format!(
        "HTTP/1.1 {} {}\r\n",
        status.as_u16(),
        status.canonical_reason().unwrap_or("OK")
    );
    let mut has_accept_ranges = false;
    for name in [
        reqwest::header::CONTENT_TYPE,
        reqwest::header::CONTENT_LENGTH,
        reqwest::header::CONTENT_RANGE,
        reqwest::header::ACCEPT_RANGES,
    ] {
        if let Some(val) = resp.headers().get(&name).and_then(|v| v.to_str().ok())
            && header_clean(val)
        {
            if name == reqwest::header::ACCEPT_RANGES {
                has_accept_ranges = true;
            }
            head.push_str(&format!("{}: {}\r\n", name.as_str(), val));
        }
    }
    if !has_accept_ranges {
        head.push_str("Accept-Ranges: bytes\r\n");
    }
    head.push_str("Connection: close\r\n\r\n");
    head.into_bytes()
}

type AudioClients = (
    Result<reqwest::blocking::Client, String>,
    Result<reqwest::blocking::Client, String>,
);

struct FfmpegHttpRequest {
    clients: AudioClients,
    allowed_origin: Option<String>,
    allow_loopback_for_tests: bool,
    method: reqwest::Method,
    url: String,
    user_agent: String,
    range: Option<String>,
}

impl FfmpegHttpRequest {
    fn forward(
        self,
        output: &mut impl Write,
        bridge: bool,
        stop: &Arc<AtomicBool>,
    ) -> std::io::Result<()> {
        // Keep blocking reqwest calls off the thread owning the FFmpeg socket or stdin.
        // A rendezvous preserves backpressure and releases the reader on disconnect.
        let (tx, rx) = mpsc::sync_channel(0);
        let reader_stop = Arc::clone(stop);
        std::thread::Builder::new()
            .name("ffmpeg-http-read".into())
            .spawn(move || {
                let result = self.read_into(&tx, bridge, &reader_stop);
                if let Err(e) = result {
                    let _ = tx.send(Err(e));
                }
            })?;

        let mut started = false;
        while !stop.load(Ordering::Acquire) {
            let chunk = match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(chunk) => chunk,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            };
            if stop.load(Ordering::Acquire) {
                break;
            }
            match chunk {
                Ok(bytes) => {
                    started = true;
                    if output.write_all(&bytes).is_err() {
                        break;
                    }
                }
                Err(e) => {
                    if bridge && !started {
                        let _ = output.write_all(
                            b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        );
                    }
                    return Err(e);
                }
            }
        }
        Ok(())
    }

    fn read_into(
        self,
        tx: &mpsc::SyncSender<std::io::Result<Vec<u8>>>,
        bridge: bool,
        stop: &AtomicBool,
    ) -> std::io::Result<()> {
        let mut resp = send_guarded_audio_request(
            &self.clients.0,
            &self.clients.1,
            self.allowed_origin.as_deref(),
            self.allow_loopback_for_tests,
            self.method.clone(),
            &self.url,
            &self.user_agent,
            self.range.as_deref(),
            stop,
        )?;
        if bridge {
            if tx.send(Ok(bridge_response_head(&resp))).is_err()
                || self.method == reqwest::Method::HEAD
            {
                return Ok(());
            }
        } else if !resp.status().is_success() {
            return Err(std::io::Error::other(format!(
                "http status {}",
                resp.status().as_u16()
            )));
        }
        let mut buf = [0_u8; 64 * 1024];
        while !stop.load(Ordering::Acquire) {
            let n = resp.read(&mut buf)?;
            if n == 0 || tx.send(Ok(buf[..n].to_vec())).is_err() {
                break;
            }
        }
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_bridge_connection(
    mut stream: TcpStream,
    token_path: &str,
    target_url: &str,
    user_agent: &str,
    allowed_origin: Option<&str>,
    allow_loopback_for_tests: bool,
    clients: &AudioClients,
    stop_flag: &Arc<AtomicBool>,
    http_error: &Mutex<Option<String>>,
) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(15)));

    let Ok(read_stream) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(read_stream);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
        return;
    }
    let mut parts = request_line.split_whitespace();
    let method_str = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("");

    let mut range_hdr: Option<String> = None;
    let mut total_header_bytes = request_line.len();
    for _ in 0..64 {
        let mut line = String::new();
        let n = reader.read_line(&mut line).unwrap_or(0);
        total_header_bytes += n;
        if n == 0 || line == "\r\n" || line == "\n" || total_header_bytes > 16 * 1024 {
            break;
        }
        if let Some((k, v)) = line.split_once(':')
            && k.trim().eq_ignore_ascii_case("range")
        {
            let trimmed = v.trim();
            if header_clean(trimmed) {
                range_hdr = Some(trimmed.to_owned());
            }
        }
    }

    let method = match method_str {
        "GET" => reqwest::Method::GET,
        "HEAD" => reqwest::Method::HEAD,
        _ => {
            let _ = stream.write_all(
                b"HTTP/1.1 405 Method Not Allowed\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
            return;
        }
    };
    if target != token_path {
        let _ = stream
            .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        return;
    }

    let request = FfmpegHttpRequest {
        clients: clients.clone(),
        allowed_origin: allowed_origin.map(str::to_owned),
        allow_loopback_for_tests,
        method,
        url: target_url.to_owned(),
        user_agent: user_agent.to_owned(),
        range: range_hdr,
    };
    if let Err(e) = request.forward(&mut stream, true, stop_flag)
        && !stop_flag.load(Ordering::Acquire)
    {
        *http_error.lock().unwrap_or_else(|p| p.into_inner()) =
            Some(format!("http bridge error: {e}"));
    }
}

fn start_guarded_http_bridge(
    target_url: String,
    user_agent: String,
    allowed_origin: Option<String>,
    allow_loopback_for_tests: bool,
    stop_flag: Arc<AtomicBool>,
    http_error: Arc<Mutex<Option<String>>>,
) -> Result<String, AudioError> {
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .map_err(|e| AudioError::Ffmpeg(format!("http bridge bind: {e}")))?;
    listener
        .set_nonblocking(true)
        .map_err(|e| AudioError::Ffmpeg(format!("http bridge mode: {e}")))?;
    let port = listener
        .local_addr()
        .map_err(|e| AudioError::Ffmpeg(format!("http bridge addr: {e}")))?
        .port();
    let token_path = generate_bridge_token_path();
    let bridge_url = format!("http://127.0.0.1:{port}{token_path}");
    let clients = Arc::new(build_audio_http_clients(FFMPEG_HTTP_IDLE_TIMEOUT));

    std::thread::Builder::new()
        .name("ffmpeg-http-bridge".into())
        .spawn(move || {
            while !stop_flag.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let token_path = token_path.clone();
                        let target_url = target_url.clone();
                        let user_agent = user_agent.clone();
                        let allowed_origin = allowed_origin.clone();
                        let clients = Arc::clone(&clients);
                        let stop_flag = Arc::clone(&stop_flag);
                        let http_error = Arc::clone(&http_error);
                        let _ = std::thread::Builder::new()
                            .name("ffmpeg-bridge-conn".into())
                            .spawn(move || {
                                handle_bridge_connection(
                                    stream,
                                    &token_path,
                                    &target_url,
                                    &user_agent,
                                    allowed_origin.as_deref(),
                                    allow_loopback_for_tests,
                                    &clients,
                                    &stop_flag,
                                    &http_error,
                                );
                            });
                    }
                    Err(e) if e.kind() == ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        })
        .map_err(|e| AudioError::Ffmpeg(format!("http bridge thread: {e}")))?;

    Ok(bridge_url)
}

#[cfg(windows)]
fn hide_ffmpeg_window(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(0x0800_0000);
}

#[cfg(not(windows))]
fn hide_ffmpeg_window(_cmd: &mut Command) {}

/// A freshly spawned ffmpeg process with its PCM stdout and stderr capture.
struct SpawnedFfmpeg {
    child: Child,
    http_error: Arc<Mutex<Option<String>>>,
    stdout: BufReader<ChildStdout>,
    stderr_tail: Arc<Mutex<String>>,
    stderr_reader: JoinHandle<()>,
    pump_stop: Arc<std::sync::atomic::AtomicBool>,
}

/// Spawn ffmpeg for `input` (a path or URL) producing `f32le` stereo at
/// `target_rate` on stdout. For remote URLs, Rust routes every upstream fetch
/// through a guarded loopback HTTP Range bridge (so FFmpeg supports Range seeks
/// on tail-indexed containers while never performing unguarded DNS/HTTP/redirect
/// resolution) or via `pipe:0` when the local FFmpeg build lacks `http`.
fn spawn_ffmpeg(
    exe: &Path,
    input: &str,
    target_rate: u32,
    ss_ms: Option<u64>,
    input_kind: &FfmpegInput,
) -> Result<SpawnedFfmpeg, AudioError> {
    let stderr_tail: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
    let pump_stop = Arc::new(AtomicBool::new(false));
    let http_error = Arc::new(Mutex::new(None));
    let seek = ss_ms.map(|ms| format!("{:.3}", ms as f64 / 1000.0));

    let piped_url = matches!(input_kind, FfmpegInput::HttpPipe { .. });
    let bridge_url = if let FfmpegInput::HttpLoopbackBridge {
        user_agent,
        allowed_origin,
        allow_loopback_for_tests,
    } = input_kind
    {
        Some(start_guarded_http_bridge(
            input.to_string(),
            user_agent.clone(),
            allowed_origin.clone(),
            *allow_loopback_for_tests,
            Arc::clone(&pump_stop),
            Arc::clone(&http_error),
        )?)
    } else {
        None
    };

    let mut cmd = Command::new(exe);
    strip_proxy_env(&mut cmd);
    cmd.arg("-hide_banner")
        .arg("-loglevel")
        .arg("error")
        .arg("-nostdin");
    if bridge_url.is_some() {
        cmd.arg("-protocol_whitelist").arg("http,tcp");
    } else if piped_url {
        cmd.arg("-protocol_whitelist").arg("pipe");
    }
    if !piped_url && let Some(seconds) = &seek {
        cmd.arg("-ss").arg(seconds);
    }
    cmd.arg("-i").arg(match (&bridge_url, piped_url) {
        (Some(url), _) => url.as_str(),
        (None, true) => "pipe:0",
        (None, false) => input,
    });
    if piped_url && let Some(seconds) = &seek {
        cmd.arg("-ss").arg(seconds);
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
        .stdin(if piped_url {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let idle_timeout = FFMPEG_HTTP_IDLE_TIMEOUT;
    #[cfg(test)]
    let idle_timeout = if std::env::current_exe().as_deref().ok() == Some(exe) {
        cmd = Command::new(exe);
        cmd.args(["--exact", "decoder::tests::mock_pcm_child", "--nocapture"])
            .env("RYTM_MOCK_PCM_CHILD", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Duration::from_millis(700)
    } else {
        idle_timeout
    };
    hide_ffmpeg_window(&mut cmd);

    let mut child = cmd.spawn().map_err(|e| {
        pump_stop.store(true, Ordering::Release);
        AudioError::Ffmpeg(format!("spawn ffmpeg: {e}"))
    })?;
    let stdout = child.stdout.take().expect("ffmpeg stdout is piped");
    let stderr = child.stderr.take().expect("ffmpeg stderr is piped");
    let stdin = child.stdin.take();

    // Drain stderr on a side thread so the pipe never blocks the decoder,
    // keeping a small tail for error messages.
    let tail_handle = Arc::clone(&stderr_tail);
    let stderr_reader = match std::thread::Builder::new()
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
        }) {
        Ok(reader) => reader,
        Err(e) => {
            pump_stop.store(true, Ordering::Release);
            let _ = child.kill();
            let _ = child.wait();
            return Err(AudioError::Ffmpeg(format!("stderr thread: {e}")));
        }
    };

    if let FfmpegInput::HttpPipe {
        user_agent,
        allowed_origin,
        allow_loopback_for_tests,
    } = input_kind
    {
        if let Some(mut stdin_pipe) = stdin {
            let url_copy = input.to_string();
            let user_agent = user_agent.clone();
            let allowed_origin = allowed_origin.clone();
            let allow_loopback_for_tests = *allow_loopback_for_tests;
            let stop_flag = Arc::clone(&pump_stop);
            let http_error = Arc::clone(&http_error);
            if let Err(e) = std::thread::Builder::new()
                .name("ffmpeg-http-pump".into())
                .spawn(move || {
                    let request = FfmpegHttpRequest {
                        clients: build_audio_http_clients(idle_timeout),
                        allowed_origin,
                        allow_loopback_for_tests,
                        method: reqwest::Method::GET,
                        url: url_copy,
                        user_agent,
                        range: None,
                    };
                    if let Err(e) = request.forward(&mut stdin_pipe, false, &stop_flag)
                        && !stop_flag.load(Ordering::Acquire)
                    {
                        *http_error.lock().unwrap_or_else(|p| p.into_inner()) =
                            Some(format!("http pump error: {e}"));
                    }
                })
            {
                pump_stop.store(true, Ordering::Release);
                let _ = child.kill();
                let _ = child.wait();
                return Err(AudioError::Ffmpeg(format!("http pump thread: {e}")));
            }
        }
    }

    Ok(SpawnedFfmpeg {
        child,
        http_error,
        stdout: BufReader::with_capacity(FFMPEG_BLOCK_FRAMES * 2 * 4, stdout),
        stderr_tail,
        stderr_reader,
        pump_stop,
    })
}

impl FfmpegPcmSource {
    fn find_ffmpeg_with_http() -> Option<(PathBuf, bool)> {
        let candidates = ffmpeg_candidates();
        if let Some(http_capable) = candidates.iter().find(|path| ffmpeg_supports_http(path)) {
            return Some((http_capable.clone(), true));
        }
        candidates.into_iter().next().map(|path| (path, false))
    }

    /// Locate `ffmpeg` on `PATH` or in platform-specific install locations,
    /// preferring a build that supports the `http` input protocol.
    #[cfg(test)]
    pub fn find_ffmpeg() -> Option<PathBuf> {
        Self::find_ffmpeg_with_http().map(|(path, _)| path)
    }

    /// Spawn ffmpeg for a local file or guarded piped HTTP URL.
    fn open(
        input: &str,
        target_rate: u32,
        ss_ms: Option<u64>,
        user_agent: Option<&str>,
    ) -> Result<Self, AudioError> {
        Self::open_with_origin(input, target_rate, ss_ms, user_agent, None)
    }

    /// Spawn ffmpeg for a local file or guarded piped HTTP URL with an explicit allowed origin.
    fn open_with_origin(
        input: &str,
        target_rate: u32,
        ss_ms: Option<u64>,
        user_agent: Option<&str>,
        allowed_origin: Option<String>,
    ) -> Result<Self, AudioError> {
        Self::open_with_policy(
            input,
            target_rate,
            ss_ms,
            user_agent,
            allowed_origin,
            cfg!(test),
        )
    }

    fn open_with_policy(
        input: &str,
        target_rate: u32,
        ss_ms: Option<u64>,
        user_agent: Option<&str>,
        allowed_origin: Option<String>,
        allow_loopback_for_tests: bool,
    ) -> Result<Self, AudioError> {
        let (exe, supports_http) =
            Self::find_ffmpeg_with_http().ok_or(AudioError::FfmpegUnavailable)?;
        let input_kind = match user_agent {
            Some(user_agent) => {
                let parsed = reqwest::Url::parse(input.trim()).map_err(|e| {
                    AudioError::InvalidInput(format!("invalid ffmpeg audio URL: {e}"))
                })?;
                validate_audio_url(&parsed, allowed_origin.as_deref(), allow_loopback_for_tests)
                    .map_err(|e| AudioError::InvalidInput(e.to_string()))?;
                if supports_http {
                    FfmpegInput::HttpLoopbackBridge {
                        user_agent: user_agent.to_owned(),
                        allowed_origin,
                        allow_loopback_for_tests,
                    }
                } else {
                    FfmpegInput::HttpPipe {
                        user_agent: user_agent.to_owned(),
                        allowed_origin,
                        allow_loopback_for_tests,
                    }
                }
            }
            None => FfmpegInput::File,
        };
        Self::start(exe, input, target_rate, ss_ms, input_kind)
    }

    fn start(
        exe: PathBuf,
        input: &str,
        target_rate: u32,
        ss_ms: Option<u64>,
        input_kind: FfmpegInput,
    ) -> Result<Self, AudioError> {
        let spawned = spawn_ffmpeg(&exe, input, target_rate, ss_ms, &input_kind)?;
        Ok(FfmpegPcmSource {
            exe,
            child: Some(Arc::new(Mutex::new(spawned.child))),
            tap: None,
            http_error: spawned.http_error,
            stdout: Some(spawned.stdout),
            pump_stop: spawned.pump_stop,
            byte_scratch: vec![0; FFMPEG_BLOCK_FRAMES * 2 * 4],
            sample_scratch: Vec::with_capacity(FFMPEG_BLOCK_FRAMES * 2),
            target_rate,
            input_desc: input.to_string(),
            input_kind,
            stderr_tail: spawned.stderr_tail,
            stderr_reader: Some(spawned.stderr_reader),
            start_ms: ss_ms.unwrap_or(0),
            total_bytes_read: 0,
            eof: false,
        })
    }

    /// Replace the current child with a fresh spawn (used for seeking).
    fn respawn(&mut self, ss_ms: Option<u64>) -> Result<(), AudioError> {
        self.kill();
        let spawned = spawn_ffmpeg(
            &self.exe,
            &self.input_desc,
            self.target_rate,
            ss_ms,
            &self.input_kind,
        )?;
        self.child = Some(Arc::new(Mutex::new(spawned.child)));
        self.http_error = spawned.http_error;
        self.stdout = Some(spawned.stdout);
        self.pump_stop = spawned.pump_stop;
        self.stderr_tail = spawned.stderr_tail;
        self.stderr_reader = Some(spawned.stderr_reader);
        self.start_ms = ss_ms.unwrap_or(0);
        self.total_bytes_read = 0;
        self.eof = false;
        self.watch_tap()
    }

    fn watch_tap(&mut self) -> Result<(), AudioError> {
        let (Some(tap), Some(child)) = (self.tap.clone(), self.child.as_ref()) else {
            return Ok(());
        };
        let child = Arc::downgrade(child);
        let stop = Arc::clone(&self.pump_stop);
        std::thread::Builder::new()
            .name("ffmpeg-cancel".into())
            .spawn(move || {
                while child.strong_count() > 0 {
                    if tap
                        .upgrade()
                        .is_none_or(|tap| tap.is_cancelled() || tap.seek_req.lock().is_some())
                    {
                        stop.store(true, Ordering::Release);
                        if let Some(child) = child.upgrade() {
                            let _ = child.lock().unwrap_or_else(|p| p.into_inner()).kill();
                        }
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
            })
            .map_err(|e| AudioError::Ffmpeg(format!("cancel thread: {e}")))?;
        Ok(())
    }

    fn last_stderr_line(&self) -> Option<String> {
        let tail = self.stderr_tail.lock().unwrap_or_else(|p| p.into_inner());
        let line = tail.lines().rev().find(|l| !l.trim().is_empty())?;
        Some(line.trim().to_string())
    }

    fn stderr_message(&self) -> String {
        self.last_stderr_line()
            .unwrap_or_else(|| "ffmpeg exited abnormally".into())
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
        let cancelled = self.pump_stop.swap(true, Ordering::AcqRel);
        let ok_exit = loop {
            let Some(child) = &self.child else {
                break false;
            };
            let status = child.lock().unwrap_or_else(|p| p.into_inner()).try_wait();
            match status {
                Ok(Some(status)) => {
                    self.child = None;
                    break status.success();
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(5)),
                Err(_) => break false,
            }
        };
        // Its last words may arrive after it has gone.
        if let Some(reader) = self.stderr_reader.take() {
            let _ = reader.join();
        }
        if cancelled {
            return Ok(true);
        }
        let http_error = self
            .http_error
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take();
        if let Some(message) = http_error {
            return Err(AudioError::Ffmpeg(message));
        }
        // It starts at any position, and where no audio is left it has nothing to complain about.
        let started_behind_the_audio = self.start_ms > 0 && self.last_stderr_line().is_none();
        if ok_exit && (self.total_bytes_read > 0 || started_behind_the_audio) {
            Ok(true)
        } else {
            Err(AudioError::Ffmpeg(self.stderr_message()))
        }
    }

    fn kill(&mut self) {
        self.pump_stop
            .store(true, std::sync::atomic::Ordering::Release);
        if let Some(child) = self.child.as_mut() {
            let mut child = child.lock().unwrap_or_else(|p| p.into_inner());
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
    decode_scratch: Vec<f32>,
    source_codec: String,
    source_rate: u32,
    source_channels: u16,
    bit_note: String,
    target_rate: u32,
    codec_info: String,
    duration_ms: u64,
    track_peak: Option<f32>,
    track_lkfs: Option<f32>,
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
        format!("{codec_name} {rate}Hz 2ch -> {target_rate}Hz (Rubato Sinc64)")
    }
}

impl DecodedSource {
    pub(crate) fn for_tap(
        mut self,
        tap: &Arc<crate::gapless::SourceTap>,
    ) -> Result<Self, AudioError> {
        if let SourceKind::Ffmpeg(ff) = &mut self.kind {
            ff.tap = Some(Arc::downgrade(tap));
            ff.watch_tap()?;
        }
        Ok(self)
    }

    /// Open a local file. Symphonia (with pure-Rust SIMD `rusty-opus` for Opus)
    /// is tried first; when unsupported, the ffmpeg fallback takes over.
    /// Missing files are reported as errors directly.
    pub fn open_file(path: &Path, target_rate: u32) -> Result<Self, AudioError> {
        match SymphoniaSource::try_open(path, target_rate) {
            Ok(s) => {
                let rate = s.source_rate;
                let source_codec = s.codec_name.clone();
                let source_channels = s.source_channels;
                let bit_note = s.bit_note.clone();
                let codec = format_decoded_codec(&s.codec_name, rate, target_rate);
                let duration = s.duration_ms;
                let (track_peak, track_lkfs) = (s.track_peak, s.track_lkfs);
                let mut dec = Self::wrap(
                    SourceKind::Symphonia(s),
                    source_codec,
                    rate,
                    source_channels,
                    bit_note,
                    target_rate,
                    codec,
                    duration,
                );
                dec.track_peak = track_peak;
                dec.track_lkfs = track_lkfs;
                Ok(dec)
            }
            Err(err @ AudioError::Io(_)) => Err(err),
            Err(err) => {
                tracing::debug!(path = %path.display(), error = %err, "symphonia failed; falling back to ffmpeg");
                let ff = FfmpegPcmSource::open(&path.to_string_lossy(), target_rate, None, None)?;
                let codec = format!("ffmpeg f32le {target_rate}Hz 2ch");
                Ok(Self::wrap(
                    SourceKind::Ffmpeg(ff),
                    "ffmpeg".to_string(),
                    target_rate,
                    2,
                    "32-bit float PCM (ffmpeg)".to_string(),
                    target_rate,
                    codec,
                    0,
                ))
            }
        }
    }

    /// Open in-memory audio bytes.
    pub fn open_bytes(bytes: Vec<u8>, target_rate: u32) -> Result<Self, AudioError> {
        match SymphoniaSource::try_open_bytes(bytes, target_rate) {
            Ok(s) => {
                let rate = s.source_rate;
                let source_codec = s.codec_name.clone();
                let source_channels = s.source_channels;
                let bit_note = s.bit_note.clone();
                let codec = format_decoded_codec(&s.codec_name, rate, target_rate);
                let duration = s.duration_ms;
                let (track_peak, track_lkfs) = (s.track_peak, s.track_lkfs);
                let mut dec = Self::wrap(
                    SourceKind::Symphonia(s),
                    source_codec,
                    rate,
                    source_channels,
                    bit_note,
                    target_rate,
                    codec,
                    duration,
                );
                dec.track_peak = track_peak;
                dec.track_lkfs = track_lkfs;
                Ok(dec)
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
        Self::open_url_with_refresh(url, target_rate, None)
    }

    /// Open a URL with an optional refresh callback invoked seamlessly on
    /// mid-stream HTTP 403/410 responses without interrupting playback.
    pub fn open_url_with_refresh(
        url: &str,
        target_rate: u32,
        refresh_cb: Option<UrlRefreshFn>,
    ) -> Result<Self, AudioError> {
        let refresh = refresh_cb.map(|cb| -> UrlRefreshWithHeadersFn {
            Arc::new(move || {
                cb().map(|url| RefreshedUrl {
                    url,
                    user_agent: None,
                })
            })
        });
        Self::open_url_with_headers(url.to_owned(), None, refresh, target_rate)
    }

    /// Open a URL with an optional User-Agent and expiration refresh callback.
    pub fn open_url_with_headers(
        url: String,
        user_agent: Option<String>,
        refresh: Option<UrlRefreshWithHeadersFn>,
        output_rate: u32,
    ) -> Result<Self, AudioError> {
        Self::open_url_with_headers_and_origin(url, user_agent, refresh, None, output_rate)
    }

    /// Open a URL with an optional User-Agent, expiration refresh callback, and allowed custom origin.
    pub fn open_url_with_headers_and_origin(
        url: String,
        user_agent: Option<String>,
        refresh: Option<UrlRefreshWithHeadersFn>,
        allowed_origin: Option<String>,
        output_rate: u32,
    ) -> Result<Self, AudioError> {
        let target_rate = output_rate;
        if let Some(path) = local_path_from_url(&url) {
            return Self::open_file(&path, target_rate);
        }
        let trimmed = url.trim();
        let parsed = reqwest::Url::parse(trimmed)
            .map_err(|e| AudioError::InvalidInput(format!("invalid audio URL `{trimmed}`: {e}")))?;
        validate_audio_url(&parsed, allowed_origin.as_deref(), cfg!(test))
            .map_err(|e| AudioError::InvalidInput(e.to_string()))?;
        let http_src = HttpRangeMediaSource::open_with_refresh(
            RefreshedUrl {
                url: trimmed.to_owned(),
                user_agent,
            },
            refresh,
            allowed_origin.clone(),
        )?;
        let ext_hint = http_src.extension_hint();
        let shared = Arc::clone(&http_src.shared);
        match SymphoniaSource::open_mss(Box::new(http_src), ext_hint, target_rate) {
            Ok(s) => {
                let rate = s.source_rate;
                let source_codec = s.codec_name.clone();
                let source_channels = s.source_channels;
                let bit_note = s.bit_note.clone();
                let codec = format_decoded_codec(&s.codec_name, rate, target_rate);
                let duration = s.duration_ms;
                let (track_peak, track_lkfs) = (s.track_peak, s.track_lkfs);
                let mut dec = Self::wrap(
                    SourceKind::Symphonia(s),
                    source_codec,
                    rate,
                    source_channels,
                    bit_note,
                    target_rate,
                    codec,
                    duration,
                );
                dec.track_peak = track_peak;
                dec.track_lkfs = track_lkfs;
                Ok(dec)
            }
            Err(AudioError::Unsupported(reason) | AudioError::Decode(reason)) => {
                tracing::debug!(error = %reason, "symphonia failed on stream; falling back to ffmpeg");
                let source = shared.url_state.lock().source.clone();
                let ff_parsed = reqwest::Url::parse(&source.url).map_err(|e| {
                    AudioError::InvalidInput(format!("invalid fallback audio URL: {e}"))
                })?;
                validate_audio_url(&ff_parsed, allowed_origin.as_deref(), cfg!(test))
                    .map_err(|e| AudioError::InvalidInput(e.to_string()))?;
                let ff = FfmpegPcmSource::open_with_origin(
                    &source.url,
                    target_rate,
                    None,
                    Some(source.effective_user_agent()),
                    allowed_origin,
                )?;
                let codec = format!("ffmpeg stream f32le {target_rate}Hz 2ch");
                Ok(Self::wrap(
                    SourceKind::Ffmpeg(ff),
                    "ffmpeg".to_string(),
                    target_rate,
                    2,
                    "32-bit float PCM (ffmpeg)".to_string(),
                    target_rate,
                    codec,
                    0,
                ))
            }
            Err(err) => Err(err),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn wrap(
        kind: SourceKind,
        source_codec: String,
        source_rate: u32,
        source_channels: u16,
        bit_note: String,
        target_rate: u32,
        codec_info: String,
        duration_ms: u64,
    ) -> Self {
        DecodedSource {
            kind,
            resampler: HiFiResampler::new(source_rate, target_rate),
            decode_scratch: Vec::with_capacity(8_192.max(FFMPEG_BLOCK_FRAMES * 2)),
            source_codec,
            source_rate,
            source_channels,
            bit_note,
            target_rate,
            codec_info,
            duration_ms,
            track_peak: None,
            track_lkfs: None,
            eof: false,
            error: None,
        }
    }

    /// Optional ReplayGain linear peak amplitude (`> 0.0`) read from container metadata.
    pub fn track_peak(&self) -> Option<f32> {
        self.track_peak
    }

    /// Optional ReplayGain-derived loudness in LKFS when present in container metadata.
    pub fn track_lkfs(&self) -> Option<f32> {
        self.track_lkfs
    }

    /// Structured decoder description for SignalPath inspection.
    pub fn describe(&self) -> DecoderDescription {
        DecoderDescription {
            codec: self.source_codec.clone(),
            source_rate: self.source_rate,
            target_rate: self.target_rate,
            source_channels: self.source_channels,
            bit_note: self.bit_note.clone(),
            buffered_frames: self.buffered_frames(),
            resampler_mode: self.resampler.kind(),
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

    /// Seek to `ms` into the stream. Symphonia discards decoded frames before
    /// the requested position when the container lands early. FFmpeg respawns
    /// the child with `-ss`. Where no audio is left, this fails with
    /// [`AudioError::PastEnd`], or the next read finds the end at once. Seeking
    /// back from there works.
    pub fn seek_ms(&mut self, ms: u64) -> Result<(), AudioError> {
        self.resampler.reset();
        self.decode_scratch.clear();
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
        self.decode_scratch.clear();
        match &mut self.kind {
            SourceKind::Symphonia(s) => {
                let eof = s.decode_next(&mut self.decode_scratch)?;
                let skip = s.seek_skip_frames.min(self.decode_scratch.len() / 2);
                s.seek_skip_frames -= skip;
                self.resampler.push(&self.decode_scratch[skip * 2..]);
                Ok(eof)
            }
            SourceKind::Ffmpeg(f) => {
                let eof = f.decode_next(&mut self.decode_scratch)?;
                if !self.decode_scratch.is_empty() {
                    self.resampler.push(&self.decode_scratch);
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

fn percent_decode_path(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            ) {
                out.push(((h << 4) | l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn strip_file_scheme(raw: &str) -> Option<&str> {
    let prefix = raw.get(..7)?;
    if prefix.eq_ignore_ascii_case("file://") {
        Some(&raw[7..])
    } else {
        None
    }
}

fn local_path_from_url_for_os(url: &str, is_windows: bool) -> Option<PathBuf> {
    let trimmed = url.trim();
    if let Some(after_scheme) = strip_file_scheme(trimmed) {
        let after_host = if after_scheme
            .get(..10)
            .is_some_and(|p| p.eq_ignore_ascii_case("localhost/"))
        {
            &after_scheme[9..]
        } else {
            after_scheme
        };
        let decoded = percent_decode_path(after_host);
        if decoded.is_empty() {
            return None;
        }
        if is_windows {
            let b = decoded.as_bytes();
            if b.len() > 2 && b[0] == b'/' && b[1].is_ascii_alphabetic() && b[2] == b':' {
                return Some(PathBuf::from(&decoded[1..]));
            }
            if !decoded.starts_with('/') {
                return Some(PathBuf::from(format!("//{decoded}")));
            }
        } else if !decoded.starts_with('/') {
            return None;
        }
        return Some(PathBuf::from(decoded));
    }
    if !trimmed.is_empty() && !trimmed.contains("://") {
        let p = PathBuf::from(trimmed);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

/// Map a URL (or bare local path) to a local file path when applicable.
fn local_path_from_url(url: &str) -> Option<PathBuf> {
    local_path_from_url_for_os(url, cfg!(windows))
}

/// A reader that knows the length refuses a position behind it. Any other one looks for the
/// position until the data is over.
fn map_symphonia_seek(error: SymphoniaError) -> AudioError {
    match error {
        SymphoniaError::SeekError(SeekErrorKind::OutOfRange) => AudioError::PastEnd,
        SymphoniaError::IoError(e) if e.kind() == ErrorKind::UnexpectedEof => AudioError::PastEnd,
        other => map_symphonia("seek")(other),
    }
}

fn map_symphonia(stage: &'static str) -> impl Fn(SymphoniaError) -> AudioError + 'static {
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
mod seek_tests;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Write;

    const SR: u32 = 48_000;

    #[test]
    fn mock_pcm_child() {
        if std::env::var_os("RYTM_MOCK_PCM_CHILD").is_none() {
            return;
        }
        let mut input = std::io::stdin().lock();
        let mut mode = [0];
        input.read_exact(&mut mode).unwrap();
        std::io::stdout().write_all(&[0; 65536]).unwrap();
        std::io::stdout().flush().unwrap();
        if mode[0] == b'h' {
            std::thread::sleep(Duration::from_secs(8));
        } else {
            std::io::copy(&mut input, &mut std::io::sink()).unwrap();
        }
    }

    pub(crate) fn mock_pcm_source(url: &str, rate: u32) -> Result<DecodedSource, AudioError> {
        let ff = FfmpegPcmSource::start(
            std::env::current_exe().unwrap(),
            url,
            rate,
            None,
            FfmpegInput::HttpPipe {
                user_agent: HTTP_AUDIO_UA.into(),
                allowed_origin: Some(url.into()),
                allow_loopback_for_tests: true,
            },
        )?;
        Ok(DecodedSource::wrap(
            SourceKind::Ffmpeg(ff),
            "pcm".into(),
            rate,
            2,
            "f32".into(),
            rate,
            "mock pcm".into(),
            0,
        ))
    }

    /// Write a 16-bit PCM WAV file with a sine at `freq`, stereo, `secs` long.
    fn write_sine_wav(
        path: &Path,
        freq: f32,
        rate: u32,
        secs: f32,
        amp: f32,
    ) -> std::io::Result<()> {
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

    fn ffmpeg_fixture(timeout: Duration) -> (TcpListener, FfmpegHttpRequest) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let request = FfmpegHttpRequest {
            clients: build_audio_http_clients(timeout),
            url: format!("{origin}/bytes"),
            allowed_origin: Some(origin),
            allow_loopback_for_tests: false,
            method: reqwest::Method::GET,
            user_agent: HTTP_AUDIO_UA.into(),
            range: Some("bytes=0-3".into()),
        };
        (listener, request)
    }

    fn accept_ffmpeg_request(listener: TcpListener) -> TcpStream {
        listener.set_nonblocking(true).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut socket = loop {
            match listener.accept() {
                Ok((socket, _)) => break socket,
                Err(e) if e.kind() == ErrorKind::WouldBlock && Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(e) => panic!("expected loopback request: {e}"),
            }
        };
        socket.set_nonblocking(false).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            socket.read_exact(&mut byte).unwrap();
            request.push(byte[0]);
        }
        assert!(
            String::from_utf8(request)
                .unwrap()
                .to_ascii_lowercase()
                .contains("range: bytes=0-3")
        );
        socket
    }

    const PARTIAL: &[u8] =
        b"HTTP/1.1 206 Partial Content\r\nContent-Length: 4\r\nContent-Range: bytes 0-3/4\r\n\r\na";

    #[test]
    fn ffmpeg_http_stop_releases_output_during_headers_and_body() {
        for bridge in [false, true] {
            for body in [false, true] {
                let (listener, request) = ffmpeg_fixture(FFMPEG_HTTP_IDLE_TIMEOUT);
                let stop = Arc::new(AtomicBool::new(false));
                let worker_stop = Arc::clone(&stop);
                let downstream = TcpListener::bind("127.0.0.1:0").unwrap();
                let mut output = TcpStream::connect(downstream.local_addr().unwrap()).unwrap();
                let (mut reader, _) = downstream.accept().unwrap();
                reader
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let worker =
                    std::thread::spawn(move || request.forward(&mut output, bridge, &worker_stop));
                let mut server = accept_ffmpeg_request(listener);
                if body {
                    server.write_all(PARTIAL).unwrap();
                    let mut reader = BufReader::new(&mut reader);
                    if bridge {
                        let headers: Vec<_> = reader
                            .by_ref()
                            .lines()
                            .map(Result::unwrap)
                            .take_while(|line| !line.is_empty())
                            .collect();
                        assert!(headers[0].starts_with("HTTP/1.1 206"));
                        assert!(
                            headers
                                .iter()
                                .any(|line| line == "content-range: bytes 0-3/4")
                        );
                    }
                    let mut first = [0];
                    reader.read_exact(&mut first).unwrap();
                    assert_eq!(first, *b"a");
                }
                stop.store(true, Ordering::Release);
                assert_eq!(reader.read(&mut [0]).unwrap(), 0);
                worker.join().unwrap().unwrap();
                drop(server);
            }
        }
    }

    #[test]
    fn ffmpeg_http_times_out_stalled_headers_and_body() {
        for body in [false, true] {
            let (listener, request) = ffmpeg_fixture(Duration::from_millis(400));
            let (tx, rx) = mpsc::channel();
            let worker = std::thread::spawn(move || {
                let mut output = Vec::new();
                let result = request.forward(&mut output, true, &Arc::new(AtomicBool::new(false)));
                tx.send((result, output)).unwrap();
            });
            let mut server = accept_ffmpeg_request(listener);
            if body {
                server.write_all(PARTIAL).unwrap();
            }
            let (result, output) = rx.recv_timeout(Duration::from_secs(3)).unwrap();
            assert!(result.is_err());
            if body {
                assert!(output.ends_with(b"\r\n\r\na"));
            } else {
                assert!(output.starts_with(b"HTTP/1.1 502"));
            }
            worker.join().unwrap();
        }
    }

    #[test]
    fn ffmpeg_http_progress_resets_idle_deadline() {
        let (listener, request) = ffmpeg_fixture(Duration::from_millis(600));
        let server = std::thread::spawn(move || {
            let mut socket = accept_ffmpeg_request(listener);
            socket.write_all(PARTIAL).unwrap();
            for byte in b"bcd" {
                std::thread::sleep(Duration::from_millis(250));
                socket.write_all(&[*byte]).unwrap();
            }
        });
        let mut output = Vec::new();
        request
            .forward(&mut output, false, &Arc::new(AtomicBool::new(false)))
            .unwrap();
        server.join().unwrap();
        assert_eq!(output, b"abcd");
    }

    #[test]
    fn decodes_wav_to_interleaved_stereo_at_target_rate() {
        let path = temp_wav("sine440_48k.wav");
        write_sine_wav(&path, 440.0, 48_000, 0.5, 0.5).expect("write wav");
        let mut src = DecodedSource::open_file(&path, SR).expect("open wav");
        assert_eq!(src.sample_rate(), SR);
        assert_eq!(src.channels(), 2);
        assert_eq!(src.duration_ms(), 500);
        assert!(
            src.codec_info().contains("pcm"),
            "codec info: {}",
            src.codec_info()
        );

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
        assert!(
            last_error.is_none(),
            "unexpected decode error {last_error:?}"
        );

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
        assert!(
            (rms - 0.6_f32 / 2_f32.sqrt()).abs() < 0.06,
            "decoded RMS {rms}"
        );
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
        assert!(
            diff > 1.0,
            "seek produced the same audio window: diff={diff}"
        );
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
        let ff =
            FfmpegPcmSource::open(&path.to_string_lossy(), SR, None, None).expect("spawn ffmpeg");
        let mut src = DecodedSource::wrap(
            SourceKind::Ffmpeg(ff),
            "ffmpeg".into(),
            SR,
            2,
            "32-bit float PCM (ffmpeg)".into(),
            SR,
            "ffmpeg test".into(),
            0,
        );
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
        let mut enc = rusty_opus::OpusEncoder::new(48_000, 2, rusty_opus::Application::Audio)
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
                let s =
                    (std::f32::consts::TAU * 440.0 * (sample_idx as f32) / 48_000.0).sin() * 0.5;
                pcm_in[f * 2] = s;
                pcm_in[f * 2 + 1] = s;
                sample_idx += 1;
            }
            let enc_len = enc
                .encode(&pcm_in, frame_size, &mut packet)
                .expect("opus encode");
            let mut pcm_out = vec![0.0_f32; 5_760 * 2];
            let dec_frames = dec
                .decode(&packet[..enc_len], 5_760, &mut pcm_out)
                .expect("opus decode");
            assert_eq!(dec_frames, frame_size);
            if block >= 10 {
                decoded_tail.extend_from_slice(&pcm_out[..dec_frames * 2]);
            }
        }
        let rms =
            (decoded_tail.iter().map(|s| s * s).sum::<f32>() / decoded_tail.len() as f32).sqrt();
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
        let missing = std::env::temp_dir().join("rytm-audio-definitely-missing-file.wav");
        let err = DecodedSource::open_file(&missing, SR)
            .err()
            .expect("missing file must fail");
        assert!(matches!(err, AudioError::Io(_)), "got {err:?}");
    }

    #[test]
    fn open_url_streams_and_seeks_http_range_with_custom_user_agent() {
        use std::io::BufRead;
        use std::net::TcpListener;
        use std::sync::atomic::AtomicBool;

        const CUSTOM_UA: &str = "rytm-stream-test/1.0";

        let path = temp_wav("http_range_48k.wav");
        write_sine_wav(&path, 440.0, 48_000, 1.5, 0.5).expect("write wav");
        let wav_bytes = std::fs::read(&path).expect("read wav");
        let _ = std::fs::remove_file(&path);

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind http test server");
        let port = listener.local_addr().unwrap().port();
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop_srv = Arc::clone(&stop);
        let range_agent_seen = Arc::new(AtomicBool::new(false));
        let ffmpeg_agent_seen = Arc::new(AtomicBool::new(false));
        let range_agent_server = Arc::clone(&range_agent_seen);
        let ffmpeg_agent_server = Arc::clone(&ffmpeg_agent_seen);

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
                                if k.trim().eq_ignore_ascii_case("user-agent")
                                    && v.trim() == CUSTOM_UA
                                {
                                    if req_line.contains("/audio.wav") {
                                        range_agent_server.store(true, Ordering::Relaxed);
                                    } else if req_line.contains("/ffmpeg.wav") {
                                        ffmpeg_agent_server.store(true, Ordering::Relaxed);
                                    }
                                }
                            }
                        }
                        if req_line.contains("/missing") {
                            let resp = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                            let _ = stream.write_all(resp.as_bytes());
                            continue;
                        }
                        let total = wav_bytes.len();
                        if let Some(rh) =
                            range_hdr.and_then(|r| r.strip_prefix("bytes=").map(str::to_owned))
                        {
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
        let mut src =
            DecodedSource::open_url_with_headers(ok_url, Some(format!(" {CUSTOM_UA} ")), None, SR)
                .expect("open http wav via symphonia");
        assert!(range_agent_seen.load(Ordering::Relaxed));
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
        assert!(
            buf2.len() >= SR as usize / 2,
            "expected tail samples after seek, got {}",
            buf2.len()
        );

        // 404 URL must fail immediately without treating empty response as EOF.
        if FfmpegPcmSource::find_ffmpeg().is_some() {
            let mut ff = FfmpegPcmSource::open(
                &format!("http://127.0.0.1:{port}/ffmpeg.wav"),
                SR,
                None,
                Some(CUSTOM_UA),
            )
            .expect("open HTTP WAV via FFmpeg");
            let mut decoded = Vec::new();
            assert!(!ff.decode_next(&mut decoded).unwrap());
            assert!(!decoded.is_empty());
            assert!(ffmpeg_agent_seen.load(Ordering::Relaxed));
        }

        let miss_url = format!("http://127.0.0.1:{port}/missing");
        let err = DecodedSource::open_url(&miss_url, SR)
            .err()
            .expect("HTTP 404 must error");
        assert!(err.to_string().contains("404"), "unexpected error: {err}");

        stop.store(true, std::sync::atomic::Ordering::Release);
        let _ = server.join();
    }

    pub(crate) struct RangeWavServer {
        addr: std::net::SocketAddr,
        stop: Arc<AtomicBool>,
        worker: Option<std::thread::JoinHandle<()>>,
    }

    impl RangeWavServer {
        pub(crate) fn new(wav: Vec<u8>) -> Self {
            use std::io::BufRead;
            use std::net::TcpListener;

            assert!(wav.len() > HTTP_CHUNK_SIZE + 64);
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind test server");
            listener.set_nonblocking(true).unwrap();
            let addr = listener.local_addr().unwrap();
            let stop = Arc::new(AtomicBool::new(false));
            let worker_stop = Arc::clone(&stop);

            let worker = std::thread::spawn(move || {
                let mut sent_503 = false;
                while !worker_stop.load(Ordering::Acquire) {
                    let mut stream = match listener.accept() {
                        Ok((stream, _)) => stream,
                        Err(e) if e.kind() == ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(2));
                            continue;
                        }
                        Err(e) => panic!("test server accept: {e}"),
                    };
                    stream.set_nonblocking(false).unwrap();
                    stream
                        .set_read_timeout(Some(Duration::from_secs(2)))
                        .unwrap();
                    stream
                        .set_write_timeout(Some(Duration::from_secs(2)))
                        .unwrap();
                    let mut reader = BufReader::new(&mut stream);
                    let mut request = String::new();
                    if reader.read_line(&mut request).unwrap_or(0) == 0 {
                        continue;
                    }
                    let mut range = None;
                    let mut user_agent = String::new();
                    loop {
                        let mut line = String::new();
                        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                            break;
                        }
                        if let Some((key, value)) = line.split_once(':') {
                            if key.eq_ignore_ascii_case("range") {
                                range = value.trim().strip_prefix("bytes=").and_then(|s| {
                                    let (first, last) = s.split_once('-')?;
                                    Some((
                                        first.parse::<usize>().ok()?,
                                        last.parse::<usize>().ok()?,
                                    ))
                                });
                            } else if key.eq_ignore_ascii_case("user-agent") {
                                user_agent = value.trim().to_owned();
                            }
                        }
                    }
                    let Some((start, end)) = range else { continue };
                    let total = wav.len();
                    let status = if (request.contains("/fresh-ua")
                        && user_agent != "refreshed-agent")
                        || (request.contains("/expired-ua") && user_agent != "initial-agent")
                    {
                        Some("400 Bad Request")
                    } else if request.contains("/expired") && !sent_503 {
                        sent_503 = true;
                        Some("503 Service Unavailable")
                    } else if request.contains("/expired") && start > 0 {
                        Some("403 Forbidden")
                    } else if request.contains("/unexpected-416") && start > 0 {
                        Some("416 Range Not Satisfiable")
                    } else {
                        None
                    };
                    if let Some(status) = status {
                        let _ = write!(
                            stream,
                            "HTTP/1.1 {status}\r\nContent-Range: bytes */{start}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        );
                        continue;
                    }
                    let end = end.min(total - 1);
                    let advertised_total = if request.contains("/different") {
                        total * 2
                    } else {
                        total
                    };
                    let body = if request.contains("/broken") && start >= HTTP_CHUNK_SIZE {
                        &wav[start..start + 64]
                    } else {
                        &wav[start..=end]
                    };
                    let _ = write!(
                        stream,
                        "HTTP/1.1 206 Partial Content\r\nContent-Type: audio/wav\r\nContent-Length: {}\r\nContent-Range: bytes {start}-{end}/{advertised_total}\r\nConnection: close\r\n\r\n",
                        body.len(),
                    );
                    let _ = stream.write_all(body);
                }
            });

            Self {
                addr,
                stop,
                worker: Some(worker),
            }
        }

        pub(crate) fn url(&self, route: &str) -> String {
            format!("http://{}/{route}.wav", self.addr)
        }
    }

    impl Drop for RangeWavServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Release);
            self.worker.take().unwrap().join().unwrap();
        }
    }

    fn range_wav_server(name: &str) -> RangeWavServer {
        range_wav_server_with_duration(name, 13.0)
    }

    fn range_wav_server_with_duration(name: &str, duration: f32) -> RangeWavServer {
        let path = temp_wav(name);
        write_sine_wav(&path, 440.0, SR, duration, 0.5).expect("write WAV spanning ranges");
        let bytes = std::fs::read(&path).expect("read WAV");
        std::fs::remove_file(path).unwrap();
        RangeWavServer::new(bytes)
    }

    #[test]
    fn http_range_midstream_truncation_returns_non_eof_error_not_silent_eof() {
        let server = range_wav_server("range_truncated.wav");
        let url = server.url("broken");
        let mut media = HttpRangeMediaSource::open_with_refresh(
            RefreshedUrl {
                url: url.clone(),
                user_agent: None,
            },
            None,
            None,
        )
        .expect("open range source");
        media.seek(SeekFrom::Start(HTTP_CHUNK_SIZE as u64)).unwrap();
        let error = media
            .read(&mut [0; 128])
            .expect_err("short range must fail");
        assert_eq!(error.kind(), ErrorKind::BrokenPipe);

        let mut decoded = DecodedSource::open_url(&url, SR).expect("open WAV");
        let mut output = [0.0; 8_192];
        let mut samples = 0;
        loop {
            let read = decoded.read(&mut output);
            samples += read;
            if let Some(error) = decoded.take_error() {
                assert!(error.to_string().contains("HTTP chunk truncated"));
                break;
            }
            assert!(read > 0, "decode reported clean end of stream");
        }
        assert!(samples > 0);
        assert!(!decoded.is_eof());
    }

    #[test]
    fn http_range_url_refresh_length_mismatch_returns_error() {
        let server = range_wav_server("range_refresh_mismatch.wav");
        let fresh_url = server.url("different");
        let mut source = HttpRangeMediaSource::open_with_refresh(
            RefreshedUrl {
                url: server.url("expired"),
                user_agent: None,
            },
            Some(Arc::new(move || {
                Some(RefreshedUrl {
                    url: fresh_url.clone(),
                    user_agent: None,
                })
            })),
            None,
        )
        .expect("open before URL expiration");
        source
            .seek(SeekFrom::Start(HTTP_CHUNK_SIZE as u64))
            .unwrap();
        for _ in 0..2 {
            let err = source
                .read(&mut [0; 128])
                .expect_err("changed total must fail");
            assert_eq!(err.kind(), ErrorKind::InvalidData);
            assert!(err.to_string().contains("length changed after URL refresh"));
        }
    }

    #[test]
    fn http_range_rejects_416_before_known_eof() {
        let server = range_wav_server("range_416.wav");
        let mut source = HttpRangeMediaSource::open_with_refresh(
            RefreshedUrl {
                url: server.url("unexpected-416"),
                user_agent: None,
            },
            None,
            None,
        )
        .expect("open first range");
        source
            .seek(SeekFrom::Start(HTTP_CHUNK_SIZE as u64))
            .unwrap();
        let error = source
            .read(&mut [0; 128])
            .expect_err("416 must not shorten a known stream");
        assert_eq!(error.kind(), ErrorKind::BrokenPipe);
    }

    #[test]
    fn http_range_returns_error_on_midstream_failure_and_heals_on_403_refresh() {
        use std::sync::atomic::AtomicUsize;

        let server = range_wav_server("range_refresh_same_length.wav");

        let mut fresh = HttpRangeMediaSource::open_with_refresh(
            RefreshedUrl {
                url: server.url("fresh"),
                user_agent: None,
            },
            None,
            None,
        )
        .expect("open fresh stream");
        let mut bootstrap_half = vec![0_u8; HTTP_BOOTSTRAP_BYTES / 2];
        fresh
            .read_exact(&mut bootstrap_half)
            .expect("read 50% of bootstrap chunk");
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while !fresh
            .shared
            .cache
            .lock()
            .contains_pos(HTTP_BOOTSTRAP_BYTES as u64)
        {
            assert!(
                std::time::Instant::now() < deadline,
                "lookahead never cached continuation chunk at 256 KiB"
            );
            std::thread::sleep(Duration::from_millis(10));
        }

        let fresh_url = server.url("fresh");
        let refresh_calls = Arc::new(AtomicUsize::new(0));
        let calls = Arc::clone(&refresh_calls);
        let refresh_cb: UrlRefreshFn = Arc::new(move || {
            calls.fetch_add(1, Ordering::AcqRel);
            Some(fresh_url.clone())
        });
        let mut source =
            DecodedSource::open_url_with_refresh(&server.url("expired"), SR, Some(refresh_cb))
                .expect("open URL after retrying 503");
        let desc = source.describe();
        assert_eq!(desc.codec, "pcm_s16le");
        assert_eq!(desc.source_rate, SR);
        assert_eq!(desc.source_channels, 2);
        assert_eq!(desc.resampler_mode, ResamplerKind::PassThrough1To1);

        let mut buffer = [0.0; 8_192];
        let mut total_samples = 0;
        loop {
            let read = source.read(&mut buffer);
            assert!(source.take_error().is_none(), "decode error after refresh");
            if read == 0 {
                break;
            }
            total_samples += read;
        }
        assert_eq!(total_samples, SR as usize * 2 * 13);
        assert!(
            refresh_calls.load(Ordering::Acquire) > 0,
            "403 did not trigger refresh"
        );
    }

    #[test]
    fn refresh_retries_and_subsequent_ranges_use_the_resolved_user_agent() {
        let server = range_wav_server_with_duration("range_refresh_user_agent.wav", 25.0);
        let refreshed = RefreshedUrl {
            url: server.url("fresh-ua"),
            user_agent: Some("refreshed-agent".into()),
        };
        let mut source = DecodedSource::open_url_with_headers(
            server.url("expired-ua"),
            Some("initial-agent".into()),
            Some(Arc::new(move || Some(refreshed.clone()))),
            SR,
        )
        .unwrap();

        let mut output = [0.0; 8_192];
        let mut samples = 0;
        loop {
            let read = source.read(&mut output);
            assert!(
                source.take_error().is_none(),
                "range request used the wrong User-Agent"
            );
            if read == 0 {
                break;
            }
            samples += read;
        }
        assert_eq!(samples, SR as usize * 2 * 25);
    }

    #[test]
    fn local_path_from_url_handles_windows_and_posix_paths() {
        // Windows semantics (drive letters, localhost, percent encoding, UNC).
        assert_eq!(
            local_path_from_url_for_os("file:///C:/Music/song.flac", true),
            Some(PathBuf::from("C:/Music/song.flac"))
        );
        assert_eq!(
            local_path_from_url_for_os("file:///d:/audio/my%20track.wav", true),
            Some(PathBuf::from("d:/audio/my track.wav"))
        );
        assert_eq!(
            local_path_from_url_for_os("file://localhost/C:/Music/track.opus", true),
            Some(PathBuf::from("C:/Music/track.opus"))
        );
        assert_eq!(
            local_path_from_url_for_os("file://nas/music/track.flac", true),
            Some(PathBuf::from("//nas/music/track.flac"))
        );

        // POSIX semantics (/path, localhost, percent-encoded UTF-8).
        assert_eq!(
            local_path_from_url_for_os("file:///tmp/song.flac", false),
            Some(PathBuf::from("/tmp/song.flac"))
        );
        assert_eq!(
            local_path_from_url_for_os("file://localhost/home/user/My%20Song.opus", false),
            Some(PathBuf::from("/home/user/My Song.opus"))
        );
        assert_eq!(
            local_path_from_url_for_os("file://relative/bad", false),
            None
        );

        // Existing local file via bare path works cross-platform.
        let path = temp_wav("local_path_url_probe.wav");
        write_sine_wav(&path, 440.0, 48_000, 0.05, 0.25).expect("write wav");
        assert_eq!(
            local_path_from_url(&path.to_string_lossy()),
            Some(path.clone())
        );
        let _ = std::fs::remove_file(&path);

        assert_eq!(local_path_from_url("https://example.com/a.opus"), None);
    }

    #[test]
    fn hifi_resampler_sinc_scrubs_nan_prevents_clipping_and_bypasses_exact_rate() {
        // Exact rate bypasses resampling bit-identically and scrubs non-finite samples.
        let mut bypass = HiFiResampler::new(48_000, 48_000);
        assert_eq!(bypass.kind(), ResamplerKind::PassThrough1To1);
        let exact_in = [0.125_f32, -0.375, f32::NAN, f32::INFINITY];
        bypass.push(&exact_in);
        let mut exact_out = [0.0_f32; 4];
        assert_eq!(bypass.pull(&mut exact_out), 4);
        assert_eq!(exact_out[0].to_bits(), exact_in[0].to_bits());
        assert_eq!(exact_out[1].to_bits(), exact_in[1].to_bits());
        assert_eq!(exact_out[2], 0.0);
        assert_eq!(exact_out[3], 0.0);

        // Mismatched rate uses 64-bit Sinc, handles downsampling 96k -> 48k,
        // prevents clipping on full-scale square/step transients, and recovers from NaN/Inf.
        let mut sinc = HiFiResampler::new(96_000, 48_000);
        assert_eq!(sinc.kind(), ResamplerKind::RubatoSinc64);
        let mut bad_and_hot = vec![f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1.0];
        for i in 0..4_096 {
            let sq = if (i / 16) % 2 == 0 { 1.0_f32 } else { -1.0_f32 };
            bad_and_hot.push(sq);
            bad_and_hot.push(sq);
        }
        sinc.push(&bad_and_hot);
        sinc.finish();

        let mut out = vec![0.0_f32; 8_192];
        let mut total = 0;
        loop {
            let n = sinc.pull(&mut out[total..]);
            if n == 0 {
                break;
            }
            total += n;
        }
        assert!(total > 3_800);
        for &s in &out[..total] {
            assert!(
                s.is_finite(),
                "non-finite sample leaked from Sinc resampler"
            );
            assert!(
                (-1.0..=1.0).contains(&s),
                "Sinc resampler overshoot clipped outside [-1, 1]: {s}"
            );
        }
    }

    #[test]
    fn validate_audio_url_blocks_private_loopback_and_credentials_unless_allowed_origin() {
        for bad in [
            "http://127.0.0.1:8080/audio.m4a",
            "http://example.com/audio.m4a",
            "https://user:pass@example.com/audio.m4a",
            "https://localhost/audio.m4a",
            "https://foo.local/audio.m4a",
            "https://10.0.0.1/audio.m4a",
            "https://100.64.0.1/audio.m4a",
            "https://169.254.169.254/latest",
            "https://[::1]/audio.m4a",
            "https://[::ffff:127.0.0.1]/audio.m4a",
        ] {
            let url = reqwest::Url::parse(bad).unwrap();
            assert!(validate_audio_url(&url, None, false).is_err(), "{bad}");
        }

        let public =
            reqwest::Url::parse("https://rr1---sn-test.googlevideo.com/videoplayback").unwrap();
        assert!(validate_audio_url(&public, None, false).is_ok());

        let allowed = reqwest::Url::parse("http://127.0.0.1:3000/proxy/a").unwrap();
        assert!(validate_audio_url(&allowed, Some("http://127.0.0.1:3000"), false).is_ok());
        let wrong_port = reqwest::Url::parse("http://127.0.0.1:9999/proxy/a").unwrap();
        assert!(validate_audio_url(&wrong_port, Some("http://127.0.0.1:3000"), false).is_err());

        // FFmpeg fallback uses guarded HTTP piping and enforces the same URL policy.
        let blocked_ff = FfmpegPcmSource::open_with_policy(
            "http://127.0.0.1:8080/ffmpeg.opus",
            SR,
            None,
            Some(HTTP_AUDIO_UA),
            None,
            false,
        );
        assert!(blocked_ff.is_err());

        // Redirect from an allowed origin onto another loopback port is blocked before dialing target.
        let src = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let target = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        target.set_nonblocking(true).unwrap();
        let src_origin = format!("http://{}", src.local_addr().unwrap());
        let target_url = format!("http://{}/secret", target.local_addr().unwrap());
        let srv = std::thread::spawn(move || {
            let (mut s, _) = src.accept().unwrap();
            let mut req = [0u8; 512];
            let _ = s.read(&mut req);
            let resp = format!(
                "HTTP/1.1 302 Found\r\nLocation: {target_url}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            let _ = s.write_all(resp.as_bytes());
        });
        let (public_c, allowed_c) = build_audio_http_clients(FFMPEG_HTTP_IDLE_TIMEOUT);
        let redir_res = send_guarded_audio_request(
            &public_c,
            &allowed_c,
            Some(&src_origin),
            false,
            reqwest::Method::GET,
            &format!("{src_origin}/redir"),
            HTTP_AUDIO_UA,
            None,
            &AtomicBool::new(false),
        );
        assert!(redir_res.is_err());
        srv.join().unwrap();
        assert!(
            target.accept().is_err(),
            "redirect target must never be dialed"
        );
    }

    #[test]
    fn ffmpeg_loopback_bridge_decodes_tail_indexed_m4a_via_guarded_range_requests() {
        let Some(ffmpeg_exe) = FfmpegPcmSource::find_ffmpeg() else {
            return;
        };
        if !ffmpeg_supports_http(&ffmpeg_exe) {
            return;
        }

        // Generate a real tail-indexed M4A/ALAC fixture (default moov-at-EOF layout, without +faststart).
        let fixture = temp_wav("tail_indexed_alac.m4a");
        let fixture_status = std::process::Command::new(&ffmpeg_exe)
            .args([
                "-y",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=2",
                "-c:a",
                "alac",
            ])
            .arg(&fixture)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("run ffmpeg to generate ALAC fixture");
        if !fixture_status.success() {
            let _ = std::fs::remove_file(&fixture);
            return;
        }
        let m4a = std::fs::read(&fixture).expect("read ALAC M4A fixture");
        let _ = std::fs::remove_file(&fixture);

        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind M4A server");
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_srv = Arc::clone(&stop);
        let ua_seen = Arc::new(AtomicBool::new(false));
        let ua_srv = Arc::clone(&ua_seen);
        let range_seen = Arc::new(AtomicBool::new(false));
        let range_srv = Arc::clone(&range_seen);

        let srv = std::thread::spawn(move || {
            use std::io::BufRead as _;
            let payload = Arc::new(m4a);
            while !stop_srv.load(Ordering::Acquire) {
                let Ok((mut stream, _)) = listener.accept() else {
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                };
                let data = Arc::clone(&payload);
                let ua_srv = Arc::clone(&ua_srv);
                let range_srv = Arc::clone(&range_srv);
                std::thread::spawn(move || {
                    let _ = stream.set_nonblocking(false);
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                    let Ok(clone) = stream.try_clone() else {
                        return;
                    };
                    let mut reader = BufReader::new(clone);
                    let mut req_line = String::new();
                    if reader.read_line(&mut req_line).unwrap_or(0) == 0 {
                        return;
                    }
                    let is_head = req_line.starts_with("HEAD ");
                    let mut range: Option<(usize, usize)> = None;
                    let total = data.len();
                    loop {
                        let mut line = String::new();
                        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                            break;
                        }
                        if let Some((k, v)) = line.split_once(':') {
                            if k.eq_ignore_ascii_case("user-agent")
                                && v.trim() == "BridgeTestUA/1.0"
                            {
                                ua_srv.store(true, Ordering::Relaxed);
                            } else if k.eq_ignore_ascii_case("range")
                                && let Some((s, e)) = v
                                    .trim()
                                    .strip_prefix("bytes=")
                                    .and_then(|r| r.split_once('-'))
                                && let Ok(start) = s.parse::<usize>()
                            {
                                let end = if e.is_empty() {
                                    total - 1
                                } else {
                                    e.parse::<usize>().unwrap_or(total - 1).min(total - 1)
                                };
                                range = Some((start, end));
                                range_srv.store(true, Ordering::Relaxed);
                            }
                        }
                    }
                    if let Some((start, end)) = range {
                        if start >= total {
                            let _ = write!(
                                stream,
                                "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{total}\r\nConnection: close\r\n\r\n"
                            );
                            return;
                        }
                        let body = &data[start..=end];
                        let _ = write!(
                            stream,
                            "HTTP/1.1 206 Partial Content\r\nContent-Type: audio/mp4\r\nAccept-Ranges: bytes\r\nContent-Length: {}\r\nContent-Range: bytes {start}-{end}/{total}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        if !is_head {
                            let _ = stream.write_all(body);
                        }
                    } else {
                        let _ = write!(
                            stream,
                            "HTTP/1.1 200 OK\r\nContent-Type: audio/mp4\r\nAccept-Ranges: bytes\r\nContent-Length: {total}\r\nConnection: close\r\n\r\n"
                        );
                        if !is_head {
                            let _ = stream.write_all(&data);
                        }
                    }
                });
            }
        });

        let mut ff = FfmpegPcmSource::open(
            &format!("http://127.0.0.1:{port}/alac.m4a"),
            SR,
            None,
            Some("BridgeTestUA/1.0"),
        )
        .expect("open tail-indexed ALAC M4A via guarded loopback HTTP bridge");
        let mut decoded = Vec::new();
        while decoded.len() < SR as usize && !ff.decode_next(&mut decoded).unwrap() {}
        drop(ff);
        stop.store(true, Ordering::Release);
        let _ = srv.join();

        assert!(
            decoded.len() >= SR as usize,
            "expected tail-indexed ALAC PCM samples via bridge, got {}",
            decoded.len()
        );
        assert!(
            ua_seen.load(Ordering::Relaxed),
            "bridge must forward custom User-Agent"
        );
        assert!(
            range_seen.load(Ordering::Relaxed),
            "bridge must service HTTP Range requests for tail moov"
        );
    }

    #[test]
    fn strip_proxy_env_clears_proxy_variables_and_sets_no_proxy_wildcard() {
        let mut cmd = Command::new("ffmpeg");
        cmd.env("http_proxy", "http://127.0.0.1:9")
            .env("HTTP_PROXY", "http://127.0.0.1:9")
            .env("https_proxy", "http://127.0.0.1:9")
            .env("HTTPS_PROXY", "http://127.0.0.1:9")
            .env("all_proxy", "socks5://127.0.0.1:9")
            .env("ALL_PROXY", "socks5://127.0.0.1:9");
        strip_proxy_env(&mut cmd);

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

    fn write_test_probe_script(name: &str, body_win: &str, body_unix: &str) -> PathBuf {
        let ext = if cfg!(windows) { "cmd" } else { "sh" };
        let path = std::env::temp_dir().join(format!(
            "rytm_audio_{name}_{}_{}.{ext}",
            std::process::id(),
            generate_bridge_token_path().trim_start_matches('/'),
        ));
        let contents = if cfg!(windows) { body_win } else { body_unix };
        std::fs::write(&path, contents).expect("write probe script");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = std::fs::metadata(&path).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&path, perms).unwrap();
        }
        path
    }

    #[test]
    fn ffmpeg_probe_returns_false_for_missing_binary() {
        let missing = std::env::temp_dir().join("rytm_nonexistent_ffmpeg_probe_binary");
        assert!(!ffmpeg_supports_http_with_timeout(
            &missing,
            Duration::from_millis(100)
        ));
    }

    #[test]
    fn ffmpeg_probe_times_out_and_reaps_hanging_process() {
        let script = write_test_probe_script(
            "hang",
            "@echo off\r\nping -n 6 127.0.0.1 >nul\r\n",
            "#!/bin/sh\nsleep 5\n",
        );
        let started = Instant::now();
        let ok = ffmpeg_supports_http_with_timeout(&script, Duration::from_millis(150));
        let elapsed = started.elapsed();
        let _ = std::fs::remove_file(&script);
        assert!(!ok, "timed-out probe must report false");
        assert!(
            elapsed < Duration::from_secs(2),
            "bounded probe took too long: {elapsed:?}"
        );
    }

    #[test]
    fn ffmpeg_probe_parses_input_http_protocol_only() {
        let ok_script = write_test_probe_script(
            "http_ok",
            "@echo off\r\necho Input:\r\necho   http\r\necho Output:\r\n",
            "#!/bin/sh\necho 'Input:'\necho '  http'\necho 'Output:'\n",
        );
        let out_only_script = write_test_probe_script(
            "http_out_only",
            "@echo off\r\necho Input:\r\necho   file\r\necho Output:\r\necho   http\r\n",
            "#!/bin/sh\necho 'Input:'\necho '  file'\necho 'Output:'\necho '  http'\n",
        );
        assert!(ffmpeg_supports_http_with_timeout(
            &ok_script,
            Duration::from_secs(2)
        ));
        assert!(!ffmpeg_supports_http_with_timeout(
            &out_only_script,
            Duration::from_secs(2)
        ));
        let _ = std::fs::remove_file(&ok_script);
        let _ = std::fs::remove_file(&out_only_script);
    }

    #[test]
    fn ffmpeg_candidates_reject_relative_paths_include_fallbacks_and_dedup() {
        let base = std::env::temp_dir().join(format!(
            "rytm_audio_ffmpeg_policy_{}_{}",
            std::process::id(),
            generate_bridge_token_path().trim_start_matches('/'),
        ));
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
    fn http_range_shrinks_chunk_size_on_403_without_refreshing_when_small_ranges_succeed() {
        let total_bytes = 512usize * 1024;
        let payload: Vec<u8> = (0..total_bytes).map(|i| (i % 251) as u8).collect();
        let server_payload = payload.clone();

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            for _ in 0..5 {
                let (mut stream, _) = listener.accept().expect("accept");
                let mut req_buf = [0u8; 2048];
                let n = stream.read(&mut req_buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&req_buf[..n]);
                let range_line = req
                    .lines()
                    .find(|l| l.to_ascii_lowercase().starts_with("range:"))
                    .expect("Range header");
                let spec = range_line
                    .split_once(':')
                    .unwrap()
                    .1
                    .trim()
                    .strip_prefix("bytes=")
                    .unwrap();
                let (s_str, e_str) = spec.split_once('-').unwrap();
                let s: usize = s_str.parse().unwrap();
                let e: usize = e_str.parse().unwrap();
                let span = e - s + 1;
                if span > HTTP_MIN_ADAPTIVE_CHUNK_SIZE {
                    let _ = stream.write_all(
                        b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                } else {
                    let end_incl = e.min(server_payload.len() - 1);
                    let slice = &server_payload[s..=end_incl];
                    let hdr = format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Type: audio/mp4\r\nContent-Range: bytes {s}-{end_incl}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        server_payload.len(),
                        slice.len()
                    );
                    let _ = stream.write_all(hdr.as_bytes());
                    let _ = stream.write_all(slice);
                }
                let _ = stream.flush();
            }
        });

        let refresh_calls = Arc::new(AtomicUsize::new(0));
        let refresh_count = Arc::clone(&refresh_calls);
        let refresh_cb: UrlRefreshWithHeadersFn = Arc::new(move || {
            refresh_count.fetch_add(1, Ordering::Relaxed);
            None
        });
        let (public_client, allowed_origin_client) = build_audio_http_clients(HTTP_RANGE_TIMEOUT);
        let shared = Arc::new(HttpSharedState {
            public_client,
            allowed_origin_client,
            allowed_origin: None,
            allow_loopback_for_tests: true,
            url_state: ParkingMutex::new(UrlState {
                source: RefreshedUrl {
                    url: format!("http://127.0.0.1:{port}/audio.m4a"),
                    user_agent: None,
                },
                refresh_cb: Some(refresh_cb),
            }),
            cache: ParkingMutex::new(ChunkCache::new()),
            cv: ParkingCondvar::new(),
            stop_flag: AtomicBool::new(false),
            adaptive_chunk_bytes: AtomicUsize::new(HTTP_CHUNK_SIZE),
            cooldown: rytm_core::request_policy::HostCooldown::new(),
        });

        let outcome = fetch_range_with_retry(&shared, 0, (HTTP_CHUNK_SIZE - 1) as u64)
            .expect("assembled chunk");
        server.join().expect("server thread");

        assert_eq!(refresh_calls.load(Ordering::Relaxed), 0);
        assert_eq!(
            shared.adaptive_chunk_bytes.load(Ordering::Relaxed),
            HTTP_MIN_ADAPTIVE_CHUNK_SIZE
        );
        match outcome {
            RangeOutcome::Chunk {
                data, total_len, ..
            } => {
                assert_eq!(total_len, Some(total_bytes as u64));
                assert_eq!(data, payload);
            }
            _ => panic!("expected assembled RangeOutcome::Chunk"),
        }
    }

    #[test]
    fn retry_after_cooldown_honors_full_duration_and_stop_flag_interrupts() {
        use std::sync::atomic::AtomicUsize;

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_srv = Arc::clone(&hits);
        let server = std::thread::spawn(move || {
            for (i, stream) in listener.incoming().take(2).enumerate() {
                let Ok(mut stream) = stream else { break };
                hits_srv.fetch_add(1, Ordering::SeqCst);
                let mut buf = [0u8; 1024];
                let _ = stream.read(&mut buf);
                if i == 0 {
                    let _ = stream.write_all(
                        b"HTTP/1.1 429 Too Many Requests\r\nRetry-After: 1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                } else {
                    let _ = stream.write_all(
                        b"HTTP/1.1 206 Partial Content\r\nContent-Type: audio/mp4\r\nContent-Range: bytes 0-3/4\r\nContent-Length: 4\r\nConnection: close\r\n\r\nABCD",
                    );
                }
                let _ = stream.flush();
            }
        });

        let (public_client, allowed_origin_client) = build_audio_http_clients(HTTP_RANGE_TIMEOUT);
        let shared = Arc::new(HttpSharedState {
            public_client,
            allowed_origin_client,
            allowed_origin: None,
            allow_loopback_for_tests: true,
            url_state: ParkingMutex::new(UrlState {
                source: RefreshedUrl {
                    url: format!("http://127.0.0.1:{port}/retry.m4a"),
                    user_agent: None,
                },
                refresh_cb: None,
            }),
            cache: ParkingMutex::new(ChunkCache::new()),
            cv: ParkingCondvar::new(),
            stop_flag: AtomicBool::new(false),
            adaptive_chunk_bytes: AtomicUsize::new(HTTP_CHUNK_SIZE),
            cooldown: rytm_core::request_policy::HostCooldown::new(),
        });

        let start = Instant::now();
        let outcome = fetch_range_with_retry(&shared, 0, 3).expect("succeeds after Retry-After");
        let elapsed = start.elapsed();
        assert!(
            elapsed >= Duration::from_millis(850),
            "retry fired too early: {elapsed:?}"
        );
        assert_eq!(hits.load(Ordering::SeqCst), 2);
        assert!(matches!(outcome, RangeOutcome::Chunk { data, .. } if data == b"ABCD"));
        server.join().unwrap();

        // Long Retry-After exits promptly when stop_flag is raised.
        let host_key = format!("127.0.0.1:{port}");
        shared
            .cooldown
            .record_retry_after(&host_key, Duration::from_secs(60));
        shared.stop_flag.store(true, Ordering::Release);
        let stop_start = Instant::now();
        let stopped = fetch_range_with_retry(&shared, 0, 3);
        assert!(stopped.is_err());
        assert!(stop_start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn replaygain_tag_parser_reads_track_peak_and_gain() {
        use symphonia::core::meta::{MetadataBuilder, StandardTagKey, Tag};
        let mut builder = MetadataBuilder::new();
        builder.add_tag(Tag::new(
            Some(StandardTagKey::ReplayGainTrackPeak),
            "REPLAYGAIN_TRACK_PEAK",
            MetaValue::String("0.8125".into()),
        ));
        builder.add_tag(Tag::new(
            Some(StandardTagKey::ReplayGainTrackGain),
            "REPLAYGAIN_TRACK_GAIN",
            MetaValue::String("-4.5 dB".into()),
        ));
        let rev = builder.metadata();
        let (lkfs, peak) = extract_replaygain_revision(&rev);
        assert_eq!(peak, Some(0.8125));
        assert!((lkfs.unwrap() - (-13.5)).abs() < 1e-4);
    }

    #[test]
    fn opus_packet_frames_matches_rfc6716_table2_and_frame_count_codes() {
        assert_eq!(opus_packet_frames(&[]), None);

        let expected_per_config: [usize; 32] = [
            480, 960, 1_920, 2_880, 480, 960, 1_920, 2_880, 480, 960, 1_920, 2_880, 480, 960, 480,
            960, 120, 240, 480, 960, 120, 240, 480, 960, 120, 240, 480, 960, 120, 240, 480, 960,
        ];

        for (cfg, &frame_samples) in expected_per_config.iter().enumerate() {
            for stereo_bit in [0_u8, 0x04] {
                let toc_base = ((cfg as u8) << 3) | stereo_bit;
                assert_eq!(
                    opus_packet_frames(&[toc_base]),
                    Some(frame_samples),
                    "cfg={cfg} code=0"
                );
                assert_eq!(
                    opus_packet_frames(&[toc_base | 1]),
                    Some(frame_samples * 2),
                    "cfg={cfg} code=1"
                );
                assert_eq!(
                    opus_packet_frames(&[toc_base | 2, 10]),
                    Some(frame_samples * 2),
                    "cfg={cfg} code=2"
                );

                let toc_c3 = toc_base | 3;
                assert_eq!(
                    opus_packet_frames(&[toc_c3]),
                    None,
                    "cfg={cfg} truncated code=3"
                );
                assert_eq!(opus_packet_frames(&[toc_c3, 0]), None, "cfg={cfg} count=0");
                assert_eq!(
                    opus_packet_frames(&[toc_c3, 0xC0]),
                    None,
                    "cfg={cfg} count=0 with VBR/pad flags"
                );
                assert_eq!(
                    opus_packet_frames(&[toc_c3, 49]),
                    None,
                    "cfg={cfg} count=49"
                );

                let max_valid_count = OPUS_MAX_PACKET_FRAMES_48K / frame_samples;
                for count in [1_usize, max_valid_count] {
                    assert_eq!(
                        opus_packet_frames(&[toc_c3, 0x80 | (count as u8)]),
                        Some(frame_samples * count),
                        "cfg={cfg} code=3 count={count}"
                    );
                }
                if max_valid_count < 48 {
                    assert_eq!(
                        opus_packet_frames(&[toc_c3, (max_valid_count + 1) as u8]),
                        None,
                        "cfg={cfg} >120ms packet must return None"
                    );
                }
            }
        }

        let silence_webm = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/silence.webm");
        let mut src = DecodedSource::open_file(&silence_webm, SR).expect("open silence.webm");
        let initial_ptr = src.decode_scratch.as_ptr();
        let initial_cap = src.decode_scratch.capacity();
        src.seek_ms(1_500).expect("coarse opus seek with TOC skip");
        let mut out = vec![0.0_f32; 4_800 * 2];
        let read = src.read(&mut out);
        assert_eq!(read, out.len());
        assert!(src.take_error().is_none());
        assert_eq!(src.decode_scratch.capacity(), initial_cap);
        assert_eq!(src.decode_scratch.as_ptr(), initial_ptr);
    }

    #[test]
    fn http_range_bootstraps_256kib_transitions_to_2mib_and_handles_random_seeks() {
        let total_bytes = 5 * 1024 * 1024 + 321;
        let payload: Vec<u8> = (0..total_bytes)
            .map(|i: usize| ((i.wrapping_mul(31)) ^ (i >> 8)) as u8)
            .collect();
        let srv_payload = Arc::new(payload.clone());
        let recorded_ranges: Arc<Mutex<Vec<(u64, u64)>>> = Arc::new(Mutex::new(Vec::new()));
        let srv_ranges = Arc::clone(&recorded_ranges);

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind bootstrap range server");
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_srv = Arc::clone(&stop);

        let server = std::thread::spawn(move || {
            while !stop_srv.load(Ordering::Acquire) {
                let mut stream = match listener.accept() {
                    Ok((s, _)) => s,
                    Err(e) if e.kind() == ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(2));
                        continue;
                    }
                    Err(_) => break,
                };
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let Ok(clone) = stream.try_clone() else {
                    continue;
                };
                let mut reader = BufReader::new(clone);
                let mut req_line = String::new();
                if reader.read_line(&mut req_line).unwrap_or(0) == 0 {
                    continue;
                }
                let mut parsed_range: Option<(u64, u64)> = None;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    if let Some((k, v)) = line.split_once(':')
                        && k.trim().eq_ignore_ascii_case("range")
                        && let Some((s, e)) = v
                            .trim()
                            .strip_prefix("bytes=")
                            .and_then(|r| r.split_once('-'))
                        && let (Ok(start), Ok(end)) = (s.parse::<u64>(), e.parse::<u64>())
                    {
                        parsed_range = Some((start, end));
                    }
                }
                let Some((start, req_end)) = parsed_range else {
                    continue;
                };
                srv_ranges.lock().unwrap().push((start, req_end));
                let total = srv_payload.len() as u64;
                if start >= total {
                    let _ = write!(
                        stream,
                        "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{total}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    );
                    continue;
                }
                let end = req_end.min(total - 1);
                let slice = &srv_payload[start as usize..=end as usize];
                let _ = write!(
                    stream,
                    "HTTP/1.1 206 Partial Content\r\nContent-Type: audio/mp4\r\nContent-Length: {}\r\nContent-Range: bytes {start}-{end}/{total}\r\nConnection: close\r\n\r\n",
                    slice.len()
                );
                let _ = stream.write_all(slice);
            }
        });

        let mut src = HttpRangeMediaSource::open_with_refresh(
            RefreshedUrl {
                url: format!("http://127.0.0.1:{port}/bootstrap.m4a"),
                user_agent: None,
            },
            None,
            None,
        )
        .expect("open 256 KiB bootstrap range source");

        // Initial open fetches strictly bytes=0-262143 (256 KiB) and does not prefetch yet.
        assert_eq!(
            *recorded_ranges.lock().unwrap(),
            vec![(0, HTTP_BOOTSTRAP_BYTES as u64 - 1)]
        );
        assert_eq!(src.byte_len(), Some(total_bytes as u64));

        // Reading < 50% of bootstrap chunk stays within the single 256 KiB request.
        let mut prefix = vec![0_u8; 100 * 1024];
        src.read_exact(&mut prefix).expect("read first 100 KiB");
        assert_eq!(&prefix[..], &payload[..100 * 1024]);
        assert_eq!(recorded_ranges.lock().unwrap().len(), 1);

        // Reading past 50% and across the 256 KiB seam transitions seamlessly to a 2 MiB chunk.
        let mut across_seam = vec![0_u8; 250 * 1024];
        src.read_exact(&mut across_seam)
            .expect("read across 256 KiB seam into 2 MiB continuation");
        assert_eq!(
            &across_seam[..],
            &payload[100 * 1024..350 * 1024],
            "seam across 256 KiB bootstrap and 2 MiB continuation must be byte-exact"
        );
        {
            let ranges = recorded_ranges.lock().unwrap();
            assert!(ranges.len() >= 2, "expected continuation chunk request");
            assert_eq!(
                ranges[1],
                (
                    HTTP_BOOTSTRAP_BYTES as u64,
                    HTTP_BOOTSTRAP_BYTES as u64 + HTTP_CHUNK_SIZE as u64 - 1
                )
            );
        }

        // Random forward seek into uncached tail region.
        let forward_off = 4 * 1024 * 1024 + 777;
        assert_eq!(
            src.seek(SeekFrom::Start(forward_off as u64)).unwrap(),
            forward_off as u64
        );
        let mut forward_buf = vec![0_u8; 64 * 1024];
        src.read_exact(&mut forward_buf)
            .expect("read at forward seek");
        assert_eq!(
            &forward_buf[..],
            &payload[forward_off..forward_off + 64 * 1024]
        );

        // Random backward seek into an uncached gap before `forward_off` stitches cleanly across `forward_off`.
        let gap_off = 4 * 1024 * 1024 - 32 * 1024;
        assert_eq!(
            src.seek(SeekFrom::Start(gap_off as u64)).unwrap(),
            gap_off as u64
        );
        let mut stitched_buf = vec![0_u8; 96 * 1024];
        src.read_exact(&mut stitched_buf)
            .expect("read across stitched seek boundary");
        assert_eq!(
            &stitched_buf[..],
            &payload[gap_off..gap_off + 96 * 1024],
            "stitched BTreeMap chunks must have zero gaps or off-by-one shifts"
        );

        // Seeking back into the cached 256 KiB bootstrap chunk hits cache with zero extra requests.
        let req_count_before = recorded_ranges.lock().unwrap().len();
        assert_eq!(src.seek(SeekFrom::Start(4_096)).unwrap(), 4_096);
        let mut cached_buf = [0_u8; 1_024];
        src.read_exact(&mut cached_buf)
            .expect("read cached bootstrap bytes");
        assert_eq!(&cached_buf[..], &payload[4_096..5_120]);
        assert_eq!(recorded_ranges.lock().unwrap().len(), req_count_before);

        {
            let cache = src.shared.cache.lock();
            let summed: usize = cache.chunks.values().map(Vec::len).sum();
            assert_eq!(cache.total_cached_bytes, summed);
            assert!(cache.total_cached_bytes <= HTTP_MAX_CACHED_BYTES);
        }

        drop(src);
        stop.store(true, Ordering::Release);
        let _ = server.join();
    }

    #[test]
    fn dns_cache_enforces_30s_ttl_max_64_eviction_and_public_ip_guard() {
        let t0 = Instant::now();
        let mut cache = DnsCache::new(DNS_CACHE_TTL, DNS_CACHE_MAX_HOSTS);

        let public_addr: SocketAddr = "8.8.8.8:443".parse().unwrap();
        let public_v6: SocketAddr = "[2606:4700:4700::1111]:443".parse().unwrap();
        let loopback_addr: SocketAddr = "127.0.0.1:443".parse().unwrap();
        let private_addr: SocketAddr = "10.0.0.1:443".parse().unwrap();

        // Empty or non-public lookup results fail validation and are never cached.
        assert!(validate_public_dns_addrs("empty.example.com", vec![]).is_err());
        assert!(
            validate_public_dns_addrs("local.example.com", vec![public_addr, loopback_addr])
                .is_err()
        );
        assert!(validate_public_dns_addrs("priv.example.com", vec![private_addr]).is_err());
        cache.insert("local.example.com", vec![loopback_addr], t0);
        cache.insert("mixed.example.com", vec![public_addr, private_addr], t0);
        cache.insert("empty.example.com", vec![], t0);
        assert!(cache.entries.is_empty());
        assert!(cache.get("local.example.com", t0).is_none());

        // Verified public addresses cache for 30s (case-insensitive + trailing dot normalized).
        let verified = validate_public_dns_addrs(
            "RR1---SN-Test.GoogleVideo.COM.",
            vec![public_addr, public_v6],
        )
        .expect("public addrs valid");
        cache.insert("RR1---SN-Test.GoogleVideo.COM.", verified.clone(), t0);
        assert_eq!(
            cache.get(
                "rr1---sn-test.googlevideo.com",
                t0 + Duration::from_secs(29)
            ),
            Some(verified)
        );
        assert_eq!(
            cache.get(
                "rr1---sn-test.googlevideo.com",
                t0 + Duration::from_secs(30)
            ),
            None,
            "entry must expire at 30s TTL boundary"
        );

        // Max-64 host cap with LRU eviction.
        let t1 = t0 + Duration::from_secs(60);
        for i in 0..DNS_CACHE_MAX_HOSTS {
            let ip = SocketAddr::new(
                IpAddr::V4(std::net::Ipv4Addr::new(8, 8, 4, (i as u8) + 1)),
                443,
            );
            cache.insert(&format!("host-{i}.example.com"), vec![ip], t1);
        }
        assert_eq!(cache.entries.len(), DNS_CACHE_MAX_HOSTS);
        assert_eq!(cache.order.len(), DNS_CACHE_MAX_HOSTS);

        // Touch host-0 so host-1 becomes the least-recently-used entry.
        assert!(
            cache
                .get("host-0.example.com", t1 + Duration::from_secs(1))
                .is_some()
        );
        cache.insert(
            "host-64.example.com",
            vec![public_addr],
            t1 + Duration::from_secs(1),
        );
        assert_eq!(cache.entries.len(), DNS_CACHE_MAX_HOSTS);
        assert_eq!(cache.order.len(), DNS_CACHE_MAX_HOSTS);
        assert!(
            cache
                .get("host-1.example.com", t1 + Duration::from_secs(2))
                .is_none(),
            "LRU host-1 should be evicted at max-64 cap"
        );
        assert!(
            cache
                .get("host-0.example.com", t1 + Duration::from_secs(2))
                .is_some(),
            "recently touched host-0 must remain cached"
        );
        assert_eq!(
            cache.get("host-64.example.com", t1 + Duration::from_secs(2)),
            Some(vec![public_addr])
        );

        // Shared HTTP clients for HTTP_RANGE_TIMEOUT reuse the same client handle via OnceLock.
        let (pub_a, allow_a) = build_audio_http_clients(HTTP_RANGE_TIMEOUT);
        let (pub_b, allow_b) = build_audio_http_clients(HTTP_RANGE_TIMEOUT);
        assert!(pub_a.is_ok() && allow_a.is_ok() && pub_b.is_ok() && allow_b.is_ok());
        let (custom_pub, custom_allow) = build_audio_http_clients(Duration::from_millis(750));
        assert!(custom_pub.is_ok() && custom_allow.is_ok());
    }

    #[test]
    fn http_206_rejects_missing_wrong_offset_and_oversized_bodies() {
        use std::io::{Read as _, Write as _};
        use std::net::TcpListener;

        fn serve_once(
            status_and_headers: &'static str,
            body: &'static [u8],
        ) -> (String, std::thread::JoinHandle<()>) {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            let handle = std::thread::spawn(move || {
                if let Ok((mut stream, _)) = listener.accept() {
                    let mut req_buf = [0_u8; 1024];
                    let _ = stream.read(&mut req_buf);
                    let header = format!(
                        "HTTP/1.1 206 Partial Content\r\n{status_and_headers}Content-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(header.as_bytes());
                    let _ = stream.write_all(body);
                }
            });
            (format!("http://{addr}/track.bin"), handle)
        }

        let cases = [
            ("missing header", "", b"abcd".as_slice()),
            (
                "wrong start offset",
                "Content-Range: bytes 5-8/100\r\n",
                b"abcd".as_slice(),
            ),
            (
                "end past request",
                "Content-Range: bytes 0-99/100\r\n",
                &[0_u8; 100],
            ),
            (
                "oversized body",
                "Content-Range: bytes 0-3/100\r\n",
                &[7_u8; 64],
            ),
        ];

        for (label, hdr, body) in cases {
            let (url, server) = serve_once(hdr, body);
            let (public_client, allowed_origin_client) =
                build_audio_http_clients(Duration::from_secs(2));
            let shared = Arc::new(HttpSharedState {
                public_client,
                allowed_origin_client,
                allowed_origin: Some({
                    let u = reqwest::Url::parse(&url).unwrap();
                    format!(
                        "{}://{}:{}",
                        u.scheme(),
                        u.host_str().unwrap(),
                        u.port().unwrap()
                    )
                }),
                allow_loopback_for_tests: true,
                url_state: ParkingMutex::new(UrlState {
                    source: RefreshedUrl {
                        url,
                        user_agent: None,
                    },
                    refresh_cb: None,
                }),
                cache: ParkingMutex::new(ChunkCache::new()),
                cv: ParkingCondvar::new(),
                stop_flag: AtomicBool::new(false),
                adaptive_chunk_bytes: AtomicUsize::new(HTTP_CHUNK_SIZE),
                cooldown: rytm_core::request_policy::HostCooldown::new(),
            });
            let err = fetch_range_with_retry(&shared, 0, 15).expect_err(label);
            assert_eq!(err.kind(), ErrorKind::InvalidData, "{label}: {err}");
            let _ = server.join();
        }
    }

    #[test]
    fn full_body_read_derives_eof_from_buffer_and_ignores_stale_total_len() {
        let (public_client, allowed_origin_client) =
            build_audio_http_clients(Duration::from_secs(2));
        let full_data: Vec<u8> = (0u8..32).collect();
        let mut cache = ChunkCache::new();
        cache.set_full_body(full_data.clone());
        // Simulate a stale total_len larger than the installed full_body.
        cache.total_len = Some(1_024);

        let shared = Arc::new(HttpSharedState {
            public_client,
            allowed_origin_client,
            allowed_origin: None,
            allow_loopback_for_tests: true,
            url_state: ParkingMutex::new(UrlState {
                source: RefreshedUrl {
                    url: "http://127.0.0.1:1/unused.bin".into(),
                    user_agent: None,
                },
                refresh_cb: None,
            }),
            cache: ParkingMutex::new(cache),
            cv: ParkingCondvar::new(),
            stop_flag: AtomicBool::new(false),
            adaptive_chunk_bytes: AtomicUsize::new(HTTP_CHUNK_SIZE),
            cooldown: rytm_core::request_policy::HostCooldown::new(),
        });

        let mut src = HttpRangeMediaSource {
            shared,
            pos: 0,
            content_type: "audio/mpeg".into(),
        };
        let mut all = Vec::new();
        src.read_to_end(&mut all).expect("read full_body safely");
        assert_eq!(all, full_data);
        src.pos = 100;
        let mut extra = [0_u8; 8];
        assert_eq!(src.read(&mut extra).unwrap(), 0);
    }

    #[test]
    fn http_206_rejects_adaptive_subrequest_end_past_req_end() {
        use std::io::{Read as _, Write as _};
        use std::net::TcpListener;

        let body = vec![3_u8; 270_001];
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut req_buf = [0_u8; 1024];
                let _ = stream.read(&mut req_buf);
                let header = format!(
                    "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-270000/600000\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(&body);
            }
        });
        let url = format!("http://{addr}/adaptive.bin");
        let (public_client, allowed_origin_client) =
            build_audio_http_clients(Duration::from_secs(2));
        let shared = Arc::new(HttpSharedState {
            public_client,
            allowed_origin_client,
            allowed_origin: Some({
                let u = reqwest::Url::parse(&url).unwrap();
                format!(
                    "{}://{}:{}",
                    u.scheme(),
                    u.host_str().unwrap(),
                    u.port().unwrap()
                )
            }),
            allow_loopback_for_tests: true,
            url_state: ParkingMutex::new(UrlState {
                source: RefreshedUrl {
                    url,
                    user_agent: None,
                },
                refresh_cb: None,
            }),
            cache: ParkingMutex::new(ChunkCache::new()),
            cv: ParkingCondvar::new(),
            stop_flag: AtomicBool::new(false),
            adaptive_chunk_bytes: AtomicUsize::new(HTTP_MIN_ADAPTIVE_CHUNK_SIZE),
            cooldown: rytm_core::request_policy::HostCooldown::new(),
        });

        let err = fetch_range_with_retry(&shared, 0, 512_000).expect_err("subrequest overflow");
        assert_eq!(err.kind(), ErrorKind::InvalidData, "{err}");
        let _ = server.join();
    }

    #[test]
    fn concurrent_full_body_absorbs_stale_foreground_range_failure() {
        use std::io::{Read as _, Write as _};
        use std::net::TcpListener;

        let full_data: Vec<u8> = (0u8..48).collect();
        let (public_client, allowed_origin_client) =
            build_audio_http_clients(Duration::from_secs(2));
        let mut cache = ChunkCache::new();
        cache.total_len = Some(1024);

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let url = format!("http://{addr}/race.bin");
        let shared = Arc::new(HttpSharedState {
            public_client,
            allowed_origin_client,
            allowed_origin: Some({
                let u = reqwest::Url::parse(&url).unwrap();
                format!(
                    "{}://{}:{}",
                    u.scheme(),
                    u.host_str().unwrap(),
                    u.port().unwrap()
                )
            }),
            allow_loopback_for_tests: true,
            url_state: ParkingMutex::new(UrlState {
                source: RefreshedUrl {
                    url,
                    user_agent: None,
                },
                refresh_cb: None,
            }),
            cache: ParkingMutex::new(cache),
            cv: ParkingCondvar::new(),
            stop_flag: AtomicBool::new(false),
            adaptive_chunk_bytes: AtomicUsize::new(HTTP_CHUNK_SIZE),
            cooldown: rytm_core::request_policy::HostCooldown::new(),
        });

        for reply in [
            "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */48\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        ] {
            {
                let mut c = shared.cache.lock();
                c.full_body = None;
                c.chunks.clear();
                c.chunk_order.clear();
                c.total_cached_bytes = 0;
                c.total_len = Some(1024);
                c.stop = false;
            }
            shared.stop_flag.store(false, Ordering::Release);
            let listener_one = listener.try_clone().unwrap();
            let shared_srv = Arc::clone(&shared);
            let full_srv = full_data.clone();
            let server = std::thread::spawn(move || {
                if let Ok((mut stream, _)) = listener_one.accept() {
                    let mut req_buf = [0_u8; 1024];
                    let _ = stream.read(&mut req_buf);
                    shared_srv.cache.lock().set_full_body(full_srv);
                    let _ = stream.write_all(reply.as_bytes());
                }
            });
            let mut src = HttpRangeMediaSource {
                shared: Arc::clone(&shared),
                pos: 0,
                content_type: "audio/mpeg".into(),
            };
            let mut out = Vec::new();
            src.read_to_end(&mut out)
                .expect("stale range failure must defer to installed full_body");
            assert_eq!(out, full_data);
            let _ = server.join();
        }
    }
}
