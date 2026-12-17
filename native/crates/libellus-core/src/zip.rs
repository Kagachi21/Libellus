//! The one uncompressed ZIP writer for OPC packages.
//!
//! PPTX (FR-86) and DOCX (FR-95) are both OPC zip files. Two package writers
//! would disagree on entry names, timestamps or CRC handling, so the writer
//! lives here and both exporters call `pack`. Entries are stored, not deflated:
//! the media payloads are already compressed and the XML is small. A fixed DOS
//! timestamp keeps packages byte-identical for identical input, which matters
//! to the per-page identity claims the CLI makes.

use crate::error::{CoreError, CoreResult, ErrorCode};

const DOS_TIME: u16 = 0;
const DOS_DATE: u16 = 0x21;

struct Central {
    name: Vec<u8>,
    crc: u32,
    size: u32,
    offset: u32,
}

/// Packs named entries into a ZIP archive.
pub fn pack(entries: Vec<(String, Vec<u8>)>) -> CoreResult<Vec<u8>> {
    if entries.len() > u16::MAX as usize {
        return Err(CoreError::new(ErrorCode::TooLarge)
            .with_message("This package has more entries than a zip can address."));
    }

    let mut out = Vec::new();
    let mut central = Vec::with_capacity(entries.len());

    for (name, data) in entries {
        let offset = u32_len(out.len())?;
        let size = u32_len(data.len())?;
        let crc = crc32(&data);
        let name = name.into_bytes();
        let name_len = u16_len(name.len())?;

        push_u32(&mut out, 0x0403_4b50);
        push_u16(&mut out, 20);
        push_u16(&mut out, 0);
        push_u16(&mut out, 0);
        push_u16(&mut out, DOS_TIME);
        push_u16(&mut out, DOS_DATE);
        push_u32(&mut out, crc);
        push_u32(&mut out, size);
        push_u32(&mut out, size);
        push_u16(&mut out, name_len);
        push_u16(&mut out, 0);
        out.extend_from_slice(&name);
        out.extend_from_slice(&data);

        central.push(Central {
            name,
            crc,
            size,
            offset,
        });
    }

    let central_offset = u32_len(out.len())?;
    for entry in &central {
        let name_len = u16_len(entry.name.len())?;
        push_u32(&mut out, 0x0201_4b50);
        push_u16(&mut out, 20);
        push_u16(&mut out, 20);
        push_u16(&mut out, 0);
        push_u16(&mut out, 0);
        push_u16(&mut out, DOS_TIME);
        push_u16(&mut out, DOS_DATE);
        push_u32(&mut out, entry.crc);
        push_u32(&mut out, entry.size);
        push_u32(&mut out, entry.size);
        push_u16(&mut out, name_len);
        push_u16(&mut out, 0);
        push_u16(&mut out, 0);
        push_u16(&mut out, 0);
        push_u16(&mut out, 0);
        push_u32(&mut out, 0);
        push_u32(&mut out, entry.offset);
        out.extend_from_slice(&entry.name);
    }

    let central_size = u32_len(out.len().saturating_sub(central_offset as usize))?;
    let count = u16_len(central.len())?;

    push_u32(&mut out, 0x0605_4b50);
    push_u16(&mut out, 0);
    push_u16(&mut out, 0);
    push_u16(&mut out, count);
    push_u16(&mut out, count);
    push_u32(&mut out, central_size);
    push_u32(&mut out, central_offset);
    push_u16(&mut out, 0);

    Ok(out)
}

fn u32_len(value: usize) -> CoreResult<u32> {
    u32::try_from(value).map_err(|_| {
        CoreError::new(ErrorCode::TooLarge)
            .with_message("This package is too large for a zip archive.")
    })
}

fn u16_len(value: usize) -> CoreResult<u16> {
    u16::try_from(value).map_err(|_| {
        CoreError::new(ErrorCode::TooLarge)
            .with_message("This package has a name or entry count that is too large.")
    })
}

fn push_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for byte in data {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 == 0 {
                crc >> 1
            } else {
                (crc >> 1) ^ 0xedb8_8320
            };
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32_matches_the_zip_test_vector() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
    }

    #[test]
    fn a_one_entry_package_has_a_local_header_and_an_end_record() {
        let bytes = pack(vec![("a.txt".to_string(), b"abc".to_vec())]).expect("pack");
        assert_eq!(&bytes[0..4], &0x0403_4b50u32.to_le_bytes());
        let end = bytes.len() - 22;
        assert_eq!(&bytes[end..end + 4], &0x0605_4b50u32.to_le_bytes());
    }
}
