//! The log file: `logs/ultrafastyt.log` in the data folder, at most five files of 2 MB.
//!
//! Everything passes [`scrub`] on its way to the file. Listeners send these files to get help,
//! so nothing in them may open an account or tell where someone lives.

use std::borrow::Cow;
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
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
    current: Mutex<Option<(File, u64)>>,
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

    fn open_current(&self) -> io::Result<(File, u64)> {
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.path(0))?;
        let size = file.metadata()?.len();
        Ok((file, size))
    }

    fn append(&self, text: &str) {
        let text = scrub(text);
        // A panic while this thread was writing would otherwise wait for itself.
        let Some(mut current) = self.current.try_lock_for(Duration::from_millis(200)) else {
            return;
        };
        let full = |size: u64| size > 0 && size + text.len() as u64 > self.max_bytes;
        if current.as_ref().is_some_and(|(_, size)| full(*size)) {
            *current = None;
            self.rotate();
        }
        if current.is_none() {
            *current = self.open_current().ok();
        }
        if let Some((file, size)) = &mut *current {
            match file.write_all(text.as_bytes()) {
                Ok(()) => *size += text.len() as u64,
                Err(_) => *current = None,
            }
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
        Ok(())
    }
}

impl MakeWriter<'_> for ToLogFile {
    type Writer = Self;

    fn make_writer(&self) -> Self {
        Self
    }
}

/// Removes everything that identifies or authorizes: the session's own secrets, credentials
/// by name, the listener's folder name, and what a web address says beyond where it leads.
/// Stream addresses carry the listener's IP after the `?`, others a token.
fn scrub(text: &str) -> Cow<'_, str> {
    let mut text = Cow::Borrowed(text);
    for secret in SESSION_SECRETS.lock().iter() {
        if text.contains(secret.as_str()) {
            text = text.replace(secret.as_str(), REDACTED).into();
        }
    }
    // Credentials first: one that holds an address has to go as a whole.
    for clean in [strip_credentials, shorten_addresses] {
        if let Some(cleaned) = clean(&text) {
            text = cleaned.into();
        }
    }
    match hide_profile_names(&text, PROFILE_NAME.as_deref()) {
        Some(cleaned) => cleaned.into(),
        None => text,
    }
}

/// Leaves of every web address the host and the path: no login before it, no query after it.
/// `None` when there was nothing to remove.
fn shorten_addresses(text: &str) -> Option<String> {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let (before, address) = rest.split_at(at + "://".len());
        // A bracket ends the address only where the sentence around it goes on.
        let closes = |rest: &str| {
            let rest = rest.trim_start_matches([')', ',', '.', ';', ':', '"', '\'']);
            rest.is_empty() || rest.starts_with(char::is_whitespace)
        };
        let ends = |&(at, c): &(usize, char)| {
            c.is_whitespace()
                || matches!(c, '"' | '\'' | '`' | '<' | '>')
                || c == ')' && closes(&address[at + 1..])
        };
        let end = address.char_indices().find(ends);
        let end = end.map_or(address.len(), |(at, _)| at);
        let path_end = address[..end].find(['?', '#']).unwrap_or(end);
        let authority = address[..path_end].split('/').next().unwrap_or_default();
        let host = authority.rfind('@').map_or(0, |at| at + 1);
        out.push_str(before);
        out.push_str(&address[host..path_end]);
        rest = &address[end..];
    }
    out.push_str(rest);
    (out.len() < text.len()).then_some(out)
}

/// Writes `C:\Users\~\Music` for `C:\Users\Taro Yamada\Music`: Windows names the folder after
/// the person. `own` is the name of the listener's folder. `None` when there was nothing to
/// hide.
fn hide_profile_names(text: &str, own: Option<&str>) -> Option<String> {
    const FOLDERS: [&str; 4] = ["\\\\users\\\\", "\\users\\", "/users/", "/home/"];
    let mut out = String::new();
    let mut rest = text;
    loop {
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

/// Removes `name=value`, `name: value` and `"name":"value"` for every name of a credential.
/// `None` when there was nothing to remove.
fn strip_credentials(text: &str) -> Option<String> {
    let is_name = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-');
    let mut out = String::new();
    let mut rest = text;
    let mut removed = false;
    while let Some(start) = rest.find(is_name) {
        let word_end = rest[start..]
            .find(|c| !is_name(c))
            .map_or(rest.len(), |len| start + len);
        let name = rest[start..word_end].to_ascii_lowercase();
        let after = &rest[word_end..];
        let value = after
            .trim_start_matches(['\\', '"', '\''])
            .trim_start()
            .strip_prefix(['=', ':'])
            .map(str::trim_start);
        // "Bearer abc" and "SAPISIDHASH 123_abc" have no separator.
        let scheme = matches!(name.as_str(), "bearer" | "sapisidhash");
        let value = if scheme {
            Some(after.trim_start())
        } else {
            value
        };
        match value.filter(|_| scheme || names_a_credential(&name)) {
            Some(value) => {
                out.push_str(&rest[..start]);
                out.push_str(REDACTED);
                rest = &value[credential_len(&name, value)..];
                removed = true;
            }
            None => {
                out.push_str(&rest[..word_end]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    removed.then_some(out)
}

fn names_a_credential(name: &str) -> bool {
    [
        "token",
        "sapisid",
        "cookie",
        "authorization",
        "secret",
        "password",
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

fn credential_len(name: &str, value: &str) -> usize {
    // A cookie or authorization header is one value to the end of the line.
    if name.contains("cookie") || name.contains("authorization") {
        return value.find('\n').unwrap_or(value.len());
    }
    // Inside a quoted text every quote gets a backslash, inside that one three, and so on. A
    // quote with as many as the first one ends the value, others belong to it.
    let depth = value.len() - value.trim_start_matches('\\').len();
    let Some(quote) = value[depth..].chars().next().filter(|c| matches!(c, '"' | '\'')) else {
        let ends = |c: char| {
            c.is_whitespace() || matches!(c, ';' | ',' | '&' | '"' | '\'' | ')' | '}' | '\\')
        };
        return value.find(ends).unwrap_or(value.len());
    };
    let mut backslashes = 0;
    let mut chars = value.char_indices().skip(depth + 1).peekable();
    while let Some((at, c)) = chars.next() {
        if c == quote && backslashes % (2 * (depth + 1)) == depth {
            // Two in a row stand for one inside the text.
            if chars.next_if(|&(_, next)| next == quote).is_none() {
                return at + 1;
            }
        }
        backslashes = if c == '\\' { backslashes + 1 } else { 0 };
    }
    value.len()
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
            "Yamada",
            "Taro",
            "taro",
        ] {
            assert!(!text.contains(secret), "{secret} leaked:\n{text}");
        }
        // What helps to find a fault stays.
        for useful in [
            "seek failed url=https://rr3---sn-abc.googlevideo.com/videoplayback\n",
            "(https://rr3---sn-abc.googlevideo.com/videoplayback)",
            "ws://127.0.0.1:4123/ws\n",
            "/api/player/state [redacted] status=200",
            "\"expires_in\":3599",
            "and retried",
            "client=VISIONOS",
            "invidious_url = \"https://tube.example/api\" # home",
            "could not open C:\\Users\\~\\AppData\\Roaming\\library.db: denied",
            "path=\"C:\\\\Users\\\\~\\\\Music\\\\a.flac\" failed",
            "/home/~/.config/rytm",
            "data folder c:\\users\\~\n",
            "config=\"C:\\\\Users\\\\~\" is a folder",
            "[redacted] user=x",
        ] {
            assert!(text.contains(useful), "{useful} is missing:\n{text}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_secret_inside_a_quoted_text_goes_with_its_quotes() {
        for (line, clean) in [
            (
                r#"body="{\"access_token\":\"ya29\",\"expires_in\":3599}" x"#,
                r#"body="{\"[redacted],\"expires_in\":3599}" x"#,
            ),
            (r#"password="ends with \\" next"#, "[redacted] next"),
            (r#"password=\"a \\\"b\\\" c\" next"#, "[redacted] next"),
            (r#"password="never closed"#, "[redacted]"),
            (r#"body={'access_token': 'ya29'} x"#, "body={'[redacted]} x"),
            (r#"password='don''t tell' x"#, "[redacted] x"),
            (r#"password="https://a.example/b?c=d\"e" x"#, "[redacted] x"),
        ] {
            assert_eq!(scrub(line), clean, "{line}");
        }
    }

    #[test]
    fn a_bracket_inside_an_address_does_not_end_it() {
        for (line, clean) in [
            ("https://me:a)b@tube.example/api x", "https://tube.example/api x"),
            ("https://tube.example/a?q=(b)&sig=c x", "https://tube.example/a x"),
            ("for url (https://tube.example/a?sig=b): timed out", "for url (https://tube.example/a): timed out"),
            ("(see https://tube.example/a?sig=b).", "(see https://tube.example/a)."),
        ] {
            assert_eq!(scrub(line), clean, "{line}");
        }
    }

    #[test]
    fn the_name_of_the_listener_is_hidden_wherever_it_ends() {
        for (line, clean) in [
            (r"no folder C:\Users\Taro Yamada: denied", r"no folder C:\Users\~: denied"),
            (r"data folder c:\users\TARO YAMADA", r"data folder c:\users\~"),
            (r"C:\Users\Taro Yamadas\a and /home/hanako", r"C:\Users\~\a and /home/~"),
            (r#"can't read "C:\Users\Ito Ken" now"#, r#"can't read "C:\Users\~" now"#),
            (r"couldn't open 'C:\Users\Ito Ken' now", r"couldn't open 'C:\Users\~' now"),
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
}
