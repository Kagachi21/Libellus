//! Opening a PKCS#12 file: MAC check, decryption, certificate and key.
//!
//! Structure follows RFC 7292. The MAC is checked first, so a wrong password
//! is reported as a wrong password rather than as damaged padding in the
//! first bag. Supported encryption is PBES2 with PBKDF2-HMAC-SHA1/SHA256 and
//! AES-128/192/256-CBC, plus the legacy
//! `pbeWithSHAAnd3-KeyTripleDES-CBC`. RC2 is refused by name.
//!
//! The certificate whose public key matches the private key is preferred; a
//! file whose key matches none of its certificates is refused.

use rsa::pkcs1::DecodeRsaPrivateKey;
use rsa::traits::PublicKeyParts;
use rsa::{RsaPrivateKey, RsaPublicKey};

use crate::cipher;
use crate::der::{self, oid, Cursor};
use crate::kdf::{self, Prf};
use crate::x509::{parse_certificate, CertificateInfo};
use crate::{SignError, Signer};

fn invalid(message: &str) -> SignError {
    SignError::new("pkcs12_invalid", message)
}

fn unsupported_encryption(message: String) -> SignError {
    SignError::new("pkcs12_unsupported_encryption", message)
}

/// Opens `bytes` with `password`.
pub fn open(bytes: &[u8], password: &str) -> Result<Signer, SignError> {
    let (tag, content, rest) = der::read_tlv(bytes)?;
    if tag != 0x30 || !rest.is_empty() {
        return Err(invalid("A PKCS#12 file is one DER sequence."));
    }
    let mut pfx = Cursor::new(content);
    let version = pfx.expect(0x02)?;
    if der::integer_to_usize(version)? != 3 {
        return Err(invalid("The PKCS#12 version is not 3."));
    }
    let auth_safe_info = pfx.expect(0x30)?;
    let mac_data = if pfx.is_empty() {
        None
    } else {
        Some(pfx.expect(0x30)?)
    };

    let auth_safe_bytes = content_info_data(auth_safe_info)?;
    if let Some(mac_data) = mac_data {
        verify_mac(mac_data, &auth_safe_bytes, password)?;
    }

    let (safe_tag, safe_list, _) = der::read_tlv(&auth_safe_bytes)?;
    if safe_tag != 0x30 {
        return Err(invalid("The authenticated safe is not a sequence."));
    }
    let mut certificates: Vec<CertificateInfo> = Vec::new();
    let mut private_key: Option<RsaPrivateKey> = None;
    let mut infos = Cursor::new(safe_list);
    while !infos.is_empty() {
        let info = infos.expect(0x30)?;
        let mut fields = Cursor::new(info);
        let content_type = fields.expect(0x06)?;
        let wrapper = fields.expect(0xa0)?;
        let (inner_tag, inner, _) = der::read_tlv(wrapper)?;
        if content_type == oid::DATA {
            if inner_tag != 0x04 {
                return Err(invalid("A plain safe is not an octet string."));
            }
            read_safe_contents(inner, password, &mut certificates, &mut private_key)?;
        } else if content_type == oid::ENCRYPTED_DATA {
            if inner_tag != 0x30 {
                return Err(invalid("Encrypted data is not a sequence."));
            }
            let plain = decrypt_encrypted_data(inner, password)?;
            let (plain_tag, plain_content, _) = der::read_tlv(&plain)?;
            if plain_tag != 0x30 {
                return Err(invalid("The decrypted safe is not a sequence."));
            }
            read_safe_contents(plain_content, password, &mut certificates, &mut private_key)?;
        } else {
            return Err(SignError::new(
                "pkcs12_unsupported_content",
                "The PKCS#12 file holds a content type this reader does not know.",
            ));
        }
    }

    let private_key = private_key.ok_or_else(|| {
        SignError::new("pkcs12_no_key", "The PKCS#12 file holds no private key.")
    })?;
    if certificates.is_empty() {
        return Err(SignError::new(
            "pkcs12_no_certificate",
            "The PKCS#12 file holds no certificate.",
        ));
    }
    let public_key = RsaPublicKey::from(&private_key);
    let chosen = certificates
        .iter()
        .find(|certificate| {
            certificate.public_key.n() == public_key.n()
                && certificate.public_key.e() == public_key.e()
        })
        .ok_or_else(|| {
            SignError::new(
                "pkcs12_key_mismatch",
                "No certificate in the PKCS#12 file matches its private key.",
            )
        })?;

    Ok(Signer {
        certificate_der: chosen.der.clone(),
        issuer_der: chosen.issuer_der.clone(),
        serial: chosen.serial.clone(),
        subject: chosen.subject_display.clone(),
        key: crate::KeyMaterial::Rsa(private_key),
    })
}

/// The OCTET STRING inside a `data` ContentInfo.
fn content_info_data(content: &[u8]) -> Result<Vec<u8>, SignError> {
    let mut fields = Cursor::new(content);
    let content_type = fields.expect(0x06)?;
    if content_type != oid::DATA {
        return Err(invalid("The authenticated safe is not of type data."));
    }
    let wrapper = fields.expect(0xa0)?;
    let (tag, octets, _) = der::read_tlv(wrapper)?;
    if tag != 0x04 {
        return Err(invalid("The authenticated safe is not an octet string."));
    }
    Ok(octets.to_vec())
}

fn verify_mac(mac_data: &[u8], auth_safe_bytes: &[u8], password: &str) -> Result<(), SignError> {
    let mut fields = Cursor::new(mac_data);
    let digest_info = fields.expect(0x30)?;
    let salt = fields.expect(0x04)?;
    let iterations = if fields.is_empty() {
        1
    } else {
        der::integer_to_usize(fields.expect(0x02)?)?
    };

    let mut digest_fields = Cursor::new(digest_info);
    let algorithm = digest_fields.expect(0x30)?;
    let expected = digest_fields.expect(0x04)?;
    let mut algorithm_fields = Cursor::new(algorithm);
    let algorithm_oid = algorithm_fields.expect(0x06)?;
    if algorithm_oid != oid::SHA1 {
        return Err(SignError::new(
            "pkcs12_unsupported_mac",
            "The PKCS#12 MAC uses a digest other than SHA-1, which this reader does not verify.",
        ));
    }
    let key = kdf::pkcs12_kdf(3, password, salt, iterations, 20)?;
    let computed = kdf::hmac(Prf::Sha1, &key, auth_safe_bytes)?;
    if computed.len() != expected.len() || !constant_time_eq(&computed, expected) {
        return Err(SignError::new(
            "pkcs12_password_wrong",
            "The PKCS#12 MAC does not match: the password is wrong or the file is damaged.",
        ));
    }
    Ok(())
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut difference = 0u8;
    for (left, right) in a.iter().zip(b.iter()) {
        difference |= left ^ right;
    }
    difference == 0
}

/// `EncryptedData ::= SEQUENCE { version, encryptedContentInfo }`.
fn decrypt_encrypted_data(content: &[u8], password: &str) -> Result<Vec<u8>, SignError> {
    let mut fields = Cursor::new(content);
    let _version = fields.expect(0x02)?;
    let info = fields.expect(0x30)?;
    let mut info_fields = Cursor::new(info);
    let _content_type = info_fields.expect(0x06)?;
    let algorithm = info_fields.expect(0x30)?;
    let encrypted = info_fields.expect(0x80)?;
    decrypt_with_algorithm(algorithm, encrypted, password)
}

/// Decrypts `ciphertext` under the AlgorithmIdentifier `algorithm`.
pub(crate) fn decrypt_with_algorithm(
    algorithm: &[u8],
    ciphertext: &[u8],
    password: &str,
) -> Result<Vec<u8>, SignError> {
    let mut fields = Cursor::new(algorithm);
    let algorithm_oid = fields.expect(0x06)?;
    let parameters = if fields.is_empty() {
        None
    } else {
        Some(fields.next()?)
    };

    if algorithm_oid == oid::PBES2 {
        let (tag, content) = parameters.ok_or_else(|| invalid("PBES2 has no parameters."))?;
        if tag != 0x30 {
            return Err(invalid("PBES2 parameters are not a sequence."));
        }
        return decrypt_pbes2(content, ciphertext, password);
    }
    if algorithm_oid == oid::PBE_SHA1_3DES {
        let (tag, content) =
            parameters.ok_or_else(|| invalid("The PKCS#12 PBE has no parameters."))?;
        if tag != 0x30 {
            return Err(invalid("The PKCS#12 PBE parameters are not a sequence."));
        }
        let (salt, iterations) = parse_pkcs12_pbe_parameters(content)?;
        let key = kdf::pkcs12_kdf(1, password, salt, iterations, 24)?;
        let iv = kdf::pkcs12_kdf(2, password, salt, iterations, 8)?;
        return cipher::des3_cbc_decrypt(&key, &iv, ciphertext);
    }
    if algorithm_oid == oid::PBE_SHA1_RC2_40 || algorithm_oid == oid::PBE_SHA1_RC2_128 {
        return Err(unsupported_encryption(
            "The PKCS#12 file is encrypted with RC2, which this reader refuses rather than guessing. Re-export it with AES or 3DES encryption.".to_string(),
        ));
    }
    Err(unsupported_encryption(format!(
        "The PKCS#12 encryption algorithm (OID {}) is not one this reader knows.",
        crate::hex_lower(algorithm_oid)
    )))
}

fn parse_pkcs12_pbe_parameters(content: &[u8]) -> Result<(&[u8], usize), SignError> {
    let mut fields = Cursor::new(content);
    let salt = fields.expect(0x04)?;
    let iterations = der::integer_to_usize(fields.expect(0x02)?)?;
    Ok((salt, iterations))
}

/// `PBES2-params ::= SEQUENCE { keyDerivationFunc, encryptionScheme }`.
fn decrypt_pbes2(
    content: &[u8],
    ciphertext: &[u8],
    password: &str,
) -> Result<Vec<u8>, SignError> {
    let mut fields = Cursor::new(content);
    let kdf_algorithm = fields.expect(0x30)?;
    let encryption_algorithm = fields.expect(0x30)?;

    let mut kdf_fields = Cursor::new(kdf_algorithm);
    let kdf_oid = kdf_fields.expect(0x06)?;
    if kdf_oid != oid::PBKDF2 {
        return Err(unsupported_encryption(
            "The PBES2 key derivation function is not PBKDF2.".to_string(),
        ));
    }
    let kdf_parameters = kdf_fields.expect(0x30)?;
    let mut params = Cursor::new(kdf_parameters);
    let salt = params.expect(0x04)?;
    let iterations = der::integer_to_usize(params.expect(0x02)?)?;
    let mut declared_length: Option<usize> = None;
    let mut prf = Prf::Sha1;
    while !params.is_empty() {
        match params.peek_tag() {
            Some(0x02) => {
                declared_length = Some(der::integer_to_usize(params.expect(0x02)?)?);
            }
            Some(0x30) => {
                let prf_algorithm = params.expect(0x30)?;
                let mut prf_fields = Cursor::new(prf_algorithm);
                let prf_oid = prf_fields.expect(0x06)?;
                prf = if prf_oid == oid::HMAC_WITH_SHA1 {
                    Prf::Sha1
                } else if prf_oid == oid::HMAC_WITH_SHA256 {
                    Prf::Sha256
                } else {
                    return Err(unsupported_encryption(
                        "The PBES2 pseudo-random function is not HMAC-SHA1 or HMAC-SHA256."
                            .to_string(),
                    ));
                };
            }
            _ => return Err(invalid("An unexpected field appears in the PBKDF2 parameters.")),
        }
    }

    let mut encryption_fields = Cursor::new(encryption_algorithm);
    let encryption_oid = encryption_fields.expect(0x06)?;
    let (iv_tag, iv) = encryption_fields.next()?;
    if iv_tag != 0x04 {
        return Err(invalid("The AES initialisation vector is not an octet string."));
    }
    let key_length = if encryption_oid == oid::AES128_CBC {
        16
    } else if encryption_oid == oid::AES192_CBC {
        24
    } else if encryption_oid == oid::AES256_CBC {
        32
    } else {
        return Err(unsupported_encryption(
            "The PBES2 encryption scheme is not AES-CBC.".to_string(),
        ));
    };
    if let Some(declared) = declared_length {
        if declared != key_length {
            return Err(invalid("The PBKDF2 key length does not match the cipher."));
        }
    }
    let key = kdf::pbkdf2(prf, password.as_bytes(), salt, iterations, key_length)?;
    cipher::aes_cbc_decrypt(&key, iv, ciphertext)
}

fn read_safe_contents(
    content: &[u8],
    password: &str,
    certificates: &mut Vec<CertificateInfo>,
    private_key: &mut Option<RsaPrivateKey>,
) -> Result<(), SignError> {
    let mut bags = Cursor::new(content);
    while !bags.is_empty() {
        let bag = bags.expect(0x30)?;
        let mut fields = Cursor::new(bag);
        let bag_id = fields.expect(0x06)?;
        let wrapper = fields.expect(0xa0)?;
        let (value_tag, value, _) = der::read_tlv(wrapper)?;
        if value_tag != 0x30 {
            return Err(invalid("A safe bag value is not a sequence."));
        }
        if bag_id == oid::CERT_BAG {
            let mut cert_bag = Cursor::new(value);
            let cert_type = cert_bag.expect(0x06)?;
            let cert_wrapper = cert_bag.expect(0xa0)?;
            if cert_type != oid::X509_CERTIFICATE {
                continue;
            }
            let (tag, cert_bytes, _) = der::read_tlv(cert_wrapper)?;
            if tag != 0x04 {
                return Err(invalid("The certificate bag value is not an octet string."));
            }
            certificates.push(parse_certificate(cert_bytes)?);
        } else if bag_id == oid::PKCS8_SHROUDED_KEY_BAG {
            let mut key_fields = Cursor::new(value);
            let algorithm = key_fields.expect(0x30)?;
            let encrypted = key_fields.expect(0x04)?;
            let pkcs8 = decrypt_with_algorithm(algorithm, encrypted, password)?;
            *private_key = Some(parse_private_key_info(&pkcs8)?);
        } else if bag_id == oid::KEY_BAG {
            *private_key = Some(parse_private_key_info(value)?);
        }
        // Secret bags, CRL bags and anything else are not needed to sign.
    }
    Ok(())
}

/// `PrivateKeyInfo` content → an RSA private key.
fn parse_private_key_info(content: &[u8]) -> Result<RsaPrivateKey, SignError> {
    let mut fields = Cursor::new(content);
    let _version = fields.expect(0x02)?;
    let algorithm = fields.expect(0x30)?;
    let private_key = fields.expect(0x04)?;
    let mut algorithm_fields = Cursor::new(algorithm);
    let algorithm_oid = algorithm_fields.expect(0x06)?;
    if algorithm_oid != oid::RSA_ENCRYPTION {
        return Err(SignError::new(
            "key_not_rsa",
            "The PKCS#12 private key is not RSA, and this signer only signs with RSA keys.",
        ));
    }
    RsaPrivateKey::from_pkcs1_der(private_key).map_err(|error| {
        invalid(&format!("The RSA private key could not be read: {error}"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_is_not_der_is_refused() {
        let error = open(b"not a p12", "secret").err().expect("refused");
        assert_eq!(error.code, "asn1_truncated");
    }

    #[test]
    fn rc2_is_refused_by_name() {
        let algorithm = der::encode_sequence(&[der::encode_oid(&oid::PBE_SHA1_RC2_40)]);
        let (_, content, _) = der::read_tlv(&algorithm).expect("sequence");
        let error = decrypt_with_algorithm(content, &[0u8; 16], "secret")
            .err()
            .expect("refused");
        assert_eq!(error.code, "pkcs12_unsupported_encryption");
        assert!(error.message.contains("RC2"));
    }

    #[test]
    fn an_unknown_algorithm_is_refused_with_its_oid() {
        let algorithm = der::encode_sequence(&[der::encode_oid(&oid::SHA256)]);
        let (_, content, _) = der::read_tlv(&algorithm).expect("sequence");
        let error = decrypt_with_algorithm(content, &[0u8; 16], "secret")
            .err()
            .expect("refused");
        assert_eq!(error.code, "pkcs12_unsupported_encryption");
        assert!(error.message.contains("6086480165030402"));
    }

    #[test]
    fn constant_time_comparison_compares_lengths_and_bytes() {
        assert!(constant_time_eq(&[1, 2, 3], &[1, 2, 3]));
        assert!(!constant_time_eq(&[1, 2, 3], &[1, 2, 4]));
        assert!(!constant_time_eq(&[1, 2], &[1, 2, 3]));
    }
}
