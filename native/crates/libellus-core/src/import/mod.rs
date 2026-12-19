//! FR-109: Office import through a converter the user names.
//!
//! Two modules: [`office`] validates the converter path and the format, and
//! [`convert`] runs the binary with an argument vector and writes the PDF it
//! produces through the atomic write path. No converter is bundled, none is
//! downloaded, and no shell is involved.

pub mod blank;
pub mod convert;
pub mod office;
pub mod portfolio;

pub use blank::{blank_pdf, BlankSpec, PageSize, A3, A4, LEGAL, LETTER, PAGE_SIZES};
pub use convert::{capped, convert_office, ImportOutcome, OfficeImportReport};
pub use office::{
    first_shell_metacharacter, format_converter_sentence, ConverterSpec, ImportRefusal,
    OfficeFormat, UnsupportedOfficeKind, CONVERTER_SETTING_KEY, IMPORT_LIMITATION,
    OFFICE_FORMATS, REFUSED_CONVERTER_CHARACTERS,
};
pub use portfolio::{
    add as add_attachments, extract as extract_attachment, list as list_attachments,
    Attachment, AttachmentInfo, PORTFOLIO_LIMITATION,
};
