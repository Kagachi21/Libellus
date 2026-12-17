//! PDF Standard Security Handler, revision 6 (AES-256), FR-64, FR-65, FR-66.
//!
//! One handler, one implementation: `/Filter /Standard`, `/V 5`, `/R 6`,
//! `/Length 256`, `/CF /StdCF /CFM /AESV3`. Passwords are hashed with
//! Algorithm 2.B (SHA-256/384/512 over AES-128-CBC rounds); strings and streams
//! are encrypted with AES-256-CBC, a random 16-byte IV prefixed to the
//! ciphertext and PKCS#7 padding.
//!
//! **What is encrypted.** Every string and every stream in the file except the
//! `/Encrypt` dictionary itself and the cross-reference stream. The `/ID` and
//! the trailer are not objects and stay plaintext, as the specification
//! requires. The `/Encrypt` dictionary is added after the object walk, so it is
//! never encrypted by its own pass.
//!
//! **Permissions.** `P` is a 32-bit signed integer; the three permissions the
//! PRD names (`--no-print`, `--no-copy`, `--no-edit`) clear bits 3, 5 and 4,
//! and the related bits the specification ties to them (annotation and form
//! filling, assembly, high-quality print). The `/Perms` entry carries `P` and
//! the `adb` marker encrypted with the file key, so a reader can check that `P`
//! was not edited by hand.
//!
//! Reading an encrypted file with the wrong password is [`ErrorCode::WrongPassword`],
//! never `Damaged`. A handler this build does not implement (anything other
//! than `/V 5 /R 6` with `/AESV3`) is [`ErrorCode::Unsupported`] with a message
//! that says the file can still be viewed.

use lopdf::{Dictionary, Document, Object, ObjectId, StringFormat};
use serde::{Deserialize, Serialize};

use crate::error::{CoreError, CoreResult, ErrorCode};
use crate::pdf::objects;

/// The one sentence every encryption report carries.
pub const ENCRYPTION_LIMITATION: &str = "Encryption is the PDF Standard Security Handler revision 6 with AES-256 (V 5, R 6, CFM AESV3). Strings and streams are encrypted; the /Encrypt dictionary and cross-reference stream are not. Permissions are advisory: they are carried in /P and /Perms and honoured by this product's own commands, but a reader that ignores them can still open a file with an empty user password.";

/// The handler name this build writes and reads.
pub const HANDLER_NAME: &str = "AES-256";

/// Which operations the document's permissions allow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionSet {
    pub print: bool,
    pub copy: bool,
    pub edit: bool,
    pub annotate: bool,
}

impl Default for PermissionSet {
    fn default() -> Self {
        Self::all()
    }
}

impl PermissionSet {
    /// Everything allowed (the default before `--no-*` flags).
    pub fn all() -> Self {
        Self {
            print: true,
            copy: true,
            edit: true,
            annotate: true,
        }
    }

    /// Reads `P` as the PDF specification defines it (1-based bit numbers).
    pub fn from_p(value: i32) -> Self {
        let bits = value as u32;
        Self {
            print: bits & (1 << 2) != 0,
            edit: bits & (1 << 3) != 0,
            copy: bits & (1 << 4) != 0,
            annotate: bits & (1 << 5) != 0,
        }
    }

    /// Encodes the permissions as the signed 32-bit `P` value.
    ///
    /// Bits 1–2 are zero and bits 7–8 and 13–32 are one, as the specification
    /// requires. A denied edit also clears annotation, form filling and
    /// assembly; a denied print also clears high-quality print.
    pub fn to_p(&self) -> i32 {
        let mut bits: u32 = 0xFFFF_FFFC;
        if !self.print {
            bits &= !(1 << 2);
            bits &= !(1 << 11);
        }
        if !self.edit {
            bits &= !(1 << 3);
            bits &= !(1 << 5);
            bits &= !(1 << 8);
            bits &= !(1 << 10);
        }
        if !self.copy {
            bits &= !(1 << 4);
        }
        if !self.annotate {
            bits &= !(1 << 5);
        }
        bits as i32
    }

    /// The reason a restricted action is unavailable, or `None` when allowed.
    pub fn denial(&self, action: PermissionAction) -> Option<&'static str> {
        match action {
            PermissionAction::Print if !self.print => {
                Some("The document's permissions do not allow printing.")
            }
            PermissionAction::Copy if !self.copy => {
                Some("The document's permissions do not allow copying text or images.")
            }
            PermissionAction::Edit if !self.edit => {
                Some("The document's permissions do not allow editing.")
            }
            _ => None,
        }
    }
}

/// One action a permission can restrict.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionAction {
    Print,
    Copy,
    Edit,
}

/// What to encrypt with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncryptionSpec {
    /// The open password. Empty means the file opens without a password and
    /// only the permissions restrict it.
    pub user_password: String,
    /// The owner password; `None` uses the user password, as the specification
    /// prescribes when no owner password is given.
    pub owner_password: Option<String>,
    pub permissions: PermissionSet,
}

impl EncryptionSpec {
    pub fn new(user_password: impl Into<String>) -> Self {
        Self {
            user_password: user_password.into(),
            owner_password: None,
            permissions: PermissionSet::all(),
        }
    }

    pub fn with_permissions(mut self, permissions: PermissionSet) -> Self {
        self.permissions = permissions;
        self
    }
}

/// What the encryption pass wrote, filled by the pass itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EncryptReport {
    pub handler: String,
    pub revision: i32,
    pub key_bits: u32,
    pub permissions: PermissionSet,
    pub user_password_set: bool,
    pub owner_password_set: bool,
}

/// What a file says about its security handler, readable without the password.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecurityInfo {
    pub encrypted: bool,
    pub readable: bool,
    pub handler: String,
    pub revision: i32,
    pub key_bits: u32,
    /// True when the file has a non-empty user password, so opening it needs
    /// the password.
    pub needs_password: bool,
    pub permissions: Option<PermissionSet>,
}

impl SecurityInfo {
    pub fn unencrypted() -> Self {
        Self {
            encrypted: false,
            readable: true,
            handler: "none".to_string(),
            revision: 0,
            key_bits: 0,
            needs_password: false,
            permissions: None,
        }
    }
}

/// Encrypts every string and stream in `doc` and writes the `/Encrypt` dictionary.
pub fn encrypt(doc: &mut Document, spec: &EncryptionSpec) -> CoreResult<EncryptReport> {
    let user_password = truncate_password(&spec.user_password);
    let owner_password = match &spec.owner_password {
        Some(password) => truncate_password(password),
        None => user_password.clone(),
    };

    let mut file_key = [0u8; 32];
    random_bytes(&mut file_key)?;
    let mut salts = [0u8; 32];
    random_bytes(&mut salts)?;

    // /U = hash(user, validation salt, "") || validation salt || key salt
    let mut u = [0u8; 48];
    let u_hash = hash_r6(&user_password, &salts[0..8], &[]);
    u[0..32].copy_from_slice(&u_hash);
    u[32..40].copy_from_slice(&salts[0..8]);
    u[40..48].copy_from_slice(&salts[8..16]);

    // /O = hash(owner, validation salt, U) || validation salt || key salt
    let mut o = [0u8; 48];
    let o_hash = hash_r6(&owner_password, &salts[16..24], &u);
    o[0..32].copy_from_slice(&o_hash);
    o[32..40].copy_from_slice(&salts[16..24]);
    o[40..48].copy_from_slice(&salts[24..32]);

    // /UE and /OE wrap the file key with the password-derived key.
    let ue_key = hash_r6(&user_password, &u[32..40], &[]);
    let ue = aes_encrypt_blocks(&ue_key, &[0u8; 16], &file_key)?;
    let oe_key = hash_r6(&owner_password, &o[32..40], &u);
    let oe = aes_encrypt_blocks(&oe_key, &[0u8; 16], &file_key)?;

    // /Perms: P little-endian, 0xFFFFFFFF, 'adb' at byte 9..12, random tail.
    let p = spec.permissions.to_p();
    let mut perms_plain = [0u8; 16];
    perms_plain[0..4].copy_from_slice(&(p as u32).to_le_bytes());
    perms_plain[4..8].copy_from_slice(&[0xFF, 0xFF, 0xFF, 0xFF]);
    perms_plain[8] = b'T';
    perms_plain[9] = b'a';
    perms_plain[10] = b'd';
    perms_plain[11] = b'b';
    let mut tail = [0u8; 4];
    random_bytes(&mut tail)?;
    perms_plain[12..16].copy_from_slice(&tail);
    let perms = libellus_sign::cipher::aes256_ecb_encrypt_block(&file_key, &perms_plain)
        .map_err(crypto_error)?;

    // Encrypt every existing object's strings and streams.
    let ids: Vec<ObjectId> = doc.objects.keys().copied().collect();
    for id in ids {
        if let Some(object) = doc.objects.get_mut(&id) {
            encrypt_object(object, &file_key)?;
        }
    }

    // The /Encrypt dictionary is added afterwards, so it stays plaintext.
    let mut cf = Dictionary::new();
    objects::set_object(&mut cf, b"CFM", objects::name_object("AESV3"));
    objects::set_object(&mut cf, b"AuthEvent", objects::name_object("DocOpen"));
    objects::set_object(&mut cf, b"Length", objects::integer_object(32));
    let mut stdcf = Dictionary::new();
    objects::set_object(&mut stdcf, b"StdCF", objects::dict_object(cf));

    let mut encrypt = Dictionary::new();
    objects::set_object(&mut encrypt, b"Filter", objects::name_object("Standard"));
    objects::set_object(&mut encrypt, b"V", objects::integer_object(5));
    objects::set_object(&mut encrypt, b"R", objects::integer_object(6));
    objects::set_object(&mut encrypt, b"Length", objects::integer_object(256));
    objects::set_object(&mut encrypt, b"CF", objects::dict_object(stdcf));
    objects::set_object(&mut encrypt, b"StmF", objects::name_object("StdCF"));
    objects::set_object(&mut encrypt, b"StrF", objects::name_object("StdCF"));
    objects::set_object(
        &mut encrypt,
        b"O",
        Object::String(o.to_vec(), StringFormat::Hexadecimal),
    );
    objects::set_object(
        &mut encrypt,
        b"U",
        Object::String(u.to_vec(), StringFormat::Hexadecimal),
    );
    objects::set_object(
        &mut encrypt,
        b"OE",
        Object::String(oe, StringFormat::Hexadecimal),
    );
    objects::set_object(
        &mut encrypt,
        b"UE",
        Object::String(ue, StringFormat::Hexadecimal),
    );
    objects::set_object(&mut encrypt, b"P", objects::integer_object(i64::from(p)));
    objects::set_object(
        &mut encrypt,
        b"Perms",
        Object::String(perms.to_vec(), StringFormat::Hexadecimal),
    );
    let encrypt_id = objects::add_object(doc, objects::dict_object(encrypt));
    objects::trailer_set(doc, b"Encrypt", objects::ref_of(encrypt_id));

    let mut id_bytes = [0u8; 16];
    random_bytes(&mut id_bytes)?;
    let first = Object::String(id_bytes.to_vec(), StringFormat::Hexadecimal);
    let second = Object::String(id_bytes.to_vec(), StringFormat::Hexadecimal);
    objects::trailer_set(
        doc,
        b"ID",
        objects::array_object(vec![first, second]),
    );

    Ok(EncryptReport {
        handler: HANDLER_NAME.to_string(),
        revision: 6,
        key_bits: 256,
        permissions: spec.permissions,
        user_password_set: !spec.user_password.is_empty(),
        owner_password_set: spec.owner_password.is_some() || !spec.user_password.is_empty(),
    })
}

/// Reads the security handler without decrypting the body.
pub fn inspect(bytes: &[u8], password: Option<&str>) -> CoreResult<SecurityInfo> {
    let doc = match Document::load_mem(bytes) {
        Ok(doc) => doc,
        Err(_) => {
            if crate::pdf::load::trailer_has(bytes, b"/Encrypt") {
                return Ok(SecurityInfo {
                    encrypted: true,
                    readable: false,
                    handler: "unknown".to_string(),
                    revision: 0,
                    key_bits: 0,
                    needs_password: true,
                    permissions: None,
                });
            }
            return Err(CoreError::new(ErrorCode::Damaged)
                .with_message("The file could not be parsed to read its security handler."));
        }
    };

    let Some(encrypt_value) = objects::trailer_get(&doc, b"Encrypt") else {
        return Ok(SecurityInfo::unencrypted());
    };
    let Some(dict) = objects::dict_of(&doc, encrypt_value) else {
        return Ok(SecurityInfo {
            encrypted: true,
            readable: false,
            handler: "unknown".to_string(),
            revision: 0,
            key_bits: 0,
            needs_password: true,
            permissions: None,
        });
    };

    let handler = handler_name(dict);
    let revision = objects::get_int(dict, b"R").unwrap_or(0) as i32;
    let key_bits = match objects::get_int(dict, b"Length") {
        Some(length) if length > 0 => length as u32,
        _ => objects::get_int(dict, b"KeyLength").unwrap_or(0).max(0) as u32 * 8,
    };
    let permissions = objects::get_int(dict, b"P")
        .map(|value| PermissionSet::from_p(value as i32));
    let u = objects::get_string_bytes(dict, b"U").map(|bytes| bytes.to_vec());
    let needs_password = match &u {
        Some(u) if u.len() >= 48 && handler == HANDLER_NAME => {
            let hash = hash_r6(&[], &u[0..8], &[]);
            hash[..] != u[0..32]
        }
        _ => true,
    };

    if let Some(password) = password {
        if handler == HANDLER_NAME {
            let _key = derive_file_key(dict, password)?;
        } else {
            return Err(unsupported_handler(&handler));
        }
    }

    Ok(SecurityInfo {
        encrypted: true,
        readable: true,
        handler,
        revision,
        key_bits,
        needs_password,
        permissions,
    })
}

/// Verifies `password`, derives the file key and decrypts every object.
///
/// Returns the permissions the file declares. Removes `/Encrypt` from the
/// trailer so the document is now a plain one.
pub fn decrypt_document(doc: &mut Document, password: &str) -> CoreResult<PermissionSet> {
    let encrypt_id = objects::trailer_get(doc, b"Encrypt").and_then(objects::object_id);
    let encrypt_value = match objects::trailer_get(doc, b"Encrypt") {
        Some(value) => value.clone(),
        None => return Ok(PermissionSet::all()),
    };
    let dict = objects::dict_of(doc, &encrypt_value)
        .ok_or_else(|| {
            CoreError::new(ErrorCode::Unsupported)
                .with_message("The /Encrypt entry is not a dictionary. The file can still be viewed.")
                .with_detail("encrypt_not_dictionary")
        })?
        .clone();
    let handler = handler_name(&dict);
    if handler != HANDLER_NAME {
        return Err(unsupported_handler(&handler));
    }

    let file_key = derive_file_key(&dict, password)?;
    let p = objects::get_int(&dict, b"P").unwrap_or(-1) as i32;
    verify_perms(&dict, &file_key, p)?;

    let ids: Vec<ObjectId> = doc.objects.keys().copied().collect();
    for id in ids {
        if Some(id) == encrypt_id {
            continue;
        }
        if let Some(object) = doc.objects.get_mut(&id) {
            decrypt_object(object, &file_key)?;
        }
    }
    objects::dict_remove(&mut doc.trailer, b"Encrypt");
    Ok(PermissionSet::from_p(p))
}

// ---------------------------------------------------------------------------
// Algorithm 2.B
// ---------------------------------------------------------------------------

fn truncate_password(password: &str) -> Vec<u8> {
    let mut bytes = password.as_bytes().to_vec();
    bytes.truncate(127);
    bytes
}

/// ISO 32000-2 Algorithm 2.B (revision 6 password hash).
fn hash_r6(password: &[u8], salt: &[u8], user_key: &[u8]) -> [u8; 32] {
    let mut input = Vec::with_capacity(password.len() + salt.len() + user_key.len());
    input.extend_from_slice(password);
    input.extend_from_slice(salt);
    input.extend_from_slice(user_key);
    let mut k = libellus_sign::kdf::sha256(&input);

    let mut round = 0u32;
    loop {
        let mut k1 = Vec::with_capacity((password.len() + 32 + user_key.len()) * 64);
        for _ in 0..64 {
            k1.extend_from_slice(password);
            k1.extend_from_slice(&k);
            k1.extend_from_slice(user_key);
        }
        let e = match libellus_sign::cipher::aes_cbc_encrypt_blocks(&k[0..16], &k[16..32], &k1) {
            Ok(e) => e,
            Err(_) => return k,
        };
        let mut selector: u32 = 0;
        for byte in e.iter().take(16) {
            selector = (selector * 256 + u32::from(*byte)) % 3;
        }
        let next = match selector {
            0 => {
                let digest = libellus_sign::kdf::sha256(&e);
                let mut out = [0u8; 32];
                out.copy_from_slice(&digest);
                out
            }
            1 => {
                let digest = libellus_sign::kdf::sha384(&e);
                let mut out = [0u8; 32];
                out.copy_from_slice(&digest[0..32]);
                out
            }
            _ => {
                let digest = libellus_sign::kdf::sha512(&e);
                let mut out = [0u8; 32];
                out.copy_from_slice(&digest[0..32]);
                out
            }
        };
        k = next;
        round = round.saturating_add(1);
        let last = e.last().copied().unwrap_or(0);
        if round >= 64 && u32::from(last) <= round.saturating_sub(32) {
            break;
        }
        if round > 512 {
            break;
        }
    }
    k
}

/// Derives the file key from `password` (user first, then owner).
fn derive_file_key(dict: &Dictionary, password: &str) -> CoreResult<[u8; 32]> {
    let password = truncate_password(password);
    let u = string_field(dict, b"U")?;
    let o = string_field(dict, b"O")?;
    if u.len() < 48 || o.len() < 48 {
        return Err(CoreError::new(ErrorCode::Damaged)
            .with_message("The /Encrypt dictionary's /U or /O entry is too short.")
            .with_detail(format!("u={} o={}", u.len(), o.len())));
    }
    let ue = string_field(dict, b"UE")?;
    let oe = string_field(dict, b"OE")?;
    if ue.len() < 32 || oe.len() < 32 {
        return Err(CoreError::new(ErrorCode::Damaged)
            .with_message("The /Encrypt dictionary's /UE or /OE entry is too short."));
    }

    let user_hash = hash_r6(&password, &u[0..8], &[]);
    if user_hash[..] == u[0..32] {
        let key = hash_r6(&password, &u[32..40], &[]);
        let plain = libellus_sign::cipher::aes_cbc_decrypt_blocks(&key, &[0u8; 16], &ue[0..32])
            .map_err(crypto_error)?;
        return to_file_key(&plain);
    }

    let owner_hash = hash_r6(&password, &o[0..8], &u[0..48]);
    if owner_hash[..] == o[0..32] {
        let key = hash_r6(&password, &o[32..40], &u[0..48]);
        let plain = libellus_sign::cipher::aes_cbc_decrypt_blocks(&key, &[0u8; 16], &oe[0..32])
            .map_err(crypto_error)?;
        return to_file_key(&plain);
    }

    Err(CoreError::new(ErrorCode::WrongPassword)
        .with_message("That password did not decrypt the file.")
        .with_detail("no user or owner password hash matched"))
}

fn verify_perms(dict: &Dictionary, file_key: &[u8; 32], p: i32) -> CoreResult<()> {
    let Some(perms) = objects::get_string_bytes(dict, b"Perms") else {
        return Ok(());
    };
    if perms.len() < 16 {
        return Err(CoreError::new(ErrorCode::WrongPassword)
            .with_message("That password did not decrypt the file.")
            .with_detail("perms entry too short"));
    }
    let plain = libellus_sign::cipher::aes256_ecb_decrypt_block(file_key, &perms[0..16])
        .map_err(crypto_error)?;
    if &plain[9..12] != &b"adb"[..] {
        return Err(CoreError::new(ErrorCode::WrongPassword)
            .with_message("That password did not decrypt the file.")
            .with_detail("perms marker mismatch"));
    }
    let stored = i32::from_le_bytes([plain[0], plain[1], plain[2], plain[3]]);
    if stored != p {
        return Err(CoreError::new(ErrorCode::WrongPassword)
            .with_message("That password did not decrypt the file.")
            .with_detail("perms P mismatch"));
    }
    Ok(())
}

fn to_file_key(bytes: &[u8]) -> CoreResult<[u8; 32]> {
    if bytes.len() < 32 {
        return Err(CoreError::new(ErrorCode::Damaged)
            .with_message("The file key decrypted to fewer than 32 bytes."));
    }
    let mut key = [0u8; 32];
    key.copy_from_slice(&bytes[0..32]);
    Ok(key)
}

// ---------------------------------------------------------------------------
// Object walk
// ---------------------------------------------------------------------------

fn encrypt_object(object: &mut Object, key: &[u8; 32]) -> CoreResult<()> {
    match object {
        Object::String(bytes, _) => {
            *bytes = encrypt_bytes(key, bytes)?;
        }
        Object::Array(items) => {
            for item in items {
                encrypt_object(item, key)?;
            }
        }
        Object::Dictionary(dict) => {
            for (_, value) in dict.iter_mut() {
                encrypt_object(value, key)?;
            }
        }
        Object::Stream(stream) => {
            stream.content = encrypt_bytes(key, &stream.content)?;
            let length = stream.content.len() as i64;
            for (_, value) in stream.dict.iter_mut() {
                encrypt_object(value, key)?;
            }
            stream
                .dict
                .set(b"Length".as_slice(), Object::Integer(length));
        }
        _ => {}
    }
    Ok(())
}

fn decrypt_object(object: &mut Object, key: &[u8; 32]) -> CoreResult<()> {
    match object {
        Object::String(bytes, _) => {
            *bytes = decrypt_bytes(key, bytes)?;
        }
        Object::Array(items) => {
            for item in items {
                decrypt_object(item, key)?;
            }
        }
        Object::Dictionary(dict) => {
            for (_, value) in dict.iter_mut() {
                decrypt_object(value, key)?;
            }
        }
        Object::Stream(stream) => {
            if objects::get_name(&stream.dict, b"Type") == Some("XRef") {
                return Ok(());
            }
            stream.content = decrypt_bytes(key, &stream.content)?;
            let length = stream.content.len() as i64;
            for (_, value) in stream.dict.iter_mut() {
                decrypt_object(value, key)?;
            }
            stream
                .dict
                .set(b"Length".as_slice(), Object::Integer(length));
        }
        _ => {}
    }
    Ok(())
}

fn encrypt_bytes(key: &[u8; 32], plain: &[u8]) -> CoreResult<Vec<u8>> {
    let mut iv = [0u8; 16];
    random_bytes(&mut iv)?;
    let cipher = libellus_sign::cipher::aes_cbc_encrypt(key, &iv, plain).map_err(crypto_error)?;
    let mut out = Vec::with_capacity(16 + cipher.len());
    out.extend_from_slice(&iv);
    out.extend_from_slice(&cipher);
    Ok(out)
}

fn decrypt_bytes(key: &[u8; 32], data: &[u8]) -> CoreResult<Vec<u8>> {
    if data.len() < 32 || (data.len() - 16) % 16 != 0 {
        return Err(CoreError::new(ErrorCode::Damaged)
            .with_message("An encrypted string or stream is not a whole number of cipher blocks.")
            .with_detail(format!("len={}", data.len())));
    }
    libellus_sign::cipher::aes_cbc_decrypt(key, &data[0..16], &data[16..]).map_err(crypto_error)
}

fn aes_encrypt_blocks(key: &[u8], iv: &[u8], data: &[u8]) -> CoreResult<Vec<u8>> {
    libellus_sign::cipher::aes_cbc_encrypt_blocks(key, iv, data).map_err(crypto_error)
}

fn random_bytes(out: &mut [u8]) -> CoreResult<()> {
    getrandom::getrandom(out).map_err(|error| {
        CoreError::new(ErrorCode::Internal)
            .with_message("The operating system's random generator failed, so encryption was not attempted.")
            .with_detail(error.to_string())
    })
}

fn crypto_error(error: libellus_sign::SignError) -> CoreError {
    CoreError::new(ErrorCode::Internal)
        .with_message("The encryption primitive failed.")
        .with_detail(error.to_string())
}

fn string_field(dict: &Dictionary, key: &[u8]) -> CoreResult<Vec<u8>> {
    objects::get_string_bytes(dict, key)
        .map(|bytes| bytes.to_vec())
        .ok_or_else(|| {
            CoreError::new(ErrorCode::Damaged)
                .with_message(format!(
                    "The /Encrypt dictionary has no /{} entry.",
                    String::from_utf8_lossy(key)
                ))
                .with_detail("encrypt_missing_field")
        })
}

fn handler_name(dict: &Dictionary) -> String {
    if let Some(cf) = objects::dict_get(dict, b"CF").and_then(|value| match value {
        Object::Dictionary(cf) => Some(cf),
        _ => None,
    }) {
        if let Some(stdcf) = objects::dict_get(cf, b"StdCF").and_then(|value| match value {
            Object::Dictionary(stdcf) => Some(stdcf),
            _ => None,
        }) {
            if let Some(cfm) = objects::get_name(stdcf, b"CFM") {
                return match cfm {
                    "AESV3" => HANDLER_NAME.to_string(),
                    "AESV2" => "AES-128".to_string(),
                    "V2" => "RC4-128".to_string(),
                    other => other.to_string(),
                };
            }
        }
    }
    let v = objects::get_int(dict, b"V").unwrap_or(0);
    match v {
        5 => "AES-256".to_string(),
        4 => "RC4-or-AES-128".to_string(),
        2 | 3 => "RC4".to_string(),
        _ => "unknown".to_string(),
    }
}

fn unsupported_handler(handler: &str) -> CoreError {
    CoreError::new(ErrorCode::Unsupported)
        .with_message("This PDF uses an encryption handler this build cannot open. The file can still be viewed.")
        .with_detail(format!("handler={handler}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain_document() -> Document {
        let mut doc = Document::with_version("1.7");
        let pages_id = objects::reserve_id(&mut doc);
        let mut pages = Dictionary::new();
        objects::set_object(&mut pages, b"Type", objects::name_object("Pages"));
        objects::set_object(&mut pages, b"Kids", objects::array_object(Vec::new()));
        objects::set_object(&mut pages, b"Count", objects::integer_object(0));
        objects::set_object_at(&mut doc, pages_id, objects::dict_object(pages));
        let mut catalog = Dictionary::new();
        objects::set_object(&mut catalog, b"Type", objects::name_object("Catalog"));
        objects::set_ref(&mut catalog, b"Pages", pages_id);
        let catalog_id = objects::add_object(&mut doc, objects::dict_object(catalog));
        objects::trailer_set(&mut doc, b"Root", objects::ref_of(catalog_id));
        let info_id = objects::add_object(
            &mut doc,
            objects::dict_object({
                let mut info = Dictionary::new();
                objects::set_object(&mut info, b"Title", objects::string_object(b"Secret".to_vec()));
                info
            }),
        );
        objects::trailer_set(&mut doc, b"Info", objects::ref_of(info_id));
        doc
    }

    #[test]
    fn permission_bits_round_trip() {
        let all = PermissionSet::all();
        assert!(all.print && all.copy && all.edit && all.annotate);
        assert_eq!(PermissionSet::from_p(all.to_p()), all);

        let restricted = PermissionSet {
            print: false,
            copy: false,
            edit: false,
            annotate: true,
        };
        let p = restricted.to_p();
        let back = PermissionSet::from_p(p);
        assert!(!back.print && !back.copy && !back.edit);
        assert_eq!(p & 3, 0, "bits 1-2 must be zero");
        assert_eq!(p as u32 & 0xC0, 0xC0, "bits 7-8 must be one");
    }

    #[test]
    fn encrypting_then_decrypting_restores_the_strings() {
        let mut doc = plain_document();
        let spec = EncryptionSpec::new("open sesame").with_permissions(PermissionSet {
            print: false,
            copy: false,
            edit: false,
            annotate: true,
        });
        let report = encrypt(&mut doc, &spec).expect("encrypt");
        assert_eq!(report.handler, "AES-256");
        assert!(objects::trailer_get(&doc, b"Encrypt").is_some());

        let wrong = decrypt_document(&mut doc, "wrong").expect_err("wrong password");
        assert_eq!(wrong.code, ErrorCode::WrongPassword);

        let permissions = decrypt_document(&mut doc, "open sesame").expect("decrypt");
        assert!(!permissions.print && !permissions.copy && !permissions.edit);
        assert!(objects::trailer_get(&doc, b"Encrypt").is_none());

        let info = objects::trailer_get(&doc, b"Info")
            .and_then(objects::object_id)
            .and_then(|id| objects::dictionary_of(&doc, id))
            .expect("info");
        assert_eq!(
            objects::get_string_bytes(info, b"Title").map(|b| b.to_vec()),
            Some(b"Secret".to_vec())
        );
    }

    #[test]
    fn an_empty_user_password_needs_no_password_to_open() {
        let mut doc = plain_document();
        let spec = EncryptionSpec {
            user_password: String::new(),
            owner_password: Some("owner".to_string()),
            permissions: PermissionSet {
                print: false,
                copy: true,
                edit: false,
                annotate: true,
            },
        };
        encrypt(&mut doc, &spec).expect("encrypt");
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).expect("serialise");
        let info = inspect(&bytes, None).expect("inspect");
        assert!(info.encrypted);
        assert!(!info.needs_password);
        assert_eq!(info.handler, "AES-256");
        let permissions = info.permissions.expect("permissions");
        assert!(!permissions.print && permissions.copy && !permissions.edit);
    }
}
