//! The log file: `logs/ultrafastyt.log` in the data folder, at most five files of 2 MB.
//!
//! Everything passes [`scrub`] on its way to the file. Listeners send these files to get help,
//! so nothing in them may open an account or tell where someone lives.

use std::borrow::Cow;
use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, OnceLock};
use std::time::Duration;

use parking_lot::Mutex;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::layer::SubscriberExt as _;
use tracing_subscriber::util::SubscriberInitExt as _;
use tracing_subscriber::{EnvFilter, Layer as _};

pub const LOG_DIR_NAME: &str = "logs";
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_FILES: usize = 5;
const LOG_BUFFER_BYTES: usize = 8 * 1024;
const REDACTED: &str = "[redacted]";

static LOG_FILE: OnceLock<LogFile> = OnceLock::new();
/// Secrets of this session. They are removed wherever they turn up, whatever is around them.
static SESSION_SECRETS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// The name of the listener's own profile folder.
static PROFILE_NAME: LazyLock<Option<String>> = LazyLock::new(|| {
    let name = std::env::home_dir()?.file_name()?.to_str()?.to_owned();
    (!name.is_empty()).then_some(name)
});

/// Libraries that report every step they take at INFO.
const DEFAULT_FILTER: &str = "info,wry=warn,tao=warn,hyper=warn,symphonia=warn";

/// Sends events to the terminal, and to the log file once [`open`] was called.
pub fn init() {
    let filter =
        || EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(DEFAULT_FILTER));
    let terminal = tracing_subscriber::fmt::layer()
        .with_writer(io::stderr)
        .with_target(false)
        .with_filter(filter());
    let file = tracing_subscriber::fmt::layer()
        .with_writer(ToLogFile)
        .with_ansi(false)
        .with_target(false)
        .with_filter(filter());
    let _ = tracing_subscriber::registry()
        .with(terminal)
        .with(file)
        .try_init();
}

/// Starts the log file of this app instance and keeps panics in it. Two instances must not
/// share a file, so the Web server beside the desktop app has its own.
pub fn open(data_dir: &Path, web: bool) {
    let name = if web {
        "ultrafastyt-web"
    } else {
        "ultrafastyt"
    };
    let dir = data_dir.join(LOG_DIR_NAME);
    match LogFile::open(dir, name, MAX_FILE_BYTES) {
        Ok(file) => {
            if LOG_FILE.set(file).is_ok() {
                record_panics();
            }
        }
        Err(error) => tracing::warn!(%error, "could not open the log file"),
    }
}

/// Keeps a secret of this session out of the log.
pub fn hide(secret: &str) {
    if !secret.is_empty() {
        SESSION_SECRETS.lock().push(secret.to_owned());
    }
}

fn record_panics() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        if let Some(file) = LOG_FILE.get() {
            let thread = std::thread::current();
            let thread = thread.name().unwrap_or("unnamed");
            let now = chrono::Utc::now().to_rfc3339();
            file.append(&format!("{now} PANIC thread={thread} {panic}\n"));
        }
        previous(panic);
    }));
}

/// Tells someone who started the app from an icon why no window appeared.
pub fn show_start_error(error: &str) {
    let log = LOG_FILE
        .get()
        .map(|file| file.path(0).display().to_string())
        .unwrap_or_default();
    let (title, message) = match rytm_core::i18n::Locale::detect() {
        rytm_core::i18n::Locale::Ja => (
            "UltraFastYT を起動できませんでした",
            format!("UltraFastYT を起動できませんでした。\n\n{error}\n\n{log}"),
        ),
        rytm_core::i18n::Locale::En => (
            "UltraFastYT could not start",
            format!("UltraFastYT could not start.\n\n{error}\n\n{log}"),
        ),
    };
    message_box(title, message.trim_end());
}

#[cfg(windows)]
fn message_box(title: &str, message: &str) {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn MessageBoxW(
            owner: *mut std::ffi::c_void,
            text: *const u16,
            caption: *const u16,
            kind: u32,
        ) -> i32;
    }
    const MB_ICONERROR: u32 = 0x10;
    const MB_SETFOREGROUND: u32 = 0x1_0000;
    let wide = |text: &str| text.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let (title, message) = (wide(title), wide(message));
    // SAFETY: both strings are null-terminated UTF-16 and outlive the call.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            message.as_ptr(),
            title.as_ptr(),
            MB_ICONERROR | MB_SETFOREGROUND,
        );
    }
}

#[cfg(not(windows))]
fn message_box(_title: &str, _message: &str) {}

struct LogFile {
    dir: PathBuf,
    name: &'static str,
    max_bytes: u64,
    /// The open file and its size. `None` after a failed write, until the next one.
    current: Mutex<Option<(BufWriter<File>, u64)>>,
}

impl LogFile {
    fn open(dir: PathBuf, name: &'static str, max_bytes: u64) -> io::Result<Self> {
        std::fs::create_dir_all(&dir)?;
        let log = Self {
            dir,
            name,
            max_bytes,
            current: Mutex::new(None),
        };
        *log.current.lock() = Some(log.open_current()?);
        Ok(log)
    }

    /// `0` is the file being written, higher numbers are older.
    fn path(&self, age: usize) -> PathBuf {
        self.dir.join(match age {
            0 => format!("{}.log", self.name),
            _ => format!("{}.{age}.log", self.name),
        })
    }

    fn open_current(&self) -> io::Result<(BufWriter<File>, u64)> {
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.path(0))?;
        let size = file.metadata()?.len();
        Ok((BufWriter::with_capacity(LOG_BUFFER_BYTES, file), size))
    }

    fn append(&self, raw: &str) {
        let text = scrub(raw);
        let flush_line = raw.as_bytes().contains(&b'\n') || text.as_bytes().contains(&b'\n');
        // A panic while this thread was writing would otherwise wait for itself.
        let Some(mut current) = self.current.try_lock_for(Duration::from_millis(200)) else {
            return;
        };
        let full = |size: u64| size > 0 && size + text.len() as u64 > self.max_bytes;
        if current.as_ref().is_some_and(|(_, size)| full(*size)) {
            if let Some((mut writer, _)) = current.take() {
                let _ = writer.flush();
            }
            self.rotate();
        }
        if current.is_none() {
            *current = self.open_current().ok();
        }
        if let Some((writer, size)) = &mut *current {
            let written = writer
                .write_all(text.as_bytes())
                .and_then(|()| if flush_line { writer.flush() } else { Ok(()) });
            match written {
                Ok(()) => *size += text.len() as u64,
                Err(_) => *current = None,
            }
        }
    }

    fn flush(&self) {
        let Some(mut current) = self.current.try_lock_for(Duration::from_millis(200)) else {
            return;
        };
        if let Some((writer, _)) = &mut *current
            && writer.flush().is_err()
        {
            *current = None;
        }
    }

    fn rotate(&self) {
        let _ = std::fs::remove_file(self.path(MAX_FILES - 1));
        for age in (0..MAX_FILES - 1).rev() {
            let _ = std::fs::rename(self.path(age), self.path(age + 1));
        }
    }
}

/// Hands each event to the log file as one piece of text.
struct ToLogFile;

impl Write for ToLogFile {
    fn write(&mut self, event: &[u8]) -> io::Result<usize> {
        if let Some(file) = LOG_FILE.get() {
            file.append(&String::from_utf8_lossy(event));
        }
        Ok(event.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if let Some(file) = LOG_FILE.get() {
            file.flush();
        }
        Ok(())
    }
}

impl MakeWriter<'_> for ToLogFile {
    type Writer = Self;

    fn make_writer(&self) -> Self {
        Self
    }
}

/// What of an event may be written down. The secrets of this session and the listener's folder
/// name are hidden wherever they are. Other secrets stand in texts of every kind, and nobody can
/// tell where one ends: of a web address only its plain beginning is kept, and nothing is
/// written after a login or a credential.
fn scrub(event: &str) -> Cow<'_, str> {
    let mut text = Cow::Borrowed(event);
    for secret in SESSION_SECRETS.lock().iter() {
        if text.contains(secret.as_str()) {
            text = text.replace(secret.as_str(), REDACTED).into();
        }
    }
    if let Some(cleaned) = hide_profile_names(&text, PROFILE_NAME.as_deref()) {
        text = cleaned.into();
    }
    if let Some(cleaned) = shorten_addresses(&text) {
        text = cleaned.into();
    }
    if let Some(at) = find_credential(&text) {
        text = format!("{}{REDACTED}", &text[..at]).into();
    }
    if event.ends_with('\n') && !text.ends_with('\n') {
        text.to_mut().push('\n');
    }
    text
}

/// Leaves of every web address its [`plain_beginning`]. Stream addresses carry the listener's IP
/// after it, others a token. The text ends at an address with a login. `None` when there was
/// nothing to remove.
fn shorten_addresses(text: &str) -> Option<String> {
    if !text.contains("://") {
        return None;
    }
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let (before, address) = rest.split_at(at + "://".len());
        out.push_str(before);
        let end = address.find(char::is_whitespace).unwrap_or(address.len());
        let Some(plain) = plain_beginning(&address[..end]) else {
            out.push_str(REDACTED);
            return Some(out);
        };
        out.push_str(plain);
        rest = &address[end..];
    }
    out.push_str(rest);
    (out.len() < text.len()).then_some(out)
}

/// The host, the port and up to three steps of the path, as long as they are plain. `None` for
/// an address that may hold a login.
fn plain_beginning(address: &str) -> Option<&str> {
    let is_login = |(at, _): (usize, &str)| !address[..at].ends_with("youtube.com/");
    if address.match_indices('@').any(is_login) {
        return None;
    }
    let is_host = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-');
    let after_host = match address.strip_prefix('[') {
        Some(ipv6) => ipv6.split_once(']')?.1,
        None => address.trim_start_matches(is_host),
    };
    let after_port = after_host.strip_prefix(':').map_or(after_host, |port| {
        port.trim_start_matches(|c: char| c.is_ascii_digit())
    });
    if after_port.starts_with(|c: char| c.is_alphanumeric() || "%_~!$&*+=".contains(c)) {
        return None;
    }
    let mut steps = 0;
    let ends = |c: char| {
        steps += usize::from(c == '/');
        steps > 3 || !(c.is_ascii_alphanumeric() || "/._~@-".contains(c))
    };
    let path_len = after_port.find(ends).unwrap_or(after_port.len());
    Some(&address[..address.len() - after_port.len() + path_len])
}

/// Writes `C:\Users\~\Music` for `C:\Users\Taro Yamada\Music`: Windows names the folder after
/// the person. `own` is the name of the listener's folder. `None` when there was nothing to
/// hide.
fn contains_profile_root_ascii(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.windows(4).enumerate().any(|(i, window)| {
        window.eq_ignore_ascii_case(b"home")
            || bytes
                .get(i..i + 5)
                .is_some_and(|slice| slice.eq_ignore_ascii_case(b"users"))
    })
}

fn hide_profile_names(text: &str, own: Option<&str>) -> Option<String> {
    const FOLDERS: [&str; 4] = ["\\\\users\\\\", "\\users\\", "/users/", "/home/"];
    let mut out = String::new();
    let mut rest = text;
    loop {
        if !contains_profile_root_ascii(rest) {
            break;
        }
        let lower = rest.to_ascii_lowercase();
        let found = FOLDERS
            .iter()
            .filter_map(|folder| lower.find(folder).map(|at| (at, at + folder.len())))
            .min();
        let Some((_, name_at)) = found else { break };
        let (before, name) = rest.split_at(name_at);
        let is_own = own.is_some_and(|own| {
            let start = name.get(..own.len());
            start.is_some_and(|start| start.eq_ignore_ascii_case(own))
                && !name[own.len()..].starts_with(char::is_alphanumeric)
        });
        let end = name
            .find(['\\', '/', '"', '\'', '\n'])
            .unwrap_or(name.len());
        out.push_str(before);
        // Only a folder below it, or the end of the quotes around the path, shows where a name
        // with a space ends.
        let opened_before_the_path = |quote: char| {
            let quoted = out.rfind(quote).map(|at| &out[at..]);
            quoted.is_some_and(|path| !path.contains(char::is_whitespace))
        };
        let end = match name[end..].chars().next() {
            _ if is_own => own.map_or(end, str::len),
            Some('\\' | '/') => end,
            Some(quote @ ('"' | '\'')) if opened_before_the_path(quote) => end,
            _ => name[..end].find(char::is_whitespace).unwrap_or(end),
        };
        out.push('~');
        rest = &name[end..];
    }
    if out.is_empty() {
        return None;
    }
    out.push_str(rest);
    Some(out)
}

/// Where the first credential begins: its name before a `=` or `:`, or the word that announces
/// one, as in "Bearer abc".
fn find_credential(text: &str) -> Option<usize> {
    let is_name = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-');
    let mut end = 0;
    while let Some(skipped) = text[end..].find(is_name) {
        let start = end + skipped;
        end = text[start..]
            .find(|c| !is_name(c))
            .map_or(text.len(), |len| start + len);
        let name = text[start..end].to_ascii_lowercase();
        let after = text[end..].trim_start_matches(['\\', '"', '\'', ' ']);
        if matches!(name.as_str(), "bearer" | "sapisidhash")
            || after.starts_with(['=', ':']) && names_a_credential(&name)
        {
            return Some(start);
        }
    }
    None
}

fn names_a_credential(name: &str) -> bool {
    [
        "token",
        "sapisid",
        "cookie",
        "authorization",
        "secret",
        "password",
        "signature",
        "login_info",
        "visitor_info",
        "api_key",
        "apikey",
        "api-key",
        "visitor_data",
        "visitordata",
    ]
    .iter()
    .any(|part| name.contains(part))
        || matches!(name, "sid" | "hsid" | "ssid" | "apisid" | "lsid")
        || name.starts_with("__secure-")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir() -> PathBuf {
        std::env::temp_dir().join(format!("rytm-applog-{}", uuid::Uuid::new_v4()))
    }

    fn read_all(dir: &Path) -> Vec<(String, String)> {
        let mut files: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .map(|path| {
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                (name, std::fs::read_to_string(path).unwrap())
            })
            .collect();
        files.sort();
        files
    }

    #[test]
    fn no_token_cookie_or_stream_address_reaches_the_file() {
        let dir = temp_dir();
        let log = LogFile::open(dir.clone(), "ultrafastyt", MAX_FILE_BYTES).unwrap();
        hide("5e55107ec0de5e55107ec0de5e55107e");
        for line in [
            "WARN seek failed url=https://rr3---sn-abc.googlevideo.com/videoplayback?expire=1&ip=203.0.113.7&sig=AOq0QJ8w",
            "error sending request for url (https://rr3---sn-abc.googlevideo.com/videoplayback?ip=203.0.113.7)",
            "INFO open ws://127.0.0.1:4123/ws?token=5e55107ec0de5e55107ec0de5e55107e",
            "INFO instance 5e55107ec0de5e55107ec0de5e55107e is up",
            "DEBUG GET /api/player/state token=5e55107ec0de5e55107ec0de5e55107e status=200",
            "WARN request headers Cookie: SAPISID=AbCdEf/123; __Secure-3PSID=g.a000; SID=zzz999",
            "WARN authorization=\"SAPISIDHASH 1766350000_0a1b2c3d\" status=401",
            "WARN refused: Bearer ya29.a0AfH6SMB and retried",
            "WARN body {\"access_token\":\"ya29.c0Ad8\",\"expires_in\":3599,\"refresh_token\": \"1//0gLu\"}",
            "INFO visitor_data=CgtBQkNERUZHSElKSw%3D%3D client=VISIONOS",
            "7 | invidious_url = \"https://me:hunter2@tube.example/api?x=1\" # home",
            "7 | cache_max_mb = 'oops' # token='DEMO_FAKE', password = 'two words'",
            "WARN could not open C:\\Users\\Taro Yamada\\AppData\\Roaming\\library.db: denied",
            "WARN path=\"C:\\\\Users\\\\Taro\\\\Music\\\\a.flac\" failed",
            "WARN no config in /home/taro/.config/rytm",
            "INFO data folder c:\\users\\taro",
            "WARN config=\"C:\\\\Users\\\\Taro Yamada\" is a folder",
            "WARN login failed password=\"ab\\\"LEAKED_END\" user=x",
            "WARN open https://manifest.googlevideo.com/api/manifest/hls_playlist/expire/17/ip/203.0.113.7/sig/AOq0QJ8w failed",
            "WARN no answer from https://alice:pa'ss@tube.example/x",
            "WARN no answer (https://alice:abc&token=private@tube.example/x)",
            "WARN no answer from https://alice:two words@tube.example/x",
            "WARN access_token=https://tube.example/x?foo=1&sig=FAKE_SIGNATURE",
            "DEBUG answer set-cookie LOGIN_INFO=AFmmF2sw; PREF=x",
        ] {
            log.append(&format!("{line}\n"));
        }
        let files = read_all(&dir);
        assert_eq!(files.len(), 1);
        let text = &files[0].1;
        for secret in [
            "203.0.113.7",
            "AOq0QJ8w",
            "5e55107e",
            "token=",
            "AbCdEf",
            "g.a000",
            "zzz999",
            "SAPISID",
            "0a1b2c3d",
            "ya29",
            "1//0g",
            "CgtBQ",
            "hunter2",
            "DEMO_FAKE",
            "two words",
            "LEAKED_END",
            "FAKE_SIGNATURE",
            "AFmmF2sw",
            "alice",
            "private",
            "Yamada",
            "Taro",
            "taro",
        ] {
            assert!(!text.contains(secret), "{secret} leaked:\n{text}");
        }
        // What helps to find a fault stays.
        for useful in [
            "seek failed url=https://rr3---sn-abc.googlevideo.com/videoplayback\n",
            "for url (https://rr3---sn-abc.googlevideo.com/videoplayback\n",
            "ws://127.0.0.1:4123/ws\n",
            "GET /api/player/state [redacted]\n",
            "https://manifest.googlevideo.com/api/manifest/hls_playlist failed\n",
            "could not open C:\\Users\\~\\AppData\\Roaming\\library.db: denied",
            "path=\"C:\\\\Users\\\\~\\\\Music\\\\a.flac\" failed",
            "/home/~/.config/rytm",
            "data folder c:\\users\\~\n",
            "config=\"C:\\\\Users\\\\~\" is a folder",
        ] {
            assert!(text.contains(useful), "{useful} is missing:\n{text}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_address_says_where_it_leads_and_nothing_else() {
        for (line, kept) in [
            (
                "for url (https://tube.example/a?sig=b): timed out",
                "for url (https://tube.example/a timed out",
            ),
            (
                "open https://www.youtube.com/@someone/videos?view=0 now",
                "open https://www.youtube.com/@someone/videos now",
            ),
            (
                "from http://nas:3000: refused, from http://[::1]:80/a too",
                "from http://nas:3000 refused, from http://[::1]:80/a too",
            ),
            (
                "from https://me:hunter2@tube.example/api: refused\n",
                "from https://[redacted]\n",
            ),
        ] {
            assert_eq!(scrub(line), kept, "{line}");
        }
    }

    #[test]
    fn no_part_of_a_secret_is_written_whatever_it_looks_like() {
        const PLACES: [&str; 9] = [
            "no answer from https://me:SECRET@tube.example/api x",
            "no answer (https://SECRET@tube.example/api): refused",
            "seek failed url=https://tube.example/a?sig=SECRET x",
            "open https://tube.example/api/manifest/hls/sig/SECRET x",
            "password=SECRET x",
            r#"body {"access_token":"SECRET","expires_in":3599} x"#,
            r#"body="{\"refresh_token\":\"SECRET\"}" x"#,
            "Cookie: SID=SECRET; HSID=SECRET",
            "refused: Bearer SECRET x",
        ];
        const SIGNS: &[u8] = br#""'`()[]{}<>@/:?#%&=;,.\!|~$*+-_"#;
        // The same numbers in every run.
        let mut state = 2026_u32;
        let mut below = |limit: usize| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 16) as usize % limit
        };
        for _ in 0..3_000 {
            let secret: String = (0..12)
                .map(|_| match below(3) {
                    0 => SIGNS[below(SIGNS.len())],
                    1 => b'0' + below(10) as u8,
                    _ => b'a' + below(26) as u8,
                })
                .map(char::from)
                .collect();
            for place in PLACES {
                let kept = scrub(&place.replace("SECRET", &secret)).into_owned();
                for part in secret.as_bytes().windows(4) {
                    let part = std::str::from_utf8(part).unwrap();
                    assert!(!kept.contains(part), "{secret} in {place}: {kept}");
                }
            }
        }
    }

    #[test]
    fn nothing_is_written_after_a_credential() {
        for (line, kept) in [
            (
                r#"body="{\"access_token\":\"ya29\",\"expires_in\":3599}" x"#,
                r#"body="{\"[redacted]"#,
            ),
            (r#"password="ends with \\" next"#, "[redacted]"),
            ("body={'access_token': 'ya29'} x", "body={'[redacted]"),
            ("with Cookie: SID=a\nHost: b\n", "with [redacted]\n"),
            ("refused: Bearer ya29 and more\n", "refused: [redacted]\n"),
        ] {
            assert_eq!(scrub(line), kept, "{line}");
        }
    }

    #[test]
    fn the_name_of_the_listener_is_hidden_wherever_it_ends() {
        for (line, clean) in [
            (
                r"no folder C:\Users\Taro Yamada: denied",
                r"no folder C:\Users\~: denied",
            ),
            (
                r"data folder c:\users\TARO YAMADA",
                r"data folder c:\users\~",
            ),
            (
                r"C:\Users\Taro Yamadas\a and /home/hanako",
                r"C:\Users\~\a and /home/~",
            ),
            (
                r#"can't read "C:\Users\Ito Ken" now"#,
                r#"can't read "C:\Users\~" now"#,
            ),
            (
                r"couldn't open 'C:\Users\Ito Ken' now",
                r"couldn't open 'C:\Users\~' now",
            ),
        ] {
            let hidden = hide_profile_names(line, Some("Taro Yamada"));
            assert_eq!(hidden.as_deref(), Some(clean), "{line}");
        }
    }

    #[test]
    fn ordinary_lines_are_written_as_they_are() {
        for line in [
            "2026-12-22T05:00:00Z  WARN song did not resolve track_id=kBbnPzFcty8 failure=Offline",
            "曲を再生しました: 斜陽 / ヨルシカ (3:21)",
            "stream cache hit key=a:kBbnPzFcty8 ratio 3:2",
            "the token has expired, asking for another one",
        ] {
            assert!(matches!(scrub(line), Cow::Borrowed(_)), "{line}");
        }
    }

    #[test]
    fn the_log_never_takes_more_than_five_files() {
        let dir = temp_dir();
        let log = LogFile::open(dir.clone(), "ultrafastyt", 1_000).unwrap();
        for number in 0..400 {
            log.append(&format!("line {number:04} {}\n", "x".repeat(40)));
        }
        drop(log);
        let reopened = LogFile::open(dir.clone(), "ultrafastyt", 1_000).unwrap();
        reopened.append("line 0400\n");

        let files = read_all(&dir);
        let names: Vec<_> = files.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(
            names,
            [
                "ultrafastyt.1.log",
                "ultrafastyt.2.log",
                "ultrafastyt.3.log",
                "ultrafastyt.4.log",
                "ultrafastyt.log"
            ]
        );
        assert!(files.iter().all(|(_, text)| text.len() <= 1_000));
        // Oldest to newest, without a hole.
        let text: String = [3, 2, 1, 0, 4].map(|file| files[file].1.as_str()).concat();
        let numbers: Vec<u32> = text
            .lines()
            .map(|line| line[5..9].parse().unwrap())
            .collect();
        assert_eq!(numbers.last(), Some(&400));
        assert!(numbers.windows(2).all(|pair| pair[1] == pair[0] + 1));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn buffered_writes_coalesce_partial_chunks_and_flush_on_newline_or_explicit_flush() {
        let dir = temp_dir();
        let log = LogFile::open(dir.clone(), "ultrafastyt", MAX_FILE_BYTES).unwrap();

        log.append("INFO first ");
        log.append("part ");
        assert_eq!(
            std::fs::read_to_string(log.path(0)).unwrap(),
            "",
            "partial line stays buffered until newline or flush"
        );

        log.append("complete\n");
        assert_eq!(
            std::fs::read_to_string(log.path(0)).unwrap(),
            "INFO first part complete\n"
        );

        log.append("INFO trailing without newline");
        assert_eq!(
            std::fs::read_to_string(log.path(0)).unwrap(),
            "INFO first part complete\n"
        );
        log.flush();
        assert_eq!(
            std::fs::read_to_string(log.path(0)).unwrap(),
            "INFO first part complete\nINFO trailing without newline"
        );

        assert_eq!(shorten_addresses("plain status=200 ratio 4:3"), None);
        assert_eq!(
            hide_profile_names("no folder roots here", Some("Taro")),
            None
        );
        assert_eq!(hide_profile_names("abc", Some("Taro")), None);
        assert_eq!(
            hide_profile_names(
                r"path C:\UsErS\Taro\song.opus and /HoMe/taro/x",
                Some("Taro")
            ),
            Some(r"path C:\UsErS\~\song.opus and /HoMe/~/x".to_string())
        );

        drop(log);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
