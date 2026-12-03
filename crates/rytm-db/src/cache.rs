//! LRU-bounded on-disk audio cache backed by the `audio_cache_index` table.

use std::fs;
use std::path::{Path, PathBuf};

use rytm_core::CacheSummary;

use crate::error::Result;
use crate::library::LibraryDb;

/// One megabyte in bytes, the unit of the `max_mb` budget.
const BYTES_PER_MB: u64 = 1_048_576;

/// Serves cached audio files from `<data_dir>/cache/audio` under an LRU byte
/// budget. Cheap to clone; every clone shares the caller's [`LibraryDb`].
#[derive(Clone)]
pub struct AudioCacheManager {
    cache_dir: PathBuf,
    max_bytes: u64,
    db: LibraryDb,
}

impl AudioCacheManager {
    /// Creates (or reopens) the cache rooted at `<data_dir>/cache/audio`.
    /// `max_mb` = 0 means unbounded.
    pub fn new(data_dir: &Path, max_mb: u64, db: LibraryDb) -> Result<Self> {
        let cache_dir = data_dir.join("cache").join("audio");
        fs::create_dir_all(&cache_dir)?;
        Ok(Self {
            cache_dir,
            max_bytes: max_mb.saturating_mul(BYTES_PER_MB),
            db,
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
        let part_path = self.cache_dir.join(format!("{file_name}.part"));

        fs::write(&part_path, bytes)?;
        // The rename replaces an existing destination and never leaves a
        // half-written final file behind.
        fs::rename(&part_path, &final_path)?;

        // A changed extension orphans the previous file name: drop it.
        if let Ok(Some(previous)) = self.db.cache_entry(id) {
            if previous.file_name != file_name {
                let previous_path = self.cache_dir.join(&previous.file_name);
                let _ = fs::remove_file(&previous_path);
            }
        }

        self.db
            .cache_record(id, &file_name, bytes.len() as u64, mime)?;
        self.enforce_lru()?;
        Ok(final_path)
    }

    /// Returns the cached file path and its MIME type, refreshing the LRU
    /// order on every hit. A `None` also heals an index row whose file
    /// vanished outside the manager.
    pub fn get_cached_file(&self, id: &str) -> Option<(PathBuf, String)> {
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

    /// Evicts entries in least-recently-accessed order until the total fits
    /// the budget. A budget of 0 keeps everything.
    fn enforce_lru(&self) -> Result<()> {
        if self.max_bytes == 0 {
            return Ok(());
        }
        let entries = self.db.cache_entries_lru()?;
        let mut total: u64 = entries.iter().map(|entry| entry.size_bytes).sum();
        for entry in &entries {
            if total <= self.max_bytes {
                break;
            }
            if !is_safe_cache_filename(&entry.file_name) {
                tracing::warn!(id = %entry.id, file_name = %entry.file_name, "skipping unsafe cache filename during eviction");
                self.db.cache_remove(&entry.id)?;
                continue;
            }
            let path = self.cache_dir.join(&entry.file_name);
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
            self.db.cache_remove(&entry.id)?;
        }
        Ok(())
    }
}

/// Strips path separators, control characters, Windows reserved device names,
/// and characters Windows cannot store in file names, so an id can never escape
/// the cache directory.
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
    if trimmed.is_empty() {
        "_".to_string()
    } else if is_windows_reserved_name(trimmed) {
        format!("_{trimmed}")
    } else {
        trimmed.to_string()
    }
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
    !name.is_empty() && !name.contains(['/', '\\', '\0']) && !name.contains("..")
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
}
