//! rytm-core: the pure domain core of RustYouTubeMusic.
//!
//! * [`types`] — shared serializable domain types (`PlaybackSnapshot`,
//!   `QueueState`, `AppConfig`, `CustomThemeConfig`, `HandoffPayload`, ...).
//! * [`signal`] — audio signal-path, loudness metering, device, and Cinema sync types.
//! * [`state`] — pure player engine reducer over the snapshot.
//! * [`palette`] — perceptual cover-art palette extraction (Oklab/Oklch).
//! * [`config`] — `config.toml` loading/saving (`ConfigManager`).
//! * [`i18n`] — locale detection and core localized labels.
//! * [`listening`] — what counts as having listened to a song.
//! * [`recording`] — tells whether two uploads are the same recording.

pub mod chord_chart;
pub mod config;
pub mod copilot;
pub mod hardware;
pub mod i18n;
pub mod listening;
pub mod palette;
pub mod recording;
pub mod request_policy;
pub mod signal;
pub mod state;
pub mod talk_translate;
pub mod types;

pub use chord_chart::*;
pub use hardware::*;
pub use signal::*;
pub use talk_translate::*;
pub use types::*;
// Named re-export next to the glob above so the Custom Theme Extension and
// Waveform contracts stay discoverable even if `types` gains submodules.
pub use types::{
    is_valid_waveform_track_id, CustomThemeConfig, TrackWaveformMap, UpdateStatus, WaveformFxMode,
    WaveformSection, WaveformSectionKind, WaveformUpdate, MAX_WAVEFORM_BEATS, MAX_WAVEFORM_BINS,
    MAX_WAVEFORM_SECTIONS, MAX_WAVEFORM_TRACK_ID_BYTES, MAX_WAVEFORM_WIRE_BYTES, WAVEFORM_VERSION,
};

/// Returns `true` only for globally routable public IP addresses.
///
/// Rejects loopback, RFC1918 private, link-local, CGNAT, documentation, ULA,
/// multicast, unspecified, and IPv4-mapped non-global IPv6 addresses.
pub fn is_global_public_ip(ip: std::net::IpAddr) -> bool {
    use std::net::IpAddr;
    match ip {
        IpAddr::V4(ip) => {
            !ip.is_private()
                && !ip.is_loopback()
                && !ip.is_link_local()
                && !ip.is_documentation()
                && !ip.is_broadcast()
                && !ip.is_unspecified()
                && !matches!(
                    ip.octets(),
                    [0, ..]
                        | [100, 64..=127, ..]
                        | [192, 0, 0, _]
                        | [192, 88, 99, _]
                        | [198, 18..=19, ..]
                        | [224..=255, ..]
                )
        }
        IpAddr::V6(ip) => {
            if let Some(mapped) = ip.to_ipv4_mapped() {
                return is_global_public_ip(IpAddr::V4(mapped));
            }
            matches!(ip.segments(), [0x2000..=0x3fff, ..])
                && !matches!(
                    ip.segments(),
                    [0x2001, 0..=0x01ff | 0x0db8, ..] | [0x2002, ..] | [0x3fff, 0..=0x0fff, ..]
                )
        }
    }
}
