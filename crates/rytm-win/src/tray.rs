//! System tray icon + context menu for UltraFastYT.
//!
//! # Threading
//!
//! On Windows, `tray-icon` needs a Win32 message loop pumped on the thread
//! that created the [`TrayController`] — for UltraFastYT that is the main thread
//! running the `tao` event loop. Create the controller there, keep it there,
//! and call [`TrayController::poll`] from the loop's tick; it drains both
//! `MenuEvent` and `TrayIconEvent` channels non-blockingly.
//!
//! # Interaction model
//!
//! * left click → [`TrayAction::ShowHide`] (window toggle),
//! * right click → native context menu (EN/JA labels).

use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::error::{WinError, WinResult};
use crate::icon::generate_tray_rgba_icon;

/// Actions the tray can request from the application shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TrayAction {
    /// Toggle the main window's visibility.
    ShowHide,
    /// Toggle playback.
    PlayPause,
    /// Skip to the next track.
    Next,
    /// Skip to the previous track.
    Prev,
    /// Switch between the Music and YouTube axes.
    SwitchAxis,
    /// Toggle the mini player overlay.
    ToggleMini,
    /// Hibernate the webview/UI to save RAM while audio keeps playing.
    HibernateUi,
    /// Quit the application.
    Quit,
}

/// Stable menu-item ids (`MenuId`) mapped 1:1 to [`TrayAction`]s.
const ID_SHOW_HIDE: &str = "rytm.showhide";
const ID_PLAY_PAUSE: &str = "rytm.playpause";
const ID_NEXT: &str = "rytm.next";
const ID_PREV: &str = "rytm.prev";
const ID_SWITCH_AXIS: &str = "rytm.switchaxis";
const ID_TOGGLE_MINI: &str = "rytm.togglemini";
const ID_HIBERNATE_UI: &str = "rytm.hibernateui";
const ID_QUIT: &str = "rytm.quit";

fn menu_id(action: TrayAction) -> &'static str {
    match action {
        TrayAction::ShowHide => ID_SHOW_HIDE,
        TrayAction::PlayPause => ID_PLAY_PAUSE,
        TrayAction::Next => ID_NEXT,
        TrayAction::Prev => ID_PREV,
        TrayAction::SwitchAxis => ID_SWITCH_AXIS,
        TrayAction::ToggleMini => ID_TOGGLE_MINI,
        TrayAction::HibernateUi => ID_HIBERNATE_UI,
        TrayAction::Quit => ID_QUIT,
    }
}

fn action_from_menu_id(id: &str) -> Option<TrayAction> {
    match id {
        ID_SHOW_HIDE => Some(TrayAction::ShowHide),
        ID_PLAY_PAUSE => Some(TrayAction::PlayPause),
        ID_NEXT => Some(TrayAction::Next),
        ID_PREV => Some(TrayAction::Prev),
        ID_SWITCH_AXIS => Some(TrayAction::SwitchAxis),
        ID_TOGGLE_MINI => Some(TrayAction::ToggleMini),
        ID_HIBERNATE_UI => Some(TrayAction::HibernateUi),
        ID_QUIT => Some(TrayAction::Quit),
        _ => None,
    }
}

/// Menu label locale for the tray context menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TrayLocale {
    /// English (default).
    #[default]
    En,
    /// Japanese.
    Ja,
}

impl TrayLocale {
    /// Picks a locale from an RFC-4646-ish code (`"ja"`, `"ja-JP"`, `"en-US"`, …).
    /// Anything that is not Japanese resolves to English.
    pub fn from_code(code: &str) -> Self {
        if code.to_ascii_lowercase().starts_with("ja") {
            Self::Ja
        } else {
            Self::En
        }
    }

    fn labels(self) -> &'static TrayLabels {
        match self {
            Self::En => &EN_LABELS,
            Self::Ja => &JA_LABELS,
        }
    }
}

struct TrayLabels {
    show_hide: &'static str,
    play_pause: &'static str,
    next: &'static str,
    prev: &'static str,
    switch_axis: &'static str,
    toggle_mini: &'static str,
    hibernate_ui: &'static str,
    quit: &'static str,
}

const EN_LABELS: TrayLabels = TrayLabels {
    show_hide: "Show / Hide UltraFastYT",
    play_pause: "Play / Pause",
    next: "Next Track",
    prev: "Previous Track",
    switch_axis: "Switch Music ↔ YouTube",
    toggle_mini: "Toggle Mini Player",
    hibernate_ui: "Hibernate UI",
    quit: "Quit UltraFastYT",
};

const JA_LABELS: TrayLabels = TrayLabels {
    show_hide: "UltraFastYT 表示 / 非表示",
    play_pause: "再生 / 一時停止",
    next: "次の曲",
    prev: "前の曲",
    switch_axis: "Music ↔ YouTube 切替",
    toggle_mini: "ミニプレーヤー切替",
    hibernate_ui: "UI を休止",
    quit: "UltraFastYT 終了",
};

fn label_of(labels: &TrayLabels, action: TrayAction) -> &'static str {
    match action {
        TrayAction::ShowHide => labels.show_hide,
        TrayAction::PlayPause => labels.play_pause,
        TrayAction::Next => labels.next,
        TrayAction::Prev => labels.prev,
        TrayAction::SwitchAxis => labels.switch_axis,
        TrayAction::ToggleMini => labels.toggle_mini,
        TrayAction::HibernateUi => labels.hibernate_ui,
        TrayAction::Quit => labels.quit,
    }
}

const TRAY_ICON_ID: &str = "kodama-tray";

/// Owns the tray icon, its context menu, and the id → action mapping.
///
/// Thread-bound by design (muda menus are `Rc`-based): keep the controller
/// on the thread that created it.
pub struct TrayController {
    tray: TrayIcon,
    items: Vec<(TrayAction, MenuItem)>,
    locale: TrayLocale,
}

impl TrayController {
    /// Builds the tray icon with the default localized tooltip.
    pub fn new(locale: TrayLocale) -> WinResult<Self> {
        Self::build(locale, None)
    }

    /// Builds the tray icon with an explicit tooltip override.
    pub fn with_tooltip(locale: TrayLocale, tooltip: &str) -> WinResult<Self> {
        Self::build(locale, Some(tooltip))
    }

    fn build(locale: TrayLocale, tooltip: Option<&str>) -> WinResult<Self> {
        let (rgba, width, height) = generate_tray_rgba_icon();
        let icon = tray_icon::Icon::from_rgba(rgba, width, height)
            .map_err(|e| WinError::Tray(format!("generated tray icon rgba rejected: {e}")))?;

        let menu = Menu::new();
        let mut items = Vec::new();
        append_menu(&menu, &mut items, locale)?;

        let default_tooltip = "UltraFastYT — YT & YTM UltraFast";
        let tray = TrayIconBuilder::new()
            .with_id(TRAY_ICON_ID)
            .with_menu(Box::new(menu))
            .with_tooltip(tooltip.unwrap_or(default_tooltip))
            .with_icon(icon)
            .with_menu_on_left_click(false)
            .with_menu_on_right_click(true)
            .build()
            .map_err(|e| WinError::Tray(format!("tray icon build failed: {e}")))?;

        Ok(Self {
            tray,
            items,
            locale,
        })
    }

    /// Drains pending tray and menu events into [`TrayAction`]s.
    ///
    /// * `MenuEvent` ids are mapped through the controller's own items, so
    ///   unknown ids (foreign menus, stale events) are ignored.
    /// * A completed left click (`Click` + `Left` + `Up`; `Down` is skipped
    ///   so a drag never toggles) maps to [`TrayAction::ShowHide`].
    /// * Consecutive duplicates within one batch are collapsed, so a single
    ///   user gesture can never double-toggle.
    pub fn poll(&self) -> Vec<TrayAction> {
        let mut actions: Vec<TrayAction> = Vec::new();

        while let Ok(event) = MenuEvent::receiver().try_recv() {
            let id = event.id.as_ref();
            if let Some(action) = self
                .items
                .iter()
                .find(|(_, item)| item.id().as_ref() == id)
                .map(|(action, _)| *action)
                .or_else(|| action_from_menu_id(id))
            {
                push_dedup(&mut actions, action);
            }
        }

        while let Ok(event) = TrayIconEvent::receiver().try_recv() {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                push_dedup(&mut actions, TrayAction::ShowHide);
            }
        }

        actions
    }

    /// Current menu label locale.
    pub fn locale(&self) -> TrayLocale {
        self.locale
    }

    /// Re-labels the menu in place (EN/JA) without rebuilding the tray.
    pub fn set_locale(&mut self, locale: TrayLocale) {
        if locale == self.locale {
            return;
        }
        let labels = locale.labels();
        for (action, item) in &self.items {
            item.set_text(label_of(labels, *action));
        }
        self.locale = locale;
    }

    /// Updates the tray tooltip.
    pub fn set_tooltip(&self, tooltip: &str) -> WinResult<()> {
        self.tray
            .set_tooltip(Some(tooltip))
            .map_err(|e| WinError::Tray(format!("setting tooltip failed: {e}")))
    }
}

fn append_menu(
    menu: &Menu,
    items: &mut Vec<(TrayAction, MenuItem)>,
    locale: TrayLocale,
) -> WinResult<()> {
    let labels = locale.labels();

    let mut push = |action: TrayAction, text: &str| -> WinResult<()> {
        let item = MenuItem::with_id(menu_id(action), text, true, None);
        menu.append(&item).map_err(|e| {
            WinError::Tray(format!("failed to append tray menu item '{text}': {e}"))
        })?;
        items.push((action, item));
        Ok(())
    };
    let separator = || {
        menu.append(&PredefinedMenuItem::separator()).map_err(|e| {
            WinError::Tray(format!("failed to append tray menu separator: {e}"))
        })
    };

    push(TrayAction::ShowHide, labels.show_hide)?;
    separator()?;
    push(TrayAction::PlayPause, labels.play_pause)?;
    push(TrayAction::Next, labels.next)?;
    push(TrayAction::Prev, labels.prev)?;
    separator()?;
    push(TrayAction::SwitchAxis, labels.switch_axis)?;
    push(TrayAction::ToggleMini, labels.toggle_mini)?;
    push(TrayAction::HibernateUi, labels.hibernate_ui)?;
    separator()?;
    push(TrayAction::Quit, labels.quit)?;
    Ok(())
}

fn push_dedup(actions: &mut Vec<TrayAction>, action: TrayAction) {
    if actions.last() != Some(&action) {
        actions.push(action);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locale_code_parsing() {
        assert_eq!(TrayLocale::from_code("ja"), TrayLocale::Ja);
        assert_eq!(TrayLocale::from_code("JA-jp"), TrayLocale::Ja);
        assert_eq!(TrayLocale::from_code("en-US"), TrayLocale::En);
        assert_eq!(TrayLocale::from_code(""), TrayLocale::En);
    }

    #[test]
    fn menu_id_round_trip() {
        let all = [
            TrayAction::ShowHide,
            TrayAction::PlayPause,
            TrayAction::Next,
            TrayAction::Prev,
            TrayAction::SwitchAxis,
            TrayAction::ToggleMini,
            TrayAction::HibernateUi,
            TrayAction::Quit,
        ];
        for action in all {
            assert_eq!(action_from_menu_id(menu_id(action)), Some(action));
        }
        assert_eq!(action_from_menu_id("rytm.unknown"), None);
    }

    #[test]
    fn dedup_collapses_repeats() {
        let mut v = Vec::new();
        push_dedup(&mut v, TrayAction::ShowHide);
        push_dedup(&mut v, TrayAction::ShowHide);
        push_dedup(&mut v, TrayAction::PlayPause);
        push_dedup(&mut v, TrayAction::ShowHide);
        assert_eq!(v, vec![TrayAction::ShowHide, TrayAction::PlayPause, TrayAction::ShowHide]);
    }
}
