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

#[cfg(feature = "desktop")]
use std::ffi::c_void;
#[cfg(feature = "desktop")]
use std::sync::mpsc::{channel, Receiver, TryRecvError};
#[cfg(feature = "desktop")]
use std::time::Duration;

#[cfg(feature = "desktop")]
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
    /// Pre-validated cover-art bytes (PNG/JPEG) uploaded directly to WinRT
    /// `InMemoryRandomAccessStream` when available.
    pub artwork_png: Option<Vec<u8>>,
    /// Whether the active item is a video rather than an audio track.
    pub is_video: bool,
    /// Track duration in milliseconds.
    pub duration_ms: Option<u64>,
}

#[cfg(feature = "desktop")]
impl SmtcMetadata {
    fn cached_artwork(&self) -> Option<&[u8]> {
        self.artwork_png.as_deref().filter(|bytes| !bytes.is_empty())
    }
}

/// Owns the souvlaki media controls and the inbound event queue.
#[cfg(feature = "desktop")]
pub struct SmtcController {
    controls: Option<MediaControls>,
    rx: Receiver<SmtcAction>,
    #[cfg(windows)]
    hwnd_raw: Option<isize>,
}

#[cfg(feature = "desktop")]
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
            dbus_name: "ultrafastyt",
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
            #[cfg(windows)]
            hwnd_raw,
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
            // Avoid letting WinRT re-fetch remote artwork when Windows uploads
            // validated image bytes directly via InMemoryRandomAccessStream.
            // Keep `cover_url` on non-Windows OSes (e.g. MPRIS / macOS).
            cover_url: souvlaki_cover_url_for_platform(metadata, cfg!(windows)),
            duration: metadata.duration_ms.map(Duration::from_millis),
        };
        controls
            .set_metadata(md)
            .map_err(|e| WinError::Smtc(format!("updating metadata failed: {e}")))?;

        #[cfg(windows)]
        if let Some(hwnd_raw) = self.hwnd_raw.filter(|&raw| raw != 0) {
            finish_windows_metadata(metadata, apply_windows_smtc_extras(hwnd_raw, metadata))?;
        }

        Ok(())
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
#[cfg(feature = "desktop")]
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

/// Headless stub controller compiled when `desktop` feature is disabled.
#[cfg(not(feature = "desktop"))]
pub struct SmtcController;

#[cfg(not(feature = "desktop"))]
impl SmtcController {
    /// Returns [`WinError::Smtc`] because the `desktop` feature is disabled.
    pub fn new(_hwnd_raw: Option<isize>) -> WinResult<Self> {
        Err(WinError::Smtc(
            "OS media controls are disabled (compiled without the `desktop` feature)".into(),
        ))
    }

    /// Always `false` in headless builds.
    pub fn is_active(&self) -> bool {
        false
    }

    /// No-op poll returning an empty list.
    pub fn poll(&self) -> Vec<SmtcAction> {
        Vec::new()
    }

    /// No-op metadata update.
    pub fn set_metadata(&mut self, _metadata: &SmtcMetadata) -> WinResult<()> {
        Ok(())
    }

    /// No-op state update.
    pub fn set_state(&mut self, _playing: bool, _position_ms: u64) -> WinResult<()> {
        Ok(())
    }

    /// No-op stopped update.
    pub fn set_stopped(&mut self) -> WinResult<()> {
        Ok(())
    }
}

#[cfg(all(feature = "desktop", windows))]
fn finish_windows_metadata(
    metadata: &SmtcMetadata,
    result: windows_core::Result<()>,
) -> WinResult<()> {
    if let Err(err) = result {
        if metadata.cached_artwork().is_some() {
            return Err(WinError::Smtc(format!(
                "updating WinRT thumbnail failed: {err}"
            )));
        }
        tracing::debug!(%err, "WinRT SMTC extended metadata update failed");
    }
    Ok(())
}

#[cfg(all(feature = "desktop", windows))]
fn apply_windows_smtc_extras(hwnd_raw: isize, metadata: &SmtcMetadata) -> windows_core::Result<()> {
    use windows::{
        Media::{MediaPlaybackType, SystemMediaTransportControls},
        Storage::Streams::{
            DataWriter, InMemoryRandomAccessStream, RandomAccessStreamReference,
        },
        Win32::{Foundation::HWND, System::WinRT::ISystemMediaTransportControlsInterop},
        core::{HSTRING, factory},
    };

    let interop: ISystemMediaTransportControlsInterop =
        factory::<SystemMediaTransportControls, ISystemMediaTransportControlsInterop>()?;
    // SAFETY: `hwnd_raw` identifies the main app window on the UI thread.
    let smtc: SystemMediaTransportControls =
        unsafe { interop.GetForWindow(HWND(hwnd_raw as *mut _)) }?;
    let updater = smtc.DisplayUpdater()?;
    let mut updated = false;

    let current_type = updater.Type()?;
    if metadata.is_video {
        if current_type != MediaPlaybackType::Video {
            updater.SetType(MediaPlaybackType::Video)?;
        }
        let video = updater.VideoProperties()?;
        video.SetTitle(&HSTRING::from(metadata.title.as_str()))?;
        if let Some(artist) = metadata.artist.as_deref() {
            video.SetSubtitle(&HSTRING::from(artist))?;
        }
        updated = true;
    } else if current_type != MediaPlaybackType::Music {
        updater.SetType(MediaPlaybackType::Music)?;
        let music = updater.MusicProperties()?;
        music.SetTitle(&HSTRING::from(metadata.title.as_str()))?;
        if let Some(artist) = metadata.artist.as_deref() {
            music.SetArtist(&HSTRING::from(artist))?;
        }
        if let Some(album) = metadata.album.as_deref() {
            music.SetAlbumTitle(&HSTRING::from(album))?;
        }
        updated = true;
    }

    if let Some(png_bytes) = metadata.cached_artwork() {
        let stream = InMemoryRandomAccessStream::new()?;
        let writer = DataWriter::CreateDataWriter(&stream)?;
        writer.WriteBytes(png_bytes)?;
        writer.StoreAsync()?.join()?;
        writer.FlushAsync()?.join()?;
        let _ = writer.DetachStream()?;
        stream.Seek(0)?;
        let thumb = RandomAccessStreamReference::CreateFromStream(&stream)?;
        updater.SetThumbnail(&thumb)?;
        updated = true;
    } else if metadata.cover_url.is_none() {
        match updater.SetThumbnail(None) {
            Ok(()) => updated = true,
            Err(err) => tracing::debug!(%err, "clearing WinRT thumbnail failed"),
        }
    }

    if updated {
        updater.Update()?;
    }
    Ok(())
}

#[cfg(feature = "desktop")]
fn souvlaki_cover_url_for_platform(
    metadata: &SmtcMetadata,
    windows_upload_supported: bool,
) -> Option<&str> {
    if windows_upload_supported && metadata.cached_artwork().is_some() {
        None
    } else {
        metadata.cover_url.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(all(feature = "desktop", windows))]
    fn smtc_only_retries_extended_update_failures_for_cached_art() {
        let mut metadata = SmtcMetadata::default();
        let failure = || Err(windows_core::Error::from_hresult(windows::Win32::Foundation::E_FAIL));
        assert!(finish_windows_metadata(&metadata, failure()).is_ok());
        metadata.cover_url = Some("cover".into());
        metadata.artwork_png = Some(Vec::new());
        assert_eq!(
            souvlaki_cover_url_for_platform(&metadata, true),
            Some("cover")
        );
        assert!(finish_windows_metadata(&metadata, failure()).is_ok());
        metadata.artwork_png = Some(vec![1]);
        assert!(matches!(
            finish_windows_metadata(&metadata, failure()),
            Err(WinError::Smtc(_))
        ));
        assert!(finish_windows_metadata(&metadata, Ok(())).is_ok());
    }

    #[test]
    #[cfg(feature = "desktop")]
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

    #[test]
    #[cfg(not(feature = "desktop"))]
    fn headless_stub_reports_inactive_and_noops() {
        assert!(SmtcController::new(None).is_err());
        let mut ctrl = SmtcController;
        assert!(!ctrl.is_active());
        assert!(ctrl.poll().is_empty());
        assert!(ctrl.set_metadata(&SmtcMetadata::default()).is_ok());
        assert!(ctrl.set_state(true, 1_000).is_ok());
        assert!(ctrl.set_stopped().is_ok());
    }

    #[test]
    #[cfg(feature = "desktop")]
    fn souvlaki_cover_url_omits_url_only_when_windows_uploads_artwork() {
        let with_bytes = SmtcMetadata {
            title: "Song".into(),
            cover_url: Some("https://lh3.googleusercontent.com/cover.png".into()),
            artwork_png: Some(vec![0x89, 0x50, 0x4e, 0x47]),
            ..SmtcMetadata::default()
        };
        assert_eq!(souvlaki_cover_url_for_platform(&with_bytes, true), None);
        assert_eq!(
            souvlaki_cover_url_for_platform(&with_bytes, false),
            Some("https://lh3.googleusercontent.com/cover.png")
        );

        let without_bytes = SmtcMetadata {
            artwork_png: None,
            ..with_bytes
        };
        assert_eq!(
            souvlaki_cover_url_for_platform(&without_bytes, true),
            Some("https://lh3.googleusercontent.com/cover.png")
        );
    }
}
