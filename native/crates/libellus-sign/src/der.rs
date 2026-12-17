//! Minimal DER reading and writing for the structures this crate touches.
//!
//! Definite lengths only, single-byte tags only. That is enough for PKCS#12,
//! X.509 and CMS, all of which use low-tag-number DER.

use crate::SignError;

fn truncated() -> SignError {
    SignError::new("asn1_truncated", "The DER structure ends before its length says.")
}

fn malformed(reason: &str) -> SignError {
    SignError::new("asn1_malformed", reason)
}

/// Object identifiers as DER content bytes (without tag or length).
pub mod oid {
    pub const DATA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x07, 0x01];
    pub const SIGNED_DATA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x07, 0x02];
    pub const ENCRYPTED_DATA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x07, 0x06];
    pub const SHA1: &[u8] = &[0x2b, 0x0e, 0x03, 0x02, 0x1a];
    pub const SHA256: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01];
    pub const RSA_ENCRYPTION: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01];
    pub const SHA256_WITH_RSA: &[u8] =
        &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0b];
    pub const PBES2: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x05, 0x0d];
    pub const PBKDF2: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x05, 0x0c];
    pub const HMAC_WITH_SHA1: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x02, 0x07];
    pub const HMAC_WITH_SHA256: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x02, 0x09];
    pub const AES128_CBC: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, 0x02];
    pub const AES192_CBC: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, 0x16];
    pub const AES256_CBC: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, 0x2a];
    pub const PBE_SHA1_3DES: &[u8] =
        &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x0c, 0x01, 0x03];
    pub const PBE_SHA1_RC2_40: &[u8] =
        &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x0c, 0x01, 0x06];
    pub const PBE_SHA1_RC2_128: &[u8] =
        &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x0c, 0x01, 0x05];
    pub const CERT_BAG: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x0c, 0x0a, 0x01, 0x03];
    pub const PKCS8_SHROUDED_KEY_BAG: &[u8] =
        &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x0c, 0x0a, 0x01, 0x02];
    pub const KEY_BAG: &[u8] =
        &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x0c, 0x0a, 0x01, 0x01];
    pub const X509_CERTIFICATE: &[u8] =
        &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x09, 0x16, 0x01];
    pub const MESSAGE_DIGEST: &[u8] =
        &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x09, 0x04];
    pub const SIGNING_TIME: &[u8] =
        &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x09, 0x05];
    pub const COMMON_NAME: &[u8] = &[0x55, 0x04, 0x03];
}

/// Reads one TLV: tag, content, and the bytes that follow it.
pub fn read_tlv(input: &[u8]) -> Result<(u8, &[u8], &[u8]), SignError> {
    let tag = *input.first().ok_or_else(truncated)?;
    let length_bytes = input.get(1..).ok_or_else(truncated)?;
    let (length, used) = read_length(length_bytes)?;
    let start = 1 + used;
    let end = start.checked_add(length).ok_or_else(truncated)?;
    if input.len() < end {
        return Err(truncated());
    }
    Ok((tag, &input[start..end], &input[end..]))
}

fn read_length(bytes: &[u8]) -> Result<(usize, usize), SignError> {
    let first = *bytes.first().ok_or_else(truncated)?;
    if first < 0x80 {
        return Ok((first as usize, 1));
    }
    let count = (first & 0x7f) as usize;
    if count == 0 {
        return Err(malformed("indefinite length is not DER"));
    }
    if count > 4 {
        return Err(malformed("a length field wider than four bytes"));
    }
    if bytes.len() < 1 + count {
        return Err(truncated());
    }
    let mut length = 0usize;
    for byte in &bytes[1..1 + count] {
        length = (length << 8) | usize::from(*byte);
    }
    Ok((length, 1 + count))
}

/// A cursor over a DER content slice.
pub struct Cursor<'a> {
    data: &'a [u8],
}

impl<'a> Cursor<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data }
    }

    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    pub fn peek_tag(&self) -> Option<u8> {
        self.data.first().copied()
    }

    /// The next TLV as `(tag, content)`.
    pub fn next(&mut self) -> Result<(u8, &'a [u8]), SignError> {
        let (tag, content, rest) = read_tlv(self.data)?;
        self.data = rest;
        Ok((tag, content))
    }

    /// The next TLV, which must carry `tag`.
    pub fn expect(&mut self, tag: u8) -> Result<&'a [u8], SignError> {
        let (found, content) = self.next()?;
        if found != tag {
            return Err(malformed(&format!(
                "expected tag 0x{tag:02x} and found 0x{found:02x}"
            )));
        }
        Ok(content)
    }

    /// The next TLV as its full DER encoding, for values that are kept or
    /// re-hashed verbatim (issuer names, certificates).
    pub fn next_raw(&mut self) -> Result<(u8, &'a [u8]), SignError> {
        let rest_before = self.data;
        let (tag, content, rest) = read_tlv(self.data)?;
        let consumed = rest_before.len() - rest.len();
        self.data = rest;
        Ok((tag, &rest_before[..consumed]))
    }

    /// Refuses trailing bytes.
    pub fn finish(self) -> Result<(), SignError> {
        if self.data.is_empty() {
            Ok(())
        } else {
            Err(malformed("trailing bytes after the DER value"))
        }
    }
}

/// Parses a DER INTEGER's content as a non-negative `usize` (small values
/// only: version numbers, iteration counts).
pub fn integer_to_usize(content: &[u8]) -> Result<usize, SignError> {
    if content.is_empty() || content.len() > 8 {
        return Err(malformed("an INTEGER outside the range this reader accepts"));
    }
    if content[0] & 0x80 != 0 {
        return Err(malformed("a negative INTEGER where a count was expected"));
    }
    let mut value = 0usize;
    for byte in content {
        value = (value << 8) | usize::from(*byte);
    }
    Ok(value)
}

pub fn encode_tlv(tag: u8, content: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(content.len() + 6);
    out.push(tag);
    let length = content.len();
    if length < 0x80 {
        out.push(length as u8);
    } else {
        let bytes = length.to_be_bytes();
        let skip = bytes.iter().take_while(|byte| **byte == 0).count();
        let count = bytes.len() - skip;
        out.push(0x80 | count as u8);
        out.extend_from_slice(&bytes[skip..]);
    }
    out.extend_from_slice(content);
    out
}

pub fn encode_sequence(parts: &[Vec<u8>]) -> Vec<u8> {
    let mut content = Vec::new();
    for part in parts {
        content.extend_from_slice(part);
    }
    encode_tlv(0x30, &content)
}

pub fn encode_set(parts: &[Vec<u8>]) -> Vec<u8> {
    let mut content = Vec::new();
    for part in parts {
        content.extend_from_slice(part);
    }
    encode_tlv(0x31, &content)
}

pub fn encode_oid(value: &[u8]) -> Vec<u8> {
    encode_tlv(0x06, value)
}

pub fn encode_null() -> Vec<u8> {
    vec![0x05, 0x00]
}

pub fn encode_octet_string(bytes: &[u8]) -> Vec<u8> {
    encode_tlv(0x04, bytes)
}

pub fn encode_integer_content(content: &[u8]) -> Vec<u8> {
    encode_tlv(0x02, content)
}

pub fn encode_small_integer(value: usize) -> Vec<u8> {
    let bytes = value.to_be_bytes();
    let skip = bytes.iter().take_while(|byte| **byte == 0).count();
    let start = skip.min(bytes.len() - 1);
    let content = &bytes[start..];
    if content[0] & 0x80 != 0 {
        let mut padded = vec![0u8];
        padded.extend_from_slice(content);
        return encode_tlv(0x02, &padded);
    }
    encode_tlv(0x02, content)
}

/// Context-specific constructed tag `[number] EXPLICIT`.
pub fn encode_explicit(number: u8, content: &[u8]) -> Vec<u8> {
    encode_tlv(0xa0 | (number & 0x1f), content)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_sequence_round_trips() {
        let encoded = encode_sequence(&[encode_small_integer(1), encode_octet_string(b"abc")]);
        assert_eq!(encoded[0], 0x30);
        let (tag, content, rest) = read_tlv(&encoded).expect("outer sequence");
        assert_eq!(tag, 0x30);
        assert!(rest.is_empty());
        let mut inner = Cursor::new(content);
        assert_eq!(inner.expect(0x02).expect("integer"), &[1]);
        assert_eq!(inner.expect(0x04).expect("octets"), b"abc");
        assert!(inner.is_empty());
    }

    #[test]
    fn a_long_length_uses_the_long_form() {
        let content = vec![0u8; 200];
        let encoded = encode_octet_string(&content);
        assert_eq!(&encoded[..3], &[0x04, 0x81, 0xc8]);
        let (tag, value, rest) = read_tlv(&encoded).expect("reads back");
        assert_eq!(tag, 0x04);
        assert_eq!(value.len(), 200);
        assert!(rest.is_empty());
    }

    #[test]
    fn trailing_bytes_are_refused() {
        let encoded = encode_small_integer(1);
        let mut with_tail = encoded.clone();
        with_tail.push(0x05);
        let mut cursor = Cursor::new(&with_tail);
        cursor.next().expect("first");
        assert!(cursor.finish().is_err());
    }

    #[test]
    fn truncated_input_is_refused() {
        let encoded = encode_octet_string(b"abcd");
        assert!(read_tlv(&encoded[..encoded.len() - 1]).is_err());
        assert!(read_tlv(&[]).is_err());
    }
}
