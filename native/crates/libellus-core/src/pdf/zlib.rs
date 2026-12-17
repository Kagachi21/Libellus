//! A stored-block zlib writer for streams this product creates.
//!
//! PDF's `/FlateDecode` accepts a zlib stream whose DEFLATE blocks are stored
//! uncompressed. Writing those blocks here keeps the image path independent of
//! a compression dependency: the bytes are larger, but a signature image is a
//! few kilobytes and a deterministic, dependency-free stream is worth more than
//! a smaller one nobody can reproduce by reading this crate.
//!
//! This is a writer only. Reading a zlib stream, including the IDAT of a PNG,
//! is the codec's job and is not duplicated here.

/// Wraps `data` in a zlib stream of uncompressed DEFLATE blocks.
pub fn stored(data: &[u8]) -> Vec<u8> {
    let chunks: Vec<&[u8]> = if data.is_empty() {
        vec![data]
    } else {
        data.chunks(65_535).collect()
    };
    let last = chunks.len() - 1;

    let mut out = Vec::with_capacity(data.len() + chunks.len() * 5 + 6);
    out.extend_from_slice(&[0x78, 0x01]);
    for (index, chunk) in chunks.into_iter().enumerate() {
        let len = chunk.len() as u16;
        out.push(u8::from(index == last));
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(!len).to_le_bytes());
        out.extend_from_slice(chunk);
    }
    out.extend_from_slice(&adler32(data).to_be_bytes());
    out
}

/// Wraps `data` in a zlib stream compressed at `level` (0–9).
///
/// Falls back to [`stored`] if the encoder fails, so a caller never receives a
/// malformed stream: an uncompressed stream is larger but still valid.
pub fn compress_level(data: &[u8], level: u32) -> Vec<u8> {
    use flate2::write::ZlibEncoder;
    use flate2::Compression;
    use std::io::Write;

    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::new(level.min(9)));
    if encoder.write_all(data).is_err() {
        return stored(data);
    }
    match encoder.finish() {
        Ok(bytes) => bytes,
        Err(_) => stored(data),
    }
}

/// Wraps `data` in a zlib stream compressed at the maximum level.
pub fn compress(data: &[u8]) -> Vec<u8> {
    compress_level(data, 9)
}

/// The checksum a zlib stream carries, over the uncompressed bytes.
fn adler32(data: &[u8]) -> u32 {
    let mut a = 1u32;
    let mut b = 0u32;
    for byte in data {
        a = (a + u32::from(*byte)) % 65_521;
        b = (b + a) % 65_521;
    }
    (b << 16) | a
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_small_stream_has_one_final_block() {
        let bytes = stored(b"hello");
        assert_eq!(&bytes[..2], &[0x78, 0x01]);
        assert_eq!(bytes[2], 1);
        assert_eq!(&bytes[3..5], &5u16.to_le_bytes());
        assert_eq!(&bytes[7..12], b"hello");
        assert_eq!(&bytes[12..], &adler32(b"hello").to_be_bytes());
    }

    #[test]
    fn a_stream_over_one_block_marks_only_the_last_final() {
        let bytes = stored(&[7u8; 65_536]);
        assert_eq!(bytes[2], 0);
        assert_eq!(bytes[65_542], 1);
    }

    #[test]
    fn empty_data_still_produces_a_valid_stream() {
        let bytes = stored(b"");
        assert_eq!(bytes.len(), 11);
        assert_eq!(bytes[2], 1);
    }

    #[test]
    fn the_checksum_is_over_the_payload_not_the_wrapping() {
        assert_eq!(adler32(b""), 1);
        assert_eq!(adler32(b"hello"), 0x062C_0215);
    }
}
