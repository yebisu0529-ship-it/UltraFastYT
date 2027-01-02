//! SQLite-backed library persistence and the LRU audio cache for `rytm`.
//!
//! [`LibraryDb`] owns one WAL-mode SQLite connection behind a
//! `parking_lot::Mutex` and is cheap to clone; [`AudioCacheManager`] stores
//! downloaded audio under `<data_dir>/cache/audio` and keeps it inside an LRU
//! byte budget using the `audio_cache_index` table of the same database.
//!
//! [`VideoProgress`] rows keep per-video YouTube resume positions in the same
//! database, so playback can continue where it left off.

pub mod artwork_cache;
pub mod cache;
pub mod error;
pub mod library;
pub mod schema;

pub use artwork_cache::ArtworkCache;
pub use cache::AudioCacheManager;
pub use error::{DbError, Result};
pub use library::{
    AudioCacheEntry, CachedWaveformRow, HeardPlay, KnownMusic, LibraryDb, VideoProgress,
    WAVEFORM_CACHE_MAX_ROWS,
};
