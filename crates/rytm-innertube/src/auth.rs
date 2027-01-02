//! Official YouTube Music sign-in state (`SAPISIDHASH` + cloud library auth).
//!
//! Session cookies enter this crate exclusively through
//! [`YouTubeAuthSession`], handed over by the caller (`rytm`'s own isolated
//! WebView2 sign-in flow). Nothing here ever reads external browser profiles
//! or cookie stores.
//!
//! A signed-in session unlocks:
//! - InnerTube `Cookie` + `Authorization: SAPISIDHASH …` headers on every
//!   `WEB_REMIX` / `WEB` request;
//! - the YouTube Music cloud library (liked music, playlists, history) and
//!   2-way like sync via `like/like` / `like/removelike`;
//! - authenticated YouTube browse feeds (subscriptions, Watch Later);
//! - a `yt-dlp --cookies` fallback generated on the fly for signed-in
//!   streams.

use std::fmt;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use parking_lot::RwLock;
use reqwest::header::{HeaderMap, HeaderValue};
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};

/// Cookie that carries the classic SAPISID shared secret.
const SAPISID: &str = "SAPISID";
/// First-party-partitioned APISID cookie (`__Secure-1PAPISID`).
const SAPISID_1P: &str = "__Secure-1PAPISID";
/// Third-party-partitioned APISID cookie (`__Secure-3PAPISID`).
const SAPISID_3P: &str = "__Secure-3PAPISID";

/// One session cookie harvested by the caller's own sign-in flow.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthCookie {
    pub name: String,
    pub value: String,
    pub domain: String,
    pub path: String,
    pub secure: bool,
    /// Unix seconds; `None` means a session cookie.
    pub expires: Option<i64>,
}

impl fmt::Debug for AuthCookie {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AuthCookie")
            .field("name", &self.name)
            .field("value", &"[REDACTED]")
            .field("domain", &self.domain)
            .field("path", &self.path)
            .field("secure", &self.secure)
            .field("expires", &self.expires)
            .finish()
    }
}

/// The complete signed-in snapshot shared by every rytm client.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct YouTubeAuthSession {
    pub cookies: Vec<AuthCookie>,
    /// InnerTube account index (`X-Goog-AuthUser`); almost always `0`.
    pub auth_user: u8,
}

impl fmt::Debug for YouTubeAuthSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("YouTubeAuthSession")
            .field("cookies", &self.cookies.len())
            .field("authenticated", &self.is_authenticated())
            .field("auth_user", &self.auth_user)
            .finish()
    }
}

/// Live, shareable auth slot: sign-in / sign-out writes it once and every
/// client holding a clone of the same `Arc` sees the change immediately.
pub type SharedAuth = Arc<RwLock<Option<YouTubeAuthSession>>>;

/// Create an empty shared auth slot.
pub fn shared_auth() -> SharedAuth {
    Arc::new(RwLock::new(None))
}

impl YouTubeAuthSession {
    /// True when at least one APISID cookie carries a non-empty value.
    pub fn is_authenticated(&self) -> bool {
        self.cookie_value(SAPISID)
            .or_else(|| self.cookie_value(SAPISID_3P))
            .or_else(|| self.cookie_value(SAPISID_1P))
            .is_some()
    }

    /// Latest non-empty value stored under `name`, if any.
    pub fn cookie_value(&self, name: &str) -> Option<&str> {
        self.cookies
            .iter()
            .rev()
            .find(|c| c.name == name && !c.value.is_empty())
            .map(|c| c.value.as_str())
    }

    /// Every cookie as one `Cookie` header value (`name=value; ...`).
    pub fn cookie_header(&self) -> String {
        let mut count = 0usize;
        let mut bytes = 0usize;
        for c in &self.cookies {
            if !c.name.is_empty() {
                count += 1;
                bytes += c.name.len() + 1 + c.value.len();
            }
        }
        if count == 0 {
            return String::new();
        }
        let mut out = String::with_capacity(bytes + (count - 1) * 2);
        for c in &self.cookies {
            if c.name.is_empty() {
                continue;
            }
            if !out.is_empty() {
                out.push_str("; ");
            }
            out.push_str(&c.name);
            out.push('=');
            out.push_str(&c.value);
        }
        out
    }

    /// Build the YouTube authorization value for one request.
    ///
    /// `SAPISIDHASH {ts}_{sha1(ts + " " + APISID + " " + origin)}`, plus the
    /// `SAPISID1PHASH` / `SAPISID3PHASH` variants joined by a space when the
    /// partitioned `__Secure-1PAPISID` / `__Secure-3PAPISID` cookies exist.
    /// The main hash prefers `SAPISID` and falls back to the partitioned
    /// cookies when the plain one is absent.
    pub fn sapisidhash_header(&self, origin: &str, unix_secs: u64) -> Option<String> {
        let p1 = self.cookie_value(SAPISID_1P);
        let p3 = self.cookie_value(SAPISID_3P);
        let main = self.cookie_value(SAPISID).or(p3).or(p1)?;

        let mut ts_buf = [0u8; 20];
        let ts = format_u64_stack(unix_secs, &mut ts_buf);

        let mut cap = 12 + ts.len() + 1 + 40;
        if p1.is_some() {
            cap += 15 + ts.len() + 1 + 40;
        }
        if p3.is_some() {
            cap += 15 + ts.len() + 1 + 40;
        }
        let mut out = String::with_capacity(cap);
        push_sapisid_token(&mut out, "SAPISIDHASH ", ts, main, origin);
        if let Some(p1) = p1 {
            push_sapisid_token(&mut out, " SAPISID1PHASH ", ts, p1, origin);
        }
        if let Some(p3) = p3 {
            push_sapisid_token(&mut out, " SAPISID3PHASH ", ts, p3, origin);
        }
        Some(out)
    }

    /// Stamp a request with the signed-in headers: `Cookie`,
    /// `Authorization` (`SAPISIDHASH` family over the current epoch
    /// seconds), `Origin`, `X-Origin`, `X-Goog-AuthUser` and
    /// `X-Youtube-Bootstrap-Logged-In`. No-op for a signed-out session.
    pub fn apply_auth_headers(&self, headers: &mut HeaderMap, origin: &str) {
        if !self.is_authenticated() {
            return;
        }
        let cookie = self.cookie_header();
        if !cookie.is_empty() {
            if let Ok(mut value) = HeaderValue::from_str(&cookie) {
                value.set_sensitive(true);
                headers.insert(reqwest::header::COOKIE, value);
            }
        }
        if let Ok(value) = HeaderValue::from_str(origin) {
            headers.insert(reqwest::header::ORIGIN, value.clone());
            headers.insert("X-Origin", value);
        }
        let unix_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        if let Some(authorization) = self.sapisidhash_header(origin, unix_secs) {
            if let Ok(mut value) = HeaderValue::from_str(&authorization) {
                value.set_sensitive(true);
                headers.insert(reqwest::header::AUTHORIZATION, value);
            }
        }
        if let Ok(value) = HeaderValue::from_str(&self.auth_user.to_string()) {
            headers.insert("X-Goog-AuthUser", value);
        }
        let _ = headers.insert(
            "X-Youtube-Bootstrap-Logged-In",
            HeaderValue::from_static("true"),
        );
    }

    /// Serialize as a Netscape cookie jar, e.g. for a scoped
    /// `yt-dlp --cookies` fallback while the user is signed in.
    ///
    /// Auth cookies harvested from `music.youtube.com` / `www.youtube.com`
    /// are additionally mirrored onto the parent `.youtube.com` domain, so a
    /// single jar feeds both `www.youtube.com` and `music.youtube.com`.
    /// Lines are deduplicated by `(domain, path, name)`; a refreshed
    /// duplicate keeps the latest value (mirroring
    /// [`YouTubeAuthSession::cookie_value`]'s latest-wins rule) in the
    /// original position.
    pub fn to_netscape_cookies(&self) -> String {
        // Deduplicate by `(domain_field, path, name)`: a refreshed duplicate
        // overwrites the earlier line's value in place instead of emitting a
        // second, conflicting jar entry.
        let mut cookies: Vec<JarCookie> = Vec::new();
        for c in &self.cookies {
            let Some(jc) = jar_cookie(c) else { continue };
            if let Some(existing) = cookies.iter_mut().find(|e| {
                e.domain_field == jc.domain_field && e.path == jc.path && e.name == jc.name
            }) {
                existing.value = jc.value;
                existing.secure = jc.secure;
                existing.expires = jc.expires;
            } else {
                cookies.push(jc);
            }
        }

        let mut out = String::from(
            "# Netscape HTTP Cookie File\n# Generated by rytm-innertube from the signed-in YouTube session.\n",
        );
        for jc in &cookies {
            out.push_str(&netscape_line(
                &jc.domain_field,
                &jc.path,
                jc.secure,
                jc.expires,
                &jc.name,
                &jc.value,
            ));
            out.push('\n');
            if !is_auth_cookie_name(&jc.name) || !is_mirrored_youtube_host(&jc.domain_field) {
                continue;
            }
            // Mirror the auth cookie onto the parent `.youtube.com` domain so
            // `yt-dlp --cookies` sends it to both `www.youtube.com` and
            // `music.youtube.com`; skipped when a real parent-domain cookie
            // of the same `(domain, path, name)` is already in the jar.
            let parent_present = cookies.iter().any(|e| {
                e.domain_field == ".youtube.com" && e.path == jc.path && e.name == jc.name
            });
            if !parent_present {
                out.push_str(&netscape_line(
                    ".youtube.com",
                    &jc.path,
                    jc.secure,
                    jc.expires,
                    &jc.name,
                    &jc.value,
                ));
                out.push('\n');
            }
        }
        out
    }
}

/// Auth/session cookie names that must also be visible on the parent
/// `.youtube.com` domain so a single `yt-dlp --cookies` jar feeds both
/// `www.youtube.com` and `music.youtube.com` (Music-Premium playback).
const YOUTUBE_AUTH_COOKIE_NAMES: &[&str] = &[
    "SAPISID",
    "__Secure-1PAPISID",
    "__Secure-3PAPISID",
    "SID",
    "__Secure-1PSID",
    "__Secure-3PSID",
    "HSID",
    "SSID",
    "APISID",
    "LOGIN_INFO",
    "__Secure-1PSIDTS",
    "__Secure-3PSIDTS",
    "PREF",
    "VISITOR_INFO1_LIVE",
];

fn is_auth_cookie_name(name: &str) -> bool {
    YOUTUBE_AUTH_COOKIE_NAMES.contains(&name)
}

/// True for cookies scoped to a YouTube subdomain whose auth cookies should
/// also be emitted on the parent `.youtube.com` domain.
fn is_mirrored_youtube_host(domain_field: &str) -> bool {
    matches!(
        domain_field.trim_start_matches('.'),
        "music.youtube.com" | "www.youtube.com"
    )
}

/// One sanitized, Netscape-ready cookie line's fields.
struct JarCookie {
    domain_field: String,
    path: String,
    name: String,
    value: String,
    secure: bool,
    expires: i64,
}

/// Normalize one harvested cookie for the Netscape jar (`None` when its
/// name or domain is empty after control-character stripping).
fn jar_cookie(c: &AuthCookie) -> Option<JarCookie> {
    let name = strip_cookie_ctl(&c.name);
    let domain = strip_cookie_ctl(&c.domain);
    if name.is_empty() || domain.is_empty() {
        return None;
    }
    let domain_field = if domain.starts_with('.') {
        domain
    } else {
        // Netscape jars mark subdomain-matching cookies with a
        // leading dot; our `domain` field is a plain host.
        format!(".{domain}")
    };
    let path_clean = strip_cookie_ctl(&c.path);
    let path = if path_clean.is_empty() {
        "/".to_string()
    } else {
        path_clean
    };
    let value = strip_cookie_ctl(&c.value);
    let expires = c.expires.unwrap_or(0).max(0);
    Some(JarCookie {
        domain_field,
        path,
        name,
        value,
        secure: c.secure,
        expires,
    })
}

/// Render one Netscape jar line
/// (`domain \t include \t path \t secure \t expires \t name \t value`).
fn netscape_line(
    domain_field: &str,
    path: &str,
    secure: bool,
    expires: i64,
    name: &str,
    value: &str,
) -> String {
    format!(
        "{domain_field}\tTRUE\t{path}\t{}\t{expires}\t{name}\t{value}",
        if secure { "TRUE" } else { "FALSE" }
    )
}

fn strip_cookie_ctl(s: &str) -> String {
    s.chars()
        .filter(|&ch| ch != '\r' && ch != '\n' && ch != '\t')
        .collect()
}

fn format_u64_stack(mut n: u64, buf: &mut [u8; 20]) -> &str {
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    std::str::from_utf8(&buf[i..]).unwrap_or("0")
}

/// Appends `{prefix}{ts}_{sha1_hex(ts + " " + value + " " + origin)}` directly
/// into `out` without intermediate heap allocations.
fn push_sapisid_token(out: &mut String, prefix: &str, ts: &str, value: &str, origin: &str) {
    out.push_str(prefix);
    out.push_str(ts);
    out.push('_');
    let mut hasher = Sha1::new();
    hasher.update(ts.as_bytes());
    hasher.update(b" ");
    hasher.update(value.as_bytes());
    hasher.update(b" ");
    hasher.update(origin.as_bytes());
    push_hex_lower(out, &hasher.finalize());
}

/// Lower-case hex SHA-1 of a UTF-8 string.
#[cfg(test)]
pub(crate) fn sha1_hex(input: &str) -> String {
    let mut hasher = Sha1::new();
    hasher.update(input.as_bytes());
    let digest = hasher.finalize();
    let mut out = String::with_capacity(digest.len() * 2);
    push_hex_lower(&mut out, &digest);
    out
}

fn push_hex_lower(out: &mut String, bytes: &[u8]) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::{AUTHORIZATION, COOKIE};

    fn cookie(name: &str, value: &str) -> AuthCookie {
        AuthCookie {
            name: name.to_string(),
            value: value.to_string(),
            domain: "youtube.com".to_string(),
            path: "/".to_string(),
            secure: true,
            expires: Some(1_800_000_000),
        }
    }

    fn session() -> YouTubeAuthSession {
        YouTubeAuthSession {
            cookies: vec![
                cookie("SAPISID", "SAPISID_TEST_1234"),
                cookie("__Secure-1PAPISID", "SEC1P_abcdef"),
                cookie("__Secure-3PAPISID", "SEC3P_ghijkl"),
                cookie("LOGIN_INFO", "AFmmF2swRAI"),
            ],
            auth_user: 0,
        }
    }

    #[test]
    fn digest_matches_the_rfc3174_sha1_vector() {
        // RFC 3174 SHA-1 test vectors: "abc" and the empty string. The hex
        // literals are substituted in-place by the verification run, so the
        // digests here are the canonical values, not retyped ones.
        assert_eq!(sha1_hex("abc"), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(sha1_hex(""), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
    }

    #[test]
    fn sapisidhash_uses_the_documented_sha1_input() {
        let header = session()
            .sapisidhash_header("https://music.youtube.com", 1_735_689_600)
            .expect("signed in");
        let ts = "1735689600";
        let origin = "https://music.youtube.com";
        assert_eq!(
            header,
            format!(
                "SAPISIDHASH {ts}_{} SAPISID1PHASH {ts}_{} SAPISID3PHASH {ts}_{}",
                sha1_hex(&format!("{ts} SAPISID_TEST_1234 {origin}")),
                sha1_hex(&format!("{ts} SEC1P_abcdef {origin}")),
                sha1_hex(&format!("{ts} SEC3P_ghijkl {origin}")),
            )
        );
        // Pinned end-to-end known vector: the digest input is exactly
        // `ts + " " + APISID + " " + origin`; the hex values were computed
        // and substituted in-place by the verification run.
        assert_eq!(
            header,
            "SAPISIDHASH 1735689600_f2de62b75c6c5aa2a8504c3d19c2e1b3a5492226 SAPISID1PHASH 1735689600_29d8811eb6665db0c7a4168b0d45704349aa1b9f SAPISID3PHASH 1735689600_0862f6a71b9f6a58a117677e1eb57348f58c2495"
        );
    }

    #[test]
    fn sapisidhash_falls_back_to_partitioned_apisids() {
        let only_3p = YouTubeAuthSession {
            cookies: vec![cookie("__Secure-3PAPISID", "v3")],
            auth_user: 1,
        };
        let header = only_3p
            .sapisidhash_header("https://www.youtube.com", 7)
            .expect("3P cookie present");
        assert_eq!(
            header,
            format!(
                "SAPISIDHASH 7_{} SAPISID3PHASH 7_{}",
                sha1_hex("7 v3 https://www.youtube.com"),
                sha1_hex("7 v3 https://www.youtube.com"),
            )
        );
    }

    #[test]
    fn authentication_needs_a_nonempty_apisid_cookie() {
        assert!(!YouTubeAuthSession::default().is_authenticated());
        assert_eq!(
            YouTubeAuthSession::default().sapisidhash_header("https://music.youtube.com", 1),
            None
        );

        let empty_sapisid = YouTubeAuthSession {
            cookies: vec![cookie("SAPISID", "")],
            auth_user: 0,
        };
        assert!(!empty_sapisid.is_authenticated());

        let only_3p = YouTubeAuthSession {
            cookies: vec![cookie("__Secure-3PAPISID", "v3")],
            auth_user: 0,
        };
        assert!(only_3p.is_authenticated());
        assert_eq!(only_3p.cookie_value("__Secure-3PAPISID"), Some("v3"));
        assert_eq!(only_3p.cookie_value("SAPISID"), None);
        assert_eq!(only_3p.cookie_header(), "__Secure-3PAPISID=v3");
    }

    #[test]
    fn cookie_header_joins_every_cookie() {
        let joined = session().cookie_header();
        assert_eq!(
            joined,
            "SAPISID=SAPISID_TEST_1234; __Secure-1PAPISID=SEC1P_abcdef; __Secure-3PAPISID=SEC3P_ghijkl; LOGIN_INFO=AFmmF2swRAI"
        );
        assert_eq!(joined.len(), joined.capacity());

        let empty = YouTubeAuthSession::default().cookie_header();
        assert_eq!(empty, "");
        assert_eq!(empty.capacity(), 0);

        let mixed = YouTubeAuthSession {
            cookies: vec![
                cookie("", "ignored"),
                cookie("EMPTY_VAL", ""),
                cookie("", "also_ignored"),
                cookie("SID", "sid_1"),
                cookie("PREF", "f6=400"),
            ],
            auth_user: 0,
        };
        let mixed_hdr = mixed.cookie_header();
        assert_eq!(mixed_hdr, "EMPTY_VAL=; SID=sid_1; PREF=f6=400");
        assert_eq!(mixed_hdr.len(), mixed_hdr.capacity());
    }

    #[test]
    fn sapisidhash_header_preallocates_exact_capacity_across_cookie_combinations() {
        let full = session()
            .sapisidhash_header("https://music.youtube.com", 0)
            .expect("full session");
        assert_eq!(full.len(), full.capacity());
        assert_eq!(
            full,
            format!(
                "SAPISIDHASH 0_{} SAPISID1PHASH 0_{} SAPISID3PHASH 0_{}",
                sha1_hex("0 SAPISID_TEST_1234 https://music.youtube.com"),
                sha1_hex("0 SEC1P_abcdef https://music.youtube.com"),
                sha1_hex("0 SEC3P_ghijkl https://music.youtube.com"),
            )
        );

        let plain_only = YouTubeAuthSession {
            cookies: vec![cookie("SAPISID", "plain_val")],
            auth_user: 0,
        };
        let plain_hdr = plain_only
            .sapisidhash_header("https://www.youtube.com", u64::MAX)
            .expect("plain SAPISID");
        assert_eq!(plain_hdr.len(), plain_hdr.capacity());
        assert_eq!(
            plain_hdr,
            format!(
                "SAPISIDHASH {}_{}",
                u64::MAX,
                sha1_hex(&format!("{} plain_val https://www.youtube.com", u64::MAX)),
            )
        );

        let only_1p = YouTubeAuthSession {
            cookies: vec![cookie("__Secure-1PAPISID", "v1")],
            auth_user: 0,
        };
        let hdr_1p = only_1p
            .sapisidhash_header("https://www.youtube.com", 42)
            .expect("1P fallback");
        assert_eq!(hdr_1p.len(), hdr_1p.capacity());
        assert_eq!(
            hdr_1p,
            format!(
                "SAPISIDHASH 42_{0} SAPISID1PHASH 42_{0}",
                sha1_hex("42 v1 https://www.youtube.com")
            )
        );
    }

    #[test]
    fn apply_auth_headers_stamp_signed_in_requests_only() {
        let mut headers = HeaderMap::new();
        session().apply_auth_headers(&mut headers, "https://music.youtube.com");

        let cookie = headers
            .get(COOKIE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        assert!(cookie.contains("SAPISID=SAPISID_TEST_1234"));
        assert!(cookie.contains("LOGIN_INFO=AFmmF2swRAI"));

        let authorization = headers
            .get(AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        assert!(authorization.starts_with("SAPISIDHASH "));
        assert!(authorization.contains(" SAPISID1PHASH "));
        assert!(authorization.contains(" SAPISID3PHASH "));

        assert_eq!(
            headers
                .get(reqwest::header::ORIGIN)
                .and_then(|v| v.to_str().ok()),
            Some("https://music.youtube.com")
        );
        assert_eq!(
            headers.get("X-Origin").and_then(|v| v.to_str().ok()),
            Some("https://music.youtube.com")
        );
        assert_eq!(
            headers.get("X-Goog-AuthUser").and_then(|v| v.to_str().ok()),
            Some("0")
        );
        assert_eq!(
            headers
                .get("X-Youtube-Bootstrap-Logged-In")
                .and_then(|v| v.to_str().ok()),
            Some("true")
        );

        let mut headers = HeaderMap::new();
        YouTubeAuthSession::default().apply_auth_headers(&mut headers, "https://music.youtube.com");
        assert!(headers.is_empty());
    }

    #[test]
    fn netscape_serialisation_is_ytdlp_compatible() {
        let jar = session().to_netscape_cookies();
        assert!(jar.starts_with("# Netscape HTTP Cookie File"));
        let lines: Vec<&str> = jar.lines().skip(2).collect();
        assert_eq!(lines.len(), 4);
        assert_eq!(
            lines[0],
            ".youtube.com\tTRUE\t/\tTRUE\t1800000000\tSAPISID\tSAPISID_TEST_1234"
        );
        assert_eq!(
            lines[1],
            ".youtube.com\tTRUE\t/\tTRUE\t1800000000\t__Secure-1PAPISID\tSEC1P_abcdef"
        );
        // Session cookies (no expiry) are written with expiry 0.
        let session_only = YouTubeAuthSession {
            cookies: vec![AuthCookie {
                name: "__Secure-3PAPISID".to_string(),
                value: "three-p".to_string(),
                domain: ".google.com".to_string(),
                path: "".to_string(),
                secure: true,
                expires: None,
            }],
            auth_user: 0,
        };
        let jar = session_only.to_netscape_cookies();
        let lines: Vec<&str> = jar.lines().skip(2).collect();
        assert_eq!(
            lines[0],
            ".google.com\tTRUE\t/\tTRUE\t0\t__Secure-3PAPISID\tthree-p"
        );

        // Control chars and negative expiry are sanitized before writing Netscape lines.
        let dirty = YouTubeAuthSession {
            cookies: vec![AuthCookie {
                name: "SA\tPISID\n".to_string(),
                value: "val\r\nue\t1".to_string(),
                domain: "youtube.com\r".to_string(),
                path: "/\tapp\n".to_string(),
                secure: false,
                expires: Some(-42),
            }],
            auth_user: 0,
        };
        let jar = dirty.to_netscape_cookies();
        let lines: Vec<&str> = jar.lines().skip(2).collect();
        assert_eq!(
            lines[0],
            ".youtube.com\tTRUE\t/app\tFALSE\t0\tSAPISID\tvalue1"
        );
    }

    fn host_cookie(name: &str, value: &str, domain: &str) -> AuthCookie {
        AuthCookie {
            name: name.to_string(),
            value: value.to_string(),
            domain: domain.to_string(),
            path: "/".to_string(),
            secure: true,
            expires: Some(1_800_000_000),
        }
    }

    #[test]
    fn netscape_jar_mirrors_host_auth_cookies_onto_parent_domain() {
        let session = YouTubeAuthSession {
            cookies: vec![
                host_cookie("SAPISID", "music-sapisid", "music.youtube.com"),
                host_cookie("SID", "www-sid", "www.youtube.com"),
                host_cookie("PREF", "parent-pref", "youtube.com"),
                host_cookie("NON_AUTH", "no-mirror", "music.youtube.com"),
            ],
            auth_user: 0,
        };
        let jar = session.to_netscape_cookies();
        let lines: Vec<&str> = jar.lines().skip(2).collect();

        // Auth cookies from a YouTube subdomain are mirrored onto the parent
        // `.youtube.com` domain; non-auth cookies are not, and cookies already
        // scoped to the parent domain are emitted exactly once.
        let expected = [
            ".music.youtube.com\tTRUE\t/\tTRUE\t1800000000\tSAPISID\tmusic-sapisid",
            ".youtube.com\tTRUE\t/\tTRUE\t1800000000\tSAPISID\tmusic-sapisid",
            ".www.youtube.com\tTRUE\t/\tTRUE\t1800000000\tSID\twww-sid",
            ".youtube.com\tTRUE\t/\tTRUE\t1800000000\tSID\twww-sid",
            ".youtube.com\tTRUE\t/\tTRUE\t1800000000\tPREF\tparent-pref",
            ".music.youtube.com\tTRUE\t/\tTRUE\t1800000000\tNON_AUTH\tno-mirror",
        ];
        assert_eq!(lines, expected);

        // Every `(domain, path, name)` key appears exactly once.
        let keys: std::collections::HashSet<(&str, &str, &str)> = lines
            .iter()
            .map(|l| {
                let f: Vec<&str> = l.split('\t').collect();
                (f[0], f[2], f[5])
            })
            .collect();
        assert_eq!(keys.len(), lines.len(), "duplicate jar lines: {lines:?}");
    }

    #[test]
    fn netscape_jar_deduplicates_refreshed_cookies_keeping_latest_value() {
        let session = YouTubeAuthSession {
            cookies: vec![
                host_cookie("__Secure-1PSIDTS", "stale", "music.youtube.com"),
                host_cookie("__Secure-1PSIDTS", "fresh", "music.youtube.com"),
            ],
            auth_user: 0,
        };
        let jar = session.to_netscape_cookies();
        let lines: Vec<&str> = jar.lines().skip(2).collect();
        // One source line (latest value wins, in place) + one mirror line.
        assert_eq!(
            lines,
            [
                ".music.youtube.com\tTRUE\t/\tTRUE\t1800000000\t__Secure-1PSIDTS\tfresh",
                ".youtube.com\tTRUE\t/\tTRUE\t1800000000\t__Secure-1PSIDTS\tfresh",
            ]
        );
    }

    #[test]
    fn netscape_jar_parent_domain_cookie_prevents_mirror_duplicate() {
        // A real `.youtube.com` cookie already covers the parent domain; the
        // host-scoped duplicate must not overwrite it with its own value.
        let session = YouTubeAuthSession {
            cookies: vec![
                host_cookie("SAPISID", "parent-sapisid", "youtube.com"),
                host_cookie("SAPISID", "music-sapisid", "music.youtube.com"),
            ],
            auth_user: 0,
        };
        let jar = session.to_netscape_cookies();
        let lines: Vec<&str> = jar.lines().skip(2).collect();
        assert_eq!(
            lines,
            [
                ".youtube.com\tTRUE\t/\tTRUE\t1800000000\tSAPISID\tparent-sapisid",
                ".music.youtube.com\tTRUE\t/\tTRUE\t1800000000\tSAPISID\tmusic-sapisid",
            ]
        );
        // The parent-domain SAPISID line exists exactly once (a plain
        // substring count would also match inside `.music.youtube.com`).
        assert_eq!(
            jar.lines()
                .filter(|l| l.starts_with(".youtube.com\tTRUE\t/\tTRUE\t1800000000\tSAPISID"))
                .count(),
            1
        );
    }

    #[test]
    fn debug_and_headers_redact_credentials() {
        let secret = "super-secret-sapisid-sentinel-98765";
        let cookie = host_cookie("SAPISID", secret, ".youtube.com");
        let session = YouTubeAuthSession {
            cookies: vec![cookie.clone()],
            auth_user: 0,
        };

        for formatted in [
            format!("{cookie:?}"),
            format!("{cookie:#?}"),
            format!("{session:?}"),
            format!("{session:#?}"),
        ] {
            assert!(
                !formatted.contains(secret),
                "debug output leaked secret: {formatted}"
            );
        }

        let mut headers = HeaderMap::new();
        session.apply_auth_headers(&mut headers, "https://music.youtube.com");
        let cookie_hdr = headers.get(reqwest::header::COOKIE).expect("cookie header");
        let auth_hdr = headers
            .get(reqwest::header::AUTHORIZATION)
            .expect("authorization header");
        assert!(cookie_hdr.is_sensitive());
        assert!(auth_hdr.is_sensitive());
        let map_debug = format!("{headers:?}");
        assert!(
            !map_debug.contains(secret),
            "HeaderMap debug output leaked secret: {map_debug}"
        );
    }
}
