//! FR-111: preflight for offset output.
//!
//! Every finding is read from the page tree and the resource dictionaries.
//! Nothing here inspects painted pixels or parses content streams, so a check
//! that needs more than the dictionary — total ink coverage — is reported as
//! unavailable with the reason instead of guessed. The `offset` profile checks
//! trim and bleed box presence, page-size consistency and spot colour spaces.

use serde::{Deserialize, Serialize};

use lopdf::{Document, Object, ObjectId};

use crate::error::{CoreError, CoreResult, ErrorCode};
use crate::geom::PdfRect;
use crate::pdf::inherit;
use crate::pdf::objects::{dict_entries, dict_get, dict_of, rect_from_array, resolve};

pub const PREFLIGHT_PROFILES: [&str; 3] = ["offset", "pdfa", "pdfx"];

pub const PREFLIGHT_LIMITATION: &str = "Preflight reads the page tree, the resource dictionaries and the page content streams. Boxes are checked for presence and containment, page sizes are compared, colour space dictionaries and painted colour operators are classified as RGB, CMYK, grey or spot, fonts are checked for an embedded font program, and image resolution is computed from each image's pixel size and its placement matrix. The pdfa profile checks the XMP pdfaid identification, encryption and JavaScript; the pdfx profile checks /GTS_PDFXVersion, the output intent and its embedded ICC profile, the trim box on every page and, for PDF/X-1a, ExtGState transparency flags. Total ink coverage and painted pixel colours are not evaluated and are reported unavailable rather than estimated; a value that cannot be read from the dictionary is reported unavailable, never guessed.";

/// Optional preflight settings (FR-69).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PreflightOptions {
    /// Image resolution threshold in DPI. `None` skips the image check.
    pub min_dpi: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Severity {
    Info,
    Warning,
    Error,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
    pub check: String,
    pub severity: Severity,
    pub page: Option<u32>,
    pub message: String,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Unavailable {
    pub check: String,
    pub page: Option<u32>,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreflightReport {
    pub profile: String,
    pub pages_checked: u32,
    pub findings: Vec<Finding>,
    pub unavailable: Vec<Unavailable>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreflightRefusal {
    UnknownProfile { profile: String },
    NoPages,
}

impl PreflightRefusal {
    pub fn code(&self) -> &'static str {
        match self {
            Self::UnknownProfile { .. } => "unknown_profile",
            Self::NoPages => "no_pages",
        }
    }

    pub fn message(&self) -> String {
        match self {
            Self::UnknownProfile { profile } => format!(
                "`{profile}` is not a preflight profile this build knows. Give one of: {}.",
                PREFLIGHT_PROFILES.join(", ")
            ),
            Self::NoPages => "The document has no pages, so there is nothing to preflight.".to_string(),
        }
    }

    pub fn error(&self) -> CoreError {
        CoreError::new(ErrorCode::Unsupported)
            .with_message(self.message())
            .with_detail(self.code())
    }
}

/// Runs the named profile over every page.
pub fn run(doc: &Document, page_ids: &[ObjectId], profile: &str) -> CoreResult<PreflightReport> {
    run_with_options(doc, page_ids, profile, &PreflightOptions::default())
}

/// Runs the named profile with the FR-69 options (`--min-dpi`).
pub fn run_with_options(
    doc: &Document,
    page_ids: &[ObjectId],
    profile: &str,
    options: &PreflightOptions,
) -> CoreResult<PreflightReport> {
    let wanted = profile.trim().to_ascii_lowercase();
    if !PREFLIGHT_PROFILES.contains(&wanted.as_str()) {
        return Err(PreflightRefusal::UnknownProfile {
            profile: profile.to_string(),
        }
        .error());
    }
    if page_ids.is_empty() {
        return Err(PreflightRefusal::NoPages.error());
    }

    let mut findings = Vec::new();
    let mut unavailable = Vec::new();
    let mut first_size: Option<(f64, f64)> = None;
    let pdfx_version = if wanted == "pdfx" {
        pdfx_version(doc)
    } else {
        None
    };

    for (position, page_id) in page_ids.iter().enumerate() {
        let page_number = position.saturating_add(1) as u32;
        let inherited = inherit::resolve(doc, *page_id);
        let media = inherited.media_box;
        let Some(media) = media else {
            findings.push(Finding {
                check: "media_box".to_string(),
                severity: Severity::Error,
                page: Some(page_number),
                message: format!("Page {page_number} declares no /MediaBox."),
                detail: None,
            });
            continue;
        };

        // Page-size consistency: every page is compared with the first page
        // that declared a media box.
        let size = (media.width(), media.height());
        match first_size {
            None => first_size = Some(size),
            Some((width, height)) => {
                if (size.0 - width).abs() > 0.01 || (size.1 - height).abs() > 0.01 {
                    findings.push(Finding {
                        check: "page_size".to_string(),
                        severity: Severity::Warning,
                        page: Some(page_number),
                        message: format!(
                            "Page {page_number} is {:.2}x{:.2} pt while page 1 is {:.2}x{:.2} pt.",
                            size.0, size.1, width, height
                        ),
                        detail: Some(format!(
                            "page_size={:.2}x{:.2} first={:.2}x{:.2}",
                            size.0, size.1, width, height
                        )),
                    });
                }
            }
        }

        check_boxes(doc, *page_id, page_number, media, &wanted, &mut findings);
        check_spot_colours(doc, *page_id, page_number, &mut findings);
        check_fonts(doc, *page_id, page_number, &mut findings, &mut unavailable);
        check_images(
            doc,
            *page_id,
            page_number,
            options.min_dpi,
            &mut findings,
            &mut unavailable,
        );
        check_colours(
            doc,
            *page_id,
            page_number,
            &wanted,
            pdfx_version.as_deref(),
            &mut findings,
        );
    }

    check_output_intents(doc, &wanted, &mut findings, &mut unavailable);
    match wanted.as_str() {
        "pdfa" => check_pdfa(doc, &mut findings, &mut unavailable),
        "pdfx" => check_pdfx(
            doc,
            page_ids,
            pdfx_version.as_deref(),
            &mut findings,
            &mut unavailable,
        ),
        _ => {}
    }

    unavailable.push(Unavailable {
        check: "ink_coverage".to_string(),
        page: None,
        reason: "Total ink coverage needs the painted colours and an output intent, and the page dictionary alone does not state them.".to_string(),
    });

    Ok(PreflightReport {
        profile: wanted,
        pages_checked: page_ids.len() as u32,
        findings,
        unavailable,
    })
}

fn check_boxes(
    doc: &Document,
    page_id: ObjectId,
    page_number: u32,
    media: PdfRect,
    profile: &str,
    findings: &mut Vec<Finding>,
) {
    let page = crate::pdf::objects::dictionary_of(doc, page_id);

    let trim = page
        .and_then(|dict| dict_get(dict, b"TrimBox"))
        .and_then(|value| resolve(doc, value))
        .and_then(|value| match value {
            Object::Array(items) => rect_from_array(items),
            _ => None,
        });
    match trim {
        None => findings.push(Finding {
            check: "trim_box".to_string(),
            severity: if profile == "pdfx" {
                Severity::Error
            } else {
                Severity::Warning
            },
            page: Some(page_number),
            message: if profile == "pdfx" {
                format!("Page {page_number} declares no /TrimBox; PDF/X requires a trim box on every page.")
            } else {
                format!(
                    "Page {page_number} declares no /TrimBox; a printer has to infer the trim from the media box."
                )
            },
            detail: None,
        }),
        Some(trim) => {
            if !media.contains_rect(&trim) {
                findings.push(Finding {
                    check: "trim_box".to_string(),
                    severity: Severity::Error,
                    page: Some(page_number),
                    message: format!(
                        "Page {page_number}'s /TrimBox extends outside its /MediaBox."
                    ),
                    detail: Some(format!(
                        "trim=[{:.2} {:.2} {:.2} {:.2}] media=[{:.2} {:.2} {:.2} {:.2}]",
                        trim.llx, trim.lly, trim.urx, trim.ury, media.llx, media.lly, media.urx, media.ury
                    )),
                });
            }
        }
    }

    let bleed = page
        .and_then(|dict| dict_get(dict, b"BleedBox"))
        .and_then(|value| resolve(doc, value))
        .and_then(|value| match value {
            Object::Array(items) => rect_from_array(items),
            _ => None,
        });
    match bleed {
        None => findings.push(Finding {
            check: "bleed_box".to_string(),
            severity: Severity::Warning,
            page: Some(page_number),
            message: format!(
                "Page {page_number} declares no /BleedBox, so no bleed is declared."
            ),
            detail: None,
        }),
        Some(bleed) => {
            if !media.contains_rect(&bleed) {
                findings.push(Finding {
                    check: "bleed_box".to_string(),
                    severity: Severity::Error,
                    page: Some(page_number),
                    message: format!(
                        "Page {page_number}'s /BleedBox extends outside its /MediaBox."
                    ),
                    detail: None,
                });
            }
        }
    }
}

fn check_spot_colours(
    doc: &Document,
    page_id: ObjectId,
    page_number: u32,
    findings: &mut Vec<Finding>,
) {
    let inherited = inherit::resolve(doc, page_id);
    let Some(resources_value) = inherited.resources.as_ref() else {
        return;
    };
    let Some(resources) = dict_of(doc, resources_value) else {
        return;
    };
    let Some(colour_space_value) = dict_get(resources, b"ColorSpace") else {
        return;
    };
    let Some(colour_spaces) = dict_of(doc, colour_space_value) else {
        return;
    };

    for (name, value) in dict_entries(colour_spaces) {
        let kind = match resolve(doc, value) {
            Some(Object::Array(items)) => items.first().and_then(|first| match first {
                Object::Name(bytes) => Some(String::from_utf8_lossy(bytes).into_owned()),
                _ => None,
            }),
            _ => None,
        };
        let Some(kind) = kind else {
            continue;
        };
        if kind == "Separation" || kind == "DeviceN" {
            let resource_name = String::from_utf8_lossy(name).into_owned();
            findings.push(Finding {
                check: "spot_colour".to_string(),
                severity: Severity::Info,
                page: Some(page_number),
                message: format!(
                    "Page {page_number} uses a /{kind} colour space /{resource_name}; it needs a separation plate or a conversion before offset."
                ),
                detail: Some(format!("resource={resource_name} kind={kind}")),
            });
        }
    }
}

/// FR-69: `/OutputIntents` presence and the embedded ICC profile.
fn check_output_intents(
    doc: &Document,
    profile: &str,
    findings: &mut Vec<Finding>,
    unavailable: &mut Vec<Unavailable>,
) {
    let Some(catalog_id) = crate::pdf::objects::catalog_id(doc) else {
        unavailable.push(Unavailable {
            check: "output_intent".to_string(),
            page: None,
            reason: "The document has no /Catalog, so /OutputIntents cannot be read.".to_string(),
        });
        return;
    };
    let Some(catalog) = crate::pdf::objects::dictionary_of(doc, catalog_id) else {
        unavailable.push(Unavailable {
            check: "output_intent".to_string(),
            page: None,
            reason: "The document's /Catalog is not a dictionary.".to_string(),
        });
        return;
    };
    let Some(intents_value) = dict_get(catalog, b"OutputIntents") else {
        findings.push(Finding {
            check: "output_intent".to_string(),
            severity: if profile == "pdfx" {
                Severity::Error
            } else {
                Severity::Warning
            },
            page: None,
            message: if profile == "pdfx" {
                "The document declares no /OutputIntents; PDF/X requires a PDF/X output intent with an embedded ICC profile.".to_string()
            } else {
                "The document declares no /OutputIntents, so neither an output intent nor an ICC profile is present.".to_string()
            },
            detail: None,
        });
        return;
    };
    let Some(resolved) = resolve(doc, intents_value) else {
        unavailable.push(Unavailable {
            check: "output_intent".to_string(),
            page: None,
            reason: "The /OutputIntents entry does not resolve to an array.".to_string(),
        });
        return;
    };
    let Object::Array(intents) = resolved else {
        unavailable.push(Unavailable {
            check: "output_intent".to_string(),
            page: None,
            reason: "The /OutputIntents entry is not an array.".to_string(),
        });
        return;
    };
    if intents.is_empty() {
        findings.push(Finding {
            check: "output_intent".to_string(),
            severity: Severity::Warning,
            page: None,
            message: "The document's /OutputIntents array is empty.".to_string(),
            detail: None,
        });
        return;
    }

    for (index, intent) in intents.iter().enumerate() {
        let number = index.saturating_add(1);
        let Some(dict) = dict_of(doc, intent) else {
            unavailable.push(Unavailable {
                check: "output_intent".to_string(),
                page: None,
                reason: format!("Output intent {number} is not a dictionary."),
            });
            continue;
        };
        let subtype = crate::pdf::objects::get_name(dict, b"S").unwrap_or("unknown");
        match dict_get(dict, b"DestOutputProfile") {
            None => findings.push(Finding {
                check: "icc_profile".to_string(),
                severity: Severity::Error,
                page: None,
                message: format!(
                    "Output intent {number} (/{subtype}) declares no /DestOutputProfile, so no ICC profile is embedded."
                ),
                detail: Some(format!("intent={number} subtype={subtype}")),
            }),
            Some(profile_value) => match crate::pdf::objects::as_stream(doc, profile_value) {
                None => findings.push(Finding {
                    check: "icc_profile".to_string(),
                    severity: Severity::Error,
                    page: None,
                    message: format!(
                        "The /DestOutputProfile of output intent {number} (/{subtype}) is not a stream, so its ICC profile cannot be read."
                    ),
                    detail: Some(format!("intent={number} subtype={subtype}")),
                }),
                Some(stream) => match crate::pdf::objects::get_int(&stream.dict, b"N") {
                    Some(components) if matches!(components, 1 | 3 | 4) => findings.push(Finding {
                        check: "icc_profile".to_string(),
                        severity: Severity::Info,
                        page: None,
                        message: format!(
                            "Output intent {number} (/{subtype}) embeds a {components}-component ICC profile."
                        ),
                        detail: Some(format!(
                            "intent={number} subtype={subtype} components={components}"
                        )),
                    }),
                    Some(components) => findings.push(Finding {
                        check: "icc_profile".to_string(),
                        severity: Severity::Warning,
                        page: None,
                        message: format!(
                            "Output intent {number} (/{subtype}) declares /N {components}, which is not 1, 3 or 4."
                        ),
                        detail: Some(format!(
                            "intent={number} subtype={subtype} components={components}"
                        )),
                    }),
                    None => findings.push(Finding {
                        check: "icc_profile".to_string(),
                        severity: Severity::Warning,
                        page: None,
                        message: format!(
                            "Output intent {number} (/{subtype}) embeds an ICC profile that declares no /N component count."
                        ),
                        detail: Some(format!("intent={number} subtype={subtype}")),
                    }),
                },
            },
        }
    }
}

/// FR-69: every font resource on the page must carry an embedded font program.
fn check_fonts(
    doc: &Document,
    page_id: ObjectId,
    page_number: u32,
    findings: &mut Vec<Finding>,
    unavailable: &mut Vec<Unavailable>,
) {
    let inherited = inherit::resolve(doc, page_id);
    let Some(resources_value) = inherited.resources.as_ref() else {
        return;
    };
    let Some(resources) = dict_of(doc, resources_value) else {
        unavailable.push(Unavailable {
            check: "font_embedding".to_string(),
            page: Some(page_number),
            reason: "The page's /Resources does not resolve to a dictionary.".to_string(),
        });
        return;
    };
    let Some(fonts_value) = dict_get(resources, b"Font") else {
        return;
    };
    let Some(fonts) = dict_of(doc, fonts_value) else {
        unavailable.push(Unavailable {
            check: "font_embedding".to_string(),
            page: Some(page_number),
            reason: "The page's /Font resource dictionary could not be read.".to_string(),
        });
        return;
    };

    for (name, value) in dict_entries(fonts) {
        let resource = String::from_utf8_lossy(name).into_owned();
        let Some(font) = dict_of(doc, value) else {
            unavailable.push(Unavailable {
                check: "font_embedding".to_string(),
                page: Some(page_number),
                reason: format!("Font /{resource} does not resolve to a dictionary."),
            });
            continue;
        };
        let subtype = crate::pdf::objects::get_name(font, b"Subtype").unwrap_or("");
        if subtype == "Type3" {
            // A Type3 font's glyphs are content streams, not a font program.
            continue;
        }
        let base = crate::pdf::objects::get_name(font, b"BaseFont")
            .unwrap_or("(unnamed)")
            .to_string();
        let Some(descriptor) = font_descriptor(doc, font) else {
            findings.push(Finding {
                check: "font_embedding".to_string(),
                severity: Severity::Error,
                page: Some(page_number),
                message: format!(
                    "Page {page_number} uses font /{resource} ({base}), which declares no /FontDescriptor, so no font program is embedded."
                ),
                detail: Some(format!("resource={resource} base={base}")),
            });
            continue;
        };
        match descriptor_has_font_file(doc, descriptor) {
            Some(true) => {}
            Some(false) => findings.push(Finding {
                check: "font_embedding".to_string(),
                severity: Severity::Error,
                page: Some(page_number),
                message: format!(
                    "Page {page_number} uses font /{resource} ({base}), which is not embedded: its /FontDescriptor has no /FontFile, /FontFile2 or /FontFile3."
                ),
                detail: Some(format!("resource={resource} base={base}")),
            }),
            None => unavailable.push(Unavailable {
                check: "font_embedding".to_string(),
                page: Some(page_number),
                reason: format!(
                    "The font program reference of /{resource} ({base}) does not resolve, so whether it is embedded is unavailable."
                ),
            }),
        }
    }
}

/// The descriptor of `font`, following `/DescendantFonts` for a Type0 font.
fn font_descriptor<'a>(
    doc: &'a Document,
    font: &'a lopdf::Dictionary,
) -> Option<&'a lopdf::Dictionary> {
    if let Some(value) = dict_get(font, b"FontDescriptor") {
        return dict_of(doc, value);
    }
    if let Some(descendants) = dict_get(font, b"DescendantFonts") {
        if let Some(Object::Array(items)) = resolve(doc, descendants) {
            if let Some(first) = items.first() {
                if let Some(descendant) = dict_of(doc, first) {
                    if let Some(value) = dict_get(descendant, b"FontDescriptor") {
                        return dict_of(doc, value);
                    }
                }
            }
        }
    }
    None
}

/// `Some(true)` when a font file stream is present and resolves, `Some(false)`
/// when no font-file key is present, `None` when a key is present but the
/// stream does not resolve.
fn descriptor_has_font_file(doc: &Document, descriptor: &lopdf::Dictionary) -> Option<bool> {
    let mut present = false;
    for key in [
        b"FontFile".as_slice(),
        b"FontFile2".as_slice(),
        b"FontFile3".as_slice(),
    ] {
        if let Some(value) = dict_get(descriptor, key) {
            present = true;
            if resolve(doc, value).is_some() {
                return Some(true);
            }
        }
    }
    if present {
        None
    } else {
        Some(false)
    }
}

/// FR-69: images placed below the DPI threshold.
fn check_images(
    doc: &Document,
    page_id: ObjectId,
    page_number: u32,
    min_dpi: Option<u32>,
    findings: &mut Vec<Finding>,
    unavailable: &mut Vec<Unavailable>,
) {
    let Some(min_dpi) = min_dpi else {
        return;
    };
    let content = crate::compress::page_content_bytes(doc, page_id);
    let draws = crate::edit::xobject_draws(&content).unwrap_or_default();
    for (name, _id, width, height) in crate::compress::page_images(doc, page_id) {
        if width == 0 || height == 0 {
            unavailable.push(Unavailable {
                check: "image_resolution".to_string(),
                page: Some(page_number),
                reason: format!("Image /{name} declares no pixel dimensions."),
            });
            continue;
        }
        let drawn = draws.iter().any(|draw| draw.name == name);
        if !drawn {
            continue;
        }
        let dpi = crate::compress::placement_dpi(&draws, &name, width, height);
        if dpi <= 0.0 {
            unavailable.push(Unavailable {
                check: "image_resolution".to_string(),
                page: Some(page_number),
                reason: format!(
                    "The placement matrix of image /{name} could not be read, so its resolution is unavailable."
                ),
            });
            continue;
        }
        if dpi < f64::from(min_dpi) {
            findings.push(Finding {
                check: "image_resolution".to_string(),
                severity: Severity::Warning,
                page: Some(page_number),
                message: format!(
                    "Page {page_number} places image /{name} ({width}x{height} px) at about {:.0} DPI, below the {min_dpi} DPI threshold.",
                    dpi
                ),
                detail: Some(format!(
                    "resource={name} pixels={width}x{height} dpi={dpi:.1} min_dpi={min_dpi}"
                )),
            });
        }
    }
}


// ---------------------------------------------------------------------------
// Colour usage, PDF/A and PDF/X
// ---------------------------------------------------------------------------

/// Which colour family a painted colour or an image belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ColourFamily {
    Rgb,
    Cmyk,
    Gray,
    Spot,
}

fn family_from_name(name: &str) -> Option<ColourFamily> {
    match name {
        "DeviceRGB" | "CalRGB" => Some(ColourFamily::Rgb),
        "DeviceCMYK" => Some(ColourFamily::Cmyk),
        "DeviceGray" | "CalGray" => Some(ColourFamily::Gray),
        "Separation" | "DeviceN" => Some(ColourFamily::Spot),
        _ => None,
    }
}

/// Classifies a colour-space object: a device name, an array (`/ICCBased`,
/// `/Indexed`, `/Separation`, `/CalRGB`, …) or a reference to one of those.
fn family_of_space(doc: &Document, value: &Object) -> Option<ColourFamily> {
    let resolved = resolve(doc, value)?;
    match resolved {
        Object::Name(bytes) => family_from_name(&String::from_utf8_lossy(bytes)),
        Object::Array(items) => {
            let first = items.first()?;
            let kind = match resolve(doc, first)? {
                Object::Name(bytes) => String::from_utf8_lossy(bytes).into_owned(),
                _ => return None,
            };
            match kind.as_str() {
                "ICCBased" => {
                    let stream = crate::pdf::objects::as_stream(doc, items.get(1)?)?;
                    match crate::pdf::objects::get_int(&stream.dict, b"N") {
                        Some(1) => Some(ColourFamily::Gray),
                        Some(3) => Some(ColourFamily::Rgb),
                        Some(4) => Some(ColourFamily::Cmyk),
                        _ => None,
                    }
                }
                "Indexed" | "I" => items.get(1).and_then(|base| family_of_space(doc, base)),
                other => family_from_name(other),
            }
        }
        _ => None,
    }
}

/// Named colour spaces a page's resources declare, resolved to their family.
fn page_colour_spaces(
    doc: &Document,
    page_id: ObjectId,
) -> std::collections::BTreeMap<String, ColourFamily> {
    let mut map = std::collections::BTreeMap::new();
    let inherited = inherit::resolve(doc, page_id);
    let Some(resources_value) = inherited.resources.as_ref() else {
        return map;
    };
    let Some(resources) = dict_of(doc, resources_value) else {
        return map;
    };
    let Some(colour_space_value) = dict_get(resources, b"ColorSpace") else {
        return map;
    };
    let Some(spaces) = dict_of(doc, colour_space_value) else {
        return map;
    };
    for (name, value) in dict_entries(spaces) {
        if let Some(family) = family_of_space(doc, value) {
            map.insert(String::from_utf8_lossy(name).into_owned(), family);
        }
    }
    map
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct ColourCounts {
    rgb: u32,
    cmyk: u32,
    gray: u32,
    spot: u32,
}

impl ColourCounts {
    fn total(self) -> u32 {
        self.rgb + self.cmyk + self.gray + self.spot
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ContentToken {
    /// A name operand keeps its name; numbers and other operands keep nothing.
    Operand(Option<String>),
    Operator(String),
}

fn is_content_delimiter(byte: u8) -> bool {
    matches!(
        byte,
        b'/' | b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'%'
    )
}

/// A small content-stream tokenizer: enough to tell an operand from an
/// operator and to keep names. Inline image data between `ID` and `EI` is
/// skipped so binary bytes are never read as operators.
fn content_tokens(content: &[u8]) -> Vec<ContentToken> {
    let mut tokens = Vec::new();
    let len = content.len();
    let mut index = 0usize;
    while index < len {
        let byte = content[index];
        if byte.is_ascii_whitespace() || byte == 0 {
            index += 1;
            continue;
        }
        if byte == b'%' {
            while index < len && content[index] != b'\n' && content[index] != b'\r' {
                index += 1;
            }
            continue;
        }
        if byte == b'/' {
            index += 1;
            let start = index;
            while index < len && !is_content_delimiter(content[index]) && !content[index].is_ascii_whitespace() {
                index += 1;
            }
            tokens.push(ContentToken::Operand(Some(
                String::from_utf8_lossy(&content[start..index]).into_owned(),
            )));
            continue;
        }
        if byte == b'(' {
            index += 1;
            let mut depth = 1usize;
            while index < len && depth > 0 {
                match content[index] {
                    b'\\' => index += 2,
                    b'(' => {
                        depth += 1;
                        index += 1;
                    }
                    b')' => {
                        depth -= 1;
                        index += 1;
                    }
                    _ => index += 1,
                }
            }
            tokens.push(ContentToken::Operand(None));
            continue;
        }
        if byte == b'<' {
            if index + 1 < len && content[index + 1] == b'<' {
                index += 2;
                let mut depth = 1usize;
                while index + 1 < len && depth > 0 {
                    if content[index] == b'<' && content[index + 1] == b'<' {
                        depth += 1;
                        index += 2;
                    } else if content[index] == b'>' && content[index + 1] == b'>' {
                        depth -= 1;
                        index += 2;
                    } else {
                        index += 1;
                    }
                }
            } else {
                index += 1;
                while index < len && content[index] != b'>' {
                    index += 1;
                }
                if index < len {
                    index += 1;
                }
            }
            tokens.push(ContentToken::Operand(None));
            continue;
        }
        if matches!(byte, b'[' | b']' | b'{' | b'}' | b')' | b'>') {
            index += 1;
            if matches!(byte, b'[' | b']' | b'{' | b'}') {
                tokens.push(ContentToken::Operand(None));
            }
            continue;
        }
        let start = index;
        while index < len && !is_content_delimiter(content[index]) && !content[index].is_ascii_whitespace() {
            index += 1;
        }
        let word = String::from_utf8_lossy(&content[start..index]).into_owned();
        let first = word.as_bytes().first().copied().unwrap_or(0);
        if first.is_ascii_digit() || first == b'+' || first == b'-' || first == b'.' {
            tokens.push(ContentToken::Operand(None));
        } else if word == "ID" {
            // Inline image data runs to a whitespace-delimited `EI`.
            while index + 1 < len {
                if content[index] == b'E'
                    && content[index + 1] == b'I'
                    && content[index.saturating_sub(1)].is_ascii_whitespace()
                    && (index + 2 >= len || content[index + 2].is_ascii_whitespace())
                {
                    index += 2;
                    break;
                }
                index += 1;
            }
        } else {
            tokens.push(ContentToken::Operator(word));
        }
    }
    tokens
}

/// Counts painted colour operations by family from decoded content bytes.
fn count_colours(
    content: &[u8],
    named: &std::collections::BTreeMap<String, ColourFamily>,
) -> ColourCounts {
    let mut counts = ColourCounts::default();
    let mut current: Option<ColourFamily> = None;
    let mut operands: Vec<Option<String>> = Vec::new();
    for token in content_tokens(content) {
        match token {
            ContentToken::Operand(name) => operands.push(name),
            ContentToken::Operator(op) => {
                match op.as_str() {
                    "rg" | "RG" => counts.rgb += 1,
                    "k" | "K" => counts.cmyk += 1,
                    "g" | "G" => counts.gray += 1,
                    "cs" | "CS" => {
                        current = operands
                            .last()
                            .and_then(|name| name.as_deref())
                            .and_then(|name| {
                                family_from_name(name).or_else(|| named.get(name).copied())
                            });
                    }
                    "sc" | "SC" | "scn" | "SCN" => {
                        let family = current.or(match operands.len() {
                            1 => Some(ColourFamily::Gray),
                            3 => Some(ColourFamily::Rgb),
                            4 => Some(ColourFamily::Cmyk),
                            _ => None,
                        });
                        match family {
                            Some(ColourFamily::Rgb) => counts.rgb += 1,
                            Some(ColourFamily::Cmyk) => counts.cmyk += 1,
                            Some(ColourFamily::Gray) => counts.gray += 1,
                            Some(ColourFamily::Spot) => counts.spot += 1,
                            None => {}
                        }
                    }
                    _ => {}
                }
                operands.clear();
            }
        }
    }
    counts
}

/// Classifies every colour a page paints: content-stream operators plus the
/// colour space of every image XObject it places.
fn check_colours(
    doc: &Document,
    page_id: ObjectId,
    page_number: u32,
    profile: &str,
    pdfx_version: Option<&str>,
    findings: &mut Vec<Finding>,
) {
    let named = page_colour_spaces(doc, page_id);
    let content = crate::compress::page_content_bytes(doc, page_id);
    let mut counts = count_colours(&content, &named);

    let mut rgb_images = 0u32;
    let mut cmyk_images = 0u32;
    for (_name, id, _width, _height) in crate::compress::page_images(doc, page_id) {
        let Ok(object) = doc.get_object(id) else {
            continue;
        };
        let Some(stream) = crate::pdf::objects::as_stream(doc, object) else {
            continue;
        };
        let Some(value) = dict_get(&stream.dict, b"ColorSpace") else {
            continue;
        };
        match family_of_space(doc, value) {
            Some(ColourFamily::Rgb) => {
                rgb_images += 1;
                counts.rgb += 1;
            }
            Some(ColourFamily::Cmyk) => {
                cmyk_images += 1;
                counts.cmyk += 1;
            }
            Some(ColourFamily::Gray) => counts.gray += 1,
            Some(ColourFamily::Spot) => counts.spot += 1,
            None => {}
        }
    }
    if counts.total() == 0 {
        return;
    }

    findings.push(Finding {
        check: "colour_usage".to_string(),
        severity: Severity::Info,
        page: Some(page_number),
        message: format!(
            "Page {page_number} paints RGB {}, CMYK {}, grey {} and spot {} colour operations or images.",
            counts.rgb, counts.cmyk, counts.gray, counts.spot
        ),
        detail: Some(format!(
            "rgb={} cmyk={} gray={} spot={} rgb_images={} cmyk_images={}",
            counts.rgb, counts.cmyk, counts.gray, counts.spot, rgb_images, cmyk_images
        )),
    });

    if counts.rgb > 0 {
        let (severity, reason) = match profile {
            "pdfa" => (Severity::Info, "PDF/A permits device RGB."),
            "pdfx" => {
                let version = pdfx_version.unwrap_or("");
                let one_a = version.contains("1a")
                    || version.contains("1:2001")
                    || version.contains("1:2003");
                if one_a {
                    (Severity::Error, "PDF/X-1a allows only CMYK, spot and grey.")
                } else {
                    (
                        Severity::Warning,
                        "PDF/X permits RGB only with an ICC output intent.",
                    )
                }
            }
            _ => (
                Severity::Warning,
                "Offset printing expects CMYK; convert RGB before plating.",
            ),
        };
        findings.push(Finding {
            check: "rgb_colour".to_string(),
            severity,
            page: Some(page_number),
            message: format!(
                "Page {page_number} uses RGB colour ({} operator(s) and {rgb_images} image(s)). {reason}",
                counts.rgb.saturating_sub(rgb_images)
            ),
            detail: Some(format!(
                "rgb_operators={} rgb_images={rgb_images}",
                counts.rgb.saturating_sub(rgb_images)
            )),
        });
    }
}

fn catalog_dictionary(doc: &Document) -> Option<&lopdf::Dictionary> {
    let id = crate::pdf::objects::catalog_id(doc)?;
    crate::pdf::objects::dictionary_of(doc, id)
}

/// The decoded XMP packet from the catalog's `/Metadata` stream.
fn catalog_xmp(doc: &Document) -> Option<String> {
    let catalog = catalog_dictionary(doc)?;
    let value = dict_get(catalog, b"Metadata")?;
    let stream = crate::pdf::objects::as_stream(doc, value)?;
    let (bytes, decoded) = crate::pdf::objects::stream_content(stream);
    if !decoded {
        return None;
    }
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// Reads `key` from XMP as either `<key>value</key>` or `key="value"`.
fn xmp_value(text: &str, key: &str) -> Option<String> {
    let start = text.find(key)?;
    let rest = &text[start + key.len()..];
    let trimmed = rest.trim_start();
    if let Some(after_eq) = trimmed.strip_prefix('=') {
        let after_eq = after_eq.trim_start();
        let quote = after_eq.chars().next()?;
        if quote == '"' || quote == '\'' {
            let inner = &after_eq[1..];
            let end = inner.find(quote)?;
            return Some(inner[..end].trim().to_string());
        }
        return None;
    }
    let after_tag = trimmed.strip_prefix('>')?;
    let end = after_tag.find('<')?;
    Some(after_tag[..end].trim().to_string())
}

fn version_at_least(doc_version: &str, wanted_major: u32, wanted_minor: u32) -> bool {
    let mut parts = doc_version.trim().split('.');
    let major = parts.next().and_then(|part| part.trim().parse::<u32>().ok());
    let minor = parts
        .next()
        .and_then(|part| part.trim().parse::<u32>().ok())
        .unwrap_or(0);
    match major {
        Some(major) => (major, minor) >= (wanted_major, wanted_minor),
        None => true,
    }
}

fn check_pdfa(
    doc: &Document,
    findings: &mut Vec<Finding>,
    unavailable: &mut Vec<Unavailable>,
) {
    if crate::pdf::objects::trailer_get(doc, b"Encrypt").is_some() {
        findings.push(Finding {
            check: "pdfa_encryption".to_string(),
            severity: Severity::Error,
            page: None,
            message: "The file is encrypted; PDF/A does not allow encryption.".to_string(),
            detail: None,
        });
    }

    match catalog_xmp(doc) {
        None => findings.push(Finding {
            check: "pdfa_metadata".to_string(),
            severity: Severity::Error,
            page: None,
            message: "PDF/A requires an XMP metadata stream in the document catalog (/Metadata); none could be read.".to_string(),
            detail: None,
        }),
        Some(xmp) => {
            let part = xmp_value(&xmp, "pdfaid:part");
            let conformance = xmp_value(&xmp, "pdfaid:conformance");
            match (part, conformance) {
                (Some(part), Some(conformance)) => {
                    findings.push(Finding {
                        check: "pdfa_identification".to_string(),
                        severity: Severity::Info,
                        page: None,
                        message: format!("The XMP metadata declares PDF/A-{part}{conformance}."),
                        detail: None,
                    });
                    let version = doc.version.trim().to_string();
                    if part == "1" && !version_at_least(&version, 1, 4) {
                        findings.push(Finding {
                            check: "pdfa_version".to_string(),
                            severity: Severity::Warning,
                            page: None,
                            message: format!(
                                "PDF/A-1 is based on PDF 1.4, and this file declares version {version}."
                            ),
                            detail: Some(format!("declared={version} expected=1.4")),
                        });
                    }
                    if (part == "2" || part == "3") && !version_at_least(&version, 1, 7) {
                        findings.push(Finding {
                            check: "pdfa_version".to_string(),
                            severity: Severity::Warning,
                            page: None,
                            message: format!(
                                "PDF/A-{part} is based on PDF 1.7, and this file declares version {version}."
                            ),
                            detail: Some(format!("declared={version} expected=1.7")),
                        });
                    }
                }
                (None, _) => findings.push(Finding {
                    check: "pdfa_identification".to_string(),
                    severity: Severity::Error,
                    page: None,
                    message: "The XMP metadata declares no pdfaid:part, so the file does not identify itself as PDF/A.".to_string(),
                    detail: None,
                }),
                (_, None) => findings.push(Finding {
                    check: "pdfa_identification".to_string(),
                    severity: Severity::Error,
                    page: None,
                    message: "The XMP metadata declares no pdfaid:conformance level.".to_string(),
                    detail: None,
                }),
            }
        }
    }

    if let Some(catalog) = catalog_dictionary(doc) {
        let mut has_javascript = false;
        if let Some(names) = dict_get(catalog, b"Names").and_then(|value| dict_of(doc, value)) {
            if dict_get(names, b"JavaScript").is_some() {
                has_javascript = true;
            }
        }
        if let Some(action) =
            dict_get(catalog, b"OpenAction").and_then(|value| dict_of(doc, value))
        {
            if crate::pdf::objects::get_name(action, b"S") == Some("JavaScript") {
                has_javascript = true;
            }
        }
        if has_javascript {
            findings.push(Finding {
                check: "pdfa_javascript".to_string(),
                severity: Severity::Error,
                page: None,
                message: "The document carries JavaScript, which PDF/A forbids.".to_string(),
                detail: None,
            });
        }
        let has_additional_actions = dict_get(catalog, b"AA")
            .and_then(|value| dict_of(doc, value))
            .map(|aa| aa.len() > 0)
            .unwrap_or(false);
        if has_additional_actions {
            findings.push(Finding {
                check: "pdfa_actions".to_string(),
                severity: Severity::Error,
                page: None,
                message: "The document catalog carries additional actions (/AA), which PDF/A forbids."
                    .to_string(),
                detail: None,
            });
        }
    }

    unavailable.push(Unavailable {
        check: "pdfa_transparency".to_string(),
        page: None,
        reason: "Transparency groups and soft masks are not evaluated by the pdfa profile in this build; the pdfx profile reads ExtGState flags for PDF/X-1a.".to_string(),
    });
}

/// The PDF/X version string from the document information dictionary.
fn pdfx_version(doc: &Document) -> Option<String> {
    let info_value = crate::pdf::objects::trailer_get(doc, b"Info")?;
    let info = dict_of(doc, info_value)?;
    let value = dict_get(info, b"GTS_PDFXVersion")?;
    let object = resolve(doc, value)?;
    let bytes = crate::pdf::objects::string_bytes(object)?;
    let text = String::from_utf8_lossy(bytes).trim().to_string();
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

/// True when the page declares a transparency group or an ExtGState that
/// paints with a soft mask or an alpha below one.
fn page_has_transparency(doc: &Document, page_id: ObjectId) -> bool {
    if let Some(page) = crate::pdf::objects::dictionary_of(doc, page_id) {
        if let Some(group) = dict_get(page, b"Group").and_then(|value| dict_of(doc, value)) {
            if crate::pdf::objects::get_name(group, b"S") == Some("Transparency") {
                return true;
            }
        }
    }
    let inherited = inherit::resolve(doc, page_id);
    let Some(resources_value) = inherited.resources.as_ref() else {
        return false;
    };
    let Some(resources) = dict_of(doc, resources_value) else {
        return false;
    };
    let Some(states_value) = dict_get(resources, b"ExtGState") else {
        return false;
    };
    let Some(states) = dict_of(doc, states_value) else {
        return false;
    };
    for (_name, value) in dict_entries(states) {
        let Some(state) = dict_of(doc, value) else {
            continue;
        };
        if let Some(smask) = dict_get(state, b"SMask") {
            if let Some(Object::Name(bytes)) = resolve(doc, smask) {
                if bytes.as_slice() != b"None" {
                    return true;
                }
            }
        }
        for key in [b"CA".as_slice(), b"ca".as_slice()] {
            if let Some(value) = dict_get(state, key) {
                match resolve(doc, value) {
                    Some(Object::Real(alpha)) if *alpha < 1.0 => return true,
                    Some(Object::Integer(alpha)) if *alpha < 1 => return true,
                    _ => {}
                }
            }
        }
    }
    false
}

fn check_pdfx(
    doc: &Document,
    page_ids: &[ObjectId],
    version: Option<&str>,
    findings: &mut Vec<Finding>,
    unavailable: &mut Vec<Unavailable>,
) {
    match version {
        Some(version) => findings.push(Finding {
            check: "pdfx_version".to_string(),
            severity: Severity::Info,
            page: None,
            message: format!("The document information dictionary declares {version}."),
            detail: None,
        }),
        None => findings.push(Finding {
            check: "pdfx_version".to_string(),
            severity: Severity::Error,
            page: None,
            message: "PDF/X requires /GTS_PDFXVersion in the document information dictionary; none is present.".to_string(),
            detail: None,
        }),
    }

    if crate::pdf::objects::trailer_get(doc, b"Encrypt").is_some() {
        findings.push(Finding {
            check: "pdfx_encryption".to_string(),
            severity: Severity::Error,
            page: None,
            message: "The file is encrypted; PDF/X does not allow encryption.".to_string(),
            detail: None,
        });
    }

    let has_output_intent = catalog_dictionary(doc)
        .and_then(|catalog| dict_get(catalog, b"OutputIntents"))
        .map(|value| {
            matches!(resolve(doc, value), Some(Object::Array(items)) if items.iter().any(|intent| {
                dict_of(doc, intent)
                    .and_then(|dict| dict_get(dict, b"DestOutputProfile"))
                    .map(|profile| crate::pdf::objects::as_stream(doc, profile).is_some())
                    .unwrap_or(false)
            }))
        })
        .unwrap_or(false);
    if !has_output_intent {
        findings.push(Finding {
            check: "pdfx_output_intent".to_string(),
            severity: Severity::Error,
            page: None,
            message: "PDF/X requires a PDF/X output intent with an embedded ICC profile (/OutputIntents with /DestOutputProfile); none could be read.".to_string(),
            detail: None,
        });
    }

    let one_a = version
        .map(|value| {
            value.contains("1a") || value.contains("1:2001") || value.contains("1:2003")
        })
        .unwrap_or(false);
    if one_a {
        for (position, page_id) in page_ids.iter().enumerate() {
            let page_number = position.saturating_add(1) as u32;
            if page_has_transparency(doc, *page_id) {
                findings.push(Finding {
                    check: "pdfx_transparency".to_string(),
                    severity: Severity::Error,
                    page: Some(page_number),
                    message: format!(
                        "Page {page_number} uses transparency (a transparency group, soft mask or alpha below 1), which PDF/X-1a forbids."
                    ),
                    detail: None,
                });
            }
        }
    } else if version.is_some() {
        unavailable.push(Unavailable {
            check: "pdfx_transparency".to_string(),
            page: None,
            reason: "Transparency is checked only for PDF/X-1a; this PDF/X version permits transparency.".to_string(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::objects::{add_object, array_object, dict_object, name_object, real_object, string_object};

    fn rect_object(llx: f64, lly: f64, urx: f64, ury: f64) -> Object {
        array_object(vec![
            real_object(llx),
            real_object(lly),
            real_object(urx),
            real_object(ury),
        ])
    }

    fn document_with_pages(sizes: &[(f64, f64)], trim: bool, spot: bool) -> (Document, Vec<ObjectId>) {
        let mut doc = Document::new();
        let mut pages = Vec::new();
        for (width, height) in sizes {
            let mut page = lopdf::Dictionary::new();
            page.set(b"Type".as_slice(), name_object("Page"));
            page.set(b"MediaBox".as_slice(), rect_object(0.0, 0.0, *width, *height));
            if trim {
                page.set(b"TrimBox".as_slice(), rect_object(0.0, 0.0, *width - 20.0, *height - 20.0));
            }
            if spot {
                let mut spaces = lopdf::Dictionary::new();
                spaces.set(b"Spot1".as_slice(), array_object(vec![
                    name_object("Separation"),
                    name_object("PANTONE 185 C"),
                    name_object("DeviceCMYK"),
                    Object::Null,
                ]));
                let mut resources = lopdf::Dictionary::new();
                resources.set(b"ColorSpace".as_slice(), dict_object(spaces));
                page.set(b"Resources".as_slice(), dict_object(resources));
            }
            let id = add_object(&mut doc, dict_object(page));
            pages.push(id);
        }
        (doc, pages)
    }

    #[test]
    fn the_offset_profile_reports_missing_boxes_mixed_sizes_and_spot_colours() {
        let (doc, pages) = document_with_pages(&[(595.0, 842.0), (612.0, 792.0)], false, true);
        let report = run(&doc, &pages, "offset").expect("report");
        assert_eq!(report.profile, "offset");
        assert_eq!(report.pages_checked, 2);
        assert!(report.findings.iter().any(|finding| finding.check == "trim_box" && finding.page == Some(1)));
        assert!(report.findings.iter().any(|finding| finding.check == "bleed_box"));
        assert!(report.findings.iter().any(|finding| finding.check == "page_size" && finding.page == Some(2)));
        assert!(report.findings.iter().any(|finding| finding.check == "spot_colour" && finding.page == Some(1)));
        assert!(report.unavailable.iter().any(|item| item.check == "ink_coverage"));
    }

    #[test]
    fn a_consistent_document_with_boxes_has_no_box_or_size_findings() {
        let (doc, pages) = document_with_pages(&[(595.0, 842.0), (595.0, 842.0)], true, false);
        let report = run(&doc, &pages, "offset").expect("report");
        assert!(!report.findings.iter().any(|finding| finding.check == "trim_box"));
        assert!(!report.findings.iter().any(|finding| finding.check == "page_size"));
        assert!(report.findings.iter().any(|finding| finding.check == "bleed_box"));
    }

    #[test]
    fn an_unknown_profile_is_refused() {
        let (doc, pages) = document_with_pages(&[(595.0, 842.0)], true, false);
        let error = run(&doc, &pages, "web").expect_err("refused");
        assert_eq!(error.detail.as_deref(), Some("unknown_profile"));
    }

    #[test]
    fn a_trim_box_outside_the_media_box_is_an_error() {
        let (mut doc, pages) = document_with_pages(&[(595.0, 842.0)], false, false);
        let page = crate::pdf::objects::dictionary_mut(&mut doc, pages[0]).expect("page");
        crate::pdf::objects::set_object(
            page,
            b"TrimBox",
            rect_object(0.0, 0.0, 700.0, 842.0),
        );
        let report = run(&doc, &pages, "offset").expect("report");
        assert!(report
            .findings
            .iter()
            .any(|finding| finding.check == "trim_box" && finding.severity == Severity::Error));
    }

    #[test]
    fn an_empty_document_is_refused_rather_than_reported_clean() {
        let doc = Document::new();
        let error = run(&doc, &[], "offset").expect_err("refused");
        assert_eq!(error.detail.as_deref(), Some("no_pages"));
    }

    #[test]
    fn a_string_object_does_not_confuse_the_spot_colour_check() {
        // A /ColorSpace entry that is a plain name, not an array, is ignored
        // rather than reported as a spot colour.
        let mut doc = Document::new();
        let mut spaces = lopdf::Dictionary::new();
        spaces.set(b"DefaultRGB".as_slice(), string_object(b"DeviceRGB".to_vec()));
        let mut resources = lopdf::Dictionary::new();
        resources.set(b"ColorSpace".as_slice(), dict_object(spaces));
        let mut page = lopdf::Dictionary::new();
        page.set(b"MediaBox".as_slice(), rect_object(0.0, 0.0, 100.0, 100.0));
        page.set(b"Resources".as_slice(), dict_object(resources));
        let id = add_object(&mut doc, dict_object(page));
        let report = run(&doc, &[id], "offset").expect("report");
        assert!(!report.findings.iter().any(|finding| finding.check == "spot_colour"));
    }

    fn document_with_catalog(catalog: lopdf::Dictionary, pages: &[ObjectId]) -> Document {
        let mut doc = Document::new();
        let mut root = catalog;
        let kids: Vec<Object> = pages.iter().map(|id| crate::pdf::objects::ref_of(*id)).collect();
        root.set(b"Type".as_slice(), name_object("Catalog"));
        root.set(b"Pages".as_slice(), array_object(kids));
        let catalog_id = add_object(&mut doc, dict_object(root));
        crate::pdf::objects::trailer_set(&mut doc, b"Root".as_slice(), crate::pdf::objects::ref_of(catalog_id));
        doc
    }

    fn page_with_resources(doc: &mut Document, resources: lopdf::Dictionary) -> ObjectId {
        let mut page = lopdf::Dictionary::new();
        page.set(b"Type".as_slice(), name_object("Page"));
        page.set(b"MediaBox".as_slice(), rect_object(0.0, 0.0, 200.0, 200.0));
        page.set(b"Resources".as_slice(), dict_object(resources));
        add_object(doc, dict_object(page))
    }

    #[test]
    fn a_non_embedded_font_produces_that_finding() {
        let mut doc = Document::new();
        let mut fonts = lopdf::Dictionary::new();
        let mut font = lopdf::Dictionary::new();
        font.set(b"Type".as_slice(), name_object("Font"));
        font.set(b"Subtype".as_slice(), name_object("Type1"));
        font.set(b"BaseFont".as_slice(), name_object("Helvetica"));
        fonts.set(b"F1".as_slice(), dict_object(font));
        let mut resources = lopdf::Dictionary::new();
        resources.set(b"Font".as_slice(), dict_object(fonts));
        let page_id = page_with_resources(&mut doc, resources);
        let report = run(&doc, &[page_id], "offset").expect("report");
        assert!(
            report
                .findings
                .iter()
                .any(|finding| finding.check == "font_embedding" && finding.severity == Severity::Error),
            "a font with no /FontDescriptor must be reported as not embedded"
        );
    }

    #[test]
    fn an_embedded_font_produces_no_font_finding() {
        let mut doc = Document::new();
        let program = add_object(
            &mut doc,
            Object::Stream(crate::pdf::objects::make_stream(
                lopdf::Dictionary::new(),
                vec![1u8, 2, 3],
            )),
        );
        let mut descriptor = lopdf::Dictionary::new();
        descriptor.set(b"Type".as_slice(), name_object("FontDescriptor"));
        crate::pdf::objects::set_ref(&mut descriptor, b"FontFile2".as_slice(), program);
        let mut font = lopdf::Dictionary::new();
        font.set(b"Type".as_slice(), name_object("Font"));
        font.set(b"Subtype".as_slice(), name_object("TrueType"));
        font.set(b"BaseFont".as_slice(), name_object("Embedded"));
        font.set(b"FontDescriptor".as_slice(), dict_object(descriptor));
        let mut fonts = lopdf::Dictionary::new();
        fonts.set(b"F1".as_slice(), dict_object(font));
        let mut resources = lopdf::Dictionary::new();
        resources.set(b"Font".as_slice(), dict_object(fonts));
        let page_id = page_with_resources(&mut doc, resources);
        let report = run(&doc, &[page_id], "offset").expect("report");
        assert!(!report.findings.iter().any(|finding| finding.check == "font_embedding"));
    }

    #[test]
    fn a_missing_output_intent_is_reported_and_an_embedded_profile_is_info() {
        let mut doc = document_with_catalog(lopdf::Dictionary::new(), &[]);
        let page_id = page_with_resources(&mut doc, lopdf::Dictionary::new());
        let report = run(&doc, &[page_id], "offset").expect("report");
        assert!(report
            .findings
            .iter()
            .any(|finding| finding.check == "output_intent" && finding.severity == Severity::Warning));

        let mut doc = document_with_catalog(lopdf::Dictionary::new(), &[]);
        let profile = add_object(
            &mut doc,
            Object::Stream(crate::pdf::objects::make_stream(
                {
                    let mut dict = lopdf::Dictionary::new();
                    dict.set(b"N".as_slice(), Object::Integer(4));
                    dict
                },
                vec![0u8; 8],
            )),
        );
        let mut intent = lopdf::Dictionary::new();
        intent.set(b"S".as_slice(), name_object("GTS_PDFX"));
        crate::pdf::objects::set_ref(&mut intent, b"DestOutputProfile".as_slice(), profile);
        let catalog_id = crate::pdf::objects::catalog_id(&doc).expect("catalog");
        let catalog = crate::pdf::objects::dictionary_mut(&mut doc, catalog_id).expect("catalog");
        catalog.set(b"OutputIntents".as_slice(), array_object(vec![dict_object(intent)]));
        let page_id = page_with_resources(&mut doc, lopdf::Dictionary::new());
        let report = run(&doc, &[page_id], "offset").expect("report");
        assert!(report
            .findings
            .iter()
            .any(|finding| finding.check == "icc_profile" && finding.severity == Severity::Info));
    }

    fn page_with_contents(doc: &mut Document, content: &[u8]) -> ObjectId {
        let stream = add_object(
            doc,
            Object::Stream(crate::pdf::objects::make_stream(
                lopdf::Dictionary::new(),
                content.to_vec(),
            )),
        );
        let mut page = lopdf::Dictionary::new();
        page.set(b"Type".as_slice(), name_object("Page"));
        page.set(b"MediaBox".as_slice(), rect_object(0.0, 0.0, 200.0, 200.0));
        crate::pdf::objects::set_ref(&mut page, b"Contents".as_slice(), stream);
        add_object(doc, dict_object(page))
    }

    #[test]
    fn rgb_and_cmyk_operators_are_classified_per_profile() {
        let mut doc = Document::new();
        let page_id = page_with_contents(&mut doc, b"1 0 0 rg 0 0 0 RG 0 0 0 1 k 0.5 g");

        let offset = run(&doc, &[page_id], "offset").expect("report");
        assert!(offset.findings.iter().any(|finding| {
            finding.check == "colour_usage" && finding.severity == Severity::Info
        }));
        assert!(offset.findings.iter().any(|finding| {
            finding.check == "rgb_colour"
                && finding.severity == Severity::Warning
                && finding.page == Some(1)
        }));

        let pdfa = run(&doc, &[page_id], "pdfa").expect("report");
        assert!(pdfa.findings.iter().any(|finding| {
            finding.check == "rgb_colour" && finding.severity == Severity::Info
        }));
    }

    #[test]
    fn a_named_colour_space_operator_is_classified_from_the_resource() {
        let mut doc = Document::new();
        let content = add_object(
            &mut doc,
            Object::Stream(crate::pdf::objects::make_stream(
                lopdf::Dictionary::new(),
                b"/CS1 cs 0 0 0 1 scn".to_vec(),
            )),
        );
        let mut spaces = lopdf::Dictionary::new();
        spaces.set(b"CS1".as_slice(), name_object("DeviceCMYK"));
        let mut resources = lopdf::Dictionary::new();
        resources.set(b"ColorSpace".as_slice(), dict_object(spaces));
        let mut page = lopdf::Dictionary::new();
        page.set(b"Type".as_slice(), name_object("Page"));
        page.set(b"MediaBox".as_slice(), rect_object(0.0, 0.0, 200.0, 200.0));
        page.set(b"Resources".as_slice(), dict_object(resources));
        crate::pdf::objects::set_ref(&mut page, b"Contents".as_slice(), content);
        let page_id = add_object(&mut doc, dict_object(page));

        let report = run(&doc, &[page_id], "offset").expect("report");
        let usage = report
            .findings
            .iter()
            .find(|finding| finding.check == "colour_usage")
            .expect("usage");
        assert!(usage.message.contains("CMYK 1"), "{}", usage.message);
        assert!(!report.findings.iter().any(|finding| finding.check == "rgb_colour"));
    }

    #[test]
    fn the_pdfa_profile_checks_xmp_identification_and_encryption() {
        let (doc, pages) = document_with_pages(&[(100.0, 100.0)], true, false);
        let report = run(&doc, &pages, "pdfa").expect("report");
        assert!(report.findings.iter().any(|finding| {
            finding.check == "pdfa_metadata" && finding.severity == Severity::Error
        }));

        let mut doc = document_with_catalog(lopdf::Dictionary::new(), &[]);
        doc.version = "1.4".to_string();
        let xmp = add_object(
            &mut doc,
            Object::Stream(crate::pdf::objects::make_stream(
                lopdf::Dictionary::new(),
                b"<x:xmpmeta><rdf:Description><pdfaid:part>1</pdfaid:part><pdfaid:conformance>B</pdfaid:conformance></rdf:Description></x:xmpmeta>".to_vec(),
            )),
        );
        let catalog_id = crate::pdf::objects::catalog_id(&doc).expect("catalog");
        let catalog = crate::pdf::objects::dictionary_mut(&mut doc, catalog_id).expect("catalog");
        crate::pdf::objects::set_ref(catalog, b"Metadata".as_slice(), xmp);
        let page_id = page_with_resources(&mut doc, lopdf::Dictionary::new());
        let report = run(&doc, &[page_id], "pdfa").expect("report");
        assert!(report.findings.iter().any(|finding| {
            finding.check == "pdfa_identification" && finding.severity == Severity::Info
        }));
        assert!(!report.findings.iter().any(|finding| finding.check == "pdfa_metadata"));
        assert!(!report.findings.iter().any(|finding| finding.check == "pdfa_version"));

        crate::pdf::objects::trailer_set(
            &mut doc,
            b"Encrypt".as_slice(),
            dict_object(lopdf::Dictionary::new()),
        );
        let report = run(&doc, &[page_id], "pdfa").expect("report");
        assert!(report.findings.iter().any(|finding| {
            finding.check == "pdfa_encryption" && finding.severity == Severity::Error
        }));
    }

    #[test]
    fn the_pdfx_profile_requires_version_trim_box_output_intent_and_refuses_one_a_transparency() {
        let (doc, pages) = document_with_pages(&[(100.0, 100.0)], false, false);
        let report = run(&doc, &pages, "pdfx").expect("report");
        assert!(report.findings.iter().any(|finding| {
            finding.check == "pdfx_version" && finding.severity == Severity::Error
        }));
        assert!(report.findings.iter().any(|finding| {
            finding.check == "pdfx_output_intent" && finding.severity == Severity::Error
        }));
        assert!(report.findings.iter().any(|finding| {
            finding.check == "trim_box" && finding.severity == Severity::Error
        }));

        let mut doc = document_with_catalog(lopdf::Dictionary::new(), &[]);
        doc.version = "1.3".to_string();
        let profile = add_object(
            &mut doc,
            Object::Stream(crate::pdf::objects::make_stream(
                {
                    let mut dict = lopdf::Dictionary::new();
                    dict.set(b"N".as_slice(), Object::Integer(4));
                    dict
                },
                vec![0u8; 8],
            )),
        );
        let mut intent = lopdf::Dictionary::new();
        intent.set(b"S".as_slice(), name_object("GTS_PDFX"));
        crate::pdf::objects::set_ref(&mut intent, b"DestOutputProfile".as_slice(), profile);
        let catalog_id = crate::pdf::objects::catalog_id(&doc).expect("catalog");
        let catalog = crate::pdf::objects::dictionary_mut(&mut doc, catalog_id).expect("catalog");
        catalog.set(b"OutputIntents".as_slice(), array_object(vec![dict_object(intent)]));
        let mut info = lopdf::Dictionary::new();
        info.set(
            b"GTS_PDFXVersion".as_slice(),
            string_object(b"PDF/X-1a:2001".to_vec()),
        );
        let info_id = add_object(&mut doc, dict_object(info));
        crate::pdf::objects::trailer_set(
            &mut doc,
            b"Info".as_slice(),
            crate::pdf::objects::ref_of(info_id),
        );
        let mut alpha = lopdf::Dictionary::new();
        alpha.set(b"ca".as_slice(), real_object(0.5));
        let mut states = lopdf::Dictionary::new();
        states.set(b"GS1".as_slice(), dict_object(alpha));
        let mut resources = lopdf::Dictionary::new();
        resources.set(b"ExtGState".as_slice(), dict_object(states));
        let mut page = lopdf::Dictionary::new();
        page.set(b"Type".as_slice(), name_object("Page"));
        page.set(b"MediaBox".as_slice(), rect_object(0.0, 0.0, 200.0, 200.0));
        page.set(b"TrimBox".as_slice(), rect_object(0.0, 0.0, 190.0, 190.0));
        page.set(b"Resources".as_slice(), dict_object(resources));
        let page_id = add_object(&mut doc, dict_object(page));

        let report = run(&doc, &[page_id], "pdfx").expect("report");
        assert!(report.findings.iter().any(|finding| {
            finding.check == "pdfx_version" && finding.severity == Severity::Info
        }));
        assert!(!report.findings.iter().any(|finding| finding.check == "pdfx_output_intent"));
        assert!(!report.findings.iter().any(|finding| finding.check == "trim_box"));
        assert!(report.findings.iter().any(|finding| {
            finding.check == "pdfx_transparency"
                && finding.severity == Severity::Error
                && finding.page == Some(1)
        }));
    }

    #[test]
    fn an_image_below_the_threshold_is_reported_with_its_dpi() {
        let mut doc = Document::new();
        let image = add_object(
            &mut doc,
            Object::Stream(crate::pdf::objects::make_stream(
                {
                    let mut dict = lopdf::Dictionary::new();
                    dict.set(b"Subtype".as_slice(), name_object("Image"));
                    dict.set(b"Width".as_slice(), Object::Integer(50));
                    dict.set(b"Height".as_slice(), Object::Integer(50));
                    dict
                },
                vec![0u8; 50 * 50],
            )),
        );
        let content = add_object(
            &mut doc,
            Object::Stream(crate::pdf::objects::make_stream(
                lopdf::Dictionary::new(),
                b"q 100 0 0 100 10 10 cm /Im1 Do Q".to_vec(),
            )),
        );
        let mut xobjects = lopdf::Dictionary::new();
        crate::pdf::objects::set_ref(&mut xobjects, b"Im1".as_slice(), image);
        let mut resources = lopdf::Dictionary::new();
        resources.set(b"XObject".as_slice(), dict_object(xobjects));
        let mut page = lopdf::Dictionary::new();
        page.set(b"Type".as_slice(), name_object("Page"));
        page.set(b"MediaBox".as_slice(), rect_object(0.0, 0.0, 200.0, 200.0));
        page.set(b"Resources".as_slice(), dict_object(resources));
        crate::pdf::objects::set_ref(&mut page, b"Contents".as_slice(), content);
        let page_id = add_object(&mut doc, dict_object(page));

        // 50 px over 100 pt is 36 DPI.
        let report = run_with_options(
            &doc,
            &[page_id],
            "offset",
            &PreflightOptions { min_dpi: Some(150) },
        )
        .expect("report");
        assert!(report.findings.iter().any(|finding| {
            finding.check == "image_resolution" && finding.page == Some(1)
        }));

        let without = run(&doc, &[page_id], "offset").expect("report");
        assert!(!without
            .findings
            .iter()
            .any(|finding| finding.check == "image_resolution"));
    }
}
