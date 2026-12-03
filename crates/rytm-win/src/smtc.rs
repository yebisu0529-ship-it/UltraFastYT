//! System Media Transport Controls (SMTC) integration via `souvlaki`.
//!
//! On Windows this drives the real SMTC surface (media flyout, hardware
//! media keys, Bluetooth headsets) through WinRT; on other platforms
//! souvlaki maps the same calls onto MPRIS / macOS media keys, so the
//! controller stays cross-platform. The only Windows-specific requirement
//! is a valid HWND (`isize`) for `GetForWindow` — without one the
//! constructor fails fast with [`WinError::Smtc`] instead of panicking
//! inside souvlaki.
//!
//! Events from the OS surface arrive on WinRT callback threads; they are
//! funneled through an owned channel and drained synchronously by
//! [`SmtcController::poll`] from the application's event-loop tick.

use std::ffi::c_void;
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::time::Duration;

use souvlaki::{
    MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig,
    SeekDirection,
};

use crate::error::{WinError, WinResult};

/// Commands the OS media surface can ask of the player.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmtcAction {
    /// Start playback.
    Play,
    /// Pause playback.
    Pause,
    /// Toggle play/pause (hardware media key).
    Toggle,
    /// Next track.
    Next,
    /// Previous track.
    Prev,
    /// Stop playback.
    Stop,
    /// Seek forward by the player's default step.
    SeekForward,
    /// Seek backward by the player's default step.
    SeekBackward,
    /// Seek to an absolute position in milliseconds.
    SetPositionMs(u64),
    /// Bring the player UI to the front.
    Raise,
    /// Shut the player down.
    Quit,
}

/// Track metadata published to the OS media surface.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SmtcMetadata {
    /// Track title.
    pub title: String,
    /// Main artist.
    pub artist: Option<String>,
    /// Album name.
    pub album: Option<String>,
    /// Cover-art URL (Windows SMTC loads it itself; `file://` also works).
    pub cover_url: Option<String>,
    /// Track duration in milliseconds.
    pub duration_ms: Option<u64>,
}

/// Owns the souvlaki media controls and the inbound event queue.
pub struct SmtcController {
    controls: Option<MediaControls>,
    rx: Receiver<SmtcAction>,
}

impl SmtcController {
    /// Creates the media controls bound to the main window.
    ///
    /// * Windows: `hwnd_raw` (the HWND as `isize`) is **required** — WinRT's
    ///   `GetForWindow` needs it. Create after the window exists.
    /// * Other platforms: `hwnd_raw` may be `None`; souvlaki ignores it.
    pub fn new(hwnd_raw: Option<isize>) -> WinResult<Self> {
        #[cfg(windows)]
        let hwnd: Option<*mut c_void> = match hwnd_raw {
            Some(raw) if raw != 0 => Some(raw as *mut c_void),
            _ => {
                return Err(WinError::Smtc(
                    "an HWND is required to attach Windows media controls".into(),
                ))
            }
        };
        #[cfg(not(windows))]
        let hwnd: Option<*mut c_void> = hwnd_raw.map(|raw| raw as *mut c_void);

        let mut controls = MediaControls::new(PlatformConfig {
            display_name: "UltraFastYT",
            dbus_name: "kodama",
            hwnd,
        })
        .map_err(|e| WinError::Smtc(format!("creating media controls failed: {e}")))?;

        let (tx, rx) = channel();
        controls
            .attach(move |event| {
                if let Some(action) = map_event(event) {
                    // Unbounded channel + single reader: a send error can
                    // only mean the controller (and its receiver) is gone.
                    let _ = tx.send(action);
                }
            })
            .map_err(|e| WinError::Smtc(format!("attaching media-control handler failed: {e}")))?;

        // Start from a clean slate so the OS surface never shows stale state.
        controls
            .set_playback(MediaPlayback::Stopped)
            .map_err(|e| WinError::Smtc(format!("initializing playback state failed: {e}")))?;

        Ok(Self {
            controls: Some(controls),
            rx,
        })
    }

    /// `true` when real OS media controls are attached (not a stub).
    pub fn is_active(&self) -> bool {
        self.controls.is_some()
    }

    /// Drains pending OS media events. Non-blocking; call from the event loop.
    pub fn poll(&self) -> Vec<SmtcAction> {
        let mut actions = Vec::new();
        loop {
            match self.rx.try_recv() {
                Ok(action) => actions.push(action),
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
            }
        }
        actions
    }

    /// Publishes track metadata; missing fields are shown as blank on the
    /// OS surface. No-op when the controller is inactive.
    pub fn set_metadata(&mut self, metadata: &SmtcMetadata) -> WinResult<()> {
        let Some(controls) = self.controls.as_mut() else {
            return Ok(());
        };
        let md = MediaMetadata {
            title: Some(metadata.title.as_str()),
            artist: metadata.artist.as_deref(),
            album: metadata.album.as_deref(),
            cover_url: metadata.cover_url.as_deref(),
            duration: metadata.duration_ms.map(Duration::from_millis),
        };
        controls
            .set_metadata(md)
            .map_err(|e| WinError::Smtc(format!("updating metadata failed: {e}")))
    }

    /// Publishes the playback state plus current position. No-op when the
    /// controller is inactive.
    pub fn set_state(&mut self, playing: bool, position_ms: u64) -> WinResult<()> {
        let Some(controls) = self.controls.as_mut() else {
            return Ok(());
        };
        let progress = Some(MediaPosition(Duration::from_millis(position_ms)));
        let playback = if playing {
            MediaPlayback::Playing { progress }
        } else {
            MediaPlayback::Paused { progress }
        };
        controls
            .set_playback(playback)
            .map_err(|e| WinError::Smtc(format!("updating playback state failed: {e}")))
    }

    /// Publishes a stopped (empty) state — e.g. when the queue drains. No-op
    /// when the controller is inactive.
    pub fn set_stopped(&mut self) -> WinResult<()> {
        let Some(controls) = self.controls.as_mut() else {
            return Ok(());
        };
        controls
            .set_playback(MediaPlayback::Stopped)
            .map_err(|e| WinError::Smtc(format!("updating playback state failed: {e}")))
    }
}

/// Maps a souvlaki event to a player action; platform-only events that the
/// player cannot act on are dropped with a debug log.
fn map_event(event: MediaControlEvent) -> Option<SmtcAction> {
    use MediaControlEvent as E;
    match event {
        E::Play => Some(SmtcAction::Play),
        E::Pause => Some(SmtcAction::Pause),
        E::Toggle => Some(SmtcAction::Toggle),
        E::Next => Some(SmtcAction::Next),
        E::Previous => Some(SmtcAction::Prev),
        E::Stop => Some(SmtcAction::Stop),
        E::Seek(dir) | E::SeekBy(dir, _) => Some(match dir {
            SeekDirection::Forward => SmtcAction::SeekForward,
            SeekDirection::Backward => SmtcAction::SeekBackward,
        }),
        E::SetPosition(pos) => Some(SmtcAction::SetPositionMs(
            u64::try_from(pos.0.as_millis()).unwrap_or(u64::MAX),
        )),
        E::Raise => Some(SmtcAction::Raise),
        E::Quit => Some(SmtcAction::Quit),
        other => {
            tracing::debug!(?other, "unmapped media-control event");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_smtc_events() {
        use MediaControlEvent as E;
        assert_eq!(map_event(E::Play), Some(SmtcAction::Play));
        assert_eq!(map_event(E::Pause), Some(SmtcAction::Pause));
        assert_eq!(map_event(E::Toggle), Some(SmtcAction::Toggle));
        assert_eq!(map_event(E::Next), Some(SmtcAction::Next));
        assert_eq!(map_event(E::Previous), Some(SmtcAction::Prev));
        assert_eq!(map_event(E::Stop), Some(SmtcAction::Stop));
        assert_eq!(
            map_event(E::Seek(SeekDirection::Forward)),
            Some(SmtcAction::SeekForward)
        );
        assert_eq!(
            map_event(E::SeekBy(SeekDirection::Backward, Duration::from_secs(10))),
            Some(SmtcAction::SeekBackward)
        );
        assert_eq!(
            map_event(E::SetPosition(MediaPosition(Duration::from_millis(1_500)))),
            Some(SmtcAction::SetPositionMs(1_500))
        );
        assert_eq!(map_event(E::Raise), Some(SmtcAction::Raise));
        assert_eq!(map_event(E::Quit), Some(SmtcAction::Quit));
        assert_eq!(map_event(E::SetVolume(0.5)), None);
    }
}
