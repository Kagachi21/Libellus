//! Just enough X.509 to name a signer and check its signature.
//!
//! Reads the serial number, the issuer name verbatim, the subject's common
//! name and the RSA public key. Certificate chains, validity windows,
//! extensions and trust are not this module's question: verification here
//! answers whether the digest matches and which certificate signed it.

use rsa::pkcs1::DecodeRsaPublicKey;
use rsa::RsaPublicKey;

use crate::der::{self, oid, Cursor};
use crate::SignError;

fn malformed(message: &str) -> SignError {
    SignError::new("certificate_malformed", message)
}

#[derive(Clone)]
pub(crate) struct CertificateInfo {
    pub der: Vec<u8>,
    pub serial: Vec<u8>,
    /// The issuer Name as its full DER TLV, for matching a signer id.
    pub issuer_der: Vec<u8>,
    pub subject_cn: Option<String>,
    pub subject_display: String,
    pub public_key: RsaPublicKey,
}

pub(crate) fn parse_certificate(der_bytes: &[u8]) -> Result<CertificateInfo, SignError> {
    let (tag, content, rest) = der::read_tlv(der_bytes)?;
    if tag != 0x30 || !rest.is_empty() {
        return Err(malformed("A certificate is not one DER sequence."));
    }
    let mut certificate = Cursor::new(content);
    let tbs = certificate.expect(0x30)?;
    let _signature_algorithm = certificate.expect(0x30)?;
    let _signature_value = certificate.expect(0x03)?;

    let mut fields = Cursor::new(tbs);
    if fields.peek_tag() == Some(0xa0) {
        let _version = fields.next()?;
    }
    let serial = fields.expect(0x02)?.to_vec();
    let _tbs_signature = fields.expect(0x30)?;
    let (issuer_tag, issuer_der) = fields.next_raw()?;
    if issuer_tag != 0x30 {
        return Err(malformed("The certificate issuer is not a name."));
    }
    let _validity = fields.expect(0x30)?;
    let subject = fields.expect(0x30)?;
    let spki = fields.expect(0x30)?;

    let (subject_cn, subject_display) = name_strings(subject)?;
    let public_key = rsa_public_key(spki)?;

    Ok(CertificateInfo {
        der: der_bytes.to_vec(),
        serial,
        issuer_der: issuer_der.to_vec(),
        subject_cn,
        subject_display,
        public_key,
    })
}

fn rsa_public_key(spki: &[u8]) -> Result<RsaPublicKey, SignError> {
    let mut fields = Cursor::new(spki);
    let algorithm = fields.expect(0x30)?;
    let bit_string = fields.expect(0x03)?;

    let mut algorithm_fields = Cursor::new(algorithm);
    let algorithm_oid = algorithm_fields.expect(0x06)?;
    if algorithm_oid != oid::RSA_ENCRYPTION {
        return Err(SignError::new(
            "key_not_rsa",
            "The certificate's public key is not RSA, and this signer only verifies RSA PKCS#1 v1.5 signatures.",
        ));
    }

    if bit_string.is_empty() || bit_string[0] != 0 {
        return Err(malformed("The public key bit string has unused bits."));
    }
    RsaPublicKey::from_pkcs1_der(&bit_string[1..]).map_err(|error| {
        SignError::new(
            "certificate_malformed",
            format!("The RSA public key could not be read: {error}"),
        )
    })
}

/// Returns `(common name, display name)` from a Name's content.
fn name_strings(name: &[u8]) -> Result<(Option<String>, String), SignError> {
    let mut common_name: Option<String> = None;
    let mut parts: Vec<String> = Vec::new();
    let mut sets = Cursor::new(name);
    while !sets.is_empty() {
        let set = sets.expect(0x31)?;
        let mut attributes = Cursor::new(set);
        while !attributes.is_empty() {
            let attribute = attributes.expect(0x30)?;
            let mut pair = Cursor::new(attribute);
            let attribute_oid = pair.expect(0x06)?;
            let (value_tag, value) = pair.next()?;
            let text = decode_string(value_tag, value);
            if attribute_oid == oid::COMMON_NAME && common_name.is_none() {
                common_name = Some(text.clone());
            }
            parts.push(text);
        }
    }
    let display = match &common_name {
        Some(cn) => cn.clone(),
        None if parts.is_empty() => "(unnamed)".to_string(),
        None => parts.join(", "),
    };
    Ok((common_name, display))
}

fn decode_string(tag: u8, value: &[u8]) -> String {
    match tag {
        // BMPString is UTF-16 big-endian.
        0x1e => {
            let units: Vec<u16> = value
                .chunks_exact(2)
                .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
                .collect();
            String::from_utf16_lossy(&units)
        }
        _ => String::from_utf8_lossy(value).into_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bmp_string_decodes_from_utf16_be() {
        let bytes = [0x00, b'A', 0x00, b'.', 0x00, b'R'];
        assert_eq!(decode_string(0x1e, &bytes), "A.R");
    }

    #[test]
    fn a_name_without_a_common_name_falls_back_to_its_parts() {
        let name = der::encode_sequence(&[der::encode_set(&[der::encode_sequence(&[
            der::encode_oid(&[0x55, 0x04, 0x0a]),
            der::encode_tlv(0x0c, b"Example Org"),
        ])])]);
        let (tag, content, _) = der::read_tlv(&name).expect("name");
        assert_eq!(tag, 0x30);
        let (cn, display) = name_strings(content).expect("parsed");
        assert_eq!(cn, None);
        assert_eq!(display, "Example Org");
    }

    #[test]
    fn a_non_rsa_public_key_is_refused_by_name() {
        let spki = der::encode_sequence(&[
            der::encode_sequence(&[der::encode_oid(&oid::SHA256)]),
            der::encode_tlv(0x03, &[0, 1, 2]),
        ]);
        let (_, content, _) = der::read_tlv(&spki).expect("spki");
        let error = rsa_public_key(content).err().expect("refused");
        assert_eq!(error.code, "key_not_rsa");
    }
}
