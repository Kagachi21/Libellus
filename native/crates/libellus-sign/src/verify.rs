//! Verifying a detached signature: does the digest match, and whose
//! certificate signed it.
//!
//! The answer is two facts, never a verdict about trust. There is no trust
//! store in this workspace, so "valid" is a word this module does not have.

use rsa::Pkcs1v15Sign;

use crate::der::{self, oid, Cursor};
use crate::pkcs7::{parse_signed_data, ParsedSigner};
use crate::x509::{parse_certificate, CertificateInfo};
use crate::{hex_upper, sha256, sha256_ranges, SignError};

/// What verification reports. `matches` is the digest comparison only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verification {
    /// The signature matches the signed ranges. This says nothing about
    /// whether the certificate is trusted.
    pub matches: bool,
    pub subject: String,
    pub serial_hex: String,
    /// From signed attributes when the signer wrote them; the caller supplies
    /// the `/M` date otherwise.
    pub signing_time: Option<String>,
    pub digest_algorithm: String,
    pub has_signed_attributes: bool,
}

/// Verifies a detached `SignedData` against the bytes it signs, given as the
/// slices that the `/ByteRange` excludes the hole from.
pub fn verify_detached(cms: &[u8], ranges: &[&[u8]]) -> Result<Verification, SignError> {
    let parsed = parse_signed_data(cms)?;
    let signer = parsed
        .signers
        .first()
        .ok_or_else(|| SignError::new("signature_malformed", "The SignedData carries no signer."))?;

    if signer.digest_oid != oid::SHA256 {
        return Err(SignError::new(
            "signature_unsupported_algorithm",
            "The signer's digest algorithm is not SHA-256.",
        ));
    }
    if signer.signature_algorithm_oid != oid::RSA_ENCRYPTION
        && signer.signature_algorithm_oid != oid::SHA256_WITH_RSA
    {
        return Err(SignError::new(
            "signature_unsupported_algorithm",
            "The signer's signature algorithm is not RSA PKCS#1 v1.5.",
        ));
    }

    let certificate = find_certificate(&parsed.certificates, signer)?;
    let content_digest = sha256_ranges(ranges);

    let (digest, signing_time, has_signed_attributes) = match &signer.signed_attributes {
        Some(attributes) => {
            let declared = attribute_value(attributes, oid::MESSAGE_DIGEST)?;
            if declared.as_deref() != Some(content_digest.as_slice()) {
                return Ok(Verification {
                    matches: false,
                    subject: certificate.subject_display,
                    serial_hex: hex_upper(&certificate.serial),
                    signing_time: attribute_time(attributes)?,
                    digest_algorithm: "sha256".to_string(),
                    has_signed_attributes: true,
                });
            }
            let attrs_der = der::encode_tlv(0x31, attributes);
            (
                sha256(&attrs_der),
                attribute_time(attributes)?,
                true,
            )
        }
        None => (content_digest, None, false),
    };

    let matches = certificate
        .public_key
        .verify(Pkcs1v15Sign::new::<sha2::Sha256>(), &digest, &signer.signature)
        .is_ok();

    Ok(Verification {
        matches,
        subject: certificate.subject_display,
        serial_hex: hex_upper(&certificate.serial),
        signing_time,
        digest_algorithm: "sha256".to_string(),
        has_signed_attributes,
    })
}

fn find_certificate(
    certificates: &[Vec<u8>],
    signer: &ParsedSigner,
) -> Result<CertificateInfo, SignError> {
    for candidate in certificates {
        let info = parse_certificate(candidate)?;
        if info.serial == signer.serial && info.issuer_der == signer.issuer_der {
            return Ok(info);
        }
    }
    Err(SignError::new(
        "certificate_not_found",
        "No certificate in the signature matches the signer's issuer and serial number.",
    ))
}

/// The first value of the attribute named by `wanted`, as raw content bytes.
fn attribute_value(attributes: &[u8], wanted: &[u8]) -> Result<Option<Vec<u8>>, SignError> {
    let mut cursor = Cursor::new(attributes);
    while !cursor.is_empty() {
        let attribute = cursor.expect(0x30)?;
        let mut fields = Cursor::new(attribute);
        let attribute_type = fields.expect(0x06)?;
        let values = fields.expect(0x31)?;
        if attribute_type != wanted {
            continue;
        }
        let mut value_cursor = Cursor::new(values);
        if value_cursor.is_empty() {
            return Ok(None);
        }
        let (_, value) = value_cursor.next()?;
        return Ok(Some(value.to_vec()));
    }
    Ok(None)
}

fn attribute_time(attributes: &[u8]) -> Result<Option<String>, SignError> {
    let mut cursor = Cursor::new(attributes);
    while !cursor.is_empty() {
        let attribute = cursor.expect(0x30)?;
        let mut fields = Cursor::new(attribute);
        let attribute_type = fields.expect(0x06)?;
        let values = fields.expect(0x31)?;
        if attribute_type != oid::SIGNING_TIME {
            continue;
        }
        let mut value_cursor = Cursor::new(values);
        if value_cursor.is_empty() {
            return Ok(None);
        }
        let (tag, value) = value_cursor.next()?;
        if tag != 0x17 && tag != 0x18 {
            return Ok(None);
        }
        return Ok(Some(String::from_utf8_lossy(value).into_owned()));
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::der::encode_small_integer;

    fn attributes_with(oid_value: &[u8], value: Vec<u8>) -> Vec<u8> {
        der::encode_sequence(&[
            der::encode_oid(oid_value),
            der::encode_set(&[value]),
        ])
    }

    #[test]
    fn an_attribute_value_is_read_back() {
        let attributes = attributes_with(oid::MESSAGE_DIGEST, der::encode_octet_string(&[9u8; 32]));
        let value = attribute_value(&attributes, oid::MESSAGE_DIGEST)
            .expect("read")
            .expect("present");
        assert_eq!(value, vec![9u8; 32]);
        assert!(attribute_value(&attributes, oid::SIGNING_TIME)
            .expect("read")
            .is_none());
    }

    #[test]
    fn a_signing_time_is_reported_as_its_der_string() {
        let attributes = attributes_with(
            oid::SIGNING_TIME,
            der::encode_tlv(0x17, b"261216120000Z"),
        );
        assert_eq!(
            attribute_time(&attributes).expect("read"),
            Some("261216120000Z".to_string())
        );
    }

    #[test]
    fn a_signed_data_without_a_signer_is_refused() {
        let signed_data = der::encode_sequence(&[
            encode_small_integer(1),
            der::encode_set(&[]),
            der::encode_sequence(&[der::encode_oid(oid::DATA)]),
            der::encode_tlv(0xa0, &[]),
            der::encode_set(&[]),
        ]);
        let cms = der::encode_sequence(&[
            der::encode_oid(oid::SIGNED_DATA),
            der::encode_explicit(0, &signed_data),
        ]);
        let error = verify_detached(&cms, &[b"content"]).err().expect("refused");
        assert_eq!(error.code, "signature_malformed");
    }
}
