//! PPTX export: one full-bleed page raster per slide.
//!
//! The package uses the shared OPC zip writer in `zip.rs`, so PPTX and DOCX
//! cannot disagree on entry layout. Entries are stored uncompressed: PNG data
//! is already compressed, and the XML is tiny. A slide contains one picture and
//! no text box, so a reader cannot mistake the export for editable layout.
//!
//! The writer takes `RasterImage` values and knows nothing about pdfium. The
//! renderer supplies pixels; this module only encodes them and builds the
//! package.

use crate::error::{CoreError, CoreResult, ErrorCode};
use crate::traits::RasterImage;

/// The sentence every PPTX surface shows before the export runs.
pub const TEXT_NOT_EDITABLE: &str =
    "Each slide is one page raster. Text in the PPTX is a picture and cannot be edited as text.";

const EMU_PER_INCH: u64 = 914_400;
const SLIDE_ID_FIRST: u32 = 256;
const SLIDE_MASTER_ID: u32 = 2_147_483_648;
const SLIDE_LAYOUT_ID: u32 = 2_147_483_649;

/// The package bytes and the size used for every slide.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PptxExport {
    pub bytes: Vec<u8>,
    pub slide_width_px: u32,
    pub slide_height_px: u32,
    /// 1-based slide numbers whose raster differs from the first slide. The
    /// presentation has one slide size, so those pages are stretched to fit.
    pub slides_with_other_size: Vec<u32>,
}

/// Builds a PPTX from already rendered pages.
///
/// The first raster fixes the presentation's slide size. A presentation has a
/// single slide size, so a later page of a different size is stretched to fill
/// its slide and reported through [`PptxExport::slides_with_other_size`].
pub fn write(images: &[RasterImage], dpi: u16) -> CoreResult<PptxExport> {
    let first = images.first().ok_or_else(|| {
        CoreError::new(ErrorCode::EmptyPlan)
            .with_message("There are no pages to export to PPTX.")
    })?;
    if dpi == 0 {
        return Err(CoreError::new(ErrorCode::Unsupported)
            .with_message("A PPTX export needs a resolution above zero.")
            .with_detail("dpi=0"));
    }

    let slide_width_emu = emu(first.width, dpi)?;
    let slide_height_emu = emu(first.height, dpi)?;

    let mut encoded = Vec::with_capacity(images.len());
    let mut slides_with_other_size = Vec::new();
    for (index, image) in images.iter().enumerate() {
        if !image.is_consistent() {
            return Err(CoreError::new(ErrorCode::Internal)
                .with_message("A page raster has a buffer that does not match its dimensions.")
                .with_detail(format!(
                    "slide={} width={} height={} bytes={}",
                    index + 1,
                    image.width,
                    image.height,
                    image.pixels.len()
                )));
        }
        if image.width != first.width || image.height != first.height {
            slides_with_other_size.push(index as u32 + 1);
        }
        encoded.push(encode_png(image)?);
    }

    let slide_count = images.len();
    if slide_count > u16::MAX as usize {
        return Err(CoreError::new(ErrorCode::TooLarge)
            .with_message("This presentation has more slides than PPTX can address."));
    }

    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    entries.push(("[Content_Types].xml".to_string(), content_types(slide_count)));
    entries.push(("_rels/.rels".to_string(), root_rels()));
    entries.push((
        "ppt/presentation.xml".to_string(),
        presentation(slide_count, slide_width_emu, slide_height_emu),
    ));
    entries.push((
        "ppt/_rels/presentation.xml.rels".to_string(),
        presentation_rels(slide_count),
    ));
    entries.push(("ppt/slideMasters/slideMaster1.xml".to_string(), slide_master()));
    entries.push((
        "ppt/slideMasters/_rels/slideMaster1.xml.rels".to_string(),
        slide_master_rels(),
    ));
    entries.push((
        "ppt/slideLayouts/slideLayout1.xml".to_string(),
        slide_layout(),
    ));
    entries.push((
        "ppt/slideLayouts/_rels/slideLayout1.xml.rels".to_string(),
        slide_layout_rels(),
    ));
    entries.push(("ppt/theme/theme1.xml".to_string(), theme()));

    for (index, image) in encoded.iter().enumerate() {
        let number = index + 1;
        entries.push((
            format!("ppt/slides/slide{number}.xml"),
            slide(number, slide_width_emu, slide_height_emu),
        ));
        entries.push((
            format!("ppt/slides/_rels/slide{number}.xml.rels"),
            slide_rels(number),
        ));
        entries.push((format!("ppt/media/image{number}.png"), image.clone()));
    }

    Ok(PptxExport {
        bytes: crate::zip::pack(entries)?,
        slide_width_px: first.width,
        slide_height_px: first.height,
        slides_with_other_size,
    })
}

fn emu(pixels: u32, dpi: u16) -> CoreResult<u64> {
    let inches = f64::from(pixels) / f64::from(dpi);
    let value = (inches * EMU_PER_INCH as f64).round();
    if !value.is_finite() || value <= 0.0 || value > u64::MAX as f64 {
        return Err(CoreError::new(ErrorCode::TooLarge)
            .with_message("A page raster is too large for a PPTX slide."));
    }
    Ok(value as u64)
}

fn encode_png(image: &RasterImage) -> CoreResult<Vec<u8>> {
    crate::pdf::xobject::encode_png(image)
}

fn content_types(slide_count: usize) -> Vec<u8> {
    let mut out = String::new();
    push_xml_header(&mut out);
    out.push_str(
        "<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
<Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
<Default Extension=\"xml\" ContentType=\"application/xml\"/>\
<Default Extension=\"png\" ContentType=\"image/png\"/>\
<Override PartName=\"/ppt/presentation.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml\"/>\
<Override PartName=\"/ppt/slideMasters/slideMaster1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml\"/>\
<Override PartName=\"/ppt/slideLayouts/slideLayout1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml\"/>\
<Override PartName=\"/ppt/theme/theme1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.theme+xml\"/>",
    );
    for number in 1..=slide_count {
        out.push_str(&format!(
            "<Override PartName=\"/ppt/slides/slide{number}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slide+xml\"/>"
        ));
    }
    out.push_str("</Types>");
    out.into_bytes()
}

fn root_rels() -> Vec<u8> {
    xml(
        "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"ppt/presentation.xml\"/>\
</Relationships>",
    )
}

fn presentation(slide_count: usize, width: u64, height: u64) -> Vec<u8> {
    let mut out = String::new();
    push_xml_header(&mut out);
    out.push_str(&format!(
        "<p:presentation xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" \
xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\">\
<p:sldMasterIdLst>\
<p:sldMasterId id=\"{SLIDE_MASTER_ID}\" r:id=\"rId1\"/>\
</p:sldMasterIdLst><p:sldIdLst>"
    ));
    for number in 0..slide_count {
        let id = SLIDE_ID_FIRST.saturating_add(number as u32);
        let relationship = number as u32 + 2;
        out.push_str(&format!(
            "<p:sldId id=\"{id}\" r:id=\"rId{relationship}\"/>"
        ));
    }
    out.push_str(&format!(
        "</p:sldIdLst><p:sldSz cx=\"{width}\" cy=\"{height}\" type=\"custom\"/>\
<p:notesSz cx=\"{height}\" cy=\"{width}\"/></p:presentation>"
    ));
    out.into_bytes()
}

fn presentation_rels(slide_count: usize) -> Vec<u8> {
    let mut out = String::new();
    push_xml_header(&mut out);
    out.push_str(
        "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster\" Target=\"slideMasters/slideMaster1.xml\"/>",
    );
    for number in 1..=slide_count {
        out.push_str(&format!(
            "<Relationship Id=\"rId{}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide\" Target=\"slides/slide{number}.xml\"/>",
            number + 1
        ));
    }
    out.push_str("</Relationships>");
    out.into_bytes()
}

fn slide_master() -> Vec<u8> {
    xml(&format!(
        "<p:sldMaster xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" \
xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\">\
<p:cSld><p:spTree>{}{}</p:spTree></p:cSld>\
<p:clrMap accent1=\"accent1\" accent2=\"accent2\" accent3=\"accent3\" accent4=\"accent4\" \
accent5=\"accent5\" accent6=\"accent6\" bg1=\"lt1\" bg2=\"lt2\" \
folHlink=\"folHlink\" hlink=\"hlink\" tx1=\"dk1\" tx2=\"dk2\"/>\
<p:sldLayoutIdLst><p:sldLayoutId id=\"{SLIDE_LAYOUT_ID}\" r:id=\"rId1\"/></p:sldLayoutIdLst>\
<p:txStyles>{}{}{}</p:txStyles></p:sldMaster>",
        group_shape_properties(1),
        group_transform(),
        text_style("titleStyle"),
        text_style("bodyStyle"),
        text_style("otherStyle"),
    ))
}

fn slide_layout() -> Vec<u8> {
    xml(&format!(
        "<p:sldLayout xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" \
xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" \
type=\"blank\" preserve=\"1\">\
<p:cSld name=\"Blank\"><p:spTree>{}{}</p:spTree></p:cSld>\
<p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sldLayout>",
        group_shape_properties(1),
        group_transform(),
    ))
}

fn slide(number: usize, width: u64, height: u64) -> Vec<u8> {
    xml(&format!(
        "<p:sld xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" \
xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\">\
<p:cSld><p:spTree>{}{}\
<p:pic><p:nvPicPr>\
<p:cNvPr id=\"2\" name=\"Page {number}\"/>\
<p:cNvPicPr><a:picLocks noChangeAspect=\"0\"/></p:cNvPicPr>\
<p:nvPr/></p:nvPicPr>\
<p:blipFill><a:blip r:embed=\"rId1\"/><a:stretch><a:fillRect/></a:stretch></p:blipFill>\
<p:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"{width}\" cy=\"{height}\"/></a:xfrm>\
<a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr>\
</p:pic></p:spTree></p:cSld>\
<p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>",
        group_shape_properties(1),
        group_transform(),
    ))
}

fn slide_rels(number: usize) -> Vec<u8> {
    xml(&format!(
        "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/image\" Target=\"../media/image{number}.png\"/>\
</Relationships>"
    ))
}

fn slide_master_rels() -> Vec<u8> {
    xml(
        "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout\" Target=\"../slideLayouts/slideLayout1.xml\"/>\
<Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme\" Target=\"../theme/theme1.xml\"/>\
</Relationships>",
    )
}

fn slide_layout_rels() -> Vec<u8> {
    xml(
        "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster\" Target=\"../slideMasters/slideMaster1.xml\"/>\
</Relationships>",
    )
}

fn group_shape_properties(id: u32) -> String {
    format!(
        "<p:nvGrpSpPr><p:cNvPr id=\"{id}\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>"
    )
}

fn group_transform() -> String {
    "<p:grpSpPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/>\
<a:chOff x=\"0\" y=\"0\"/><a:chExt cx=\"0\" cy=\"0\"/></a:xfrm></p:grpSpPr>".to_string()
}

fn text_style(name: &str) -> String {
    format!(
        "<p:{name}><a:lvl1pPr algn=\"l\"><a:defRPr sz=\"1800\"/></a:lvl1pPr></p:{name}>"
    )
}

fn theme() -> Vec<u8> {
    xml(
        "<a:theme xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" name=\"Libellus\">\
<a:themeElements>\
<a:clrScheme name=\"Libellus\">\
<a:dk1><a:sysClr val=\"windowText\" lastClr=\"000000\"/></a:dk1>\
<a:lt1><a:sysClr val=\"window\" lastClr=\"FFFFFF\"/></a:lt1>\
<a:dk2><a:srgbClr val=\"44546A\"/></a:dk2>\
<a:lt2><a:srgbClr val=\"E7E6E6\"/></a:lt2>\
<a:accent1><a:srgbClr val=\"4472C4\"/></a:accent1>\
<a:accent2><a:srgbClr val=\"ED7D31\"/></a:accent2>\
<a:accent3><a:srgbClr val=\"A5A5A5\"/></a:accent3>\
<a:accent4><a:srgbClr val=\"FFC000\"/></a:accent4>\
<a:accent5><a:srgbClr val=\"5B9BD5\"/></a:accent5>\
<a:accent6><a:srgbClr val=\"70AD47\"/></a:accent6>\
<a:hlink><a:srgbClr val=\"0563C1\"/></a:hlink>\
<a:folHlink><a:srgbClr val=\"954F72\"/></a:folHlink>\
</a:clrScheme>\
<a:fontScheme name=\"Libellus\">\
<a:majorFont><a:latin typeface=\"Arial\"/><a:ea typeface=\"\"/><a:cs typeface=\"\"/></a:majorFont>\
<a:minorFont><a:latin typeface=\"Arial\"/><a:ea typeface=\"\"/><a:cs typeface=\"\"/></a:minorFont>\
</a:fontScheme>\
<a:fmtScheme name=\"Libellus\">\
<a:fillStyleLst>\
<a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill>\
<a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill>\
<a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill>\
</a:fillStyleLst>\
<a:lnStyleLst>\
<a:ln w=\"6350\"><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill></a:ln>\
<a:ln w=\"12700\"><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill></a:ln>\
<a:ln w=\"19050\"><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill></a:ln>\
</a:lnStyleLst>\
<a:effectStyleLst><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle></a:effectStyleLst>\
<a:bgFillStyleLst>\
<a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill>\
<a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill>\
<a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill>\
</a:bgFillStyleLst>\
</a:fmtScheme></a:themeElements></a:theme>",
    )
}

fn push_xml_header(out: &mut String) {
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>");
}

fn xml(body: &str) -> Vec<u8> {
    let mut out = String::new();
    push_xml_header(&mut out);
    out.push_str(body);
    out.into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_raster_becomes_one_slide_with_one_picture() {
        let image = RasterImage::new(4, 3, vec![255; 4 * 3 * 4]);
        let export = write(&[image], 150).expect("pptx");
        assert_eq!(export.slide_width_px, 4);
        assert_eq!(export.slide_height_px, 3);
        assert!(export.slides_with_other_size.is_empty());
        assert!(export.bytes.starts_with(&0x0403_4b50u32.to_le_bytes()));
    }

    #[test]
    fn a_second_slide_of_another_size_is_reported() {
        let first = RasterImage::new(4, 3, vec![255; 4 * 3 * 4]);
        let second = RasterImage::new(5, 3, vec![255; 5 * 3 * 4]);
        let export = write(&[first, second], 150).expect("pptx");
        assert_eq!(export.slides_with_other_size, vec![2]);
    }

    #[test]
    fn an_empty_export_is_refused() {
        assert_eq!(write(&[], 150).err().map(|error| error.code), Some(ErrorCode::EmptyPlan));
    }
}
