//! Bounded LRU on-disk cache for validated cover-art / thumbnail image bytes.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{Read as _, Write as _};
use std::ops::Bound;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use parking_lot::Mutex;
use sha2::{Digest as _, Sha256};

/// Default disk artwork cache capacity (64 MiB).
pub const DEFAULT_ARTWORK_CACHE_MAX_BYTES: u64 = 64 * 1024 * 1024;

/// Maximum single artwork entry written to disk (8 MiB, matching HTTP image cap).
const MAX_ARTWORK_ENTRY_BYTES: usize = 8 * 1024 * 1024;

const ARTWORK_MAGIC: &[u8; 8] = b"RYTMART1";
const TOUCH_DEBOUNCE: Duration = Duration::from_secs(60);
const HEX_LOWER: &[u8; 16] = b"0123456789abcdef";
static PART_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy)]
struct IndexEntry {
    len: u64,
    seq: u64,
    generation: u64,
    disk_touched: SystemTime,
}

#[derive(Debug, Default)]
struct ArtworkIndex {
    entries: HashMap<[u8; 32], IndexEntry>,
    lru: BTreeMap<(u64, [u8; 32]), u64>,
    total_bytes: u64,
    next_seq: u64,
}

impl ArtworkIndex {
    fn from_dir(dir: &Path) -> Self {
        let Ok(dir_entries) = fs::read_dir(dir) else {
            return Self::default();
        };
        let mut found: Vec<(SystemTime, [u8; 32], u64)> = Vec::new();
        for entry in dir_entries.flatten() {
            let path = entry.path();
            match path.extension().and_then(|e| e.to_str()) {
                Some("part") => {
                    let _ = fs::remove_file(&path);
                }
                Some("art") => {
                    let Ok(ft) = entry.file_type() else {
                        continue;
                    };
                    if !ft.is_file() {
                        continue;
                    }
                    let Some(digest) = path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .and_then(decode_hex_32)
                    else {
                        continue;
                    };
                    let Ok(meta) = entry.metadata() else {
                        continue;
                    };
                    let modified = meta.modified().unwrap_or(UNIX_EPOCH);
                    found.push((modified, digest, meta.len()));
                }
                _ => {}
            }
        }
        found.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

        let mut index = Self {
            entries: HashMap::with_capacity(found.len()),
            lru: BTreeMap::new(),
            total_bytes: 0,
            next_seq: 0,
        };
        for (modified, digest, len) in found {
            index.upsert(digest, len, modified);
        }
        index
    }

    fn alloc_seq(&mut self) -> u64 {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.saturating_add(1);
        seq
    }

    fn upsert(&mut self, key: [u8; 32], len: u64, disk_touched: SystemTime) {
        if let Some(prev) = self.entries.remove(&key) {
            self.lru.remove(&(prev.seq, key));
            self.total_bytes = self.total_bytes.saturating_sub(prev.len);
        }
        let seq = self.alloc_seq();
        self.entries.insert(
            key,
            IndexEntry {
                len,
                seq,
                generation: seq,
                disk_touched,
            },
        );
        self.lru.insert((seq, key), len);
        self.total_bytes = self.total_bytes.saturating_add(len);
    }

    fn remove(&mut self, key: &[u8; 32]) {
        if let Some(prev) = self.entries.remove(key) {
            self.lru.remove(&(prev.seq, *key));
            self.total_bytes = self.total_bytes.saturating_sub(prev.len);
        }
    }

    fn remove_if_seq(&mut self, key: &[u8; 32], expected_seq: u64) {
        if self.entries.get(key).is_some_and(|e| e.seq == expected_seq) {
            self.remove(key);
        }
    }

    fn remove_if_gen(&mut self, key: &[u8; 32], expected_gen: u64) {
        if self
            .entries
            .get(key)
            .is_some_and(|e| e.generation == expected_gen)
        {
            self.remove(key);
        }
    }

    fn record_hit(&mut self, key: &[u8; 32], expected_gen: u64, now: SystemTime) -> bool {
        if !self
            .entries
            .get(key)
            .is_some_and(|entry| entry.generation == expected_gen)
        {
            return false;
        }
        let seq = self.alloc_seq();
        let entry = self.entries.get_mut(key).expect("entry checked above");
        let prev_seq = entry.seq;
        let len = entry.len;
        entry.seq = seq;
        self.lru.remove(&(prev_seq, *key));
        self.lru.insert((seq, *key), len);
        let should_touch =
            now.duration_since(entry.disk_touched).unwrap_or_default() >= TOUCH_DEBOUNCE;
        if should_touch {
            entry.disk_touched = now;
        }
        should_touch
    }
}

/// Thread-safe, atomic, LRU-evicting disk cache for sanitized image payloads.
#[derive(Debug)]
pub struct ArtworkCache {
    dir: PathBuf,
    max_bytes: u64,
    index: Mutex<ArtworkIndex>,
    write_lock: Mutex<()>,
}

impl ArtworkCache {
    /// Creates/opens `dir` as an artwork cache bounded to `max_bytes`.
    pub fn new(dir: impl Into<PathBuf>, max_bytes: u64) -> std::io::Result<Self> {
        let dir = dir.into();
        fs::create_dir_all(&dir)?;
        let index = ArtworkIndex::from_dir(&dir);
        Ok(Self {
            dir,
            max_bytes,
            index: Mutex::new(index),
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

    /// Looks up cached `(content_type, image_bytes)` for `url`, refreshing LRU order
    /// on hit so frequently displayed artwork stays warm in the LRU window.
    pub fn get(&self, url: &str) -> Option<(String, Vec<u8>)> {
        self.get_with_seq(url).map(|(_, ct, bytes)| (ct, bytes))
    }

    pub fn get_with_seq(&self, url: &str) -> Option<(u64, String, Vec<u8>)> {
        if self.max_bytes == 0 || url.trim().is_empty() {
            return None;
        }
        let digest = hash_url_digest(url);
        let seen_gen = self.index.lock().entries.get(&digest)?.generation;
        let hex = digest_to_hex(&digest);
        let path = self.entry_path_for_hex(hex_str(&hex));
        let mut file = match fs::File::open(&path) {
            Ok(file) => file,
            Err(err) => {
                if err.kind() == std::io::ErrorKind::NotFound {
                    self.index.lock().remove_if_gen(&digest, seen_gen);
                }
                return None;
            }
        };
        let meta = file.metadata().ok()?;
        if meta.len() > (MAX_ARTWORK_ENTRY_BYTES as u64).saturating_add(1024) {
            drop(file);
            self.remove_entry_if_seq(&digest, seen_gen, &path);
            return None;
        }
        let mut raw = Vec::with_capacity(meta.len() as usize);
        file.read_to_end(&mut raw).ok()?;
        drop(file);

        let (content_type, bytes) = decode_envelope(raw)?;
        let should_touch = self
            .index
            .lock()
            .record_hit(&digest, seen_gen, SystemTime::now());
        if should_touch {
            let _ = touch_mtime(&path);
        }
        Some((seen_gen, content_type, bytes))
    }

    pub fn invalidate_if_seq(&self, url: &str, seen_seq: u64) {
        if url.trim().is_empty() {
            return;
        }
        let digest = hash_url_digest(url);
        let hex = digest_to_hex(&digest);
        let path = self.entry_path_for_hex(hex_str(&hex));
        self.remove_entry_if_seq(&digest, seen_seq, &path);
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
        let ct = content_type.trim().as_bytes();
        let Ok(ct_len) = u16::try_from(ct.len()) else {
            return;
        };
        let encoded_len = (ARTWORK_MAGIC.len() + 2 + ct.len() + bytes.len()) as u64;
        if encoded_len > self.max_bytes {
            return;
        }

        let digest = hash_url_digest(url);
        let hex = digest_to_hex(&digest);
        let hex_s = hex_str(&hex);
        let mut header = [0u8; ARTWORK_MAGIC.len() + 2];
        header[..ARTWORK_MAGIC.len()].copy_from_slice(ARTWORK_MAGIC);
        header[ARTWORK_MAGIC.len()..].copy_from_slice(&ct_len.to_le_bytes());

        let _guard = self.write_lock.lock();
        let final_path = self.entry_path_for_hex(hex_s);
        let seq = PART_SEQ.fetch_add(1, Ordering::Relaxed);
        let part_path = self
            .dir
            .join(format!("{hex_s}.{}.{seq}.part", std::process::id()));

        let write_ok = (|| -> std::io::Result<()> {
            let mut file = fs::File::create(&part_path)?;
            file.write_all(&header)?;
            file.write_all(ct)?;
            file.write_all(bytes)?;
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
        self.index
            .lock()
            .upsert(digest, encoded_len, SystemTime::now());
        self.enforce_budget();
    }

    #[cfg(test)]
    fn entry_path(&self, url: &str) -> PathBuf {
        let hex = digest_to_hex(&hash_url_digest(url));
        self.entry_path_for_hex(hex_str(&hex))
    }

    fn entry_path_for_digest(&self, digest: &[u8; 32]) -> PathBuf {
        let hex = digest_to_hex(digest);
        self.entry_path_for_hex(hex_str(&hex))
    }

    fn entry_path_for_hex(&self, hex: &str) -> PathBuf {
        let mut name = String::with_capacity(68);
        name.push_str(hex);
        name.push_str(".art");
        self.dir.join(name)
    }

    fn enforce_budget(&self) {
        let mut cursor_seq = 0u64;
        let mut cursor_key = [0u8; 32];
        let mut has_cursor = false;
        loop {
            let candidate = {
                let index = self.index.lock();
                if index.total_bytes <= self.max_bytes {
                    break;
                }
                let next = if has_cursor {
                    index
                        .lru
                        .range((Bound::Excluded((cursor_seq, cursor_key)), Bound::Unbounded))
                        .next()
                } else {
                    index.lru.iter().next()
                };
                next.map(|(&(seq, key), _)| (seq, key))
            };
            let Some((seq, key)) = candidate else {
                break;
            };
            cursor_seq = seq;
            cursor_key = key;
            has_cursor = true;

            let evict_path = self.entry_path_for_digest(&key);
            let removed_on_disk = match fs::remove_file(&evict_path) {
                Ok(()) => true,
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => true,
                Err(_) => false,
            };
            if removed_on_disk {
                self.index.lock().remove_if_seq(&key, seq);
            }
        }
    }

    fn remove_entry_if_seq(&self, digest: &[u8; 32], seen_gen: u64, path: &Path) {
        let _guard = self.write_lock.lock();
        let still_same = self
            .index
            .lock()
            .entries
            .get(digest)
            .is_some_and(|e| e.generation == seen_gen);
        if !still_same {
            return;
        }
        let removed = match fs::remove_file(path) {
            Ok(()) => true,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => true,
            Err(_) => false,
        };
        if removed {
            self.index.lock().remove_if_gen(digest, seen_gen);
        }
    }
}

fn hash_url_digest(url: &str) -> [u8; 32] {
    Sha256::digest(url.as_bytes()).into()
}

fn digest_to_hex(digest: &[u8; 32]) -> [u8; 64] {
    let mut out = [0u8; 64];
    for (i, &byte) in digest.iter().enumerate() {
        out[i * 2] = HEX_LOWER[(byte >> 4) as usize];
        out[i * 2 + 1] = HEX_LOWER[(byte & 0x0f) as usize];
    }
    out
}

fn hex_str(hex: &[u8; 64]) -> &str {
    std::str::from_utf8(hex).expect("ascii hex")
}

fn decode_hex_32(hex: &str) -> Option<[u8; 32]> {
    if hex.len() != 64 {
        return None;
    }
    let bytes = hex.as_bytes();
    let mut out = [0u8; 32];
    for (i, slot) in out.iter_mut().enumerate() {
        let hi = decode_hex_nibble(bytes[i * 2])?;
        let lo = decode_hex_nibble(bytes[i * 2 + 1])?;
        *slot = (hi << 4) | lo;
    }
    Some(out)
}

fn decode_hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn decode_envelope(mut raw: Vec<u8>) -> Option<(String, Vec<u8>)> {
    let header_min = ARTWORK_MAGIC.len() + 2;
    if raw.len() < header_min || &raw[..ARTWORK_MAGIC.len()] != ARTWORK_MAGIC {
        return None;
    }
    let ct_len = u16::from_le_bytes([raw[8], raw[9]]) as usize;
    let payload_start = header_min + ct_len;
    if raw.len() <= payload_start {
        return None;
    }
    let ct = std::str::from_utf8(&raw[header_min..payload_start])
        .ok()?
        .to_string();
    raw.drain(..payload_start);
    Some((ct, raw))
}

fn touch_mtime(path: &Path) -> std::io::Result<()> {
    let file = fs::File::options().write(true).open(path)?;
    file.set_modified(SystemTime::now())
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

    #[test]
    fn index_tracks_overwrites_external_deletions_and_reopen_sweep() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let stale_part = dir.path().join("orphan.part");
        fs::write(&stale_part, b"partial")?;

        let cache = ArtworkCache::new(dir.path(), 110)?;
        assert!(!stale_part.exists());
        assert_eq!(cache.get("https://img.example/miss.png"), None);

        cache.put("https://img.example/a.png", "image/png", &[7u8; 40]);
        cache.put("https://img.example/a.png", "image/png", &[8u8; 12]);
        assert_eq!(cache.index.lock().total_bytes, 31);
        assert_eq!(
            cache.get("https://img.example/a.png"),
            Some(("image/png".to_string(), vec![8u8; 12]))
        );

        let a_path = cache.entry_path("https://img.example/a.png");
        let old_time = SystemTime::now() - Duration::from_secs(120);
        fs::File::options()
            .write(true)
            .open(&a_path)?
            .set_modified(old_time)?;

        cache.put("https://img.example/b.png", "image/webp", &[9u8; 30]);

        let reopened = ArtworkCache::new(dir.path(), 110)?;
        assert_eq!(reopened.index.lock().entries.len(), 2);
        assert!(reopened.get("https://img.example/a.png").is_some());
        let refreshed_mtime = fs::metadata(&a_path)?.modified()?;
        assert!(refreshed_mtime > old_time);

        fs::remove_file(reopened.entry_path("https://img.example/b.png"))?;
        assert_eq!(reopened.get("https://img.example/b.png"), None);
        assert_eq!(reopened.index.lock().entries.len(), 1);
        assert_eq!(reopened.index.lock().total_bytes, 31);
        Ok(())
    }

    #[test]
    fn oversized_cleanup_preserves_concurrent_replacement_and_clears_stale_entry()
    -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let cache = ArtworkCache::new(dir.path(), 16 * 1024 * 1024)?;
        let url = "https://img.example/oversized.png";
        cache.put(url, "image/png", b"initial");
        let path = cache.entry_path(url);
        let digest = hash_url_digest(url);
        let old_gen = cache.index.lock().entries[&digest].generation;

        cache.put(url, "image/webp", b"replacement");
        cache.remove_entry_if_seq(&digest, old_gen, &path);
        assert!(path.exists());
        assert_eq!(
            cache.get(url),
            Some(("image/webp".to_string(), b"replacement".to_vec()))
        );

        let oversized_len = (MAX_ARTWORK_ENTRY_BYTES as u64) + 2048;
        fs::File::create(&path)?.set_len(oversized_len)?;
        assert_eq!(cache.get(url), None);
        assert!(!path.exists());
        assert!(!cache.index.lock().entries.contains_key(&digest));
        Ok(())
    }

    #[test]
    fn invalidate_if_seq_removes_matching_entry_and_preserves_newer_replacement()
    -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let cache = ArtworkCache::new(dir.path(), 16 * 1024 * 1024)?;
        let url = "https://img.example/corrupt.png";

        cache.put(url, "image/png", b"corrupt-v1");
        let (seq_v1, _, _) = cache.get_with_seq(url).expect("seeded v1");
        cache.put(url, "image/png", b"good-v2");
        cache.invalidate_if_seq(url, seq_v1);
        assert_eq!(
            cache.get(url),
            Some(("image/png".to_string(), b"good-v2".to_vec()))
        );

        let (gen_v2, _, _) = cache.get_with_seq(url).expect("seeded v2");
        assert_eq!(
            cache.get(url),
            Some(("image/png".to_string(), b"good-v2".to_vec()))
        );
        cache.invalidate_if_seq(url, gen_v2);
        assert_eq!(cache.get(url), None);
        assert!(!cache.entry_path(url).exists());
        assert!(cache.index.lock().entries.is_empty());
        assert_eq!(cache.index.lock().total_bytes, 0);
        Ok(())
    }
}
