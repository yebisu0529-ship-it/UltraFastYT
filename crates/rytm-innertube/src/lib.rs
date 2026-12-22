//! rytm-innertube — a clean, pure-Rust InnerTube client for YouTube Music
//! (`WEB_REMIX`) and YouTube (`WEB`), plus a multi-tier stream resolver.
//!
//! Modules:
//! - [`url_parser`]: typed parsing of YouTube / YouTube Music URLs.
//! - [`auth`]: the signed-in [`YouTubeAuthSession`] (SAPISIDHASH + cloud
//!   library auth) shared live across every client.
//! - [`music`]: YouTube Music `WEB_REMIX` JSON API client (browse/search/next).
//! - [`album`], [`artist`], [`search`]: catalog pages of YouTube Music.
//! - [`youtube`]: YouTube `WEB` JSON API client + RSS channel feeds
//!   (feature `rustyoutube`).
//! - [`resolver`]: 3-tier audio/video stream resolution with a TTL cache
//!   (InnerTube player → yt-dlp → Invidious).
//! - [`client`]: the unified [`InnerTubeClient`] entry point.
//!
//! All response parsing is done with defensive, panic-free JSON walkers:
//! missing or unexpected fields degrade gracefully instead of unwrapping.

mod cards;
#[cfg(test)]
mod resolve_tests;
mod util;

pub mod album;
pub mod artist;
pub mod auth;
pub mod client;
pub mod error;
pub mod music;
pub mod resolver;
pub mod search;
pub mod url_parser;
#[cfg(feature = "rustyoutube")]
pub mod youtube;

pub use auth::{AuthCookie, SharedAuth, YouTubeAuthSession, shared_auth};
pub use client::InnerTubeClient;
pub use error::{InnerTubeError, Result};
pub use music::{MusicClient, RemotePlaylist};
pub use resolver::{ResolvedStream, ResolverConfig, StreamResolver};
pub use url_parser::{ParsedUrl, parse_timestamp_ms, parse_url};
pub use util::http_client_builder;
#[cfg(feature = "rustyoutube")]
pub use youtube::YouTubeClient;
