//! Detached PKCS#7 signatures over a PKCS#12 signer — FR-105.
//!
//! Three jobs, three modules:
//!
//! - [`pkcs12`] opens a PKCS#12 file with a password, verifies its MAC, and
//!   yields the signer's certificate and RSA private key. PBES2
//!   (PBKDF2-HMAC-SHA1/SHA256 + AES-CBC) and the legacy
//!   `pbeWithSHAAnd3-KeyTripleDES-CBC` are supported; RC2-encrypted bags are
//!   refused by name rather than guessed at.
//! - [`pkcs7`] builds a detached CMS `SignedData` over SHA-256 with
//!   `rsaEncryption`: no `eContent`, no signed attributes, the signer's
//!   certificate carried in the `certificates` set.
//! - [`verify`] parses a detached `SignedData` back, finds the signer's
//!   certificate, and answers two questions only: does the digest match the
//!   signed ranges, and whose certificate signed it. Trust is a third question
//!   that needs a trust store, and this crate ships none, so it never answers
//!   "valid".
//!
//! The ASN.1 reader and writer in [`der`] are the crate's own; the block
//! ciphers, hashes and the RSA operation come from RustCrypto primitives.
//! The one place to correct an API mismatch is the primitive calls in
//! [`kdf`], [`cipher`], [`pkcs12`], [`pkcs7`] and [`verify`].
//!
//! # What this crate does not do
//!
//! No network, no clock, no trust store, no private-key export, no non-RSA
//! key, no ECDSA, no signed attributes on output, no RC2, no encryption.

#![forbid(unsafe_code)]

pub mod cipher;
pub mod der;
pub mod kdf;
pub mod pkcs12;
pub mod pkcs7;
pub mod verify;
pub mod x509;

use std::sync::Arc;

use rsa::RsaPrivateKey;

pub use pkcs7::build_detached;
pub use verify::{verify_detached, Verification};

/// The one honest statement about what a certificate signature here proves.
pub const SIGN_LIMITATION: &str = "The signature is a detached PKCS#7 SignedData over SHA-256 with RSA PKCS#1 v1.5, placed in a /Sig field whose /ByteRange covers every byte except the signature hole. Verification answers whether the digest matches the signed bytes and which certificate signed it; it does not say the certificate is trusted, because no trust store is bundled. PKCS#12 files encrypted with RC2 and keys that are not RSA are refused rather than converted.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignError {
    /// A stable machine code, carried into the core error's detail.
    pub code: &'static str,
    pub message: String,
}

impl SignError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for SignError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{} ({})", self.message, self.code)
    }
}

impl std::error::Error for SignError {}

/// Where the signing key lives.
///
/// A PKCS#12 file yields the RSA key itself. A key held by a platform store,
/// such as the Windows certificate store, is used in place: the signer never
/// sees the private key, only a function that signs a digest with it. That is
/// what lets a non-exportable key sign.
#[derive(Clone)]
pub(crate) enum KeyMaterial {
    Rsa(RsaPrivateKey),
    External(Arc<dyn Fn(&[u8]) -> Result<Vec<u8>, SignError> + Send + Sync>),
}

/// A signer: one certificate and the key that signs for it.
#[derive(Clone)]
pub struct Signer {
    pub(crate) certificate_der: Vec<u8>,
    /// The issuer Name as its full DER TLV, for the CMS signer id.
    pub(crate) issuer_der: Vec<u8>,
    /// The serial INTEGER's content bytes.
    pub(crate) serial: Vec<u8>,
    pub(crate) subject: String,
    pub(crate) key: KeyMaterial,
}

impl Signer {
    /// Opens a PKCS#12 file with `password`.
    pub fn from_pkcs12(bytes: &[u8], password: &str) -> Result<Self, SignError> {
        pkcs12::open(bytes, password)
    }

    /// Builds a signer from a certificate's DER and a function that signs a
    /// 32-byte SHA-256 digest with the certificate's RSA private key
    /// (PKCS#1 v1.5). The key stays where it is: nothing is exported.
    pub fn from_certificate_and_digest_signer<F>(
        certificate_der: &[u8],
        sign: F,
    ) -> Result<Self, SignError>
    where
        F: Fn(&[u8]) -> Result<Vec<u8>, SignError> + Send + Sync + 'static,
    {
        let certificate = x509::parse_certificate(certificate_der)?;
        Ok(Self {
            certificate_der: certificate_der.to_vec(),
            issuer_der: certificate.issuer_der,
            serial: certificate.serial,
            subject: certificate.subject_display,
            key: KeyMaterial::External(Arc::new(sign)),
        })
    }

    pub fn subject(&self) -> &str {
        &self.subject
    }

    pub fn serial_hex(&self) -> String {
        hex_upper(&self.serial)
    }

    /// Signs the concatenation of `ranges` and returns a detached CMS
    /// `SignedData` carrying this signer's certificate.
    pub fn sign_ranges(&self, ranges: &[&[u8]]) -> Result<Vec<u8>, SignError> {
        let digest = sha256_ranges(ranges);
        let signature = match &self.key {
            KeyMaterial::Rsa(private_key) => private_key
                .sign(rsa::Pkcs1v15Sign::new::<sha2::Sha256>(), &digest)
                .map_err(|error| {
                    SignError::new(
                        "signing_failed",
                        format!("The private key could not sign the digest: {error}"),
                    )
                })?,
            KeyMaterial::External(sign) => sign(&digest)?,
        };
        build_detached(
            &self.certificate_der,
            &self.issuer_der,
            &self.serial,
            &signature,
        )
    }
}

/// SHA-256 over one slice.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    kdf::sha256(data)
}

/// SHA-256 over several slices without joining them first.
pub fn sha256_ranges(ranges: &[&[u8]]) -> [u8; 32] {
    use sha2::Digest;
    let mut hasher = sha2::Sha256::new();
    for range in ranges {
        hasher.update(range);
    }
    hasher.finalize().into()
}

/// Lowercase hex, as a byte slice to a string.
pub fn hex_lower(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(DIGITS[(byte >> 4) as usize] as char);
        out.push(DIGITS[(byte & 0x0f) as usize] as char);
    }
    out
}

/// Uppercase hex, the form `/Contents` uses.
pub fn hex_upper(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(DIGITS[(byte >> 4) as usize] as char);
        out.push(DIGITS[(byte & 0x0f) as usize] as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// A self-contained certificate DER carrying an RSA public key, enough
    /// for the signer to read the subject, issuer and serial.
    fn test_certificate_der() -> Vec<u8> {
        let mut modulus = vec![0x00u8, 0x80];
        modulus.extend(1..=255u8);
        let public_key = der::encode_sequence(&[
            der::encode_integer_content(&modulus),
            der::encode_integer_content(&[0x01, 0x00, 0x01]),
        ]);
        let spki = der::encode_sequence(&[
            der::encode_sequence(&[
                der::encode_oid(der::oid::RSA_ENCRYPTION),
                der::encode_null(),
            ]),
            der::encode_tlv(0x03, &[&[0u8][..], &public_key[..]].concat()),
        ]);
        let name = der::encode_sequence(&[der::encode_set(&[der::encode_sequence(&[
            der::encode_oid(der::oid::COMMON_NAME),
            der::encode_tlv(0x0c, b"Store Test"),
        ])])]);
        let algorithm = der::encode_sequence(&[
            der::encode_oid(der::oid::SHA256_WITH_RSA),
            der::encode_null(),
        ]);
        let validity = der::encode_sequence(&[
            der::encode_tlv(0x17, b"240101000000Z"),
            der::encode_tlv(0x17, b"340101000000Z"),
        ]);
        let tbs = der::encode_sequence(&[
            der::encode_explicit(0, &der::encode_small_integer(2)),
            der::encode_small_integer(1),
            algorithm.clone(),
            name.clone(),
            validity,
            name,
            spki,
        ]);
        der::encode_sequence(&[tbs, algorithm, der::encode_tlv(0x03, &[0u8, 0xAB])])
    }

    #[test]
    fn an_external_digest_signer_receives_the_digest_and_its_signature_is_embedded() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen_in = Arc::clone(&seen);
        let certificate = test_certificate_der();
        let signer = Signer::from_certificate_and_digest_signer(&certificate, move |digest| {
            seen_in.lock().expect("lock").extend_from_slice(digest);
            Ok(vec![0xAB; 64])
        })
        .expect("signer");
        assert_eq!(signer.subject(), "Store Test");

        let ranges: &[&[u8]] = &[b"hello", b" world"];
        let cms = signer.sign_ranges(ranges).expect("signed");
        assert_eq!(
            seen.lock().expect("lock").as_slice(),
            &sha256_ranges(ranges)[..]
        );
        assert!(cms
            .windows(64)
            .any(|window| window.iter().all(|&byte| byte == 0xAB)));
    }

    #[test]
    fn an_external_signer_surfaces_the_refusal_of_its_key() {
        let certificate = test_certificate_der();
        let signer = Signer::from_certificate_and_digest_signer(&certificate, |_| {
            Err(SignError::new("key_locked", "The key is locked."))
        })
        .expect("signer");
        let error = signer.sign_ranges(&[b"x"]).expect_err("refused");
        assert_eq!(error.code, "key_locked");
    }
}
