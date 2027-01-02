//! Global hotkeys for KODAMA's music axis.
//!
//! Default bindings (all `Ctrl+Alt`, chosen to dodge common browser/editor
//! combos):
//!
//! | Binding           | Action                          |
//! |-------------------|---------------------------------|
//! | `Ctrl+Alt+Space`  | [`HotkeyAction::PlayPause`]     |
//! | `Ctrl+Alt+Right`  | [`HotkeyAction::Next`]          |
//! | `Ctrl+Alt+Left`   | [`HotkeyAction::Prev`]          |
//! | `Ctrl+Alt+M`      | [`HotkeyAction::ToggleMini`]    |
//!
//! # Graceful degradation
//!
//! Registering a binding that another application already owns is **not**
//! fatal: the controller logs a warning for that binding and continues with
//! the rest, so startup never fails because of a hotkey conflict.
//!
//! # Threading
//!
//! On Windows, `global-hotkey` requires a Win32 message loop pumped on the
//! thread that created the manager — same rule as the tray, i.e. create the
//! [`HotkeyController`] on the main thread and call
//! [`HotkeyController::poll`] from the loop's tick.

#[cfg(feature = "desktop")]
use std::collections::HashMap;

#[cfg(feature = "desktop")]
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
#[cfg(feature = "desktop")]
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};

use crate::error::{WinError, WinResult};

/// Actions triggered by the app's global hotkeys.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HotkeyAction {
    /// Toggle play/pause.
    PlayPause,
    /// Next track.
    Next,
    /// Previous track.
    Prev,
    /// Toggle the mini player.
    ToggleMini,
}

impl HotkeyAction {
    /// Every action in registration order.
    pub const ALL: [HotkeyAction; 4] = [
        HotkeyAction::PlayPause,
        HotkeyAction::Next,
        HotkeyAction::Prev,
        HotkeyAction::ToggleMini,
    ];

    /// The global hotkey bound to this action.
    #[cfg(feature = "desktop")]
    pub fn hotkey(self) -> HotKey {
        let mods = Some(Modifiers::CONTROL | Modifiers::ALT);
        match self {
            Self::PlayPause => HotKey::new(mods, Code::Space),
            Self::Next => HotKey::new(mods, Code::ArrowRight),
            Self::Prev => HotKey::new(mods, Code::ArrowLeft),
            Self::ToggleMini => HotKey::new(mods, Code::KeyM),
        }
    }

    /// Human-readable binding, for logs and the settings UI.
    pub fn display(self) -> &'static str {
        match self {
            Self::PlayPause => "Ctrl+Alt+Space",
            Self::Next => "Ctrl+Alt+Right",
            Self::Prev => "Ctrl+Alt+Left",
            Self::ToggleMini => "Ctrl+Alt+M",
        }
    }
}

/// Registers KODAMA's global hotkeys and translates OS events into actions.
#[cfg(feature = "desktop")]
pub struct HotkeyController {
    manager: GlobalHotKeyManager,
    by_id: HashMap<u32, HotkeyAction>,
    registered: Vec<(HotKey, HotkeyAction)>,
}

#[cfg(feature = "desktop")]
impl HotkeyController {
    /// Creates the manager and registers every default binding.
    ///
    /// A binding owned by another application is logged as a warning and
    /// skipped — it stays unregistered, everything else works.
    pub fn new() -> WinResult<Self> {
        let manager = GlobalHotKeyManager::new()
            .map_err(|e| WinError::Hotkey(format!("creating hotkey manager failed: {e}")))?;

        let mut by_id = HashMap::new();
        let mut registered = Vec::new();
        for action in HotkeyAction::ALL {
            let hotkey = action.hotkey();
            match manager.register(hotkey) {
                Ok(()) => {
                    tracing::debug!("global hotkey {} registered", action.display());
                    by_id.insert(hotkey.id(), action);
                    registered.push((hotkey, action));
                }
                Err(e) => {
                    tracing::warn!(
                        "global hotkey {} is owned by another app ({}); continuing without it",
                        action.display(),
                        e
                    );
                }
            }
        }

        Ok(Self {
            manager,
            by_id,
            registered,
        })
    }

    /// Actions whose bindings actually registered (subset of [`HotkeyAction::ALL`]).
    pub fn registered(&self) -> Vec<HotkeyAction> {
        self.registered.iter().map(|(_, action)| *action).collect()
    }

    /// Removes a single binding (e.g. when the user unbinds it in settings).
    /// Unregistering a binding that never registered is an error, not a panic.
    pub fn unregister(&mut self, action: HotkeyAction) -> WinResult<()> {
        let hotkey = action.hotkey();
        self.manager
            .unregister(hotkey)
            .map_err(|e| WinError::Hotkey(format!("unregistering {} failed: {e}", action.display())))?;
        self.by_id.remove(&hotkey.id());
        self.registered.retain(|(hk, _)| hk.id() != hotkey.id());
        Ok(())
    }

    /// Drains pending key events; returns actions for fresh `Pressed`
    /// events only (releases are ignored, so holding a key cannot repeat
    /// — Windows registration also uses `MOD_NOREPEAT`).
    pub fn poll(&self) -> Vec<HotkeyAction> {
        let mut actions = Vec::new();
        while let Ok(event) = GlobalHotKeyEvent::receiver().try_recv() {
            if event.state() == HotKeyState::Pressed {
                if let Some(action) = self.by_id.get(&event.id()) {
                    actions.push(*action);
                }
            }
        }
        actions
    }
}

/// Headless stub controller compiled when `desktop` feature is disabled.
#[cfg(not(feature = "desktop"))]
pub struct HotkeyController;

#[cfg(not(feature = "desktop"))]
impl HotkeyController {
    /// Returns [`WinError::Hotkey`] because the `desktop` feature is disabled.
    pub fn new() -> WinResult<Self> {
        Err(WinError::Hotkey(
            "global hotkeys are disabled (compiled without the `desktop` feature)".into(),
        ))
    }

    /// No bindings are registered in headless builds.
    pub fn registered(&self) -> Vec<HotkeyAction> {
        Vec::new()
    }

    /// Always returns an error in headless builds.
    pub fn unregister(&mut self, action: HotkeyAction) -> WinResult<()> {
        Err(WinError::Hotkey(format!(
            "cannot unregister {} without the `desktop` feature",
            action.display()
        )))
    }

    /// No-op poll returning an empty list.
    pub fn poll(&self) -> Vec<HotkeyAction> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(feature = "desktop")]
    fn bindings_are_stable_and_unique() {
        let mut ids = Vec::new();
        for action in HotkeyAction::ALL {
            let hotkey = action.hotkey();
            assert!(hotkey.mods.contains(Modifiers::CONTROL | Modifiers::ALT));
            ids.push(hotkey.id());
        }
        let unique = ids.iter().collect::<std::collections::HashSet<_>>();
        assert_eq!(unique.len(), ids.len(), "hotkey ids must be unique");
    }

    #[test]
    fn display_strings_match_spec() {
        assert_eq!(HotkeyAction::PlayPause.display(), "Ctrl+Alt+Space");
        assert_eq!(HotkeyAction::Next.display(), "Ctrl+Alt+Right");
        assert_eq!(HotkeyAction::Prev.display(), "Ctrl+Alt+Left");
        assert_eq!(HotkeyAction::ToggleMini.display(), "Ctrl+Alt+M");
    }

    #[test]
    #[cfg(not(feature = "desktop"))]
    fn headless_stub_behaves_cleanly() {
        assert!(HotkeyController::new().is_err());
        let mut ctrl = HotkeyController;
        assert!(ctrl.registered().is_empty());
        assert!(ctrl.unregister(HotkeyAction::PlayPause).is_err());
        assert!(ctrl.poll().is_empty());
    }
}
