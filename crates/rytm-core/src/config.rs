//! Configuration loading and saving for rytm.
//!
//! [`ConfigManager`] resolves the per-user configuration directory
//! (`%APPDATA%\RustYouTubeMusic` via [`dirs::config_dir`], or a
//! `rytm-portable` folder beside the executable when portable mode is on)
//! and reads/writes `config.toml` with the `toml` crate. Missing files load
//! as [`AppConfig::default`]; malformed files surface as
//! [`ConfigError::Parse`] from [`ConfigManager::load`], while
//! [`ConfigManager::load_or_default`] tolerates them and falls back to the
//! defaults.

use std::path::{Path, PathBuf};

use crate::types::AppConfig;

/// Folder name used under the OS config directory in normal installs.
pub const APP_DIR_NAME: &str = "RustYouTubeMusic";
/// Folder name created beside the executable in portable mode.
pub const PORTABLE_DIR_NAME: &str = "rytm-portable";
/// File name of the configuration document.
pub const CONFIG_FILE_NAME: &str = "config.toml";

/// Everything that can go wrong while loading or saving the configuration.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    /// `dirs::config_dir` returned `None`, so no app-data location exists.
    #[error("could not resolve the configuration directory (no usable app-data location)")]
    NoConfigDir,
    /// Creating the directory or reading/writing the file failed.
    #[error("configuration i/o error: {0}")]
    Io(#[from] std::io::Error),
    /// Serialising the configuration to TOML failed.
    #[error("failed to serialize configuration: {0}")]
    Serialize(#[from] toml::ser::Error),
    /// The configuration file exists but is not a valid document for
    /// [`AppConfig`].
    #[error("failed to parse configuration: {0}")]
    Parse(#[from] toml::de::Error),
}

/// Resolves and owns the configuration directory and its `config.toml`.
#[derive(Debug, Clone)]
pub struct ConfigManager {
    config_dir: PathBuf,
}

impl ConfigManager {
    /// Build a manager for the default location: `%APPDATA%\RustYouTubeMusic`
    /// (or the OS equivalent), or the portable folder next to the current
    /// executable when `portable` is `true`.
    pub fn new(portable: bool) -> Result<Self, ConfigError> {
        Ok(Self::from_dir(resolve_config_dir(portable)?))
    }

    /// Build a manager around an explicit directory (used by tests and
    /// callers that want full control over the location).
    pub fn from_dir(config_dir: impl Into<PathBuf>) -> Self {
        Self {
            config_dir: config_dir.into(),
        }
    }

    /// The directory holding `config.toml`.
    pub fn config_dir(&self) -> &Path {
        &self.config_dir
    }

    /// Full path of `config.toml` inside the configuration directory.
    pub fn config_path(&self) -> PathBuf {
        self.config_dir.join(CONFIG_FILE_NAME)
    }

    /// Load the configuration. A missing file yields
    /// [`AppConfig::default`]; a malformed file yields
    /// [`ConfigError::Parse`].
    pub fn load(&self) -> Result<AppConfig, ConfigError> {
        let path = self.config_path();
        if !path.exists() {
            return Ok(AppConfig::default());
        }
        let text = std::fs::read_to_string(path)?;
        Ok(toml::from_str(&text)?)
    }

    /// Load the configuration, falling back to [`AppConfig::default`] (with
    /// a `tracing` warning) on any error.
    pub fn load_or_default(&self) -> AppConfig {
        self.load().unwrap_or_else(|error| {
            tracing::warn!(
                %error,
                path = %self.config_path().display(),
                "failed to load config; falling back to defaults"
            );
            AppConfig::default()
        })
    }

    /// Create the configuration directory if needed and write
    /// `config.toml`. `Option` fields set to `None` are omitted from the
    /// document, so the output always parses back losslessly.
    pub fn save(&self, config: &AppConfig) -> Result<(), ConfigError> {
        std::fs::create_dir_all(&self.config_dir)?;
        let text = toml::to_string_pretty(config)?;
        std::fs::write(self.config_path(), text)?;
        Ok(())
    }
}

/// Resolve the configuration directory: the portable folder beside the
/// current executable when `portable` is `true`, otherwise the OS config
/// directory joined with [`APP_DIR_NAME`].
pub fn resolve_config_dir(portable: bool) -> Result<PathBuf, ConfigError> {
    if portable {
        let base = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| PathBuf::from("."));
        Ok(base.join(PORTABLE_DIR_NAME))
    } else {
        dirs::config_dir()
            .map(|base| base.join(APP_DIR_NAME))
            .ok_or(ConfigError::NoConfigDir)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{normalize_theme_id, CustomThemeConfig, EqSettings, CANONICAL_THEMES};
    use std::sync::atomic::{AtomicU32, Ordering};

    static TEMP_COUNTER: AtomicU32 = AtomicU32::new(0);

    /// Unique temporary directory so tests never collide, even in parallel.
    fn temp_dir(tag: &str) -> PathBuf {
        let unique = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "rytm-core-config-{tag}-{}-{unique}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock before epoch")
                .subsec_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn sample_config() -> AppConfig {
        let mut config = AppConfig::default();
        config.locale = "ja".to_string();
        config.theme = "studio-noir".to_string();
        config.cache_max_mb = 4096;
        config.invidious_url = Some("https://inv.example".to_string());
        config.yt_dlp_path = None;
        config.eq = EqSettings {
            enabled: true,
            preset: "Vocal".to_string(),
            bands_db: [1.0, 2.0, 3.0, 0.0, 0.0, 0.0, -1.0, -2.0, -3.0, 0.5],
            loudness_norm: false,
            crossfade_secs: 4.5,
            bass_boost: 3.5,
            ..EqSettings::default()
        };
        config
    }

    #[test]
    fn toml_roundtrip_preserves_every_field() {
        let dir = temp_dir("roundtrip");
        let manager = ConfigManager::from_dir(&dir);
        let config = sample_config();
        manager.save(&config).expect("save config");
        assert!(manager.config_path().is_file());
        let loaded = manager.load().expect("load config");
        assert_eq!(loaded, config);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn roundtrip_keeps_none_fields_none() {
        let dir = temp_dir("none-fields");
        let manager = ConfigManager::from_dir(&dir);
        let config = AppConfig::default(); // invidious_url / yt_dlp_path / cookies_path = None
        manager.save(&config).expect("save config");
        let loaded = manager.load().expect("load config");
        assert_eq!(loaded, config);
        assert_eq!(loaded.invidious_url, None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn eq_settings_deserialize_without_new_audiophile_fields() {
        let legacy_toml = r#"
enabled = true
preset = "Flat"
bands_db = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]
loudness_norm = true
crossfade_secs = 0.0
bass_boost = 0.0
"#;
        let eq: EqSettings = toml::from_str(legacy_toml).expect("legacy eq toml");
        assert!(!eq.pure_direct);
        assert!(eq.true_peak_limiter);
        assert!(eq.auto_headroom);
        assert_eq!(eq.crossfeed, "off");
    }

    #[test]
    fn app_config_deserialize_without_new_fields() {
        let legacy_toml = r#"
locale = "ja"
theme = "obsidian-vinyl"
youtube_axis_enabled = true
audio_engine = "native"
audio_quality = "high"
sponsorblock_music_skip = true
sponsorblock_video_categories = ["sponsor", "intro"]
discord_rpc_enabled = true
tray_hibernate_webview = true
cache_max_mb = 2048

[eq]
enabled = true
preset = "Flat"
bands_db = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]
loudness_norm = true
crossfade_secs = 0.0
bass_boost = 0.0
"#;
        let cfg: AppConfig = toml::from_str(legacy_toml).expect("legacy app config toml");
        assert_eq!(cfg.theme, "obsidian-vinyl");
        assert_eq!(normalize_theme_id(&cfg.theme), "studio-noir");
        assert_eq!(normalize_theme_id("kyoto-paper"), "kyoto-washi");
        assert_eq!(normalize_theme_id("oled-pure"), "oled-ink");
        assert_eq!(normalize_theme_id("phosphor-studio"), "amber-tape");
        assert_eq!(normalize_theme_id("unknown-theme"), "studio-noir");
        assert_eq!(CANONICAL_THEMES.len(), 20);
        for &theme in CANONICAL_THEMES {
            assert_eq!(normalize_theme_id(theme), theme);
        }
        for theme in [
            "cyber-neon",
            "sunset-lofi",
            "emerald-vinyl",
            "aurora-glass",
            "crimson-studio",
            "pastel-cream",
            "ocean-abyss",
            "monochrome-zen",
        ] {
            assert!(CANONICAL_THEMES.contains(&theme));
            assert_eq!(normalize_theme_id(theme), theme);
        }
        assert!(cfg.hide_shorts);
        assert!(!cfg.album_art_adaptive_tint);
        assert_eq!(cfg.audio_output_device, None);
        assert!(!cfg.wasapi_exclusive);
        assert_eq!(cfg.video_preferred_quality, "1080p");
        assert!(cfg.video_sync_native_audio);
        assert_eq!(cfg.ui_density, "standard");
        // A legacy document without a `[custom_theme]` table still loads the
        // stock Custom Theme Extension defaults.
        assert_eq!(cfg.custom_theme, CustomThemeConfig::default());
        assert!(!cfg.custom_theme.enabled);
        assert_eq!(cfg.custom_theme.wallpaper_source, None);
        assert_eq!(cfg.custom_theme.wallpaper_alpha, 0.48);
        assert_eq!(cfg.custom_theme.wallpaper_blur_px, 0.0);
        assert_eq!(cfg.custom_theme.wallpaper_fit, "cover");
        assert_eq!(cfg.custom_theme.surface_alpha, 0.84);
        assert_eq!(cfg.custom_theme.accent_hex, None);
        assert_eq!(cfg.custom_theme.accent_secondary_hex, None);
        assert_eq!(cfg.custom_theme.canvas_hex, None);
        assert_eq!(cfg.custom_theme.custom_css, None);
    }

    #[test]
    fn custom_theme_wallpaper_settings_roundtrip() {
        let dir = temp_dir("custom-theme");
        let manager = ConfigManager::from_dir(&dir);
        let mut config = AppConfig::default();
        config.custom_theme = CustomThemeConfig {
            enabled: true,
            wallpaper_source: Some("https://cdn.example/wall-4k.png".to_string()),
            wallpaper_alpha: 0.55,
            wallpaper_blur_px: 8.0,
            wallpaper_fit: "contain".to_string(),
            surface_alpha: 0.9,
            accent_hex: Some("#ff8800".to_string()),
            accent_secondary_hex: Some("#22ddff".to_string()),
            canvas_hex: Some("#101014".to_string()),
            custom_css: Some(".now-playing { backdrop-filter: blur(4px); }".to_string()),
        };
        manager.save(&config).expect("save config with wallpaper");
        let loaded = manager.load().expect("load config");
        assert_eq!(loaded, config);
        assert_eq!(
            loaded.custom_theme.wallpaper_source.as_deref(),
            Some("https://cdn.example/wall-4k.png")
        );
        assert_eq!(loaded.custom_theme.wallpaper_alpha, 0.55);
        assert_eq!(loaded.custom_theme.wallpaper_blur_px, 8.0);
        assert_eq!(loaded.custom_theme.wallpaper_fit, "contain");
        assert_eq!(loaded.custom_theme.surface_alpha, 0.9);
        assert_eq!(loaded.custom_theme.accent_hex.as_deref(), Some("#ff8800"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn missing_file_loads_default() {
        let dir = temp_dir("missing");
        let manager = ConfigManager::from_dir(&dir);
        assert_eq!(manager.load().expect("load config"), AppConfig::default());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn malformed_file_is_a_parse_error() {
        let dir = temp_dir("malformed");
        let manager = ConfigManager::from_dir(&dir);
        std::fs::write(manager.config_path(), "not [a valid\n= toml {{ doc").expect("write junk");
        match manager.load() {
            Err(ConfigError::Parse(_)) => {}
            other => panic!("expected parse error, got {other:?}"),
        }
        // The tolerant entry point recovers with defaults.
        assert_eq!(manager.load_or_default(), AppConfig::default());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn save_creates_missing_directory() {
        let dir = temp_dir("nested");
        let manager = ConfigManager::from_dir(dir.join("deep").join("nest"));
        manager.save(&AppConfig::default()).expect("save config");
        assert!(manager.config_path().is_file());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn paths_and_portable_resolution() {
        let manager = ConfigManager::from_dir("C:\\somewhere");
        assert_eq!(
            manager.config_path(),
            PathBuf::from("C:\\somewhere").join(CONFIG_FILE_NAME)
        );
        let portable = resolve_config_dir(true).expect("portable dir");
        assert_eq!(portable.file_name().and_then(|name| name.to_str()), Some(PORTABLE_DIR_NAME));
        // Non-portable resolution must at least decide without error on
        // Windows (APPDATA always exists there).
        let normal = resolve_config_dir(false).expect("normal dir");
        assert_eq!(
            normal.file_name().and_then(|name| name.to_str()),
            Some(APP_DIR_NAME)
        );
    }
}
