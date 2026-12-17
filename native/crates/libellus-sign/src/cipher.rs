//! CBC decryption for the two ciphers PKCS#12 uses here: AES and 3DES.
//!
//! The block ciphers come from `aes` and `des`; the CBC chaining, the padding
//! check and the key-length dispatch are written here so no second crate is
//! needed just for chaining. Only decryption exists: this crate never encrypts.

use aes::cipher::generic_array::GenericArray;
use aes::cipher::{BlockDecrypt, BlockEncrypt, KeyInit};

use crate::SignError;

fn invalid(message: &str) -> SignError {
    SignError::new("pkcs12_invalid", message)
}

/// AES-CBC decryption without padding removal.
///
/// `key` must be 16, 24 or 32 bytes; `data` must be a whole number of
/// 16-byte blocks.
pub fn aes_cbc_decrypt_blocks(key: &[u8], iv: &[u8], data: &[u8]) -> Result<Vec<u8>, SignError> {
    match key.len() {
        16 => decrypt_cbc::<aes::Aes128>(key, iv, data, 16),
        24 => decrypt_cbc::<aes::Aes192>(key, iv, data, 16),
        32 => decrypt_cbc::<aes::Aes256>(key, iv, data, 16),
        _ => Err(invalid("The AES key is not 16, 24 or 32 bytes.")),
    }
}

/// AES-CBC decryption with PKCS#7 padding removed.
pub fn aes_cbc_decrypt(key: &[u8], iv: &[u8], data: &[u8]) -> Result<Vec<u8>, SignError> {
    let plain = aes_cbc_decrypt_blocks(key, iv, data)?;
    strip_pkcs7(plain, 16)
}

/// Three-key TripleDES-CBC decryption with PKCS#7 padding removed.
pub fn des3_cbc_decrypt(key: &[u8], iv: &[u8], data: &[u8]) -> Result<Vec<u8>, SignError> {
    if key.len() != 24 {
        return Err(invalid("The 3DES key is not 24 bytes."));
    }
    let plain = decrypt_cbc::<des::TdesEde3>(key, iv, data, 8)?;
    strip_pkcs7(plain, 8)
}

/// AES-CBC encryption without padding.
///
/// `key` must be 16, 24 or 32 bytes; `data` must be a whole number of 16-byte
/// blocks. Used by the PDF security handler's Algorithm 2.B, whose input is
/// always a multiple of 64 bytes.
pub fn aes_cbc_encrypt_blocks(key: &[u8], iv: &[u8], data: &[u8]) -> Result<Vec<u8>, SignError> {
    match key.len() {
        16 => encrypt_cbc::<aes::Aes128>(key, iv, data, 16),
        24 => encrypt_cbc::<aes::Aes192>(key, iv, data, 16),
        32 => encrypt_cbc::<aes::Aes256>(key, iv, data, 16),
        _ => Err(invalid("The AES key is not 16, 24 or 32 bytes.")),
    }
}

/// AES-CBC encryption with PKCS#7 padding.
pub fn aes_cbc_encrypt(key: &[u8], iv: &[u8], data: &[u8]) -> Result<Vec<u8>, SignError> {
    let padded = pad_pkcs7(data, 16);
    aes_cbc_encrypt_blocks(key, iv, &padded)
}

/// AES-256 (ECB) encryption of one 16-byte block. Used for the PDF `/Perms`
/// entry, which is one block encrypted with the file key.
pub fn aes256_ecb_encrypt_block(key: &[u8], block: &[u8]) -> Result<[u8; 16], SignError> {
    if key.len() != 32 {
        return Err(invalid("The AES-256 key is not 32 bytes."));
    }
    if block.len() != 16 {
        return Err(invalid("The block is not 16 bytes."));
    }
    let cipher = aes::Aes256::new_from_slice(key)
        .map_err(|_| invalid("The encryption key has the wrong length."))?;
    let mut buffer = GenericArray::clone_from_slice(block);
    cipher.encrypt_block(&mut buffer);
    let mut out = [0u8; 16];
    out.copy_from_slice(&buffer);
    Ok(out)
}

/// AES-256 (ECB) decryption of one 16-byte block.
pub fn aes256_ecb_decrypt_block(key: &[u8], block: &[u8]) -> Result<[u8; 16], SignError> {
    if key.len() != 32 {
        return Err(invalid("The AES-256 key is not 32 bytes."));
    }
    if block.len() != 16 {
        return Err(invalid("The block is not 16 bytes."));
    }
    let cipher = aes::Aes256::new_from_slice(key)
        .map_err(|_| invalid("The encryption key has the wrong length."))?;
    let mut buffer = GenericArray::clone_from_slice(block);
    cipher.decrypt_block(&mut buffer);
    let mut out = [0u8; 16];
    out.copy_from_slice(&buffer);
    Ok(out)
}

fn pad_pkcs7(data: &[u8], block: usize) -> Vec<u8> {
    let pad = block - (data.len() % block);
    let mut out = Vec::with_capacity(data.len() + pad);
    out.extend_from_slice(data);
    out.extend(std::iter::repeat(pad as u8).take(pad));
    out
}

fn encrypt_cbc<C>(
    key: &[u8],
    iv: &[u8],
    data: &[u8],
    block: usize,
) -> Result<Vec<u8>, SignError>
where
    C: BlockEncrypt + KeyInit,
{
    if data.is_empty() || data.len() % block != 0 {
        return Err(invalid(
            "The data to encrypt is not a whole number of cipher blocks.",
        ));
    }
    if iv.len() != block {
        return Err(invalid("The initialisation vector has the wrong length."));
    }
    let cipher = C::new_from_slice(key)
        .map_err(|_| invalid("The encryption key has the wrong length."))?;
    let mut out = Vec::with_capacity(data.len());
    let mut previous: Vec<u8> = iv.to_vec();
    for chunk in data.chunks(block) {
        let mut block_buf = GenericArray::clone_from_slice(chunk);
        for (index, byte) in block_buf.iter_mut().enumerate() {
            *byte ^= previous[index];
        }
        cipher.encrypt_block(&mut block_buf);
        out.extend_from_slice(&block_buf);
        previous = block_buf.to_vec();
    }
    Ok(out)
}

fn decrypt_cbc<C>(
    key: &[u8],
    iv: &[u8],
    data: &[u8],
    block: usize,
) -> Result<Vec<u8>, SignError>
where
    C: BlockDecrypt + KeyInit,
{
    if data.is_empty() || data.len() % block != 0 {
        return Err(invalid(
            "The encrypted data is not a whole number of cipher blocks.",
        ));
    }
    if iv.len() != block {
        return Err(invalid("The initialisation vector has the wrong length."));
    }
    let cipher = C::new_from_slice(key)
        .map_err(|_| invalid("The encryption key has the wrong length."))?;
    let mut out = Vec::with_capacity(data.len());
    let mut previous: Vec<u8> = iv.to_vec();
    for chunk in data.chunks(block) {
        let mut block_buf = GenericArray::clone_from_slice(chunk);
        cipher.decrypt_block(&mut block_buf);
        for (index, byte) in block_buf.iter().enumerate() {
            out.push(byte ^ previous[index]);
        }
        previous = chunk.to_vec();
    }
    Ok(out)
}

/// Removes PKCS#7 padding and refuses anything that is not valid padding.
pub fn strip_pkcs7(mut data: Vec<u8>, block: usize) -> Result<Vec<u8>, SignError> {
    let Some(&last) = data.last() else {
        return Err(invalid("The decrypted data is empty."));
    };
    let pad = usize::from(last);
    if pad == 0 || pad > block || pad > data.len() {
        return Err(SignError::new(
            "pkcs12_password_wrong",
            "The decrypted data has invalid padding, which means the password is wrong or the file is damaged.",
        ));
    }
    if data[data.len() - pad..].iter().any(|byte| *byte != last) {
        return Err(SignError::new(
            "pkcs12_password_wrong",
            "The decrypted data has invalid padding, which means the password is wrong or the file is damaged.",
        ));
    }
    data.truncate(data.len() - pad);
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(text: &str) -> Vec<u8> {
        let bytes = text.as_bytes();
        let mut out = Vec::with_capacity(bytes.len() / 2);
        let mut index = 0;
        while index + 1 < bytes.len() {
            let pair = std::str::from_utf8(&bytes[index..index + 2]).expect("ascii");
            out.push(u8::from_str_radix(pair, 16).expect("hex"));
            index += 2;
        }
        out
    }

    #[test]
    fn aes128_cbc_matches_the_nist_sp_800_38a_vector() {
        let key = hex("2b7e151628aed2a6abf7158809cf4f3c");
        let iv = hex("000102030405060708090a0b0c0d0e0f");
        let ciphertext = hex("7649abac8119b246cee98e9b12e9197d");
        let plain = aes_cbc_decrypt_blocks(&key, &iv, &ciphertext).expect("decrypted");
        assert_eq!(plain, hex("6bc1bee22e409f96e93d7e117393172a"));
    }

    #[test]
    fn invalid_padding_is_a_wrong_password_not_a_panic() {
        let error = strip_pkcs7(vec![1, 2, 3, 0], 16).err().expect("refused");
        assert_eq!(error.code, "pkcs12_password_wrong");
        let error = strip_pkcs7(vec![1, 2, 3, 9], 16).err().expect("refused");
        assert_eq!(error.code, "pkcs12_password_wrong");
        assert_eq!(strip_pkcs7(vec![1, 2, 3, 1], 16).expect("valid"), vec![1, 2, 3]);
    }

    #[test]
    fn a_wrong_key_or_vector_length_is_refused() {
        assert!(aes_cbc_decrypt_blocks(&[0u8; 15], &[0u8; 16], &[0u8; 16]).is_err());
        assert!(aes_cbc_decrypt_blocks(&[0u8; 16], &[0u8; 8], &[0u8; 16]).is_err());
        assert!(des3_cbc_decrypt(&[0u8; 8], &[0u8; 8], &[0u8; 8]).is_err());
        assert!(des3_cbc_decrypt(&[0u8; 24], &[0u8; 8], &[0u8; 7]).is_err());
    }
}
