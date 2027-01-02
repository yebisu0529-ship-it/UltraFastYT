//! Pure-Rust clients for the external services used by RustYouTubeMusic /
//! RustYouTube: LRCLIB lyrics, SponsorBlock segment skipping and Discord
//! Rich Presence over the local IPC pipe.
//!
//! Everything here is dependency-light and failure-tolerant: service misses
//! degrade to empty results or silent no-ops, never to a crash or a hung
//! playback thread.

pub mod ai;
pub mod discord;
pub mod error;
pub mod lyrics;
pub mod request_policy;
pub mod sponsorblock;
pub mod talk_translate;

#[cfg(test)]
pub(crate) mod testutil;

pub use rytm_core;

pub use ai::{
    AI_SECRETS_ENTROPY, AI_SECRETS_FILE, AiChatMessage, AiChatRole, AiClient, AiProviderKind,
    AiProviderSettings, AiSecretStore, AiToolCall, AiToolSpec, AiTurnResponse, OAuthPkceSession,
    OAuthTokenSet, PkceChallenge, refresh_oauth_token,
};
pub use discord::{
    Activity, DiscordRpc, build_activity_payload, build_handshake_payload, encode_frame,
};
pub use error::{Result, ServiceError};
pub use lyrics::{LyricsClient, active_line_index, parse_lrc};
pub use sponsorblock::{SponsorBlockClient, build_skip_segments_url, find_active_segment};
pub use talk_translate::{
    CaptionParagraph, PLAMO_CREDIT_FOOTER, PLAMO_CREDIT_LINE, PlamoServerManager,
    format_talk_export, group_vtt_into_paragraphs, split_chat_bubbles, validate_loopback_endpoint,
};

pub mod sheetsage;
pub use sheetsage::{
    SheetSageInstallInfo, SheetSageServerManager, discover_sheetsage_installation,
};
