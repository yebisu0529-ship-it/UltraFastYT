use std::{
    collections::{HashMap, VecDeque},
    net::{IpAddr, SocketAddr},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

use anyhow::{Result, bail, ensure};
use bytes::{Bytes, BytesMut};
use futures::AsyncReadExt;
use futures_util::future::BoxFuture;
use gpui::http_client::{AsyncBody, HttpClient, RedirectPolicy, RequestTimeout, Url};
use http::{HeaderMap, HeaderValue, Method, Request, Response, StatusCode, header};
use parking_lot::Mutex;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use tokio::{
    runtime::Handle,
    sync::{Semaphore, watch},
    task::AbortHandle,
};

const MAX_CACHE_BYTES: usize = 96 * 1024 * 1024;
const MAX_REQUEST_BYTES: usize = 64 * 1024 * 1024;
const MAX_ENCODED_RESPONSE_BYTES: usize = 16 * 1024 * 1024;
const MAX_CONCURRENT_EXTERNAL_FETCHES: usize = 8;
const MAX_ENTRIES: usize = 512;
static USER_AGENT: HeaderValue = HeaderValue::from_static(
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
);

struct SafePublicDnsResolver;

impl Resolve for SafePublicDnsResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let host = name.as_str().to_string();
        Box::pin(async move {
            let resolved: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), 0))
                .await
                .map_err(|err| Box::new(err) as Box<dyn std::error::Error + Send + Sync>)?
                .collect();
            if resolved.is_empty() {
                return Err(Box::new(std::io::Error::new(
                    std::io::ErrorKind::AddrNotAvailable,
                    format!("no addresses resolved for `{host}`"),
                ))
                    as Box<dyn std::error::Error + Send + Sync>);
            }
            if resolved
                .iter()
                .any(|addr| !rytm_core::is_global_public_ip(addr.ip()))
            {
                return Err(Box::new(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    format!("blocked host `{host}` resolving to private or local address"),
                ))
                    as Box<dyn std::error::Error + Send + Sync>);
            }
            let iter: Addrs = Box::new(resolved.into_iter());
            Ok(iter)
        })
    }
}

#[derive(Clone)]
struct CachedImage {
    headers: HeaderMap,
    bytes: Bytes,
}

struct ImageCache {
    entries: VecDeque<(Url, CachedImage)>,
    bytes: usize,
    max_bytes: usize,
    max_entries: usize,
}

impl ImageCache {
    fn new(max_bytes: usize, max_entries: usize) -> Self {
        Self {
            entries: VecDeque::new(),
            bytes: 0,
            max_bytes,
            max_entries,
        }
    }

    fn get(&mut self, key: &Url) -> Option<CachedImage> {
        let index = self.entries.iter().position(|(url, _)| url == key)?;
        let entry = self.entries.remove(index)?;
        let image = entry.1.clone();
        self.entries.push_back(entry);
        Some(image)
    }

    fn insert(&mut self, key: Url, image: CachedImage) {
        let len = image.bytes.len();
        if len > self.max_bytes || self.max_entries == 0 {
            return;
        }
        if let Some(index) = self.entries.iter().position(|(url, _)| url == &key) {
            self.bytes -= self.entries.remove(index).unwrap().1.bytes.len();
        }
        while self.bytes + len > self.max_bytes || self.entries.len() >= self.max_entries {
            self.bytes -= self.entries.pop_front().unwrap().1.bytes.len();
        }
        self.bytes += len;
        self.entries.push_back((key, image));
    }
}

#[derive(Clone)]
struct SharedResponse {
    status: StatusCode,
    version: http::Version,
    headers: HeaderMap,
    bytes: Bytes,
}

type SingleflightKey = (Url, Duration);
type SingleflightOutcome = std::result::Result<SharedResponse, String>;

struct SingleflightEntry {
    tx: watch::Sender<Option<SingleflightOutcome>>,
    waiters: AtomicUsize,
    abort: Mutex<Option<AbortHandle>>,
}

type SingleflightMap = HashMap<SingleflightKey, Arc<SingleflightEntry>>;

struct SingleflightGuard {
    in_flight: Arc<Mutex<SingleflightMap>>,
    key: SingleflightKey,
    entry: Arc<SingleflightEntry>,
    completed: bool,
}

impl SingleflightGuard {
    fn complete(mut self, outcome: SingleflightOutcome) {
        {
            let mut in_flight = self.in_flight.lock();
            if in_flight
                .get(&self.key)
                .is_some_and(|existing| Arc::ptr_eq(existing, &self.entry))
            {
                in_flight.remove(&self.key);
            }
        }
        self.completed = true;
        self.entry.tx.send_replace(Some(outcome));
    }
}

impl Drop for SingleflightGuard {
    fn drop(&mut self) {
        if self.completed {
            return;
        }
        {
            let mut in_flight = self.in_flight.lock();
            if in_flight
                .get(&self.key)
                .is_some_and(|existing| Arc::ptr_eq(existing, &self.entry))
            {
                in_flight.remove(&self.key);
            }
        }
        self.entry
            .tx
            .send_replace(Some(Err("singleflight leader cancelled".to_string())));
    }
}

struct SingleflightWaiter {
    in_flight: Arc<Mutex<SingleflightMap>>,
    key: SingleflightKey,
    entry: Arc<SingleflightEntry>,
    done: bool,
}

impl Drop for SingleflightWaiter {
    fn drop(&mut self) {
        let abort = {
            let mut in_flight = self.in_flight.lock();
            if self.entry.waiters.fetch_sub(1, Ordering::AcqRel) == 1 {
                if in_flight
                    .get(&self.key)
                    .is_some_and(|existing| Arc::ptr_eq(existing, &self.entry))
                {
                    in_flight.remove(&self.key);
                }
                if !self.done {
                    self.entry.abort.lock().take()
                } else {
                    None
                }
            } else {
                None
            }
        };
        if let Some(handle) = abort {
            handle.abort();
        }
    }
}

struct AbortOnDrop<T>(tokio::task::JoinHandle<T>);

impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

struct CancelOnDrop(Arc<AtomicBool>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

fn response_from_cached_image(image: CachedImage) -> Response<AsyncBody> {
    let mut res = Response::new(image.bytes.into());
    *res.headers_mut() = image.headers;
    res
}

fn response_from_shared_response(shared: SharedResponse) -> Response<AsyncBody> {
    let mut res = Response::new(shared.bytes.into());
    *res.status_mut() = shared.status;
    *res.headers_mut() = shared.headers;
    *res.version_mut() = shared.version;
    res
}

#[derive(Clone)]
pub struct RytmHttpClient {
    runtime: Handle,
    external_http: reqwest::Client,
    external_no_redirects: reqwest::Client,
    local_http: reqwest::Client,
    allowed_local_origin: Option<String>,
    cache: Arc<Mutex<ImageCache>>,
    in_flight: Arc<Mutex<SingleflightMap>>,
    disk_cache: Option<Arc<rytm_db::ArtworkCache>>,
    fetch_semaphore: Arc<Semaphore>,
    #[cfg(test)]
    allow_loopback_external_for_test: bool,
}

impl RytmHttpClient {
    pub fn new(runtime: Handle, local_base_url: &str) -> Result<Self> {
        Self::with_disk_cache(runtime, local_base_url, None)
    }

    pub fn with_disk_cache(
        runtime: Handle,
        local_base_url: &str,
        disk_cache: Option<Arc<rytm_db::ArtworkCache>>,
    ) -> Result<Self> {
        let allowed_local_origin = parse_local_origin(local_base_url);
        let external_http = Self::upstream_client()?;
        let external_no_redirects = client_builder()
            .dns_resolver(Arc::new(SafePublicDnsResolver))
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        let local_http = client_builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        Ok(Self {
            runtime,
            external_http,
            external_no_redirects,
            local_http,
            allowed_local_origin,
            cache: Arc::new(Mutex::new(ImageCache::new(MAX_CACHE_BYTES, MAX_ENTRIES))),
            in_flight: Arc::new(Mutex::new(HashMap::new())),
            disk_cache,
            fetch_semaphore: Arc::new(Semaphore::new(MAX_CONCURRENT_EXTERNAL_FETCHES)),
            #[cfg(test)]
            allow_loopback_external_for_test: false,
        })
    }

    #[cfg(test)]
    fn new_for_external_test(runtime: Handle) -> Result<Self> {
        Self::new_for_external_test_with_disk_cache(runtime, None)
    }

    #[cfg(test)]
    fn new_for_external_test_with_disk_cache(
        runtime: Handle,
        disk_cache: Option<Arc<rytm_db::ArtworkCache>>,
    ) -> Result<Self> {
        let external_http = client_builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        let external_no_redirects = client_builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        let local_http = client_builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        Ok(Self {
            runtime,
            external_http,
            external_no_redirects,
            local_http,
            allowed_local_origin: None,
            cache: Arc::new(Mutex::new(ImageCache::new(MAX_CACHE_BYTES, MAX_ENTRIES))),
            in_flight: Arc::new(Mutex::new(HashMap::new())),
            disk_cache,
            fetch_semaphore: Arc::new(Semaphore::new(MAX_CONCURRENT_EXTERNAL_FETCHES)),
            allow_loopback_external_for_test: true,
        })
    }

    pub fn upstream_client() -> Result<reqwest::Client> {
        Ok(client_builder()
            .dns_resolver(Arc::new(SafePublicDnsResolver))
            .redirect(redirect_policy(10))
            .build()?)
    }

    fn is_bound_local(&self, url: &Url) -> bool {
        url.scheme() == "http"
            && self
                .allowed_local_origin
                .as_deref()
                .is_some_and(|allowed| allowed == url.origin().ascii_serialization())
    }

    async fn fetch(&self, request: Request<AsyncBody>) -> Result<Response<AsyncBody>> {
        let (parts, body) = request.into_parts();
        let url = Url::parse(&parts.uri.to_string())?;
        let is_local_origin = self.is_bound_local(&url);
        if !is_local_origin {
            #[cfg(not(test))]
            validate_external_url(&url)?;
            #[cfg(test)]
            if !self.allow_loopback_external_for_test {
                validate_external_url(&url)?;
            }
        }
        let redirects = parts
            .extensions
            .get::<RedirectPolicy>()
            .cloned()
            .unwrap_or_default();
        let timeout = parts
            .extensions
            .get::<RequestTimeout>()
            .map_or(Duration::from_secs(30), |t| t.0);
        let request_body = !matches!(&body.0, gpui::http_client::Inner::Empty);
        let cacheable = parts.method == Method::GET
            && !request_body
            && parts.headers.is_empty()
            && redirects == RedirectPolicy::FollowAll
            && !is_local_origin;
        if cacheable {
            if let Some(image) = self.cache.lock().get(&url) {
                return Ok(response_from_cached_image(image));
            }
            let key = (url.clone(), timeout);
            let (mut rx, mut waiter) = {
                let mut in_flight = self.in_flight.lock();
                if let Some(entry) = in_flight.get(&key) {
                    entry.waiters.fetch_add(1, Ordering::AcqRel);
                    let rx = entry.tx.subscribe();
                    let waiter = SingleflightWaiter {
                        in_flight: Arc::clone(&self.in_flight),
                        key,
                        entry: Arc::clone(entry),
                        done: false,
                    };
                    (rx, waiter)
                } else {
                    let (tx, _) = watch::channel(None);
                    let entry = Arc::new(SingleflightEntry {
                        tx,
                        waiters: AtomicUsize::new(1),
                        abort: Mutex::new(None),
                    });
                    in_flight.insert(key.clone(), Arc::clone(&entry));
                    let rx = entry.tx.subscribe();
                    let guard = SingleflightGuard {
                        in_flight: Arc::clone(&self.in_flight),
                        key: key.clone(),
                        entry: Arc::clone(&entry),
                        completed: false,
                    };
                    let leader_client = self.clone();
                    let leader_url = url.clone();
                    let leader_method = parts.method;
                    let leader_headers = parts.headers;
                    let handle = self.runtime.spawn(async move {
                        if let Some(image) = leader_client.cache.lock().get(&leader_url) {
                            guard.complete(Ok(SharedResponse {
                                status: StatusCode::OK,
                                version: http::Version::HTTP_11,
                                headers: image.headers,
                                bytes: image.bytes,
                            }));
                            return;
                        }
                        let result = leader_client
                            .fetch_uncached(
                                &leader_url,
                                leader_method,
                                leader_headers,
                                body,
                                request_body,
                                is_local_origin,
                                redirects,
                                timeout,
                                true,
                            )
                            .await;
                        match result {
                            Ok((status, version, headers, bytes)) => {
                                guard.complete(Ok(SharedResponse {
                                    status,
                                    version,
                                    headers,
                                    bytes,
                                }));
                            }
                            Err(err) => {
                                guard.complete(Err(err.to_string()));
                            }
                        }
                    });
                    *entry.abort.lock() = Some(handle.abort_handle());
                    let waiter = SingleflightWaiter {
                        in_flight: Arc::clone(&self.in_flight),
                        key,
                        entry,
                        done: false,
                    };
                    (rx, waiter)
                }
            };
            let outcome = match rx.wait_for(|v| v.is_some()).await {
                Ok(val) => val
                    .as_ref()
                    .cloned()
                    .unwrap_or_else(|| Err("singleflight leader missing result".to_string())),
                Err(_) => Err("singleflight leader cancelled".to_string()),
            };
            waiter.done = true;
            return match outcome {
                Ok(shared) => Ok(response_from_shared_response(shared)),
                Err(msg) => bail!("{msg}"),
            };
        }

        let (status, version, headers, bytes) = self
            .fetch_uncached(
                &url,
                parts.method,
                parts.headers,
                body,
                request_body,
                is_local_origin,
                redirects,
                timeout,
                false,
            )
            .await?;
        let mut out = Response::new(bytes.into());
        *out.status_mut() = status;
        *out.headers_mut() = headers;
        *out.version_mut() = version;
        Ok(out)
    }

    #[allow(clippy::too_many_arguments)]
    async fn fetch_uncached(
        &self,
        url: &Url,
        method: Method,
        req_headers: HeaderMap,
        body: AsyncBody,
        request_body: bool,
        is_local_origin: bool,
        redirects: RedirectPolicy,
        timeout: Duration,
        cacheable: bool,
    ) -> Result<(StatusCode, http::Version, HeaderMap, Bytes)> {
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let _cancel_guard = CancelOnDrop(Arc::clone(&cancel_flag));
        let mut permit = if !is_local_origin {
            Some(
                Arc::clone(&self.fetch_semaphore)
                    .acquire_owned()
                    .await
                    .map_err(|_| anyhow::anyhow!("GPUI HTTP fetch semaphore closed"))?,
            )
        } else {
            None
        };

        if cacheable && let Some(disk) = self.disk_cache.clone() {
            let url_key = url.to_string();
            let cancel_disk = Arc::clone(&cancel_flag);
            let disk_permit = permit.take();
            if let Ok((disk_hit, returned_permit)) = self
                .runtime
                .spawn_blocking(move || {
                    if cancel_disk.load(Ordering::Acquire) {
                        return (None, disk_permit);
                    }
                    let Some((seen_seq, content_type, raw_bytes)) = disk.get_with_seq(&url_key)
                    else {
                        return (None, disk_permit);
                    };
                    let mut hit_headers = HeaderMap::new();
                    let valid = HeaderValue::from_str(&content_type).ok().and_then(|ct| {
                        hit_headers.insert(header::CONTENT_TYPE, ct);
                        validate_and_sanitize_image_bytes(Bytes::from(raw_bytes), &mut hit_headers)
                            .ok()
                            .map(|validated| (hit_headers, validated))
                    });
                    if valid.is_none() {
                        disk.invalidate_if_seq(&url_key, seen_seq);
                    }
                    (valid, disk_permit)
                })
                .await
            {
                permit = returned_permit;
                if let Some((hit_headers, shared_bytes)) = disk_hit {
                    self.cache.lock().insert(
                        url.clone(),
                        CachedImage {
                            headers: hit_headers.clone(),
                            bytes: shared_bytes.clone(),
                        },
                    );
                    return Ok((
                        StatusCode::OK,
                        http::Version::HTTP_11,
                        hit_headers,
                        shared_bytes,
                    ));
                }
            }
        }

        let mut request = reqwest::Request::new(method, url.clone());
        *request.headers_mut() = req_headers;
        *request.timeout_mut() = Some(timeout);
        if request_body {
            let mut bytes = Vec::new();
            body.take(MAX_REQUEST_BYTES as u64 + 1)
                .read_to_end(&mut bytes)
                .await?;
            ensure!(
                bytes.len() <= MAX_REQUEST_BYTES,
                "GPUI HTTP request exceeds 64 MiB"
            );
            *request.body_mut() = Some(bytes.into());
        }
        let client = if is_local_origin {
            &self.local_http
        } else if redirects == RedirectPolicy::FollowAll {
            &self.external_http
        } else {
            &self.external_no_redirects
        };
        let response = client.execute(request).await?;
        let status = response.status();
        let version = response.version();
        let mut headers = response.headers().clone();
        let can_store = cacheable
            && status == StatusCode::OK
            && !headers.get_all(header::CACHE_CONTROL).iter().any(|value| {
                value.to_str().is_ok_and(|text| {
                    ["no-store", "no-cache", "private"]
                        .iter()
                        .any(|directive| text.to_ascii_lowercase().contains(directive))
                })
            });
        let max_response_bytes = if is_local_origin {
            MAX_CACHE_BYTES
        } else {
            MAX_ENCODED_RESPONSE_BYTES
        };
        let mut bytes = read_response(response, max_response_bytes).await?;
        if !is_local_origin && status.is_success() {
            let cancel_decode = Arc::clone(&cancel_flag);
            let decode_permit = permit.take();
            let (sanitized, updated_headers) = tokio::task::spawn_blocking(move || {
                let _permit = decode_permit;
                if cancel_decode.load(Ordering::Acquire) {
                    anyhow::bail!("GPUI HTTP decode cancelled");
                }
                let bytes = validate_and_sanitize_image_bytes(bytes, &mut headers)?;
                Ok::<_, anyhow::Error>((bytes, headers))
            })
            .await??;
            bytes = sanitized;
            headers = updated_headers;
        }
        if can_store {
            if let Some(disk) = self.disk_cache.clone() {
                let url_key = url.to_string();
                let content_type = headers
                    .get(header::CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("application/octet-stream")
                    .to_string();
                let bytes_for_disk = bytes.clone();
                self.runtime.spawn_blocking(move || {
                    disk.put(&url_key, &content_type, &bytes_for_disk);
                });
            }
            self.cache.lock().insert(
                url.clone(),
                CachedImage {
                    headers: headers.clone(),
                    bytes: bytes.clone(),
                },
            );
        }
        Ok((status, version, headers, bytes))
    }
}

fn parse_local_origin(raw: &str) -> Option<String> {
    let url = Url::parse(raw.trim()).ok()?;
    if url.scheme() != "http"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_none()
    {
        return None;
    }
    match url.host() {
        Some(url::Host::Domain("localhost")) => Some(url.origin().ascii_serialization()),
        Some(url::Host::Ipv4(ip)) if ip.is_loopback() => Some(url.origin().ascii_serialization()),
        Some(url::Host::Ipv6(ip)) if ip.to_canonical().is_loopback() => {
            Some(url.origin().ascii_serialization())
        }
        _ => None,
    }
}

fn redirect_policy(limit: usize) -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() > limit {
            return attempt.error("too many redirects");
        }
        if let Err(error) = validate_external_url(attempt.url()) {
            return attempt.error(error.to_string());
        }
        attempt.follow()
    })
}

async fn read_response(mut response: reqwest::Response, max_bytes: usize) -> Result<Bytes> {
    if let Some(content_length) = response.content_length() {
        ensure!(
            content_length <= max_bytes as u64,
            "GPUI HTTP response Content-Length {content_length} exceeds {max_bytes} bytes"
        );
    }
    let mut bytes = BytesMut::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(
            bytes.len() + chunk.len() <= max_bytes,
            "GPUI HTTP response exceeds {max_bytes} bytes"
        );
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes.freeze())
}

const MAX_SVG_BYTES: usize = 2 * 1024 * 1024;
const MAX_SVG_DIM: f64 = 2048.0;
const MAX_SVG_AREA: f64 = 2_000_000.0;
const MAX_SVG_DEPTH: usize = 32;
const MAX_SVG_NODES: usize = 4_096;
const MAX_SVG_ISOLATED_LAYERS: usize = 16;

struct SvgTreeBudget {
    nodes: usize,
    isolated_layers: usize,
}

fn validate_svg_paint(paint: &resvg::usvg::Paint) -> Result<()> {
    if matches!(paint, resvg::usvg::Paint::Pattern(_)) {
        bail!("SVG pattern paints are not allowed");
    }
    Ok(())
}

fn resvg_max_filter_bbox(width: u32, height: u32) -> resvg::tiny_skia::IntRect {
    resvg::tiny_skia::IntRect::from_xywh(
        i32::try_from(width).unwrap_or(i32::MAX).saturating_mul(-2),
        i32::try_from(height).unwrap_or(i32::MAX).saturating_mul(-2),
        width.saturating_mul(5),
        height.saturating_mul(5),
    )
    .unwrap_or_else(|| {
        resvg::tiny_skia::IntRect::from_ltrb(i32::MIN / 2, i32::MIN / 2, i32::MAX / 2, i32::MAX / 2)
            .unwrap()
    })
}

fn fit_to_int_rect(
    r: resvg::tiny_skia::IntRect,
    bounds: resvg::tiny_skia::IntRect,
) -> Option<resvg::tiny_skia::IntRect> {
    resvg::tiny_skia::IntRect::from_ltrb(
        r.left().max(bounds.left()),
        r.top().max(bounds.top()),
        r.right().min(bounds.right()),
        r.bottom().min(bounds.bottom()),
    )
}

fn validate_svg_clip_children(
    parent: &resvg::usvg::Group,
    transform: resvg::tiny_skia::Transform,
    depth: usize,
    budget: &mut SvgTreeBudget,
) -> Result<()> {
    ensure!(
        depth <= MAX_SVG_DEPTH,
        "SVG clipPath nesting exceeds safe depth"
    );
    for node in parent.children() {
        budget.nodes += 1;
        ensure!(
            budget.nodes <= MAX_SVG_NODES,
            "SVG node count exceeds {MAX_SVG_NODES}"
        );
        match node {
            resvg::usvg::Node::Path(path) => {
                if let Some(fill) = path.fill() {
                    validate_svg_paint(fill.paint())?;
                }
                if let Some(stroke) = path.stroke() {
                    validate_svg_paint(stroke.paint())?;
                }
            }
            resvg::usvg::Node::Text(text) => {
                validate_svg_clip_children(text.flattened(), transform, depth + 1, budget)?;
            }
            resvg::usvg::Node::Group(group) => {
                let next_transform = transform.pre_concat(group.transform());
                if let Some(child_clip) = group.clip_path() {
                    // Mirror resvg::clip::clip_group: allocates a full pixmap before clipping.
                    budget.isolated_layers += 1;
                    ensure!(
                        budget.isolated_layers <= MAX_SVG_ISOLATED_LAYERS,
                        "SVG isolated layer count exceeds {MAX_SVG_ISOLATED_LAYERS}"
                    );
                    validate_svg_clip_children(group, next_transform, depth + 1, budget)?;
                    validate_svg_clip_path(child_clip, next_transform, depth + 1, budget)?;
                } else {
                    validate_svg_clip_children(group, next_transform, depth + 1, budget)?;
                }
            }
            resvg::usvg::Node::Image(_) => {
                bail!("embedded SVG images are not allowed");
            }
        }
    }
    Ok(())
}

fn validate_svg_clip_path(
    clip: &resvg::usvg::ClipPath,
    transform: resvg::tiny_skia::Transform,
    depth: usize,
    budget: &mut SvgTreeBudget,
) -> Result<()> {
    ensure!(
        depth <= MAX_SVG_DEPTH,
        "SVG clipPath nesting exceeds safe depth"
    );
    budget.isolated_layers += 1;
    ensure!(
        budget.isolated_layers <= MAX_SVG_ISOLATED_LAYERS,
        "SVG isolated layer count exceeds {MAX_SVG_ISOLATED_LAYERS}"
    );
    validate_svg_clip_children(
        clip.root(),
        transform.pre_concat(clip.transform()),
        depth + 1,
        budget,
    )?;
    if let Some(nested) = clip.clip_path() {
        validate_svg_clip_path(nested, transform, depth + 1, budget)?;
    }
    Ok(())
}

fn validate_svg_mask(
    mask: &resvg::usvg::Mask,
    transform: resvg::tiny_skia::Transform,
    max_bbox: resvg::tiny_skia::IntRect,
    depth: usize,
    budget: &mut SvgTreeBudget,
) -> Result<()> {
    ensure!(
        depth <= MAX_SVG_DEPTH,
        "SVG mask nesting exceeds safe depth"
    );
    if mask.root().children().is_empty() {
        return Ok(());
    }
    budget.isolated_layers += 1;
    ensure!(
        budget.isolated_layers <= MAX_SVG_ISOLATED_LAYERS,
        "SVG isolated layer count exceeds {MAX_SVG_ISOLATED_LAYERS}"
    );
    validate_svg_group(mask.root(), transform, max_bbox, depth + 1, budget)?;
    if let Some(nested) = mask.mask() {
        validate_svg_mask(nested, transform, max_bbox, depth + 1, budget)?;
    }
    Ok(())
}

fn validate_svg_group(
    group: &resvg::usvg::Group,
    transform: resvg::tiny_skia::Transform,
    max_bbox: resvg::tiny_skia::IntRect,
    depth: usize,
    budget: &mut SvgTreeBudget,
) -> Result<()> {
    ensure!(
        depth <= MAX_SVG_DEPTH,
        "SVG group nesting exceeds safe depth"
    );
    ensure!(group.filters().is_empty(), "SVG filters are not allowed");

    let next_transform = transform.pre_concat(group.transform());
    let active_transform = if group.should_isolate() {
        budget.isolated_layers += 1;
        ensure!(
            budget.isolated_layers <= MAX_SVG_ISOLATED_LAYERS,
            "SVG isolated layer count exceeds {MAX_SVG_ISOLATED_LAYERS}"
        );
        let Some(bbox) = group.layer_bounding_box().transform(next_transform) else {
            bail!("SVG isolated layer has unrepresentable bounds");
        };
        ensure!(
            bbox.x().is_finite()
                && bbox.y().is_finite()
                && bbox.width().is_finite()
                && bbox.height().is_finite(),
            "SVG isolated layer has non-finite bounds"
        );
        let x = i32::try_from(bbox.x().floor() as i64)
            .ok()
            .and_then(|v| v.checked_sub(2))
            .ok_or_else(|| anyhow::anyhow!("SVG isolated layer x bound out of range"))?;
        let y = i32::try_from(bbox.y().floor() as i64)
            .ok()
            .and_then(|v| v.checked_sub(2))
            .ok_or_else(|| anyhow::anyhow!("SVG isolated layer y bound out of range"))?;
        let w_u32 = u32::try_from(bbox.width().ceil() as i64)
            .ok()
            .and_then(|v| v.checked_add(4))
            .ok_or_else(|| anyhow::anyhow!("SVG isolated layer width out of range"))?;
        let h_u32 = u32::try_from(bbox.height().ceil() as i64)
            .ok()
            .and_then(|v| v.checked_add(4))
            .ok_or_else(|| anyhow::anyhow!("SVG isolated layer height out of range"))?;
        let raw_ibbox = resvg::tiny_skia::IntRect::from_xywh(x, y, w_u32, h_u32)
            .ok_or_else(|| anyhow::anyhow!("SVG isolated layer integer bounds overflow"))?;
        let Some(ibbox) = fit_to_int_rect(raw_ibbox, max_bbox) else {
            // Mirror resvg::render_layer: out-of-bounds isolated layers return before allocation.
            return Ok(());
        };
        let layer_w = ibbox.width();
        let layer_h = ibbox.height();
        ensure!(
            layer_w <= MAX_SVG_DIM as u32
                && layer_h <= MAX_SVG_DIM as u32
                && u64::from(layer_w).saturating_mul(u64::from(layer_h)) <= MAX_SVG_AREA as u64,
            "SVG isolated layer dimensions {layer_w}x{layer_h} exceed safe bounds"
        );
        let mut dx = bbox.x();
        let mut dy = bbox.y();
        dx -= bbox.x() - ibbox.x() as f32;
        dy -= bbox.y() - ibbox.y() as f32;
        resvg::tiny_skia::Transform::from_translate(-dx, -dy).pre_concat(next_transform)
    } else {
        next_transform
    };

    if let Some(clip) = group.clip_path() {
        validate_svg_clip_path(clip, active_transform, depth + 1, budget)?;
    }
    if let Some(mask) = group.mask() {
        validate_svg_mask(mask, active_transform, max_bbox, depth + 1, budget)?;
    }

    for node in group.children() {
        budget.nodes += 1;
        ensure!(
            budget.nodes <= MAX_SVG_NODES,
            "SVG node count exceeds {MAX_SVG_NODES}"
        );
        match node {
            resvg::usvg::Node::Group(child) => {
                validate_svg_group(child, active_transform, max_bbox, depth + 1, budget)?;
            }
            resvg::usvg::Node::Path(path) => {
                if let Some(fill) = path.fill() {
                    validate_svg_paint(fill.paint())?;
                }
                if let Some(stroke) = path.stroke() {
                    validate_svg_paint(stroke.paint())?;
                }
            }
            resvg::usvg::Node::Image(_) => {
                bail!("embedded SVG images are not allowed");
            }
            resvg::usvg::Node::Text(text) => {
                validate_svg_group(
                    text.flattened(),
                    active_transform,
                    max_bbox,
                    depth + 1,
                    budget,
                )?;
            }
        }
    }
    Ok(())
}

fn sanitize_svg_to_png(bytes: &[u8]) -> Result<Vec<u8>> {
    ensure!(!bytes.is_empty(), "empty SVG payload");
    ensure!(
        bytes.len() <= MAX_SVG_BYTES,
        "SVG payload {} bytes exceeds {} bytes",
        bytes.len(),
        MAX_SVG_BYTES
    );
    ensure!(
        !(bytes.len() >= 2 && bytes[0] == 0x1f && bytes[1] == 0x8b),
        "compressed SVGZ payload is not allowed"
    );
    let options = resvg::usvg::Options {
        image_href_resolver: resvg::usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..Default::default()
    };
    let tree = resvg::usvg::Tree::from_data(bytes, &options)
        .map_err(|err| anyhow::anyhow!("invalid SVG payload: {err}"))?;
    let size = tree.size();
    let w = f64::from(size.width());
    let h = f64::from(size.height());
    ensure!(
        w.is_finite()
            && h.is_finite()
            && w > 0.0
            && h > 0.0
            && w <= MAX_SVG_DIM
            && h <= MAX_SVG_DIM
            && w * h <= MAX_SVG_AREA,
        "SVG dimensions {w}x{h} exceed safe bounds"
    );
    let px_w = (size.width().ceil() as u32).clamp(1, MAX_SVG_DIM as u32);
    let px_h = (size.height().ceil() as u32).clamp(1, MAX_SVG_DIM as u32);
    ensure!(
        u64::from(px_w).saturating_mul(u64::from(px_h)) <= MAX_SVG_AREA as u64,
        "SVG raster dimensions {px_w}x{px_h} exceed safe pixel area"
    );

    let mut budget = SvgTreeBudget {
        nodes: 0,
        isolated_layers: 0,
    };
    validate_svg_group(
        tree.root(),
        resvg::tiny_skia::Transform::default(),
        resvg_max_filter_bbox(px_w, px_h),
        0,
        &mut budget,
    )?;

    let mut pixmap = resvg::tiny_skia::Pixmap::new(px_w, px_h)
        .ok_or_else(|| anyhow::anyhow!("failed to allocate SVG pixmap ({px_w}x{px_h})"))?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::default(),
        &mut pixmap.as_mut(),
    );

    let mut rgba_bytes = Vec::with_capacity(pixmap.pixels().len() * 4);
    for pixel in pixmap.pixels() {
        let c = pixel.demultiply();
        rgba_bytes.extend_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
    }
    let rgba = image::RgbaImage::from_raw(px_w, px_h, rgba_bytes)
        .ok_or_else(|| anyhow::anyhow!("invalid rasterized SVG pixel buffer"))?;
    encode_rgba_fast_png(&rgba)
}

fn encode_rgba_fast_png(rgba: &image::RgbaImage) -> Result<Vec<u8>> {
    let mut sanitized = Vec::new();
    rgba.write_with_encoder(image::codecs::png::PngEncoder::new_with_quality(
        &mut sanitized,
        image::codecs::png::CompressionType::Fast,
        image::codecs::png::FilterType::Adaptive,
    ))?;
    Ok(sanitized)
}

fn finish_sanitized_png(headers: &mut HeaderMap, sanitized: Vec<u8>) -> Bytes {
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("image/png"));
    if let Ok(len_val) = HeaderValue::from_str(&sanitized.len().to_string()) {
        headers.insert(header::CONTENT_LENGTH, len_val);
    }
    Bytes::from(sanitized)
}

fn is_potentially_animated_raster(bytes: &[u8]) -> bool {
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return true;
    }
    // Animated WebP carries an `ANIM` or `ANMF` RIFF chunk.
    if bytes.len() >= 12
        && &bytes[0..4] == b"RIFF"
        && &bytes[8..12] == b"WEBP"
        && (bytes.windows(4).any(|w| w == b"ANIM") || bytes.windows(4).any(|w| w == b"ANMF"))
    {
        return true;
    }
    // Animated PNG (APNG) carries an `acTL` chunk before `IDAT`.
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") && bytes.windows(4).any(|w| w == b"acTL") {
        return true;
    }
    false
}

/// Pre-validate external raster image responses against dimension/allocation
/// bounds and collapse potentially animated rasters (GIF/APNG/animated WebP)
/// to a single-frame PNG before GPUI's decoder sees them.
///
/// External SVG payloads are parsed and rasterized to bounded PNGs from the
/// validated `usvg::Tree` so GPUI never reparses untrusted external SVG bytes;
/// unrecognized non-image payloads are rejected.
pub fn validate_and_sanitize_image_bytes(bytes: Bytes, headers: &mut HeaderMap) -> Result<Bytes> {
    ensure!(!bytes.is_empty(), "empty external image response");
    if image::guess_format(&bytes).is_ok() {
        let rgba = crate::image_hq::decode_bounded_rgba(
            &bytes,
            crate::image_hq::DEFAULT_MAX_IMAGE_DIM,
            crate::image_hq::DEFAULT_MAX_IMAGE_DIM,
            crate::image_hq::DEFAULT_MAX_DECODED_BYTES,
        )
        .map_err(anyhow::Error::msg)?;
        if is_potentially_animated_raster(&bytes) {
            let sanitized = encode_rgba_fast_png(&rgba)?;
            return Ok(finish_sanitized_png(headers, sanitized));
        }
        return Ok(bytes);
    }

    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok());
    let is_image_content_type = content_type.is_some_and(|ct| {
        let lower = ct.to_ascii_lowercase();
        lower.starts_with("image/") && !lower.contains("svg")
    });
    if is_image_content_type {
        bail!("image content-type with unrecognized or corrupt image payload");
    }

    let sanitized = sanitize_svg_to_png(&bytes)?;
    Ok(finish_sanitized_png(headers, sanitized))
}

impl HttpClient for RytmHttpClient {
    fn user_agent(&self) -> Option<&HeaderValue> {
        Some(&USER_AGENT)
    }
    fn proxy(&self) -> Option<&Url> {
        None
    }

    fn send(&self, request: Request<AsyncBody>) -> BoxFuture<'static, Result<Response<AsyncBody>>> {
        let client = self.clone();
        let mut task = AbortOnDrop(
            self.runtime
                .spawn(async move { client.fetch(request).await }),
        );
        Box::pin(async move { (&mut task.0).await? })
    }
}

fn client_builder() -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(30))
        .pool_idle_timeout(Duration::from_secs(90))
        .pool_max_idle_per_host(16)
        .tcp_nodelay(true)
        .tcp_keepalive(Duration::from_secs(15))
        .user_agent(USER_AGENT.clone())
        .no_proxy()
}

fn host_is_local_name(domain: &str) -> bool {
    let lower = domain.trim_end_matches('.').to_ascii_lowercase();
    lower == "localhost" || lower.ends_with(".localhost") || lower.ends_with(".local")
}

pub(crate) fn validate_external_url(url: &Url) -> Result<()> {
    ensure!(
        url.scheme() == "https"
            && url.host().is_some()
            && url.username().is_empty()
            && url.password().is_none(),
        "GPUI external HTTP permits credential-free HTTPS URLs only"
    );
    match url.host() {
        Some(url::Host::Ipv4(ip)) => {
            ensure!(
                rytm_core::is_global_public_ip(IpAddr::V4(ip)),
                "blocked non-public IPv4 address"
            );
        }
        Some(url::Host::Ipv6(ip)) => {
            ensure!(
                rytm_core::is_global_public_ip(IpAddr::V6(ip)),
                "blocked non-public IPv6 address"
            );
        }
        Some(url::Host::Domain(domain)) => {
            ensure!(!host_is_local_name(domain), "blocked local hostname");
        }
        None => bail!("missing host"),
    }
    Ok(())
}

pub(crate) fn image_url(raw: &str) -> Option<String> {
    let url = Url::parse(raw).ok()?;
    validate_external_url(&url).ok()?;
    Some(url.into())
}

fn is_google_cover_host(host: &str) -> bool {
    let lower = host.to_ascii_lowercase();
    lower == "yt3.ggpht.com"
        || lower == "googleusercontent.com"
        || lower.ends_with(".googleusercontent.com")
}

fn rewrite_google_size_token(url: &mut Url, new_token: &str) {
    if url.query().is_some() {
        return;
    }
    let path = url.path().to_owned();
    let Some(slash_idx) = path.rfind('/') else {
        return;
    };
    let last_seg = &path[slash_idx + 1..];
    let Some(eq_idx) = last_seg.find('=') else {
        return;
    };
    if eq_idx == 0 {
        return;
    }
    let token_body = &last_seg[eq_idx + 1..];
    let is_size_token = (token_body.starts_with('w') || token_body.starts_with('s'))
        && token_body.as_bytes().get(1).is_some_and(u8::is_ascii_digit);
    if !is_size_token {
        return;
    }
    let prefix = &path[..slash_idx + 1 + eq_idx];
    url.set_path(&format!("{prefix}{new_token}"));
}

fn rewrite_ytimg_variant(url: &mut Url, from_variants: &[&str], to_variant: &str) {
    if url.query().is_some()
        || !url
            .host_str()
            .is_some_and(|h| h.eq_ignore_ascii_case("i.ytimg.com"))
    {
        return;
    }
    let Some(segments) = url.path_segments() else {
        return;
    };
    let parts: Vec<&str> = segments.collect();
    if parts.len() == 3 && parts[0] == "vi" && from_variants.contains(&parts[2]) {
        url.set_path(&format!("/vi/{}/{to_variant}", parts[1]));
    }
}

/// Downsize unauthenticated `i.ytimg.com` full-resolution card thumbnails to
/// `mqdefault.jpg` (`320x180`) so wide grids use ~16x less decoded texture memory.
pub(crate) fn card_thumbnail_url(raw: &str) -> Option<String> {
    let mut url = Url::parse(raw).ok()?;
    validate_external_url(&url).ok()?;
    rewrite_ytimg_variant(
        &mut url,
        &["maxresdefault.jpg", "sddefault.jpg"],
        "mqdefault.jpg",
    );
    Some(url.into())
}

/// Upgrade square cover art URLs (`lh3.googleusercontent.com`, `yt3.googleusercontent.com`,
/// `yt3.ggpht.com`) to `=w544-h544-l90-rj` for crisp card rendering, and upgrade low-res
/// `i.ytimg.com/.../default.jpg` to `mqdefault.jpg` while keeping `hqdefault.jpg` and signed URLs intact.
#[cfg(test)]
pub(crate) fn card_cover_url(raw: &str) -> Option<String> {
    let mut url = Url::parse(raw).ok()?;
    validate_external_url(&url).ok()?;
    if url.host_str().is_some_and(is_google_cover_host) {
        rewrite_google_size_token(&mut url, "=w544-h544-l90-rj");
    } else {
        rewrite_ytimg_variant(&mut url, &["default.jpg"], "mqdefault.jpg");
    }
    Some(url.into())
}

/// Upgrade hero/now-playing cover art URLs (`googleusercontent.com`, `yt3.ggpht.com`) to
/// `=w1200-h1200-l95-rj` and unauthenticated `i.ytimg.com` `default.jpg` thumbnails to
/// `mqdefault.jpg` (native 16:9, avoiding 4:3 letterbox bars on `hqdefault`/`sddefault`),
/// preserving signed query parameters and existing `hq720.jpg?...` URLs.
pub(crate) fn hero_cover_url(raw: &str) -> Option<String> {
    let mut url = Url::parse(raw).ok()?;
    validate_external_url(&url).ok()?;
    if url.host_str().is_some_and(is_google_cover_host) {
        rewrite_google_size_token(&mut url, "=w1200-h1200-l95-rj");
    } else {
        rewrite_ytimg_variant(&mut url, &["default.jpg"], "mqdefault.jpg");
    }
    Some(url.into())
}

const COVER_SIZE_BUCKETS: [u32; 6] = [120, 226, 360, 544, 800, 1200];

/// Pick a size-matched cover URL (`[120, 226, 360, 544, 800, 1200]`) covering
/// `logical_px * scale_factor` so GPUI's non-mipmapped linear sampler never shimmers
/// on small rows (`40px -> 120`) or blurs on HiDPI heroes (`284px @ 2x -> 800`).
pub(crate) fn sized_cover_url(raw: &str, logical_px: f32, scale_factor: f32) -> Option<String> {
    let mut url = Url::parse(raw).ok()?;
    validate_external_url(&url).ok()?;
    let needed = (logical_px.max(16.0) * scale_factor.clamp(1.0, 4.0)).ceil() as u32;
    let bucket = COVER_SIZE_BUCKETS
        .iter()
        .copied()
        .find(|&b| b >= needed)
        .unwrap_or(1200);
    if url.host_str().is_some_and(is_google_cover_host) {
        let quality = if bucket >= 800 { 95 } else { 90 };
        rewrite_google_size_token(&mut url, &format!("=w{bucket}-h{bucket}-l{quality}-rj"));
    } else {
        rewrite_ytimg_variant(&mut url, &["default.jpg"], "mqdefault.jpg");
    }
    Some(url.into())
}

/// Like [`sized_cover_url`] for a round portrait. An artist's picture can be a wide banner, so
/// Google is asked to crop it square around the face instead of shrinking it to fit.
pub(crate) fn portrait_url(raw: &str, logical_px: f32, scale_factor: f32) -> Option<String> {
    let sized = sized_cover_url(raw, logical_px, scale_factor)?;
    let mut url = Url::parse(&sized).ok()?;
    if url.host_str().is_some_and(is_google_cover_host)
        && let Some((size, quality)) = sized
            .rsplit_once('=')
            .and_then(|(_, token)| token.split_once("-l"))
    {
        rewrite_google_size_token(&mut url, &format!("={size}-p-l{quality}"));
    }
    Some(url.into())
}

/// Select a crisp cover URL for a [`rytm_core::Track`] sized for `logical_px`,
/// falling back to YouTube's standard `mqdefault.jpg` thumbnail when `thumbnail_url`
/// is blank on an 11-character YouTube video ID.
pub(crate) fn track_cover_url(
    track: &rytm_core::Track,
    logical_px: f32,
    scale_factor: f32,
) -> Option<String> {
    let raw = track.thumbnail_url.trim();
    if !raw.is_empty() {
        return sized_cover_url(raw, logical_px, scale_factor);
    }
    let id = track.id.trim();
    let is_yt_id = id.len() == 11
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if is_yt_id {
        let fallback = format!("https://i.ytimg.com/vi/{id}/mqdefault.jpg");
        return sized_cover_url(&fallback, logical_px, scale_factor);
    }
    None
}

/// Select a YouTube video grid thumbnail URL via [`card_thumbnail_url`]
/// (rewrites unsigned `maxresdefault.jpg` / `sddefault.jpg` to 16:9 `mqdefault.jpg`
/// to avoid 4:3 letterbox bars and oversized tile decodes, while preserving signed URLs).
pub(crate) fn video_thumb_url(raw: &str, _scale_factor: f32) -> Option<String> {
    card_thumbnail_url(raw)
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use image::ImageFormat;

    use super::*;

    #[test]
    fn scheme_and_loopback_guard() {
        assert!(validate_external_url(&Url::parse("https://i.ytimg.com/a.jpg").unwrap()).is_ok());
        for bad in [
            "file:///cover.jpg",
            "ftp://localhost/a",
            "http://example.com/a",
            "http://127.0.0.1:8123/a",
            "http://localhost:8123/a",
            "http://127.0.0.2/a",
            "https://user:pass@i.ytimg.com/a",
            "https://localhost/a.jpg",
            "https://127.0.0.1/a.jpg",
            "https://10.0.0.1/a.jpg",
            "https://192.168.1.5/a.jpg",
            "https://169.254.169.254/latest/meta-data/",
            "https://[::1]/a.jpg",
            "https://[::ffff:127.0.0.1]/a.jpg",
        ] {
            assert!(
                validate_external_url(&Url::parse(bad).unwrap()).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn bound_local_origin_is_strict_and_isolated() {
        use tokio::{
            io::{AsyncReadExt as _, AsyncWriteExt as _},
            net::TcpListener,
        };

        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            let bound = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let other = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let bound_origin = format!("http://{}", bound.local_addr().unwrap());
            let other_url = format!("http://{}/secret", other.local_addr().unwrap());
            let redirect_target = other_url.clone();
            let redirect_url = format!("{bound_origin}/redir");
            let server = tokio::spawn(async move {
                // First request: 200 OK from exact bound origin.
                let (mut s1, _) = bound.accept().await.unwrap();
                let mut buf = [0; 1024];
                assert_ne!(s1.read(&mut buf).await.unwrap(), 0);
                s1.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                    .await
                    .unwrap();
                // Second request: 302 redirect off bound origin -> must not follow!
                let (mut s2, _) = bound.accept().await.unwrap();
                let mut buf2 = [0; 1024];
                assert_ne!(s2.read(&mut buf2).await.unwrap(), 0);
                let resp = format!(
                    "HTTP/1.1 302 Found\r\nLocation: {redirect_target}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                s2.write_all(resp.as_bytes()).await.unwrap();
            });
            let client = RytmHttpClient::new(tokio::runtime::Handle::current(), &bound_origin).unwrap();
            // Bound origin exact GET works.
            let res = client
                .get(&format!("{bound_origin}/ok"), AsyncBody::empty(), true)
                .await;
            assert!(res.is_ok());
            // Other loopback port is denied immediately without touching socket.
            let denied = client.get(&other_url, AsyncBody::empty(), true).await;
            assert!(denied.is_err());
            // Redirect out of bound origin stops at 302 (never follows to `other`).
            let redir = client.get(&redirect_url, AsyncBody::empty(), true).await.unwrap();
            assert_eq!(redir.status(), StatusCode::FOUND);
            server.await.unwrap();
            assert!(tokio::time::timeout(Duration::from_millis(80), other.accept()).await.is_err());
        });
    }

    #[test]
    fn cache_promotes_hits_and_evicts_by_bytes_and_count() {
        let mut cache = ImageCache::new(6, 2);
        let [a, b, c, d] = ["a", "b", "c", "d"]
            .map(|key| Url::parse(&format!("https://example.com/{key}")).unwrap());
        let image = |len| CachedImage {
            headers: HeaderMap::new(),
            bytes: Bytes::from(vec![7; len]),
        };
        cache.insert(a.clone(), image(2));
        cache.insert(b.clone(), image(2));
        assert!(cache.get(&a).is_some());
        cache.insert(c.clone(), image(2));
        assert!(cache.get(&b).is_none());
        cache.insert(d.clone(), image(5));
        assert!(cache.get(&a).is_none());
        assert!(cache.get(&c).is_none());
        assert_eq!(cache.get(&d).unwrap().bytes.len(), 5);
        cache.insert(d.clone(), image(1));
        assert_eq!(cache.bytes, 1);
        cache.insert(a.clone(), image(7));
        assert!(cache.get(&a).is_none());
    }

    #[test]
    fn card_thumbnail_url_downsizes_unsigned_ytimg_full_res() {
        assert_eq!(
            card_thumbnail_url("https://i.ytimg.com/vi/dQw4w9WgXcQ/maxresdefault.jpg").as_deref(),
            Some("https://i.ytimg.com/vi/dQw4w9WgXcQ/mqdefault.jpg")
        );
        assert_eq!(
            card_thumbnail_url("https://i.ytimg.com/vi/dQw4w9WgXcQ/sddefault.jpg").as_deref(),
            Some("https://i.ytimg.com/vi/dQw4w9WgXcQ/mqdefault.jpg")
        );
        let signed = "https://i.ytimg.com/vi/dQw4w9WgXcQ/hq720.jpg?sqp=-oaymwEc";
        assert_eq!(card_thumbnail_url(signed).as_deref(), Some(signed));
        assert!(card_thumbnail_url("http://127.0.0.1/a.jpg").is_none());
    }

    #[test]
    fn card_cover_url_upgrades_google_covers_and_preserves_signed_urls() {
        assert_eq!(
            card_cover_url("https://lh3.googleusercontent.com/abc123=w120-h120-l90-rj").as_deref(),
            Some("https://lh3.googleusercontent.com/abc123=w544-h544-l90-rj")
        );
        assert_eq!(
            card_cover_url("https://yt3.googleusercontent.com/xyz=s88-c-k-c0x00ffffff-no-rj")
                .as_deref(),
            Some("https://yt3.googleusercontent.com/xyz=w544-h544-l90-rj")
        );
        assert_eq!(
            card_cover_url("https://yt3.ggpht.com/chan99=s176-c-k-c0x00ffffff-no-rj").as_deref(),
            Some("https://yt3.ggpht.com/chan99=w544-h544-l90-rj")
        );
        assert_eq!(
            card_cover_url("https://i.ytimg.com/vi/dQw4w9WgXcQ/default.jpg").as_deref(),
            Some("https://i.ytimg.com/vi/dQw4w9WgXcQ/mqdefault.jpg")
        );
        assert_eq!(
            card_cover_url("https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg").as_deref(),
            Some("https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg")
        );
        let signed = "https://lh3.googleusercontent.com/abc123=w120-h120?sig=deadbeef";
        assert_eq!(card_cover_url(signed).as_deref(), Some(signed));
        assert!(card_cover_url("https://localhost/cover.jpg").is_none());
    }

    #[test]
    fn hero_cover_url_upgrades_google_and_ytimg_while_preserving_signed_urls() {
        assert_eq!(
            hero_cover_url("https://lh3.googleusercontent.com/abc123=w226-h226-l90-rj").as_deref(),
            Some("https://lh3.googleusercontent.com/abc123=w1200-h1200-l95-rj")
        );
        assert_eq!(
            hero_cover_url("https://yt3.ggpht.com/chan99=s88-c-k-c0x00ffffff-no-rj").as_deref(),
            Some("https://yt3.ggpht.com/chan99=w1200-h1200-l95-rj")
        );
        assert_eq!(
            hero_cover_url("https://i.ytimg.com/vi/dQw4w9WgXcQ/default.jpg").as_deref(),
            Some("https://i.ytimg.com/vi/dQw4w9WgXcQ/mqdefault.jpg")
        );
        assert_eq!(
            hero_cover_url("https://i.ytimg.com/vi/dQw4w9WgXcQ/mqdefault.jpg").as_deref(),
            Some("https://i.ytimg.com/vi/dQw4w9WgXcQ/mqdefault.jpg")
        );
        assert_eq!(
            hero_cover_url("https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg").as_deref(),
            Some("https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg")
        );
        let signed_yt = "https://i.ytimg.com/vi/dQw4w9WgXcQ/hq720.jpg?sqp=-oaymwEc";
        assert_eq!(hero_cover_url(signed_yt).as_deref(), Some(signed_yt));
        let signed_g = "https://lh3.googleusercontent.com/abc123=w226-h226?auth=1";
        assert_eq!(hero_cover_url(signed_g).as_deref(), Some(signed_g));
        assert!(hero_cover_url("http://192.168.1.10/cover.jpg").is_none());
    }

    #[test]
    fn portraits_are_cropped_square_whatever_shape_they_come_in() {
        for raw in [
            "https://lh3.googleusercontent.com/abc=w2880-h1200-p-l90-rj",
            "https://yt3.googleusercontent.com/abc=s88-c-k-c0x00ffffff-no-rj",
        ] {
            let url = portrait_url(raw, 168.0, 2.0).unwrap();
            assert!(url.ends_with("/abc=w360-h360-p-l90-rj"), "{url}");
        }
        let still = "https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg";
        assert_eq!(portrait_url(still, 40.0, 1.0).as_deref(), Some(still));
        assert!(portrait_url("http://127.0.0.1/a.jpg", 40.0, 1.0).is_none());
    }

    #[test]
    fn track_cover_url_sizes_thumbnail_and_falls_back_for_youtube_ids() {
        let mut track = rytm_core::Track {
            id: "dQw4w9WgXcQ".into(),
            title: "Song".into(),
            artist: "Artist".into(),
            artist_id: None,
            artists: Vec::new(),
            album: None,
            album_id: None,
            duration_ms: 180_000,
            thumbnail_url: "https://lh3.googleusercontent.com/abc=w544-h544-l90-rj".into(),
            is_explicit: false,
            is_liked: false,
            is_cached: false,
            source: rytm_core::MediaSource::YouTubeMusic,
            local_path: None,
        };
        assert_eq!(
            track_cover_url(&track, 36.0, 1.0).as_deref(),
            Some("https://lh3.googleusercontent.com/abc=w120-h120-l90-rj")
        );

        track.thumbnail_url.clear();
        assert_eq!(
            track_cover_url(&track, 36.0, 2.0).as_deref(),
            Some("https://i.ytimg.com/vi/dQw4w9WgXcQ/mqdefault.jpg")
        );

        track.id = "local:demo-track".into();
        assert!(track_cover_url(&track, 36.0, 1.0).is_none());
    }

    #[test]
    fn sized_cover_and_video_thumb_pick_appropriate_buckets() {
        assert_eq!(
            sized_cover_url(
                "https://lh3.googleusercontent.com/art=w544-h544-l90-rj",
                40.0,
                1.5
            )
            .as_deref(),
            Some("https://lh3.googleusercontent.com/art=w120-h120-l90-rj")
        );
        assert_eq!(
            sized_cover_url(
                "https://lh3.googleusercontent.com/art=w120-h120-l90-rj",
                164.0,
                1.5
            )
            .as_deref(),
            Some("https://lh3.googleusercontent.com/art=w360-h360-l90-rj")
        );
        assert_eq!(
            sized_cover_url(
                "https://lh3.googleusercontent.com/art=w120-h120-l90-rj",
                283.0,
                2.0
            )
            .as_deref(),
            Some("https://lh3.googleusercontent.com/art=w800-h800-l95-rj")
        );
        assert_eq!(
            sized_cover_url("https://i.ytimg.com/vi/dQw4w9WgXcQ/default.jpg", 283.0, 2.0)
                .as_deref(),
            Some("https://i.ytimg.com/vi/dQw4w9WgXcQ/mqdefault.jpg")
        );
        assert_eq!(
            sized_cover_url(
                "https://i.ytimg.com/vi/dQw4w9WgXcQ/mqdefault.jpg",
                283.0,
                2.0
            )
            .as_deref(),
            Some("https://i.ytimg.com/vi/dQw4w9WgXcQ/mqdefault.jpg")
        );
        assert_eq!(
            video_thumb_url("https://i.ytimg.com/vi/dQw4w9WgXcQ/maxresdefault.jpg", 1.0).as_deref(),
            Some("https://i.ytimg.com/vi/dQw4w9WgXcQ/mqdefault.jpg")
        );
        assert_eq!(
            video_thumb_url("https://i.ytimg.com/vi/dQw4w9WgXcQ/maxresdefault.jpg", 2.0).as_deref(),
            Some("https://i.ytimg.com/vi/dQw4w9WgXcQ/mqdefault.jpg")
        );
    }

    fn assert_svg_sanitized_to_png(
        raw: &'static [u8],
        expected_dims: (u32, u32),
    ) -> image::RgbaImage {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("image/svg+xml"),
        );
        let out = validate_and_sanitize_image_bytes(Bytes::from_static(raw), &mut headers)
            .expect("valid SVG should sanitize to PNG");
        assert_eq!(image::guess_format(&out).ok(), Some(ImageFormat::Png));
        assert_eq!(
            headers
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok()),
            Some("image/png")
        );
        assert_eq!(
            headers
                .get(header::CONTENT_LENGTH)
                .and_then(|v| v.to_str().ok()),
            Some(out.len().to_string().as_str())
        );
        assert!(!out.starts_with(b"<svg"));
        let decoded = image::load_from_memory_with_format(&out, ImageFormat::Png)
            .expect("decode sanitized SVG PNG")
            .to_rgba8();
        assert_eq!(decoded.dimensions(), expected_dims);
        decoded
    }

    #[test]
    fn validate_and_sanitize_image_bytes_checks_raster_and_rasterizes_svg() {
        assert_svg_sanitized_to_png(
            b"<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\"></svg>",
            (24, 24),
        );
        assert_svg_sanitized_to_png(b"<svg width=\"128\" height=\"128\"></svg>", (128, 128));

        let rect_img = assert_svg_sanitized_to_png(
            b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"16\" height=\"16\"><rect width=\"16\" height=\"16\" fill=\"#ff0000\"/></svg>",
            (16, 16),
        );
        assert_eq!(rect_img.get_pixel(8, 8).0, [255, 0, 0, 255]);

        // Content-sized SVG without width, height, or viewBox calculates bounds from visible geometry and never forwards raw SVG bytes to GPUI.
        let content_sized = assert_svg_sanitized_to_png(
            b"<svg xmlns=\"http://www.w3.org/2000/svg\"><rect x=\"0\" y=\"0\" width=\"20\" height=\"10\" fill=\"#00ff00\"/><text font-size=\"3000\">hi</text><image href=\"file:///nonexistent.png\" width=\"4000\" height=\"4000\"/></svg>",
            (20, 10),
        );
        assert_eq!(content_sized.get_pixel(10, 5).0, [0, 255, 0, 255]);

        let img = image::RgbaImage::from_pixel(4, 4, image::Rgba([10, 20, 30, 255]));
        let mut png_bytes = Vec::new();
        img.write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png)
            .unwrap();
        let mut png_headers = HeaderMap::new();
        png_headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("image/png"));
        let validated =
            validate_and_sanitize_image_bytes(Bytes::from(png_bytes.clone()), &mut png_headers)
                .unwrap();
        assert_eq!(validated.as_ref(), png_bytes.as_slice());

        let mut bad_headers = HeaderMap::new();
        bad_headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("image/png"));
        assert!(
            validate_and_sanitize_image_bytes(Bytes::from_static(b"corrupt"), &mut bad_headers)
                .is_err()
        );
    }

    #[test]
    fn validate_and_sanitize_image_bytes_rejects_mislabeled_raster_and_oversized_svg() {
        // Oversized PNG mislabelled as image/svg+xml must still run raster bounds and be rejected.
        let mut oversized_png = Vec::new();
        // Minimal valid PNG IHDR claiming 8192x8192 RGBA (exceeds DEFAULT_MAX_IMAGE_DIM).
        oversized_png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(b"IHDR");
        ihdr.extend_from_slice(&8192u32.to_be_bytes());
        ihdr.extend_from_slice(&8192u32.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        oversized_png.extend_from_slice(&13u32.to_be_bytes());
        oversized_png.extend_from_slice(&ihdr);
        oversized_png.extend_from_slice(&0u32.to_be_bytes());

        let mut svg_headers = HeaderMap::new();
        svg_headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("image/svg+xml"),
        );
        assert!(
            validate_and_sanitize_image_bytes(Bytes::from(oversized_png), &mut svg_headers)
                .is_err()
        );

        // Non-SVG body claiming image/svg+xml must be rejected.
        assert!(
            validate_and_sanitize_image_bytes(Bytes::from_static(b"not an svg"), &mut svg_headers)
                .is_err()
        );

        // Genuine oversized SVGs must be rejected.
        assert!(
            validate_and_sanitize_image_bytes(
                Bytes::from_static(b"<svg width=\"8192\" height=\"8192\"></svg>"),
                &mut svg_headers,
            )
            .is_err()
        );
        assert!(
            validate_and_sanitize_image_bytes(
                Bytes::from_static(b"<svg viewBox=\"0 0 8192 8192\"></svg>"),
                &mut svg_headers,
            )
            .is_err()
        );

        // Percentage / default-sized SVGs rasterize cleanly to usvg's bounded 100x100 default_size PNG.
        assert_svg_sanitized_to_png(b"<svg width=\"100%\" height=\"100%\"></svg>", (100, 100));
        assert_svg_sanitized_to_png(
            b"<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>",
            (100, 100),
        );

        // Mixed-case duplicate attributes, physical units > 2048px, and SVGZ must be rejected.
        assert!(
            validate_and_sanitize_image_bytes(
                Bytes::from_static(
                    b"<svg WIDTH=\"16\" HEIGHT=\"16\" width=\"8192\" height=\"8192\"></svg>"
                ),
                &mut svg_headers,
            )
            .is_err()
        );
        // CSS <style> width/height on root <svg> is ignored by usvg, producing a bounded 100x100 PNG.
        assert_svg_sanitized_to_png(
            b"<svg xmlns=\"http://www.w3.org/2000/svg\"><style>svg { width: 8192px; height: 8192px; }</style></svg>",
            (100, 100),
        );
        assert!(
            validate_and_sanitize_image_bytes(
                Bytes::from_static(b"<svg width=\"100in\" height=\"100in\"></svg>"),
                &mut svg_headers,
            )
            .is_err()
        );
        assert!(
            validate_and_sanitize_image_bytes(
                Bytes::from_static(&[0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00]),
                &mut svg_headers,
            )
            .is_err()
        );

        // Content-sized oversized geometry, <pattern> fills/strokes, oversized isolated group layers, and <filter>s must be rejected before rendering.
        assert!(
            validate_and_sanitize_image_bytes(
                Bytes::from_static(
                    b"<svg xmlns=\"http://www.w3.org/2000/svg\"><rect width=\"4000\" height=\"4000\"/></svg>"
                ),
                &mut svg_headers,
            )
            .is_err()
        );
        assert!(
            validate_and_sanitize_image_bytes(
                Bytes::from_static(
                    b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"16\" height=\"16\"><defs><pattern id=\"p\" width=\"20000\" height=\"20000\" patternUnits=\"userSpaceOnUse\"><rect width=\"10\" height=\"10\" fill=\"#f00\"/></pattern></defs><rect width=\"16\" height=\"16\" fill=\"url(#p)\"/></svg>"
                ),
                &mut svg_headers,
            )
            .is_err()
        );
        assert!(
            validate_and_sanitize_image_bytes(
                Bytes::from_static(
                    b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"16\" height=\"16\"><defs><pattern id=\"p\" width=\"4\" height=\"4\" patternUnits=\"userSpaceOnUse\"><rect width=\"4\" height=\"4\" fill=\"#f00\"/></pattern></defs><rect width=\"16\" height=\"16\" fill=\"none\" stroke=\"url(#p)\"/></svg>"
                ),
                &mut svg_headers,
            )
            .is_err()
        );
        assert!(
            validate_and_sanitize_image_bytes(
                Bytes::from_static(
                    b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"1000\" height=\"1000\"><g opacity=\"0.5\"><rect x=\"-1500\" y=\"-1500\" width=\"4000\" height=\"4000\" fill=\"#f00\"/></g></svg>"
                ),
                &mut svg_headers,
            )
            .is_err()
        );
        // Nested isolated group shifted by its parent layer origin must still enforce the inner layer cap:
        // outer (2800..4800) clips to 202x504 (safe), while shifted inner (2000) stays 2004x504 (passes)
        // vs shifted inner (2200) becoming 2204x504 (> 2048, whereas unshifted would clip to 202x504 and pass).
        assert_svg_sanitized_to_png(
            b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"1000\" height=\"1000\"><g opacity=\"0.5\"><g opacity=\"0.5\"><rect x=\"2800\" y=\"0\" width=\"2000\" height=\"500\" fill=\"#f00\"/></g></g></svg>",
            (1000, 1000),
        );
        assert!(
            validate_and_sanitize_image_bytes(
                Bytes::from_static(
                    b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"1000\" height=\"1000\"><g opacity=\"0.5\"><g opacity=\"0.5\"><rect x=\"2800\" y=\"0\" width=\"2200\" height=\"500\" fill=\"#f00\"/></g></g></svg>"
                ),
                &mut svg_headers,
            )
            .is_err()
        );
        // Out-of-bounds clipPath children wrapped by usvg with their own clip-path still hit
        // clip_group / clip_path layer budget caps without fit_to_int_rect early-return.
        assert!(
            validate_and_sanitize_image_bytes(
                Bytes::from_static(
                    b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"64\" height=\"64\"><defs><clipPath id=\"leaf\"><rect x=\"50000\" y=\"50000\" width=\"8\" height=\"8\"/></clipPath><clipPath id=\"c1\"><rect x=\"50000\" y=\"50000\" width=\"8\" height=\"8\" clip-path=\"url(#leaf)\"/><rect x=\"50000\" y=\"50000\" width=\"8\" height=\"8\" clip-path=\"url(#leaf)\"/><rect x=\"50000\" y=\"50000\" width=\"8\" height=\"8\" clip-path=\"url(#leaf)\"/><rect x=\"50000\" y=\"50000\" width=\"8\" height=\"8\" clip-path=\"url(#leaf)\"/><rect x=\"50000\" y=\"50000\" width=\"8\" height=\"8\" clip-path=\"url(#leaf)\"/><rect x=\"50000\" y=\"50000\" width=\"8\" height=\"8\" clip-path=\"url(#leaf)\"/><rect x=\"50000\" y=\"50000\" width=\"8\" height=\"8\" clip-path=\"url(#leaf)\"/><rect x=\"50000\" y=\"50000\" width=\"8\" height=\"8\" clip-path=\"url(#leaf)\"/></clipPath></defs><rect width=\"64\" height=\"64\" fill=\"#0f0\" clip-path=\"url(#c1)\"/></svg>"
                ),
                &mut svg_headers,
            )
            .is_err()
        );
        // Unrepresentable / overflowing isolated group bounds must be rejected explicitly.
        assert!(
            validate_and_sanitize_image_bytes(
                Bytes::from_static(
                    b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"64\" height=\"64\"><g opacity=\"0.5\" transform=\"scale(1e38)\"><rect width=\"10\" height=\"10\" fill=\"#f00\"/></g></svg>"
                ),
                &mut svg_headers,
            )
            .is_err()
        );
        assert!(
            validate_and_sanitize_image_bytes(
                Bytes::from_static(
                    b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"16\" height=\"16\"><defs><filter id=\"f\"><feGaussianBlur stdDeviation=\"50\"/></filter></defs><rect width=\"16\" height=\"16\" filter=\"url(#f)\"/></svg>"
                ),
                &mut svg_headers,
            )
            .is_err()
        );
    }

    #[test]
    fn empty_external_http_200_fails_and_does_not_populate_cache() {
        use tokio::{
            io::{AsyncReadExt as _, AsyncWriteExt as _},
            net::TcpListener,
        };

        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}/empty.svg", listener.local_addr().unwrap());
            let server = tokio::spawn(async move {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = [0; 1024];
                assert_ne!(stream.read(&mut buf).await.unwrap(), 0);
                stream
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                    .await
                    .unwrap();
            });

            let client =
                RytmHttpClient::new_for_external_test(tokio::runtime::Handle::current()).unwrap();
            let res = client.get(&url, AsyncBody::empty(), true).await;
            assert!(res.is_err());
            assert!(client.cache.lock().entries.is_empty());
            server.await.unwrap();
        });
    }

    #[test]
    fn validate_svg_prolog_utf8_and_unrecognized_fallback() {
        let mut svg_headers = HeaderMap::new();
        svg_headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("image/svg+xml"),
        );

        // XML comment containing a decoy small <svg> before a real oversized <svg> must be rejected.
        let decoy_comment_oversized = Bytes::from_static(
            b"<?xml version=\"1.0\"?><!-- <svg width=\"16\" height=\"16\"></svg> --><svg width=\"8192\" height=\"8192\"></svg>",
        );
        assert!(
            validate_and_sanitize_image_bytes(decoy_comment_oversized, &mut svg_headers).is_err()
        );

        // XML prolog + comment + DOCTYPE with internal subset before a valid bounded <svg> rasterizes to PNG.
        assert_svg_sanitized_to_png(
            b"\xEF\xBB\xBF<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!-- comment --><!DOCTYPE svg PUBLIC \"-//W3C//DTD SVG 1.1//EN\" \"http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd\" [<!ENTITY a \"b>c\">]>\n<svg width=\"64\" height=\"64\"></svg>",
            (64, 64),
        );

        // Multi-byte UTF-8 length must not panic; usvg falls back to bounded default width (100x10) PNG.
        assert_svg_sanitized_to_png(
            "<svg width=\"10あ\" height=\"10\"></svg>".as_bytes(),
            (100, 10),
        );

        // Oversized SVG and garbage bytes with application/octet-stream or absent Content-Type are rejected.
        let mut octet_headers = HeaderMap::new();
        octet_headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/octet-stream"),
        );
        assert!(
            validate_and_sanitize_image_bytes(
                Bytes::from_static(b"<svg width=\"8192\" height=\"8192\"></svg>"),
                &mut octet_headers,
            )
            .is_err()
        );
        assert!(
            validate_and_sanitize_image_bytes(
                Bytes::from_static(b"not an image"),
                &mut octet_headers,
            )
            .is_err()
        );

        let mut empty_headers = HeaderMap::new();
        assert!(
            validate_and_sanitize_image_bytes(
                Bytes::from_static(b"<svg width=\"8192\" height=\"8192\"></svg>"),
                &mut empty_headers,
            )
            .is_err()
        );
        assert!(
            validate_and_sanitize_image_bytes(
                Bytes::from_static(b"arbitrary garbage"),
                &mut empty_headers,
            )
            .is_err()
        );
    }

    #[test]
    fn read_response_enforces_streaming_byte_cap() {
        use tokio::{
            io::{AsyncReadExt as _, AsyncWriteExt as _},
            net::TcpListener,
        };

        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let server = tokio::spawn(async move {
                let (mut s1, _) = listener.accept().await.unwrap();
                let mut buf = [0; 1024];
                let _ = s1.read(&mut buf).await;
                s1.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\n",
                )
                .await
                .unwrap();
                let _ = s1.write_all(&[b'a'; 100]).await;

                let (mut s2, _) = listener.accept().await.unwrap();
                let _ = s2.read(&mut buf).await;
                s2.write_all(
                    b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\nA\r\n0123456789\r\nA\r\n0123456789\r\n0\r\n\r\n",
                )
                .await
                .unwrap();
            });

            let client = reqwest::Client::new();
            let resp1 = client
                .get(format!("http://{addr}/cl"))
                .send()
                .await
                .unwrap();
            assert!(read_response(resp1, 50).await.is_err());

            let resp2 = client
                .get(format!("http://{addr}/chunked"))
                .send()
                .await
                .unwrap();
            assert!(read_response(resp2, 15).await.is_err());

            server.await.unwrap();
        });
    }

    #[test]
    fn disk_artwork_cache_serves_validated_bytes_across_client_restarts() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::{
            io::{AsyncReadExt as _, AsyncWriteExt as _},
            net::TcpListener,
        };

        let mut png = Vec::new();
        image::RgbaImage::from_pixel(1, 1, image::Rgba([0, 255, 0, 255]))
            .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
            .unwrap();
        let expected_png = png.clone();
        let dir = tempfile::tempdir().unwrap();
        let disk = Arc::new(
            rytm_db::ArtworkCache::with_default_cap(dir.path().join("artwork_cache")).unwrap(),
        );

        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async move {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let hits = Arc::new(AtomicUsize::new(0));
            let hits_server = Arc::clone(&hits);
            let server = tokio::spawn(async move {
                let (mut stream, _) = listener.accept().await.unwrap();
                hits_server.fetch_add(1, Ordering::SeqCst);
                let mut buf = [0u8; 1024];
                let _ = stream.read(&mut buf).await;
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    png.len()
                );
                stream.write_all(header.as_bytes()).await.unwrap();
                stream.write_all(&png).await.unwrap();
            });

            let url = format!("http://{addr}/cover.png");
            let client1 = RytmHttpClient::new_for_external_test_with_disk_cache(
                Handle::current(),
                Some(Arc::clone(&disk)),
            )
            .unwrap();
            let resp1 = client1.get(&url, AsyncBody::empty(), true).await.unwrap();
            assert_eq!(resp1.status(), StatusCode::OK);
            let mut body1 = Vec::new();
            resp1.into_body().read_to_end(&mut body1).await.unwrap();
            assert_eq!(body1, expected_png);
            server.await.unwrap();
            assert_eq!(hits.load(Ordering::SeqCst), 1);

            for _ in 0..100 {
                if disk.get(&url).is_some() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            assert!(disk.get(&url).is_some(), "disk artwork entry should persist");

            let client2 =
                RytmHttpClient::new_for_external_test_with_disk_cache(Handle::current(), Some(disk))
                    .unwrap();
            let resp2 = client2.get(&url, AsyncBody::empty(), true).await.unwrap();
            assert_eq!(resp2.status(), StatusCode::OK);
            assert_eq!(
                resp2.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()),
                Some("image/png")
            );
            let mut body2 = Vec::new();
            resp2.into_body().read_to_end(&mut body2).await.unwrap();
            assert_eq!(body2, expected_png);
            assert_eq!(hits.load(Ordering::SeqCst), 1);
        });
    }

    #[test]
    fn singleflight_coalesces_eight_concurrent_cacheable_gets_to_one_upstream_hit() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::{
            io::{AsyncReadExt as _, AsyncWriteExt as _},
            net::TcpListener,
        };

        let mut png = Vec::new();
        image::RgbaImage::from_pixel(4, 4, image::Rgba([42, 128, 200, 255]))
            .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
            .unwrap();
        let expected_png = png.clone();

        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async move {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let hits = Arc::new(AtomicUsize::new(0));
            let hits_server = Arc::clone(&hits);
            let server = tokio::spawn(async move {
                loop {
                    let Ok((mut stream, _)) = listener.accept().await else {
                        break;
                    };
                    hits_server.fetch_add(1, Ordering::SeqCst);
                    let png_body = png.clone();
                    tokio::spawn(async move {
                        let mut buf = [0u8; 1024];
                        let _ = stream.read(&mut buf).await;
                        tokio::time::sleep(Duration::from_millis(40)).await;
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            png_body.len()
                        );
                        let _ = stream.write_all(header.as_bytes()).await;
                        let _ = stream.write_all(&png_body).await;
                    });
                }
            });

            let url = format!("http://{addr}/coalesced-cover.png");
            let client = RytmHttpClient::new_for_external_test(Handle::current()).unwrap();
            let mut handles = Vec::with_capacity(8);
            for _ in 0..8 {
                let c = client.clone();
                let u = url.clone();
                handles.push(tokio::spawn(async move {
                    let resp = c.get(&u, AsyncBody::empty(), true).await.unwrap();
                    assert_eq!(resp.status(), StatusCode::OK);
                    let ct = resp
                        .headers()
                        .get(header::CONTENT_TYPE)
                        .and_then(|v| v.to_str().ok())
                        .map(str::to_owned);
                    let mut body = Vec::new();
                    resp.into_body().read_to_end(&mut body).await.unwrap();
                    (ct, body)
                }));
            }

            for handle in handles {
                let (ct, body) = handle.await.unwrap();
                assert_eq!(ct.as_deref(), Some("image/png"));
                assert_eq!(body, expected_png);
            }

            server.abort();
            assert_eq!(hits.load(Ordering::SeqCst), 1);
            assert!(client.in_flight.lock().is_empty());
        });
    }

    #[test]
    fn singleflight_guard_drop_cleans_in_flight_and_notifies_followers_on_cancel() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            let in_flight: Arc<Mutex<SingleflightMap>> = Arc::new(Mutex::new(HashMap::new()));
            let key = (
                Url::parse("https://i.ytimg.com/vi/dQw4w9WgXcQ/mqdefault.jpg").unwrap(),
                Duration::from_secs(30),
            );
            let (tx, _) = watch::channel(None);
            let entry = Arc::new(SingleflightEntry {
                tx,
                waiters: AtomicUsize::new(2),
                abort: Mutex::new(None),
            });
            in_flight.lock().insert(key.clone(), Arc::clone(&entry));
            let mut rx1 = entry.tx.subscribe();
            let mut rx2 = entry.tx.subscribe();
            let guard = SingleflightGuard {
                in_flight: Arc::clone(&in_flight),
                key,
                entry,
                completed: false,
            };
            drop(guard);
            assert!(in_flight.lock().is_empty());

            for rx in [&mut rx1, &mut rx2] {
                let res = rx
                    .wait_for(|v| v.is_some())
                    .await
                    .expect("watch result")
                    .as_ref()
                    .cloned();
                assert!(
                    matches!(res, Some(Err(ref msg)) if msg == "singleflight leader cancelled")
                );
            }
        });
    }

    #[test]
    fn corrupt_idat_png_is_rejected_and_never_cached() {
        use tokio::{
            io::{AsyncReadExt as _, AsyncWriteExt as _},
            net::TcpListener,
        };

        let mut png = Vec::new();
        image::RgbaImage::from_pixel(4, 4, image::Rgba([20, 40, 60, 255]))
            .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
            .unwrap();
        let idat_pos = png.windows(4).position(|w| w == b"IDAT").unwrap();
        png[idat_pos + 6] ^= 0xff;
        png[idat_pos + 7] ^= 0xff;

        let mut headers = HeaderMap::new();
        headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("image/png"));
        assert!(validate_and_sanitize_image_bytes(Bytes::from(png.clone()), &mut headers).is_err());

        let dir = tempfile::tempdir().unwrap();
        let disk = Arc::new(
            rytm_db::ArtworkCache::with_default_cap(dir.path().join("artwork_cache")).unwrap(),
        );
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async move {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let server = tokio::spawn(async move {
                if let Ok((mut stream, _)) = listener.accept().await {
                    let mut buf = [0u8; 1024];
                    let _ = stream.read(&mut buf).await;
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        png.len()
                    );
                    let _ = stream.write_all(header.as_bytes()).await;
                    let _ = stream.write_all(&png).await;
                }
            });
            let url = format!("http://{addr}/corrupt.png");
            let client = RytmHttpClient::new_for_external_test_with_disk_cache(
                Handle::current(),
                Some(Arc::clone(&disk)),
            )
            .unwrap();
            assert!(client.get(&url, AsyncBody::empty(), true).await.is_err());
            server.await.unwrap();
            assert!(client.cache.lock().get(&Url::parse(&url).unwrap()).is_none());
            assert!(disk.get(&url).is_none());
        });
    }

    #[test]
    fn singleflight_shares_404_isolates_timeout_keys_and_handles_cancellation() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::{
            io::{AsyncReadExt as _, AsyncWriteExt as _},
            net::TcpListener,
        };

        let mut png = Vec::new();
        image::RgbaImage::from_pixel(2, 2, image::Rgba([90, 80, 70, 255]))
            .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
            .unwrap();

        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async move {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let hits = Arc::new(AtomicUsize::new(0));
            let hits_server = Arc::clone(&hits);
            let server = tokio::spawn(async move {
                loop {
                    let Ok((mut stream, _)) = listener.accept().await else {
                        break;
                    };
                    hits_server.fetch_add(1, Ordering::SeqCst);
                    let png_body = png.clone();
                    tokio::spawn(async move {
                        let mut buf = [0u8; 1024];
                        let n = stream.read(&mut buf).await.unwrap_or(0);
                        let req = String::from_utf8_lossy(&buf[..n]);
                        tokio::time::sleep(Duration::from_millis(60)).await;
                        if req.starts_with("GET /missing.png") {
                            let _ = stream
                                .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                                .await;
                        } else if req.starts_with("GET /slow.png") {
                            tokio::time::sleep(Duration::from_millis(200)).await;
                            let header = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                png_body.len()
                            );
                            let _ = stream.write_all(header.as_bytes()).await;
                            let _ = stream.write_all(&png_body).await;
                        } else {
                            let header = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                png_body.len()
                            );
                            let _ = stream.write_all(header.as_bytes()).await;
                            let _ = stream.write_all(&png_body).await;
                        }
                    });
                }
            });

            let client = RytmHttpClient::new_for_external_test(Handle::current()).unwrap();

            // 1. Both leader and follower receive Ok(404) on shared URL + timeout.
            let url_404 = format!("http://{addr}/missing.png");
            let c1 = client.clone();
            let c2 = client.clone();
            let u1 = url_404.clone();
            let u2 = url_404.clone();
            let (r1, r2) = tokio::join!(
                async move { c1.get(&u1, AsyncBody::empty(), true).await },
                async move { c2.get(&u2, AsyncBody::empty(), true).await },
            );
            assert_eq!(r1.unwrap().status(), StatusCode::NOT_FOUND);
            assert_eq!(r2.unwrap().status(), StatusCode::NOT_FOUND);
            assert_eq!(hits.load(Ordering::SeqCst), 1);

            // 2. Different RequestTimeout values do not coalesce.
            hits.store(0, Ordering::SeqCst);
            let url_to = format!("http://{addr}/timeout.png");
            let make_req = |timeout_secs: u64| {
                let mut req = Request::builder()
                    .method(Method::GET)
                    .uri(&url_to)
                    .body(AsyncBody::empty())
                    .unwrap();
                req.extensions_mut()
                    .insert(RedirectPolicy::FollowAll);
                req.extensions_mut()
                    .insert(RequestTimeout(Duration::from_secs(timeout_secs)));
                req
            };
            let (t1, t2) = tokio::join!(
                client.send(make_req(5)),
                client.send(make_req(10)),
            );
            assert_eq!(t1.unwrap().status(), StatusCode::OK);
            assert_eq!(t2.unwrap().status(), StatusCode::OK);
            assert_eq!(hits.load(Ordering::SeqCst), 2);

            // 3. Dropping one caller preserves the other caller's response.
            let url_slow = format!("http://{addr}/slow.png");
            let mut req_a = Request::builder()
                .method(Method::GET)
                .uri(&url_slow)
                .body(AsyncBody::empty())
                .unwrap();
            req_a.extensions_mut().insert(RedirectPolicy::FollowAll);
            let mut req_b = Request::builder()
                .method(Method::GET)
                .uri(&url_slow)
                .body(AsyncBody::empty())
                .unwrap();
            req_b.extensions_mut().insert(RedirectPolicy::FollowAll);
            let mut fut_a = client.send(req_a);
            let mut fut_b = client.send(req_b);
            let _ = tokio::time::timeout(Duration::from_millis(20), &mut fut_a).await;
            let _ = tokio::time::timeout(Duration::from_millis(20), &mut fut_b).await;
            drop(fut_a);
            assert_eq!(fut_b.await.unwrap().status(), StatusCode::OK);

            // 4. Dropping the sole caller aborts the leader and cleans up in_flight promptly.
            let url_cancel = format!("http://{addr}/slow.png?solo=1");
            let mut req_solo = Request::builder()
                .method(Method::GET)
                .uri(&url_cancel)
                .body(AsyncBody::empty())
                .unwrap();
            req_solo.extensions_mut().insert(RedirectPolicy::FollowAll);
            let mut fut_solo = client.send(req_solo);
            let _ = tokio::time::timeout(Duration::from_millis(20), &mut fut_solo).await;
            drop(fut_solo);
            for _ in 0..40 {
                if client.in_flight.lock().is_empty() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            assert!(client.in_flight.lock().is_empty());
            tokio::time::sleep(Duration::from_millis(320)).await;
            assert!(
                client
                    .cache
                    .lock()
                    .get(&Url::parse(&url_cancel).unwrap())
                    .is_none()
            );

            server.abort();
        });
    }

    #[test]
    fn static_raster_returns_zero_copy_while_animated_raster_collapses_to_fast_png() {
        let img = image::RgbaImage::from_pixel(2, 2, image::Rgba([12, 34, 56, 255]));
        let mut png_bytes = Vec::new();
        img.write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png)
            .unwrap();
        assert!(png_bytes.ends_with(b"\x00\x00\x00\x00IEND\xae\x42\x60\x82"));

        let static_input = Bytes::from(png_bytes.clone());
        let expected_ptr = static_input.as_ptr();
        let mut static_headers = HeaderMap::new();
        static_headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("image/png"));
        let validated_static =
            validate_and_sanitize_image_bytes(static_input, &mut static_headers).unwrap();
        assert_eq!(validated_static.as_ptr(), expected_ptr);

        let iend_pos = png_bytes.len() - 12;
        let chunk_payload = b"Comment\0acTL";
        let mut crc = 0xffff_ffff_u32;
        for &byte in b"tEXt".iter().chain(chunk_payload.iter()) {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                crc = if crc & 1 != 0 {
                    (crc >> 1) ^ 0xedb8_8320
                } else {
                    crc >> 1
                };
            }
        }
        let crc = !crc;
        let mut apng_tagged = Vec::with_capacity(png_bytes.len() + 12 + chunk_payload.len());
        apng_tagged.extend_from_slice(&png_bytes[..iend_pos]);
        apng_tagged.extend_from_slice(&(chunk_payload.len() as u32).to_be_bytes());
        apng_tagged.extend_from_slice(b"tEXt");
        apng_tagged.extend_from_slice(chunk_payload);
        apng_tagged.extend_from_slice(&crc.to_be_bytes());
        apng_tagged.extend_from_slice(&png_bytes[iend_pos..]);
        assert!(is_potentially_animated_raster(&apng_tagged));

        let mut anim_headers = HeaderMap::new();
        let collapsed =
            validate_and_sanitize_image_bytes(Bytes::from(apng_tagged), &mut anim_headers).unwrap();
        assert!(!is_potentially_animated_raster(&collapsed));
        assert_eq!(
            anim_headers
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok()),
            Some("image/png")
        );
        let decoded = image::load_from_memory_with_format(&collapsed, ImageFormat::Png)
            .unwrap()
            .to_rgba8();
        assert_eq!(decoded.dimensions(), (2, 2));
        assert_eq!(decoded.get_pixel(1, 1).0, [12, 34, 56, 255]);
    }

    #[test]
    fn corrupt_disk_artwork_is_invalidated_and_healed_from_upstream() {
        use tokio::{
            io::{AsyncReadExt as _, AsyncWriteExt as _},
            net::TcpListener,
        };

        let mut valid_png = Vec::new();
        image::RgbaImage::from_pixel(2, 2, image::Rgba([10, 200, 90, 255]))
            .write_to(&mut Cursor::new(&mut valid_png), ImageFormat::Png)
            .unwrap();
        let mut corrupt_png = valid_png.clone();
        let idat_pos = corrupt_png.windows(4).position(|w| w == b"IDAT").unwrap();
        corrupt_png[idat_pos + 6] ^= 0xff;
        corrupt_png[idat_pos + 7] ^= 0xff;

        let dir = tempfile::tempdir().unwrap();
        let disk = Arc::new(
            rytm_db::ArtworkCache::with_default_cap(dir.path().join("artwork_cache")).unwrap(),
        );
        let expected_png = valid_png.clone();

        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async move {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let url = format!("http://{addr}/healed.png");
            disk.put(&url, "image/png", &corrupt_png);

            let server = tokio::spawn(async move {
                if let Ok((mut stream, _)) = listener.accept().await {
                    let mut buf = [0u8; 1024];
                    let _ = stream.read(&mut buf).await;
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        valid_png.len()
                    );
                    let _ = stream.write_all(header.as_bytes()).await;
                    let _ = stream.write_all(&valid_png).await;
                }
            });

            let client = RytmHttpClient::new_for_external_test_with_disk_cache(
                Handle::current(),
                Some(Arc::clone(&disk)),
            )
            .unwrap();
            let resp = client.get(&url, AsyncBody::empty(), true).await.unwrap();
            assert_eq!(resp.status(), StatusCode::OK);
            let mut body = Vec::new();
            resp.into_body().read_to_end(&mut body).await.unwrap();
            assert_eq!(body, expected_png);
            server.await.unwrap();

            assert_eq!(
                client
                    .cache
                    .lock()
                    .get(&Url::parse(&url).unwrap())
                    .map(|img| img.bytes.to_vec()),
                Some(expected_png.clone())
            );
            for _ in 0..100 {
                if disk
                    .get(&url)
                    .is_some_and(|(_, bytes)| bytes == expected_png)
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            assert_eq!(
                disk.get(&url).map(|(_, bytes)| bytes),
                Some(expected_png)
            );
        });
    }

    #[test]
    fn decode_permit_stays_held_after_async_abort_until_blocking_task_exits() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            let sem = Arc::new(Semaphore::new(1));
            let permit = Arc::clone(&sem).acquire_owned().await.unwrap();
            let cancel_flag = Arc::new(AtomicBool::new(false));
            let (started_tx, started_rx) = tokio::sync::oneshot::channel();
            let (release_tx, release_rx) = std::sync::mpsc::channel();
            let cancel_worker = Arc::clone(&cancel_flag);
            let outer_cancel = Arc::clone(&cancel_flag);
            let outer = tokio::spawn(async move {
                let _cancel_guard = CancelOnDrop(outer_cancel);
                tokio::task::spawn_blocking(move || {
                    let _permit = permit;
                    let _ = started_tx.send(());
                    let _ = release_rx.recv();
                    cancel_worker.load(Ordering::Acquire)
                })
                .await
            });

            started_rx.await.unwrap();
            outer.abort();
            let _ = outer.await;
            assert!(cancel_flag.load(Ordering::Acquire));
            assert!(sem.try_acquire().is_err());

            release_tx.send(()).unwrap();
            for _ in 0..100 {
                if sem.available_permits() == 1 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            assert_eq!(sem.available_permits(), 1);
        });
    }
}
