//! Reading and writing text and images on the clipboard.
//!
//! Reading is asynchronous on some platforms (GTK4, WinRT, browsers), and writing
//! is asynchronous in browsers too, so on every platform the result of reading
//! and writing is returned through a callback. The callback is called on the UI
//! thread after `read_text` / `set_text` has returned (it is not called on the spot
//! even on platforms where it could be synchronous).

use naui_core::{Bitmap, BitmapData, Error, Result, Tasks};
use objc2::rc::Retained;
use objc2_foundation::{ns_string, NSData, NSString};
use objc2_ui_kit::{UIImage, UIPasteboard};

/// The clipboard (the general `UIPasteboard`). Get it with
/// [`Ui::clipboard`](crate::Ui::clipboard).
///
/// **Reading what another app copied makes iOS ask the user** whether to allow pasting,
/// and waits for the answer. Refusing is the same as an empty clipboard.
#[derive(Clone)]
pub struct Clipboard {
    tasks: Tasks,
}

impl Clipboard {
    pub(crate) fn new(tasks: Tasks) -> Self {
        Self { tasks }
    }

    /// Writes text, replacing the previous contents, and then calls `f`.
    ///
    /// `UIPasteboard` does not tell whether it took the text, so `f` always gets `Ok`.
    pub fn set_text(&self, text: &str, f: impl FnOnce(Result<()>) + 'static) {
        // SAFETY: 渡すのは生きている文字列で、ペーストボードが写して持つ。
        unsafe { UIPasteboard::generalPasteboard().setString(Some(&NSString::from_str(text))) };
        self.tasks.spawn(async move { f(Ok(())) });
    }

    /// Reads text. Passes `None` if the clipboard holds no text.
    pub fn read_text(&self, f: impl FnOnce(Option<String>) + 'static) {
        let pasteboard = UIPasteboard::generalPasteboard();
        // 中身の種類を見るだけなら確認は出ない。文字が無いのに尋ねさせない。
        // SAFETY: 読み取るだけ。
        let text = unsafe { pasteboard.hasStrings().then(|| pasteboard.string()) }
            .flatten()
            .map(|text| text.to_string());
        self.tasks.spawn(async move { f(text) });
    }

    /// Writes an image as PNG, replacing the previous contents. `f` gets `Err` if the
    /// image cannot be read.
    pub fn set_image(&self, image: &Bitmap, f: impl FnOnce(Result<()>) + 'static) {
        let result = png_of(image).map(|png| {
            UIPasteboard::generalPasteboard()
                .setData_forPasteboardType(&png, ns_string!("public.png"));
        });
        self.tasks.spawn(async move { f(result) });
    }

    /// Reads an image. Passes `None` if the clipboard holds no image.
    ///
    /// PNG is read as it is; any other image UIKit reads from the pasteboard is turned
    /// into PNG first.
    pub fn read_image(&self, f: impl FnOnce(Option<Bitmap>) + 'static) {
        let image = read_image();
        self.tasks.spawn(async move { f(image) });
    }
}

/// The image as PNG. Pixels are wrapped uncompressed by naui, so UIKit compresses them
/// again; other formats are converted.
fn png_of(image: &Bitmap) -> Result<Retained<NSData>> {
    let data = match image.data() {
        BitmapData::Encoded(bytes) => {
            let data = NSData::with_bytes(bytes);
            if image.mime() == Some("image/png") {
                return Ok(data);
            }
            data
        }
        BitmapData::Pixels(rgba) => NSData::with_bytes(&naui_core::media::encode_png(
            image.width(),
            image.height(),
            rgba,
        )?),
    };
    UIImage::imageWithData(&data)
        .and_then(|image| image.png_representation())
        .ok_or_else(|| Error::new("write to the clipboard", "the image could not be read"))
}

fn read_image() -> Option<Bitmap> {
    let pasteboard = UIPasteboard::generalPasteboard();
    // SAFETY: 読み取るだけ。
    if !unsafe { pasteboard.hasImages() } {
        return None;
    }
    if let Some(png) = pasteboard.dataForPasteboardType(ns_string!("public.png")) {
        if let Ok(bitmap) = Bitmap::from_bytes(&png.to_vec()) {
            return Some(bitmap);
        }
    }
    // SAFETY: 読み取るだけ。
    let image = unsafe { pasteboard.image() }?;
    Bitmap::from_bytes(&image.png_representation()?.to_vec()).ok()
}
