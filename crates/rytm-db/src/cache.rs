//! LRU-bounded on-disk audio cache backed by the `audio_cache_index` table.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use parking_lot::Mutex;
use rytm_core::CacheSummary;

use crate::error::{DbError, Result};
use crate::library::LibraryDb;

mod webm;

/// Monotonic sequence mixed into `.part` filenames so concurrent writers in
/// the same process never collide on a shared staging path.
static PART_SEQ: AtomicU64 = AtomicU64::new(0);

/// One megabyte in bytes, the unit of the `max_mb` budget.
const BYTES_PER_MB: u64 = 1_048_576;

/// Age after which a leftover `.part` file is swept on startup, so partial
/// writes from a crashed run cannot accumulate forever.
const STALE_PART_MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);

type VerifiedFileMap = HashMap<String, (u64, Option<SystemTime>)>;

enum CachedFileStatus {
    Verified,
    MissingOrNotFile,
    InvalidSegment,
}

/// Serves cached audio files from `<data_dir>/cache/audio` under an LRU byte
/// budget. Cheap to clone; every clone shares the caller's [`LibraryDb`] and
/// cache mutation lock.
#[derive(Clone)]
pub struct AudioCacheManager {
    cache_dir: PathBuf,
    max_bytes: u64,
    db: LibraryDb,
    lock: Arc<Mutex<()>>,
    verified_files: Arc<Mutex<VerifiedFileMap>>,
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
            verified_files: Arc::new(Mutex::new(HashMap::new())),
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
        let file_name = unique_cache_filename(&self.cache_dir, id, ext);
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
            &self.verified_files,
            id,
            &file_name,
            ext,
            bytes.len() as u64,
            mime,
            &part_path,
            &final_path,
        )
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
        let file_name = unique_cache_filename(&self.cache_dir, track_id, ext_from_mime(mime_type));
        let final_path = self.cache_dir.join(&file_name);
        let part_path = self.cache_dir.join(unique_part_filename(&file_name));
        let file = fs::File::create(&part_path)?;
        Ok(StreamingCachePart {
            db: self.db.clone(),
            lock: Arc::clone(&self.lock),
            verified_files: Arc::clone(&self.verified_files),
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

    fn check_cached_file(&self, file_name: &str, path: &Path) -> CachedFileStatus {
        let meta = match fs::metadata(path) {
            Ok(meta) if meta.is_file() => meta,
            _ => {
                self.verified_files.lock().remove(file_name);
                return CachedFileStatus::MissingOrNotFile;
            }
        };
        let stamp = (meta.len(), meta.modified().ok());
        if self.verified_files.lock().get(file_name).copied() == Some(stamp) {
            return CachedFileStatus::Verified;
        }
        if webm::check_segment_length(path).is_ok() {
            self.verified_files
                .lock()
                .insert(file_name.to_string(), stamp);
            CachedFileStatus::Verified
        } else {
            self.verified_files.lock().remove(file_name);
            CachedFileStatus::InvalidSegment
        }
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
            self.verified_files.lock().remove(&entry.file_name);
            let _ = self.db.cache_remove(id);
            return None;
        }
        let path = self.cache_dir.join(&entry.file_name);
        match self.check_cached_file(&entry.file_name, &path) {
            CachedFileStatus::Verified => {}
            CachedFileStatus::MissingOrNotFile => {
                let _ = self.db.cache_remove(id);
                return None;
            }
            CachedFileStatus::InvalidSegment => return None,
        }
        // Best-effort refresh: a failed touch must not hide the hit.
        let _ = self.db.cache_touch(id);
        Some((path, entry.mime_type))
    }

    /// Drops one entry together with its file, for a download that turned out broken. The entry
    /// goes first: the waveform may still be reading the file, and then Windows keeps it.
    pub fn evict(&self, id: &str) -> Result<()> {
        let _guard = self.lock.lock();
        if let Some(entry) = self.db.cache_entry(id)? {
            self.verified_files.lock().remove(&entry.file_name);
            self.db.cache_remove(id)?;
            if is_safe_cache_filename(&entry.file_name) {
                remove_cache_file(&self.cache_dir.join(&entry.file_name))?;
            }
        }
        Ok(())
    }

    /// Browsing must not keep unplayed tracks in the LRU or hold a reader during file I/O.
    pub fn annotate_tracks(&self, tracks: &mut [rytm_core::Track]) -> Result<()> {
        let files = self.db.browse_track_flags(tracks)?;
        for (index, name) in files {
            tracks[index].is_cached = is_safe_cache_filename(&name) && {
                let path = self.cache_dir.join(&name);
                matches!(
                    self.check_cached_file(&name, &path),
                    CachedFileStatus::Verified
                )
            };
        }
        Ok(())
    }

    /// Reports the cache state for the settings and library screens.
    pub fn summary(&self) -> Result<CacheSummary> {
        let (entry_count, total_bytes) = self.db.cache_summary_stats()?;
        Ok(CacheSummary {
            entry_count,
            total_bytes,
            max_bytes: self.max_bytes,
            cache_dir: self.cache_dir.to_string_lossy().into_owned(),
        })
    }

    /// Deletes every file in the cache directory (including stale `.part`
    /// leftovers). Entries that could not be deleted keep their index rows.
    pub fn clear_all(&self) -> Result<()> {
        let _guard = self.lock.lock();
        self.verified_files.lock().clear();
        fs::create_dir_all(&self.cache_dir)?;
        let entries = self.db.cache_entries_lru()?;
        let mut indexed_names = HashSet::new();
        let mut failure = None;
        for entry in &entries {
            let removed = if is_safe_cache_filename(&entry.file_name) {
                indexed_names.insert(entry.file_name.as_str());
                remove_cache_file(&self.cache_dir.join(&entry.file_name))
            } else {
                Ok(())
            };
            let result = removed
                .map_err(DbError::from)
                .and_then(|()| self.db.cache_remove(&entry.id));
            if let Err(err) = result {
                tracing::warn!(id = %entry.id, error = %err, "failed to clear indexed audio cache file");
                failure.get_or_insert(err);
            }
        }
        for entry in fs::read_dir(&self.cache_dir)? {
            let result = entry.and_then(|entry| {
                let name = entry.file_name();
                if name
                    .to_str()
                    .is_some_and(|name| indexed_names.contains(name))
                {
                    return Ok(());
                }
                let path = entry.path();
                match path.metadata() {
                    Ok(meta) if meta.is_file() => remove_cache_file(&path),
                    Ok(_) => Ok(()),
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
                    Err(err) => Err(err),
                }
            });
            if let Err(err) = result {
                tracing::warn!(error = %err, "failed to clear unindexed audio cache file");
                failure.get_or_insert(err.into());
            }
        }
        failure.map_or(Ok(()), Err)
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
    verified_files: Arc<Mutex<VerifiedFileMap>>,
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
            DbError::Io(std::io::Error::other(
                "streaming cache part already finished",
            ))
        })?;
        file.flush()?;
        drop(file); // release the write handle before the rename

        let _guard = self.lock.lock();
        let committed_path = commit_part_and_index(
            &self.db,
            &self.cache_dir,
            self.max_bytes,
            &self.verified_files,
            &self.track_id,
            &self.file_name,
            ext_from_mime(&self.mime_type),
            self.written,
            &self.mime_type,
            &self.part_path,
            &self.final_path,
        )?;
        self.committed = true;

        Ok(committed_path)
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
        if let Err(err) = fs::remove_file(&self.part_path)
            && err.kind() != std::io::ErrorKind::NotFound
        {
            tracing::debug!(
                path = %self.part_path.display(),
                error = %err,
                "failed to remove uncommitted audio cache .part file"
            );
        }
    }
}

/// Builds a per-writer `.part` filename (`<file_name>.<pid>.<seq>.part`).
fn unique_part_filename(file_name: &str) -> String {
    let seq = PART_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("{file_name}.{}.{seq}.part", std::process::id())
}

/// Builds a fresh unique/versioned cache filename so a new write never
/// overwrites a previous cached file before the SQLite index commit succeeds.
fn unique_cache_filename(cache_dir: &Path, id: &str, ext: &str) -> String {
    let sanitized_id = sanitize_component(id);
    let sanitized_ext = sanitize_ext(ext);
    loop {
        let seq = PART_SEQ.fetch_add(1, Ordering::Relaxed);
        let token = uuid::Uuid::new_v4().simple();
        let candidate = format!("{sanitized_id}_{seq}_{token}.{sanitized_ext}");
        if !cache_dir.join(&candidate).exists() {
            return candidate;
        }
    }
}

/// Maximum attempts to allocate a non-colliding cache filename when committing.
const MAX_LINK_ATTEMPTS: usize = 8;

/// Atomically links (or exclusively copies when hard links are unsupported) `part_path`
/// into a non-existing final path, records the entry in the index, removes any
/// safe superseded file after the DB commit succeeds, and enforces the LRU
/// budget. Callers must hold the shared cache lock.
#[allow(clippy::too_many_arguments)]
fn commit_part_and_index(
    db: &LibraryDb,
    cache_dir: &Path,
    max_bytes: u64,
    verified_files: &Mutex<VerifiedFileMap>,
    id: &str,
    file_name: &str,
    ext: &str,
    size_bytes: u64,
    mime: &str,
    part_path: &Path,
    final_path: &Path,
) -> Result<PathBuf> {
    if let Err(err) = webm::check_segment_length(part_path) {
        let _ = fs::remove_file(part_path);
        return Err(err.into());
    }
    let mut committed_name = file_name.to_string();
    let mut committed_path = final_path.to_path_buf();

    let mut linked = false;
    for attempt in 0..MAX_LINK_ATTEMPTS {
        match fs::hard_link(part_path, &committed_path) {
            Ok(()) => {
                let _ = fs::remove_file(part_path);
                linked = true;
                break;
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                if attempt + 1 >= MAX_LINK_ATTEMPTS {
                    let _ = fs::remove_file(part_path);
                    return Err(err.into());
                }
                committed_name = unique_cache_filename(cache_dir, id, ext);
                committed_path = cache_dir.join(&committed_name);
            }
            Err(_) => {
                // Hard links may be unsupported on some filesystems; fall back
                // to atomic exclusive-create copy so we never overwrite an
                // existing cache file.
                match commit_via_exclusive_copy(
                    cache_dir,
                    id,
                    ext,
                    part_path,
                    committed_name,
                    committed_path,
                ) {
                    Ok((name, path)) => {
                        committed_name = name;
                        committed_path = path;
                        linked = true;
                        break;
                    }
                    Err(copy_err) => {
                        let _ = fs::remove_file(part_path);
                        return Err(copy_err.into());
                    }
                }
            }
        }
    }
    if !linked {
        let _ = fs::remove_file(part_path);
        return Err(DbError::Io(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "failed to allocate non-colliding cache filename",
        )));
    }

    let previous = db.cache_entry(id).ok().flatten();
    if let Err(err) = db.cache_record(id, &committed_name, size_bytes, mime) {
        let _ = fs::remove_file(&committed_path);
        return Err(err);
    }

    // Delete the superseded file only after the new index row is durably
    // committed and the stored filename is verified safe.
    if let Some(previous) = previous
        && previous.file_name != committed_name
    {
        verified_files.lock().remove(&previous.file_name);
        if is_safe_cache_filename(&previous.file_name) {
            let previous_path = cache_dir.join(&previous.file_name);
            let _ = fs::remove_file(&previous_path);
        }
    }

    if is_safe_cache_filename(&committed_name)
        && let Ok(meta) = fs::metadata(&committed_path)
        && meta.is_file()
    {
        verified_files
            .lock()
            .insert(committed_name, (meta.len(), meta.modified().ok()));
    } else {
        verified_files.lock().remove(&committed_name);
    }

    // The entry is already on disk and in the index: a transient LRU
    // failure (e.g. a cached file still held by a player) must not abort
    // an already-committed entry.
    if let Err(err) = enforce_lru_db(db, cache_dir, max_bytes, verified_files) {
        tracing::warn!(
            id = %id,
            error = %err,
            "audio cache LRU enforcement failed after commit; keeping committed entry"
        );
    }
    Ok(committed_path)
}

/// Evicts entries in least-recently-accessed order until the total fits
/// `max_bytes`. A budget of 0 keeps everything. Callers must hold the shared
/// cache lock.
fn enforce_lru_db(
    db: &LibraryDb,
    cache_dir: &Path,
    max_bytes: u64,
    verified_files: &Mutex<VerifiedFileMap>,
) -> Result<()> {
    if max_bytes == 0 {
        return Ok(());
    }
    let entries = db.cache_entries_lru()?;
    let mut total: u64 = entries.iter().map(|entry| entry.size_bytes).sum();
    let mut deletion_failure = None;
    for entry in &entries {
        if total <= max_bytes {
            return Ok(());
        }
        if !is_safe_cache_filename(&entry.file_name) {
            tracing::warn!(
                id = %entry.id,
                file_name = %entry.file_name,
                "skipping unsafe cache filename during eviction"
            );
            verified_files.lock().remove(&entry.file_name);
            total = total.saturating_sub(entry.size_bytes);
            db.cache_remove(&entry.id)?;
            continue;
        }
        let path = cache_dir.join(&entry.file_name);
        if let Err(err) = remove_cache_file(&path) {
            tracing::warn!(id = %entry.id, error = %err, "failed to evict audio cache file");
            deletion_failure.get_or_insert(err);
            continue;
        }
        verified_files.lock().remove(&entry.file_name);
        total = total.saturating_sub(entry.size_bytes);
        tracing::debug!(
            id = %entry.id,
            freed_bytes = entry.size_bytes,
            "evicted audio cache entry"
        );
        db.cache_remove(&entry.id)?;
    }
    if total > max_bytes
        && let Some(err) = deletion_failure
    {
        return Err(err.into());
    }
    Ok(())
}

fn remove_cache_file(path: &Path) -> std::io::Result<()> {
    match fs::remove_file(path) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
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

/// Commits `part_path` by atomically creating a new destination file with
/// `O_CREAT | O_EXCL` semantics (`create_new(true)`), copying bytes, syncing,
/// and removing `part_path` on success. Retries with a fresh unique filename on
/// `AlreadyExists` up to `MAX_LINK_ATTEMPTS`.
fn commit_via_exclusive_copy(
    cache_dir: &Path,
    id: &str,
    ext: &str,
    part_path: &Path,
    initial_name: String,
    initial_path: PathBuf,
) -> std::io::Result<(String, PathBuf)> {
    let mut committed_name = initial_name;
    let mut committed_path = initial_path;

    for attempt in 0..MAX_LINK_ATTEMPTS {
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&committed_path)
        {
            Ok(mut dst) => {
                let copy_res = (|| -> std::io::Result<()> {
                    let mut src = fs::File::open(part_path)?;
                    std::io::copy(&mut src, &mut dst)?;
                    dst.sync_all()?;
                    Ok(())
                })();
                drop(dst);
                if let Err(err) = copy_res {
                    let _ = fs::remove_file(&committed_path);
                    return Err(err);
                }
                let _ = fs::remove_file(part_path);
                return Ok((committed_name, committed_path));
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                if attempt + 1 >= MAX_LINK_ATTEMPTS {
                    return Err(err);
                }
                committed_name = unique_cache_filename(cache_dir, id, ext);
                committed_path = cache_dir.join(&committed_name);
            }
            Err(err) => return Err(err),
        }
    }

    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "failed to allocate non-colliding cache filename",
    ))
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
/// the cache directory. Always appends a short deterministic hex suffix from
/// the raw id so case-distinct or normalized ids never collide on disk.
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
    let base = if trimmed.is_empty() {
        "_".to_string()
    } else if is_windows_reserved_name(trimmed) {
        format!("_{trimmed}")
    } else {
        trimmed.to_string()
    };
    format!("{base}-{:08x}", short_fnv1a_32(raw.as_bytes()))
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
    mod webm_tests;
    use tempfile::tempdir;

    use super::*;

    const KIB: usize = 1024;

    fn manager(dir: &std::path::Path, max_mb: u64) -> AudioCacheManager {
        let db = LibraryDb::open_in_memory().expect("in-memory library");
        AudioCacheManager::new(dir, max_mb, db).expect("audio cache")
    }

    #[test]
    fn browsing_preserves_lru_and_checks_files_for_every_matching_row() -> Result<()> {
        let dir = tempdir()?;
        let cache = manager(dir.path(), 4);
        let id = "星空\" ' ?";
        let track = |id: &str| rytm_core::Track {
            id: id.into(),
            title: id.into(),
            is_cached: true,
            is_liked: true,
            ..Default::default()
        };
        cache.write_cached_bytes(id, "m4a", "audio/mp4", b"123")?;
        cache.db.toggle_like(&track(id))?;
        cache.db.cache_record("gone", "gone.m4a", 2, "audio/mp4")?;
        cache.db.cache_record("bad", "../other", 2, "audio/mp4")?;
        fs::write(cache.dir().parent().unwrap().join("other"), b"12")?;
        let before = cache.db.cache_entries_lru()?;
        let mut items = vec![track("empty"); 2048];
        items[0] = track(id);
        items[999] = track("gone");
        items[1000] = track("bad");
        items[2047] = track(id);
        cache.annotate_tracks(&mut items)?;
        for (index, item) in items.iter().enumerate() {
            let hit = index == 0 || index == 2047;
            assert_eq!((item.is_cached, item.is_liked), (hit, hit));
        }
        assert_eq!(cache.db.cache_entries_lru()?, before);
        Ok(())
    }

    #[test]
    fn write_then_get_round_trip() -> Result<()> {
        let dir = tempdir()?;
        let cache = manager(dir.path(), 4);

        let path = cache.write_cached_bytes("t1", "m4a", "audio/mp4", b"ABCDEFGH")?;
        assert_eq!(
            path.parent(),
            Some(dir.path().join("cache").join("audio").as_path())
        );
        assert_eq!(path.extension().and_then(|s| s.to_str()), Some("m4a"));
        assert!(
            path.file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|name| name.starts_with("t1-"))
        );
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
        assert_ne!(first, again); // versioned filename avoids overwriting before DB commit
        assert!(!first.exists());
        assert_eq!(fs::read(&again)?, b"three-bytes");
        assert_eq!(cache.summary()?.total_bytes, 11);
        assert_eq!(cache.summary()?.entry_count, 1);

        // a new extension reindexes the id and drops the orphaned old file
        let webm = cache.write_cached_bytes("t1", "webm", "audio/webm", b"xyz")?;
        assert_ne!(webm, again);
        assert!(!again.exists());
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

        cache.write_cached_bytes("a", "m4a", "audio/mp4", &[0u8; 100])?;
        cache.write_cached_bytes("b", "webm", "audio/webm", &[0u8; 200])?;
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

    #[cfg(windows)]
    #[test]
    fn locked_oldest_is_skipped_until_the_budget_is_met() -> Result<()> {
        use std::os::windows::fs::OpenOptionsExt;

        let dir = tempdir()?;
        let cache = manager(dir.path(), 1);
        let bytes = vec![0; 400 * KIB];
        let oldest = cache.write_cached_bytes("a", "m4a", "audio/mp4", &bytes)?;
        let next = cache.write_cached_bytes("b", "m4a", "audio/mp4", &bytes)?;
        let handle = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&oldest)?;
        let newest = cache.write_cached_bytes("c", "m4a", "audio/mp4", &bytes)?;

        assert!(oldest.is_file());
        assert!(!next.exists());
        assert!(newest.is_file());
        assert!(cache.db.cache_entry("b")?.is_none());
        assert_eq!(cache.summary()?.total_bytes, (800 * KIB) as u64);

        let result = enforce_lru_db(
            &cache.db,
            cache.dir(),
            (300 * KIB) as u64,
            &cache.verified_files,
        );
        assert!(matches!(result, Err(DbError::Io(_))));
        assert!(!newest.exists());
        assert!(cache.db.cache_entry("c")?.is_none());
        assert_eq!(cache.summary()?.total_bytes, (400 * KIB) as u64);

        drop(handle);
        let normal = fs::File::open(&oldest)?;
        enforce_lru_db(
            &cache.db,
            cache.dir(),
            (300 * KIB) as u64,
            &cache.verified_files,
        )?;
        drop(normal);
        assert!(!oldest.exists());
        assert_eq!(cache.summary()?.entry_count, 0);
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn clear_removes_other_files_and_only_keeps_the_locked_row() -> Result<()> {
        use std::os::windows::fs::OpenOptionsExt;

        let dir = tempdir()?;
        let cache = manager(dir.path(), 1);
        let before = cache.write_cached_bytes("a", "m4a", "audio/mp4", b"a")?;
        let locked = cache.write_cached_bytes("b", "m4a", "audio/mp4", b"bb")?;
        let after = cache.write_cached_bytes("c", "m4a", "audio/mp4", b"ccc")?;
        let missing = cache.write_cached_bytes("d", "m4a", "audio/mp4", b"dddd")?;
        fs::remove_file(&missing)?;
        let orphan = cache.dir().join("stale.part");
        fs::write(&orphan, b"orphan")?;
        let handle = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&locked)?;

        assert!(matches!(cache.clear_all(), Err(DbError::Io(_))));
        assert!(!before.exists() && !after.exists() && !orphan.exists());
        assert_eq!(fs::read(&locked)?, b"bb");
        let entries = cache.db.cache_entries_lru()?;
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].id, "b");

        drop(handle);
        cache.clear_all()?;
        assert!(!locked.exists());
        assert_eq!(cache.summary()?.entry_count, 0);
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
        assert!(
            fresh.exists(),
            "a fresh .part must survive the startup sweep"
        );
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

        assert_eq!(
            path.parent(),
            Some(dir.path().join("cache").join("audio").as_path())
        );
        assert_eq!(path.extension().and_then(|s| s.to_str()), Some("m4a"));
        assert!(
            path.file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|name| name.starts_with("s1-"))
        );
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

        assert!(
            !part_path.exists(),
            "an uncommitted .part must be deleted on drop"
        );
        assert!(
            cache.get_cached_file("s2").is_none(),
            "no index row may exist"
        );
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
            path.parent(),
            Some(dir.path().join("cache").join("audio").as_path())
        );
        assert!(
            path.file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|name| name.starts_with("track..1-"))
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

    #[test]
    fn case_distinct_ids_do_not_collide_on_case_insensitive_fs() -> Result<()> {
        let dir = tempdir()?;
        let cache = manager(dir.path(), 4);

        let upper = cache.write_cached_bytes("AbCdEf123", "m4a", "audio/mp4", b"upper-bytes")?;
        let lower = cache.write_cached_bytes("abcdef123", "m4a", "audio/mp4", b"lower-bytes")?;

        assert_ne!(upper, lower);
        assert_eq!(fs::read(&upper)?, b"upper-bytes");
        assert_eq!(fs::read(&lower)?, b"lower-bytes");

        let (hit_upper, _) = cache.get_cached_file("AbCdEf123").expect("upper hit");
        let (hit_lower, _) = cache.get_cached_file("abcdef123").expect("lower hit");
        assert_eq!(hit_upper, upper);
        assert_eq!(hit_lower, lower);
        assert_eq!(cache.summary()?.entry_count, 2);
        Ok(())
    }

    #[test]
    fn db_commit_failure_preserves_previous_entry_and_cleans_up_new_file() -> Result<()> {
        let dir = tempdir()?;
        let db_path = dir.path().join("library.db");
        let db = LibraryDb::open(&db_path)?;
        let cache = AudioCacheManager::new(dir.path(), 8, db)?;

        let original_path = cache.write_cached_bytes("t-commit", "m4a", "audio/mp4", b"v1")?;

        let raw_conn = rusqlite::Connection::open(&db_path)?;
        raw_conn.execute_batch(
            "CREATE TRIGGER fail_cache_update
             BEFORE UPDATE ON audio_cache_index
             BEGIN
                 SELECT RAISE(ABORT, 'simulated db commit failure');
             END;",
        )?;

        let err = cache
            .write_cached_bytes("t-commit", "m4a", "audio/mp4", b"v2-should-rollback")
            .expect_err("DB failure must abort cache write");
        assert!(err.to_string().contains("simulated db commit failure"));

        raw_conn.execute_batch("DROP TRIGGER fail_cache_update;")?;

        assert!(original_path.exists(), "previous cached file must survive");
        assert_eq!(fs::read(&original_path)?, b"v1");
        let (hit_path, _) = cache
            .get_cached_file("t-commit")
            .expect("previous DB row must remain valid");
        assert_eq!(hit_path, original_path);
        assert_eq!(fs::read_dir(cache.dir())?.count(), 1);
        Ok(())
    }

    #[test]
    fn repeated_commits_after_part_seq_reset_do_not_collide() -> Result<()> {
        let dir = tempdir()?;
        let cache = manager(dir.path(), 8);

        PART_SEQ.store(0, Ordering::Relaxed);
        let first = cache.write_cached_bytes("same-track", "m4a", "audio/mp4", b"first-payload")?;

        PART_SEQ.store(0, Ordering::Relaxed);
        let second =
            cache.write_cached_bytes("same-track", "m4a", "audio/mp4", b"second-payload")?;

        assert_ne!(first, second);
        assert!(
            !first.exists(),
            "superseded file should be removed after second commit"
        );
        assert!(second.exists());
        assert_eq!(fs::read(&second)?, b"second-payload");
        let (indexed_path, _) = cache
            .get_cached_file("same-track")
            .expect("entry present after second commit");
        assert_eq!(indexed_path, second);
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn a_broken_file_that_is_still_being_read_is_not_offered_again() -> Result<()> {
        use std::os::windows::fs::OpenOptionsExt;

        let dir = tempdir()?;
        let cache = manager(dir.path(), 1);
        let path = cache.write_cached_bytes("broken", "wav", "audio/wav", b"no audio")?;
        let _reader = fs::File::options().read(true).share_mode(1).open(&path)?;
        assert!(cache.evict("broken").is_err());
        assert!(cache.get_cached_file("broken").is_none());
        Ok(())
    }

    #[test]
    fn commit_part_and_index_does_not_overwrite_existing_final_path() -> Result<()> {
        let dir = tempdir()?;
        let db = LibraryDb::open(&dir.path().join("library.db"))?;
        let cache = AudioCacheManager::new(dir.path(), 8, db.clone())?;

        let existing_name = "collision_target.m4a";
        let existing_path = cache.dir().join(existing_name);
        fs::write(&existing_path, b"existing-untouched")?;

        let part_path = cache.dir().join("staged.part");
        fs::write(&part_path, b"new-payload")?;

        let committed_path = commit_part_and_index(
            &db,
            cache.dir(),
            cache.max_bytes(),
            &cache.verified_files,
            "collision-track",
            existing_name,
            "m4a",
            b"new-payload".len() as u64,
            "audio/mp4",
            &part_path,
            &existing_path,
        )?;

        assert_ne!(committed_path, existing_path);
        assert_eq!(fs::read(&existing_path)?, b"existing-untouched");
        assert_eq!(fs::read(&committed_path)?, b"new-payload");
        assert!(!part_path.exists());
        Ok(())
    }

    #[test]
    fn commit_via_exclusive_copy_allocates_unique_name_when_initial_path_exists() -> Result<()> {
        let dir = tempdir()?;
        let cache_dir = dir.path();

        let initial_name = "collision_target.m4a".to_string();
        let initial_path = cache_dir.join(&initial_name);
        fs::write(&initial_path, b"pre-existing-untouched")?;

        let part_path = cache_dir.join("staged_copy.part");
        fs::write(&part_path, b"copied-payload")?;

        let (committed_name, committed_path) = commit_via_exclusive_copy(
            cache_dir,
            "copy-collision-track",
            "m4a",
            &part_path,
            initial_name.clone(),
            initial_path.clone(),
        )?;

        assert_ne!(committed_name, initial_name);
        assert_ne!(committed_path, initial_path);
        assert_eq!(committed_path, cache_dir.join(&committed_name));
        assert_eq!(fs::read(&initial_path)?, b"pre-existing-untouched");
        assert_eq!(fs::read(&committed_path)?, b"copied-payload");
        assert!(!part_path.exists());
        Ok(())
    }

    fn valid_webm_fixture() -> Vec<u8> {
        let mut bytes = Vec::with_capacity(64);
        // EBML Header (4-byte ID + 1-byte VINT size 31 + 31-byte standard WebM header)
        bytes.extend_from_slice(&[
            0x1A, 0x45, 0xDF, 0xA3, 0x9F, // EBML (size 31)
            0x42, 0x86, 0x81, 0x01, // EBMLVersion = 1
            0x42, 0xF7, 0x81, 0x01, // EBMLReadVersion = 1
            0x42, 0xF2, 0x81, 0x04, // EBMLMaxIDLength = 4
            0x42, 0xF3, 0x81, 0x08, // EBMLMaxSizeLength = 8
            0x42, 0x82, 0x84, b'w', b'e', b'b', b'm', // DocType = "webm"
            0x42, 0x87, 0x81, 0x02, // DocTypeVersion = 2
            0x42, 0x85, 0x81, 0x02, // DocTypeReadVersion = 2
        ]);
        // Segment (4-byte ID + 8-byte VINT size 16 + 16-byte Void payload)
        bytes.extend_from_slice(&[
            0x18, 0x53, 0x80, 0x67, // Segment
            0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10, // Segment length = 16
            0xEC, 0x8E, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ]);
        assert_eq!(bytes.len(), 64);
        bytes
    }

    #[test]
    fn summary_matches_exact_count_and_bytes_via_sql_stats() -> Result<()> {
        let dir = tempdir()?;
        let cache = manager(dir.path(), 8);

        assert_eq!(cache.summary()?.entry_count, 0);
        assert_eq!(cache.summary()?.total_bytes, 0);

        cache.write_cached_bytes("s-a", "m4a", "audio/mp4", &[1u8; 123])?;
        cache.write_cached_bytes("s-b", "m4a", "audio/mp4", &[2u8; 4567])?;
        cache.write_cached_bytes("s-c", "webm", "audio/webm", &valid_webm_fixture())?;

        let s1 = cache.summary()?;
        assert_eq!(s1.entry_count, 3);
        assert_eq!(s1.total_bytes, 123 + 4567 + 64);

        cache.write_cached_bytes("s-b", "m4a", "audio/mp4", &[3u8; 1000])?;
        let s2 = cache.summary()?;
        assert_eq!(s2.entry_count, 3);
        assert_eq!(s2.total_bytes, 123 + 1000 + 64);

        cache.evict("s-a")?;
        let s3 = cache.summary()?;
        assert_eq!(s3.entry_count, 2);
        assert_eq!(s3.total_bytes, 1000 + 64);

        cache.clear_all()?;
        let s4 = cache.summary()?;
        assert_eq!(s4.entry_count, 0);
        assert_eq!(s4.total_bytes, 0);
        Ok(())
    }

    #[test]
    fn verified_files_invalidates_immediately_on_truncate_modify_delete_and_eviction() -> Result<()>
    {
        let dir = tempdir()?;
        let cache = manager(dir.path(), 1);
        let valid_webm = valid_webm_fixture();

        let mk_track = |id: &str| rytm_core::Track {
            id: id.to_string(),
            title: id.to_string(),
            ..Default::default()
        };

        // 1. Truncating a verified WebM file invalidates verified_files and reports uncached.
        let path_trunc = cache.write_cached_bytes("w-trunc", "webm", "audio/webm", &valid_webm)?;
        let name_trunc = path_trunc
            .file_name()
            .and_then(|s| s.to_str())
            .expect("filename")
            .to_string();
        assert!(cache.get_cached_file("w-trunc").is_some());
        assert!(cache.verified_files.lock().contains_key(&name_trunc));
        let mut tracks = vec![mk_track("w-trunc")];
        cache.annotate_tracks(&mut tracks)?;
        assert!(tracks[0].is_cached);

        fs::OpenOptions::new()
            .write(true)
            .open(&path_trunc)?
            .set_len(56)?;
        cache.annotate_tracks(&mut tracks)?;
        assert!(!tracks[0].is_cached);
        assert!(!cache.verified_files.lock().contains_key(&name_trunc));
        assert!(cache.get_cached_file("w-trunc").is_none());

        // 2. Modifying a verified WebM file in-place (same byte length, updated mtime, truncated
        // segment header) invalidates verified_files and reports uncached.
        let path_mod = cache.write_cached_bytes("w-mod", "webm", "audio/webm", &valid_webm)?;
        let name_mod = path_mod
            .file_name()
            .and_then(|s| s.to_str())
            .expect("filename")
            .to_string();
        assert!(cache.get_cached_file("w-mod").is_some());
        assert!(cache.verified_files.lock().contains_key(&name_mod));

        let mut corrupted = valid_webm.clone();
        corrupted[47] = 0x78; // declares 120-byte segment inside a 64-byte file
        {
            let mut f = fs::OpenOptions::new().write(true).open(&path_mod)?;
            f.write_all(&corrupted)?;
            f.set_modified(SystemTime::now() + Duration::from_secs(2))?;
        }
        let mut mod_tracks = vec![mk_track("w-mod")];
        cache.annotate_tracks(&mut mod_tracks)?;
        assert!(!mod_tracks[0].is_cached);
        assert!(!cache.verified_files.lock().contains_key(&name_mod));
        assert!(cache.get_cached_file("w-mod").is_none());

        // 3. Deleting a verified file out-of-band invalidates verified_files and heals on get.
        let path_del = cache.write_cached_bytes("w-del", "webm", "audio/webm", &valid_webm)?;
        let name_del = path_del
            .file_name()
            .and_then(|s| s.to_str())
            .expect("filename")
            .to_string();
        assert!(cache.verified_files.lock().contains_key(&name_del));
        fs::remove_file(&path_del)?;

        let mut del_tracks = vec![mk_track("w-del")];
        cache.annotate_tracks(&mut del_tracks)?;
        assert!(!del_tracks[0].is_cached);
        assert!(!cache.verified_files.lock().contains_key(&name_del));
        assert!(cache.get_cached_file("w-del").is_none());
        assert!(cache.db.cache_entry("w-del")?.is_none());

        // 4. Superseded replacement, evict, LRU eviction, and clear_all purge verified_files.
        let path_v1 = cache.write_cached_bytes("w-rep", "m4a", "audio/mp4", b"v1")?;
        let name_v1 = path_v1
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap()
            .to_string();
        assert!(cache.verified_files.lock().contains_key(&name_v1));

        let path_v2 = cache.write_cached_bytes("w-rep", "m4a", "audio/mp4", b"v2-new")?;
        let name_v2 = path_v2
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap()
            .to_string();
        assert!(!cache.verified_files.lock().contains_key(&name_v1));
        assert!(cache.verified_files.lock().contains_key(&name_v2));

        cache.evict("w-rep")?;
        assert!(!cache.verified_files.lock().contains_key(&name_v2));

        let lru_old =
            cache.write_cached_bytes("lru-1", "m4a", "audio/mp4", &vec![0u8; 700 * KIB])?;
        let name_lru_old = lru_old
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap()
            .to_string();
        assert!(cache.verified_files.lock().contains_key(&name_lru_old));
        let lru_new =
            cache.write_cached_bytes("lru-2", "m4a", "audio/mp4", &vec![0u8; 700 * KIB])?;
        let name_lru_new = lru_new
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap()
            .to_string();
        assert!(!cache.verified_files.lock().contains_key(&name_lru_old));
        assert!(cache.verified_files.lock().contains_key(&name_lru_new));

        cache.clear_all()?;
        assert!(cache.verified_files.lock().is_empty());
        Ok(())
    }
}
