//! Locale detection and core localized labels.
//!
//! [`Locale::detect`] picks the UI language from the process environment
//! (`LC_ALL`, `LC_MESSAGES`, `LANG`, `LANGUAGE`) and can fall back to the
//! user's system language preferences on Windows and macOS. [`Locale::resolve`]
//! interprets the `locale` field of the config (`"auto"` or a language
//! code). [`Locale::tr`] returns the core labels used by the tray menu and
//! for error toasts.

/// Supported UI languages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Locale {
    En,
    Ja,
}

/// Core labels the shell needs without touching the webview.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Label {
    AppTitle,
    Play,
    Pause,
    Next,
    Previous,
    Quit,
    OpenMusic,
    OpenYouTube,
    HandoffToYouTube,
    HandoffToMusic,
    ShuffleOn,
    ShuffleOff,
    RepeatOff,
    RepeatAll,
    RepeatOne,
    ErrorNetwork,
    ErrorAudioDevice,
    ErrorConfigLoad,
    ErrorCacheFull,
}

#[cfg(windows)]
unsafe extern "system" {
    fn GetUserDefaultUILanguage() -> u16;
}

#[cfg(windows)]
/// `true` when the user's default Windows UI language is Japanese
/// (primary language id 0x11, covers `ja` and `ja-JP`).
fn windows_ui_language_is_japanese() -> bool {
    // SAFETY: GetUserDefaultUILanguage takes no arguments, allocates nothing
    // and only reads the user's language preferences.
    let langid = unsafe { GetUserDefaultUILanguage() };
    langid & 0x03FF == 0x0011
}

impl Locale {
    /// Every supported locale, for iterating menus/tests.
    pub const fn all() -> [Locale; 2] {
        [Locale::En, Locale::Ja]
    }

    /// BCP-47-ish language code of this locale.
    pub const fn code(&self) -> &'static str {
        match self {
            Locale::En => "en",
            Locale::Ja => "ja",
        }
    }

    /// Map a locale/language tag (e.g. `ja`, `ja-JP`, `ja_JP.UTF-8`,
    /// `en-US`, `LANGUAGE`-style `ja:en`) to a [`Locale`], if recognised.
    pub fn from_code(code: &str) -> Option<Locale> {
        let lowered = code.trim().to_ascii_lowercase();
        let first = lowered
            .split(':')
            .map(str::trim)
            .find(|part| !part.is_empty())?;
        let base = first.split(['.', '-', '_']).next().unwrap_or(first);
        if base == "jpn" || base.starts_with("ja") || base.contains("japan") {
            Some(Locale::Ja)
        } else if base.starts_with("en") || base.contains("english") {
            Some(Locale::En)
        } else {
            None
        }
    }

    /// Auto-detect the locale from environment and system settings.
    pub fn detect() -> Locale {
        for key in ["LC_ALL", "LC_MESSAGES", "LANG", "LANGUAGE"] {
            if let Ok(value) = std::env::var(key) {
                if let Some(locale) = Locale::from_code(&value) {
                    return locale;
                }
            }
        }
        #[cfg(windows)]
        if windows_ui_language_is_japanese() {
            return Locale::Ja;
        }
        #[cfg(target_os = "macos")]
        if ["LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .all(|key| std::env::var_os(key).is_none())
            && macos_ui_language_is_japanese()
        {
            return Locale::Ja;
        }
        Locale::En
    }

    /// Resolve the config's `locale` setting: `"auto"` (or empty) detects,
    /// an unrecognised code falls back to detection.
    pub fn resolve(setting: &str) -> Locale {
        match setting.trim().to_ascii_lowercase().as_str() {
            "" | "auto" => Locale::detect(),
            _ => Locale::from_code(setting).unwrap_or_else(Locale::detect),
        }
    }

    /// Localized label for the tray menu / error toasts.
    pub fn tr(&self, label: Label) -> &'static str {
        match (self, label) {
            (Locale::En, Label::AppTitle) => "UltraFastYT",
            (Locale::En, Label::Play) => "Play",
            (Locale::En, Label::Pause) => "Pause",
            (Locale::En, Label::Next) => "Next track",
            (Locale::En, Label::Previous) => "Previous track",
            (Locale::En, Label::Quit) => "Quit",
            (Locale::En, Label::OpenMusic) => "Open Music",
            (Locale::En, Label::OpenYouTube) => "Open YouTube",
            (Locale::En, Label::HandoffToYouTube) => "Continue in YouTube",
            (Locale::En, Label::HandoffToMusic) => "Continue in Music",
            (Locale::En, Label::ShuffleOn) => "Shuffle: On",
            (Locale::En, Label::ShuffleOff) => "Shuffle: Off",
            (Locale::En, Label::RepeatOff) => "Repeat: Off",
            (Locale::En, Label::RepeatAll) => "Repeat: All",
            (Locale::En, Label::RepeatOne) => "Repeat: One",
            (Locale::En, Label::ErrorNetwork) => "Network error - check your connection.",
            (Locale::En, Label::ErrorAudioDevice) => "No audio output device found.",
            (Locale::En, Label::ErrorConfigLoad) => "Could not load settings; using defaults.",
            (Locale::En, Label::ErrorCacheFull) => "Cache limit reached - trimming oldest entries.",

            (Locale::Ja, Label::AppTitle) => "UltraFastYT",
            (Locale::Ja, Label::Play) => "再生",
            (Locale::Ja, Label::Pause) => "一時停止",
            (Locale::Ja, Label::Next) => "次の曲",
            (Locale::Ja, Label::Previous) => "前の曲",
            (Locale::Ja, Label::Quit) => "終了",
            (Locale::Ja, Label::OpenMusic) => "ミュージックを開く",
            (Locale::Ja, Label::OpenYouTube) => "YouTube を開く",
            (Locale::Ja, Label::HandoffToYouTube) => "YouTube で続きを再生",
            (Locale::Ja, Label::HandoffToMusic) => "ミュージックで続きを再生",
            (Locale::Ja, Label::ShuffleOn) => "シャッフル: オン",
            (Locale::Ja, Label::ShuffleOff) => "シャッフル: オフ",
            (Locale::Ja, Label::RepeatOff) => "リピート: オフ",
            (Locale::Ja, Label::RepeatAll) => "リピート: 全曲",
            (Locale::Ja, Label::RepeatOne) => "リピート: 1 曲",
            (Locale::Ja, Label::ErrorNetwork) => "ネットワークエラー。接続を確認してください。",
            (Locale::Ja, Label::ErrorAudioDevice) => "オーディオ出力デバイスが見つかりません。",
            (Locale::Ja, Label::ErrorConfigLoad) => {
                "設定を読み込めなかったため、既定値を使用します。"
            }
            (Locale::Ja, Label::ErrorCacheFull) => {
                "キャッシュ上限に達したため、古い項目を削除します。"
            }
        }
    }
}

#[cfg(target_os = "macos")]
fn macos_ui_language_is_japanese() -> bool {
    let Ok(output) = std::process::Command::new("/usr/bin/defaults")
        .args(["read", "-g", "AppleLanguages"])
        .output()
    else {
        return false;
    };
    let languages = String::from_utf8_lossy(&output.stdout);
    output.status.success()
        && languages
            .trim()
            .strip_prefix('(')
            .and_then(|list| list.strip_suffix(')'))
            .and_then(|list| list.split(',').next())
            .is_some_and(|first| first.trim().trim_matches('"').starts_with("ja"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL_LABELS: &[Label] = &[
        Label::AppTitle,
        Label::Play,
        Label::Pause,
        Label::Next,
        Label::Previous,
        Label::Quit,
        Label::OpenMusic,
        Label::OpenYouTube,
        Label::HandoffToYouTube,
        Label::HandoffToMusic,
        Label::ShuffleOn,
        Label::ShuffleOff,
        Label::RepeatOff,
        Label::RepeatAll,
        Label::RepeatOne,
        Label::ErrorNetwork,
        Label::ErrorAudioDevice,
        Label::ErrorConfigLoad,
        Label::ErrorCacheFull,
    ];

    #[test]
    fn from_code_maps_common_tags() {
        assert_eq!(Locale::from_code("ja"), Some(Locale::Ja));
        assert_eq!(Locale::from_code("ja-JP"), Some(Locale::Ja));
        assert_eq!(Locale::from_code("ja_JP.UTF-8"), Some(Locale::Ja));
        assert_eq!(Locale::from_code("jpn"), Some(Locale::Ja));
        assert_eq!(Locale::from_code("Japanese_Japan.932"), Some(Locale::Ja));
        assert_eq!(Locale::from_code("  JA:en "), Some(Locale::Ja));
        assert_eq!(Locale::from_code("en"), Some(Locale::En));
        assert_eq!(Locale::from_code("en-US"), Some(Locale::En));
        assert_eq!(Locale::from_code("en_GB.UTF-8"), Some(Locale::En));
        assert_eq!(Locale::from_code("fr-FR"), None);
        assert_eq!(Locale::from_code(""), None);
        assert_eq!(Locale::from_code(":"), None);
    }

    #[test]
    fn resolve_honours_auto_and_unknown_codes() {
        assert_eq!(Locale::resolve("ja"), Locale::Ja);
        assert_eq!(Locale::resolve(" JA "), Locale::Ja);
        assert_eq!(Locale::resolve("en"), Locale::En);
        // "auto" (and unknown codes) must yield one of the supported locales.
        for setting in ["auto", "AUTO", "", "xx-XX"] {
            assert!(
                Locale::all().contains(&Locale::resolve(setting)),
                "resolve({setting:?}) must fall back to a supported locale"
            );
        }
    }

    #[test]
    fn detect_returns_a_supported_locale() {
        assert!(Locale::all().contains(&Locale::detect()));
    }

    #[test]
    fn codes_round_trip() {
        for locale in Locale::all() {
            assert_eq!(Locale::from_code(locale.code()), Some(locale));
        }
    }

    #[test]
    fn labels_are_present_and_localized() {
        for locale in Locale::all() {
            for label in ALL_LABELS {
                let text = locale.tr(*label);
                assert!(!text.is_empty(), "{:?}/{:?} must not be empty", locale, label);
            }
        }
        assert_eq!(Locale::En.tr(Label::AppTitle), "UltraFastYT");
        assert_eq!(Locale::Ja.tr(Label::AppTitle), "UltraFastYT");
        assert_eq!(Locale::En.tr(Label::Play), "Play");
        assert_eq!(Locale::Ja.tr(Label::Play), "再生");
        assert_eq!(Locale::Ja.tr(Label::Quit), "終了");
        assert_eq!(Locale::Ja.tr(Label::ErrorAudioDevice), "オーディオ出力デバイスが見つかりません。");
        assert_ne!(Locale::En.tr(Label::Play), Locale::Ja.tr(Label::Play));
        assert_ne!(Locale::En.tr(Label::Quit), Locale::Ja.tr(Label::Quit));
    }
}
