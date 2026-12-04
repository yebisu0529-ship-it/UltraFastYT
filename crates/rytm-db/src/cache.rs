//! LRU-bounded on-disk audio cache backed by the `audio_cache_index` table.

use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use parking_lot::Mutex;
use rytm_core::CacheSummary;

use crate::error::{DbError, Result};
use crate::library::LibraryDb;

/// Monotonic sequence mixed into `.part` filenames so concurrent writers in
/// the same process never collide on a shared staging path.
static PART_SEQ: AtomicU64 = AtomicU64::new(0);

/// One megabyte in bytes, the unit of the `max_mb` budget.
const BYTES_PER_MB: u64 = 1_048_576;

/// Age after which a leftover `.part` file is swept on startup, so partial
/// writes from a crashed run cannot accumulate forever.
const STALE_PART_MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);

/// Serves cached audio files from `<data_dir>/cache/audio` under an LRU byte
/// budget. Cheap to clone; every clone shares the caller's [`LibraryDb`] and
/// cache mutation lock.
#[derive(Clone)]
pub struct AudioCacheManager {
    cache_dir: PathBuf,
    max_bytes: u64,
    db: LibraryDb,
    lock: Arc<Mutex<()>>,
}

impl AudioCacheManager {
    /// Creates (or reopens) the cache rooted at `<data_dir>/cache/audio`.
    /// `max_mb` = 0 means unbounded.
    pub fn new(data_dir: &Path, max_mb: u64, db: LibraryDb) -> Result<Self> {
        let cache_dir = data_dir.join("cache").join("audio");
        fs::create_dir_all(&cache_dir)?;
        sweep_stale_part_files(&cache_dir, STALE_PART_MAX_AGE);
        Ok(Self {
            cache_dir,
            max_bytes: max_mb.saturating_mul(BYTES_PER_MB),
            db,
            lock: Arc::new(Mutex::new(())),
        })
    }

    /// The directory the cache files live in.
    pub fn dir(&self) -> &Path {
        &self.cache_dir
    }

    /// The enforced byte budget; 0 means unbounded.
    pub fn max_bytes(&self) -> u64 {
        self.max_bytes
    }

    /// Writes one cached file atomically (`.part` file, then rename) and
    /// indexes it. Afterwards least-recently-used entries are evicted until
    /// the cache fits the budget again; a single file larger than the whole
    /// budget is therefore dropped by its own write.
    pub fn write_cached_bytes(
        &self,
        id: &str,
        ext: &str,
        mime: &str,
        bytes: &[u8],
    ) -> Result<PathBuf> {
        let file_name = format!("{}.{}", sanitize_component(id), sanitize_ext(ext));
        let final_path = self.cache_dir.join(&file_name);
        let part_path = self.cache_dir.join(unique_part_filename(&file_name));

        if let Err(err) = fs::write(&part_path, bytes) {
            let _ = fs::remove_file(&part_path);
            return Err(err.into());
        }

        let _guard = self.lock.lock();
        commit_part_and_index(
            &self.db,
            &self.cache_dir,
            self.max_bytes,
            id,
            &file_name,
            bytes.len() as u64,
            mime,
            &part_path,
            &final_path,
        )?;
        Ok(final_path)
    }

    /// Opens an incremental cache write for `track_id`: chunks land in
    /// `<id>.<ext>.<pid>.<seq>.part` (the extension is derived from `mime_type`),
    /// and [`StreamingCachePart::finish`] commits them with an atomic rename
    /// plus an index upsert — the same commit path as
    /// [`Self::write_cached_bytes`]. Dropping the part uncommitted deletes
    /// the `.part` file and leaves the index untouched.
    pub fn begin_streaming_part(
        &self,
        track_id: &str,
        mime_type: &str,
    ) -> Result<StreamingCachePart> {
        let file_name = format!(
            "{}.{}",
            sanitize_component(track_id),
            sanitize_ext(ext_from_mime(mime_type))
        );
        let final_path = self.cache_dir.join(&file_name);
        let part_path = self.cache_dir.join(unique_part_filename(&file_name));
        let file = fs::File::create(&part_path)?;
        Ok(StreamingCachePart {
            db: self.db.clone(),
            lock: Arc::clone(&self.lock),
            cache_dir: self.cache_dir.clone(),
            max_bytes: self.max_bytes,
            track_id: track_id.to_string(),
            mime_type: mime_type.to_string(),
            file_name,
            final_path,
            part_path,
            file: Some(file),
            written: 0,
            committed: false,
        })
    }

    /// Returns the cached file path and its MIME type, refreshing the LRU
    /// order on every hit. A `None` also heals an index row whose file
    /// vanished outside the manager.
    pub fn get_cached_file(&self, id: &str) -> Option<(PathBuf, String)> {
        let _guard = self.lock.lock();
        let entry = match self.db.cache_entry(id) {
            Ok(Some(entry)) => entry,
            Ok(None) => return None,
            Err(err) => {
                tracing::warn!(id = %id, error = %err, "audio cache lookup failed");
                return None;
            }
        };
        if !is_safe_cache_filename(&entry.file_name) {
            tracing::warn!(id = %id, file_name = %entry.file_name, "rejected unsafe cached file name");
            let _ = self.db.cache_remove(id);
            return None;
        }
        let path = self.cache_dir.join(&entry.file_name);
        if !path.is_file() {
            let _ = self.db.cache_remove(id);
            return None;
        }
        // Best-effort refresh: a failed touch must not hide the hit.
        let _ = self.db.cache_touch(id);
        Some((path, entry.mime_type))
    }

    /// Reports the cache state for the settings and library screens.
    pub fn summary(&self) -> Result<CacheSummary> {
        let entries = self.db.cache_entries_lru()?;
        Ok(CacheSummary {
            entry_count: entries.len(),
            total_bytes: entries.iter().map(|entry| entry.size_bytes).sum(),
            max_bytes: self.max_bytes,
            cache_dir: self.cache_dir.to_string_lossy().into_owned(),
        })
    }

    /// Deletes every file in the cache directory (including stale `.part`
    /// leftovers) and clears the index.
    pub fn clear_all(&self) -> Result<()> {
        let _guard = self.lock.lock();
        fs::create_dir_all(&self.cache_dir)?;
        for entry in fs::read_dir(&self.cache_dir)? {
            let path = entry?.path();
            if path.is_file() {
                fs::remove_file(&path)?;
            }
        }
        self.db.cache_clear()?;
        Ok(())
    }
}

/// An in-progress incremental cache write created by
/// [`AudioCacheManager::begin_streaming_part`].
///
/// Chunks are appended to `<id>.<ext>.part`; [`StreamingCachePart::finish`]
/// commits them with an atomic rename plus an index upsert, exactly like a
/// whole-buffer [`AudioCacheManager::write_cached_bytes`]. Dropping the part
/// before it was committed — explicitly via [`StreamingCachePart::abort`] or
/// implicitly — deletes the `.part` file and leaves the cache index
/// untouched, so a cancelled stream never leaves a half-written entry behind.
pub struct StreamingCachePart {
    db: LibraryDb,
    lock: Arc<Mutex<()>>,
    cache_dir: PathBuf,
    max_bytes: u64,
    track_id: String,
    mime_type: String,
    file_name: String,
    final_path: PathBuf,
    part_path: PathBuf,
    file: Option<fs::File>,
    written: u64,
    committed: bool,
}

impl StreamingCachePart {
    /// Appends one chunk to the `.part` file.
    pub fn write_chunk(&mut self, bytes: &[u8]) -> Result<()> {
        let file = self.file.as_mut().ok_or_else(|| {
            DbError::Io(std::io::Error::other("streaming cache part already closed"))
        })?;
        file.write_all(bytes)?;
        self.written += bytes.len() as u64;
        Ok(())
    }

    /// Flushes and commits the streamed bytes: atomic rename onto the final
    /// file name, index upsert, then LRU enforcement. If `finish` fails, the
    /// `.part` file is removed and the index stays untouched.
    pub fn finish(mut self) -> Result<PathBuf> {
        let mut file = self.file.take().ok_or_else(|| {
            DbError::Io(std::io::Error::other("streaming cache part already finished"))
        })?;
        file.flush()?;
        drop(file); // release the write handle before the rename

        let _guard = self.lock.lock();
        commit_part_and_index(
            &self.db,
            &self.cache_dir,
            self.max_bytes,
            &self.track_id,
            &self.file_name,
            self.written,
            &self.mime_type,
            &self.part_path,
            &self.final_path,
        )?;
        self.committed = true;

        // `StreamingCachePart` implements `Drop`, so no field may be moved
        // out; the path is cloned instead.
        Ok(self.final_path.clone())
    }

    /// Discards the streamed bytes: the `.part` file is deleted and the
    /// index stays untouched. (Dropping without calling this has the same
    /// effect.)
    pub fn abort(self) {
        // The `Drop` impl performs the cleanup.
    }
}

impl Drop for StreamingCachePart {
    fn drop(&mut self) {
        if self.committed {
            return;
        }
        // Close the write handle first so the removal cannot race with it.
        self.file = None;
        if let Err(err) = fs::remove_file(&self.part_path) {
            if err.kind() != std::io::ErrorKind::NotFound {
                tracing::debug!(
                    path = %self.part_path.display(),
                    error = %err,
                    "failed to remove uncommitted audio cache .part file"
                );
            }
        }
    }
}

/// Builds a per-writer `.part` filename (`<base>.<ext>.<pid>.<seq>.part`).
fn unique_part_filename(file_name: &str) -> String {
    let seq = PART_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("{file_name}.{}.{seq}.part", std::process::id())
}

/// Atomically renames `part_path` into `final_path`, records the entry in the
/// index, removes any safe superseded file after the DB commit succeeds, and
/// enforces the LRU budget. Callers must hold the shared cache lock.
#[allow(clippy::too_many_arguments)]
fn commit_part_and_index(
    db: &LibraryDb,
    cache_dir: &Path,
    max_bytes: u64,
    id: &str,
    file_name: &str,
    size_bytes: u64,
    mime: &str,
    part_path: &Path,
    final_path: &Path,
) -> Result<()> {
    if let Err(err) = rename_with_av_retry(part_path, final_path) {
        let _ = fs::remove_file(part_path);
        return Err(err.into());
    }

    let previous = db.cache_entry(id).ok().flatten();
    db.cache_record(id, file_name, size_bytes, mime)?;

    // Delete an orphaned file from a previous extension only after the new
    // index row is durably recorded and the stored filename is verified safe.
    if let Some(previous) = previous {
        if previous.file_name != file_name && is_safe_cache_filename(&previous.file_name) {
            let previous_path = cache_dir.join(&previous.file_name);
            let _ = fs::remove_file(&previous_path);
        }
    }

    // The entry is already on disk and in the index: a transient LRU
    // failure (e.g. a cached file still held by a player) must not abort
    // an already-committed entry.
    if let Err(err) = enforce_lru_db(db, cache_dir, max_bytes) {
        tracing::warn!(
            id = %id,
            error = %err,
            "audio cache LRU enforcement failed after commit; keeping committed entry"
        );
    }
    Ok(())
}

/// Evicts entries in least-recently-accessed order until the total fits
/// `max_bytes`. A budget of 0 keeps everything. Callers must hold the shared
/// cache lock.
fn enforce_lru_db(db: &LibraryDb, cache_dir: &Path, max_bytes: u64) -> Result<()> {
    if max_bytes == 0 {
        return Ok(());
    }
    let entries = db.cache_entries_lru()?;
    let mut total: u64 = entries.iter().map(|entry| entry.size_bytes).sum();
    for entry in &entries {
        if total <= max_bytes {
            break;
        }
        if !is_safe_cache_filename(&entry.file_name) {
            tracing::warn!(
                id = %entry.id,
                file_name = %entry.file_name,
                "skipping unsafe cache filename during eviction"
            );
            total = total.saturating_sub(entry.size_bytes);
            db.cache_remove(&entry.id)?;
            continue;
        }
        let path = cache_dir.join(&entry.file_name);
        match fs::remove_file(&path) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(err.into()),
        }
        total = total.saturating_sub(entry.size_bytes);
        tracing::debug!(
            id = %entry.id,
            freed_bytes = entry.size_bytes,
            "evicted audio cache entry"
        );
        db.cache_remove(&entry.id)?;
    }
    Ok(())
}

/// Best-effort removal of leftover `.part` files older than `max_age`, so a
/// crashed partial write cannot accumulate forever. Individual failures
/// (locked file, unreadable metadata) are logged and skipped.
fn sweep_stale_part_files(dir: &Path, max_age: Duration) {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) => {
            tracing::debug!(dir = %dir.display(), error = %err, "audio cache .part sweep skipped");
            return;
        }
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let Ok(meta) = entry.metadata() else { continue };
        if !meta.is_file() {
            continue;
        }
        let is_part = entry
            .path()
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("part"));
        if !is_part {
            continue;
        }
        // A file whose mtime cannot be read (or lies in the future, e.g.
        // clock skew) is treated as fresh and kept.
        let age = meta
            .modified()
            .ok()
            .and_then(|modified| now.duration_since(modified).ok())
            .unwrap_or_default();
        if age < max_age {
            continue;
        }
        let path = entry.path();
        if let Err(err) = fs::remove_file(&path) {
            tracing::debug!(
                path = %path.display(),
                error = %err,
                "could not remove stale audio cache .part file"
            );
        }
    }
}

/// Renames `from` onto `to`, retrying once after a short pause when the
/// rename hits `PermissionDenied`. On Windows, antivirus scanners and media
/// players transiently hold freshly written files, which can fail the first
/// rename attempt.
fn rename_with_av_retry(from: &Path, to: &Path) -> std::io::Result<()> {
    match fs::rename(from, to) {
        Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => {
            std::thread::sleep(std::time::Duration::from_millis(100));
            fs::rename(from, to)
        }
        result => result,
    }
}

/// Derives the cache file extension from a MIME type, mirroring the mapping
/// the streaming backend uses for whole-buffer writes, so the same id and
/// MIME produce the same file name on both paths.
fn ext_from_mime(mime: &str) -> &'static str {
    let lower = mime.to_ascii_lowercase();
    if lower.contains("mp4") || lower.contains("m4a") {
        "m4a"
    } else if lower.contains("webm") {
        "webm"
    } else if lower.contains("ogg") || lower.contains("opus") {
        "ogg"
    } else if lower.contains("mpeg") || lower.contains("mp3") {
        "mp3"
    } else if lower.contains("flac") {
        "flac"
    } else if lower.contains("wav") {
        "wav"
    } else {
        "bin"
    }
}

/// Strips path separators, control characters, Windows reserved device names,
/// and characters Windows cannot store in file names, so an id can never escape
/// the cache directory. Whenever normalization changes the raw id, appends a
/// short deterministic hex suffix so distinct ids never collide on disk.
fn sanitize_component(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let trimmed = cleaned.trim().trim_end_matches(['.', ' ']);
    let mut modified = trimmed != raw;
    let base = if trimmed.is_empty() {
        modified = true;
        "_".to_string()
    } else if is_windows_reserved_name(trimmed) {
        modified = true;
        format!("_{trimmed}")
    } else {
        trimmed.to_string()
    };
    if modified {
        format!("{base}-{:08x}", short_fnv1a_32(raw.as_bytes()))
    } else {
        base
    }
}

fn short_fnv1a_32(bytes: &[u8]) -> u32 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    ((hash >> 32) ^ hash) as u32
}

fn is_windows_reserved_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name);
    let upper = stem.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

fn is_safe_cache_filename(name: &str) -> bool {
    if name.is_empty() || name.contains(['/', '\\', ':', '\0']) {
        return false;
    }
    let components: Vec<Component<'_>> = Path::new(name).components().collect();
    matches!(components.as_slice(), [Component::Normal(_)])
}

/// Keeps only the ASCII alphanumeric characters of a file extension.
fn sanitize_ext(ext: &str) -> String {
    let cleaned: String = ext
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_lowercase();
    if cleaned.is_empty() {
        "bin".to_string()
    } else {
        cleaned
    }
}

#[cfg(test)]
mod tests {
    use tempfile::tempdir;

    use super::*;

    const KIB: usize = 1024;

    fn manager(dir: &std::path::Path, max_mb: u64) -> AudioCacheManager {
        let db = LibraryDb::open_in_memory().expect("in-memory library");
        AudioCacheManager::new(dir, max_mb, db).expect("audio cache")
    }

    #[test]
    fn write_then_get_round_trip() -> Result<()> {
        let dir = tempdir()?;
        let cache = manager(dir.path(), 4);

        let path = cache.write_cached_bytes("t1", "m4a", "audio/mp4", b"ABCDEFGH")?;
        assert_eq!(path, dir.path().join("cache").join("audio").join("t1.m4a"));
        assert_eq!(fs::read(&path)?, b"ABCDEFGH");

        let (hit_path, mime) = cache.get_cached_file("t1").expect("cached file");
        assert_eq!(hit_path, path);
        assert_eq!(mime, "audio/mp4");
        assert!(cache.get_cached_file("missing").is_none());

        let summary = cache.summary()?;
        assert_eq!(summary.entry_count, 1);
        assert_eq!(summary.total_bytes, 8);
        assert_eq!(summary.max_bytes, 4 * 1_048_576);
        assert_eq!(
            summary.cache_dir,
            dir.path().join("cache").join("audio").to_string_lossy()
        );
        Ok(())
    }

    #[test]
    fn rewrite_replaces_content_and_index() -> Result<()> {
        let dir = tempdir()?;
        let cache = manager(dir.path(), 4);

        let first = cache.write_cached_bytes("t1", "m4a", "audio/mp4", b"one")?;
        let again = cache.write_cached_bytes("t1", "m4a", "audio/mp4", b"three-bytes")?;
        assert_eq!(first, again); // same id and extension -> same file name
        assert_eq!(fs::read(&first)?, b"three-bytes");
        assert_eq!(cache.summary()?.total_bytes, 11);
        assert_eq!(cache.summary()?.entry_count, 1);

        // a new extension reindexes the id and drops the orphaned old file
        let webm = cache.write_cached_bytes("t1", "webm", "audio/webm", b"xyz")?;
        assert_ne!(webm, first);
        assert!(!first.exists());
        assert_eq!(fs::read(&webm)?, b"xyz");
        let summary = cache.summary()?;
        assert_eq!(summary.entry_count, 1);
        assert_eq!(summary.total_bytes, 3);
        Ok(())
    }

    #[test]
    fn lru_eviction_respects_budget() -> Result<()> {
        let dir = tempdir()?;
        let cache = manager(dir.path(), 1); // 1 MiB budget

        let a = cache.write_cached_bytes("a", "m4a", "audio/mp4", &vec![0u8; 600 * KIB])?;
        let b = cache.write_cached_bytes("b", "m4a", "audio/mp4", &vec![0u8; 500 * KIB])?; // 1.07 MiB: evicts a
        assert!(cache.get_cached_file("a").is_none());
        assert!(!a.exists(), "evicted file must be removed from disk");
        assert!(b.exists());

        cache.write_cached_bytes("c", "m4a", "audio/mp4", &vec![0u8; 300 * KIB])?;
        assert!(cache.get_cached_file("b").is_some()); // touch b
        assert!(cache.get_cached_file("c").is_some()); // touch c

        cache.write_cached_bytes("d", "m4a", "audio/mp4", &vec![0u8; 500 * KIB])?; // evicts b
        assert!(cache.get_cached_file("b").is_none());
        assert!(!b.exists());
        assert!(cache.get_cached_file("c").is_some());
        assert!(cache.get_cached_file("d").is_some());

        let summary = cache.summary()?;
        assert_eq!(summary.entry_count, 2);
        assert_eq!(summary.total_bytes, (300 + 500) * KIB as u64);
        assert!(summary.total_bytes <= summary.max_bytes);
        Ok(())
    }

    #[test]
    fn unbounded_cache_never_evicts() -> Result<()> {
        let dir = tempdir()?;
        let cache = manager(dir.path(), 0);

        cache.write_cached_bytes("a", "m4a", "audio/mp4", &vec![0u8; 700 * KIB])?;
        cache.write_cached_bytes("b", "m4a", "audio/mp4", &vec![0u8; 700 * KIB])?;

        assert!(cache.get_cached_file("a").is_some());
        assert!(cache.get_cached_file("b").is_some());
        let summary = cache.summary()?;
        assert_eq!(summary.entry_count, 2);
        assert_eq!(summary.max_bytes, 0);
        Ok(())
    }

    #[test]
    fn oversized_single_entry_is_evicted_too() -> Result<()> {
        let dir = tempdir()?;
        let cache = manager(dir.path(), 1);

        let big = cache.write_cached_bytes("big", "m4a", "audio/mp4", &vec![0u8; 2 * KIB * KIB])?;
        assert!(!big.exists(), "a file over the whole budget cannot survive");
        assert_eq!(cache.summary()?.entry_count, 0);
        Ok(())
    }

    #[test]
    fn stale_part_and_missing_files_are_handled() -> Result<()> {
        let dir = tempdir()?;
        let cache = manager(dir.path(), 1);

        let path = cache.write_cached_bytes("t1", "m4a", "audio/mp4", b"bytes")?;
        let part = dir.path().join("cache").join("audio").join("t1.m4a.part");
        fs::write(&part, b"half-written")?; // leftover of a crashed previous run

        // out-of-band deletion heals on the next read
        fs::remove_file(&path)?;
        assert!(cache.get_cached_file("t1").is_none());

        cache.clear_all()?;
        assert_eq!(cache.summary()?.entry_count, 0);
        assert_eq!(
            fs::read_dir(dir.path().join("cache").join("audio"))?.count(),
            0
        );
        Ok(())
    }

    #[test]
    fn clear_all_empties_dir_and_index() -> Result<()> {
        let dir = tempdir()?;
        let cache = manager(dir.path(), 4);

        cache.write_cached_bytes("a", "m4a", "audio/mp4", &vec![0u8; 100])?;
        cache.write_cached_bytes("b", "webm", "audio/webm", &vec![0u8; 200])?;
        cache.clear_all()?;

        let summary = cache.summary()?;
        assert_eq!(summary.entry_count, 0);
        assert_eq!(summary.total_bytes, 0);
        assert_eq!(fs::read_dir(cache.dir())?.count(), 0);

        // the cache stays usable afterwards
        cache.write_cached_bytes("c", "m4a", "audio/mp4", b"fresh")?;
        assert!(cache.get_cached_file("c").is_some());
        Ok(())
    }

    #[test]
    fn cache_persists_across_reopen() -> Result<()> {
        let dir = tempdir()?;
        let db_path = dir.path().join("library.db");

        {
            let db = LibraryDb::open(&db_path)?;
            let cache = AudioCacheManager::new(dir.path(), 8, db)?;
            cache.write_cached_bytes("t1", "m4a", "audio/mp4", b"persisted")?;
        }

        let db = LibraryDb::open(&db_path)?;
        let cache = AudioCacheManager::new(dir.path(), 8, db)?;
        let (path, mime) = cache.get_cached_file("t1").expect("index survived reopen");
        assert_eq!(fs::read(&path)?, b"persisted");
        assert_eq!(mime, "audio/mp4");
        Ok(())
    }

    #[test]
    fn eviction_tolerates_missing_files() -> Result<()> {
        let dir = tempdir()?;
        let cache = manager(dir.path(), 1);

        let a = cache.write_cached_bytes("a", "m4a", "audio/mp4", &vec![0u8; 600 * KIB])?;
        fs::remove_file(&a)?; // deleted out-of-band before any eviction

        cache.write_cached_bytes("b", "m4a", "audio/mp4", &vec![0u8; 500 * KIB])?;
        assert!(cache.get_cached_file("a").is_none());
        assert!(cache.get_cached_file("b").is_some());
        assert_eq!(cache.summary()?.entry_count, 1);
        Ok(())
    }

    #[test]
    fn ids_cannot_escape_the_cache_directory() -> Result<()> {
        let dir = tempdir()?;
        let cache = manager(dir.path(), 4);

        let path = cache.write_cached_bytes(r"..\..\evil:id*?", "m4a", "audio/mp4", b"x")?;
        assert_eq!(path.parent(), Some(cache.dir()));
        assert_eq!(path.extension().and_then(|ext| ext.to_str()), Some("m4a"));

        let reserved = cache.write_cached_bytes("NUL", "m4a", "audio/mp4", b"ok")?;
        assert_eq!(reserved.parent(), Some(cache.dir()));
        assert_eq!(fs::read(&reserved)?, b"ok");
        Ok(())
    }

    #[test]
    fn startup_sweep_removes_stale_part_files() -> Result<()> {
        let dir = tempdir()?;
        let audio_dir = dir.path().join("cache").join("audio");
        fs::create_dir_all(&audio_dir)?;

        let stale = audio_dir.join("old.m4a.part");
        {
            let mut file = fs::File::create(&stale)?;
            file.write_all(b"half-written")?;
            file.set_modified(SystemTime::now() - Duration::from_secs(25 * 60 * 60))?;
        }
        let fresh = audio_dir.join("new.webm.part");
        fs::write(&fresh, b"in-flight")?;

        let cache = manager(dir.path(), 1);

        assert!(!stale.exists(), "a stale .part must be swept on startup");
        assert!(fresh.exists(), "a fresh .part must survive the startup sweep");
        assert_eq!(cache.summary()?.entry_count, 0);
        Ok(())
    }

    #[test]
    fn startup_sweep_tolerates_missing_directory() {
        // `read_dir` fails for a path that does not exist: the sweep must be
        // best-effort and neither panic nor abort construction.
        sweep_stale_part_files(
            Path::new("definitely-not-a-cache-dir-sweep-test"),
            STALE_PART_MAX_AGE,
        );
    }

    #[test]
    fn streaming_part_commit_round_trip() -> Result<()> {
        let dir = tempdir()?;
        let cache = manager(dir.path(), 4);

        let mut part = cache.begin_streaming_part("s1", "audio/mp4")?;
        let part_path = part.part_path.clone();
        part.write_chunk(b"AAAA")?;
        part.write_chunk(b"BBBB")?;
        assert!(part_path.exists());
        let path = part.finish()?;

        assert_eq!(path, dir.path().join("cache").join("audio").join("s1.m4a"));
        assert_eq!(fs::read(&path)?, b"AAAABBBB");
        assert!(!part_path.exists(), "the .part must be gone after commit");
        assert_eq!(fs::read_dir(cache.dir())?.count(), 1);

        let (hit_path, mime) = cache.get_cached_file("s1").expect("streamed entry indexed");
        assert_eq!(hit_path, path);
        assert_eq!(mime, "audio/mp4");
        let summary = cache.summary()?;
        assert_eq!(summary.entry_count, 1);
        assert_eq!(summary.total_bytes, 8);
        Ok(())
    }

    #[test]
    fn streaming_part_drop_without_finish_removes_part_file() -> Result<()> {
        let dir = tempdir()?;
        let cache = manager(dir.path(), 4);

        let part_path;
        {
            let mut part = cache.begin_streaming_part("s2", "audio/webm")?;
            part_path = part.part_path.clone();
            part.write_chunk(b"partial")?;
            assert!(part_path.exists());
        } // dropped uncommitted

        assert!(!part_path.exists(), "an uncommitted .part must be deleted on drop");
        assert!(cache.get_cached_file("s2").is_none(), "no index row may exist");
        assert_eq!(cache.summary()?.entry_count, 0);
        assert_eq!(fs::read_dir(cache.dir())?.count(), 0);

        // An explicit abort behaves the same as an implicit drop.
        let part = cache.begin_streaming_part("s3", "audio/mpeg")?;
        let part_path = part.part_path.clone();
        assert!(part_path.exists());
        part.abort();
        assert!(!part_path.exists(), "abort must delete the .part file");
        Ok(())
    }

    #[test]
    fn streaming_commit_replaces_previous_entry() -> Result<()> {
        let dir = tempdir()?;
        let cache = manager(dir.path(), 4);

        let whole = cache.write_cached_bytes("s3", "m4a", "audio/mp4", b"old-whole")?;
        let mut part = cache.begin_streaming_part("s3", "audio/webm")?;
        part.write_chunk(b"streamed")?;
        let streamed = part.finish()?;

        assert_ne!(whole, streamed);
        assert!(!whole.exists(), "a changed extension orphans the old file");
        assert_eq!(fs::read(&streamed)?, b"streamed");
        let (path, mime) = cache.get_cached_file("s3").expect("reindexed");
        assert_eq!(path, streamed);
        assert_eq!(mime, "audio/webm");
        let summary = cache.summary()?;
        assert_eq!(summary.entry_count, 1);
        assert_eq!(summary.total_bytes, 8);
        Ok(())
    }

    #[test]
    fn double_dot_filename_is_allowed_while_traversal_is_rejected() -> Result<()> {
        assert!(is_safe_cache_filename("track..1.m4a"));
        assert!(!is_safe_cache_filename(".."));
        assert!(!is_safe_cache_filename("."));
        assert!(!is_safe_cache_filename("../evil.m4a"));
        assert!(!is_safe_cache_filename("a/b.m4a"));
        assert!(!is_safe_cache_filename("a\\b.m4a"));
        assert!(!is_safe_cache_filename("C:evil.m4a"));

        let dir = tempdir()?;
        let cache = manager(dir.path(), 4);
        let path = cache.write_cached_bytes("track..1", "m4a", "audio/mp4", b"dots")?;
        assert_eq!(
            path,
            dir.path().join("cache").join("audio").join("track..1.m4a")
        );
        let (hit, mime) = cache
            .get_cached_file("track..1")
            .expect("legitimate '..' in filename must hit");
        assert_eq!(hit, path);
        assert_eq!(mime, "audio/mp4");
        Ok(())
    }

    #[test]
    fn sanitized_ids_do_not_collide_on_disk() -> Result<()> {
        let dir = tempdir()?;
        let cache = manager(dir.path(), 4);

        let slash = cache.write_cached_bytes("a/b", "m4a", "audio/mp4", b"slash")?;
        let colon = cache.write_cached_bytes("a:b", "m4a", "audio/mp4", b"colon")?;
        let underscore = cache.write_cached_bytes("a_b", "m4a", "audio/mp4", b"under")?;

        assert_ne!(slash, colon);
        assert_ne!(slash, underscore);
        assert_ne!(colon, underscore);
        assert_eq!(fs::read(&slash)?, b"slash");
        assert_eq!(fs::read(&colon)?, b"colon");
        assert_eq!(fs::read(&underscore)?, b"under");
        assert_eq!(cache.summary()?.entry_count, 3);
        Ok(())
    }

    #[test]
    fn concurrent_cache_writes_for_same_id_do_not_collide() -> Result<()> {
        let dir = tempdir()?;
        let cache = manager(dir.path(), 8);

        let mut handles = Vec::new();
        for idx in 0..8u8 {
            let cache = cache.clone();
            handles.push(std::thread::spawn(move || -> Result<()> {
                for round in 0..4u8 {
                    let payload = vec![idx.wrapping_add(round); 1024];
                    cache.write_cached_bytes("shared-track", "m4a", "audio/mp4", &payload)?;
                    let mut part = cache.begin_streaming_part("shared-track", "audio/mp4")?;
                    part.write_chunk(&payload)?;
                    part.finish()?;
                }
                Ok(())
            }));
        }

        for handle in handles {
            handle.join().expect("writer thread panicked")?;
        }

        let (path, mime) = cache
            .get_cached_file("shared-track")
            .expect("entry present after concurrent writes");
        assert_eq!(mime, "audio/mp4");
        assert_eq!(fs::read(&path)?.len(), 1024);
        // No leftover `.part` files after all writers finish.
        let leftover_parts = fs::read_dir(cache.dir())?
            .filter_map(|e| e.ok())
            .filter(|e| e.path().extension().and_then(|s| s.to_str()) == Some("part"))
            .count();
        assert_eq!(leftover_parts, 0);
        Ok(())
    }
}
