//! rytm-core: the pure domain core of RustYouTubeMusic.
//!
//! * [`types`] — shared serializable domain types (`PlaybackSnapshot`,
//!   `QueueState`, `AppConfig`, `CustomThemeConfig`, `HandoffPayload`, ...).
//! * [`signal`] — audio signal-path, loudness metering, device, and Cinema sync types.
//! * [`state`] — pure player engine reducer over the snapshot.
//! * [`palette`] — perceptual cover-art palette extraction (Oklab/Oklch).
//! * [`config`] — `config.toml` loading/saving (`ConfigManager`).
//! * [`i18n`] — locale detection and core localized labels.

pub mod config;
pub mod i18n;
pub mod palette;
pub mod signal;
pub mod state;
pub mod types;

pub use signal::*;
pub use types::*;
// Named re-export next to the glob above so the Custom Theme Extension
// contract stays discoverable even if `types` gains submodules.
pub use types::{CustomThemeConfig, UpdateStatus};
