//! Image XObjects for streams this product writes.
//!
//! JPEG bytes are passed through with `/DCTDecode`: recompressing a user's image
//! would change its pixels, and this path has no JPEG decoder. The export encoder
//! in `export::job` writes JPEG files, never PDF image streams. The image's
//! dimensions and component count are read from its SOF marker so the dictionary
//! a reader sees matches the bytes it has to decode.
//!
//! PNG bytes are not accepted here. PDF has no `/PNGDecode`; accepting those bytes would
//! require a decoder and a re-encode, which is a second subsystem rather than an
//! XObject constructor. A decoded [`RasterImage`] is accepted, because its samples are
//! already in the form an image XObject carries.

use lopdf::{Dictionary, Document, Object, ObjectId};

use super::objects::{add_object, dict_get, dictionary_of, get_name, integer_object, make_stream, name_object, ref_of};
use super::zlib;
use crate::error::{CoreError, CoreResult, ErrorCode};
use crate::traits::RasterImage;

/// A JPEG whose header has been checked against the bytes that will be embedded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JpegImage {
    bytes: Vec<u8>,
    width: u32,
    height: u32,
    components: u8,
}

impl JpegImage {
    /// Checks the SOI, one SOF marker and the EOI before accepting the bytes.
    pub fn from_bytes(bytes: Vec<u8>) -> CoreResult<Self> {
        let info = jpeg_info(&bytes)?;
        Ok(Self {
            bytes,
            width: info.width,
            height: info.height,
            components: info.components,
        })
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct JpegInfo {
    width: u32,
    height: u32,
    components: u8,
}

/// The eight bytes every PNG file begins with.
const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

/// 8-bit pixels separated into colour and alpha planes, row-major, y down.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PngImage {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
    pub alpha: Vec<u8>,
}

impl PngImage {
    /// Interleaves colour and alpha into the RGBA8 form a `RasterImage` carries,
    /// which is what `images_to_pdf` takes. One conversion, so a pasted or
    /// imported PNG and a rendered page reach that entry point in the same
    /// shape.
    pub fn to_raster(&self) -> CoreResult<RasterImage> {
        let pixel_count = (self.width as usize)
            .checked_mul(self.height as usize)
            .ok_or_else(|| {
                CoreError::new(ErrorCode::TooLarge)
                    .with_message("The PNG's pixel dimensions overflow a buffer size.")
            })?;
        if self.rgb.len() != pixel_count.saturating_mul(3)
            || self.alpha.len() != pixel_count
        {
            return Err(CoreError::new(ErrorCode::Internal).with_message(
                "The decoded PNG planes do not match its dimensions, so no page was built.",
            ));
        }
        let mut pixels = Vec::with_capacity(pixel_count.saturating_mul(4));
        for index in 0..pixel_count {
            let colour = index * 3;
            pixels.extend_from_slice(&self.rgb[colour..colour + 3]);
            pixels.push(self.alpha[index]);
        }
        Ok(RasterImage::new(self.width, self.height, pixels))
    }
}

/// An image supplied by the caller, decoded only as far as the writer needs.
///
/// Quick sign, FR-97 replacement and any later raster import share this type so
/// the codec choice and the alpha plane are decided in one place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputImage {
    Png(PngImage),
    Jpeg(JpegImage),
}

impl InputImage {
    /// Chooses the codec by the file's first bytes, not by its extension.
    pub fn from_bytes(bytes: Vec<u8>) -> CoreResult<Self> {
        if bytes.starts_with(&PNG_SIGNATURE) {
            return decode_png(&bytes).map(Self::Png);
        }
        JpegImage::from_bytes(bytes).map(Self::Jpeg)
    }

    pub fn width(&self) -> u32 {
        match self {
            Self::Png(image) => image.width,
            Self::Jpeg(image) => image.width(),
        }
    }

    pub fn height(&self) -> u32 {
        match self {
            Self::Png(image) => image.height,
            Self::Jpeg(image) => image.height(),
        }
    }

    pub fn format(&self) -> &'static str {
        match self {
            Self::Png(_) => "png",
            Self::Jpeg(_) => "jpeg",
        }
    }

    /// The RGBA8 pixels `images_to_pdf` takes, for a file import.
    ///
    /// A PNG is decoded already, so it converts directly. A JPEG is stored
    /// passthrough and never decoded — this crate carries no JPEG decoder — so
    /// it is refused here rather than silently producing a page with no pixels.
    pub fn to_raster(&self) -> CoreResult<RasterImage> {
        match self {
            Self::Png(image) => image.to_raster(),
            Self::Jpeg(_) => Err(CoreError::new(ErrorCode::Unsupported).with_message(
                "A JPEG image cannot become a page through the pixel import path: this build carries no JPEG decoder. Save the image as PNG and import that.",
            )),
        }
    }
}

// [VERIFY] The `png` 0.17 names `Decoder::set_transformations`,
// `Transformations::EXPAND`, `Reader::output_buffer_size`, `Reader::next_frame`
// and `BitDepth::Eight` are the API this file was written against. Nothing here
// has been compiled; if the published crate differs, the correction stays inside
// `decode_png`.
/// Decodes an 8-bit PNG into colour and alpha planes.
///
/// `EXPAND` turns palettes and sub-byte greyscale into 8-bit colour, and tRNS
/// into alpha, before the frame is read. 16-bit samples are refused rather than
/// truncated: halving a sample is a pixel change the caller did not ask for.
pub fn decode_png(bytes: &[u8]) -> CoreResult<PngImage> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder
        .read_info()
        .map_err(|error| png_failure("The PNG could not be read.", error))?;
    let mut buffer = vec![0u8; reader.output_buffer_size()];
    let info = reader
        .next_frame(&mut buffer)
        .map_err(|error| png_failure("The PNG could not be decoded.", error))?;
    buffer.truncate(info.buffer_size());

    if info.bit_depth != png::BitDepth::Eight {
        return Err(CoreError::new(ErrorCode::Unsupported)
            .with_message("Only 8-bit PNG images are embedded.")
            .with_detail(format!("depth={:?}", info.bit_depth)));
    }
    let channels = match info.color_type {
        png::ColorType::Grayscale => 1usize,
        png::ColorType::GrayscaleAlpha => 2usize,
        png::ColorType::Rgb => 3usize,
        png::ColorType::Rgba => 4usize,
        png::ColorType::Indexed => {
            return Err(CoreError::new(ErrorCode::Unsupported)
                .with_message("A paletted PNG could not be expanded, so it was not embedded."))
        }
    };

    let width = info.width;
    let height = info.height;
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|area| area.checked_mul(channels))
        .ok_or_else(|| {
            CoreError::new(ErrorCode::TooLarge).with_message("The PNG is too large to embed.")
        })?;
    if buffer.len() != expected {
        return Err(CoreError::new(ErrorCode::Damaged)
            .with_message("The PNG has fewer pixels than its own dimensions declare.")
            .with_detail(format!(
                "width={width} height={height} bytes={}",
                buffer.len()
            )));
    }

    let pixels = width as usize * height as usize;
    let mut rgb = Vec::with_capacity(pixels * 3);
    let mut alpha = Vec::with_capacity(pixels);
    for chunk in buffer.chunks_exact(channels) {
        match channels {
            1 => {
                let grey = chunk[0];
                rgb.extend_from_slice(&[grey, grey, grey]);
                alpha.push(255);
            }
            2 => {
                let grey = chunk[0];
                rgb.extend_from_slice(&[grey, grey, grey]);
                alpha.push(chunk[1]);
            }
            3 => {
                rgb.extend_from_slice(&chunk[..3]);
                alpha.push(255);
            }
            _ => {
                rgb.extend_from_slice(&chunk[..3]);
                alpha.push(chunk[3]);
            }
        }
    }
    Ok(PngImage {
        width,
        height,
        rgb,
        alpha,
    })
}

fn png_failure(message: &'static str, error: png::DecodingError) -> CoreError {
    CoreError::new(ErrorCode::Damaged)
        .with_message(message)
        .with_detail(error.to_string())
}

// [VERIFY] `png::Encoder::new`, `set_color(Rgba)`, `set_depth(Eight)`,
// `write_header` and `write_image_data` are the encoding API this function was
// written against; nothing here has been compiled.
/// Encodes RGBA8 pixels as a PNG file.
///
/// The one PNG encoder for bytes that leave the product as a file: PPTX slide
/// images and FR-98's handoff region both come from a `RasterImage`.
pub fn encode_png(image: &RasterImage) -> CoreResult<Vec<u8>> {
    if !image.is_consistent() {
        return Err(CoreError::new(ErrorCode::Internal)
            .with_message("A raster could not be encoded as PNG because its pixel buffer does not match its dimensions."));
    }
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, image.width, image.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(png_encode_failure)?;
    writer.write_image_data(&image.pixels).map_err(png_encode_failure)?;
    drop(writer);
    Ok(bytes)
}

fn png_encode_failure(error: png::EncodingError) -> CoreError {
    CoreError::new(ErrorCode::Internal)
        .with_message("A raster could not be encoded as PNG.")
        .with_detail(error.to_string())
}

/// The stream dictionary and RGB samples for a PNG image, with its alpha as a
/// new `/SMask` object.
///
/// This is the one PNG-to-image-XObject encoder. Quick sign adds the result as a
/// new object; FR-97 replacement writes it under an existing image's id.
pub fn png_stream(doc: &mut Document, image: &PngImage) -> CoreResult<(Dictionary, Vec<u8>)> {
    let mut mask_dict = Dictionary::new();
    mask_dict.set(b"Type".as_slice(), name_object("XObject"));
    mask_dict.set(b"Subtype".as_slice(), name_object("Image"));
    mask_dict.set(b"Width".as_slice(), integer_object(i64::from(image.width)));
    mask_dict.set(b"Height".as_slice(), integer_object(i64::from(image.height)));
    mask_dict.set(b"BitsPerComponent".as_slice(), integer_object(8));
    mask_dict.set(b"ColorSpace".as_slice(), name_object("DeviceGray"));
    mask_dict.set(b"Filter".as_slice(), name_object("FlateDecode"));
    let mask = add_object(
        doc,
        Object::Stream(make_stream(mask_dict, zlib::stored(&image.alpha))),
    );

    let mut dict = Dictionary::new();
    dict.set(b"Type".as_slice(), name_object("XObject"));
    dict.set(b"Subtype".as_slice(), name_object("Image"));
    dict.set(b"Width".as_slice(), integer_object(i64::from(image.width)));
    dict.set(b"Height".as_slice(), integer_object(i64::from(image.height)));
    dict.set(b"BitsPerComponent".as_slice(), integer_object(8));
    dict.set(b"ColorSpace".as_slice(), name_object("DeviceRGB"));
    dict.set(b"Filter".as_slice(), name_object("FlateDecode"));
    dict.set(b"SMask".as_slice(), ref_of(mask));
    Ok((dict, zlib::stored(&image.rgb)))
}

/// Adds one PNG image and its alpha soft mask as new objects.
pub fn png_object(doc: &mut Document, image: &PngImage) -> CoreResult<ObjectId> {
    let (dict, bytes) = png_stream(doc, image)?;
    Ok(add_object(doc, Object::Stream(make_stream(dict, bytes))))
}

/// The stream dictionary and bytes for a JPEG passed through unchanged.
pub fn jpeg_stream(image: &JpegImage) -> (Dictionary, Vec<u8>) {
    let mut dict = Dictionary::new();
    dict.set(b"Type".as_slice(), name_object("XObject"));
    dict.set(b"Subtype".as_slice(), name_object("Image"));
    dict.set(b"Width".as_slice(), integer_object(i64::from(image.width)));
    dict.set(b"Height".as_slice(), integer_object(i64::from(image.height)));
    dict.set(b"BitsPerComponent".as_slice(), integer_object(8));
    dict.set(
        b"ColorSpace".as_slice(),
        name_object(if image.components == 1 {
            "DeviceGray"
        } else {
            "DeviceRGB"
        }),
    );
    dict.set(b"Filter".as_slice(), name_object("DCTDecode"));
    (dict, image.bytes.clone())
}

/// Adds one `/DCTDecode` image object and returns its id.
pub fn jpeg_object(doc: &mut Document, image: &JpegImage) -> CoreResult<ObjectId> {
    let (dict, bytes) = jpeg_stream(image);
    Ok(add_object(doc, Object::Stream(make_stream(dict, bytes))))
}

/// The two image objects a decoded RGBA raster needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RasterObjects {
    pub colour: ObjectId,
    pub soft_mask: ObjectId,
}

/// Adds one RGB image and its alpha soft mask, returning both ids.
///
/// This is the only RGBA-to-PDF encoder in the workspace. Screenshot capture,
/// scanner import and any later raster source all hand their pixels to this
/// function rather than building a second image stream.
pub fn raster_objects(doc: &mut Document, image: &RasterImage) -> CoreResult<RasterObjects> {
    if image.width == 0 || image.height == 0 || !image.is_consistent() {
        return Err(CoreError::new(ErrorCode::Unsupported).with_message(
            "The captured image has no usable pixels, so it was not written to the PDF.",
        ));
    }

    let area = image.width as usize * image.height as usize;
    let mut rgb = Vec::with_capacity(area.saturating_mul(3));
    let mut alpha = Vec::with_capacity(area);
    for pixel in image.pixels.chunks_exact(4) {
        rgb.extend_from_slice(&pixel[..3]);
        alpha.push(pixel[3]);
    }

    let mut mask_dict = Dictionary::new();
    mask_dict.set(b"Type".as_slice(), name_object("XObject"));
    mask_dict.set(b"Subtype".as_slice(), name_object("Image"));
    mask_dict.set(b"Width".as_slice(), integer_object(i64::from(image.width)));
    mask_dict.set(b"Height".as_slice(), integer_object(i64::from(image.height)));
    mask_dict.set(b"BitsPerComponent".as_slice(), integer_object(8));
    mask_dict.set(b"ColorSpace".as_slice(), name_object("DeviceGray"));
    mask_dict.set(b"Filter".as_slice(), name_object("FlateDecode"));
    let soft_mask = add_object(doc, Object::Stream(make_stream(mask_dict, zlib::stored(&alpha))));

    let mut colour_dict = Dictionary::new();
    colour_dict.set(b"Type".as_slice(), name_object("XObject"));
    colour_dict.set(b"Subtype".as_slice(), name_object("Image"));
    colour_dict.set(b"Width".as_slice(), integer_object(i64::from(image.width)));
    colour_dict.set(b"Height".as_slice(), integer_object(i64::from(image.height)));
    colour_dict.set(b"BitsPerComponent".as_slice(), integer_object(8));
    colour_dict.set(b"ColorSpace".as_slice(), name_object("DeviceRGB"));
    colour_dict.set(b"Filter".as_slice(), name_object("FlateDecode"));
    colour_dict.set(b"SMask".as_slice(), ref_of(soft_mask));
    let colour = add_object(doc, Object::Stream(make_stream(colour_dict, zlib::stored(&rgb))));

    Ok(RasterObjects { colour, soft_mask })
}

fn jpeg_info(bytes: &[u8]) -> CoreResult<JpegInfo> {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return Err(unsupported("The image is not a JPEG, so it was not embedded."));
    }
    if bytes[bytes.len() - 2] != 0xFF || bytes[bytes.len() - 1] != 0xD9 {
        return Err(CoreError::new(ErrorCode::Damaged)
            .with_message("The JPEG image ends before its end marker, so it was not embedded."));
    }

    let mut at = 2usize;
    while at + 1 < bytes.len() {
        while at < bytes.len() && bytes[at] == 0xFF {
            at += 1;
        }
        if at >= bytes.len() {
            break;
        }
        let marker = bytes[at];
        at += 1;

        if marker == 0xD9 {
            break;
        }
        if marker == 0x01 || (0xD0..=0xD7).contains(&marker) || marker == 0xD8 {
            continue;
        }

        if at + 2 > bytes.len() {
            return Err(truncated());
        }
        let segment_len = u16::from_be_bytes([bytes[at], bytes[at + 1]]) as usize;
        if segment_len < 2 || at + segment_len > bytes.len() {
            return Err(truncated());
        }
        let payload = &bytes[at + 2..at + segment_len];

        if is_start_of_frame(marker) {
            if payload.len() < 6 {
                return Err(truncated());
            }
            if payload[0] != 8 {
                return Err(unsupported(
                    "The JPEG is not 8-bit, so it was not embedded as a background image.",
                ));
            }
            let height = u16::from_be_bytes([payload[1], payload[2]]) as u32;
            let width = u16::from_be_bytes([payload[3], payload[4]]) as u32;
            let components = payload[5];
            if width == 0 || height == 0 {
                return Err(truncated());
            }
            if components != 1 && components != 3 {
                return Err(unsupported(
                    "The JPEG uses a colour space this build does not embed as a page image.",
                ));
            }
            return Ok(JpegInfo {
                width,
                height,
                components,
            });
        }

        at += segment_len;
    }

    Err(unsupported(
        "The JPEG has no size marker, so it was not embedded as a background image.",
    ))
}

fn is_start_of_frame(marker: u8) -> bool {
    matches!(
        marker,
        0xC0 | 0xC1 | 0xC2 | 0xC3 | 0xC5 | 0xC6 | 0xC7 | 0xC9 | 0xCA | 0xCB | 0xCD | 0xCE | 0xCF
    )
}

fn truncated() -> CoreError {
    CoreError::new(ErrorCode::Damaged)
        .with_message("The JPEG header is incomplete, so it was not embedded.")
}

fn unsupported(message: &'static str) -> CoreError {
    CoreError::new(ErrorCode::Unsupported).with_message(message)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jpeg(width: u16, height: u16, components: u8) -> Vec<u8> {
        let payload = [
            8,
            (height >> 8) as u8,
            height as u8,
            (width >> 8) as u8,
            width as u8,
            components,
            1,
        ];
        let mut bytes = vec![0xFF, 0xD8, 0xFF, 0xC0];
        bytes.extend_from_slice(&((payload.len() + 2) as u16).to_be_bytes());
        bytes.extend_from_slice(&payload);
        bytes.extend_from_slice(&[0xFF, 0xD9]);
        bytes
    }

    #[test]
    fn a_jpeg_header_supplies_the_size_and_component_count() {
        let image = JpegImage::from_bytes(jpeg(640, 480, 3)).expect("accepted");
        assert_eq!(image.width(), 640);
        assert_eq!(image.height(), 480);
    }

    #[test]
    fn a_greyscale_jpeg_is_accepted() {
        assert!(JpegImage::from_bytes(jpeg(10, 20, 1)).is_ok());
    }

    #[test]
    fn a_four_component_jpeg_is_refused() {
        let error = JpegImage::from_bytes(jpeg(10, 20, 4)).expect_err("refused");
        assert_eq!(error.code, ErrorCode::Unsupported);
    }

    #[test]
    fn bytes_without_a_jpeg_header_are_refused() {
        let error = JpegImage::from_bytes(b"not a jpeg".to_vec()).expect_err("refused");
        assert_eq!(error.code, ErrorCode::Unsupported);
    }

    #[test]
    fn a_jpeg_object_declares_the_bytes_it_carries() {
        let mut doc = Document::new();
        let image = JpegImage::from_bytes(jpeg(12, 8, 3)).expect("accepted");
        let id = jpeg_object(&mut doc, &image).expect("added");
        let dict = dictionary_of(&doc, id).expect("image dictionary");
        assert_eq!(get_name(dict, b"Filter".as_slice()), Some("DCTDecode"));
        assert_eq!(get_name(dict, b"ColorSpace".as_slice()), Some("DeviceRGB"));
        let width = match dict_get(dict, b"Width".as_slice()) {
            Some(Object::Integer(value)) => *value,
            other => panic!("expected /Width, got {other:?}"),
        };
        assert_eq!(width, 12);
    }

    #[test]
    fn a_raster_becomes_an_rgb_image_with_an_alpha_mask() {
        let mut doc = Document::new();
        let raster = RasterImage::new(2, 1, vec![10, 20, 30, 255, 40, 50, 60, 128]);
        let objects = raster_objects(&mut doc, &raster).expect("added");
        let colour = dictionary_of(&doc, objects.colour).expect("colour image");
        let mask = dictionary_of(&doc, objects.soft_mask).expect("soft mask");
        assert_eq!(get_name(colour, b"ColorSpace".as_slice()), Some("DeviceRGB"));
        assert_eq!(get_name(mask, b"ColorSpace".as_slice()), Some("DeviceGray"));
        assert_eq!(
            crate::pdf::objects::object_id(
                dict_get(colour, b"SMask".as_slice()).expect("soft mask reference")
            ),
            Some(objects.soft_mask)
        );
    }

    #[test]
    fn an_inconsistent_raster_is_refused_before_it_becomes_a_stream() {
        let mut doc = Document::new();
        let raster = RasterImage::new(2, 2, vec![0u8; 4]);
        let error = raster_objects(&mut doc, &raster).expect_err("refused");
        assert_eq!(error.code, ErrorCode::Unsupported);
    }
}
