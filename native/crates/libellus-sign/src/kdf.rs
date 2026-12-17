//! Key derivation for PKCS#12: PBKDF2 and the PKCS#12 KDF.
//!
//! PBKDF2 is implemented over `hmac` here rather than pulled from a second
//! crate, because the same HMAC helper also verifies the PKCS#12 MAC and
//! computes the legacy key derivation, and three small loops over one
//! primitive are easier to audit than three dependencies.

use hmac::{Hmac, Mac};
use sha1::Sha1;
use sha2::Sha256;

use crate::SignError;

type HmacSha1 = Hmac<Sha1>;
type HmacSha256 = Hmac<Sha256>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prf {
    Sha1,
    Sha256,
}

impl Prf {
    pub fn output_len(self) -> usize {
        match self {
            Self::Sha1 => 20,
            Self::Sha256 => 32,
        }
    }
}

pub fn sha1(data: &[u8]) -> [u8; 20] {
    use sha1::Digest;
    let mut hasher = Sha1::new();
    hasher.update(data);
    hasher.finalize().into()
}

pub fn sha1_parts(parts: &[&[u8]]) -> [u8; 20] {
    use sha1::Digest;
    let mut hasher = Sha1::new();
    for part in parts {
        hasher.update(part);
    }
    hasher.finalize().into()
}

pub fn sha256(data: &[u8]) -> [u8; 32] {
    use sha2::Digest;
    let mut hasher = Sha256::new();
    hasher.update(data);
    hasher.finalize().into()
}

pub fn sha384(data: &[u8]) -> [u8; 48] {
    use sha2::Digest;
    let mut hasher = sha2::Sha384::new();
    hasher.update(data);
    hasher.finalize().into()
}

pub fn sha512(data: &[u8]) -> [u8; 64] {
    use sha2::Digest;
    let mut hasher = sha2::Sha512::new();
    hasher.update(data);
    hasher.finalize().into()
}

pub fn hmac(prf: Prf, key: &[u8], data: &[u8]) -> Result<Vec<u8>, SignError> {
    let invalid = || SignError::new("pkcs12_invalid", "An HMAC key was rejected.");
    match prf {
        Prf::Sha1 => {
            let mut mac = HmacSha1::new_from_slice(key).map_err(|_| invalid())?;
            mac.update(data);
            Ok(mac.finalize().into_bytes().to_vec())
        }
        Prf::Sha256 => {
            let mut mac = HmacSha256::new_from_slice(key).map_err(|_| invalid())?;
            mac.update(data);
            Ok(mac.finalize().into_bytes().to_vec())
        }
    }
}

/// PBKDF2 (RFC 8018 §5.2) with HMAC-SHA1 or HMAC-SHA256.
pub fn pbkdf2(
    prf: Prf,
    password: &[u8],
    salt: &[u8],
    iterations: usize,
    out_len: usize,
) -> Result<Vec<u8>, SignError> {
    if iterations == 0 {
        return Err(SignError::new(
            "pkcs12_invalid",
            "PBKDF2 was asked for zero iterations.",
        ));
    }
    let h_len = prf.output_len();
    let blocks = out_len.div_ceil(h_len);
    let mut out = Vec::with_capacity(blocks * h_len);
    for block in 1..=blocks {
        let index = u32::try_from(block).map_err(|_| {
            SignError::new("pkcs12_invalid", "The derived key is too long.")
        })?;
        let mut input = Vec::with_capacity(salt.len() + 4);
        input.extend_from_slice(salt);
        input.extend_from_slice(&index.to_be_bytes());
        let mut u = hmac(prf, password, &input)?;
        let mut t = u.clone();
        for _ in 1..iterations {
            u = hmac(prf, password, &u)?;
            for (slot, byte) in t.iter_mut().zip(u.iter()) {
                *slot ^= *byte;
            }
        }
        out.extend_from_slice(&t);
    }
    out.truncate(out_len);
    Ok(out)
}

/// The PKCS#12 key derivation function (RFC 7292 Appendix B.2) with SHA-1.
///
/// `id` is 1 for encryption keys, 2 for IVs and 3 for MAC keys.
pub fn pkcs12_kdf(
    id: u8,
    password: &str,
    salt: &[u8],
    iterations: usize,
    out_len: usize,
) -> Result<Vec<u8>, SignError> {
    const V: usize = 64;
    const U: usize = 20;
    if iterations == 0 {
        return Err(SignError::new(
            "pkcs12_invalid",
            "The PKCS#12 key derivation was asked for zero iterations.",
        ));
    }
    if out_len == 0 {
        return Ok(Vec::new());
    }

    let d = vec![id; V];

    // S: the salt repeated to a multiple of V bytes.
    let s = repeat_to_multiple(salt, V);
    // P: the password as a BMPString with its terminator, repeated to a
    // multiple of V bytes. An empty password contributes no bytes.
    let mut password_bytes: Vec<u8> = Vec::new();
    if !password.is_empty() {
        for unit in password.encode_utf16() {
            password_bytes.extend_from_slice(&unit.to_be_bytes());
        }
        password_bytes.extend_from_slice(&[0, 0]);
    }
    let p = repeat_to_multiple(&password_bytes, V);

    let mut i_buf = Vec::with_capacity(s.len() + p.len());
    i_buf.extend_from_slice(&s);
    i_buf.extend_from_slice(&p);

    let chunks = out_len.div_ceil(U);
    let mut out = Vec::with_capacity(chunks * U);
    for _ in 0..chunks {
        let mut a = sha1_parts(&[&d, &i_buf]);
        for _ in 1..iterations {
            a = sha1(&a);
        }
        out.extend_from_slice(&a);

        let mut b = Vec::with_capacity(V);
        while b.len() < V {
            b.extend_from_slice(&a);
        }
        b.truncate(V);

        for chunk in i_buf.chunks_mut(V) {
            let mut carry: u16 = 1;
            for index in (0..V).rev() {
                let sum = u16::from(chunk[index]) + u16::from(b[index]) + carry;
                chunk[index] = (sum & 0xff) as u8;
                carry = sum >> 8;
            }
        }
    }
    out.truncate(out_len);
    Ok(out)
}

fn repeat_to_multiple(data: &[u8], multiple: usize) -> Vec<u8> {
    if data.is_empty() || multiple == 0 {
        return Vec::new();
    }
    let target = data.len().div_ceil(multiple) * multiple;
    let mut out = Vec::with_capacity(target);
    while out.len() < target {
        out.extend_from_slice(data);
    }
    out.truncate(target);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(bytes: &[u8]) -> String {
        crate::hex_lower(bytes)
    }

    #[test]
    fn pbkdf2_hmac_sha1_matches_the_rfc_6070_vectors() {
        let one = pbkdf2(Prf::Sha1, b"password", b"salt", 1, 20).expect("derived");
        assert_eq!(hex(&one), "0c60c80f961f0e71f3a9b524af6012062fe037a6");
        let two = pbkdf2(Prf::Sha1, b"password", b"salt", 2, 20).expect("derived");
        assert_eq!(hex(&two), "ea6c014dc72d6f8ccd1ed92ace1d41f0d8de8957");
    }

    #[test]
    fn pbkdf2_hmac_sha256_matches_the_rfc_7914_vector() {
        // RFC 7914 §11: P="passwd", S="salt", c=1, dkLen=64.
        let derived = pbkdf2(Prf::Sha256, b"passwd", b"salt", 1, 64).expect("derived");
        assert_eq!(
            hex(&derived),
            "55ac046e56e3089fec1691c22544b605f94185216dde0465e68b9d57c20dacbc\
             49ca9cccf179b645991664b39d77ef317c71b845b1e30bd509112041d3a19783"
        );
    }

    #[test]
    fn pbkdf2_refuses_zero_iterations() {
        let error = pbkdf2(Prf::Sha256, b"p", b"s", 0, 16).err().expect("refused");
        assert_eq!(error.code, "pkcs12_invalid");
    }

    #[test]
    fn the_pkcs12_kdf_separates_ids_and_honours_length() {
        let key = pkcs12_kdf(1, "secret", b"salt", 3, 24).expect("key");
        let iv = pkcs12_kdf(2, "secret", b"salt", 3, 8).expect("iv");
        let mac = pkcs12_kdf(3, "secret", b"salt", 3, 20).expect("mac");
        assert_eq!(key.len(), 24);
        assert_eq!(iv.len(), 8);
        assert_eq!(mac.len(), 20);
        assert_ne!(&key[..8], &iv[..]);
        assert_ne!(&key[..20], &mac[..]);
        let longer = pkcs12_kdf(1, "secret", b"salt", 4, 24).expect("key");
        assert_ne!(key, longer);
        assert_eq!(key, pkcs12_kdf(1, "secret", b"salt", 3, 24).expect("same input"));
    }

    #[test]
    fn an_empty_password_and_empty_salt_still_derive() {
        let derived = pkcs12_kdf(3, "", &[], 1, 20).expect("derived");
        assert_eq!(derived.len(), 20);
        let empty = pkcs12_kdf(3, "", &[], 1, 0).expect("empty");
        assert!(empty.is_empty());
    }
}
