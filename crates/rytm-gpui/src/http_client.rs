use std::{
    collections::VecDeque,
    net::{IpAddr, SocketAddr},
    sync::Arc,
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
use tokio::runtime::Handle;

const MAX_BYTES: usize = 96 * 1024 * 1024;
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
                )) as Box<dyn std::error::Error + Send + Sync>);
            }
            if resolved
                .iter()
                .any(|addr| !rytm_core::is_global_public_ip(addr.ip()))
            {
                return Err(Box::new(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    format!("blocked host `{host}` resolving to private or local address"),
                )) as Box<dyn std::error::Error + Send + Sync>);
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
pub struct RytmHttpClient {
    runtime: Handle,
    external_http: reqwest::Client,
    external_no_redirects: reqwest::Client,
    local_http: reqwest::Client,
    allowed_local_origin: Option<String>,
    cache: Arc<Mutex<ImageCache>>,
}

impl RytmHttpClient {
    pub fn new(runtime: Handle, local_base_url: &str) -> Result<Self> {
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
            cache: Arc::new(Mutex::new(ImageCache::new(MAX_BYTES, MAX_ENTRIES))),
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
            validate_external_url(&url)?;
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
        if cacheable && let Some(image) = self.cache.lock().get(&url) {
            let mut res = Response::new(image.bytes.into());
            *res.headers_mut() = image.headers;
            return Ok(res);
        }

        let mut request = reqwest::Request::new(parts.method, url.clone());
        *request.headers_mut() = parts.headers;
        *request.timeout_mut() = Some(timeout);
        if request_body {
            let mut bytes = Vec::new();
            body.take(MAX_BYTES as u64 + 1)
                .read_to_end(&mut bytes)
                .await?;
            ensure!(bytes.len() <= MAX_BYTES, "GPUI HTTP request exceeds 64 MiB");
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
        let headers = response.headers().clone();
        let can_store = cacheable
            && status == StatusCode::OK
            && !headers.get_all(header::CACHE_CONTROL).iter().any(|value| {
                value.to_str().is_ok_and(|text| {
                    ["no-store", "no-cache", "private"]
                        .iter()
                        .any(|directive| text.to_ascii_lowercase().contains(directive))
                })
            });
        let bytes = read_response(response).await?;
        if can_store {
            self.cache.lock().insert(
                url,
                CachedImage {
                    headers: headers.clone(),
                    bytes: bytes.clone(),
                },
            );
        }
        let mut out = Response::new(bytes.into());
        *out.status_mut() = status;
        *out.headers_mut() = headers;
        *out.version_mut() = version;
        Ok(out)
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

async fn read_response(mut response: reqwest::Response) -> Result<Bytes> {
    ensure!(
        response.content_length().unwrap_or_default() <= MAX_BYTES as u64,
        "GPUI HTTP response exceeds 64 MiB"
    );
    let mut bytes = BytesMut::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(
            bytes.len() + chunk.len() <= MAX_BYTES,
            "GPUI HTTP response exceeds 64 MiB"
        );
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes.freeze())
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
        let task = self
            .runtime
            .spawn(async move { client.fetch(request).await });
        Box::pin(async move { task.await? })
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

/// Downsize unauthenticated `i.ytimg.com` full-resolution card thumbnails to
/// `mqdefault.jpg` (`320x180`) so wide grids use ~16x less decoded texture memory.
pub(crate) fn card_thumbnail_url(raw: &str) -> Option<String> {
    let mut url = Url::parse(raw).ok()?;
    validate_external_url(&url).ok()?;
    if url.host_str().is_some_and(|h| h.eq_ignore_ascii_case("i.ytimg.com"))
        && url.query().is_none()
        && let Some(segments) = url.path_segments()
    {
        let parts: Vec<&str> = segments.collect();
        if parts.len() == 3
            && parts[0] == "vi"
            && matches!(parts[2], "maxresdefault.jpg" | "sddefault.jpg")
        {
            url.set_path(&format!("/vi/{}/mqdefault.jpg", parts[1]));
        }
    }
    Some(url.into())
}

#[cfg(test)]
mod tests {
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
            assert!(validate_external_url(&Url::parse(bad).unwrap()).is_err(), "{bad}");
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
}
