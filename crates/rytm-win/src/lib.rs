//! `rytm-win` — the OS-integration layer of KODAMA (RustYouTubeMusic).
//!
//! Every module is a small, single-purpose controller that the application
//! shell (`rytm-app`) owns on the main thread and polls from its event
//! loop:
//!
//! * [`tray`] — system tray icon + EN/JA context menu,
//! * [`smtc`] — Windows SMTC media surface via `souvlaki`,
//! * [`hotkeys`] — global music hotkeys (`Ctrl+Alt+*`),
//! * [`dwm`] — dark title bar + rounded corners,
//! * [`memory`] — live process RAM reporting,
//! * [`ipc`] — single-instance discovery + CLI command forwarding,
//! * [`dpapi`] — DPAPI-encrypted storage for the Official YouTube Music
//!   login session,
//! * [`icon`] — the programmatic KODAMA vinyl/wave tray icon,
//! * [`error`] — the shared [`WinError`].
//!
//! Modules whose underlying Windows APIs need an HWND degrade gracefully on
//! other platforms: [`dwm`] becomes a logged no-op, and [`smtc`]/[`tray`]
//! rely on souvlaki/tray-icon's own platform backends or return a clean
//! [`WinError`] the caller can ignore.

pub mod audio_output;
pub mod dpapi;
pub mod dwm;
pub mod error;
pub mod hardware;
pub mod hotkeys;
pub mod icon;
pub mod ipc;
pub mod memory;
pub mod power;
pub mod smtc;
pub mod taskbar;
pub mod tray;

pub use audio_output::{classify_audio_device, AudioOutputEvent, AudioOutputWatcher};
pub use dwm::apply_windows_app_icon;
pub use error::{WinError, WinResult};
pub use hotkeys::{HotkeyAction, HotkeyController};
pub use icon::generate_tray_rgba_icon;
pub use ipc::{is_process_alive, InstanceCommand, InstanceGuard, InstanceInfo, InstanceReply};
pub use power::WakeGuard;
pub use smtc::{SmtcAction, SmtcController, SmtcMetadata};
pub use taskbar::{TaskbarProgress, TaskbarProgressState};
pub use tray::{TrayAction, TrayController, TrayLocale};

/// Shared domain types, re-exported so OS-facing code can name them
/// (`rytm_win::rytm_core::PlaybackSnapshot`, …).
pub use rytm_core;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_icon_is_32x32_opaque_rgba() {
        let (rgba, width, height) = generate_tray_rgba_icon();
        assert_eq!((width, height), (32, 32));
        assert_eq!(rgba.len(), (32usize * 32 * 4));

        // Top-left corner pixel is transparent (rounded corner cut).
        assert_eq!(rgba[3], 0);

        // Center pixel (inside the middle wave bar) is fully opaque.
        let center = (16 * 32 + 16) * 4;
        assert_eq!(rgba[center + 3], 255);
    }

    #[test]
    #[cfg(windows)]
    fn process_ram_is_reported() {
        let mb = memory::current_process_ram_mb();
        assert!(
            mb > 0.5,
            "expected a real working set for this test process, got {mb} MiB"
        );
    }

    #[test]
    fn instance_info_serializes() {
        let info = InstanceInfo {
            port: 49152,
            token: "integration-token".to_string(),
            pid: 1234,
        };
        let json = serde_json::to_string(&info).expect("serialize");
        let back: InstanceInfo = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back, info);
        assert!(json.contains("\"port\":49152"));
        assert!(json.contains("\"token\":\"integration-token\""));
    }
}
