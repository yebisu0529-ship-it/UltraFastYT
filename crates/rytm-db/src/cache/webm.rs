use std::fs::File;
use std::io::{self, BufReader, Read};
use std::path::Path;

const EBML_HEADER_ID: u64 = 0x1a45_dfa3;
const SEGMENT_ID: u64 = 0x1853_8067;
const VOID_ID: u64 = 0xec;
const CRC32_ID: u64 = 0xbf;

pub(super) fn check_segment_length(path: &Path) -> io::Result<()> {
    let mut reader = BufReader::with_capacity(64, File::open(path)?);
    let end = match segment_end(&mut reader) {
        Ok(Some(end)) => end,
        Ok(None) => return Ok(()),
        Err(err)
            if matches!(
                err.kind(),
                io::ErrorKind::UnexpectedEof | io::ErrorKind::InvalidData
            ) =>
        {
            return Ok(());
        }
        Err(err) => return Err(err),
    };
    if end > reader.get_ref().metadata()?.len() {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "WebM Segment extends beyond the cache file",
        ));
    }
    Ok(())
}

fn segment_end(reader: &mut BufReader<File>) -> io::Result<Option<u64>> {
    let (id, _) = read_vint(reader, 4)?;
    if id != EBML_HEADER_ID {
        return Ok(None);
    }
    let (Some(mut payload_size), size_width) = read_size(reader)? else {
        return Ok(None);
    };
    let mut offset = 4 + size_width;

    // Skip the EBML Header payload and a bounded number of global elements.
    for _ in 0..16 {
        reader.seek_relative(payload_size as i64)?;
        offset += payload_size;
        let (id, id_width) = read_vint(reader, 4)?;
        let (Some(size), size_width) = read_size(reader)? else {
            return Ok(None);
        };
        offset += id_width + size_width;
        match id {
            SEGMENT_ID => return Ok(Some(offset + size)),
            VOID_ID | CRC32_ID => payload_size = size,
            _ => break,
        }
    }
    Ok(None)
}

fn read_size(reader: &mut impl Read) -> io::Result<(Option<u64>, u64)> {
    let (encoded, width) = read_vint(reader, 8)?;
    let mask = (1 << (7 * width)) - 1;
    let size = encoded & mask;
    Ok(((size != mask).then_some(size), width))
}

fn read_vint(reader: &mut impl Read, max_width: usize) -> io::Result<(u64, u64)> {
    let mut bytes = [0u8; 8];
    reader.read_exact(&mut bytes[..1])?;
    let width = bytes[0].leading_zeros() as usize + 1;
    if width > max_width {
        return Err(io::ErrorKind::InvalidData.into());
    }
    reader.read_exact(&mut bytes[1..width])?;
    let value = u64::from_be_bytes(bytes) >> (8 * (8 - width));
    Ok((value, width as u64))
}
