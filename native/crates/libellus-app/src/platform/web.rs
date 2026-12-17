//! FR-115: file access on the web target.
//!
//! A page cannot read a path and this target has no desktop dialog to call.
//! The only door is the browser's own picker: an `<input type="file">` the
//! person clicks, whose chosen `File` is read into memory here. This module
//! names no path, no dialog API and no network call; `pick_file` is the one
//! function through which a file enters the web build.
//!
//! The wasm entry point lives here too: `index.html` loads the module this
//! file is compiled into, and `start` mounts the same `LibellusApp` the
//! desktop `main` builds.

use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;
use web_sys::{File, FileReader, HtmlCanvasElement, HtmlInputElement};

/// The canvas element `index.html` provides.
pub const CANVAS_ID: &str = "libellus-canvas";

/// What the web build does and does not claim about files.
pub const PICKER_LIMITATION: &str = "The web build receives a file only from the browser's file picker, as bytes in the page; it cannot read a path, reopen a file it was not handed again, or write to the disk. A save downloads a new file through the browser.";

/// What the picker returned: the file's name and its bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickedFile {
    pub name: String,
    pub bytes: Vec<u8>,
}

/// Why a picker attempt produced nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PickRefusal {
    /// The page has no document to attach the picker to.
    NoDocument,
    /// The browser refused to create or open the input element.
    PickerUnavailable(String),
    /// The person closed the picker without choosing a file.
    Cancelled,
    /// The chosen file could not be read into memory.
    Unreadable(String),
}

impl PickRefusal {
    pub fn code(&self) -> &'static str {
        match self {
            Self::NoDocument => "picker_no_document",
            Self::PickerUnavailable(_) => "picker_unavailable",
            Self::Cancelled => "picker_cancelled",
            Self::Unreadable(_) => "picker_unreadable",
        }
    }

    pub fn message(&self) -> String {
        match self {
            Self::NoDocument => "The page has no document, so the file picker cannot open.".to_string(),
            Self::PickerUnavailable(detail) => {
                format!("The browser's file picker could not be opened: {detail}")
            }
            Self::Cancelled => "No file was chosen.".to_string(),
            Self::Unreadable(detail) => format!("The chosen file could not be read: {detail}"),
        }
    }
}

/// How this target obtains files, in one sentence for a report or a page.
pub fn file_access() -> &'static str {
    "The browser's file picker: the person chooses a file in the page's <input type=\"file\"> and its bytes are read in memory. No path is read and no desktop dialog is called."
}

/// Opens the browser's picker and resolves with the chosen file.
///
/// [VERIFY] The web-sys calls are unbuilt: nothing here has been compiled for
/// wasm32. The API shapes assumed are `Document::create_element`,
/// `HtmlInputElement::click` / `files`, `EventTarget::add_event_listener_with_callback`
/// with a `Closure::once_into_js` listener, and `FileReader::read_as_array_buffer`.
/// A mismatch is corrected in this file only.
pub async fn pick_file() -> Result<PickedFile, PickRefusal> {
    let window = web_sys::window().ok_or(PickRefusal::NoDocument)?;
    let document = window.document().ok_or(PickRefusal::NoDocument)?;
    let element = document
        .create_element("input")
        .map_err(|_| PickRefusal::PickerUnavailable("the input element could not be created".to_string()))?;
    let input: HtmlInputElement = element
        .dyn_into::<HtmlInputElement>()
        .map_err(|_| PickRefusal::PickerUnavailable("the created element was not an input".to_string()))?;
    input.set_type("file");
    input.set_accept("application/pdf,.pdf");
    input.click();

    wait_for_choice(&input).await?;
    let file = input
        .files()
        .and_then(|list| list.get(0))
        .ok_or(PickRefusal::Cancelled)?;
    let name = file.name();
    let bytes = read_file(&file).await?;
    Ok(PickedFile { name, bytes })
}

/// Waits for the picker's `change` event, which the browser fires when the
/// person chooses a file or dismisses the picker.
async fn wait_for_choice(input: &HtmlInputElement) -> Result<(), PickRefusal> {
    let promise = js_sys::Promise::new(&mut |resolve, _reject| {
        let listener = Closure::once_into_js(move || {
            let _ = resolve.call0(&JsValue::UNDEFINED);
        });
        let target: &web_sys::EventTarget = input.unchecked_ref();
        let _ = target.add_event_listener_with_callback("change", listener.unchecked_ref());
    });
    JsFuture::from(promise)
        .await
        .map(|_| ())
        .map_err(|_| PickRefusal::Cancelled)
}

/// Reads the chosen `File` into memory as bytes.
async fn read_file(file: &File) -> Result<Vec<u8>, PickRefusal> {
    let reader = FileReader::new()
        .map_err(|_| PickRefusal::Unreadable("the browser refused a FileReader".to_string()))?;
    reader
        .read_as_array_buffer(file)
        .map_err(|_| PickRefusal::Unreadable("the file could not be read".to_string()))?;

    let promise = js_sys::Promise::new(&mut |resolve, reject| {
        let loaded = reader.clone();
        let load = Closure::once_into_js(move || {
            let result = loaded.result().unwrap_or(JsValue::UNDEFINED);
            let _ = resolve.call1(&JsValue::UNDEFINED, &result);
        });
        let error = Closure::once_into_js(move || {
            let _ = reject.call1(&JsValue::UNDEFINED, &JsValue::from_str("read failed"));
        });
        let target: &web_sys::EventTarget = reader.unchecked_ref();
        let _ = target.add_event_listener_with_callback("load", load.unchecked_ref());
        let _ = target.add_event_listener_with_callback("error", error.unchecked_ref());
    });

    let result = JsFuture::from(promise)
        .await
        .map_err(|_| PickRefusal::Unreadable("the browser reported a read error".to_string()))?;
    let buffer: js_sys::ArrayBuffer = result
        .dyn_into()
        .map_err(|_| PickRefusal::Unreadable("the read result was not an ArrayBuffer".to_string()))?;
    Ok(js_sys::Uint8Array::new(&buffer).to_vec())
}

/// The web entry point. `index.html` loads the generated module, which calls
/// this on start; it mounts the same `LibellusApp` the desktop `main` builds.
///
/// [VERIFY] `eframe::WebRunner::start` takes the canvas element, the web
/// options and the app creator, and resolves to `Result<(), JsValue>` in 0.31.
/// The web build has no settings file, so `Settings::default()` is used.
#[wasm_bindgen(start)]
pub async fn start() -> Result<(), JsValue> {
    crate::install_panic_hook();

    let canvas = web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| document.get_element_by_id(CANVAS_ID))
        .ok_or_else(|| JsValue::from_str("the page has no canvas element for Libellus"))?;
    let canvas: HtmlCanvasElement = canvas
        .dyn_into()
        .map_err(|_| JsValue::from_str("the page's element is not a canvas"))?;

    let prefs = crate::state::prefs::Settings::default();
    eframe::WebRunner::new()
        .start(
            canvas,
            eframe::WebOptions::default(),
            Box::new(move |cc| Ok(Box::new(crate::app::LibellusApp::new(cc, prefs, None)))),
        )
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_refusal_has_its_own_code() {
        let codes = [
            PickRefusal::NoDocument.code(),
            PickRefusal::PickerUnavailable(String::new()).code(),
            PickRefusal::Cancelled.code(),
            PickRefusal::Unreadable(String::new()).code(),
        ];
        let mut unique = codes.to_vec();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), codes.len());
    }

    #[test]
    fn the_file_access_sentence_names_the_picker() {
        let sentence = file_access();
        assert!(sentence.contains("file picker"));
        assert!(sentence.contains("<input type=\"file\">"));
    }
}
