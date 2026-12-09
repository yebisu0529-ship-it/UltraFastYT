use std::env;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use chrono::Utc;
use rytm_core::UpdateStatus;
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

pub(crate) const API_BASE_URL: &str = "https://api.github.com";
const RELEASE_PATH: &str = "/repos/yebisu0529-ship-it/UltraFastYT/releases?per_page=15";
const CHECKSUM_NAME: &str = "SHA256SUMS.txt";
const DEV_REASON: &str = "running from development build directory; use cargo or install.ps1";
const MAX_RELEASES_JSON_BYTES: usize = 4 * 1024 * 1024;
const MAX_ARCHIVE_BYTES: u64 = 512 * 1024 * 1024;

pub fn current_version() -> &'static str {
    option_env!("RYTM_BUILD_VERSION").unwrap_or(env!("CARGO_PKG_VERSION"))
}

fn current_edition() -> &'static str {
    if cfg!(feature = "rustyoutube") {
        "full"
    } else {
        "musiconly"
    }
}

fn current_platform() -> &'static str {
    match (env::consts::OS, env::consts::ARCH) {
        ("windows", "x86_64") => "windows-x86_64",
        ("macos", "aarch64") => "aarch64-apple-darwin",
        ("macos", "x86_64") => "x86_64-apple-darwin",
        ("linux", "x86_64") if cfg!(target_env = "gnu") => "x86_64-unknown-linux-gnu",
        _ => "unsupported",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InstallLayout {
    InstalledWindows,
    StandaloneWindows,
    MacAppBundle,
    UnixBinary,
    CargoTargetDev,
}

pub(crate) struct InstallTarget {
    layout: InstallLayout,
    exe: PathBuf,
    root: PathBuf,
    blocked: Option<&'static str>,
}

impl InstallTarget {
    pub(crate) fn ensure_allowed(&self) -> Result<(), String> {
        self.blocked.map_or(Ok(()), |reason| Err(reason.into()))
    }

    pub(crate) fn current(allow_dev: bool) -> Result<Self, String> {
        let exe =
            env::current_exe().map_err(|error| format!("Cannot locate UltraFastYT: {error}"))?;
        detect_install_layout(&exe, allow_dev)
    }
}

fn detect_install_layout(exe_path: &Path, allow_dev: bool) -> Result<InstallTarget, String> {
    // The OS resolves launch shims before entering this executable. Resolve a
    // symlink too, so that only the binary it points to is replaced.
    #[cfg(unix)]
    let exe = exe_path
        .canonicalize()
        .unwrap_or_else(|_| exe_path.to_path_buf());
    #[cfg(not(unix))]
    let exe = exe_path.to_path_buf();

    let dir = exe
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .ok_or_else(|| format!("Cannot find the install directory for {}", exe.display()))?;
    let mut root = dir;
    let cargo_target = dir.ancestors().any(|ancestor| {
        matches!(
            ancestor.file_name().and_then(|name| name.to_str()),
            Some("debug" | "release")
        ) && ancestor.parent().is_some_and(|parent| {
            parent.file_name().is_some_and(|name| name == "target")
                || parent
                    .parent()
                    .and_then(Path::file_name)
                    .is_some_and(|name| name == "target")
        })
    });

    let layout = if cargo_target {
        InstallLayout::CargoTargetDev
    } else if cfg!(windows) {
        if let Some(parent) = dir.parent().filter(|_| {
            dir.file_name()
                .is_some_and(|name| name.eq_ignore_ascii_case("bin"))
                && (dir.join("UltraFastYT.exe").is_file()
                    || dir
                        .parent()
                        .is_some_and(|parent| parent.join("uninstall.ps1").is_file()))
        }) {
            root = parent;
            InstallLayout::InstalledWindows
        } else if dir.join("uninstall.ps1").is_file() {
            InstallLayout::InstalledWindows
        } else {
            InstallLayout::StandaloneWindows
        }
    } else if let Some(bundle) = dir.parent().and_then(Path::parent).filter(|bundle| {
        cfg!(target_os = "macos")
            && dir.ends_with("Contents/MacOS")
            && bundle.extension().is_some_and(|ext| ext == "app")
    }) {
        root = bundle;
        InstallLayout::MacAppBundle
    } else {
        InstallLayout::UnixBinary
    };

    let blocked = if cargo_target && !allow_dev {
        Some(DEV_REASON)
    } else if current_platform() == "unsupported" {
        Some("Self-update is unavailable on this platform.")
    } else {
        None
    };
    let root = root.to_path_buf();
    Ok(InstallTarget {
        layout,
        exe,
        root,
        blocked,
    })
}

pub(crate) fn initial_status(target: &Result<InstallTarget, String>) -> UpdateStatus {
    let reason = match target {
        Ok(target) => target.blocked.map(str::to_owned),
        Err(error) => Some(error.clone()),
    };
    UpdateStatus {
        current_version: current_version().into(),
        edition: current_edition().into(),
        platform: current_platform().into(),
        state: "idle".into(),
        can_self_update: reason.is_none(),
        cannot_self_update_reason: reason,
        ..UpdateStatus::default()
    }
}

#[derive(Debug, Deserialize)]
struct Release {
    tag_name: String,
    name: Option<String>,
    html_url: Option<String>,
    body: Option<String>,
    published_at: Option<String>,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Debug, Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    size: u64,
}

pub(crate) struct ReleaseUpdate {
    version: Version,
    release: Release,
    archive_index: usize,
    checksum_index: usize,
}

impl ReleaseUpdate {
    fn archive(&self) -> &Asset {
        &self.release.assets[self.archive_index]
    }
}

fn archive_name(version: &Version, edition: &str, platform: &str) -> String {
    let suffix = if edition == "musiconly" {
        "-musiconly"
    } else {
        ""
    };
    let extension = if platform == "windows-x86_64" {
        "zip"
    } else {
        "tar.gz"
    };
    format!("UltraFastYT-v{version}-{platform}{suffix}.{extension}")
}

fn parse_version(tag: &str) -> Result<Version, String> {
    Version::parse(tag.trim_start_matches(['v', 'V']))
        .map_err(|error| format!("Invalid version {tag:?}: {error}"))
}

/// Pick the highest-SemVer non-draft release matching edition, platform, prerelease filter, and optional bounds.
fn find_best_release_index(
    releases: &[Release],
    min_exclusive: Option<&Version>,
    requested: Option<&Version>,
    edition: &str,
    platform: &str,
    include_prereleases: bool,
) -> Option<(usize, Version, usize, usize)> {
    releases
        .iter()
        .enumerate()
        .filter_map(|(release_index, release)| {
            let version = parse_version(&release.tag_name).ok()?;
            let is_newer = min_exclusive.is_none_or(|cur| version.cmp_precedence(cur).is_gt());
            if release.draft
                || (!include_prereleases && (release.prerelease || !version.pre.is_empty()))
                || !is_newer
                || requested.is_some_and(|requested| requested != &version)
            {
                return None;
            }
            let expected = archive_name(&version, edition, platform);
            let archive_index = release
                .assets
                .iter()
                .position(|asset| asset.name == expected)?;
            let checksum_index = release
                .assets
                .iter()
                .position(|asset| asset.name == CHECKSUM_NAME)?;
            Some((release_index, version, archive_index, checksum_index))
        })
        .max_by(|left, right| left.1.cmp_precedence(&right.1))
}

#[cfg_attr(not(test), allow(dead_code))]
fn select_release(
    mut releases: Vec<Release>,
    current: &Version,
    requested: Option<&Version>,
    edition: &str,
    platform: &str,
    include_prereleases: bool,
) -> Option<ReleaseUpdate> {
    let (idx, version, archive_index, checksum_index) = find_best_release_index(
        &releases,
        Some(current),
        requested,
        edition,
        platform,
        include_prereleases,
    )?;
    Some(ReleaseUpdate {
        version,
        release: releases.swap_remove(idx),
        archive_index,
        checksum_index,
    })
}

fn apply_release_metadata(
    status: &mut UpdateStatus,
    version: &Version,
    release: &Release,
    archive: &Asset,
) {
    status.latest_version = Some(version.to_string());
    status.release_name = release.name.clone();
    status.release_url = release.html_url.clone();
    status.release_notes = release.body.clone();
    status.published_at = release.published_at.clone();
    status.prerelease = release.prerelease || !version.pre.is_empty();
    status.asset_name = Some(archive.name.clone());
    status.asset_size = Some(archive.size);
}

fn clear_release_metadata(status: &mut UpdateStatus) {
    status.latest_version = None;
    status.release_name = None;
    status.release_url = None;
    status.release_notes = None;
    status.published_at = None;
    status.prerelease = false;
    status.asset_name = None;
    status.asset_size = None;
}

fn is_official_update_url(url: &reqwest::Url) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port_or_known_default() == Some(443)
        && matches!(
            url.host_str(),
            Some(
                "github.com"
                    | "api.github.com"
                    | "objects.githubusercontent.com"
                    | "release-assets.githubusercontent.com"
                    | "codeload.github.com"
            )
        )
}

fn is_allowed_update_url(url: &reqwest::Url) -> bool {
    #[cfg(test)]
    if url.scheme() == "http"
        && url.username().is_empty()
        && url.password().is_none()
        && matches!(url.host_str(), Some("127.0.0.1" | "[::1]"))
    {
        return true;
    }
    is_official_update_url(url)
}

fn parse_update_url(raw: &str) -> Result<reqwest::Url, String> {
    let url = reqwest::Url::parse(raw).map_err(|_| "Invalid update URL.")?;
    let (scheme, remainder) = raw.split_once("://").ok_or("Invalid update URL.")?;
    let authority = remainder.split(['/', '?', '#']).next().unwrap_or_default();
    if !scheme.eq_ignore_ascii_case(url.scheme())
        || authority.is_empty()
        || authority.contains(['@', '\\'])
        || !is_allowed_update_url(&url)
    {
        return Err("Update URLs must use HTTPS on an official GitHub host.".into());
    }
    Ok(url)
}

fn http_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent("UltraFastYT-Updater")
        .connect_timeout(Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if !is_allowed_update_url(attempt.url()) {
                attempt.error("Update redirect must use HTTPS on an official GitHub host.")
            } else if attempt.previous().len() >= 10 {
                attempt.error("Too many update redirects.")
            } else {
                attempt.follow()
            }
        }))
        .build()
        .map_err(|error| error.to_string())
}

pub(crate) async fn check_for_updates(
    api_base_url: &str,
    status: &mut UpdateStatus,
    include_prereleases: bool,
    requested: Option<&str>,
) -> Result<Option<ReleaseUpdate>, String> {
    let current = parse_version(&status.current_version)?;
    let requested = requested.map(parse_version).transpose()?;
    let release_url = parse_update_url(&format!(
        "{}{RELEASE_PATH}",
        api_base_url.trim_end_matches('/')
    ))?;
    let mut releases_resp = http_client()?
        .get(release_url)
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|error| format!("Cannot check GitHub releases: {error}"))?;
    let releases_bytes = read_bounded_bytes(&mut releases_resp, MAX_RELEASES_JSON_BYTES)
        .await
        .map_err(|error| format!("Cannot read GitHub releases: {error}"))?;
    let mut releases: Vec<Release> = serde_json::from_slice(&releases_bytes)
        .map_err(|error| format!("Cannot read GitHub releases: {error}"))?;

    let upgrade_match = find_best_release_index(
        &releases,
        Some(&current),
        requested.as_ref(),
        &status.edition,
        &status.platform,
        include_prereleases,
    );
    let latest_match = if upgrade_match.is_none() && requested.is_none() {
        find_best_release_index(
            &releases,
            None,
            None,
            &status.edition,
            &status.platform,
            include_prereleases,
        )
    } else {
        None
    };
    let update = upgrade_match.map(
        |(idx, version, archive_index, checksum_index)| ReleaseUpdate {
            version,
            release: releases.swap_remove(idx),
            archive_index,
            checksum_index,
        },
    );
    status.checked_at = Some(Utc::now().to_rfc3339());
    status.error = None;
    if let Some(update) = &update {
        status.state = "available".into();
        status.available = true;
        apply_release_metadata(status, &update.version, &update.release, update.archive());
        status.message = Some(format!("UltraFastYT {} is available.", update.version));
    } else if let Some(requested) = requested {
        return Err(format!(
            "No compatible update to {requested} is available for {} ({}), newer than {current}.",
            status.platform, status.edition
        ));
    } else {
        status.state = "up_to_date".into();
        status.available = false;
        if let Some((idx, version, archive_index, _)) = latest_match {
            let release = &releases[idx];
            apply_release_metadata(status, &version, release, &release.assets[archive_index]);
            status.message = Some(format!(
                "UltraFastYT {} is up to date.",
                status.current_version
            ));
        } else {
            clear_release_metadata(status);
            status.message = Some("No newer compatible release is available.".into());
        }
    }
    Ok(update)
}

pub(crate) struct StagedUpdate {
    dir: PathBuf,
    archive: PathBuf,
    handed_off: bool,
}

impl Drop for StagedUpdate {
    fn drop(&mut self) {
        if !self.handed_off {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

pub(crate) async fn stage_and_verify_update(
    update: &ReleaseUpdate,
    progress: impl Fn(&str, &str),
) -> Result<StagedUpdate, String> {
    stage_in(update, &env::temp_dir(), progress).await
}

async fn stage_in(
    update: &ReleaseUpdate,
    temp: &Path,
    progress: impl Fn(&str, &str),
) -> Result<StagedUpdate, String> {
    let archive_url = parse_update_url(&update.archive().browser_download_url)?;
    let checksum = &update.release.assets[update.checksum_index];
    let checksum_url = parse_update_url(&checksum.browser_download_url)?;
    let dir = temp.join(format!("ultrafastyt-upd-{}", uuid::Uuid::new_v4()));
    #[cfg(unix)]
    let created = {
        use std::os::unix::fs::DirBuilderExt as _;
        std::fs::DirBuilder::new().mode(0o700).create(&dir)
    };
    #[cfg(not(unix))]
    let created = std::fs::create_dir(&dir);
    created.map_err(|error| format!("Cannot create update staging directory: {error}"))?;
    let archive = dir.join(&update.archive().name);
    let staged = StagedUpdate {
        dir,
        archive,
        handed_off: false,
    };

    progress(
        "downloading",
        "Downloading the release archive and checksums.",
    );
    let client = http_client()?;
    let mut sums = download_response(&client, checksum_url, &checksum.name).await?;
    let mut checksum_bytes = Vec::new();
    while let Some(chunk) = sums.chunk().await.map_err(|error| error.to_string())? {
        if checksum_bytes.len() + chunk.len() > 1024 * 1024 {
            return Err("SHA256SUMS.txt exceeds 1 MiB.".into());
        }
        checksum_bytes.extend_from_slice(&chunk);
    }
    tokio::fs::write(staged.dir.join(CHECKSUM_NAME), &checksum_bytes)
        .await
        .map_err(|error| format!("Cannot stage checksums: {error}"))?;

    let expected_archive_size = update.archive().size;
    if expected_archive_size > MAX_ARCHIVE_BYTES {
        return Err(format!(
            "Release archive {} advertised size {expected_archive_size} exceeds maximum {MAX_ARCHIVE_BYTES} bytes.",
            update.archive().name
        ));
    }

    let mut response = download_response(&client, archive_url, &update.archive().name).await?;
    let mut file = tokio::fs::File::create_new(&staged.archive)
        .await
        .map_err(|error| format!("Cannot stage release archive: {error}"))?;
    let digest = stream_archive_to_file(
        &mut response,
        &mut file,
        &update.archive().name,
        expected_archive_size,
        MAX_ARCHIVE_BYTES,
    )
    .await?;
    file.flush()
        .await
        .map_err(|error| format!("Cannot flush archive: {error}"))?;
    drop(file);

    progress("verifying", "Verifying the release archive SHA-256.");
    let expected = checksum_for(&checksum_bytes, &update.archive().name)?;
    let mut actual = String::with_capacity(64);
    for byte in digest {
        write!(actual, "{byte:02x}").expect("writing to a String cannot fail");
    }
    if !actual.eq_ignore_ascii_case(expected) {
        return Err(format!("SHA-256 mismatch for {}.", update.archive().name));
    }
    Ok(staged)
}

async fn read_bounded_bytes(
    response: &mut reqwest::Response,
    max_bytes: usize,
) -> Result<Vec<u8>, String> {
    if let Some(content_length) = response.content_length()
        && content_length > max_bytes as u64
    {
        return Err(format!(
            "Response Content-Length {content_length} exceeds {max_bytes} bytes."
        ));
    }
    let mut buf = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|error| error.to_string())? {
        if buf.len() + chunk.len() > max_bytes {
            return Err(format!("Response body exceeds {max_bytes} bytes."));
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

async fn stream_archive_to_file(
    response: &mut reqwest::Response,
    file: &mut tokio::fs::File,
    name: &str,
    expected_size: u64,
    max_bytes: u64,
) -> Result<[u8; 32], String> {
    if expected_size > max_bytes {
        return Err(format!(
            "Release archive {name} expected size {expected_size} exceeds {max_bytes} bytes."
        ));
    }
    if let Some(content_length) = response.content_length() {
        if content_length > max_bytes {
            return Err(format!(
                "Release archive {name} Content-Length {content_length} exceeds {max_bytes} bytes."
            ));
        }
        if expected_size > 0 && content_length != expected_size {
            return Err(format!(
                "Release archive {name} Content-Length {content_length} does not match expected size {expected_size}."
            ));
        }
    }

    let mut hasher = Sha256::new();
    let mut written: u64 = 0;
    while let Some(chunk) = response.chunk().await.map_err(|error| error.to_string())? {
        let next_written = written
            .checked_add(chunk.len() as u64)
            .ok_or_else(|| format!("Release archive {name} size overflow."))?;
        if next_written > max_bytes {
            return Err(format!(
                "Release archive {name} download exceeds maximum {max_bytes} bytes."
            ));
        }
        if expected_size > 0 && next_written > expected_size {
            return Err(format!(
                "Release archive {name} download exceeds expected size {expected_size} bytes."
            ));
        }
        hasher.update(&chunk);
        file.write_all(&chunk)
            .await
            .map_err(|error| format!("Cannot write archive: {error}"))?;
        written = next_written;
    }

    if expected_size > 0 && written != expected_size {
        return Err(format!(
            "Release archive {name} truncated: got {written} bytes, expected {expected_size}."
        ));
    }

    Ok(hasher.finalize().into())
}

async fn download_response(
    client: &reqwest::Client,
    url: reqwest::Url,
    name: &str,
) -> Result<reqwest::Response, String> {
    client
        .get(url)
        .timeout(Duration::from_secs(300))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|error| format!("Cannot download {name}: {error}"))
}

fn checksum_for<'a>(checksums: &'a [u8], archive_name: &str) -> Result<&'a str, String> {
    let checksums = std::str::from_utf8(checksums).map_err(|_| "SHA256SUMS.txt is not UTF-8.")?;
    let mut entries = checksums
        .trim_start_matches('\u{feff}')
        .lines()
        .filter_map(|line| {
            let (digest, filename) = line.trim().split_once(char::is_whitespace)?;
            let filename = filename
                .trim_start()
                .strip_prefix('*')
                .unwrap_or(filename.trim_start());
            let basename = filename.rsplit(['/', '\\']).next()?;
            basename
                .eq_ignore_ascii_case(archive_name)
                .then_some(digest)
        });
    let digest = entries
        .next()
        .ok_or_else(|| format!("SHA256SUMS.txt has no entry for {archive_name}."))?;
    if entries.next().is_some()
        || digest.len() != 64
        || !digest.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(format!(
            "Invalid or ambiguous SHA-256 entry for {archive_name}."
        ));
    }
    Ok(digest)
}

pub(crate) struct RelaunchOptions {
    pub portable: bool,
    pub no_relaunch: bool,
    pub web: bool,
}

#[cfg(windows)]
fn windows_system_directory() -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt as _;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetSystemDirectoryW(buffer: *mut u16, size: u32) -> u32;
    }

    let mut buffer = vec![0u16; 260];
    loop {
        // Win32 writes at most buffer.len() UTF-16 units, including the NUL.
        let length =
            unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
        if length == 0 {
            return None;
        }
        if length < buffer.len() {
            let directory = PathBuf::from(std::ffi::OsString::from_wide(&buffer[..length]));
            return directory.is_absolute().then_some(directory);
        }
        buffer.resize(length + 1, 0);
    }
}

#[cfg(windows)]
fn system_powershell() -> PathBuf {
    windows_system_directory()
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows\System32"))
        .join(r"WindowsPowerShell\v1.0\powershell.exe")
}

pub(crate) fn spawn_detached_updater(
    mut staged: StagedUpdate,
    target: &InstallTarget,
    update: &ReleaseUpdate,
    options: RelaunchOptions,
) -> Result<(), String> {
    target.ensure_allowed()?;
    let script = write_helper(&staged.dir)?;
    #[cfg(windows)]
    let mut command = {
        use std::os::windows::process::CommandExt as _;
        let mut command = Command::new(system_powershell());
        command
            .creation_flags(0x0800_0008)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-WindowStyle",
                "Hidden",
                "-File",
            ])
            .arg(&script);
        command
    };
    #[cfg(unix)]
    let mut command = {
        let mut command = Command::new("nohup");
        command.arg("sh").arg(&script);
        command
    };

    let exe_name = target.exe.file_name().ok_or("Missing executable name.")?;
    let flag = |value| if value { "1" } else { "0" };
    command
        .env("RYTM_UPD_PID", std::process::id().to_string())
        .env("RYTM_UPD_ARCHIVE", &staged.archive)
        .env("RYTM_UPD_STAGE", &staged.dir)
        .env("RYTM_UPD_ROOT", &target.root)
        .env("RYTM_UPD_EXE_NAME", exe_name)
        .env("RYTM_UPD_EDITION", current_edition())
        .env("RYTM_UPD_PORTABLE", flag(options.portable))
        .env(
            "RYTM_UPD_UNINSTALL_SCRIPT",
            flag(target.root.join("uninstall.ps1").is_file()),
        )
        .env(
            "RYTM_UPD_WINDOWS_INSTALL",
            flag(target.layout == InstallLayout::InstalledWindows),
        )
        .env(
            "RYTM_UPD_MAC_BUNDLE",
            flag(target.layout == InstallLayout::MacAppBundle),
        )
        .env("RYTM_UPD_RELAUNCH_EXE", &target.exe)
        .env("RYTM_UPD_NO_RELAUNCH", flag(options.no_relaunch))
        .env("RYTM_UPD_WEB", flag(options.web))
        .env("RYTM_UPD_VERSION", update.version.to_string())
        .current_dir(target.root.parent().unwrap_or(&target.root))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("Cannot start the update helper: {error}"))?;
    staged.handed_off = true;
    Ok(())
}

fn write_helper(dir: &Path) -> Result<PathBuf, String> {
    let (filename, contents) = if cfg!(windows) {
        ("apply-update.ps1", WINDOWS_HELPER)
    } else {
        ("apply-update.sh", UNIX_HELPER)
    };
    let path = dir.join(filename);
    std::fs::write(&path, contents)
        .map_err(|error| format!("Cannot stage update helper: {error}"))?;
    Ok(path)
}

const WINDOWS_HELPER: &str = r#"
$ErrorActionPreference = 'Stop'
$stage = $env:RYTM_UPD_STAGE
$target = $env:RYTM_UPD_RELAUNCH_EXE
$old = "$target.old.$PID.$([Guid]::NewGuid().ToString('N'))"
$new = $target + '.new-' + [IO.Path]::GetFileName($stage)
$lock = $null

function Move-WithRetry([string]$from, [string]$to) {
    for ($attempt = 1; $attempt -le 20; $attempt++) {
        try {
            [IO.File]::Move($from, $to)
            return
        } catch {
            if ($attempt -eq 20) { throw }
            Start-Sleep -Milliseconds 250
        }
    }
}

try {
    $parent = Get-Process -Id ([int]$env:RYTM_UPD_PID) -ErrorAction SilentlyContinue
    if ($parent -and -not $parent.WaitForExit(30000)) { throw 'UltraFastYT did not exit.' }

    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $payload = Join-Path $stage 'payload'
    [IO.Compression.ZipFile]::ExtractToDirectory($env:RYTM_UPD_ARCHIVE, $payload)
    $source = Join-Path $payload 'bin\UltraFastYT.exe'
    [IO.File]::Copy($source, $new, $false)
    $lock = [IO.FileStream]::new($target + '.update-lock', [IO.FileMode]::OpenOrCreate, [IO.FileAccess]::ReadWrite, [IO.FileShare]::None, 4096, [IO.FileOptions]::DeleteOnClose)
    if ([IO.File]::Exists($target)) {
        $backupPattern = [IO.Path]::GetFileName($target) + '.old*'
        Get-ChildItem -LiteralPath ([IO.Path]::GetDirectoryName($target)) -Filter $backupPattern -File -Force -ErrorAction SilentlyContinue |
            ForEach-Object { Remove-Item -LiteralPath $_.FullName -Force -ErrorAction SilentlyContinue }
    }
    Move-WithRetry $target $old
    try {
        Move-WithRetry $new $target
    } catch {
        Move-WithRetry $old $target
        throw
    }

    if ($env:RYTM_UPD_WINDOWS_INSTALL -eq '1') {
        try {
            $key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\RustYouTubeMusic'
            $registered = (Get-ItemProperty -LiteralPath $key -ErrorAction SilentlyContinue).InstallLocation
            if ($registered -and ([IO.Path]::GetFullPath($registered).TrimEnd('\') -ieq [IO.Path]::GetFullPath($env:RYTM_UPD_ROOT).TrimEnd('\'))) {
                Set-ItemProperty -LiteralPath $key -Name DisplayVersion -Value $env:RYTM_UPD_VERSION
            }
        } catch { Write-Warning $_ }
    }
    Remove-Item -LiteralPath $old -Force -ErrorAction SilentlyContinue

    if ($env:RYTM_UPD_NO_RELAUNCH -ne '1') {
        $launch = @{ FilePath = $target; WorkingDirectory = [IO.Path]::GetDirectoryName($target) }
        $launchArgs = @()
        if ($env:RYTM_UPD_PORTABLE -eq '1') { $launchArgs += '--portable' }
        if ($env:RYTM_UPD_WEB -eq '1') { $launchArgs += '--web' }
        if ($launchArgs.Count) { $launch.ArgumentList = $launchArgs }
        Start-Process @launch
    }
} finally {
    if ($lock) { $lock.Dispose() }
    Remove-Item -LiteralPath $new -Force -ErrorAction SilentlyContinue
    Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue
}
"#;

const UNIX_HELPER: &str = r#"
set -eu
stage=$RYTM_UPD_STAGE
scratch=
lock=
old=
cleanup() {
    if [ -n "$old" ] && [ ! -e "$target" ] && [ -e "$old" ]; then
        mv "$old" "$target" || :
    fi
    if [ -n "$scratch" ]; then rm -rf -- "$scratch"; fi
    if [ -n "$lock" ]; then rmdir "$lock" || :; fi
    rm -rf -- "$stage"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM

remaining=30
while kill -0 "$RYTM_UPD_PID" 2>/dev/null; do
    [ "$remaining" -gt 0 ] || exit 1
    sleep 1
    remaining=$((remaining - 1))
done

payload="$stage/payload"
mkdir "$payload"
tar -xzf "$RYTM_UPD_ARCHIVE" -C "$payload"
exe=$RYTM_UPD_RELAUNCH_EXE
target=$exe
bundle="$payload/UltraFastYT.app"
if [ -d "$bundle" ]; then
    source="$bundle/Contents/MacOS/UltraFastYT"
    chmod +x "$source"
    if [ "$RYTM_UPD_MAC_BUNDLE" = 1 ]; then
        if [ "$RYTM_UPD_PORTABLE" != 1 ] && [ ! -e "$(dirname "$exe")/rytm-portable" ] \
            && [ ! -L "$(dirname "$exe")/rytm-portable" ]; then
            source=$bundle
            target=$RYTM_UPD_ROOT
            plutil -replace CFBundleShortVersionString -string "$RYTM_UPD_VERSION" "$bundle/Contents/Info.plist"
        fi
    fi
    if command -v xattr >/dev/null 2>&1; then
        xattr -dr com.apple.quarantine "$source" 2>/dev/null || :
    fi
else
    source="$payload/bin/UltraFastYT"
    chmod +x "$source"
fi

lock_path="$exe.update-lock"
if [ "$RYTM_UPD_MAC_BUNDLE" = 1 ]; then lock_path="$RYTM_UPD_ROOT.update-lock"; fi
mkdir "$lock_path"
lock=$lock_path

backup="$target.old"
[ ! -e "$backup" ] && [ ! -L "$backup" ] || exit 1
old=$backup
scratch=$(mktemp -d "$(dirname "$target")/.ultrafastyt-update.XXXXXXXX")
cp -pPR "$source" "$scratch/new"
mv "$target" "$old"
mv "$scratch/new" "$target"
if [ "$RYTM_UPD_MAC_BUNDLE" = 1 ] && [ "$target" = "$exe" ]; then
    plutil -replace CFBundleShortVersionString -string "$RYTM_UPD_VERSION" "$RYTM_UPD_ROOT/Contents/Info.plist" || :
fi
rm -rf -- "$old"

if [ "$RYTM_UPD_NO_RELAUNCH" != 1 ]; then
    set --
    if [ "$RYTM_UPD_PORTABLE" = 1 ]; then set -- "$@" --portable; fi
    if [ "$RYTM_UPD_WEB" = 1 ]; then set -- "$@" --web; fi
    cd "$(dirname "$exe")"
    nohup "$exe" "$@" </dev/null >/dev/null 2>&1 &
fi
"#;

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU8, Ordering};

    use axum::http::HeaderMap;
    use axum::{Json, Router, routing::get};
    use serde_json::{Value, json};

    use super::*;

    struct Sandbox(PathBuf);

    impl Sandbox {
        fn new() -> Self {
            let path =
                env::temp_dir().join(format!("ultrafastyt-updater-test-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Sandbox {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn release_json(tag: &str, draft: bool, prerelease: bool, name: &str, base: &str) -> Value {
        json!({
            "tag_name": tag,
            "name": "Release",
            "draft": draft,
            "prerelease": prerelease,
            "html_url": "https://github.com/yebisu0529-ship-it/UltraFastYT/releases",
            "body": "Release notes",
            "published_at": "2026-12-06T00:00:00Z",
            "assets": [
                {"name": name, "browser_download_url": format!("{base}/archive"), "size": 19},
                {"name": CHECKSUM_NAME, "browser_download_url": format!("{base}/sums"), "size": 160}
            ]
        })
    }

    #[test]
    fn production_update_url_policy_requires_official_github_https() {
        for host in [
            "github.com",
            "api.github.com",
            "objects.githubusercontent.com",
            "release-assets.githubusercontent.com",
            "codeload.github.com",
        ] {
            assert!(is_official_update_url(
                &reqwest::Url::parse(&format!("https://{host}/release")).unwrap()
            ));
        }
        for raw in [
            "http://github.com/release",
            "file:///release.zip",
            "http://127.0.0.1/release",
            "https://127.0.0.1/release",
            "https://[::1]/release",
            "https://localhost/release",
            "https://github.com.evil.example/release",
            "https://raw.githubusercontent.com/release",
            "https://user:secret@github.com/release",
            "https://github.com:8080/release",
        ] {
            assert!(
                !is_official_update_url(&reqwest::Url::parse(raw).unwrap()),
                "{raw}"
            );
        }
        for raw in [
            "https:github.com/release",
            "https:///github.com/release",
            "https://@github.com/release",
        ] {
            assert!(parse_update_url(raw).is_err(), "{raw}");
        }
        assert!(parse_update_url("http://127.0.0.1:1234/release").is_ok());
    }

    #[tokio::test]
    async fn updater_blocks_redirects_to_untrusted_hosts_and_https_downgrades() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let router = Router::new()
            .route(
                "/valid",
                get(|| async { axum::response::Redirect::temporary("/asset") }),
            )
            .route("/asset", get(|| async { "fixture" }))
            .route(
                "/untrusted",
                get(|| async { axum::response::Redirect::temporary("https://evil.example/asset") }),
            )
            .route(
                "/downgrade",
                get(|| async { axum::response::Redirect::temporary("http://github.com/asset") }),
            );
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let client = http_client().unwrap();
        let response = client.get(format!("{base}/valid")).send().await.unwrap();
        assert_eq!(response.text().await.unwrap(), "fixture");
        for path in ["untrusted", "downgrade"] {
            let error = client
                .get(format!("{base}/{path}"))
                .send()
                .await
                .unwrap_err();
            assert!(error.is_redirect(), "{error}");
        }
        server.abort();
    }

    #[test]
    #[cfg(windows)]
    fn windows_updater_resolves_system_powershell_without_path_lookup() {
        const CHILD: &str = "RYTM_TEST_POISONED_SYSTEM_ROOT";
        let suffix = Path::new(r"WindowsPowerShell\v1.0\powershell.exe");
        let system_dir = windows_system_directory().expect("Win32 system directory");
        assert!(
            system_dir
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.eq_ignore_ascii_case("System32")),
            "{}",
            system_dir.display(),
        );
        let resolved = system_powershell();
        assert_eq!(resolved, system_dir.join(suffix));
        if let Some(expected) = env::var_os(CHILD) {
            assert_eq!(env::var_os("SystemRoot").unwrap(), r"X:\poisoned");
            assert_eq!(resolved, PathBuf::from(expected));
            return;
        }

        let child = Command::new(env::current_exe().unwrap())
            .args([
                "--exact",
                "updater::tests::windows_updater_resolves_system_powershell_without_path_lookup",
            ])
            .env("SystemRoot", r"X:\poisoned")
            .env(CHILD, resolved)
            .output()
            .unwrap();
        assert!(
            child.status.success(),
            "{}",
            String::from_utf8_lossy(&child.stdout)
        );
        assert!(String::from_utf8_lossy(&child.stdout).contains("1 passed"));
    }

    #[test]
    fn windows_helper_cleans_stale_backups_and_retries_each_rename() {
        assert!(WINDOWS_HELPER.contains("$target.old.$PID.$([Guid]::NewGuid().ToString('N'))"));
        assert!(
            WINDOWS_HELPER.contains("$backupPattern = [IO.Path]::GetFileName($target) + '.old*'")
        );
        assert!(WINDOWS_HELPER.contains("-Filter $backupPattern -File"));
        assert!(
            WINDOWS_HELPER.contains(
                "Remove-Item -LiteralPath $_.FullName -Force -ErrorAction SilentlyContinue"
            )
        );
        assert!(WINDOWS_HELPER.contains("$attempt -le 20"));
        assert!(WINDOWS_HELPER.contains("if ($attempt -eq 20) { throw }"));
        assert!(WINDOWS_HELPER.contains("Start-Sleep -Milliseconds 250"));
        assert_eq!(WINDOWS_HELPER.matches("[IO.File]::Move(").count(), 1);
        let first = WINDOWS_HELPER.find("Move-WithRetry $target $old").unwrap();
        let second = WINDOWS_HELPER.find("Move-WithRetry $new $target").unwrap();
        let rollback = WINDOWS_HELPER
            .find("} catch {\n        Move-WithRetry $old $target")
            .unwrap();
        assert!(first < second && second < rollback);
    }

    #[test]
    fn semver_orders_prereleases_and_ignores_build_metadata_for_upgrade() {
        let alpha1 = parse_version("v0.1.0-alpha.1").unwrap();
        let alpha2 = parse_version("V0.1.0-alpha.2").unwrap();
        let stable = parse_version("0.1.0").unwrap();
        assert!(alpha1.cmp_precedence(&alpha2).is_lt());
        assert!(alpha2.cmp_precedence(&stable).is_lt());
        assert!(
            stable
                .cmp_precedence(&parse_version("0.1.0+build.2").unwrap())
                .is_eq()
        );
    }

    #[test]
    fn selects_greatest_compatible_release_and_honors_stable_only_and_requested_version() {
        let platform = "windows-x86_64";
        let current = parse_version("0.1.0-alpha.1").unwrap();
        let releases = [
            ("v0.1.1-alpha.2", false, true, true),
            ("v0.1.0", false, false, true),
            ("v5.0.0", true, false, true),
            ("v4.0.0", false, false, false),
            ("invalid", false, false, true),
            ("v0.1.0-alpha.2", false, true, true),
            ("v0.1.1-alpha.3", false, false, true),
        ]
        .map(|(tag, draft, prerelease, checksums)| {
            let version = parse_version(tag).unwrap_or_else(|_| current.clone());
            let archive = archive_name(&version, "full", platform);
            let mut release = release_json(tag, draft, prerelease, &archive, "");
            if !checksums {
                release["assets"].as_array_mut().unwrap().pop();
            }
            release
        });
        let select = |requested: Option<&Version>, include| {
            let releases = serde_json::from_value(json!(releases)).unwrap();
            select_release(releases, &current, requested, "full", platform, include)
                .map(|update| update.version.to_string())
        };
        assert_eq!(select(None, true).as_deref(), Some("0.1.1-alpha.3"));
        assert_eq!(select(None, false).as_deref(), Some("0.1.0"));
        let requested = parse_version("v0.1.0-alpha.2").unwrap();
        assert_eq!(
            select(Some(&requested), true).as_deref(),
            Some("0.1.0-alpha.2")
        );
        assert_eq!(select(Some(&requested), false), None);
        assert_eq!(select(Some(&current), true), None);
    }

    #[test]
    fn archive_names_match_each_release_platform_and_edition() {
        let version = parse_version("0.1.0-alpha.2").unwrap();
        for (platform, extension) in [
            ("windows-x86_64", "zip"),
            ("aarch64-apple-darwin", "tar.gz"),
            ("x86_64-apple-darwin", "tar.gz"),
            ("x86_64-unknown-linux-gnu", "tar.gz"),
        ] {
            assert_eq!(
                archive_name(&version, "full", platform),
                format!("UltraFastYT-v0.1.0-alpha.2-{platform}.{extension}")
            );
            assert_eq!(
                archive_name(&version, "musiconly", platform),
                format!("UltraFastYT-v0.1.0-alpha.2-{platform}-musiconly.{extension}")
            );
        }
    }

    #[test]
    fn detects_cargo_layout_and_requires_allow_dev() {
        let sandbox = Sandbox::new();
        for suffix in [
            "target/release",
            "target/debug/deps",
            "target/x86_64-unknown-linux-gnu/release",
        ] {
            let exe = sandbox.0.join(suffix).join("UltraFastYT");
            let target = detect_install_layout(&exe, false).unwrap();
            assert_eq!(target.layout, InstallLayout::CargoTargetDev);
            assert_eq!(target.ensure_allowed().unwrap_err(), DEV_REASON);
            assert_ne!(
                detect_install_layout(&exe, true).unwrap().blocked,
                Some(DEV_REASON)
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn detects_windows_installed_and_standalone_layouts() {
        let sandbox = Sandbox::new();
        let bin = sandbox.0.join("bin");
        std::fs::create_dir(&bin).unwrap();
        let exe = bin.join("UltraFastYT.exe");
        std::fs::write(&exe, "fixture").unwrap();
        let target = detect_install_layout(&exe, false).unwrap();
        assert_eq!(target.layout, InstallLayout::InstalledWindows);
        assert_eq!(target.root, sandbox.0);
        let exe = sandbox.0.join("UltraFastYT.exe");
        assert_eq!(
            detect_install_layout(&exe, false).unwrap().layout,
            InstallLayout::StandaloneWindows
        );
        std::fs::write(sandbox.0.join("uninstall.ps1"), "fixture").unwrap();
        assert_eq!(
            detect_install_layout(&exe, false).unwrap().layout,
            InstallLayout::InstalledWindows
        );
    }

    #[cfg(unix)]
    #[test]
    fn detects_unix_binary_through_cli_symlink() {
        let sandbox = Sandbox::new();
        let bin = sandbox.0.join("share/ultrafastyt/bin");
        std::fs::create_dir_all(&bin).unwrap();
        let exe = bin.join("UltraFastYT");
        std::fs::write(&exe, "fixture").unwrap();
        let link = sandbox.0.join("rytm");
        std::os::unix::fs::symlink(&exe, &link).unwrap();
        let target = detect_install_layout(&link, false).unwrap();
        assert_eq!(target.layout, InstallLayout::UnixBinary);
        assert_eq!(target.exe, exe.canonicalize().unwrap());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn detects_mac_app_bundle() {
        let sandbox = Sandbox::new();
        let bundle = sandbox.0.join("Applications/UltraFastYT.app");
        let exe = bundle.join("Contents/MacOS/UltraFastYT");
        let target = detect_install_layout(&exe, false).unwrap();
        assert_eq!(target.layout, InstallLayout::MacAppBundle);
        assert_eq!(target.root, bundle);
    }

    #[tokio::test]
    async fn checks_release_downloads_and_verifies_sha256_and_cleans_up_rejected_staging() {
        const ARCHIVE: &[u8] = b"fixture archive zip";
        let sandbox = Sandbox::new();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let archive_name = "UltraFastYT-v0.1.0-alpha.2-windows-x86_64.zip";
        let release = release_json("v0.1.0-alpha.2", false, true, archive_name, &base);
        let checksum_mode = Arc::new(AtomicU8::new(0));
        let mode = checksum_mode.clone();
        let router = Router::new()
            .route(
                RELEASE_PATH.split_once('?').unwrap().0,
                get(move |headers: HeaderMap, query: axum::extract::RawQuery| async move {
                    assert_eq!(headers["user-agent"], "UltraFastYT-Updater");
                    assert_eq!(query.0.as_deref(), Some("per_page=15"));
                    Json(vec![release])
                }),
            )
            .route("/archive", get(|| async { ARCHIVE }))
            .route("/sums", get(move || async move {
                let name = archive_name.to_ascii_uppercase();
                match mode.load(Ordering::Relaxed) {
                    0 => format!("0E66A947982E3EAE3E0B3B4A3FBD19F9853F01013DF81DA5ACFF007A77CCB21B *./dist/{name}\r\n"),
                    1 => format!("{}  {name}\n", "0".repeat(64)),
                    _ => "0e66a947982e3eae3e0b3b4a3fbd19f9853f01013df81da5acff007a77ccb21b  wrong.zip\n".to_string(),
                }
            }));
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });

        let mut status = UpdateStatus {
            current_version: "0.1.0-alpha.1".into(),
            edition: "full".into(),
            platform: "windows-x86_64".into(),
            ..UpdateStatus::default()
        };
        let update = check_for_updates(&base, &mut status, true, None)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(status.state, "available");
        assert_eq!(status.latest_version.as_deref(), Some("0.1.0-alpha.2"));
        assert_eq!(status.asset_name.as_deref(), Some(archive_name));
        assert_eq!(status.release_notes.as_deref(), Some("Release notes"));
        assert!(status.checked_at.is_some());

        let phases = RefCell::new(Vec::new());
        let staged = stage_in(&update, &sandbox.0, |phase, _| {
            phases.borrow_mut().push(phase.to_owned())
        })
        .await
        .unwrap();
        assert_eq!(phases.into_inner(), ["downloading", "verifying"]);
        assert_eq!(std::fs::read(&staged.archive).unwrap(), ARCHIVE);
        assert!(staged.dir.join(CHECKSUM_NAME).is_file());
        let script = write_helper(&staged.dir).unwrap();
        let helper = std::fs::read_to_string(script).unwrap();
        assert!(helper.contains("RYTM_UPD_ARCHIVE"));
        assert!(helper.contains("RYTM_UPD_RELAUNCH_EXE"));
        assert!(helper.contains("RYTM_UPD_PORTABLE"));
        assert!(!helper.contains(archive_name));
        drop(staged);
        assert_eq!(sandbox.0.read_dir().unwrap().count(), 0);

        for (mode, reason) in [(1, "SHA-256 mismatch"), (2, "has no entry")] {
            checksum_mode.store(mode, Ordering::Relaxed);
            let error = stage_in(&update, &sandbox.0, |_, _| {})
                .await
                .err()
                .expect("reject checksum");
            assert!(error.contains(reason), "{error}");
            assert_eq!(sandbox.0.read_dir().unwrap().count(), 0);
        }
        server.abort();
    }

    #[tokio::test]
    async fn up_to_date_check_retains_latest_compatible_release_metadata() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let archive_name = "UltraFastYT-v0.1.0-alpha.1-windows-x86_64.zip";
        let release = release_json("v0.1.0-alpha.1", false, true, archive_name, &base);
        let router = Router::new().route(
            RELEASE_PATH.split_once('?').unwrap().0,
            get(move || {
                let release = release.clone();
                async move { Json(vec![release]) }
            }),
        );
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });

        let mut status = UpdateStatus {
            current_version: "0.1.0-alpha.1".into(),
            edition: "full".into(),
            platform: "windows-x86_64".into(),
            ..UpdateStatus::default()
        };
        let update = check_for_updates(&base, &mut status, true, None)
            .await
            .unwrap();
        assert!(update.is_none());
        assert_eq!(status.state, "up_to_date");
        assert!(!status.available);
        assert_eq!(status.latest_version.as_deref(), Some("0.1.0-alpha.1"));
        assert_eq!(status.asset_name.as_deref(), Some(archive_name));
        assert!(status.release_url.is_some());
        assert!(status.prerelease);
        server.abort();
    }

    #[tokio::test]
    async fn stream_archive_to_file_enforces_hard_cap_and_expected_size() {
        use tokio::{
            io::{AsyncReadExt as _, AsyncWriteExt as _},
            net::TcpListener,
        };

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            // 1. Valid 10-byte payload
            let (mut s1, _) = listener.accept().await.unwrap();
            let mut buf = [0; 1024];
            let _ = s1.read(&mut buf).await;
            s1.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\nConnection: close\r\n\r\n0123456789",
            )
            .await
            .unwrap();

            // 2. Content-Length mismatch
            let (mut s2, _) = listener.accept().await.unwrap();
            let _ = s2.read(&mut buf).await;
            s2.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Length: 12\r\nConnection: close\r\n\r\n0123456789ab",
            )
            .await
            .unwrap();

            // 3. Chunked stream exceeding max_bytes
            let (mut s3, _) = listener.accept().await.unwrap();
            let _ = s3.read(&mut buf).await;
            s3.write_all(
                b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\nA\r\n0123456789\r\nA\r\n0123456789\r\n0\r\n\r\n",
            )
            .await
            .unwrap();
        });

        let temp_dir = env::temp_dir().join(format!("rytm-upd-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&temp_dir).unwrap();
        let client = reqwest::Client::new();

        let mut resp1 = client.get(format!("http://{addr}/1")).send().await.unwrap();
        let mut f1 = tokio::fs::File::create_new(temp_dir.join("ok.zip"))
            .await
            .unwrap();
        assert!(
            stream_archive_to_file(&mut resp1, &mut f1, "ok.zip", 10, 64)
                .await
                .is_ok()
        );

        let mut resp2 = client.get(format!("http://{addr}/2")).send().await.unwrap();
        let mut f2 = tokio::fs::File::create_new(temp_dir.join("mismatch.zip"))
            .await
            .unwrap();
        assert!(
            stream_archive_to_file(&mut resp2, &mut f2, "mismatch.zip", 10, 64)
                .await
                .is_err()
        );

        let mut resp3 = client.get(format!("http://{addr}/3")).send().await.unwrap();
        let mut f3 = tokio::fs::File::create_new(temp_dir.join("over.zip"))
            .await
            .unwrap();
        assert!(
            stream_archive_to_file(&mut resp3, &mut f3, "over.zip", 0, 15)
                .await
                .is_err()
        );

        drop(f1);
        drop(f2);
        drop(f3);
        let _ = std::fs::remove_dir_all(&temp_dir);
        server.await.unwrap();
    }
}
