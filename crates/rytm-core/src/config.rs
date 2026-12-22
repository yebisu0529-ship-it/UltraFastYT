//! Configuration loading and saving for rytm.
//!
//! [`ConfigManager`] resolves the per-user configuration directory
//! (`%APPDATA%\RustYouTubeMusic` via [`dirs::config_dir`], or a
//! `rytm-portable` folder beside the executable when portable mode is on)
//! and reads/writes `config.toml` with the `toml` crate. Missing files load
//! as [`AppConfig::default`]. [`ConfigManager::load`] reports a malformed file
//! as [`ConfigError::Parse`]; [`ConfigManager::load_or_default`] and
//! [`ConfigManager::open`] keep every value in it that can still be read.

use std::borrow::Cow;
use std::io::{ErrorKind, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use serde::Deserialize as _;
use toml::{Table, Value};

use crate::types::{AppConfig, CinemaPreferences, CustomThemeConfig, EqSettings};

/// Folder name used under the OS config directory in normal installs.
pub const APP_DIR_NAME: &str = "RustYouTubeMusic";
/// Folder name created beside the executable in portable mode.
pub const PORTABLE_DIR_NAME: &str = "rytm-portable";
/// File name of the configuration document.
pub const CONFIG_FILE_NAME: &str = "config.toml";
/// Where a document that could not be read in full is kept.
pub const BROKEN_CONFIG_FILE_NAME: &str = "config.toml.bad";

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
    /// [`AppConfig`]. The source of the error quotes the file, which can hold
    /// addresses and passwords, so the message leaves it out.
    #[error("the configuration file is damaged")]
    Parse(#[from] toml::de::Error),
}

/// What the listener has to know about their saved settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigProblem {
    /// The file was damaged. These values are back at their defaults, everything
    /// else was kept, and the file as it was is still there under
    /// [`BROKEN_CONFIG_FILE_NAME`].
    Repaired { lost: Vec<String> },
    /// The file could not be opened or put aside. Nothing is saved in this
    /// session, so it stays as it is.
    NotSaving,
}

/// Resolves and owns the configuration directory and its `config.toml`.
#[derive(Debug, Clone)]
pub struct ConfigManager {
    config_dir: PathBuf,
    /// Set when saving would destroy settings nobody has read.
    read_only: Arc<AtomicBool>,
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
            read_only: Arc::default(),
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
        let mut config: AppConfig = toml::from_str(&text)?;
        sanitize_config(&mut config);
        Ok(config)
    }

    /// Load what can be read of the configuration and fill the rest with
    /// defaults. Leaves the file alone.
    pub fn load_or_default(&self) -> AppConfig {
        self.read_tolerantly().map_or_else(
            |error| {
                tracing::warn!(%error, path = %self.config_path().display(), "config is not readable");
                AppConfig::default()
            },
            |(config, _)| config,
        )
    }

    /// Load the configuration for a session that will also save it.
    ///
    /// A damaged file is put aside once and replaced by what could be read of
    /// it. When that is not possible, [`Self::save`] does nothing from here on:
    /// the next save would otherwise wipe settings nobody has seen.
    pub fn open(&self) -> (AppConfig, Option<ConfigProblem>) {
        let (config, lost) = match self.read_tolerantly() {
            Ok((config, None)) => return (config, None),
            Ok((config, Some(lost))) => (config, lost),
            Err(error) => {
                tracing::error!(%error, path = %self.config_path().display(), "config is not readable");
                self.read_only.store(true, Ordering::Release);
                return (AppConfig::default(), Some(ConfigProblem::NotSaving));
            }
        };
        tracing::warn!(?lost, "config was damaged; kept what could be read");
        let broken = self.config_dir.join(BROKEN_CONFIG_FILE_NAME);
        let replaced = std::fs::copy(self.config_path(), broken)
            .map_err(ConfigError::from)
            .and_then(|_| self.save(&config));
        if let Err(error) = replaced {
            tracing::error!(%error, "could not put the damaged config aside");
            self.read_only.store(true, Ordering::Release);
            return (config, Some(ConfigProblem::NotSaving));
        }
        (config, Some(ConfigProblem::Repaired { lost }))
    }

    /// The configuration, and the names of the values that were lost when the
    /// file was damaged.
    fn read_tolerantly(&self) -> std::io::Result<(AppConfig, Option<Vec<String>>)> {
        let path = self.config_path();
        let mut tries = 0;
        let bytes = loop {
            match std::fs::read(&path) {
                Ok(bytes) => break bytes,
                Err(error) if error.kind() == ErrorKind::NotFound => {
                    return Ok((AppConfig::default(), None));
                }
                // Backup and virus scanners hold a file for a moment.
                Err(_) if tries < 4 => {
                    tries += 1;
                    std::thread::sleep(Duration::from_millis(40));
                }
                Err(error) => return Err(error),
            }
        };
        let text = String::from_utf8_lossy(&bytes);
        let every_byte_is_text = matches!(text, Cow::Borrowed(_));
        let text = text.trim_start_matches('\u{feff}');
        let (mut config, lost) = match toml::from_str(text) {
            Ok(config) if every_byte_is_text => (config, None),
            parsed => {
                let at = parsed.err().and_then(|error| error.span());
                let line = at.map(|at| 1 + text[..at.start].matches('\n').count());
                tracing::warn!(?line, "config does not parse as a whole");
                let (config, lost) = salvage(text);
                (config, Some(lost))
            }
        };
        sanitize_config(&mut config);
        Ok((config, lost))
    }

    /// Create the configuration directory if needed and atomically write
    /// `config.toml`. `Option` fields set to `None` are omitted from the
    /// document, so the output always parses back losslessly.
    pub fn save(&self, config: &AppConfig) -> Result<(), ConfigError> {
        if self.read_only.load(Ordering::Acquire) {
            tracing::debug!("settings are not saved in this session");
            return Ok(());
        }
        std::fs::create_dir_all(&self.config_dir)?;
        let mut normalized = config.clone();
        sanitize_config(&mut normalized);
        let text = toml::to_string_pretty(&normalized)?;
        write_atomic(&self.config_path(), text.as_bytes(), rename_with_av_retry)?;
        Ok(())
    }
}

/// Keeps every value of a damaged document that can still be read. Returns the
/// names of the others.
fn salvage(text: &str) -> (AppConfig, Vec<String>) {
    let mut lost = Vec::new();
    let mut kept = Table::try_from(AppConfig::default()).expect("the defaults serialize");
    let found = text
        .parse::<Table>()
        .unwrap_or_else(|_| read_statements(text, &kept, &mut lost));
    adopt(&mut kept, &mut Vec::new(), found, &mut lost);
    let config = AppConfig::deserialize(kept).expect("every value was tried");
    (config, lost)
}

/// Takes over the values that fit the configuration. Of a table that does not
/// fit as a whole, the entries that do.
fn adopt(kept: &mut Table, path: &mut Vec<String>, found: Table, lost: &mut Vec<String>) {
    for (key, value) in found {
        let mut attempt = kept.clone();
        table_at(&mut attempt, path).insert(key.clone(), value.clone());
        path.push(key);
        if is_readable(&value) && AppConfig::deserialize(attempt.clone()).is_ok() {
            *kept = attempt;
        } else if let Value::Table(entries) = value {
            adopt(kept, path, entries, lost);
        } else {
            lost.push(path.join("."));
        }
        path.pop();
    }
}

/// Whether every text in it is what was saved. A byte that is no text reads as U+FFFD.
fn is_readable(value: &Value) -> bool {
    match value {
        Value::String(text) => !text.contains('\u{fffd}'),
        Value::Array(items) => items.iter().all(is_readable),
        Value::Table(entries) => entries.values().all(is_readable),
        _ => true,
    }
}

/// The table at `path`, created where it is missing.
fn table_at<'a>(root: &'a mut Table, path: &[String]) -> &'a mut Table {
    path.iter().fold(root, |table, key| {
        let entry = table
            .entry(key.clone())
            .or_insert_with(|| Value::Table(Table::new()));
        if !entry.is_table() {
            *entry = Value::Table(Table::new());
        }
        entry.as_table_mut().expect("made a table above")
    })
}

/// Settings without a default, which only ever get into the file by hand.
const HAND_WRITTEN: [&str; 3] = ["invidious_url", "yt_dlp_path", "cookies_path"];

/// Reads a document that is not valid TOML one statement at a time and skips
/// the ones it cannot read.
fn read_statements(text: &str, known: &Table, lost: &mut Vec<String>) -> Table {
    let mut found = Table::new();
    // `None` below a heading that names no known section: its values have no home.
    let mut section = Some(Vec::new());
    for statement in split_statements(text) {
        let name = statement
            .split(['=', '\n'])
            .next()
            .unwrap_or_default()
            .trim();
        if name.starts_with('[') {
            let heading = name.split('#').next().unwrap_or_default();
            let heading = heading.trim().trim_matches(['[', ']', ' ', '"']);
            section = known
                .get(heading)
                .is_some_and(Value::is_table)
                .then(|| vec![heading.to_owned()]);
        } else if let Some(section) = &section {
            match statement.parse::<Table>() {
                Ok(values) => table_at(&mut found, section).extend(values),
                Err(_) => {
                    let table = section
                        .iter()
                        .try_fold(known, |table, key| table.get(key)?.as_table());
                    let word = name.split(|c| !is_key_char(c)).next().unwrap_or_default();
                    let lost_name = if starts_with_key(&statement) {
                        name
                    } else if table.is_some_and(|table| table.contains_key(word))
                        || section.is_empty() && HAND_WRITTEN.contains(&word)
                    {
                        word
                    } else {
                        // No setting. What it says stays out of the names, and so of the log.
                        continue;
                    };
                    let mut path = section.clone();
                    path.push(lost_name.to_owned());
                    lost.push(path.join("."));
                }
            }
        }
    }
    found
}

fn is_key_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '"')
}

fn starts_with_key(line: &str) -> bool {
    let line = line.trim_start();
    let after_key = line.trim_start_matches(is_key_char);
    after_key.len() < line.len() && after_key.trim_start().starts_with('=')
}

/// Splits a document into statements. One ends where it can be read by itself, or
/// where the next line starts with a heading or a `key =`. Lines in between belong
/// to it: a list, or a long text.
fn split_statements(text: &str) -> Vec<String> {
    let starts_statement = |line: &str| {
        let heading = line.trim_start().strip_prefix('[');
        let heading = heading.and_then(|rest| rest.chars().next());
        starts_with_key(line)
            || heading.is_some_and(|first| first.is_ascii_alphabetic() || first == '[')
    };
    let is_complete = |statement: &String| statement.parse::<Table>().is_ok();
    let mut statements: Vec<String> = Vec::new();
    let mut long_text = None;
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        if long_text.is_none() && starts_statement(line)
            || statements.last().is_none_or(is_complete)
        {
            statements.push(String::new());
        }
        // One that never closes would take every setting below along.
        long_text =
            long_text_after(line, long_text).filter(|quotes| is_closed(lines.clone(), quotes));
        let statement = statements.last_mut().expect("pushed above");
        statement.push_str(line);
        statement.push('\n');
    }
    statements
}

/// The quotes of the long text that is still open after `line`, when `open` is
/// what was open before it. Quotes in a comment or in an ordinary text open
/// nothing.
fn long_text_after(line: &str, mut open: Option<&'static str>) -> Option<&'static str> {
    const LONG: [&str; 2] = ["\"\"\"", "'''"];
    let mut rest = line;
    loop {
        if let Some(quotes) = open {
            let Some(outside) = after_quotes(rest, quotes) else {
                return open;
            };
            rest = outside;
        }
        let at = rest.find(['#', '"', '\''])?;
        rest = &rest[at..];
        if rest.starts_with('#') {
            return None;
        }
        open = LONG.into_iter().find(|quotes| rest.starts_with(quotes));
        rest = match open {
            Some(quotes) => &rest[quotes.len()..],
            // An ordinary text ends on its line, or is broken.
            None => after_quotes(&rest[1..], &rest[..1])?,
        };
    }
}

/// Whether the next `quotes` in `lines` end a long text. After a value's equals sign
/// they begin another one.
fn is_closed<'a>(mut lines: impl Iterator<Item = &'a str>, quotes: &str) -> bool {
    let next = lines.find(|line| after_quotes(line, quotes).is_some());
    next.is_some_and(|line| {
        let value = line.split_once('=').map_or("", |(_, value)| value);
        !(starts_with_key(line) && value.trim_start().starts_with(quotes))
    })
}

/// What follows the closing `quotes`. A backslash protects the next character
/// between double quotes.
fn after_quotes<'a>(text: &'a str, quotes: &str) -> Option<&'a str> {
    let mut rest = text;
    while !rest.starts_with(quotes) {
        let mut chars = rest.chars();
        if chars.next()? == '\\' && quotes.starts_with('"') {
            chars.next();
        }
        rest = chars.as_str();
    }
    Some(&rest[quotes.len()..])
}

pub fn normalize_output_device(id: Option<&str>) -> Option<&str> {
    id.map(str::trim)
        .filter(|id| !id.is_empty() && !id.eq_ignore_ascii_case("default"))
}

pub fn parse_sheetsage_loopback_endpoint(raw: &str) -> Option<(&str, Option<u16>)> {
    let (scheme, authority) = raw.trim().split_once("://")?;
    if !scheme.eq_ignore_ascii_case("http") {
        return None;
    }
    let authority = authority.strip_suffix('/').unwrap_or(authority);
    let (host, port) = if authority.ends_with(']') {
        (authority, None)
    } else if let Some((host, port)) = authority.rsplit_once(':') {
        if port.is_empty() || !port.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let port = port.parse().ok()?;
        if port == 0 {
            return None;
        }
        (host, Some(port))
    } else {
        (authority, None)
    };
    let host = if host.eq_ignore_ascii_case("localhost") {
        "localhost"
    } else if matches!(host, "127.0.0.1" | "[::1]") {
        host
    } else {
        return None;
    };
    Some((host, port))
}

pub fn sanitize_config(config: &mut AppConfig) {
    sanitize_config_floats(config);
    config.audio_output_device =
        normalize_output_device(config.audio_output_device.as_deref()).map(str::to_owned);
    config.cinema.caption_size_percent =
        CinemaPreferences::nearest_caption_size(config.cinema.caption_size_percent);
    let ep = config.sheetsage.endpoint.trim();
    config.sheetsage.endpoint = if parse_sheetsage_loopback_endpoint(ep).is_none() {
        crate::DEFAULT_SHEETSAGE_ENDPOINT.to_string()
    } else {
        ep.to_string()
    };
    config.sheetsage.threads = config.sheetsage.threads.min(32);
    if config.sheetsage.idle_unload_secs != 0 {
        config.sheetsage.idle_unload_secs = config.sheetsage.idle_unload_secs.clamp(60, 86_400);
    }
}

/// Replaces non-finite (`NaN`/`Infinity`) floats with field defaults and clamps
/// all numeric config parameters to their valid ranges.
pub fn sanitize_config_floats(config: &mut AppConfig) {
    config.stage.font_scale = normalize_f32(config.stage.font_scale, 1.0, 0.75, 1.75);
    let theme_defaults = CustomThemeConfig::default();
    config.custom_theme.wallpaper_alpha = normalize_f32(
        config.custom_theme.wallpaper_alpha,
        theme_defaults.wallpaper_alpha,
        0.0,
        1.0,
    );
    config.custom_theme.wallpaper_blur_px = normalize_f32(
        config.custom_theme.wallpaper_blur_px,
        theme_defaults.wallpaper_blur_px,
        0.0,
        64.0,
    );
    config.custom_theme.surface_alpha = normalize_f32(
        config.custom_theme.surface_alpha,
        theme_defaults.surface_alpha,
        0.35,
        1.0,
    );

    let eq_defaults = EqSettings::default();
    for (idx, band) in config.eq.bands_db.iter_mut().enumerate() {
        *band = normalize_f32(*band, eq_defaults.bands_db[idx], -12.0, 12.0);
    }
    config.eq.crossfade_secs = normalize_f32(
        config.eq.crossfade_secs,
        eq_defaults.crossfade_secs,
        0.0,
        12.0,
    );
    config.eq.bass_boost = normalize_f32(config.eq.bass_boost, eq_defaults.bass_boost, 0.0, 12.0);
}

fn normalize_f32(value: f32, default: f32, min: f32, max: f32) -> f32 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        default.clamp(min, max)
    }
}

fn temp_config_path(dest: &Path) -> PathBuf {
    static TMP_SEQ: AtomicU64 = AtomicU64::new(1);
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let mut name = dest.as_os_str().to_os_string();
    name.push(format!(".{}.{seq}.tmp", std::process::id()));
    PathBuf::from(name)
}

fn write_atomic<F>(dest: &Path, bytes: &[u8], rename_fn: F) -> std::io::Result<()>
where
    F: FnOnce(&Path, &Path) -> std::io::Result<()>,
{
    let tmp = temp_config_path(dest);
    let write_result = (|| -> std::io::Result<()> {
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(bytes)?;
        file.flush()?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(err) = write_result {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    if let Err(err) = rename_fn(&tmp, dest) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

fn rename_with_av_retry(from: &Path, to: &Path) -> std::io::Result<()> {
    match std::fs::rename(from, to) {
        Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => {
            std::thread::sleep(std::time::Duration::from_millis(50));
            std::fs::rename(from, to)
        }
        result => result,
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
    use crate::types::{
        CANONICAL_THEMES, CustomThemeConfig, EqSettings, WaveformFxMode, normalize_theme_id,
    };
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

    #[test]
    fn legacy_default_output_follows_system_after_reload() {
        let dir = temp_dir("output");
        let manager = ConfigManager::from_dir(&dir);
        for (raw, want) in [
            (" default ", None),
            ("DeFaULT", None),
            ("  ", None),
            (" device-42 ", Some("device-42")),
        ] {
            let old = AppConfig {
                audio_output_device: Some(raw.to_owned()),
                ..AppConfig::default()
            };
            std::fs::write(manager.config_path(), toml::to_string(&old).unwrap()).unwrap();
            let loaded = manager.load().unwrap();
            assert_eq!(loaded.audio_output_device.as_deref(), want);
            manager.save(&loaded).unwrap();
            assert_eq!(manager.load().unwrap().audio_output_device.as_deref(), want);
        }
        std::fs::remove_file(manager.config_path()).unwrap();
        std::fs::remove_dir(dir).unwrap();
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
        assert_eq!(cfg.waveform_fx_mode, WaveformFxMode::Dynamic);
        assert!(cfg.bluetooth_music_mode);
        assert_eq!(cfg.stage, crate::StagePreferences::default());
        assert!(cfg.cinema.autoplay);
        assert_eq!(cfg.cinema.caption_size_percent, 100);
        assert!(cfg.cinema.ambient_mode);
    }

    #[test]
    fn cinema_preferences_survive_a_cold_start() {
        let dir = temp_dir("cinema");
        let manager = ConfigManager::from_dir(&dir);
        let mut cfg = AppConfig {
            cinema: CinemaPreferences {
                autoplay: false,
                caption_size_percent: 150,
                ambient_mode: false,
            },
            ..AppConfig::default()
        };
        manager.save(&cfg).unwrap();
        assert_eq!(ConfigManager::from_dir(&dir).load().unwrap(), cfg);
        for (requested, expected) in [(0, 50), (120, 100), (130, 150), (260, 300), (9_000, 400)] {
            cfg.cinema.caption_size_percent = requested;
            manager.save(&cfg).unwrap();
            assert_eq!(
                manager.load().unwrap().cinema.caption_size_percent,
                expected
            );
        }
        let partial: CinemaPreferences =
            toml::from_str("autoplay = false\nlater_setting = 'future'").unwrap();
        assert_eq!(
            partial,
            CinemaPreferences {
                autoplay: false,
                ..CinemaPreferences::default()
            }
        );
        std::fs::remove_file(manager.config_path()).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn output_and_stage_preferences_survive_a_cold_start() {
        use crate::{LyricsDisplayMode, StagePreferences, VisualizerMode};
        let dir = temp_dir("stage");
        let manager = ConfigManager::from_dir(&dir);
        let mut cfg = AppConfig {
            bluetooth_music_mode: false,
            stage: StagePreferences {
                visualizer: VisualizerMode::NeonBar,
                lyrics: LyricsDisplayMode::Kinetic,
                focus_lyrics: LyricsDisplayMode::Calm,
                font_scale: 1.375,
            },
            ..AppConfig::default()
        };
        manager.save(&cfg).unwrap();
        assert_eq!(ConfigManager::from_dir(&dir).load().unwrap(), cfg);
        for (requested, expected) in [(f32::NAN, 1.0), (0.1, 0.75), (9.0, 1.75)] {
            cfg.stage.font_scale = requested;
            manager.save(&cfg).unwrap();
            assert_eq!(manager.load().unwrap().stage.font_scale, expected);
        }
        let newer: StagePreferences =
            toml::from_str("visualizer = 'hologram'\nlyrics = 'future'").unwrap();
        assert_eq!(newer, StagePreferences::default());
        cfg.stage.lyrics = LyricsDisplayMode::ChordChart;
        cfg.stage.focus_lyrics = LyricsDisplayMode::ChordChart;
        cfg.sheetsage.enabled = true;
        cfg.sheetsage.threads = 99;
        cfg.sheetsage.endpoint = "  ".to_string();
        manager.save(&cfg).unwrap();
        let reloaded = manager.load().unwrap();
        assert_eq!(reloaded.stage.lyrics, LyricsDisplayMode::ChordChart);
        assert_eq!(reloaded.stage.focus_lyrics, LyricsDisplayMode::ChordChart);
        assert!(reloaded.sheetsage.enabled);
        assert_eq!(reloaded.sheetsage.threads, 32);
        assert_eq!(
            reloaded.sheetsage.endpoint,
            crate::DEFAULT_SHEETSAGE_ENDPOINT
        );
        std::fs::remove_file(manager.config_path()).unwrap();
        std::fs::remove_dir(dir).unwrap();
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

    /// A listener's own settings: none of these values is a default.
    fn personal_config() -> AppConfig {
        let mut config = sample_config();
        config.glass_mode = crate::GlassMode::Dark;
        config.waveform_fx_mode = WaveformFxMode::Subtle;
        config.stage.font_scale = 1.25;
        config.window_placement.width = Some(1_500.0);
        config.autoplay_radio = false;
        config.sponsorblock_video_categories = vec!["intro".into(), "outro".into()];
        config.custom_theme.custom_css = Some("a {\ntheme = 1\n[data-x] {}\n}\n".into());
        config
    }

    #[test]
    fn a_damaged_file_loses_only_the_values_that_cannot_be_read() {
        let saved = toml::to_string_pretty(&personal_config()).unwrap();
        let with = |old: &str, new: &str| {
            assert!(saved.contains(old), "{old}\n{saved}");
            saved.replacen(old, new, 1)
        };
        type Change = fn(&mut AppConfig);
        let nothing: Change = |_| {};
        let cases: Vec<(&str, String, &[&str], Change)> = vec![
            (
                "one value of the wrong type",
                with("cache_max_mb = 4096", "cache_max_mb = \"lots\""),
                &["cache_max_mb"],
                |c| c.cache_max_mb = 2048,
            ),
            (
                "a wrong value inside a section",
                with("crossfade_secs = 4.5", "crossfade_secs = \"soft\""),
                &["eq.crossfade_secs"],
                |c| c.eq.crossfade_secs = 0.0,
            ),
            (
                "a list that is too short",
                with("    0.5,\n]", "]"),
                &["eq.bands_db"],
                |c| c.eq.bands_db = [0.0; 10],
            ),
            (
                "a missing quote",
                with("theme = \"studio-noir\"", "theme = \"studio-noir"),
                &["theme"],
                nothing,
            ),
            (
                "a list that never closes",
                with("    \"outro\",\n]", "    \"outro\","),
                &["sponsorblock_video_categories"],
                |c| {
                    c.sponsorblock_video_categories =
                        AppConfig::default().sponsorblock_video_categories
                },
            ),
            (
                "a line that is no setting",
                with(
                    "autoplay_radio = false",
                    "autoplay_radio = false\nMY-SECRET-TOKEN pasted here",
                ),
                &[],
                nothing,
            ),
            (
                "three quotes in a comment, then a broken value",
                with(
                    "cache_max_mb = 4096",
                    "cache_max_mb = lots # not \"\"\" a text",
                ),
                &["cache_max_mb"],
                |c| c.cache_max_mb = 2048,
            ),
            (
                "a setting without its equals sign",
                with("autoplay_radio = false", "autoplay_radio false"),
                &["autoplay_radio"],
                |c| c.autoplay_radio = true,
            ),
            (
                "a colon instead of the equals sign",
                with("autoplay_radio = false", "autoplay_radio: false"),
                &["autoplay_radio"],
                |c| c.autoplay_radio = true,
            ),
            (
                "a colon and no space",
                with("autoplay_radio = false", "autoplay_radio:false"),
                &["autoplay_radio"],
                |c| c.autoplay_radio = true,
            ),
            (
                "a long text that never closes",
                with("theme = \"studio-noir\"", "theme = \"\"\"studio-noir"),
                &["theme"],
                nothing,
            ),
            (
                "a heading that never closes",
                with("[stage]", "[stage"),
                &[],
                nothing,
            ),
            (
                "a line that was typed twice",
                with("locale = \"ja\"", "locale = \"en\"\nlocale = \"ja\""),
                &[],
                nothing,
            ),
        ];
        for (what, text, lost, change) in cases {
            let dir = temp_dir("damaged");
            let manager = ConfigManager::from_dir(&dir);
            std::fs::write(manager.config_path(), &text).unwrap();
            assert!(
                manager.load().is_err(),
                "{what}: the file is meant to be broken"
            );
            let mut expected = personal_config();
            change(&mut expected);

            let (config, problem) = manager.open();
            assert_eq!(config, expected, "{what}");
            let lost = lost.iter().map(|name| (*name).to_owned()).collect();
            assert_eq!(problem, Some(ConfigProblem::Repaired { lost }), "{what}");
            let kept_aside = std::fs::read_to_string(dir.join(BROKEN_CONFIG_FILE_NAME)).unwrap();
            assert_eq!(kept_aside, text, "{what}");
            // The next start finds nothing to repair, and the backup stays.
            assert_eq!(manager.open(), (expected, None), "{what}");
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn an_unreadable_byte_costs_the_value_it_is_in_and_the_file_stays_as_it_was() {
        let dir = temp_dir("bytes");
        let manager = ConfigManager::from_dir(&dir);
        let mut saved = personal_config();
        saved.sponsorblock_video_categories = vec!["intro".into(), "XX".into()];
        saved.eq.preset = "Voc@l".into();
        let text = toml::to_string_pretty(&saved).unwrap();
        let bytes: Vec<u8> = text
            .replacen("\"XX\"", "\"\u{1}\"", 1)
            .replacen("Voc@l", "Voc\u{1}l", 1)
            .bytes()
            .map(|byte| if byte == 1 { 0xff } else { byte })
            .collect();
        std::fs::write(manager.config_path(), &bytes).unwrap();

        let (config, problem) = manager.open();
        let defaults = AppConfig::default();
        saved.sponsorblock_video_categories = defaults.sponsorblock_video_categories;
        saved.eq.preset = defaults.eq.preset;
        assert_eq!(config, saved);
        let Some(ConfigProblem::Repaired { mut lost }) = problem else {
            panic!("{problem:?}")
        };
        lost.sort();
        assert_eq!(lost, ["eq.preset", "sponsorblock_video_categories"]);
        assert_eq!(
            std::fs::read(dir.join(BROKEN_CONFIG_FILE_NAME)).unwrap(),
            bytes
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The message goes into the log file, and listeners send that file to strangers.
    #[test]
    fn a_damaged_file_is_not_quoted_in_messages() {
        let dir = temp_dir("quoted");
        let manager = ConfigManager::from_dir(&dir);
        for damaged in [
            "cache_max_mb = 'oops' # token='DEMO_FAKE'",
            "cache_max_mb = \"DEMO_FAKE\"",
            "DEMO_FAKE",
        ] {
            std::fs::write(manager.config_path(), damaged).unwrap();
            let message = manager.load().unwrap_err().to_string();
            assert!(!message.contains("DEMO_FAKE"), "{message}");
            let (_, problem) = manager.open();
            assert!(!format!("{problem:?}").contains("DEMO_FAKE"), "{problem:?}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn missing_and_unknown_settings_are_no_damage() {
        let dir = temp_dir("partial");
        let manager = ConfigManager::from_dir(&dir);
        std::fs::write(
            manager.config_path(),
            "locale = \"ja\"\nfrom_the_future = 3\nwaveform_fx_mode = \"sparkles\"\n[eq]\nbass_boost = 2.0\n",
        )
        .unwrap();
        let (config, problem) = manager.open();
        assert_eq!(problem, None);
        let expected = AppConfig {
            locale: "ja".into(),
            eq: EqSettings {
                bass_boost: 2.0,
                ..EqSettings::default()
            },
            ..AppConfig::default()
        };
        assert_eq!(config, expected);
        assert!(!dir.join(BROKEN_CONFIG_FILE_NAME).exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_file_that_cannot_be_opened_is_never_overwritten() {
        let dir = temp_dir("unreadable");
        let manager = ConfigManager::from_dir(&dir);
        // A folder in place of the file fails to open for everyone, administrators included.
        std::fs::create_dir(manager.config_path()).unwrap();
        let (config, problem) = manager.open();
        assert_eq!(config, AppConfig::default());
        assert_eq!(problem, Some(ConfigProblem::NotSaving));
        manager.save(&personal_config()).unwrap();
        assert!(manager.config_path().is_dir(), "left as it was");
        std::fs::remove_dir_all(dir).unwrap();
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
        assert_eq!(
            portable.file_name().and_then(|name| name.to_str()),
            Some(PORTABLE_DIR_NAME)
        );
        // Non-portable resolution must at least decide without error on
        // Windows (APPDATA always exists there).
        let normal = resolve_config_dir(false).expect("normal dir");
        assert_eq!(
            normal.file_name().and_then(|name| name.to_str()),
            Some(APP_DIR_NAME)
        );
    }

    #[test]
    fn nan_and_infinite_floats_normalize_on_load_and_save() {
        let dir = temp_dir("nan-normalize");
        let manager = ConfigManager::from_dir(&dir);
        let toml_with_bad_floats = r#"
locale = "en"
theme = "studio-noir"
youtube_axis_enabled = true
audio_engine = "native"
audio_quality = "high"
sponsorblock_music_skip = true
sponsorblock_video_categories = []
discord_rpc_enabled = true
tray_hibernate_webview = true
cache_max_mb = 2048

[eq]
enabled = true
preset = "Flat"
bands_db = [nan, inf, -inf, 25.0, -25.0, 1.5, 0.0, 0.0, 0.0, 0.0]
loudness_norm = true
crossfade_secs = nan
bass_boost = inf

[custom_theme]
enabled = true
wallpaper_alpha = nan
wallpaper_blur_px = inf
surface_alpha = -inf
"#;
        std::fs::write(manager.config_path(), toml_with_bad_floats).expect("write bad toml");
        let loaded = manager.load().expect("load normalizes floats");
        assert_eq!(loaded.custom_theme.wallpaper_alpha, 0.48);
        assert_eq!(loaded.custom_theme.wallpaper_blur_px, 0.0);
        assert_eq!(loaded.custom_theme.surface_alpha, 0.84);
        assert_eq!(loaded.eq.crossfade_secs, 0.0);
        assert_eq!(loaded.eq.bass_boost, 0.0);
        assert_eq!(loaded.eq.bands_db[0], 0.0);
        assert_eq!(loaded.eq.bands_db[1], 0.0);
        assert_eq!(loaded.eq.bands_db[2], 0.0);
        assert_eq!(loaded.eq.bands_db[3], 12.0);
        assert_eq!(loaded.eq.bands_db[4], -12.0);
        assert_eq!(loaded.eq.bands_db[5], 1.5);

        let mut dirty = AppConfig::default();
        dirty.custom_theme.surface_alpha = f32::NAN;
        dirty.custom_theme.wallpaper_alpha = 5.0;
        dirty.custom_theme.wallpaper_blur_px = f32::INFINITY;
        dirty.eq.bands_db[0] = f32::NEG_INFINITY;
        dirty.eq.crossfade_secs = 20.0;
        dirty.eq.bass_boost = f32::NAN;
        manager.save(&dirty).expect("save normalizes floats");
        let reloaded = manager.load().expect("reload normalized config");
        assert_eq!(reloaded.custom_theme.surface_alpha, 0.84);
        assert_eq!(reloaded.custom_theme.wallpaper_alpha, 1.0);
        assert_eq!(reloaded.custom_theme.wallpaper_blur_px, 0.0);
        assert_eq!(reloaded.eq.bands_db[0], 0.0);
        assert_eq!(reloaded.eq.crossfade_secs, 12.0);
        assert_eq!(reloaded.eq.bass_boost, 0.0);

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn atomic_save_preserves_prior_config_on_failure() {
        let dir = temp_dir("atomic-save");
        let manager = ConfigManager::from_dir(&dir);
        let original = sample_config();
        manager.save(&original).expect("initial save");
        let original_bytes = std::fs::read(manager.config_path()).expect("read original");

        let err = write_atomic(&manager.config_path(), b"corrupt-partial", |_, _| {
            Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "simulated rename failure",
            ))
        })
        .expect_err("rename failure must propagate");
        assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);

        assert_eq!(
            std::fs::read(manager.config_path()).expect("read after failed atomic write"),
            original_bytes
        );
        let leftover_temps = std::fs::read_dir(&dir)
            .expect("read dir")
            .filter_map(|e| e.ok())
            .filter(|e| e.path().extension().and_then(|s| s.to_str()) == Some("tmp"))
            .count();
        assert_eq!(leftover_temps, 0);

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn hardware_setup_toml_roundtrip_and_legacy_defaults() {
        use crate::{AudioOptimizationProfile, SheetSageBackendTier};

        let mut legacy: toml::Table =
            toml::from_str(&toml::to_string(&AppConfig::default()).unwrap()).unwrap();
        legacy.remove("hardware_setup_completed");
        let sheetsage = legacy.get_mut("sheetsage").unwrap().as_table_mut().unwrap();
        sheetsage.remove("idle_unload_secs");
        sheetsage.insert("enabled".into(), toml::Value::Boolean(true));
        let legacy: AppConfig = toml::from_str(&toml::to_string(&legacy).unwrap()).unwrap();
        assert!(legacy.sheetsage.enabled);
        assert!(!legacy.hardware_setup_completed);
        assert_eq!(legacy.audio_profile, None);
        assert_eq!(legacy.sheetsage.idle_unload_secs, 300);
        assert_eq!(legacy.sheetsage.preferred_tier, None);

        let mut config = AppConfig::default();
        AudioOptimizationProfile::WirelessSafe.apply_to(&mut config);
        config.sheetsage.idle_unload_secs = 777;
        config.sheetsage.preferred_tier = Some(SheetSageBackendTier::Mps);
        let parsed: AppConfig = toml::from_str(&toml::to_string(&config).unwrap()).unwrap();
        assert!(parsed.hardware_setup_completed);
        assert_eq!(parsed.audio_profile, config.audio_profile);
        assert_eq!(parsed.sheetsage, config.sheetsage);
    }

    #[test]
    fn clamps_idle_unload_without_enabling_a_disabled_timeout() {
        let mut config = AppConfig::default();
        for (raw, expected) in [
            (0, 0),
            (1, 60),
            (59, 60),
            (61, 61),
            (86_400, 86_400),
            (u32::MAX, 86_400),
        ] {
            config.sheetsage.idle_unload_secs = raw;
            sanitize_config(&mut config);
            assert_eq!(config.sheetsage.idle_unload_secs, expected);
        }
    }
}
