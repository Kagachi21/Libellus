//! Print imposition: pages placed on sheets, written as a print-ready PDF.
//!
//! Libellus imposes the sheet and hands the resulting file to the operating
//! system's print dialog. It does not drive a printer and contains no driver
//! code; that boundary is stated in the print report and in the dialog.
//!
//! The only matrix in this module comes from [`ImpositionTransform`] in `geom`.
//! A second copy of "scale this page into that slot" would be the same defect
//! class as a second rotation normaliser: one feature would be right and the
//! other subtly wrong, with no error anywhere.
//!
//! Placing a page copies its content streams into a Form XObject. The source
//! page objects are left in the document, unreferenced by `/Pages`, so a
//! destination that named one still resolves; annotations are not drawn on the
//! sheet because their appearances live outside page content. The report says
//! so, rather than producing a print that silently omits comments.

use lopdf::{Dictionary, Document, Object, ObjectId};

use crate::error::{CoreError, CoreResult, ErrorCode};
use crate::geom::{ImpositionTransform, PdfRect};
use crate::overlay::PageSelection;
use crate::pdf::append::append_to_page;
use crate::pdf::content::ContentBuilder;
use crate::pdf::objects;
use crate::pdf::objects::{
    add_object, array_from_rect, array_object, dict_get, dict_object, dictionary_mut,
    dictionary_of, integer_object, make_stream, name_object, object_at, real_object, ref_of,
    resolve, set_object, stream_content,
};

/// A sheet size in points, before orientation is applied.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SheetSize {
    A4,
    Letter,
    A3,
}

impl SheetSize {
    /// The one list the CLI flags and the GUI picker both read.
    pub const ALL: [SheetSize; 3] = [Self::A4, Self::Letter, Self::A3];

    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "a4" => Some(Self::A4),
            "letter" => Some(Self::Letter),
            "a3" => Some(Self::A3),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::A4 => "a4",
            Self::Letter => "letter",
            Self::A3 => "a3",
        }
    }

    /// The unrotated size: portrait is `(w, h)`, landscape swaps the two.
    pub fn size_pt(self, orientation: Orientation) -> (f64, f64) {
        let (w, h) = match self {
            Self::A4 => (595.28, 841.89),
            Self::Letter => (612.0, 792.0),
            Self::A3 => (841.89, 1190.55),
        };
        match orientation {
            Orientation::Portrait => (w, h),
            Orientation::Landscape => (h, w),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Orientation {
    Portrait,
    Landscape,
}

impl Orientation {
    /// The one list the CLI flags and the GUI picker both read.
    pub const ALL: [Orientation; 2] = [Self::Portrait, Self::Landscape];

    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "portrait" => Some(Self::Portrait),
            "landscape" => Some(Self::Landscape),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Portrait => "portrait",
            Self::Landscape => "landscape",
        }
    }
}

/// How many source pages land on one sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NUp {
    pub columns: u32,
    pub rows: u32,
}

impl NUp {
    pub fn new(columns: u32, rows: u32) -> CoreResult<Self> {
        if columns == 0 || rows == 0 || columns > 4 || rows > 4 {
            return Err(CoreError::new(ErrorCode::Unsupported)
                .with_message("N-up must be between 1x1 and 4x4."));
        }
        Ok(Self { columns, rows })
    }

    pub fn per_sheet(self) -> u32 {
        self.columns.saturating_mul(self.rows)
    }

    /// Parses `2x2`. The parser lives here because the value is a structural
    /// choice, not a UI string: the app and the CLI must accept the same set.
    pub fn parse(text: &str) -> Option<Self> {
        let parts: Vec<&str> = text.trim().split(|ch| ch == 'x' || ch == 'X').collect();
        if parts.len() != 2 {
            return None;
        }
        let columns = parts[0].parse::<u32>().ok()?;
        let rows = parts[1].parse::<u32>().ok()?;
        Self::new(columns, rows).ok()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Marks {
    None,
    Crop,
}

impl Marks {
    /// The one list the CLI flags and the GUI picker both read.
    pub const ALL: [Marks; 2] = [Self::None, Self::Crop];

    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "none" => Some(Self::None),
            "crop" => Some(Self::Crop),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Crop => "crop",
        }
    }
}

/// One print job. `pages` holds 0-based output indices, as every other side
/// input does; the CLI converts its 1-based range once at the boundary.
#[derive(Debug, Clone, PartialEq)]
pub struct PrintJob {
    pub sheet: SheetSize,
    pub orientation: Orientation,
    pub nup: NUp,
    pub booklet: bool,
    pub marks: Marks,
    pub pages: PageSelection,
}

impl PrintJob {
    pub fn sheet_size(&self) -> (f64, f64) {
        if self.booklet {
            self.sheet.size_pt(Orientation::Landscape)
        } else {
            self.sheet.size_pt(self.orientation)
        }
    }

    /// The grid a job actually uses. A booklet is always two pages side by side
    /// on a landscape sheet, whatever N-up the caller also supplied.
    pub fn grid(&self) -> NUp {
        if self.booklet {
            NUp {
                columns: 2,
                rows: 1,
            }
        } else {
            self.nup
        }
    }

    /// Booklet page order: `[last, first]`, `[second, last-1]`, … with `None`
    /// for a blank half-sheet. Imposing `[1,2,3]` as a booklet puts a blank in
    /// the second slot of the first sheet, which is how a folded sheet works.
    pub fn booklet_order(count: usize) -> Vec<Option<u32>> {
        let mut order = Vec::with_capacity(count.div_ceil(2) * 2);
        let mut first = 0usize;
        let mut last = count;
        while first < last {
            order.push(u32::try_from(first).ok());
            last = last.saturating_sub(1);
            order.push(if last > first {
                u32::try_from(last).ok()
            } else {
                None
            });
            first = first.saturating_add(1);
        }
        order
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
        }
    }
}

/// One finding from the print preflight gate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// 0-based output page index, or `None` for a document-level finding.
    pub page: Option<u32>,
    pub severity: Severity,
    pub message: String,
}

/// Checks only what can be decided from the page dictionaries.
///
/// A check that needs pixels is not guessed here: it is reported unavailable by
/// the caller's own rule in FR-111, not silently passed.
pub fn preflight(
    doc: &Document,
    page_ids: &[ObjectId],
    job: &PrintJob,
) -> CoreResult<Vec<Finding>> {
    if page_ids.is_empty() {
        return Ok(vec![Finding {
            page: None,
            severity: Severity::Error,
            message: "The document has no pages to print.".to_string(),
        }]);
    }

    let (sheet_w, sheet_h) = job.sheet_size();
    let mut findings = Vec::new();
    for (index, page_id) in page_ids.iter().enumerate() {
        if !job.pages.selects(u32::try_from(index).unwrap_or(u32::MAX)) {
            continue;
        }
        let inherited = crate::pdf::inherit::resolve(doc, *page_id);
        let Some(box_) = inherited.crop_box.or(inherited.media_box) else {
            findings.push(Finding {
                page: Some(u32::try_from(index).unwrap_or(u32::MAX)),
                severity: Severity::Error,
                message: "The page declares no box, so it cannot be placed on a sheet."
                    .to_string(),
            });
            continue;
        };
        if !box_.is_finite() || !box_.is_normalized() {
            findings.push(Finding {
                page: Some(u32::try_from(index).unwrap_or(u32::MAX)),
                severity: Severity::Error,
                message: "The page box is not finite and ordered.".to_string(),
            });
        }
        if (inherited.user_unit - 1.0).abs() > f64::EPSILON {
            findings.push(Finding {
                page: Some(u32::try_from(index).unwrap_or(u32::MAX)),
                severity: Severity::Error,
                message: format!(
                    "The page declares /UserUnit {}, which imposition cannot scale honestly.",
                    inherited.user_unit
                ),
            });
        }
        let grid = job.grid();
        if let Ok(t) = ImpositionTransform::new(
            sheet_w,
            sheet_h,
            box_.width(),
            box_.height(),
            grid.columns,
            grid.rows,
            0.0,
            0,
            0,
        ) {
            if t.matrix().0 < 0.1 {
                findings.push(Finding {
                    page: Some(u32::try_from(index).unwrap_or(u32::MAX)),
                    severity: Severity::Warning,
                    message: "The page is scaled below 10% to fit the sheet.".to_string(),
                });
            }
        }
    }
    Ok(findings)
}

/// One occupied slot on a preview sheet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SheetSlot {
    /// 1-based output page number placed in this slot.
    pub page: u32,
    pub column: u32,
    pub row: u32,
}

/// One sheet of the imposition, as a preview draws it.
#[derive(Debug, Clone, PartialEq)]
pub struct SheetPlan {
    /// 1-based sheet number.
    pub number: u32,
    pub width_pt: f64,
    pub height_pt: f64,
    pub columns: u32,
    pub rows: u32,
    /// Only the occupied slots; an empty slot is a blank half-sheet, which a
    /// booklet produces when the selected page count is odd.
    pub slots: Vec<SheetSlot>,
}

/// What a job would produce, computed without touching a document.
#[derive(Debug, Clone, PartialEq)]
pub struct PrintPlan {
    pub selected_pages: u32,
    pub sheets: Vec<SheetPlan>,
}

/// The sheet order a job produces: which selected page lands in which slot.
///
/// `selected` holds 1-based output page numbers in print order, exactly the
/// order `impose` receives as page ids. `impose` and this function apply the
/// same booklet order and grid, so a preview cannot disagree with the file.
pub fn plan(selected: &[u32], job: &PrintJob) -> PrintPlan {
    let order: Vec<Option<u32>> = if job.booklet {
        PrintJob::booklet_order(selected.len())
            .into_iter()
            .map(|index| index.and_then(|at| selected.get(at as usize).copied()))
            .collect()
    } else {
        selected.iter().copied().map(Some).collect()
    };
    let grid = job.grid();
    let per_sheet = grid.per_sheet() as usize;
    let sheet_count = order.len().div_ceil(per_sheet).max(1);
    let (width_pt, height_pt) = job.sheet_size();
    let mut sheets = Vec::with_capacity(sheet_count);
    for sheet in 0..sheet_count {
        let mut slots = Vec::new();
        for slot in 0..per_sheet {
            let at = sheet * per_sheet + slot;
            let Some(page) = order.get(at).copied().flatten() else {
                continue;
            };
            slots.push(SheetSlot {
                page,
                column: u32::try_from(slot % grid.columns as usize).unwrap_or(0),
                row: u32::try_from(slot / grid.columns as usize).unwrap_or(0),
            });
        }
        sheets.push(SheetPlan {
            number: u32::try_from(sheet).unwrap_or(u32::MAX).saturating_add(1),
            width_pt,
            height_pt,
            columns: grid.columns,
            rows: grid.rows,
            slots,
        });
    }
    PrintPlan {
        selected_pages: u32::try_from(selected.len()).unwrap_or(u32::MAX),
        sheets,
    }
}

/// Replaces the document's page tree with imposed sheets.
///
/// The returned ids are the sheet pages, in sheet order. The caller puts them
/// in `GraftOutput.pages` so later steps report the sheet count a reader sees.
pub fn impose(
    doc: &mut Document,
    page_ids: &[ObjectId],
    job: &PrintJob,
) -> CoreResult<Vec<ObjectId>> {
    let findings = preflight(doc, page_ids, job)?;
    if findings.iter().any(|finding| finding.severity == Severity::Error) {
        return Err(CoreError::new(ErrorCode::Unsupported)
            .with_message("Print preflight found an error, so no sheet was written.")
            .with_detail(format!(
                "errors={}",
                findings
                    .iter()
                    .filter(|finding| finding.severity == Severity::Error)
                    .count()
            )));
    }

    let selected: Vec<ObjectId> = page_ids
        .iter()
        .enumerate()
        .filter(|(index, _)| job.pages.selects(u32::try_from(*index).unwrap_or(u32::MAX)))
        .map(|(_, id)| *id)
        .collect();
    let order = if job.booklet {
        PrintJob::booklet_order(selected.len())
            .into_iter()
            .map(|index| index.and_then(|at| selected.get(at as usize).copied()))
            .collect::<Vec<Option<ObjectId>>>()
    } else {
        selected.into_iter().map(Some).collect()
    };

    let grid = job.grid();
    let per_sheet = grid.per_sheet() as usize;
    let sheet_count = order.len().div_ceil(per_sheet).max(1);
    let (sheet_w, sheet_h) = job.sheet_size();
    let parent = page_ids
        .first()
        .and_then(|id| dictionary_of(doc, *id))
        .and_then(|page| dict_get(page, b"Parent".as_slice()))
        .and_then(objects::object_id)
        .ok_or_else(|| {
            CoreError::new(ErrorCode::Damaged)
                .with_message("The page tree has no parent, so sheets could not be attached.")
        })?;

    // Every form is built before any sheet page is created: a sheet's resource
    // dictionary then owns only references that already exist.
    let mut forms: Vec<Option<ObjectId>> = Vec::with_capacity(order.len());
    for id in &order {
        match id {
            Some(page_id) => forms.push(Some(page_form(doc, *page_id)?)),
            None => forms.push(None),
        }
    }

    let mut sheets = Vec::with_capacity(sheet_count);
    for sheet in 0..sheet_count {
        let page_id = add_object(doc, Object::Dictionary(Dictionary::new()));
        let mut content = ContentBuilder::new();
        let mut xobjects = Dictionary::new();

        for slot in 0..per_sheet {
            let at = sheet * per_sheet + slot;
            let Some((source_id, form_id)) = order
                .get(at)
                .zip(forms.get(at))
                .and_then(|(source, form)| (*source).zip(*form))
            else {
                continue;
            };
            let box_ = {
                let inherited = crate::pdf::inherit::resolve(doc, source_id);
                inherited.crop_box.or(inherited.media_box).ok_or_else(|| {
                    CoreError::new(ErrorCode::Damaged)
                        .with_message("A page lost its box before imposition.")
                })?
            };
            let column = u32::try_from(slot % grid.columns as usize).unwrap_or(0);
            let row = u32::try_from(slot / grid.columns as usize).unwrap_or(0);
            let transform = ImpositionTransform::new(
                sheet_w,
                sheet_h,
                box_.width(),
                box_.height(),
                grid.columns,
                grid.rows,
                0.0,
                column,
                row,
            )?;
            let (a, b, c, d, e, f) = transform.matrix();
            let name = format!("LibellusPrint{slot}");
            xobjects.set(name.as_bytes(), ref_of(form_id));

            content.save_state();
            content.concat_matrix(a, b, c, d, e, f);
            content.draw_xobject(&name);
            content.restore_state();

            if job.marks == Marks::Crop {
                draw_crop_marks(&mut content, transform.placed_rect());
            }
        }

        let mut resources = Dictionary::new();
        resources.set(b"XObject".as_slice(), dict_object(xobjects));
        let page = dictionary_mut(doc, page_id).ok_or_else(no_page)?;
        set_object(page, b"Type".as_slice(), name_object("Page"));
        set_object(page, b"Parent".as_slice(), ref_of(parent));
        set_object(
            page,
            b"MediaBox".as_slice(),
            array_object(array_from_rect(PdfRect::new(0.0, 0.0, sheet_w, sheet_h))),
        );
        set_object(page, b"Resources".as_slice(), dict_object(resources));
        append_to_page(doc, page_id, content.as_str().as_bytes())?;
        sheets.push(page_id);
    }

    let kids: Vec<Object> = sheets.iter().map(|id| ref_of(*id)).collect();
    let count = kids.len() as i64;
    let pages = dictionary_mut(doc, parent).ok_or_else(no_page)?;
    set_object(pages, b"Kids".as_slice(), array_object(kids));
    set_object(pages, b"Count".as_slice(), integer_object(count));

    Ok(sheets)
}

/// Copies one page's content into a Form XObject with its own resources.
fn page_form(doc: &mut Document, page_id: ObjectId) -> CoreResult<ObjectId> {
    let (box_, resources, content) = {
        let inherited = crate::pdf::inherit::resolve(doc, page_id);
        let box_ = inherited.crop_box.or(inherited.media_box).ok_or_else(|| {
            CoreError::new(ErrorCode::Damaged)
                .with_message("A page has no box, so it could not be placed on a sheet.")
        })?;
        let page = dictionary_of(doc, page_id).ok_or_else(no_page)?;
        let resources = match dict_get(page, b"Resources".as_slice()) {
            Some(value) => objects::dict_of(doc, value)
                .cloned()
                .unwrap_or_else(Dictionary::new),
            None => Dictionary::new(),
        };
        let content = page_content(doc, page_id)?;
        (box_, resources, content)
    };

    let mut form = Dictionary::new();
    form.set(b"Type".as_slice(), name_object("XObject"));
    form.set(b"Subtype".as_slice(), name_object("Form"));
    form.set(b"FormType".as_slice(), integer_object(1));
    form.set(
        b"BBox".as_slice(),
        array_object(array_from_rect(PdfRect::new(
            0.0,
            0.0,
            box_.width(),
            box_.height(),
        ))),
    );
    if box_.llx != 0.0 || box_.lly != 0.0 {
        form.set(
            b"Matrix".as_slice(),
            array_object(vec![
                real_object(1.0),
                real_object(0.0),
                real_object(0.0),
                real_object(1.0),
                real_object(box_.llx),
                real_object(box_.lly),
            ]),
        );
    }
    form.set(b"Resources".as_slice(), dict_object(resources));
    Ok(add_object(doc, Object::Stream(make_stream(form, content))))
}

/// The decoded bytes of a page's `/Contents`, in order.
///
/// A reference to an array is followed once; nested arrays are not expected in
/// a conforming file and are refused rather than flattened in a second way.
fn page_content(doc: &Document, page_id: ObjectId) -> CoreResult<Vec<u8>> {
    let page = dictionary_of(doc, page_id).ok_or_else(no_page)?;
    let raw = match dict_get(page, b"Contents".as_slice()) {
        Some(value) => value,
        None => return Ok(Vec::new()),
    };
    let items: Vec<&Object> = match resolve(doc, raw) {
        Some(Object::Array(items)) => items.iter().collect(),
        Some(other) => vec![other],
        None => {
            return Err(CoreError::new(ErrorCode::Damaged)
                .with_message("A page's /Contents names an object that does not exist."))
        }
    };
    let mut out = Vec::new();
    for item in items {
        let stream = match resolve(doc, item) {
            Some(Object::Stream(stream)) => stream,
            _ => {
                return Err(CoreError::new(ErrorCode::Damaged)
                    .with_message("A page's /Contents names something that is not a stream."))
            }
        };
        let (bytes, _) = stream_content(stream);
        out.extend_from_slice(&bytes);
        if !out.ends_with(b"\n") {
            out.push(b'\n');
        }
    }
    Ok(out)
}

/// Eight short strokes around a placed page, outside its visible rectangle.
fn draw_crop_marks(content: &mut ContentBuilder, rect: PdfRect) {
    let gap = 3.0;
    let length = 12.0;
    content.set_line_width(0.5);
    let x_left = rect.llx - gap;
    let x_right = rect.urx + gap;
    let y_bottom = rect.lly - gap;
    let y_top = rect.ury + gap;

    for x in [x_left, x_right] {
        let direction = if x == x_left { -1.0 } else { 1.0 };
        content.move_to(crate::geom::PdfPoint::new(x, rect.lly));
        content.line_to(crate::geom::PdfPoint::new(
            x + direction * length,
            rect.lly,
        ));
        content.stroke();
        content.move_to(crate::geom::PdfPoint::new(x, rect.ury));
        content.line_to(crate::geom::PdfPoint::new(
            x + direction * length,
            rect.ury,
        ));
        content.stroke();
    }
    for y in [y_bottom, y_top] {
        let direction = if y == y_bottom { -1.0 } else { 1.0 };
        content.move_to(crate::geom::PdfPoint::new(rect.llx, y));
        content.line_to(crate::geom::PdfPoint::new(
            rect.llx,
            y + direction * length,
        ));
        content.stroke();
        content.move_to(crate::geom::PdfPoint::new(rect.urx, y));
        content.line_to(crate::geom::PdfPoint::new(
            rect.urx,
            y + direction * length,
        ));
        content.stroke();
    }
}

fn no_page() -> CoreError {
    CoreError::new(ErrorCode::Damaged)
        .with_message("A page disappeared while it was being imposed.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_two_up_sheet_holds_half_the_pages() {
        let job = PrintJob {
            sheet: SheetSize::A4,
            orientation: Orientation::Landscape,
            nup: NUp::new(2, 2).expect("grid"),
            booklet: false,
            marks: Marks::Crop,
            pages: PageSelection::All,
        };
        assert_eq!(job.grid().per_sheet(), 4);
        assert_eq!(job.sheet_size(), (841.89, 595.28));
    }

    #[test]
    fn booklet_order_puts_the_last_page_facing_the_first() {
        assert_eq!(
            PrintJob::booklet_order(4),
            vec![Some(0), Some(3), Some(1), Some(2)]
        );
        assert_eq!(
            PrintJob::booklet_order(3),
            vec![Some(0), Some(2), Some(1), None]
        );
    }

    #[test]
    fn a_booklet_overrides_the_callers_grid_and_orientation() {
        let job = PrintJob {
            sheet: SheetSize::A4,
            orientation: Orientation::Portrait,
            nup: NUp::new(1, 1).expect("grid"),
            booklet: true,
            marks: Marks::None,
            pages: PageSelection::All,
        };
        assert_eq!(job.grid(), NUp { columns: 2, rows: 1 });
        assert!(job.sheet_size().0 > job.sheet_size().1);
    }

    #[test]
    fn nup_parses_only_bounded_grids() {
        assert_eq!(
            NUp::parse("2x2"),
            Some(NUp {
                columns: 2,
                rows: 2
            })
        );
        assert!(NUp::parse("5x1").is_none());
        assert!(NUp::parse("2-2").is_none());
    }

    #[test]
    fn a_two_by_two_job_plans_its_sheets_and_slots() {
        let job = PrintJob {
            sheet: SheetSize::A4,
            orientation: Orientation::Portrait,
            nup: NUp::new(2, 2).expect("grid"),
            booklet: false,
            marks: Marks::None,
            pages: PageSelection::All,
        };
        let plan = plan(&[1, 2, 3, 4, 5], &job);
        assert_eq!(plan.selected_pages, 5);
        assert_eq!(plan.sheets.len(), 2);
        let first = &plan.sheets[0];
        assert_eq!(first.columns, 2);
        assert_eq!(first.rows, 2);
        assert_eq!(first.slots.len(), 4);
        assert_eq!(
            first.slots.iter().map(|slot| (slot.page, slot.column, slot.row)).collect::<Vec<_>>(),
            vec![(1, 0, 0), (2, 1, 0), (3, 0, 1), (4, 1, 1)]
        );
        let second = &plan.sheets[1];
        assert_eq!(second.slots.len(), 1);
        assert_eq!(second.slots[0].page, 5);
        assert_eq!(second.slots[0].column, 0);
        assert_eq!(second.slots[0].row, 0);
    }

    #[test]
    fn a_booklet_plan_puts_the_last_page_first_and_leaves_the_odd_slot_blank() {
        let job = PrintJob {
            sheet: SheetSize::A4,
            orientation: Orientation::Portrait,
            nup: NUp::new(4, 4).expect("grid"),
            booklet: true,
            marks: Marks::None,
            pages: PageSelection::All,
        };
        let plan = plan(&[1, 2, 3], &job);
        assert_eq!(plan.sheets.len(), 2);
        for sheet in &plan.sheets {
            assert_eq!((sheet.columns, sheet.rows), (2, 1));
            assert_eq!(sheet.width_pt, 841.89, "a booklet is always landscape");
        }
        let first: Vec<u32> = plan.sheets[0].slots.iter().map(|slot| slot.page).collect();
        assert_eq!(first, vec![1, 3]);
        let second: Vec<u32> = plan.sheets[1].slots.iter().map(|slot| slot.page).collect();
        assert_eq!(second, vec![2], "the fourth slot of a three-page booklet is blank");
    }

    #[test]
    fn a_plan_of_no_selected_pages_still_reports_one_blank_sheet() {
        let job = PrintJob {
            sheet: SheetSize::Letter,
            orientation: Orientation::Landscape,
            nup: NUp::new(1, 1).expect("grid"),
            booklet: false,
            marks: Marks::None,
            pages: PageSelection::All,
        };
        let plan = plan(&[], &job);
        assert_eq!(plan.selected_pages, 0);
        assert_eq!(plan.sheets.len(), 1);
        assert!(plan.sheets[0].slots.is_empty());
        assert_eq!((plan.sheets[0].width_pt, plan.sheets[0].height_pt), (792.0, 612.0));
    }
}
