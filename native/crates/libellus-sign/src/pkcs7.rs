//! Detached CMS `SignedData`: building and parsing.
//!
//! What [`build_detached`] emits is deliberately minimal: version 1, SHA-256
//! as the only digest algorithm, no `eContent` (the signature is detached),
//! no signed attributes, the signer's certificate in the `certificates` set,
//! and an RSA PKCS#1 v1.5 signature over the content digest. That is the shape
//! `/SubFilter /adbe.pkcs7.detached` names.
//!
//! The parser accepts what the builder emits and also signed attributes, so a
//! signature produced by another product can be checked. It refuses attached
//! content and subject-key-identifier signer ids by name.

use crate::der::{self, oid, Cursor};
use crate::SignError;

fn malformed(message: &str) -> SignError {
    SignError::new("signature_malformed", message)
}

fn algorithm_identifier(algorithm: &[u8], with_null: bool) -> Vec<u8> {
    let parts = if with_null {
        vec![der::encode_oid(algorithm), der::encode_null()]
    } else {
        vec![der::encode_oid(algorithm)]
    };
    der::encode_sequence(&parts)
}

/// Builds a detached `SignedData` over SHA-256 carrying one certificate.
///
/// `issuer_der` is the issuer Name as its full DER TLV and `serial` is the
/// serial INTEGER's content bytes, both copied from the signer's certificate.
pub fn build_detached(
    certificate_der: &[u8],
    issuer_der: &[u8],
    serial: &[u8],
    signature: &[u8],
) -> Result<Vec<u8>, SignError> {
    let digest_algorithms = der::encode_set(&[algorithm_identifier(oid::SHA256, false)]);
    let encap_content_info = der::encode_sequence(&[der::encode_oid(oid::DATA)]);
    let certificates = der::encode_tlv(0xa0, certificate_der);
    let signer_id = der::encode_sequence(&[
        issuer_der.to_vec(),
        der::encode_integer_content(serial),
    ]);
    let signer_info = der::encode_sequence(&[
        der::encode_small_integer(1),
        signer_id,
        algorithm_identifier(oid::SHA256, false),
        algorithm_identifier(oid::RSA_ENCRYPTION, true),
        der::encode_octet_string(signature),
    ]);
    let signer_infos = der::encode_set(&[signer_info]);
    let signed_data = der::encode_sequence(&[
        der::encode_small_integer(1),
        digest_algorithms,
        encap_content_info,
        certificates,
        signer_infos,
    ]);
    Ok(der::encode_sequence(&[
        der::encode_oid(oid::SIGNED_DATA),
        der::encode_explicit(0, &signed_data),
    ]))
}

/// What the parser found in a detached `SignedData`.
pub(crate) struct ParsedSignedData {
    pub certificates: Vec<Vec<u8>>,
    pub signers: Vec<ParsedSigner>,
}

pub(crate) struct ParsedSigner {
    pub issuer_der: Vec<u8>,
    pub serial: Vec<u8>,
    pub digest_oid: Vec<u8>,
    pub signature_algorithm_oid: Vec<u8>,
    pub signature: Vec<u8>,
    /// The concatenated `Attribute` values of `[0] IMPLICIT signedAttrs`.
    pub signed_attributes: Option<Vec<u8>>,
}

pub(crate) fn parse_signed_data(cms: &[u8]) -> Result<ParsedSignedData, SignError> {
    let (tag, content, rest) = der::read_tlv(cms)?;
    if tag != 0x30 || !rest.is_empty() {
        return Err(malformed("The signature is not one DER sequence."));
    }
    let mut content_info = Cursor::new(content);
    let content_type = content_info.expect(0x06)?;
    if content_type != oid::SIGNED_DATA {
        return Err(malformed("The signature is not a CMS SignedData."));
    }
    let wrapper = content_info.expect(0xa0)?;
    let (signed_tag, signed_content, _) = der::read_tlv(wrapper)?;
    if signed_tag != 0x30 {
        return Err(malformed("The SignedData is not a sequence."));
    }

    let mut fields = Cursor::new(signed_content);
    let _version = fields.expect(0x02)?;
    let digest_set = fields.expect(0x31)?;
    let mut digest_algorithms = Cursor::new(digest_set);
    while !digest_algorithms.is_empty() {
        let algorithm = digest_algorithms.expect(0x30)?;
        let mut algorithm_fields = Cursor::new(algorithm);
        let _ = algorithm_fields.expect(0x06)?;
    }
    let encap_content_info = fields.expect(0x30)?;
    let mut encap = Cursor::new(encap_content_info);
    let _e_type = encap.expect(0x06)?;
    if !encap.is_empty() {
        return Err(SignError::new(
            "signature_attached",
            "The signature carries its own content; a detached signature is required.",
        ));
    }

    let mut certificates: Vec<Vec<u8>> = Vec::new();
    let mut signers: Vec<ParsedSigner> = Vec::new();
    while !fields.is_empty() {
        match fields.peek_tag() {
            Some(0xa0) => {
                let certs = fields.expect(0xa0)?;
                let mut cursor = Cursor::new(certs);
                while !cursor.is_empty() {
                    let (cert_tag, raw) = cursor.next_raw()?;
                    if cert_tag == 0x30 {
                        certificates.push(raw.to_vec());
                    }
                }
            }
            Some(0x31) => {
                let infos = fields.expect(0x31)?;
                let mut cursor = Cursor::new(infos);
                while !cursor.is_empty() {
                    let info = cursor.expect(0x30)?;
                    signers.push(parse_signer_info(info)?);
                }
            }
            other => {
                return Err(malformed(&format!(
                    "Unexpected tag 0x{:02x} in SignedData.",
                    other.unwrap_or(0)
                )));
            }
        }
    }

    Ok(ParsedSignedData {
        certificates,
        signers,
    })
}

fn parse_signer_info(content: &[u8]) -> Result<ParsedSigner, SignError> {
    let mut fields = Cursor::new(content);
    let _version = fields.expect(0x02)?;
    let (sid_tag, sid) = fields.next()?;
    if sid_tag != 0x30 {
        return Err(SignError::new(
            "signature_unsupported_signer_id",
            "The signer is identified by something other than an issuer and serial number.",
        ));
    }
    let mut sid_fields = Cursor::new(sid);
    let (issuer_tag, issuer_der) = sid_fields.next_raw()?;
    if issuer_tag != 0x30 {
        return Err(malformed("The signer's issuer is not a name."));
    }
    let serial = sid_fields.expect(0x02)?.to_vec();

    let digest_algorithm = fields.expect(0x30)?;
    let digest_oid = first_oid(digest_algorithm)?;

    let signed_attributes = if fields.peek_tag() == Some(0xa0) {
        Some(fields.expect(0xa0)?.to_vec())
    } else {
        None
    };

    let signature_algorithm = fields.expect(0x30)?;
    let signature_algorithm_oid = first_oid(signature_algorithm)?;
    let signature = fields.expect(0x04)?.to_vec();

    Ok(ParsedSigner {
        issuer_der: issuer_der.to_vec(),
        serial,
        digest_oid,
        signature_algorithm_oid,
        signature,
        signed_attributes,
    })
}

fn first_oid(algorithm: &[u8]) -> Result<Vec<u8>, SignError> {
    let mut fields = Cursor::new(algorithm);
    Ok(fields.expect(0x06)?.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_built_signature_parses_back_with_the_same_serial_and_signature() {
        let certificate = der::encode_sequence(&[der::encode_small_integer(7)]);
        let issuer = der::encode_sequence(&[der::encode_set(&[])]);
        let serial = vec![0x01, 0x02, 0x03];
        let signature = vec![0xaa, 0xbb, 0xcc];
        let cms = build_detached(&certificate, &issuer, &serial, &signature).expect("built");

        let parsed = parse_signed_data(&cms).expect("parsed");
        assert_eq!(parsed.certificates.len(), 1);
        assert_eq!(parsed.signers.len(), 1);
        let signer = &parsed.signers[0];
        assert_eq!(signer.issuer_der, issuer);
        assert_eq!(signer.serial, serial);
        assert_eq!(signer.signature, signature);
        assert_eq!(signer.digest_oid, oid::SHA256);
        assert_eq!(signer.signature_algorithm_oid, oid::RSA_ENCRYPTION);
        assert!(signer.signed_attributes.is_none());
    }

    #[test]
    fn attached_content_is_refused_by_name() {
        let signed_data = der::encode_sequence(&[
            der::encode_small_integer(1),
            der::encode_set(&[algorithm_identifier(oid::SHA256, false)]),
            der::encode_sequence(&[
                der::encode_oid(oid::DATA),
                der::encode_explicit(0, &der::encode_octet_string(b"content")),
            ]),
            der::encode_tlv(0xa0, &[]),
            der::encode_set(&[]),
        ]);
        let cms = der::encode_sequence(&[
            der::encode_oid(oid::SIGNED_DATA),
            der::encode_explicit(0, &signed_data),
        ]);
        let error = parse_signed_data(&cms).err().expect("refused");
        assert_eq!(error.code, "signature_attached");
    }
}
