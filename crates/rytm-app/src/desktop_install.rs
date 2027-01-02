//! `rytm install` / `rytm uninstall`: lets a standalone `UltraFastYT` binary
//! register itself in the Start Menu or application menu, and undo that.
//!
//! Re-running either direction converges on the same state. The user data and
//! config folders (`%APPDATA%\rytm`, `%APPDATA%\RustYouTubeMusic`, and their
//! macOS/Linux equivalents) are never written or deleted.

use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

use serde::Serialize;

#[cfg(any(target_os = "linux", target_os = "macos", test))]
const ICON_SVG: &str = include_str!("../../../ui/favicon.svg");
#[cfg(any(windows, target_os = "macos", test))]
const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
#[cfg(any(target_os = "macos", test))]
const MAC_BUNDLE_ID: &str = "com.yebisu.ultrafastyt";

/// Options for `rytm install`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InstallOptions {
    /// Install location; each platform has its own default.
    pub install_dir: Option<PathBuf>,
    /// Register the running executable where it is instead of copying it.
    pub in_place: bool,
    /// Skip the Windows Desktop shortcut.
    pub no_desktop: bool,
    /// Do not start at sign-in, removing an earlier startup entry.
    pub no_startup: bool,
    /// Skip the Windows user `PATH` edit.
    pub no_path: bool,
    /// Provide `rytm` only, without the `ryt` wrapper.
    pub music_only: bool,
    pub dry_run: bool,
}

/// Options for `rytm uninstall`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UninstallOptions {
    /// Install location given to `install`, when it was not the default.
    pub install_dir: Option<PathBuf>,
    /// Remove the registrations but leave installed files on disk.
    pub keep_binaries: bool,
    pub dry_run: bool,
}

/// What an install or uninstall run did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DesktopReport {
    /// `install` or `uninstall`.
    pub action: &'static str,
    pub dry_run: bool,
    /// Install root (the `.app` bundle on macOS).
    pub install_dir: PathBuf,
    /// Executable the menu entry launches, after `install`.
    pub executable: Option<PathBuf>,
    /// Completed or planned changes, in order.
    pub changes: Vec<String>,
    /// Things the user may need to act on.
    pub warnings: Vec<String>,
}

impl DesktopReport {
    fn new(action: &'static str, install_dir: &Path, dry_run: bool) -> Self {
        Self {
            action,
            dry_run,
            install_dir: install_dir.to_path_buf(),
            executable: None,
            changes: Vec::new(),
            warnings: Vec::new(),
        }
    }

    fn change(&mut self, message: impl Into<String>) {
        self.changes.push(message.into());
    }

    fn write_file(&mut self, path: &Path, contents: &str) -> Result<(), String> {
        if self.dry_run {
            self.change(format!("Write {}", path.display()));
        } else {
            write_file(path, contents)?;
            self.change(format!("Wrote {}", path.display()));
        }
        Ok(())
    }

    fn warn(&mut self, message: impl Into<String>) {
        self.warnings.push(message.into());
    }

    /// Format for the terminal, as pretty JSON when `json` is set.
    pub fn render(&self, json: bool) -> Result<String, String> {
        if json {
            return serde_json::to_string_pretty(self)
                .map_err(|e| format!("json serialization error: {e}"));
        }
        let mut lines = vec![
            if self.dry_run {
                format!("UltraFastYT {} dry run. Planned changes:", self.action)
            } else {
                format!("UltraFastYT {} complete.", self.action)
            },
            format!("  Location: {}", self.install_dir.display()),
        ];
        if let Some(exe) = &self.executable {
            lines.push(format!("  Executable: {}", exe.display()));
        }
        lines.extend(self.changes.iter().map(|change| format!("  - {change}")));
        lines.extend(self.warnings.iter().map(|warning| format!("  ! {warning}")));
        Ok(lines.join("\n"))
    }
}

/// Register the running binary with the desktop environment.
pub fn install(options: &InstallOptions) -> Result<DesktopReport, String> {
    platform::install(options)
}

/// Remove what [`install`] created.
pub fn uninstall(options: &UninstallOptions) -> Result<DesktopReport, String> {
    platform::uninstall(options)
}

fn absolute_dir(path: &Path) -> Result<PathBuf, String> {
    std::path::absolute(path)
        .map(|absolute| absolute.components().collect())
        .map_err(|e| format!("invalid directory {}: {e}", path.display()))
}

/// Drop the `\\?\` prefix `canonicalize` adds on Windows.
fn plain_path(path: &Path) -> PathBuf {
    let Some(text) = path.to_str() else {
        return path.to_path_buf();
    };
    if let Some(share) = text.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{share}"));
    }
    match text.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => PathBuf::from(rest),
        _ => path.to_path_buf(),
    }
}

fn current_executable() -> Result<PathBuf, String> {
    std::env::current_exe()
        .map(|exe| plain_path(&exe))
        .map_err(|e| format!("cannot locate the running executable: {e}"))
}

/// Path components with links resolved through the deepest existing ancestor,
/// case-folded where the default file system ignores case.
fn comparison_key(path: &Path) -> Vec<String> {
    let mut missing = Vec::new();
    let mut probe = path;
    let base = loop {
        if let Ok(real) = fs::canonicalize(probe) {
            break plain_path(&real);
        }
        let (Some(parent), Some(name)) = (probe.parent(), probe.file_name()) else {
            break probe.to_path_buf();
        };
        missing.push(name);
        probe = parent;
    };
    missing
        .iter()
        .rev()
        .fold(base, |joined, name| joined.join(name))
        .components()
        .map(|part| {
            let text = part.as_os_str().to_string_lossy();
            if cfg!(any(windows, target_os = "macos")) {
                text.to_lowercase()
            } else {
                text.into_owned()
            }
        })
        .collect()
}

fn same_location(left: &Path, right: &Path) -> bool {
    comparison_key(left) == comparison_key(right)
}

/// `true` when `path` is `base` or lies beneath it.
fn is_within(path: &Path, base: &Path) -> bool {
    comparison_key(path).starts_with(&comparison_key(base))
}

fn is_filesystem_root(path: &Path) -> bool {
    path.parent().is_none()
        || fs::canonicalize(path).is_ok_and(|real| plain_path(&real).parent().is_none())
}

fn user_data_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![rytm_win::ipc::default_data_dir()];
    dirs.extend(rytm_core::config::resolve_config_dir(false).ok());
    dirs
}

/// Why `dir` can never hold an install, or `None` when it can.
fn location_blocker(dir: &Path, user_data: &[PathBuf]) -> Option<String> {
    if !dir.is_absolute() {
        return Some("it is not an absolute path".to_string());
    }
    if dir.components().any(|part| part == Component::ParentDir) {
        return Some("it contains `..`".to_string());
    }
    if is_filesystem_root(dir) {
        return Some("it is a drive, share, or file system root".to_string());
    }
    user_data
        .iter()
        .find(|data| is_within(dir, data))
        .map(|data| format!("it is inside the user data folder {}", data.display()))
}

/// Windows `uninstall` deletes the whole install folder, so it must also not be
/// (or contain) a system, profile, or user data folder.
#[cfg(any(windows, test))]
fn shared_folder_blocker(dir: &Path, system: &[PathBuf], user_data: &[PathBuf]) -> Option<String> {
    location_blocker(dir, user_data).or_else(|| {
        system
            .iter()
            .chain(user_data)
            .find(|folder| is_within(folder, dir))
            .map(|folder| format!("it is or contains the folder {}", folder.display()))
    })
}

#[cfg(any(windows, test))]
fn has_install_marker(dir: &Path) -> bool {
    ["UltraFastYT.exe", "rytm.exe"]
        .iter()
        .any(|name| dir.join("bin").join(name).is_file())
}

/// `true` when `dir` holds nothing but, at most, a `bin` of staged or replaced
/// executables: what an interrupted install, or an uninstall that met a still
/// running copy, leaves behind.
#[cfg(any(windows, test))]
fn holds_only_leftovers(dir: &Path) -> Result<bool, String> {
    let names = |folder: &Path| -> Result<Vec<String>, String> {
        let unreadable = |e: std::io::Error| format!("cannot inspect {}: {e}", folder.display());
        match fs::read_dir(folder) {
            Ok(entries) => entries
                .map(|entry| {
                    entry
                        .map(|found| found.file_name().to_string_lossy().into_owned())
                        .map_err(unreadable)
                })
                .collect(),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(unreadable(e)),
        }
    };
    Ok(names(dir)?
        .iter()
        .all(|name| name.eq_ignore_ascii_case("bin"))
        && names(&dir.join("bin"))?
            .iter()
            .all(|name| name.starts_with("UltraFastYT.exe.")))
}

/// Why the install folder must stay on disk, or `None` when deleting it is safe.
#[cfg(any(windows, test))]
fn removal_blocker(dir: &Path, system: &[PathBuf], user_data: &[PathBuf]) -> Option<String> {
    shared_folder_blocker(dir, system, user_data).or_else(|| {
        if !has_install_marker(dir) && !holds_only_leftovers(dir).unwrap_or(false) {
            return Some(r"it has no bin\UltraFastYT.exe or bin\rytm.exe".to_string());
        }
        [dir.join("bin"), dir.to_path_buf()]
            .into_iter()
            .map(|parent| parent.join(rytm_core::config::PORTABLE_DIR_NAME))
            .find(|portable| portable.exists())
            .map(|portable| format!("it holds portable user data in {}", portable.display()))
    })
}

/// Because `uninstall` deletes a Windows install folder wholesale, `install`
/// only adopts one that is already an install or holds only leftovers.
#[cfg(any(windows, test))]
fn ensure_dedicated_folder(dir: &Path) -> Result<(), String> {
    if has_install_marker(dir) || holds_only_leftovers(dir)? {
        Ok(())
    } else {
        Err(format!(
            "{} is not empty; `uninstall` deletes the whole install folder, so choose a new or empty one",
            dir.display()
        ))
    }
}

fn write_file(path: &Path, contents: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    fs::write(path, contents).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

fn remove_file_if_present(path: &Path, report: &mut DesktopReport) -> Result<(), String> {
    if report.dry_run {
        return match fs::symlink_metadata(path) {
            Ok(metadata) if metadata.is_dir() => Err(format!(
                "cannot remove {}: it is a directory",
                path.display()
            )),
            Ok(_) => {
                report.change(format!("Remove {}", path.display()));
                Ok(())
            }
            Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
            Err(err) => Err(format!("cannot inspect {}: {err}", path.display())),
        };
    }
    match fs::remove_file(path) {
        Ok(()) => {
            report.change(format!("Removed {}", path.display()));
            Ok(())
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("cannot remove {}: {e}", path.display())),
    }
}

/// Copy `source` over `dest` through a staging file, so `dest` is never left
/// half-written and an executable that is still running can be replaced.
fn install_executable(
    source: &Path,
    dest: &Path,
    report: &mut DesktopReport,
) -> Result<(), String> {
    if dest.exists() && same_location(source, dest) {
        report.change(format!("Executable already in place at {}", dest.display()));
        return Ok(());
    }
    let (Some(folder), Some(name)) = (dest.parent(), dest.file_name()) else {
        return Err(format!("invalid executable path {}", dest.display()));
    };
    let name = name.to_string_lossy();
    if report.dry_run {
        remove_stale_copies(folder, &name, report);
        report.change(format!(
            "Copy executable from {} to {}",
            source.display(),
            dest.display()
        ));
        return Ok(());
    }
    fs::create_dir_all(folder).map_err(|e| format!("cannot create {}: {e}", folder.display()))?;
    remove_stale_copies(folder, &name, report);

    let staged = folder.join(format!("{name}.new-{}", std::process::id()));
    fs::copy(source, &staged).map_err(|e| {
        format!(
            "cannot copy {} to {}: {e}",
            source.display(),
            staged.display()
        )
    })?;
    #[cfg(unix)]
    set_executable(&staged)?;

    if let Err(cause) = fs::rename(&staged, dest) {
        // Windows refuses to overwrite a running executable but lets it be renamed.
        let aside = folder.join(format!("{name}.old-{}", std::process::id()));
        let swapped = fs::rename(dest, &aside).and_then(|()| {
            fs::rename(&staged, dest).inspect_err(|_| {
                let _ = fs::rename(&aside, dest);
            })
        });
        if swapped.is_err() {
            let _ = fs::remove_file(&staged);
            return Err(format!(
                "cannot replace {}: {cause}; quit UltraFastYT and run install again",
                dest.display()
            ));
        }
        if fs::remove_file(&aside).is_err() {
            report.warn("A running UltraFastYT keeps the previous version until it is restarted.");
        }
    }
    report.change(format!("Copied executable to {}", dest.display()));
    Ok(())
}

fn remove_stale_copies(folder: &Path, name: &str, report: &mut DesktopReport) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let file = entry.file_name();
        let stale = file
            .to_string_lossy()
            .strip_prefix(name)
            .is_some_and(|rest| rest.starts_with(".new-") || rest.starts_with(".old-"));
        if stale {
            if report.dry_run {
                report.change(format!("Remove stale copy {}", entry.path().display()));
            } else {
                // Still locked by a running process: the next install retries.
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

/// The canonical `scripts/shims` batch files with the CRLF endings `cmd.exe`
/// expects, whatever the checkout used.
#[cfg(any(windows, test))]
fn windows_shim(youtube: bool) -> String {
    let source = if youtube {
        include_str!("../../../scripts/shims/ryt.cmd")
    } else {
        include_str!("../../../scripts/shims/rytm.cmd")
    };
    source.lines().map(|line| format!("{line}\r\n")).collect()
}

/// Command line Apps & Features runs. An in-place registration copied nothing,
/// so its uninstall must not delete anything either.
#[cfg(any(windows, test))]
fn windows_uninstall_command(exe: &Path, install_dir: &Path, in_place: bool) -> String {
    let script = install_dir.join("uninstall.ps1");
    if !in_place && script.is_file() {
        return format!(
            "powershell.exe -NoProfile -ExecutionPolicy Bypass -File \"{}\" -InstallDir \"{}\"",
            script.display(),
            install_dir.display()
        );
    }
    let keep = if in_place { " --keep-binaries" } else { "" };
    format!(
        "\"{}\" uninstall --install-dir \"{}\"{keep}",
        exe.display(),
        install_dir.display()
    )
}

#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn utf8_path(path: &Path) -> Result<&str, String> {
    path.to_str()
        .filter(|text| !text.contains(['\n', '\r']))
        .ok_or_else(|| format!("unsupported characters in path {}", path.display()))
}

#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn posix_shim(exe: &Path, youtube: bool) -> Result<String, String> {
    let quoted = utf8_path(exe)?.replace('\'', r"'\''");
    let axis = if youtube { " --youtube" } else { "" };
    Ok(format!("#!/bin/sh\nexec '{quoted}'{axis} \"$@\"\n"))
}

/// `rytm` and `ryt` are short enough to belong to another tool, so only scripts
/// that launch UltraFastYT (these or the `scripts/shims` copies) are replaced.
#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn is_foreign_file(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
        && !fs::read_to_string(path).is_ok_and(|text| text.contains("UltraFastYT"))
}

#[cfg(any(target_os = "macos", test))]
fn plist_document(entries: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n<dict>\n{entries}</dict>\n</plist>\n"
    )
}

#[cfg(any(target_os = "macos", test))]
fn info_plist(has_icns: bool) -> String {
    let icon = if has_icns {
        "  <key>CFBundleIconFile</key><string>AppIcon</string>\n"
    } else {
        ""
    };
    plist_document(&format!(
        "  <key>CFBundleName</key><string>UltraFastYT</string>\n\
         \x20 <key>CFBundleDisplayName</key><string>UltraFastYT</string>\n\
         \x20 <key>CFBundleIdentifier</key><string>{MAC_BUNDLE_ID}</string>\n\
         \x20 <key>CFBundleExecutable</key><string>UltraFastYT</string>\n\
         \x20 <key>CFBundlePackageType</key><string>APPL</string>\n\
         \x20 <key>CFBundleShortVersionString</key><string>{APP_VERSION}</string>\n\
         \x20 <key>CFBundleVersion</key><string>{APP_VERSION}</string>\n\
         \x20 <key>NSHighResolutionCapable</key><true/>\n\
         {icon}"
    ))
}

#[cfg(any(target_os = "macos", test))]
fn launch_agent_plist(program: &Path) -> Result<String, String> {
    let program = utf8_path(program)?
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    Ok(plist_document(&format!(
        "  <key>Label</key><string>{MAC_BUNDLE_ID}</string>\n\
         \x20 <key>ProgramArguments</key><array><string>{program}</string></array>\n\
         \x20 <key>RunAtLoad</key><true/>\n"
    )))
}

/// `--install-dir` may name the bundle itself or the folder that holds it.
#[cfg(any(target_os = "macos", test))]
fn mac_bundle_path(install_dir: Option<&Path>, home: &Path) -> PathBuf {
    match install_dir {
        Some(dir)
            if dir
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("app")) =>
        {
            dir.to_path_buf()
        }
        Some(dir) => dir.join("UltraFastYT.app"),
        None => home.join("Applications").join("UltraFastYT.app"),
    }
}

/// A freedesktop entry. `Exec=` needs argument quoting, then the string value
/// backslash escape, then `%%` for a literal percent sign.
#[cfg(any(target_os = "linux", test))]
fn desktop_entry(exe: &Path, autostart: bool) -> Result<String, String> {
    let mut argument = String::from("\"");
    for ch in utf8_path(exe)?.chars() {
        if matches!(ch, '"' | '`' | '$' | '\\') {
            argument.push('\\');
        }
        argument.push(ch);
    }
    argument.push('"');
    let exec = argument.replace('\\', r"\\").replace('%', "%%");
    let enabled = if autostart {
        "X-GNOME-Autostart-enabled=true\n"
    } else {
        ""
    };
    Ok(format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=UltraFastYT\n\
         Comment=YouTube and YouTube Music desktop client\n\
         Exec={exec}\n\
         Icon=ultrafastyt\n\
         Terminal=false\n\
         Categories=AudioVideo;Audio;Video;Music;Player;\n\
         {enabled}"
    ))
}

#[cfg(unix)]
fn set_executable(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt as _;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
        .map_err(|e| format!("cannot mark {} executable: {e}", path.display()))
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod unix_common {
    use std::fs;
    use std::path::{Path, PathBuf};

    use super::{
        DesktopReport, is_foreign_file, location_blocker, posix_shim, remove_file_if_present,
        same_location, set_executable, user_data_dirs, write_file,
    };

    pub(super) fn home_dir() -> Result<PathBuf, String> {
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|home| home.is_absolute())
            .ok_or_else(|| "HOME is not set to an absolute path".to_string())
    }

    pub(super) fn ensure_location(dir: &Path) -> Result<(), String> {
        match location_blocker(dir, &user_data_dirs()) {
            Some(reason) => Err(format!("refusing to use {}: {reason}", dir.display())),
            None => Ok(()),
        }
    }

    /// Unlinks first so a running binary at `path` is never rewritten in place.
    pub(super) fn write_executable(path: &Path, contents: &str) -> Result<(), String> {
        let _ = fs::remove_file(path);
        write_file(path, contents)?;
        set_executable(path)
    }

    fn remove_wrapper(path: &Path, report: &mut DesktopReport) -> Result<(), String> {
        if is_foreign_file(path) {
            report.warn(format!(
                "Left {} untouched: UltraFastYT did not create it",
                path.display()
            ));
            return Ok(());
        }
        remove_file_if_present(path, report)
    }

    pub(super) fn remove_wrappers(
        bin_dir: &Path,
        report: &mut DesktopReport,
    ) -> Result<(), String> {
        remove_wrapper(&bin_dir.join("rytm"), report)?;
        remove_wrapper(&bin_dir.join("ryt"), report)
    }

    pub(super) fn write_wrappers(
        bin_dir: &Path,
        exe: &Path,
        music_only: bool,
        report: &mut DesktopReport,
    ) -> Result<(), String> {
        for (name, youtube) in [("rytm", false), ("ryt", true)] {
            let path = bin_dir.join(name);
            if youtube && music_only {
                remove_wrapper(&path, report)?;
            } else if is_foreign_file(&path) {
                report.warn(format!(
                    "Left {} untouched: UltraFastYT did not create it",
                    path.display()
                ));
            } else {
                let contents = posix_shim(exe, youtube)?;
                if report.dry_run {
                    report.change(format!(
                        "Write executable wrapper {} for {}",
                        path.display(),
                        exe.display()
                    ));
                } else {
                    write_executable(&path, &contents)?;
                    report.change(format!("Wrote {}", path.display()));
                }
            }
        }
        let on_path = std::env::var_os("PATH").is_some_and(|value| {
            std::env::split_paths(&value).any(|entry| same_location(&entry, bin_dir))
        });
        if !on_path {
            report.warn(format!(
                "{} is not on PATH; add it to run `rytm` from a terminal",
                bin_dir.display()
            ));
        }
        Ok(())
    }
}

#[cfg(windows)]
mod platform {
    use std::ffi::OsString;
    use std::fs;
    use std::os::windows::process::CommandExt as _;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    use serde::Deserialize;

    use super::{
        APP_VERSION, DesktopReport, InstallOptions, UninstallOptions, absolute_dir,
        current_executable, ensure_dedicated_folder, install_executable, is_within,
        removal_blocker, remove_file_if_present, same_location, shared_folder_blocker,
        user_data_dirs, windows_shim, windows_uninstall_command,
    };

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    // The scripts read every path and value from `RYTM_*` environment variables,
    // so nothing user-controlled is ever parsed as PowerShell source.
    // Registry keys are opened through .NET because `New-Item -Force` would
    // recreate an existing key and drop its values.
    const SCRIPT_PRELUDE: &str = r##"
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
try { [Console]::OutputEncoding = New-Object System.Text.UTF8Encoding $false } catch { }
$changes = New-Object 'System.Collections.Generic.List[string]'
$warnings = New-Object 'System.Collections.Generic.List[string]'
$pathChanged = $false
$dryRun = $env:RYTM_DRY_RUN -eq '1'
$hkcu = [Microsoft.Win32.Registry]::CurrentUser
$runKeyPath = 'Software\Microsoft\Windows\CurrentVersion\Run'
$appKeyPath = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\RustYouTubeMusic'
$environmentKeyPath = 'Environment'
$runValueName = 'RustYouTubeMusic'

function Get-ProgramsDir {
    $dir = [Environment]::GetFolderPath('Programs')
    if (-not $dir) { $dir = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs' }
    $dir
}

function Get-DesktopDir {
    [Environment]::GetFolderPath('Desktop')
}

function Remove-Shortcut([string]$Path) {
    if (Test-Path -LiteralPath $Path -PathType Leaf) {
        if ($dryRun) { $changes.Add("Remove shortcut $Path"); return }
        Remove-Item -LiteralPath $Path -Force
        $changes.Add("Removed shortcut $Path")
    }
}

function Remove-LegacyStartMenu([string]$Programs) {
    $folder = Join-Path $Programs 'RustYouTubeMusic'
    Remove-Shortcut (Join-Path $folder 'UltraFastYT.lnk')
    if (Test-Path -LiteralPath $folder -PathType Container) {
        $remaining = @(Get-ChildItem -LiteralPath $folder -Force | Where-Object {
            $_.PSIsContainer -or $_.Name -ine 'UltraFastYT.lnk'
        })
        if ($remaining.Count -eq 0) {
            if ($dryRun) { $changes.Add("Remove empty Start Menu folder $folder"); return }
            Remove-Item -LiteralPath $folder -Force
            $changes.Add("Removed empty Start Menu folder $folder")
        }
    }
}

function Remove-StartupEntry {
    $run = $hkcu.OpenSubKey($runKeyPath, (-not $dryRun))
    if (-not $run) { return }
    try {
        if ($null -ne $run.GetValue($runValueName)) {
            if ($dryRun) {
                $changes.Add("Remove HKCU\$runKeyPath value $runValueName")
            } else {
                $run.DeleteValue($runValueName, $false)
                $changes.Add('Removed the sign-in startup entry')
            }
        }
    } finally {
        $run.Close()
    }
}

function Get-PathEntryKey([string]$Entry) {
    [Environment]::ExpandEnvironmentVariables($Entry.Trim().Trim('"')).TrimEnd('\')
}

function Update-UserPath([string]$BinDir, [bool]$Wanted) {
    $key = if ($Wanted -and -not $dryRun) {
        $hkcu.CreateSubKey($environmentKeyPath)
    } else {
        $hkcu.OpenSubKey($environmentKeyPath, (-not $dryRun))
    }
    if (-not $key) { return $Wanted }
    try {
        $kind = [Microsoft.Win32.RegistryValueKind]::ExpandString
        if ($key.GetValueNames() -contains 'Path') { $kind = $key.GetValueKind('Path') }
        $raw = [string]$key.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
        $target = Get-PathEntryKey $BinDir
        $entries = @($raw -split ';')
        $others = @($entries | Where-Object { (Get-PathEntryKey $_) -ine $target })
        if ($Wanted -eq ($others.Count -ne $entries.Count)) { return $false }
        if ($Wanted) {
            $updated = @($raw.TrimEnd(';'), $BinDir).Where({ $_ }) -join ';'
        } else {
            $updated = $others -join ';'
        }
        if (-not $dryRun) { $key.SetValue('Path', $updated, $kind) }
        return $true
    } finally {
        $key.Close()
    }
}
"##;

    const INSTALL_SCRIPT: &str = r##"
# Shell.Application, unlike WScript.Shell, accepts paths outside the ANSI code page.
if (-not $dryRun) { $shell = New-Object -ComObject Shell.Application }
function New-AppShortcut([string]$Folder) {
    $path = Join-Path $Folder 'UltraFastYT.lnk'
    if ($dryRun) { $changes.Add("Create shortcut $path targeting $env:RYTM_EXE"); return }
    [System.IO.File]::WriteAllBytes($path, [byte[]]@())
    $link = $shell.NameSpace($Folder).ParseName('UltraFastYT.lnk').GetLink
    $link.Path = $env:RYTM_EXE
    $link.WorkingDirectory = $env:RYTM_WORKDIR
    $link.SetIconLocation($env:RYTM_EXE, 0)
    $link.Description = 'UltraFastYT - YouTube & YouTube Music'
    $link.Save()
    $changes.Add("Created shortcut $path")
}

$programs = Get-ProgramsDir
if (-not $dryRun) { $null = [System.IO.Directory]::CreateDirectory($programs) }
New-AppShortcut $programs
Remove-LegacyStartMenu $programs

if ($env:RYTM_DESKTOP -eq '1') {
    $desktop = Get-DesktopDir
    if ($desktop) { New-AppShortcut $desktop }
    else { $warnings.Add('The Desktop folder could not be resolved; no Desktop shortcut was created.') }
}

if ($env:RYTM_STARTUP -eq '1') {
    if ($dryRun) {
        $changes.Add("Set HKCU\$runKeyPath value $runValueName to $env:RYTM_RUN_VALUE")
    } else {
        $run = $hkcu.CreateSubKey($runKeyPath)
        try { $run.SetValue($runValueName, $env:RYTM_RUN_VALUE, [Microsoft.Win32.RegistryValueKind]::String) }
        finally { $run.Close() }
        $changes.Add('Registered UltraFastYT to start at sign-in')
    }
} else {
    Remove-StartupEntry
}

if ($env:RYTM_ADD_PATH -eq '1' -and (Update-UserPath $env:RYTM_BIN_DIR $true)) {
    $pathChanged = $true
    if ($dryRun) { $changes.Add("Add $env:RYTM_BIN_DIR to HKCU\$environmentKeyPath value Path") }
    else { $changes.Add("Added $env:RYTM_BIN_DIR to the user PATH (open a new terminal to use it)") }
}

if ($dryRun) {
    $changes.Add("Register UltraFastYT in HKCU\$appKeyPath (InstallLocation: $env:RYTM_INSTALL_LOCATION, UninstallString: $env:RYTM_UNINSTALL_STRING)")
} else {
    $app = $hkcu.CreateSubKey($appKeyPath)
    try {
        $text = [Microsoft.Win32.RegistryValueKind]::String
        $flag = [Microsoft.Win32.RegistryValueKind]::DWord
        $app.SetValue('DisplayName', 'UltraFastYT', $text)
        $app.SetValue('DisplayVersion', $env:RYTM_VERSION, $text)
        $app.SetValue('Publisher', 'yebisu', $text)
        $app.SetValue('DisplayIcon', $env:RYTM_DISPLAY_ICON, $text)
        $app.SetValue('InstallLocation', $env:RYTM_INSTALL_LOCATION, $text)
        $app.SetValue('UninstallString', $env:RYTM_UNINSTALL_STRING, $text)
        $app.SetValue('NoModify', 1, $flag)
        $app.SetValue('NoRepair', 1, $flag)
    } finally {
        $app.Close()
    }
    $changes.Add('Registered UltraFastYT in Apps & Features')
}
"##;

    const UNINSTALL_SCRIPT: &str = r##"
$programs = Get-ProgramsDir
Remove-Shortcut (Join-Path $programs 'UltraFastYT.lnk')
Remove-LegacyStartMenu $programs
$desktop = Get-DesktopDir
if ($desktop) { Remove-Shortcut (Join-Path $desktop 'UltraFastYT.lnk') }

Remove-StartupEntry

$app = $hkcu.OpenSubKey($appKeyPath)
if ($app) {
    $app.Close()
    if ($dryRun) { $changes.Add("Remove HKCU\$appKeyPath (Apps & Features)") }
    else {
        $hkcu.DeleteSubKeyTree($appKeyPath, $false)
        $changes.Add('Removed UltraFastYT from Apps & Features')
    }
}

if (Update-UserPath $env:RYTM_BIN_DIR $false) {
    $pathChanged = $true
    if ($dryRun) { $changes.Add("Remove $env:RYTM_BIN_DIR from HKCU\$environmentKeyPath value Path") }
    else { $changes.Add("Removed $env:RYTM_BIN_DIR from the user PATH") }
}
"##;

    #[derive(Deserialize)]
    struct ScriptOutcome {
        changes: Vec<String>,
        warnings: Vec<String>,
        path_changed: bool,
    }

    fn system32() -> PathBuf {
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
        PathBuf::from(root).join("System32")
    }

    fn run_script(
        body: &str,
        vars: &[(&str, OsString)],
        report: &mut DesktopReport,
    ) -> Result<(), String> {
        let source = format!(
            "{SCRIPT_PRELUDE}\ntry {{\n{body}\n\
             ConvertTo-Json -Compress -InputObject @{{ changes = $changes.ToArray(); warnings = $warnings.ToArray(); path_changed = $pathChanged }}\n\
             }} catch {{\n[Console]::Error.WriteLine($_.Exception.Message)\nexit 1\n}}\n"
        );
        // Full path: a bare name would let a planted `powershell.exe` beside a
        // downloaded `UltraFastYT.exe` win the lookup.
        let output = Command::new(system32().join(r"WindowsPowerShell\v1.0\powershell.exe"))
            .args(["-NoProfile", "-NonInteractive", "-Command", &source])
            .envs(vars.iter().map(|(name, value)| (*name, value)))
            .env("RYTM_DRY_RUN", if report.dry_run { "1" } else { "0" })
            // An inherited PowerShell 7 module path breaks Windows PowerShell.
            .env_remove("PSModulePath")
            .stdin(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| format!("failed to run PowerShell: {e}"))?;
        if !output.status.success() {
            return Err(format!(
                "PowerShell registration step failed ({}): {}",
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        let line = stdout
            .lines()
            .rev()
            .find(|line| line.starts_with('{'))
            .ok_or_else(|| "PowerShell returned no result".to_string())?;
        let outcome: ScriptOutcome =
            serde_json::from_str(line).map_err(|e| format!("unreadable PowerShell result: {e}"))?;
        report.changes.extend(outcome.changes);
        report.warnings.extend(outcome.warnings);
        if outcome.path_changed && !report.dry_run {
            broadcast_environment_change();
        }
        Ok(())
    }

    /// Tell Explorer to reload the environment so new terminals see the `PATH`.
    fn broadcast_environment_change() {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn SendMessageTimeoutW(
                window: isize,
                message: u32,
                wparam: usize,
                lparam: *const u16,
                flags: u32,
                timeout_ms: u32,
                result: *mut usize,
            ) -> isize;
        }
        const HWND_BROADCAST: isize = 0xFFFF;
        const WM_SETTINGCHANGE: u32 = 0x001A;
        const SMTO_ABORTIFHUNG: u32 = 0x0002;
        let section: Vec<u16> = "Environment\0".encode_utf16().collect();
        let mut result = 0_usize;
        // SAFETY: `section` is NUL-terminated and `result` is a valid
        // out-pointer; both outlive this synchronous call.
        unsafe {
            SendMessageTimeoutW(
                HWND_BROADCAST,
                WM_SETTINGCHANGE,
                0,
                section.as_ptr(),
                SMTO_ABORTIFHUNG,
                5000,
                &mut result,
            );
        }
    }

    fn default_install_dir() -> Result<PathBuf, String> {
        std::env::var_os("LOCALAPPDATA")
            .filter(|value| !value.is_empty())
            .map(|base| PathBuf::from(base).join("RustYouTubeMusic"))
            .ok_or_else(|| "LOCALAPPDATA is not set; pass --install-dir".to_string())
    }

    fn resolve_install_dir(requested: Option<&Path>) -> Result<PathBuf, String> {
        match requested {
            Some(dir) => absolute_dir(dir),
            None => default_install_dir(),
        }
    }

    fn system_dirs() -> Vec<PathBuf> {
        let from_env = |name: &str| {
            std::env::var_os(name)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        };
        let mut dirs: Vec<PathBuf> = [
            "SystemRoot",
            "ProgramFiles",
            "ProgramFiles(x86)",
            "ProgramData",
            "PUBLIC",
            "USERPROFILE",
            "APPDATA",
            "LOCALAPPDATA",
            "TEMP",
            "OneDrive",
        ]
        .into_iter()
        .filter_map(from_env)
        .collect();
        if let Some(profile) = from_env("USERPROFILE") {
            dirs.extend(["Desktop", "Documents", "Downloads"].map(|name| profile.join(name)));
        }
        dirs
    }

    fn write_shims(
        bin_dir: &Path,
        music_only: bool,
        report: &mut DesktopReport,
    ) -> Result<(), String> {
        for (name, youtube) in [("rytm.cmd", false), ("ryt.cmd", true)] {
            let path = bin_dir.join(name);
            if youtube && music_only {
                remove_file_if_present(&path, report)?;
            } else {
                report.write_file(&path, &windows_shim(youtube))?;
            }
        }
        // `.exe` precedes `.cmd` in PATHEXT, so old copies would shadow the shims.
        for legacy in ["rytm.exe", "ryt.exe"] {
            let path = bin_dir.join(legacy);
            if let Err(err) = remove_file_if_present(&path, report) {
                report.warn(err);
            }
        }
        Ok(())
    }

    pub(super) fn install(options: &InstallOptions) -> Result<DesktopReport, String> {
        let install_dir = resolve_install_dir(options.install_dir.as_deref())?;
        if let Some(reason) = shared_folder_blocker(&install_dir, &system_dirs(), &user_data_dirs())
        {
            return Err(format!(
                "refusing to install into {}: {reason}",
                install_dir.display()
            ));
        }
        let bin_dir = install_dir.join("bin");
        let current = current_executable()?;
        let mut report = DesktopReport::new("install", &install_dir, options.dry_run);

        let exe = if options.in_place {
            current
        } else {
            if !default_install_dir().is_ok_and(|dir| same_location(&dir, &install_dir)) {
                ensure_dedicated_folder(&install_dir)?;
            }
            let exe = bin_dir.join("UltraFastYT.exe");
            install_executable(&current, &exe, &mut report)?;
            write_shims(&bin_dir, options.music_only, &mut report)?;
            exe
        };
        let exe_dir = exe.parent().unwrap_or(&install_dir).to_path_buf();
        let location = if options.in_place {
            &exe_dir
        } else {
            &install_dir
        };

        let mut add_path = !options.in_place && !options.no_path;
        if add_path && bin_dir.to_string_lossy().contains(';') {
            report.warn("The install path contains `;`, so PATH was left unchanged.");
            add_path = false;
        }

        let mut display_icon = exe.clone().into_os_string();
        display_icon.push(",0");
        let mut run_value = OsString::from("\"");
        run_value.push(&exe);
        run_value.push("\"");
        let flag = |on: bool| OsString::from(if on { "1" } else { "0" });
        let vars = [
            ("RYTM_EXE", exe.clone().into_os_string()),
            ("RYTM_WORKDIR", exe_dir.clone().into_os_string()),
            ("RYTM_DISPLAY_ICON", display_icon),
            ("RYTM_RUN_VALUE", run_value),
            ("RYTM_BIN_DIR", bin_dir.into_os_string()),
            ("RYTM_INSTALL_LOCATION", location.clone().into_os_string()),
            (
                "RYTM_UNINSTALL_STRING",
                windows_uninstall_command(&exe, &install_dir, options.in_place).into(),
            ),
            ("RYTM_VERSION", APP_VERSION.into()),
            ("RYTM_DESKTOP", flag(!options.no_desktop)),
            ("RYTM_STARTUP", flag(!options.no_startup)),
            ("RYTM_ADD_PATH", flag(add_path)),
        ];
        report.executable = Some(exe);
        run_script(INSTALL_SCRIPT, &vars, &mut report)?;
        Ok(report)
    }

    /// A running executable cannot delete its own folder, so a detached `cmd`
    /// does it once this process has exited. The path travels in an environment
    /// variable, never in the command text.
    fn schedule_removal(dir: &Path) -> Result<(), String> {
        let system32 = system32();
        Command::new(system32.join("cmd.exe"))
            .raw_arg(
                r#"/D /V:OFF /S /C "ping -n 2 127.0.0.1 >nul & rmdir /S /Q "%RYTM_REMOVE_DIR%"""#,
            )
            .env("RYTM_REMOVE_DIR", dir)
            .current_dir(&system32)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map(drop)
            .map_err(|e| format!("could not schedule removal of {}: {e}", dir.display()))
    }

    fn remove_install_dir(dir: &Path, report: &mut DesktopReport) -> Result<(), String> {
        if !dir.exists() {
            return Ok(());
        }
        if let Some(reason) = removal_blocker(dir, &system_dirs(), &user_data_dirs()) {
            report.warn(format!("Kept {}: {reason}", dir.display()));
            return Ok(());
        }
        if is_within(&current_executable()?, dir) {
            if report.dry_run {
                report.change(format!(
                    "Schedule removal of {} after UltraFastYT exits",
                    dir.display()
                ));
                return Ok(());
            }
            schedule_removal(dir)?;
            report.change(format!(
                "Scheduled removal of {} for when this process exits",
                dir.display()
            ));
            return Ok(());
        }
        if report.dry_run {
            report.change(format!("Delete {}", dir.display()));
            return Ok(());
        }
        if std::env::current_dir().is_ok_and(|cwd| is_within(&cwd, dir)) {
            let _ = std::env::set_current_dir(system32());
        }
        fs::remove_dir_all(dir).map_err(|e| {
            format!(
                "unregistered UltraFastYT but could not delete {}: {e}; quit UltraFastYT and run uninstall again",
                dir.display()
            )
        })?;
        report.change(format!("Deleted {}", dir.display()));
        Ok(())
    }

    pub(super) fn uninstall(options: &UninstallOptions) -> Result<DesktopReport, String> {
        let install_dir = resolve_install_dir(options.install_dir.as_deref())?;
        let mut report = DesktopReport::new("uninstall", &install_dir, options.dry_run);
        let vars = [("RYTM_BIN_DIR", install_dir.join("bin").into_os_string())];
        run_script(UNINSTALL_SCRIPT, &vars, &mut report)?;
        if !options.keep_binaries {
            remove_install_dir(&install_dir, &mut report)?;
        }
        Ok(report)
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    use super::unix_common::{ensure_location, home_dir, remove_wrappers, write_wrappers};
    use super::{
        DesktopReport, ICON_SVG, InstallOptions, UninstallOptions, absolute_dir,
        current_executable, desktop_entry, install_executable, remove_file_if_present,
    };

    struct Layout {
        root: PathBuf,
        bin_dir: PathBuf,
        data_home: PathBuf,
        menu_entry: PathBuf,
        icon: PathBuf,
        autostart: PathBuf,
    }

    fn xdg_home(variable: &str, home: &Path, fallback: &str) -> PathBuf {
        std::env::var_os(variable)
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute())
            .unwrap_or_else(|| home.join(fallback))
    }

    fn layout(requested: Option<&Path>) -> Result<Layout, String> {
        let home = home_dir()?;
        let data_home = xdg_home("XDG_DATA_HOME", &home, ".local/share");
        let config_home = xdg_home("XDG_CONFIG_HOME", &home, ".config");
        let root = match requested {
            Some(dir) => absolute_dir(dir)?,
            None => home.join(".local"),
        };
        ensure_location(&root)?;
        Ok(Layout {
            bin_dir: root.join("bin"),
            menu_entry: data_home.join("applications/ultrafastyt.desktop"),
            icon: data_home.join("icons/hicolor/scalable/apps/ultrafastyt.svg"),
            autostart: config_home.join("autostart/ultrafastyt.desktop"),
            data_home,
            root,
        })
    }

    /// Both tools are optional; desktops also notice the new files on their own.
    fn refresh_caches(data_home: &Path, report: &mut DesktopReport) {
        if report.dry_run {
            report.change(format!(
                "Run update-desktop-database for {}",
                data_home.join("applications").display()
            ));
            report.change(format!(
                "Run gtk-update-icon-cache for {}",
                data_home.join("icons/hicolor").display()
            ));
            return;
        }
        let quietly = |command: &mut Command| {
            let _ = command
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        };
        quietly(Command::new("update-desktop-database").arg(data_home.join("applications")));
        quietly(
            Command::new("gtk-update-icon-cache")
                .args(["-f", "-t"])
                .arg(data_home.join("icons/hicolor")),
        );
    }

    pub(super) fn install(options: &InstallOptions) -> Result<DesktopReport, String> {
        let layout = layout(options.install_dir.as_deref())?;
        let current = current_executable()?;
        let mut report = DesktopReport::new("install", &layout.root, options.dry_run);

        let exe = if options.in_place {
            current
        } else {
            let exe = layout.bin_dir.join("UltraFastYT");
            install_executable(&current, &exe, &mut report)?;
            write_wrappers(&layout.bin_dir, &exe, options.music_only, &mut report)?;
            exe
        };

        let mut files = vec![
            (&layout.icon, ICON_SVG.to_string()),
            (&layout.menu_entry, desktop_entry(&exe, false)?),
        ];
        if options.no_startup {
            remove_file_if_present(&layout.autostart, &mut report)?;
        } else {
            files.push((&layout.autostart, desktop_entry(&exe, true)?));
        }
        for (path, contents) in files {
            report.write_file(path, &contents)?;
        }
        refresh_caches(&layout.data_home, &mut report);
        report.executable = Some(exe);
        Ok(report)
    }

    pub(super) fn uninstall(options: &UninstallOptions) -> Result<DesktopReport, String> {
        let layout = layout(options.install_dir.as_deref())?;
        let mut report = DesktopReport::new("uninstall", &layout.root, options.dry_run);
        for path in [&layout.menu_entry, &layout.icon, &layout.autostart] {
            remove_file_if_present(path, &mut report)?;
        }
        if !options.keep_binaries {
            remove_wrappers(&layout.bin_dir, &mut report)?;
            remove_file_if_present(&layout.bin_dir.join("UltraFastYT"), &mut report)?;
            if options.install_dir.is_some() {
                for dir in [&layout.bin_dir, &layout.root] {
                    if report.dry_run {
                        if dir.is_dir() {
                            report.change(format!("Remove {} if empty", dir.display()));
                        }
                    } else {
                        let _ = fs::remove_dir(dir);
                    }
                }
            }
        }
        refresh_caches(&layout.data_home, &mut report);
        Ok(report)
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use std::fs;
    use std::path::{Path, PathBuf};

    use super::unix_common::{
        ensure_location, home_dir, remove_wrappers, write_executable, write_wrappers,
    };
    use super::{
        DesktopReport, ICON_SVG, InstallOptions, MAC_BUNDLE_ID, UninstallOptions, absolute_dir,
        current_executable, info_plist, install_executable, launch_agent_plist, mac_bundle_path,
        posix_shim, remove_file_if_present, same_location,
    };

    struct Layout {
        bundle: PathBuf,
        executable: PathBuf,
        info_plist: PathBuf,
        resources: PathBuf,
        wrapper_dir: PathBuf,
        launch_agent: PathBuf,
    }

    fn layout(requested: Option<&Path>) -> Result<Layout, String> {
        let home = home_dir()?;
        let requested = requested.map(absolute_dir).transpose()?;
        let bundle = mac_bundle_path(requested.as_deref(), &home);
        ensure_location(&bundle)?;
        let contents = bundle.join("Contents");
        Ok(Layout {
            executable: contents.join("MacOS/UltraFastYT"),
            info_plist: contents.join("Info.plist"),
            resources: contents.join("Resources"),
            wrapper_dir: home.join(".local/bin"),
            launch_agent: home.join(format!("Library/LaunchAgents/{MAC_BUNDLE_ID}.plist")),
            bundle,
        })
    }

    fn is_our_bundle(layout: &Layout) -> bool {
        fs::read_to_string(&layout.info_plist).is_ok_and(|text| text.contains(MAC_BUNDLE_ID))
    }

    fn adjacent_icns(exe: &Path) -> Option<PathBuf> {
        let folder = exe.parent()?;
        [
            folder.join("AppIcon.icns"),
            folder.join("../Resources/AppIcon.icns"),
        ]
        .into_iter()
        .find(|candidate| candidate.is_file())
    }

    pub(super) fn install(options: &InstallOptions) -> Result<DesktopReport, String> {
        let layout = layout(options.install_dir.as_deref())?;
        let occupied =
            fs::read_dir(&layout.bundle).is_ok_and(|mut entries| entries.next().is_some());
        if occupied && !is_our_bundle(&layout) {
            return Err(format!(
                "refusing to overwrite {}: it is not an UltraFastYT bundle",
                layout.bundle.display()
            ));
        }
        let current = current_executable()?;
        let mut report = DesktopReport::new("install", &layout.bundle, options.dry_run);

        let icns_source = adjacent_icns(&current);
        let icns = layout.resources.join("AppIcon.icns");
        // Written first: it is what lets a re-run adopt a half-built bundle.
        report.write_file(
            &layout.info_plist,
            &info_plist(icns_source.is_some() || icns.is_file()),
        )?;
        report.write_file(&layout.resources.join("ultrafastyt.svg"), ICON_SVG)?;
        if let Some(source) = icns_source
            && !(icns.is_file() && same_location(&source, &icns))
        {
            if report.dry_run {
                report.change(format!("Copy {} to {}", source.display(), icns.display()));
            } else {
                fs::copy(&source, &icns)
                    .map_err(|e| format!("cannot copy {}: {e}", source.display()))?;
            }
        }

        let exe = if options.in_place {
            if !(layout.executable.is_file() && same_location(&current, &layout.executable)) {
                let contents = posix_shim(&current, false)?;
                if report.dry_run {
                    report.change(format!(
                        "Write executable launcher {} for {}",
                        layout.executable.display(),
                        current.display()
                    ));
                } else {
                    write_executable(&layout.executable, &contents)?;
                }
            }
            current
        } else {
            install_executable(&current, &layout.executable, &mut report)?;
            write_wrappers(
                &layout.wrapper_dir,
                &layout.executable,
                options.music_only,
                &mut report,
            )?;
            layout.executable.clone()
        };
        if !report.dry_run {
            report.change(format!("Created {}", layout.bundle.display()));
        }

        if options.no_startup {
            remove_file_if_present(&layout.launch_agent, &mut report)?;
        } else {
            report.write_file(&layout.launch_agent, &launch_agent_plist(&exe)?)?;
        }
        report.executable = Some(exe);
        Ok(report)
    }

    pub(super) fn uninstall(options: &UninstallOptions) -> Result<DesktopReport, String> {
        let layout = layout(options.install_dir.as_deref())?;
        let mut report = DesktopReport::new("uninstall", &layout.bundle, options.dry_run);
        remove_file_if_present(&layout.launch_agent, &mut report)?;
        if options.keep_binaries {
            return Ok(report);
        }
        remove_wrappers(&layout.wrapper_dir, &mut report)?;
        // `install.sh` also links the bundle executable onto PATH.
        let link = layout.wrapper_dir.join("UltraFastYT");
        if fs::read_link(&link).is_ok_and(|target| target == layout.executable) {
            remove_file_if_present(&link, &mut report)?;
        }
        if is_our_bundle(&layout) {
            if report.dry_run {
                report.change(format!("Delete {}", layout.bundle.display()));
            } else {
                fs::remove_dir_all(&layout.bundle)
                    .map_err(|e| format!("cannot delete {}: {e}", layout.bundle.display()))?;
                report.change(format!("Deleted {}", layout.bundle.display()));
            }
        } else if layout.bundle.exists() {
            report.warn(format!(
                "Kept {}: it is not an UltraFastYT bundle",
                layout.bundle.display()
            ));
        }
        Ok(report)
    }
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
mod platform {
    use super::{DesktopReport, InstallOptions, UninstallOptions};

    const UNSUPPORTED: &str = "install and uninstall support Windows, macOS, and Linux only";

    pub(super) fn install(_options: &InstallOptions) -> Result<DesktopReport, String> {
        Err(UNSUPPORTED.to_string())
    }

    pub(super) fn uninstall(_options: &UninstallOptions) -> Result<DesktopReport, String> {
        Err(UNSUPPORTED.to_string())
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use clap::Parser as _;

    use super::*;
    use crate::cli::{CliArgs, CliCommand, execute_subcommand_with_format};
    use crate::should_attach_parent_console;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!(
                "rytm-install-test-{}",
                uuid::Uuid::new_v4().simple()
            ));
            fs::create_dir_all(&dir).expect("scratch dir");
            Self(dir)
        }

        fn file(&self, relative: &str, contents: &str) -> PathBuf {
            let path = self.0.join(relative);
            write_file(&path, contents).expect("scratch file");
            path
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn info_plist_describes_the_bundle() {
        let plain = info_plist(false);
        assert!(plain.starts_with("<?xml"));
        for entry in [
            "<key>CFBundleExecutable</key><string>UltraFastYT</string>",
            "<key>CFBundleIdentifier</key><string>com.yebisu.ultrafastyt</string>",
            "<key>CFBundlePackageType</key><string>APPL</string>",
        ] {
            assert!(plain.contains(entry), "missing {entry}");
        }
        assert!(plain.contains(&format!(
            "<key>CFBundleShortVersionString</key><string>{}</string>",
            env!("CARGO_PKG_VERSION")
        )));
        assert!(!plain.contains("CFBundleIconFile"));
        assert!(info_plist(true).contains("<key>CFBundleIconFile</key><string>AppIcon</string>"));
        assert!(ICON_SVG.trim_start().starts_with("<svg"));
    }

    #[test]
    fn launch_agent_escapes_the_program_path() {
        let plist = launch_agent_plist(Path::new("/Users/a&b/<x>/UltraFastYT")).expect("plist");
        assert!(plist.contains("<string>/Users/a&amp;b/&lt;x&gt;/UltraFastYT</string>"));
        assert!(plist.contains("<key>RunAtLoad</key><true/>"));
        assert!(plist.ends_with("</dict>\n</plist>\n"));
    }

    #[test]
    fn mac_bundle_path_accepts_a_bundle_or_its_folder() {
        let home = Path::new("/Users/me");
        assert_eq!(
            mac_bundle_path(None, home),
            home.join("Applications").join("UltraFastYT.app")
        );
        assert_eq!(
            mac_bundle_path(Some(Path::new("/Applications")), home),
            Path::new("/Applications").join("UltraFastYT.app")
        );
        assert_eq!(
            mac_bundle_path(Some(Path::new("/Applications/Tube.app")), home),
            PathBuf::from("/Applications/Tube.app")
        );
    }

    #[test]
    fn desktop_entry_quotes_exec_per_the_specification() {
        let entry = desktop_entry(
            Path::new(r#"/opt/My Apps/$a`b"c\d 100%/UltraFastYT"#),
            false,
        )
        .expect("entry");
        assert!(entry.starts_with("[Desktop Entry]\nType=Application\n"));
        assert!(
            entry.contains(r#"Exec="/opt/My Apps/\\$a\\`b\\"c\\\\d 100%%/UltraFastYT""#),
            "{entry}"
        );
        assert!(entry.contains("\nIcon=ultrafastyt\n"));
        assert!(entry.contains("\nTerminal=false\n"));
        assert!(!entry.contains("Autostart"));

        let autostart = desktop_entry(Path::new("/usr/bin/UltraFastYT"), true).expect("autostart");
        assert!(autostart.ends_with("X-GNOME-Autostart-enabled=true\n"));
        assert!(desktop_entry(Path::new("/tmp/a\nExec=evil"), false).is_err());
    }

    #[test]
    fn posix_shims_quote_the_path_and_forward_arguments() {
        let exe = Path::new("/home/o'brien/$x/UltraFastYT");
        assert_eq!(
            posix_shim(exe, false).expect("rytm"),
            "#!/bin/sh\nexec '/home/o'\\''brien/$x/UltraFastYT' \"$@\"\n"
        );
        let ryt = posix_shim(exe, true).expect("ryt");
        assert!(ryt.ends_with("/UltraFastYT' --youtube \"$@\"\n"));
    }

    #[test]
    fn only_wrappers_that_launch_ultrafastyt_may_be_replaced() {
        let scratch = Scratch::new();
        let ours = scratch.file(
            "rytm",
            &posix_shim(Path::new("/x/UltraFastYT"), false).expect("shim"),
        );
        let relative = scratch.file(
            "ryt",
            "BIN=\"$DIR/UltraFastYT\"\nexec \"$BIN\" --youtube \"$@\"\n",
        );
        let other = scratch.file("other", "#!/bin/sh\nexec some-other-tool \"$@\"\n");
        assert!(!is_foreign_file(&ours));
        assert!(!is_foreign_file(&relative));
        assert!(!is_foreign_file(&scratch.0.join("missing")));
        assert!(is_foreign_file(&other));
    }

    #[test]
    fn windows_shims_follow_scripts_shims_with_crlf() {
        let rytm = windows_shim(false);
        let ryt = windows_shim(true);
        for shim in [&rytm, &ryt] {
            assert!(shim.starts_with("@echo off\r\n"));
            assert_eq!(shim.matches('\n').count(), shim.matches("\r\n").count());
        }
        assert!(rytm.contains("\r\n\"%~dp0UltraFastYT.exe\" %*\r\n"));
        assert!(!rytm.contains("--youtube"));
        assert!(ryt.contains("\r\n\"%~dp0UltraFastYT.exe\" --youtube %*\r\n"));
    }

    #[test]
    fn uninstall_command_uses_the_bundled_script_only_for_copied_installs() {
        let scratch = Scratch::new();
        let exe = scratch.0.join("bin").join("UltraFastYT.exe");
        let direct = format!(
            "\"{}\" uninstall --install-dir \"{}\"",
            exe.display(),
            scratch.0.display()
        );
        assert_eq!(windows_uninstall_command(&exe, &scratch.0, false), direct);

        let script = scratch.file("uninstall.ps1", "");
        assert_eq!(
            windows_uninstall_command(&exe, &scratch.0, false),
            format!(
                "powershell.exe -NoProfile -ExecutionPolicy Bypass -File \"{}\" -InstallDir \"{}\"",
                script.display(),
                scratch.0.display()
            )
        );
        assert_eq!(
            windows_uninstall_command(&exe, &scratch.0, true),
            format!("{direct} --keep-binaries")
        );
    }

    #[test]
    fn removal_guard_requires_an_install_marker_away_from_roots() {
        let root = Path::new(if cfg!(windows) { r"C:\" } else { "/" });
        let blocked = removal_blocker(root, &[], &[]).expect("root is blocked");
        assert!(blocked.contains("root"), "{blocked}");
        #[cfg(windows)]
        assert!(is_filesystem_root(Path::new(r"\\server\share")));
        assert!(removal_blocker(Path::new("relative/dir"), &[], &[]).is_some());

        let scratch = Scratch::new();
        let dir = scratch.0.join("app");
        scratch.file("app/UltraFastYT.exe", "");
        assert!(
            removal_blocker(&dir, &[], &[])
                .expect("a marker outside bin does not count")
                .contains("bin")
        );
        let legacy = scratch.file("app/bin/rytm.exe", "");
        assert_eq!(removal_blocker(&dir, &[], &[]), None);
        fs::remove_file(legacy).expect("drop legacy marker");
        scratch.file("app/bin/UltraFastYT.exe", "");
        assert_eq!(removal_blocker(&dir, &[], &[]), None);

        let partial = scratch.0.join("partial");
        scratch.file("partial/bin/UltraFastYT.exe.old-7", "");
        assert_eq!(removal_blocker(&partial, &[], &[]), None, "retry converges");
        scratch.file("partial/bin/notes.txt", "");
        assert!(removal_blocker(&partial, &[], &[]).is_some());
    }

    #[test]
    fn removal_guard_protects_system_and_user_data() {
        let scratch = Scratch::new();
        let home = scratch.0.join("home");
        scratch.file("home/bin/UltraFastYT.exe", "");
        let nested = [home.join("AppData")];
        assert!(removal_blocker(&home, &nested, &[]).is_some(), "ancestor");
        assert!(removal_blocker(&home, std::slice::from_ref(&home), &[]).is_some());
        assert!(removal_blocker(&home, &[], &nested).is_some(), "holds data");

        let data = [scratch.0.join("data")];
        scratch.file("data/app/bin/UltraFastYT.exe", "");
        let inside = removal_blocker(&data[0].join("app"), &[], &data).expect("inside data");
        assert!(inside.contains("user data"), "{inside}");

        scratch.file("home/bin/rytm-portable/config.toml", "");
        let portable = removal_blocker(&home, &[], &[]).expect("portable data");
        assert!(portable.contains("portable"), "{portable}");
    }

    #[test]
    fn custom_install_folder_must_be_new_empty_or_ours() {
        let scratch = Scratch::new();
        assert!(ensure_dedicated_folder(&scratch.0.join("new")).is_ok());
        assert!(ensure_dedicated_folder(&scratch.0).is_ok());
        scratch.file("bin/UltraFastYT.exe.new-42", "");
        assert!(
            ensure_dedicated_folder(&scratch.0).is_ok(),
            "interrupted run"
        );
        scratch.file("bin/other-tool.exe", "");
        assert!(ensure_dedicated_folder(&scratch.0).is_err());
        scratch.file("bin/UltraFastYT.exe", "");
        assert!(
            ensure_dedicated_folder(&scratch.0).is_ok(),
            "existing install"
        );
    }

    #[test]
    fn executable_install_replaces_and_converges() {
        let scratch = Scratch::new();
        let source = scratch.file("download/UltraFastYT-new", "v2");
        let dest = scratch.file("app/bin/UltraFastYT", "v1");
        let stale = scratch.file("app/bin/UltraFastYT.old-1", "v0");
        let mut report = DesktopReport::new("install", &scratch.0, false);

        install_executable(&source, &dest, &mut report).expect("replace");
        assert_eq!(fs::read_to_string(&dest).expect("dest"), "v2");
        assert!(!stale.exists());

        install_executable(&dest, &dest, &mut report).expect("same file");
        assert_eq!(fs::read_to_string(&dest).expect("dest"), "v2");
        assert!(report.changes[1].starts_with("Executable already in place"));
        let leftovers = fs::read_dir(scratch.0.join("app/bin"))
            .expect("bin")
            .count();
        assert_eq!(leftovers, 1);
    }

    #[test]
    fn dry_run_executable_and_file_changes_are_read_only() {
        let scratch = Scratch::new();
        let source = scratch.file("download/UltraFastYT-new", "v2");
        let dest = scratch.file("app/bin/UltraFastYT", "v1");
        let stale = scratch.file("app/bin/UltraFastYT.old-1", "v0");
        let mut report = DesktopReport::new("install", &scratch.0, true);
        let new_file = scratch.0.join("missing/entry");
        report.write_file(&new_file, "contents").unwrap();
        install_executable(&source, &dest, &mut report).unwrap();
        remove_file_if_present(&source, &mut report).unwrap();

        assert!(!new_file.parent().unwrap().exists());
        assert_eq!(fs::read_to_string(&dest).unwrap(), "v1");
        assert_eq!(fs::read_to_string(&stale).unwrap(), "v0");
        assert_eq!(fs::read_to_string(&source).unwrap(), "v2");
        assert!(
            report
                .render(false)
                .unwrap()
                .contains("dry run. Planned changes:")
        );
        let json: serde_json::Value = serde_json::from_str(&report.render(true).unwrap()).unwrap();
        assert_eq!(json["dry_run"], true);
        let changes = json["changes"].as_array().unwrap();
        assert_eq!(changes.len(), 4);
        for (change, path) in changes.iter().zip([new_file, stale, dest, source]) {
            let actual = change.as_str().unwrap().replace('\\', "/");
            let expected = path.to_string_lossy().replace('\\', "/");
            assert!(actual.contains(&expected), "{actual} did not include {expected}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_dry_run_reports_shortcuts_registry_path_and_binary_removal() {
        let scratch = Scratch::new();
        let empty = scratch.0.join("new");
        let report = install(&InstallOptions {
            install_dir: Some(empty.clone()),
            dry_run: true,
            ..InstallOptions::default()
        })
        .unwrap();
        let plan = report.changes.join("\n");
        assert!(plan.contains("Create shortcut"));
        assert!(plan.contains(r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run"));
        assert!(plan.contains(r"HKCU\Environment value Path"));
        assert!(plan.contains(
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\RustYouTubeMusic"
        ));
        assert!(plan.contains(&empty.join(r"bin\rytm.cmd").display().to_string()));
        assert!(!empty.exists());

        let installed = scratch.file("installed/bin/UltraFastYT.exe", "keep me");
        let opts = UninstallOptions {
            install_dir: Some(scratch.0.join("installed")),
            dry_run: true,
            ..UninstallOptions::default()
        };
        let report = uninstall(&opts).unwrap();
        let deletion = format!("Delete {}", opts.install_dir.as_ref().unwrap().display());
        assert!(report.changes.contains(&deletion));
        assert_eq!(fs::read_to_string(&installed).unwrap(), "keep me");

        let kept = uninstall(&UninstallOptions {
            keep_binaries: true,
            ..opts
        })
        .unwrap();
        assert!(!kept.changes.contains(&deletion));
        assert_eq!(fs::read_to_string(installed).unwrap(), "keep me");
    }

    #[test]
    fn report_renders_as_text_or_json() {
        let mut report = DesktopReport::new("install", Path::new("somewhere"), false);
        report.change("Did a thing");
        report.warn("Mind this");
        let text = report.render(false).expect("text");
        assert!(text.starts_with("UltraFastYT install complete.\n"));
        assert!(text.contains("\n  - Did a thing\n  ! Mind this"));
        let json: serde_json::Value =
            serde_json::from_str(&report.render(true).expect("json")).expect("valid json");
        assert_eq!(json["action"], "install");
        assert_eq!(json["changes"][0], "Did a thing");
        assert_eq!(json["warnings"][0], "Mind this");
    }

    #[test]
    fn parses_install_and_uninstall_flags() {
        let bare = CliArgs::try_parse_from(["rytm", "install"]).expect("bare install");
        assert_eq!(
            bare.command,
            Some(CliCommand::Install {
                install_dir: None,
                in_place: false,
                no_desktop: false,
                no_startup: false,
                no_path: false,
                music_only: false,
                dry_run: false,
            })
        );

        let full = CliArgs::try_parse_from([
            "rytm",
            "install",
            "--install-dir",
            "apps/tube",
            "--in-place",
            "--no-desktop",
            "--no-startup",
            "--no-path",
            "--music-only",
            "--dry-run",
            "--json",
        ])
        .expect("full install");
        assert!(full.json);
        assert_eq!(
            full.command,
            Some(CliCommand::Install {
                install_dir: Some("apps/tube".into()),
                in_place: true,
                no_desktop: true,
                no_startup: true,
                no_path: true,
                music_only: true,
                dry_run: true,
            })
        );

        let removal = CliArgs::try_parse_from([
            "UltraFastYT",
            "uninstall",
            "--install-dir",
            "apps/tube",
            "--keep-binaries",
            "--dry-run",
            "--json",
        ])
        .expect("uninstall");
        assert!(removal.json);
        assert_eq!(
            removal.command,
            Some(CliCommand::Uninstall {
                install_dir: Some("apps/tube".into()),
                keep_binaries: true,
                dry_run: true,
            })
        );
        assert!(CliArgs::try_parse_from(["rytm", "uninstall", "--in-place"]).is_err());
    }

    #[tokio::test]
    async fn install_and_uninstall_are_never_forwarded() {
        for argv in [["rytm", "install"], ["rytm", "uninstall"]] {
            let command = CliArgs::try_parse_from(argv)
                .expect("parses")
                .command
                .expect("subcommand");
            let err = execute_subcommand_with_format(Path::new("."), &command, false)
                .await
                .expect_err("runs locally");
            assert!(err.contains("run_app"), "{err}");
        }
    }

    #[test]
    fn install_and_uninstall_attach_the_parent_console() {
        for subcommand in ["install", "uninstall"] {
            assert!(
                should_attach_parent_console(&[OsString::from(subcommand)]),
                "{subcommand} must attach the parent console"
            );
        }
    }
}
