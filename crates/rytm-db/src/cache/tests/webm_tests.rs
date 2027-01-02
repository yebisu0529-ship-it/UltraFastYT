use super::*;

const EBML_HEADER: &[u8] = b"\x1a\x45\xdf\xa3\x87\x42\x82\x84webm";
const SEGMENT_ID: &[u8] = b"\x18\x53\x80\x67";
const SEGMENT_BODY: &[u8] = b"\xec\x82\x00\x00";

fn webm(segment_size: &[u8], padding: bool) -> Vec<u8> {
    let mut bytes = EBML_HEADER.to_vec();
    if padding {
        bytes.extend_from_slice(b"\xec\x40\x80");
        bytes.extend_from_slice(&[0; 128]);
    }
    bytes.extend_from_slice(SEGMENT_ID);
    bytes.extend_from_slice(segment_size);
    bytes.extend_from_slice(SEGMENT_BODY);
    bytes
}

#[test]
fn truncated_legacy_entry_is_a_miss_until_replaced_by_stream() -> Result<()> {
    let dir = tempdir()?;
    let cache = manager(dir.path(), 0);
    let name = "legacy.webm";
    let old_path = cache.dir().join(name);
    let complete = webm(b"\x01\x00\x00\x00\x00\x00\x00\x04", true);
    let truncated = &complete[..complete.len() - 1];
    fs::write(&old_path, truncated)?;
    cache
        .db
        .cache_record("legacy", name, truncated.len() as u64, "audio/webm")?;

    let mut tracks = [rytm_core::Track {
        id: "legacy".into(),
        is_cached: true,
        ..Default::default()
    }];
    let before = cache.db.cache_entries_lru()?;
    cache.annotate_tracks(&mut tracks)?;
    assert!(!tracks[0].is_cached);
    assert!(cache.get_cached_file("legacy").is_none());
    assert_eq!(cache.db.cache_entries_lru()?, before);
    assert_eq!(fs::read(&old_path)?, truncated);

    let mut part = cache.begin_streaming_part("legacy", "audio/webm")?;
    for chunk in complete.chunks(7) {
        part.write_chunk(chunk)?;
    }
    let replacement = part.finish()?;
    assert_eq!(fs::read(&replacement)?, complete);
    assert!(!old_path.exists());
    assert_eq!(
        cache.get_cached_file("legacy"),
        Some((replacement, "audio/webm".into()))
    );
    cache.annotate_tracks(&mut tracks)?;
    assert!(tracks[0].is_cached);
    Ok(())
}

#[test]
fn incomplete_writes_preserve_the_existing_cache() -> Result<()> {
    let dir = tempdir()?;
    let cache = manager(dir.path(), 0);
    let valid = webm(b"\x84", false);
    let truncated = webm(b"\x40\x05", false);
    let original = cache.write_cached_bytes("track", "webm", "audio/webm", &valid)?;

    let mut part = cache.begin_streaming_part("track", "audio/webm")?;
    part.write_chunk(&truncated)?;
    assert!(part.finish().is_err());
    assert!(
        cache
            .write_cached_bytes("new", "webm", "audio/webm", &truncated)
            .is_err()
    );
    assert!(
        cache
            .write_cached_bytes("track", "webm", "audio/webm", &truncated)
            .is_err()
    );
    assert!(cache.get_cached_file("new").is_none());
    assert_eq!(
        cache.get_cached_file("track"),
        Some((original.clone(), "audio/webm".into()))
    );
    assert_eq!(fs::read(&original)?, valid);
    assert_eq!(fs::read_dir(cache.dir())?.count(), 1);
    Ok(())
}

#[test]
fn accepts_unknown_sizes_and_other_payloads() -> Result<()> {
    let dir = tempdir()?;
    let cache = manager(dir.path(), 0);
    let mut trailing = webm(b"\x84", false);
    trailing.extend_from_slice(b"\xec\x80");
    for (id, ext, mime, bytes) in [
        ("unknown-short", "webm", "audio/webm", webm(b"\xff", false)),
        (
            "unknown-long",
            "webm",
            "audio/webm",
            webm(b"\x01\xff\xff\xff\xff\xff\xff\xff", false),
        ),
        (
            "mock",
            "webm",
            "audio/webm",
            b"mock\x18\x53\x80\x67\x84".to_vec(),
        ),
        (
            "segment-marker-inside-header",
            "webm",
            "audio/webm",
            b"\x1a\x45\xdf\xa3\x87\xec\x85\x18\x53\x80\x67\xfe".to_vec(),
        ),
        ("trailing-data", "webm", "audio/webm", trailing),
        (
            "mp4",
            "m4a",
            "audio/mp4",
            b"\x00\x00\x00\x18ftypM4A ".to_vec(),
        ),
    ] {
        let path = cache.write_cached_bytes(id, ext, mime, &bytes)?;
        assert_eq!(cache.get_cached_file(id), Some((path, mime.into())));
    }
    Ok(())
}
