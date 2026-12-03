//! rytm-innertube — a clean, pure-Rust InnerTube client for YouTube Music
//! (`WEB_REMIX`) and YouTube (`WEB`), plus a multi-tier stream resolver.
//!
//! Modules:
//! - [`url_parser`]: typed parsing of YouTube / YouTube Music URLs.
//! - [`auth`]: the signed-in [`YouTubeAuthSession`] (SAPISIDHASH + cloud
//!   library auth) shared live across every client.
//! - [`music`]: YouTube Music `WEB_REMIX` JSON API client (browse/search/next).
//! - [`youtube`]: YouTube `WEB` JSON API client + RSS channel feeds
//!   (feature `rustyoutube`).
//! - [`resolver`]: 3-tier audio/video stream resolution with a TTL cache
//!   (InnerTube player → yt-dlp → Invidious).
//! - [`client`]: the unified [`InnerTubeClient`] entry point.
//!
//! All response parsing is done with defensive, panic-free JSON walkers:
//! missing or unexpected fields degrade gracefully instead of unwrapping.

mod util;

pub mod auth;
pub mod client;
pub mod error;
pub mod music;
pub mod resolver;
pub mod url_parser;
#[cfg(feature = "rustyoutube")]
pub mod youtube;

pub use auth::{shared_auth, AuthCookie, SharedAuth, YouTubeAuthSession};
pub use client::InnerTubeClient;
pub use error::{InnerTubeError, Result};
pub use music::{MusicClient, RemotePlaylist};
pub use resolver::{ResolvedStream, ResolverConfig, StreamResolver};
pub use url_parser::{parse_timestamp_ms, parse_url, ParsedUrl};
#[cfg(feature = "rustyoutube")]
pub use youtube::YouTubeClient;
