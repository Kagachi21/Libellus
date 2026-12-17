//! Certificates from the Windows certificate store, for signing.
//!
//! Listing reads the Personal ("MY") store of the current user and of the
//! local machine. Signing uses the certificate's private key where it lives:
//! the key is not exported, so a non-exportable key can sign. The CryptoAPI
//! calls live in [`windows`] on Windows only; on every other target the two
//! functions return an error that says the store is Windows-only.
//!
//! Nothing here evaluates trust. A certificate listed by this crate is one
//! the store holds; whether a reader should trust it is the reader's question,
//! the same answer [`libellus_sign::SIGN_LIMITATION`] gives for PKCS#12 files.

#![cfg_attr(windows, allow(unsafe_code))]

use libellus_sign::SignError;

pub const CERTSTORE_LIMITATION: &str = "Certificates are read from the Windows certificate stores CurrentUser\\Personal and LocalMachine\\Personal. Signing uses the certificate's private key in place through the Windows key provider; the key is never exported. A key that needs an interactive PIN or consent prompt is refused, because this build requests silent access only. The store's own trust settings are not evaluated.";

/// One certificate as the store reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreCertificate {
    /// `CurrentUser` or `LocalMachine`.
    pub store: String,
    /// SHA-1 thumbprint, uppercase hex (40 characters).
    pub thumbprint: String,
    /// The subject's simple display name.
    pub subject: String,
    /// The store's friendly name when it has one, otherwise empty.
    pub friendly_name: String,
    /// True when a private key can be acquired silently for this certificate.
    pub has_private_key: bool,
}

impl StoreCertificate {
    /// A short one-line label for a picker.
    pub fn label(&self) -> String {
        let short: String = self.thumbprint.chars().take(12).collect();
        let name = if self.friendly_name.is_empty() {
            self.subject.clone()
        } else {
            format!("{} ({})", self.friendly_name, self.subject)
        };
        let key = if self.has_private_key {
            ""
        } else {
            " — no private key"
        };
        format!("{name} [{short}]{key}")
    }
}

#[cfg(windows)]
mod windows;

/// Lists the certificates in the current user's and the machine's Personal
/// store. A store the current user may not open is skipped, not an error.
#[cfg(windows)]
pub fn list_certificates() -> Result<Vec<StoreCertificate>, String> {
    windows::list()
}

#[cfg(not(windows))]
pub fn list_certificates() -> Result<Vec<StoreCertificate>, String> {
    Err("The Windows certificate store is only available on Windows.".to_string())
}

/// Builds a signer that signs with the private key of the certificate whose
/// SHA-1 thumbprint is given (hex, case-insensitive, colons allowed). The
/// current user's store is searched first, then the machine's.
#[cfg(windows)]
pub fn signer(thumbprint: &str) -> Result<libellus_sign::Signer, String> {
    let bytes = parse_thumbprint(thumbprint)?;
    let certificate_der = windows::find_certificate(&bytes)?;
    libellus_sign::Signer::from_certificate_and_digest_signer(&certificate_der, move |digest| {
        windows::sign_digest(&bytes, digest)
    })
    .map_err(|error| error.message)
}

#[cfg(not(windows))]
pub fn signer(_thumbprint: &str) -> Result<libellus_sign::Signer, String> {
    Err("The Windows certificate store is only available on Windows.".to_string())
}

/// Parses 40 hex digits into the 20-byte SHA-1 thumbprint.
pub fn parse_thumbprint(text: &str) -> Result<[u8; 20], String> {
    let cleaned: String = text
        .chars()
        .filter(|ch| !ch.is_whitespace() && *ch != ':')
        .collect();
    if cleaned.len() != 40 || !cleaned.chars().all(|ch| ch.is_ascii_hexdigit()) {
        return Err("A certificate thumbprint is 40 hexadecimal digits.".to_string());
    }
    let mut out = [0u8; 20];
    for (index, slot) in out.iter_mut().enumerate() {
        *slot = u8::from_str_radix(&cleaned[index * 2..index * 2 + 2], 16)
            .map_err(|_| "A certificate thumbprint is 40 hexadecimal digits.".to_string())?;
    }
    Ok(out)
}

/// Uppercase hex, the form a thumbprint is displayed in.
pub fn hex_upper(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(DIGITS[(byte >> 4) as usize] as char);
        out.push(DIGITS[(byte & 0x0f) as usize] as char);
    }
    out
}

/// Turns a platform error code into the message the signer carries. Shared by
/// the Windows module so the code stays in one place.
#[cfg(windows)]
pub(crate) fn signing_error(code: &'static str, message: String) -> SignError {
    SignError::new(code, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thumbprint_is_forty_hex_digits_with_optional_colons() {
        let parsed = parse_thumbprint("0A:1b:2C:3d:4E:5f:60:71:82:93:a4:b5:c6:d7:e8:f9:0a:1b:2c:3d").expect("thumbprint");
        assert_eq!(parsed[0], 0x0A);
        assert_eq!(parsed[1], 0x1B);
        assert_eq!(parsed[19], 0x3D);
        assert!(parse_thumbprint("1234").is_err());
        assert!(parse_thumbprint(&"z".repeat(40)).is_err());
    }

    #[test]
    fn a_label_names_the_subject_and_flags_a_missing_key() {
        let certificate = StoreCertificate {
            store: "CurrentUser".to_string(),
            thumbprint: "ABCDEF0123456789ABCDEF0123456789ABCDEF01".to_string(),
            subject: "Ada Lovelace".to_string(),
            friendly_name: "Signing".to_string(),
            has_private_key: false,
        };
        let label = certificate.label();
        assert!(label.contains("Signing (Ada Lovelace)"), "{label}");
        assert!(label.contains("ABCDEF012345"), "{label}");
        assert!(label.contains("no private key"), "{label}");
    }

    #[cfg(windows)]
    #[test]
    fn the_personal_store_can_be_enumerated_and_an_unknown_thumbprint_is_refused() {
        let listed = list_certificates().expect("the store opens");
        for certificate in &listed {
            assert_eq!(certificate.thumbprint.len(), 40);
            assert!(certificate.thumbprint.chars().all(|ch| ch.is_ascii_hexdigit()));
        }
        let error = signer("0000000000000000000000000000000000000000")
            .err()
            .expect("no such certificate");
        assert!(error.contains("thumbprint"), "{error}");
    }
}
