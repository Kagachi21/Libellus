//! The Windows CryptoAPI calls, behind safe functions.
//!
//! Every handle acquired here is released before the function returns, and no
//! pointer escapes. The signer closure created in `lib.rs` captures only the
//! 20-byte thumbprint, so the store is opened again on whichever thread signs
//! and the key handle never crosses a thread boundary.

use std::ffi::c_void;
use std::ptr;

use libellus_sign::SignError;
use windows_sys::Win32::Foundation::{GetLastError, BOOL};
use windows_sys::Win32::Security::Cryptography::*;

use crate::{hex_upper, signing_error, StoreCertificate};

const PERSONAL_STORE: &str = "MY";
const ENCODING: u32 = X509_ASN_ENCODING | PKCS_7_ASN_ENCODING;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn system_error(action: &str) -> String {
    let code = unsafe { GetLastError() };
    format!("{action} failed (Windows error {code}).")
}

fn open_store(scope: u32) -> Option<HCERTSTORE> {
    let name = wide(PERSONAL_STORE);
    let store = unsafe {
        CertOpenStore(
            CERT_STORE_PROV_SYSTEM_W,
            0,
            0,
            scope,
            name.as_ptr() as *const c_void,
        )
    };
    if store.is_null() {
        None
    } else {
        Some(store)
    }
}

/// Lists both Personal stores. A store that cannot be opened is skipped.
pub fn list() -> Result<Vec<StoreCertificate>, String> {
    let mut out = Vec::new();
    for (scope, store_name) in [
        (CERT_SYSTEM_STORE_CURRENT_USER, "CurrentUser"),
        (CERT_SYSTEM_STORE_LOCAL_MACHINE, "LocalMachine"),
    ] {
        let Some(store) = open_store(scope) else {
            continue;
        };
        unsafe {
            let mut context = CertEnumCertificatesInStore(store, ptr::null());
            while !context.is_null() {
                let thumbprint = property_bytes(context, CERT_SHA1_HASH_PROP_ID)
                    .map(|bytes| hex_upper(&bytes))
                    .unwrap_or_default();
                let subject = cert_name(context, CERT_NAME_SIMPLE_DISPLAY_TYPE);
                let friendly_name = friendly_name(context);
                let has_private_key = match acquire(context) {
                    Some((handle, key_spec, free)) => {
                        release(handle, key_spec, free);
                        true
                    }
                    None => false,
                };
                out.push(StoreCertificate {
                    store: store_name.to_string(),
                    thumbprint,
                    subject,
                    friendly_name,
                    has_private_key,
                });
                // CertEnumCertificatesInStore frees the context it was given.
                context = CertEnumCertificatesInStore(store, context);
            }
            CertCloseStore(store, 0);
        }
    }
    Ok(out)
}

/// Finds a certificate by SHA-1 thumbprint and returns its DER bytes.
pub fn find_certificate(thumbprint: &[u8]) -> Result<Vec<u8>, String> {
    for scope in [
        CERT_SYSTEM_STORE_CURRENT_USER,
        CERT_SYSTEM_STORE_LOCAL_MACHINE,
    ] {
        let Some(store) = open_store(scope) else {
            continue;
        };
        unsafe {
            let context = find_in_store(store, thumbprint);
            if context.is_null() {
                CertCloseStore(store, 0);
                continue;
            }
            let cert = &*context;
            let der = std::slice::from_raw_parts(cert.pbCertEncoded, cert.cbCertEncoded as usize)
                .to_vec();
            CertFreeCertificateContext(context);
            CertCloseStore(store, 0);
            return Ok(der);
        }
    }
    Err(
        "No certificate with that thumbprint is in the current user's or the machine's Personal store."
            .to_string(),
    )
}

/// Signs a 32-byte SHA-256 digest with the store key: PKCS#1 v1.5, the same
/// padding `libellus-sign` applies with a PKCS#12 key.
pub fn sign_digest(thumbprint: &[u8], digest: &[u8]) -> Result<Vec<u8>, SignError> {
    if digest.len() != 32 {
        return Err(signing_error(
            "signing_failed",
            "The digest handed to the store signer is not SHA-256.".to_string(),
        ));
    }
    for scope in [
        CERT_SYSTEM_STORE_CURRENT_USER,
        CERT_SYSTEM_STORE_LOCAL_MACHINE,
    ] {
        let Some(store) = open_store(scope) else {
            continue;
        };
        unsafe {
            let context = find_in_store(store, thumbprint);
            if context.is_null() {
                CertCloseStore(store, 0);
                continue;
            }
            let result = sign_with_context(context, digest);
            CertFreeCertificateContext(context);
            CertCloseStore(store, 0);
            return result;
        }
    }
    Err(signing_error(
        "certificate_not_found",
        "No certificate with that thumbprint is in the Windows Personal store.".to_string(),
    ))
}

unsafe fn find_in_store(store: HCERTSTORE, thumbprint: &[u8]) -> *mut CERT_CONTEXT {
    let blob = CRYPT_INTEGER_BLOB {
        cbData: thumbprint.len() as u32,
        pbData: thumbprint.as_ptr() as *mut u8,
    };
    CertFindCertificateInStore(
        store,
        ENCODING,
        0,
        CERT_FIND_SHA1_HASH,
        &blob as *const CRYPT_INTEGER_BLOB as *const c_void,
        ptr::null(),
    )
}

unsafe fn sign_with_context(context: *const CERT_CONTEXT, digest: &[u8]) -> Result<Vec<u8>, SignError> {
    let Some((handle, key_spec, free)) = acquire(context) else {
        return Err(signing_error(
            "private_key_unavailable",
            "The certificate's private key is not available without an interactive prompt, or is not installed for this user."
                .to_string(),
        ));
    };
    let result = if key_spec == CERT_NCRYPT_KEY_SPEC {
        cng_sign(handle as NCRYPT_KEY_HANDLE, digest)
    } else {
        capi_sign(handle, key_spec, digest)
    };
    release(handle, key_spec, free);
    result
}

unsafe fn acquire(
    context: *const CERT_CONTEXT,
) -> Option<(HCRYPTPROV_OR_NCRYPT_KEY_HANDLE, CERT_KEY_SPEC, BOOL)> {
    let mut handle: HCRYPTPROV_OR_NCRYPT_KEY_HANDLE = 0;
    let mut key_spec: CERT_KEY_SPEC = 0;
    let mut free: BOOL = 0;
    let ok = CryptAcquireCertificatePrivateKey(
        context,
        CRYPT_ACQUIRE_SILENT_FLAG,
        ptr::null(),
        &mut handle,
        &mut key_spec,
        &mut free,
    );
    if ok == 0 || handle == 0 {
        return None;
    }
    Some((handle, key_spec, free))
}

unsafe fn release(handle: HCRYPTPROV_OR_NCRYPT_KEY_HANDLE, key_spec: CERT_KEY_SPEC, free: BOOL) {
    if free == 0 {
        return;
    }
    if key_spec == CERT_NCRYPT_KEY_SPEC {
        NCryptFreeObject(handle as NCRYPT_HANDLE);
    } else {
        CryptReleaseContext(handle, 0);
    }
}

/// CNG keys: the padding info names SHA-256 so the provider wraps the digest
/// in the DigestInfo PKCS#1 v1.5 requires.
unsafe fn cng_sign(key: NCRYPT_KEY_HANDLE, digest: &[u8]) -> Result<Vec<u8>, SignError> {
    let padding = BCRYPT_PKCS1_PADDING_INFO {
        pszAlgId: BCRYPT_SHA256_ALGORITHM,
    };
    let mut needed: u32 = 0;
    let status = NCryptSignHash(
        key,
        &padding as *const BCRYPT_PKCS1_PADDING_INFO as *const c_void,
        digest.as_ptr(),
        digest.len() as u32,
        ptr::null_mut(),
        0,
        &mut needed,
        NCRYPT_PAD_PKCS1_FLAG,
    );
    if status != 0 {
        return Err(signing_error(
            "signing_failed",
            format!("The Windows key provider refused to sign (0x{status:08X})."),
        ));
    }
    let mut signature = vec![0u8; needed as usize];
    let status = NCryptSignHash(
        key,
        &padding as *const BCRYPT_PKCS1_PADDING_INFO as *const c_void,
        digest.as_ptr(),
        digest.len() as u32,
        signature.as_mut_ptr(),
        needed,
        &mut needed,
        NCRYPT_PAD_PKCS1_FLAG,
    );
    if status != 0 {
        return Err(signing_error(
            "signing_failed",
            format!("The Windows key provider refused to sign (0x{status:08X})."),
        ));
    }
    signature.truncate(needed as usize);
    Ok(signature)
}

/// Legacy CAPI providers: set the hash object's value to the digest we already
/// computed, then sign it with the key spec the store reported.
unsafe fn capi_sign(
    provider: HCRYPTPROV_OR_NCRYPT_KEY_HANDLE,
    key_spec: CERT_KEY_SPEC,
    digest: &[u8],
) -> Result<Vec<u8>, SignError> {
    let mut hash: usize = 0;
    if CryptCreateHash(provider, CALG_SHA_256, 0, 0, &mut hash) == 0 {
        return Err(signing_error(
            "signing_failed",
            system_error("Creating a SHA-256 hash in the key provider"),
        ));
    }
    let result = (|| {
        if CryptSetHashParam(hash, HP_HASHVAL, digest.as_ptr(), 0) == 0 {
            return Err(signing_error(
                "signing_failed",
                system_error("Setting the hash value"),
            ));
        }
        let mut length: u32 = 0;
        if CryptSignHashW(hash, key_spec, ptr::null(), 0, ptr::null_mut(), &mut length) == 0 {
            return Err(signing_error(
                "signing_failed",
                system_error("Signing the digest"),
            ));
        }
        let mut signature = vec![0u8; length as usize];
        if CryptSignHashW(
            hash,
            key_spec,
            ptr::null(),
            0,
            signature.as_mut_ptr(),
            &mut length,
        ) == 0
        {
            return Err(signing_error(
                "signing_failed",
                system_error("Signing the digest"),
            ));
        }
        signature.truncate(length as usize);
        Ok(signature)
    })();
    CryptDestroyHash(hash);
    result
}

unsafe fn property_bytes(context: *const CERT_CONTEXT, property: u32) -> Option<Vec<u8>> {
    let mut length: u32 = 0;
    if CertGetCertificateContextProperty(context, property, ptr::null_mut(), &mut length) == 0
        || length == 0
    {
        return None;
    }
    let mut buffer = vec![0u8; length as usize];
    if CertGetCertificateContextProperty(
        context,
        property,
        buffer.as_mut_ptr() as *mut c_void,
        &mut length,
    ) == 0
    {
        return None;
    }
    buffer.truncate(length as usize);
    Some(buffer)
}

unsafe fn friendly_name(context: *const CERT_CONTEXT) -> String {
    let Some(bytes) = property_bytes(context, CERT_FRIENDLY_NAME_PROP_ID) else {
        return String::new();
    };
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .take_while(|unit| *unit != 0)
        .collect();
    String::from_utf16_lossy(&units)
}

unsafe fn cert_name(context: *const CERT_CONTEXT, kind: u32) -> String {
    let needed = CertGetNameStringW(context, kind, 0, ptr::null(), ptr::null_mut(), 0);
    if needed <= 1 {
        return String::new();
    }
    let mut buffer = vec![0u16; needed as usize];
    let written = CertGetNameStringW(context, kind, 0, ptr::null(), buffer.as_mut_ptr(), needed);
    if written == 0 {
        return String::new();
    }
    buffer.truncate(written as usize);
    while buffer.last() == Some(&0) {
        buffer.pop();
    }
    String::from_utf16_lossy(&buffer)
}
