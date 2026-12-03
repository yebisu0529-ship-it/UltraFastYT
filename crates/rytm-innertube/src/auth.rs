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

use std::fmt::Write as _;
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthCookie {
    pub name: String,
    pub value: String,
    pub domain: String,
    pub path: String,
    pub secure: bool,
    /// Unix seconds; `None` means a session cookie.
    pub expires: Option<i64>,
}

/// The complete signed-in snapshot shared by every rytm client.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct YouTubeAuthSession {
    pub cookies: Vec<AuthCookie>,
    /// InnerTube account index (`X-Goog-AuthUser`); almost always `0`.
    pub auth_user: u8,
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
        self.cookies
            .iter()
            .filter(|c| !c.name.is_empty())
            .map(|c| format!("{}={}", c.name, c.value))
            .collect::<Vec<_>>()
            .join("; ")
    }

    /// Build the YouTube authorization value for one request.
    ///
    /// `SAPISIDHASH {ts}_{sha1(ts + " " + APISID + " " + origin)}`, plus the
    /// `SAPISID1PHASH` / `SAPISID3PHASH` variants joined by a space when the
    /// partitioned `__Secure-1PAPISID` / `__Secure-3PAPISID` cookies exist.
    /// The main hash prefers `SAPISID` and falls back to the partitioned
    /// cookies when the plain one is absent.
    pub fn sapisidhash_header(&self, origin: &str, unix_secs: u64) -> Option<String> {
        let main = self
            .cookie_value(SAPISID)
            .or_else(|| self.cookie_value(SAPISID_3P))
            .or_else(|| self.cookie_value(SAPISID_1P))?;
        let mut parts = vec![format!("SAPISIDHASH {}", sapisid_value(&main, origin, unix_secs))];
        if let Some(p1) = self.cookie_value(SAPISID_1P) {
            parts.push(format!("SAPISID1PHASH {}", sapisid_value(p1, origin, unix_secs)));
        }
        if let Some(p3) = self.cookie_value(SAPISID_3P) {
            parts.push(format!("SAPISID3PHASH {}", sapisid_value(p3, origin, unix_secs)));
        }
        Some(parts.join(" "))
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
            if let Ok(value) = HeaderValue::from_str(&cookie) {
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
            if let Ok(value) = HeaderValue::from_str(&authorization) {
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
    pub fn to_netscape_cookies(&self) -> String {
        let mut out =
            String::from("# Netscape HTTP Cookie File\n# Generated by rytm-innertube from the signed-in YouTube session.\n");
        for c in &self.cookies {
            let name = strip_cookie_ctl(&c.name);
            let domain = strip_cookie_ctl(&c.domain);
            if name.is_empty() || domain.is_empty() {
                continue;
            }
            let domain_field = if domain.starts_with('.') {
                domain
            } else {
                // Netscape jars mark subdomain-matching cookies with a
                // leading dot; our `domain` field is a plain host.
                format!(".{domain}")
            };
            let path_clean = strip_cookie_ctl(&c.path);
            let path = if path_clean.is_empty() { "/" } else { path_clean.as_str() };
            let value = strip_cookie_ctl(&c.value);
            let expires = c.expires.unwrap_or(0).max(0);
            let _ = writeln!(
                out,
                "{}\t{}\t{}\t{}\t{}\t{}\t{}",
                domain_field,
                "TRUE",
                path,
                if c.secure { "TRUE" } else { "FALSE" },
                expires,
                name,
                value
            );
        }
        out
    }
}

fn strip_cookie_ctl(s: &str) -> String {
    s.chars()
        .filter(|&ch| ch != '\r' && ch != '\n' && ch != '\t')
        .collect()
}

/// `{ts}_{sha1_hex(ts + " " + value + " " + origin)}` — the per-request
/// digest YouTube's `SAPISIDHASH`-family schemes expect.
fn sapisid_value(value: &str, origin: &str, unix_secs: u64) -> String {
    format!("{unix_secs}_{}", sha1_hex(&format!("{unix_secs} {value} {origin}")))
}

/// Lower-case hex SHA-1 of a UTF-8 string.
pub(crate) fn sha1_hex(input: &str) -> String {
    let mut hasher = Sha1::new();
    hasher.update(input.as_bytes());
    hex_lower(&hasher.finalize())
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(HEX[(*b >> 4) as usize] as char);
        out.push(HEX[(*b & 0x0f) as usize] as char);
    }
    out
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
        assert_eq!(session().cookie_header(), "SAPISID=SAPISID_TEST_1234; __Secure-1PAPISID=SEC1P_abcdef; __Secure-3PAPISID=SEC3P_ghijkl; LOGIN_INFO=AFmmF2swRAI");
        assert_eq!(YouTubeAuthSession::default().cookie_header(), "");
    }

    #[test]
    fn apply_auth_headers_stamp_signed_in_requests_only() {
        let mut headers = HeaderMap::new();
        session().apply_auth_headers(&mut headers, "https://music.youtube.com");

        let cookie = headers.get(COOKIE).and_then(|v| v.to_str().ok()).unwrap_or("");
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
        assert_eq!(lines[0], ".youtube.com\tTRUE\t/app\tFALSE\t0\tSAPISID\tvalue1");
    }
}
