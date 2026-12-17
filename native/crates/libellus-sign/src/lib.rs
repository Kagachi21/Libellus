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

/// A parsed PKCS#12 signer: one certificate and its RSA private key.
#[derive(Clone)]
pub struct Signer {
    pub(crate) certificate_der: Vec<u8>,
    /// The issuer Name as its full DER TLV, for the CMS signer id.
    pub(crate) issuer_der: Vec<u8>,
    /// The serial INTEGER's content bytes.
    pub(crate) serial: Vec<u8>,
    pub(crate) subject: String,
    pub(crate) private_key: RsaPrivateKey,
}

impl Signer {
    /// Opens a PKCS#12 file with `password`.
    pub fn from_pkcs12(bytes: &[u8], password: &str) -> Result<Self, SignError> {
        pkcs12::open(bytes, password)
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
        let signature = self
            .private_key
            .sign(rsa::Pkcs1v15Sign::new::<sha2::Sha256>(), &digest)
            .map_err(|error| {
                SignError::new(
                    "signing_failed",
                    format!("The private key could not sign the digest: {error}"),
                )
            })?;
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
