//! FR-105: certificate signatures as the last step of the single write path.
//!
//! [`reserve`] adds a `/Sig` field annotation and its signature dictionary
//! with a fixed-size `/Contents` placeholder before the document is
//! serialised. [`apply`] then serialises, locates the hole, computes
//! `/ByteRange` around it, and repeats until the range written in the file
//! equals the offsets the serialiser actually produced. Only then is the
//! digest signed, and the CMS `SignedData` hex is written into the hole. The
//! finished bytes go to [`crate::pdf::atomic`], never to a second writer.
//!
//! [`verify`] reads a saved file back: it checks the byte range against the
//! file length, hashes exactly the bytes the range names, and asks
//! `libellus-sign` whether the digest matches and whose certificate signed
//! it. It never reports a certificate as trusted, because no trust store is
//! bundled.

use lopdf::{Dictionary, Document, Object, ObjectId, StringFormat};

use crate::error::{CoreError, CoreResult, ErrorCode};
use crate::geom::PdfRect;
use crate::pdf::objects::{
    add_object, array_from_rect, array_object, catalog_id, dict_get, dict_object, dictionary_mut,
    dictionary_of, get_array, get_name, get_string_bytes, integer_object, name_object, ref_of,
    set_object, string_bytes, string_object,
};

/// The `/Contents` placeholder's size in bytes. A 2048-bit RSA signature with
/// its certificate is a few kilobytes of DER; 8 KiB leaves room for a 4096-bit
/// signer and its chain with one level to spare.
pub const SIGNATURE_HOLE_BYTES: usize = 8192;

/// The one subfilter this module writes.
pub const SIGNATURE_SUBFILTER: &str = "adbe.pkcs7.detached";

/// The one honest statement about what a signature here proves.
pub const SIGNATURE_LIMITATION: &str = "The signature is a detached PKCS#7 SignedData over SHA-256 with RSA PKCS#1 v1.5, placed in a /Sig field whose /ByteRange covers every byte except the signature hole. Verification answers whether the digest matches the signed bytes and which certificate signed it; it does not say the certificate is trusted, because no trust store is bundled. PKCS#12 files encrypted with RC2 and keys that are not RSA are refused rather than converted.";

/// Where the signature field sits and what its dictionary says. The signer's
/// key is not part of this: [`reserve`] needs none, which is what lets the
/// layout be tested without a certificate.
#[derive(Debug, Clone, PartialEq)]
pub struct SignatureLayout {
    /// 1-based output page number.
    pub page: u32,
    /// Page-space rectangle of the visible signature field.
    pub rect: PdfRect,
    /// The field's `/T` name.
    pub field_name: String,
    pub reason: Option<String>,
    pub location: Option<String>,
    /// The signing time written to `/M`. The CLI reads no clock.
    pub date: String,
    /// `/Name`, resolved by the caller (usually the certificate's subject).
    pub name: String,
}

/// What to sign: a layout and the signer whose key signs it.
#[derive(Clone)]
pub struct SignatureSpec {
    pub layout: SignatureLayout,
    pub signer: libellus_sign::Signer,
}

impl std::fmt::Debug for SignatureSpec {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SignatureSpec")
            .field("layout", &self.layout)
            .finish_non_exhaustive()
    }
}

/// Builds one spec from a PKCS#12 file, a password and a field layout.
///
/// The GUI must not have to depend on `libellus-sign` just to construct a
/// `Signer`: this crate already does. Keeping construction here also means the
/// GUI and the CLI refuse the same certificate with the same sentence, because
/// both call this function rather than each opening the file itself.
pub fn spec_from_pkcs12(
    layout: SignatureLayout,
    pkcs12: &[u8],
    password: &str,
) -> CoreResult<SignatureSpec> {
    let signer = libellus_sign::Signer::from_pkcs12(pkcs12, password).map_err(|error| {
        CoreError::new(ErrorCode::Unsupported)
            .with_message(format!(
                "The signing certificate could not be opened: {}",
                error.message
            ))
            .with_detail(error.code)
    })?;
    Ok(SignatureSpec { layout, signer })
}

/// Builds one spec around a signer that was created elsewhere — for example
/// one whose key stays in the Windows certificate store. The layout and the
/// signer are the whole spec; nothing is opened or read here.
pub fn spec_from_signer(layout: SignatureLayout, signer: libellus_sign::Signer) -> SignatureSpec {
    SignatureSpec { layout, signer }
}

/// The objects [`reserve`] added, so [`apply`] can find the signature
/// dictionary again after serialisation.
#[derive(Debug, Clone)]
pub struct ReservedSignature {
    pub sig_id: ObjectId,
    pub widget_id: ObjectId,
    pub field: String,
    pub page: u32,
}

/// What one signature wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignatureReport {
    pub field: String,
    pub page: u32,
    pub byte_range: [i64; 4],
    pub contents_bytes: usize,
    pub cms_bytes: usize,
    pub digest_algorithm: String,
    pub subject: String,
    pub serial_hex: String,
    pub signing_time: String,
    pub subfilter: String,
}

/// What verification found in a saved file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignatureVerification {
    pub field: String,
    pub matches: bool,
    pub subject: String,
    pub serial_hex: String,
    /// From signed attributes when present, otherwise the `/M` entry.
    pub signing_time: Option<String>,
    pub digest_algorithm: String,
    pub byte_range: [i64; 4],
    pub has_signed_attributes: bool,
    pub subfilter: Option<String>,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignatureRefusal {
    PageNotFound { page: u32 },
    InvalidRect,
    FieldNameEmpty,
    HoleNotFound,
    HoleNotUnique,
    ByteRangeNotStable,
    SignatureTooLarge { cms_bytes: usize, capacity: usize },
    SignatureFieldNotFound,
    ByteRangeInvalid { reason: String },
    ContentsInvalid { reason: String },
    SignerRejected { code: String, message: String },
    VerificationRejected { code: String, message: String },
    DigestMismatch { subject: String },
}

impl SignatureRefusal {
    pub fn code(&self) -> String {
        match self {
            Self::PageNotFound { .. } => "page_not_found".to_string(),
            Self::InvalidRect => "invalid_rect".to_string(),
            Self::FieldNameEmpty => "empty_field_name".to_string(),
            Self::HoleNotFound => "signature_hole_not_found".to_string(),
            Self::HoleNotUnique => "signature_hole_not_unique".to_string(),
            Self::ByteRangeNotStable => "byte_range_not_stable".to_string(),
            Self::SignatureTooLarge { .. } => "signature_too_large".to_string(),
            Self::SignatureFieldNotFound => "signature_not_found".to_string(),
            Self::ByteRangeInvalid { .. } => "byte_range_invalid".to_string(),
            Self::ContentsInvalid { .. } => "contents_invalid".to_string(),
            Self::SignerRejected { code, .. } => code.clone(),
            Self::VerificationRejected { code, .. } => code.clone(),
            Self::DigestMismatch { .. } => "signature_mismatch".to_string(),
        }
    }

    pub fn message(&self) -> String {
        match self {
            Self::PageNotFound { page } => {
                format!("There is no page {page} to sign.")
            }
            Self::InvalidRect => {
                "The signature field needs a finite rectangle with positive width and height."
                    .to_string()
            }
            Self::FieldNameEmpty => "The signature field needs a non-empty name.".to_string(),
            Self::HoleNotFound => {
                "The signature placeholder is not in the serialised bytes, so no byte range can be computed."
                    .to_string()
            }
            Self::HoleNotUnique => {
                "The signature placeholder appears more than once in the serialised bytes, so the hole is ambiguous."
                    .to_string()
            }
            Self::ByteRangeNotStable => {
                "The byte range did not settle on a fixed value across serialisations, so nothing was signed."
                    .to_string()
            }
            Self::SignatureTooLarge {
                cms_bytes,
                capacity,
            } => format!(
                "The signature is {cms_bytes} bytes and the placeholder holds {capacity}. The certificate chain is too large for this hole."
            ),
            Self::SignatureFieldNotFound => {
                "The file carries no /Sig field with a /ByteRange and /Contents.".to_string()
            }
            Self::ByteRangeInvalid { reason } => {
                format!("The signature's /ByteRange is not usable: {reason}")
            }
            Self::ContentsInvalid { reason } => {
                format!("The signature's /Contents is not usable: {reason}")
            }
            Self::SignerRejected { message, .. } => message.clone(),
            Self::VerificationRejected { message, .. } => message.clone(),
            Self::DigestMismatch { subject } => format!(
                "The signature does not match the document bytes. The certificate names {subject}."
            ),
        }
    }

    pub fn error(&self) -> CoreError {
        CoreError::new(ErrorCode::Unsupported)
            .with_message(self.message())
            .with_detail(self.code())
    }

    fn from_signer(error: libellus_sign::SignError) -> Self {
        Self::SignerRejected {
            code: error.code.to_string(),
            message: error.message,
        }
    }

    fn from_verifier(error: libellus_sign::SignError) -> Self {
        Self::VerificationRejected {
            code: error.code.to_string(),
            message: error.message,
        }
    }
}

/// Adds the `/Sig` field and its signature dictionary with a zeroed
/// `/Contents` placeholder.
pub fn reserve(
    doc: &mut Document,
    pages: &[ObjectId],
    layout: &SignatureLayout,
) -> CoreResult<ReservedSignature> {
    let page_index = layout.page.saturating_sub(1) as usize;
    let page_id = *pages
        .get(page_index)
        .ok_or_else(|| SignatureRefusal::PageNotFound { page: layout.page }.error())?;
    if layout.page == 0 {
        return Err(SignatureRefusal::PageNotFound { page: layout.page }.error());
    }
    if !layout.rect.llx.is_finite()
        || !layout.rect.lly.is_finite()
        || !layout.rect.urx.is_finite()
        || !layout.rect.ury.is_finite()
        || layout.rect.width() <= 0.0
        || layout.rect.height() <= 0.0
    {
        return Err(SignatureRefusal::InvalidRect.error());
    }
    let field = layout.field_name.trim().to_string();
    if field.is_empty() {
        return Err(SignatureRefusal::FieldNameEmpty.error());
    }

    let mut signature = Dictionary::new();
    set_object(&mut signature, b"Type", name_object("Sig"));
    set_object(&mut signature, b"Filter", name_object("Adobe.PPKLite"));
    set_object(
        &mut signature,
        b"SubFilter",
        name_object(SIGNATURE_SUBFILTER),
    );
    set_object(
        &mut signature,
        b"ByteRange",
        array_object(vec![
            integer_object(0),
            integer_object(0),
            integer_object(0),
            integer_object(0),
        ]),
    );
    set_object(
        &mut signature,
        b"Contents",
        Object::String(vec![0u8; SIGNATURE_HOLE_BYTES], StringFormat::Hexadecimal),
    );
    if !layout.date.trim().is_empty() {
        set_object(
            &mut signature,
            b"M",
            string_object(pdf_date(&layout.date).into_bytes()),
        );
    }
    if let Some(reason) = &layout.reason {
        set_object(&mut signature, b"Reason", string_object(reason.as_bytes().to_vec()));
    }
    if let Some(location) = &layout.location {
        set_object(
            &mut signature,
            b"Location",
            string_object(location.as_bytes().to_vec()),
        );
    }
    set_object(&mut signature, b"Name", string_object(layout.name.clone().into_bytes()));
    let sig_id = add_object(doc, dict_object(signature));

    let mut widget = Dictionary::new();
    set_object(&mut widget, b"Type", name_object("Annot"));
    set_object(&mut widget, b"Subtype", name_object("Widget"));
    set_object(&mut widget, b"FT", name_object("Sig"));
    set_object(&mut widget, b"T", string_object(field.as_bytes().to_vec()));
    set_object(&mut widget, b"V", ref_of(sig_id));
    set_object(
        &mut widget,
        b"Rect",
        array_object(array_from_rect(layout.rect)),
    );
    // Print (4) and Lock (128): the mark prints and the field stays with it.
    set_object(&mut widget, b"F", integer_object(132));
    set_object(&mut widget, b"P", ref_of(page_id));
    let widget_id = add_object(doc, dict_object(widget));

    append_annotation(doc, page_id, widget_id)?;
    push_acroform_field(doc, widget_id)?;

    Ok(ReservedSignature {
        sig_id,
        widget_id,
        field,
        page: layout.page,
    })
}

/// Serialises until `/ByteRange` matches the hole the serialiser produced,
/// signs the two ranges, and writes the CMS hex into the hole.
pub fn apply(
    doc: &mut Document,
    reserved: &ReservedSignature,
    spec: &SignatureSpec,
) -> CoreResult<(Vec<u8>, SignatureReport)> {
    let placeholder = contents_placeholder();
    let needle = placeholder.as_bytes();
    let mut written: Option<[i64; 4]> = None;
    let mut settled: Option<(Vec<u8>, usize, usize)> = None;

    for _ in 0..8 {
        let bytes = crate::pdf::save::serialise(doc)?;
        let start = find_unique(&bytes, needle)?;
        let end = start + needle.len();
        let total = bytes.len();
        let range = [
            0i64,
            i64::try_from(start).map_err(|_| SignatureRefusal::ByteRangeNotStable.error())?,
            i64::try_from(end).map_err(|_| SignatureRefusal::ByteRangeNotStable.error())?,
            i64::try_from(total - end)
                .map_err(|_| SignatureRefusal::ByteRangeNotStable.error())?,
        ];
        if written == Some(range) {
            settled = Some((bytes, start, end));
            break;
        }
        set_byte_range(doc, reserved.sig_id, range)?;
        written = Some(range);
    }

    let Some((mut bytes, start, end)) = settled else {
        return Err(SignatureRefusal::ByteRangeNotStable.error());
    };

    let cms = spec
        .signer
        .sign_ranges(&[&bytes[..start], &bytes[end..]])
        .map_err(|error| SignatureRefusal::from_signer(error).error())?;
    if cms.len() > SIGNATURE_HOLE_BYTES {
        return Err(SignatureRefusal::SignatureTooLarge {
            cms_bytes: cms.len(),
            capacity: SIGNATURE_HOLE_BYTES,
        }
        .error());
    }
    let hex = libellus_sign::hex_upper(&cms);
    let hex_bytes = hex.as_bytes();
    // The placeholder is `<` then 2 * SIGNATURE_HOLE_BYTES zeros then `>`.
    // The CMS replaces the leading hex characters; the rest stay zero, which
    // is the conventional padding inside /Contents.
    bytes[start + 1..start + 1 + hex_bytes.len()].copy_from_slice(hex_bytes);

    let report = SignatureReport {
        field: reserved.field.clone(),
        page: reserved.page,
        byte_range: written.ok_or_else(|| SignatureRefusal::ByteRangeNotStable.error())?,
        contents_bytes: SIGNATURE_HOLE_BYTES,
        cms_bytes: cms.len(),
        digest_algorithm: "sha256".to_string(),
        subject: spec.signer.subject().to_string(),
        serial_hex: spec.signer.serial_hex(),
        signing_time: spec.layout.date.clone(),
        subfilter: SIGNATURE_SUBFILTER.to_string(),
    };
    Ok((bytes, report))
}

/// Verifies the first `/Sig` field in a saved file.
pub fn verify(bytes: &[u8]) -> CoreResult<SignatureVerification> {
    let context = crate::pdf::load::load_bytes(bytes, None)?;
    let doc = &context.doc;
    let catalog = catalog_id(doc).ok_or_else(|| internal("The file has no catalog."))?;
    let acroform = dictionary_of(doc, catalog)
        .and_then(|catalog| dict_get(catalog, b"AcroForm"))
        .and_then(|object| crate::pdf::objects::dict_of(doc, object));
    let fields = acroform
        .and_then(|form| get_array(form, b"Fields"))
        .ok_or_else(|| SignatureRefusal::SignatureFieldNotFound.error())?;

    let mut found: Option<(String, &Dictionary)> = None;
    for field in fields {
        let Some(dict) = crate::pdf::objects::dict_of(doc, field) else {
            continue;
        };
        let Some(value) = dict_get(dict, b"V").and_then(|object| crate::pdf::objects::dict_of(doc, object)) else {
            continue;
        };
        if dict_get(value, b"ByteRange").is_some() && dict_get(value, b"Contents").is_some() {
            let name = get_string_bytes(dict, b"T")
                .map(|raw| String::from_utf8_lossy(raw).into_owned())
                .unwrap_or_default();
            found = Some((name, value));
            break;
        }
    }
    let (field, signature) =
        found.ok_or_else(|| SignatureRefusal::SignatureFieldNotFound.error())?;

    let range = byte_range(signature)?;
    let [a, b, c, d] = range;
    let total = i64::try_from(bytes.len())
        .map_err(|_| SignatureRefusal::ByteRangeInvalid { reason: "the file is too large".to_string() }.error())?;
    if a != 0 {
        return Err(SignatureRefusal::ByteRangeInvalid {
            reason: format!("the first offset is {a}, not 0"),
        }
        .error());
    }
    if b < 0 || d < 0 || c <= b || c.checked_add(d) != Some(total) {
        return Err(SignatureRefusal::ByteRangeInvalid {
            reason: format!("{range:?} does not cover the {total} bytes of the file"),
        }
        .error());
    }
    let (start, hole_end) = (b as usize, c as usize);
    if hole_end > bytes.len() || bytes.get(start) != Some(&b'<') || bytes.get(hole_end - 1) != Some(&b'>') {
        return Err(SignatureRefusal::ByteRangeInvalid {
            reason: "the hole does not sit on a hex string".to_string(),
        }
        .error());
    }

    let contents = get_string_bytes(signature, b"Contents").ok_or_else(|| {
        SignatureRefusal::ContentsInvalid { reason: "the /Contents entry is not a string".to_string() }.error()
    })?;
    if hole_end - start != contents.len() * 2 + 2 {
        return Err(SignatureRefusal::ByteRangeInvalid {
            reason: format!(
                "the hole is {} bytes and /Contents holds {} bytes",
                hole_end - start,
                contents.len()
            ),
        }
        .error());
    }

    let cms = exact_der(contents)?;
    let verification = libellus_sign::verify_detached(cms, &[&bytes[..start], &bytes[hole_end..]])
        .map_err(|error| SignatureRefusal::from_verifier(error).error())?;

    if !verification.matches {
        return Err(SignatureRefusal::DigestMismatch {
            subject: verification.subject,
        }
        .error());
    }

    let signing_time = verification.signing_time.clone().or_else(|| {
        get_string_bytes(signature, b"M").map(|raw| String::from_utf8_lossy(raw).into_owned())
    });
    let subfilter = get_name(signature, b"SubFilter").map(str::to_string);
    let reason = get_string_bytes(signature, b"Reason")
        .map(|raw| String::from_utf8_lossy(raw).into_owned());

    Ok(SignatureVerification {
        field,
        matches: verification.matches,
        subject: verification.subject,
        serial_hex: verification.serial_hex,
        signing_time,
        digest_algorithm: verification.digest_algorithm,
        byte_range: range,
        has_signed_attributes: verification.has_signed_attributes,
        subfilter,
        reason,
    })
}

fn byte_range(signature: &Dictionary) -> CoreResult<[i64; 4]> {
    let array = get_array(signature, b"ByteRange").ok_or_else(|| {
        SignatureRefusal::ByteRangeInvalid {
            reason: "the /ByteRange entry is missing".to_string(),
        }
        .error()
    })?;
    if array.len() != 4 {
        return Err(SignatureRefusal::ByteRangeInvalid {
            reason: format!("the /ByteRange has {} entries, not 4", array.len()),
        }
        .error());
    }
    let mut out = [0i64; 4];
    for (slot, item) in out.iter_mut().zip(array) {
        match item {
            Object::Integer(value) => *slot = *value,
            _ => {
                return Err(SignatureRefusal::ByteRangeInvalid {
                    reason: "a /ByteRange entry is not an integer".to_string(),
                }
                .error());
            }
        }
    }
    Ok(out)
}

/// The exact DER bytes at the start of `contents`, with zero padding ignored.
fn exact_der(contents: &[u8]) -> CoreResult<&[u8]> {
    let (_, _, rest) = libellus_sign::der::read_tlv(contents).map_err(|error| {
        SignatureRefusal::ContentsInvalid {
            reason: error.message,
        }
        .error()
    })?;
    let used = contents.len() - rest.len();
    if used == 0 {
        return Err(SignatureRefusal::ContentsInvalid {
            reason: "the /Contents string is empty".to_string(),
        }
        .error());
    }
    Ok(&contents[..used])
}

fn contents_placeholder() -> String {
    format!("<{}>", "00".repeat(SIGNATURE_HOLE_BYTES))
}

fn set_byte_range(doc: &mut Document, sig_id: ObjectId, range: [i64; 4]) -> CoreResult<()> {
    let dictionary = dictionary_mut(doc, sig_id)
        .ok_or_else(|| internal("The signature dictionary is gone."))?;
    set_object(
        dictionary,
        b"ByteRange",
        array_object(range.iter().map(|value| integer_object(*value)).collect()),
    );
    Ok(())
}

fn find_unique(haystack: &[u8], needle: &[u8]) -> CoreResult<usize> {
    let mut found: Option<usize> = None;
    for (index, byte) in haystack.iter().enumerate() {
        if *byte != needle[0] {
            continue;
        }
        let end = index + needle.len();
        if end > haystack.len() {
            break;
        }
        if &haystack[index..end] == needle {
            if found.is_some() {
                return Err(SignatureRefusal::HoleNotUnique.error());
            }
            found = Some(index);
        }
    }
    found.ok_or_else(|| SignatureRefusal::HoleNotFound.error())
}

fn append_annotation(doc: &mut Document, page_id: ObjectId, annot_id: ObjectId) -> CoreResult<()> {
    let existing = dictionary_of(doc, page_id).and_then(|page| dict_get(page, b"Annots").cloned());
    match existing {
        Some(Object::Reference(array_id)) => match doc.objects.get_mut(&array_id) {
            Some(Object::Array(array)) => {
                array.push(ref_of(annot_id));
                Ok(())
            }
            _ => Err(internal("The page's /Annots reference is not an array.")),
        },
        Some(Object::Array(mut array)) => {
            array.push(ref_of(annot_id));
            set_object(
                dictionary_mut(doc, page_id).ok_or_else(|| internal("The page dictionary is gone."))?,
                b"Annots",
                Object::Array(array),
            );
            Ok(())
        }
        Some(_) => Err(internal("The page's /Annots entry is not an array.")),
        None => {
            set_object(
                dictionary_mut(doc, page_id).ok_or_else(|| internal("The page dictionary is gone."))?,
                b"Annots",
                array_object(vec![ref_of(annot_id)]),
            );
            Ok(())
        }
    }
}

fn push_acroform_field(doc: &mut Document, field_id: ObjectId) -> CoreResult<()> {
    let catalog = catalog_id(doc).ok_or_else(|| internal("The file has no catalog."))?;
    let existing = dictionary_of(doc, catalog).and_then(|catalog| dict_get(catalog, b"AcroForm").cloned());
    let form_id = match existing {
        Some(Object::Reference(id)) => id,
        Some(Object::Dictionary(form)) => {
            let id = add_object(doc, Object::Dictionary(form));
            set_object(
                dictionary_mut(doc, catalog).ok_or_else(|| internal("The catalog is gone."))?,
                b"AcroForm",
                ref_of(id),
            );
            id
        }
        None => {
            let id = add_object(doc, Object::Dictionary(Dictionary::new()));
            set_object(
                dictionary_mut(doc, catalog).ok_or_else(|| internal("The catalog is gone."))?,
                b"AcroForm",
                ref_of(id),
            );
            id
        }
        Some(_) => return Err(internal("The /AcroForm entry is not a dictionary.")),
    };

    let fields = dictionary_of(doc, form_id).and_then(|form| dict_get(form, b"Fields").cloned());
    match fields {
        Some(Object::Reference(array_id)) => match doc.objects.get_mut(&array_id) {
            Some(Object::Array(array)) => {
                array.push(ref_of(field_id));
                Ok(())
            }
            _ => Err(internal("The AcroForm /Fields reference is not an array.")),
        },
        Some(Object::Array(mut array)) => {
            array.push(ref_of(field_id));
            set_object(
                dictionary_mut(doc, form_id).ok_or_else(|| internal("The AcroForm is gone."))?,
                b"Fields",
                Object::Array(array),
            );
            Ok(())
        }
        None => {
            set_object(
                dictionary_mut(doc, form_id).ok_or_else(|| internal("The AcroForm is gone."))?,
                b"Fields",
                array_object(vec![ref_of(field_id)]),
            );
            Ok(())
        }
        Some(_) => Err(internal("The AcroForm /Fields entry is not an array.")),
    }
}

fn pdf_date(date: &str) -> String {
    if date.starts_with("D:") {
        date.to_string()
    } else {
        format!("D:{date}")
    }
}

fn internal(message: &str) -> CoreError {
    CoreError::new(ErrorCode::Internal)
        .with_message("The signature could not be written or read.")
        .with_detail(message.to_string())
}

/// Builds a two-page document for the unit tests.
#[cfg(test)]
fn fixture() -> (Document, Vec<ObjectId>) {
    let mut doc = Document::with_version("1.7");
    let pages_id = add_object(&mut doc, Object::Null);
    let mut page_ids = Vec::new();
    for _ in 0..2 {
        let mut page = Dictionary::new();
        set_object(&mut page, b"Type", name_object("Page"));
        set_object(&mut page, b"Parent", ref_of(pages_id));
        set_object(
            &mut page,
            b"MediaBox",
            array_object(vec![
                integer_object(0),
                integer_object(0),
                integer_object(612),
                integer_object(792),
            ]),
        );
        let id = add_object(&mut doc, dict_object(page));
        page_ids.push(id);
    }
    let mut pages = Dictionary::new();
    set_object(&mut pages, b"Type", name_object("Pages"));
    set_object(&mut pages, b"Kids", array_object(page_ids.iter().map(|id| ref_of(*id)).collect()));
    set_object(&mut pages, b"Count", integer_object(2));
    doc.objects.insert(pages_id, Object::Dictionary(pages));
    let mut catalog = Dictionary::new();
    set_object(&mut catalog, b"Type", name_object("Catalog"));
    set_object(&mut catalog, b"Pages", ref_of(pages_id));
    let catalog_id = add_object(&mut doc, dict_object(catalog));
    doc.trailer.set("Root", ref_of(catalog_id));
    (doc, page_ids)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout(page: u32, rect: PdfRect) -> SignatureLayout {
        SignatureLayout {
            page,
            rect,
            field_name: "Signature1".to_string(),
            reason: Some("Approved".to_string()),
            location: None,
            date: "D:20261216120000Z".to_string(),
            name: "A. Rahman".to_string(),
        }
    }

    #[test]
    fn reserving_a_signature_adds_a_sig_field_and_an_acroform_entry() {
        let (mut doc, pages) = fixture();
        let layout = layout(2, PdfRect::new(50.0, 50.0, 250.0, 110.0));

        let reserved = reserve(&mut doc, &pages, &layout).expect("reserved");

        let page = dictionary_of(&doc, pages[1]).expect("page 2");
        let annots = get_array(page, b"Annots").expect("annots");
        assert_eq!(annots.len(), 1);
        let widget = dictionary_of(&doc, reserved.widget_id).expect("widget");
        assert_eq!(get_name(widget, b"FT"), Some("Sig"));
        assert_eq!(get_string_bytes(widget, b"T"), Some(&b"Signature1"[..]));
        let signature = dictionary_of(&doc, reserved.sig_id).expect("sig dict");
        assert_eq!(get_name(signature, b"SubFilter"), Some(SIGNATURE_SUBFILTER));
        assert_eq!(get_string_bytes(signature, b"Reason"), Some(&b"Approved"[..]));
        assert_eq!(
            get_string_bytes(signature, b"Name"),
            Some(&b"A. Rahman"[..])
        );
        let catalog = catalog_id(&doc).expect("catalog");
        let acroform = dictionary_of(&doc, catalog)
            .and_then(|catalog| dict_get(catalog, b"AcroForm"))
            .and_then(|object| crate::pdf::objects::dict_of(&doc, object))
            .expect("acroform");
        assert_eq!(get_array(acroform, b"Fields").map(Vec::len), Some(1));
    }

    #[test]
    fn a_page_that_does_not_exist_and_an_empty_rect_are_refused() {
        let (mut doc, pages) = fixture();
        let mut layout = layout(3, PdfRect::new(50.0, 50.0, 250.0, 110.0));
        let error = reserve(&mut doc, &pages, &layout).err().expect("refused");
        assert_eq!(error.detail.as_deref(), Some("page_not_found"));

        layout.page = 1;
        layout.rect = PdfRect::new(50.0, 50.0, 50.0, 110.0);
        let error = reserve(&mut doc, &pages, &layout).err().expect("refused");
        assert_eq!(error.detail.as_deref(), Some("invalid_rect"));
    }

    #[test]
    fn the_placeholder_is_found_once_in_serialised_bytes() {
        let (mut doc, pages) = fixture();
        let layout = layout(1, PdfRect::new(50.0, 50.0, 250.0, 110.0));
        reserve(&mut doc, &pages, &layout).expect("reserved");
        let bytes = crate::pdf::save::serialise(&mut doc).expect("serialised");
        let placeholder = contents_placeholder();
        let offset = find_unique(&bytes, placeholder.as_bytes()).expect("one hole");
        assert_eq!(&bytes[offset..offset + 1], b"<");
        assert_eq!(bytes[offset + placeholder.len() - 1], b'>');
    }

    #[test]
    fn verification_without_a_signature_is_refused_by_name() {
        let (mut doc, _) = fixture();
        let bytes = crate::pdf::save::serialise(&mut doc).expect("serialised");
        let error = verify(&bytes).err().expect("refused");
        assert_eq!(error.detail.as_deref(), Some("signature_not_found"));
    }
}
