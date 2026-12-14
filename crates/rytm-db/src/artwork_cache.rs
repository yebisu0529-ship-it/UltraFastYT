//! Bounded LRU on-disk cache for validated cover-art / thumbnail image bytes.

use std::fs;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use parking_lot::Mutex;
use sha2::{Digest as _, Sha256};

/// Default disk artwork cache capacity (64 MiB).
pub const DEFAULT_ARTWORK_CACHE_MAX_BYTES: u64 = 64 * 1024 * 1024;

/// Maximum single artwork entry written to disk (8 MiB, matching HTTP image cap).
const MAX_ARTWORK_ENTRY_BYTES: usize = 8 * 1024 * 1024;

const ARTWORK_MAGIC: &[u8; 8] = b"RYTMART1";
static PART_SEQ: AtomicU64 = AtomicU64::new(0);

/// Thread-safe, atomic, LRU-evicting disk cache for sanitized image payloads.
#[derive(Debug)]
pub struct ArtworkCache {
    dir: PathBuf,
    max_bytes: u64,
    write_lock: Mutex<()>,
}

impl ArtworkCache {
    /// Creates/opens `dir` as an artwork cache bounded to `max_bytes`.
    pub fn new(dir: impl Into<PathBuf>, max_bytes: u64) -> std::io::Result<Self> {
        let dir = dir.into();
        fs::create_dir_all(&dir)?;
        sweep_stale_parts(&dir);
        Ok(Self {
            dir,
            max_bytes,
            write_lock: Mutex::new(()),
        })
    }

    /// Creates/opens `dir` with [`DEFAULT_ARTWORK_CACHE_MAX_BYTES`] (64 MiB).
    pub fn with_default_cap(dir: impl Into<PathBuf>) -> std::io::Result<Self> {
        Self::new(dir, DEFAULT_ARTWORK_CACHE_MAX_BYTES)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Looks up cached `(content_type, image_bytes)` for `url`, refreshing mtime
    /// on hit so frequently displayed artwork stays warm in the LRU window.
    pub fn get(&self, url: &str) -> Option<(String, Vec<u8>)> {
        if self.max_bytes == 0 || url.trim().is_empty() {
            return None;
        }
        let path = self.entry_path(url);
        let mut file = fs::File::open(&path).ok()?;
        let meta = file.metadata().ok()?;
        if meta.len() > (MAX_ARTWORK_ENTRY_BYTES as u64).saturating_add(1024) {
            drop(file);
            let _ = fs::remove_file(&path);
            return None;
        }
        let mut raw = Vec::with_capacity(meta.len() as usize);
        file.read_to_end(&mut raw).ok()?;
        drop(file);

        let parsed = decode_envelope(&raw)?;
        let _ = touch_mtime(&path);
        Some(parsed)
    }

    /// Atomically stores sanitized `(content_type, bytes)` for `url` and enforces
    /// the LRU byte cap.
    pub fn put(&self, url: &str, content_type: &str, bytes: &[u8]) {
        if self.max_bytes == 0
            || url.trim().is_empty()
            || bytes.is_empty()
            || bytes.len() > MAX_ARTWORK_ENTRY_BYTES
        {
            return;
        }
        let Some(encoded) = encode_envelope_vec(content_type, bytes) else {
            return;
        };
        if encoded.len() as u64 > self.max_bytes {
            return;
        }

        let _guard = self.write_lock.lock();
        let final_path = self.entry_path(url);
        let seq = PART_SEQ.fetch_add(1, Ordering::Relaxed);
        let part_path = self.dir.join(format!(
            "{}.{}.{seq}.part",
            hash_url_key(url),
            std::process::id()
        ));

        let write_ok = (|| -> std::io::Result<()> {
            let mut file = fs::File::create(&part_path)?;
            file.write_all(&encoded)?;
            file.flush()?;
            Ok(())
        })();
        if write_ok.is_err() {
            let _ = fs::remove_file(&part_path);
            return;
        }

        if fs::rename(&part_path, &final_path).is_err() {
            let _ = fs::remove_file(&part_path);
            return;
        }
        self.enforce_budget();
    }

    fn entry_path(&self, url: &str) -> PathBuf {
        self.dir.join(format!("{}.art", hash_url_key(url)))
    }

    fn enforce_budget(&self) {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return;
        };
        let mut files: Vec<(PathBuf, u64, SystemTime)> = Vec::new();
        let mut total_bytes: u64 = 0;

        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if !ft.is_file() {
                continue;
            }
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("art") {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let len = meta.len();
            let modified = meta.modified().unwrap_or(UNIX_EPOCH);
            total_bytes = total_bytes.saturating_add(len);
            files.push((path, len, modified));
        }

        if total_bytes <= self.max_bytes {
            return;
        }
        files.sort_by_key(|(_, _, modified)| *modified);
        for (path, len, _) in files {
            if total_bytes <= self.max_bytes {
                break;
            }
            if fs::remove_file(&path).is_ok() {
                total_bytes = total_bytes.saturating_sub(len);
            }
        }
    }
}

fn hash_url_key(url: &str) -> String {
    let digest = Sha256::digest(url.as_bytes());
    let mut hex = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

fn encode_envelope_vec(content_type: &str, bytes: &[u8]) -> Option<Vec<u8>> {
    let ct = content_type.trim().as_bytes();
    let ct_len = u16::try_from(ct.len()).ok()?;
    let mut out = Vec::with_capacity(ARTWORK_MAGIC.len() + 2 + ct.len() + bytes.len());
    out.extend_from_slice(ARTWORK_MAGIC);
    out.extend_from_slice(&ct_len.to_le_bytes());
    out.extend_from_slice(ct);
    out.extend_from_slice(bytes);
    Some(out)
}

fn decode_envelope(raw: &[u8]) -> Option<(String, Vec<u8>)> {
    let header_min = ARTWORK_MAGIC.len() + 2;
    if raw.len() < header_min || &raw[..ARTWORK_MAGIC.len()] != ARTWORK_MAGIC {
        return None;
    }
    let ct_len = u16::from_le_bytes([raw[8], raw[9]]) as usize;
    let payload_start = header_min + ct_len;
    if raw.len() <= payload_start {
        return None;
    }
    let ct = std::str::from_utf8(&raw[10..payload_start]).ok()?.to_string();
    Some((ct, raw[payload_start..].to_vec()))
}

fn touch_mtime(path: &Path) -> std::io::Result<()> {
    let file = fs::File::options().write(true).open(path)?;
    file.set_modified(SystemTime::now())
}

fn sweep_stale_parts(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("part") {
            let _ = fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn replaces_the_same_key_with_read_and_touch_handles_open() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let cache = ArtworkCache::new(dir.path(), 16 * 1024)?;
        let key = "fixture";
        cache.put(key, "image/png", &[0; 97]);
        let path = cache.entry_path(key);

        for value in 1..=100 {
            let reader = fs::File::open(&path)?;
            let touch = fs::File::options().write(true).open(&path)?;
            cache.put(key, "image/png", &[value; 97]);
            let _ = touch.set_modified(SystemTime::now());
            assert_eq!(cache.get(key).unwrap().1, vec![value; 97]);
            drop((reader, touch));
        }
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn a_blocked_replacement_leaves_original_artwork_and_no_part_file() -> std::io::Result<()> {
        use std::os::windows::fs::OpenOptionsExt;

        let dir = tempfile::tempdir()?;
        let cache = ArtworkCache::new(dir.path(), 16 * 1024)?;
        let key = "fixture";
        cache.put(key, "image/png", b"original");
        let path = cache.entry_path(key);
        let handle = fs::File::options().read(true).share_mode(1).open(&path)?;

        cache.put(key, "image/webp", b"replacement");
        drop(handle);
        assert_eq!(
            cache.get(key).unwrap(),
            ("image/png".into(), b"original".to_vec())
        );
        assert_eq!(fs::read_dir(dir.path())?.count(), 1);

        cache.put(key, "image/webp", b"replacement");
        assert_eq!(
            cache.get(key).unwrap(),
            ("image/webp".into(), b"replacement".to_vec())
        );
        Ok(())
    }

    #[test]
    fn put_get_and_lru_evict_preserve_recent_artwork() {
        let dir = tempfile::tempdir().expect("tempdir");
        let cache = ArtworkCache::new(dir.path(), 120).expect("artwork cache");

        cache.put("https://img.example/old.png", "image/png", &[1u8; 32]);
        std::thread::sleep(std::time::Duration::from_millis(25));
        cache.put("https://img.example/mid.png", "image/webp", &[2u8; 32]);

        // Touch old.png so mid.png becomes oldest on disk.
        std::thread::sleep(std::time::Duration::from_millis(25));
        let hit = cache.get("https://img.example/old.png").expect("old hit");
        assert_eq!(hit.0, "image/png");
        assert_eq!(hit.1, vec![1u8; 32]);

        std::thread::sleep(std::time::Duration::from_millis(25));
        // Envelope is 39 bytes, pushing total to 142 bytes > 120 so mid.png is evicted.
        cache.put("https://img.example/new.png", "image/png", &[3u8; 20]);

        assert!(cache.get("https://img.example/new.png").is_some());
        assert!(cache.get("https://img.example/old.png").is_some());
        assert!(cache.get("https://img.example/mid.png").is_none());
    }
}
