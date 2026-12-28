//! Reading and writing text and images on the clipboard.
//!
//! Reading is asynchronous on some platforms (GTK4, WinRT, browsers), and writing
//! is asynchronous in browsers too, so on every platform the result of reading
//! and writing is returned through a callback. The callback is called on the UI
//! thread after `read_text` / `set_text` has returned (it is not called on the spot
//! even on platforms where it could be synchronous).

use std::cell::Cell;
use std::time::Duration;

use naui_core::{Bitmap, BitmapData, Result, Tasks};
use windows::ApplicationModel::DataTransfer::{
    Clipboard as WinClipboard, DataPackage, DataPackageView, StandardDataFormats,
};
use windows::Storage::Streams::{
    DataReader, DataWriter, IRandomAccessStream, InMemoryRandomAccessStream,
    RandomAccessStreamReference,
};
use windows::Win32::Foundation::{CLIPBRD_E_CANT_OPEN, E_OUTOFMEMORY};
use windows::Win32::Graphics::Imaging::GUID_WICPixelFormat32bppRGBA;
use windows::Win32::System::DataExchange::{IsClipboardFormatAvailable, RegisterClipboardFormatW};
use windows_core::{IInspectable, Interface, HSTRING};

use crate::to_error;

/// The clipboard (`Windows.ApplicationModel.DataTransfer.Clipboard`). Get it with
/// [`Ui::clipboard`](crate::Ui::clipboard).
///
/// Only one program at a time can have the clipboard open, and others open it
/// whenever its contents change (the clipboard history of Windows does, for example).
/// Reading and writing wait for them, for about a second at most.
#[derive(Clone)]
pub struct Clipboard {
    tasks: Tasks,
}

impl Clipboard {
    pub(crate) fn new(tasks: Tasks) -> Self {
        Self { tasks }
    }

    /// Writes text, replacing the previous contents. Whether it was written is passed
    /// to `f`.
    ///
    /// It is `Flush`ed right after writing so that it remains even after the app
    /// closes.
    pub fn set_text(&self, text: &str, f: impl FnOnce(Result<()>) + 'static) {
        let write = text_package(text).map(|package| Write::new(start_write(), package));
        // 書いてすぐ終わるアプリでも残るように、1 回目はその場で試す。
        if let Ok(write) = &write {
            let _ = write.attempt();
        }
        let tasks = self.tasks.clone();
        self.tasks.spawn(async move {
            f(match write {
                Ok(write) => write.finish(&tasks).await,
                Err(error) => Err(error),
            });
        });
    }

    /// Reads text. Passes `None` if the clipboard holds no text.
    pub fn read_text(&self, f: impl FnOnce(Option<String>) + 'static) {
        let tasks = self.tasks.clone();
        self.tasks.spawn(async move {
            f(read_when_free(&tasks, read_text).await);
        });
    }

    /// Writes an image, replacing the previous contents. Whether it was written is
    /// passed to `f`.
    ///
    /// It is written as PNG (JPEG and GIF files are turned into PNG first) in the
    /// "PNG" format, which keeps transparency, and through `DataPackage.SetBitmap`
    /// for apps that read only bitmaps. It is `Flush`ed like text so that it
    /// remains after the app closes.
    pub fn set_image(&self, image: &Bitmap, f: impl FnOnce(Result<()>) + 'static) {
        let png = png_of(image).map(|png| (start_write(), png));
        let tasks = self.tasks.clone();
        self.tasks.spawn(async move {
            f(match png {
                Ok((number, png)) => write_image(&tasks, number, &png).await,
                Err(error) => Err(error),
            });
        });
    }

    /// Reads an image. Passes `None` if the clipboard holds no image.
    ///
    /// The "PNG" format is read first, as it is. Without one, the bitmap is read: a
    /// PNG as it is, and anything else WIC can decode (the BMP of images copied by
    /// older apps, for example) as RGBA pixels.
    pub fn read_image(&self, f: impl FnOnce(Option<Bitmap>) + 'static) {
        let tasks = self.tasks.clone();
        self.tasks.spawn(async move {
            f(read_when_free(&tasks, read_image).await);
        });
    }
}

/// How long to wait before trying again when another program has the clipboard open.
const RETRY_EVERY: Duration = Duration::from_millis(10);

/// How many times to try again. Programs normally have the clipboard open for less
/// than a millisecond; this is only so that one that never closes it does not keep the
/// callback from being called.
const RETRIES: u32 = 60;

/// Whether it failed because another program has the clipboard open.
fn is_busy(error: &windows_core::Error) -> bool {
    error.code() == CLIPBRD_E_CANT_OPEN
}

/// Runs `attempt` until it does not fail because of another program having the
/// clipboard open. The UI thread keeps running in between.
async fn when_free<T>(
    tasks: &Tasks,
    mut attempt: impl AsyncFnMut() -> windows_core::Result<T>,
) -> windows_core::Result<T> {
    for _ in 0..RETRIES {
        match attempt().await {
            Err(error) if is_busy(&error) => tasks.sleep(RETRY_EVERY).await,
            result => return result,
        }
    }
    attempt().await
}

/// Reads with `read`, waiting for other programs. An error is `None` to the app, so
/// what it was is written to stderr.
async fn read_when_free<T>(
    tasks: &Tasks,
    read: impl AsyncFnMut() -> windows_core::Result<Option<T>>,
) -> Option<T> {
    when_free(tasks, read).await.unwrap_or_else(|error| {
        eprintln!("naui-windows: could not read the clipboard: {error}");
        None
    })
}

/// Whether `content` holds the format `name`, whose Win32 number is `id`.
///
/// `Clipboard::GetContent` does not fail when another program has the clipboard open:
/// it succeeds with a view that holds no formats, which looks the same as an empty
/// clipboard. Win32 can tell which formats there are without opening it, so if the two
/// disagree, this is the same error as when opening fails.
fn holds(content: &DataPackageView, name: &HSTRING, id: u32) -> windows_core::Result<bool> {
    if content.Contains(name)? {
        return Ok(true);
    }
    // SAFETY: 番号を渡して尋ねるだけで、ポインターは渡さない。
    if unsafe { IsClipboardFormatAvailable(id) }.is_ok() {
        return Err(CLIPBRD_E_CANT_OPEN.into());
    }
    Ok(false)
}

thread_local! {
    /// The number of the last write that was started. The clipboard is used only from
    /// the UI thread.
    static LAST_WRITE: Cell<u64> = const { Cell::new(0) };
}

/// Takes the number of a write that starts now.
fn start_write() -> u64 {
    LAST_WRITE.set(LAST_WRITE.get() + 1);
    LAST_WRITE.get()
}

/// How far a [`Write`] has got.
#[derive(Clone, Copy, PartialEq)]
enum Stage {
    New,
    /// It is on the clipboard, but goes away with the app.
    Set,
    Done,
}

/// One write to the clipboard.
struct Write {
    number: u64,
    package: DataPackage,
    stage: Cell<Stage>,
}

impl Write {
    fn new(number: u64, package: DataPackage) -> Self {
        Self {
            number,
            package,
            stage: Cell::new(Stage::New),
        }
    }

    /// Goes as far as it can now.
    fn attempt(&self) -> windows_core::Result<()> {
        // 待っている間に次の書き込みが始まっていたら、古い中身で上書きしない。
        if self.stage.get() == Stage::Done || self.number != LAST_WRITE.get() {
            return Ok(());
        }
        if self.stage.get() == Stage::New {
            WinClipboard::SetContent(&self.package)?;
            self.stage.set(Stage::Set);
        }
        WinClipboard::Flush()?;
        self.stage.set(Stage::Done);
        Ok(())
    }

    /// Does what is left, waiting for other programs.
    async fn finish(&self, tasks: &Tasks) -> Result<()> {
        match when_free(tasks, async || self.attempt()).await {
            // もう置いてあって貼り付けられるので、書けたことにする。
            Err(error) if self.stage.get() == Stage::Set => {
                eprintln!("naui-windows: the clipboard contents go away with the app: {error}");
                Ok(())
            }
            result => result.map_err(|e| to_error("write to the clipboard", e)),
        }
    }
}

fn text_package(text: &str) -> Result<DataPackage> {
    let package = DataPackage::new().map_err(|e| to_error("create the clipboard contents", e))?;
    package
        .SetText(&HSTRING::from(text))
        .map_err(|e| to_error("set the clipboard contents", e))?;
    Ok(package)
}

/// `CF_UNICODETEXT`. Windows offers it for `CF_TEXT` too.
const UNICODE_TEXT: u32 = 13;

/// `CF_DIB`. Windows offers it for `CF_BITMAP` and `CF_DIBV5` too.
const DIB: u32 = 8;

async fn read_text() -> windows_core::Result<Option<String>> {
    let content = WinClipboard::GetContent()?;
    if !holds(&content, &StandardDataFormats::Text()?, UNICODE_TEXT)? {
        return Ok(None);
    }
    Ok(Some(content.GetTextAsync()?.await?.to_string()))
}

/// The image as the contents of a PNG file: a PNG file as it is, pixels packed by
/// `encode_png`, and other files decoded by WIC and packed the same way.
fn png_of(image: &Bitmap) -> Result<Vec<u8>> {
    match image.data() {
        BitmapData::Encoded(bytes) if image.mime() == Some("image/png") => Ok(bytes.to_vec()),
        BitmapData::Encoded(bytes) => {
            let (width, height, rgba) =
                crate::canvas::decode_file(bytes, &GUID_WICPixelFormat32bppRGBA)
                    .map_err(|e| to_error("read the image", e))?;
            naui_core::media::encode_png(width, height, &rgba)
        }
        BitmapData::Pixels(rgba) => {
            naui_core::media::encode_png(image.width(), image.height(), rgba)
        }
    }
}

/// The name of the clipboard format that holds the contents of a PNG file. It is
/// not a standard format, but browsers, Office, Paint and most image editors
/// write and read it, and it is the only one that keeps transparency.
const PNG_FORMAT: &str = "PNG";

/// A stream holding `bytes`, at its start.
async fn stream_of(bytes: &[u8]) -> windows_core::Result<InMemoryRandomAccessStream> {
    let stream = InMemoryRandomAccessStream::new()?;
    let writer = DataWriter::CreateDataWriter(&stream)?;
    writer.WriteBytes(bytes)?;
    writer.StoreAsync()?.await?;
    // 書き手を捨てるとストリームも閉じられるので、切り離してから先頭へ戻す。
    writer.DetachStream()?;
    stream.Seek(0)?;
    Ok(stream)
}

/// The PNG twice: as it is in the "PNG" format, and through `SetBitmap`,
/// which Windows turns into `CF_DIB` / `CF_DIBV5` / `CF_BITMAP` for apps that
/// read only those.
///
/// `SetBitmap` alone is not enough: the `CF_DIBV5` Windows makes from it has no
/// alpha mask (so the transparency is lost), and puts the colour masks after the
/// header as well, which Paint reads as the first three pixels.
async fn image_package(png: &[u8]) -> Result<DataPackage> {
    let failed = |e| to_error("write to the clipboard", e);
    let bitmap = stream_of(png).await.map_err(failed)?;
    let file = stream_of(png).await.map_err(failed)?;

    let package = DataPackage::new().map_err(|e| to_error("create the clipboard contents", e))?;
    let set = |e| to_error("set the clipboard contents", e);
    package
        .SetData(
            &HSTRING::from(PNG_FORMAT),
            &file.cast::<IInspectable>().map_err(set)?,
        )
        .map_err(set)?;
    package
        .SetBitmap(&RandomAccessStreamReference::CreateFromStream(&bitmap).map_err(failed)?)
        .map_err(set)?;
    Ok(package)
}

async fn write_image(tasks: &Tasks, number: u64, png: &[u8]) -> Result<()> {
    let package = image_package(png).await?;
    Write::new(number, package).finish(tasks).await
}

/// Reads the "PNG" format when there is one, and the bitmap Windows offers
/// otherwise.
async fn read_image() -> windows_core::Result<Option<Bitmap>> {
    let content = WinClipboard::GetContent()?;
    match read_png(&content).await {
        Ok(None) => {}
        Err(error) if !is_busy(&error) => {
            eprintln!("naui-windows: could not read the PNG on the clipboard: {error}")
        }
        // 使用中のときも Bitmap では済ませない (透明度が落ちる)。初めからやり直す。
        result => return result,
    }
    if !holds(&content, &StandardDataFormats::Bitmap()?, DIB)? {
        return Ok(None);
    }
    let reference = content.GetBitmapAsync()?.await?;
    let stream = reference.OpenReadAsync()?.await?;
    Ok(image_of(&bytes_of(&stream.cast()?).await?))
}

async fn read_png(content: &DataPackageView) -> windows_core::Result<Option<Bitmap>> {
    let format = HSTRING::from(PNG_FORMAT);
    // SAFETY: HSTRING は終端つきで、呼び出しのあいだ生きている。
    let id = unsafe { RegisterClipboardFormatW(&format) };
    if !holds(content, &format, id)? {
        return Ok(None);
    }
    let data = content.GetDataAsync(&format)?.await?;
    let image = image_of(&bytes_of(&data.cast()?).await?);
    if image.is_none() {
        eprintln!("naui-windows: the PNG on the clipboard could not be read; reading the bitmap");
    }
    Ok(image)
}

async fn bytes_of(stream: &IRandomAccessStream) -> windows_core::Result<Vec<u8>> {
    let size = u32::try_from(stream.Size()?).map_err(|_| E_OUTOFMEMORY)?;
    let reader = DataReader::CreateDataReader(stream)?;
    let loaded = reader.LoadAsync(size)?.await?;
    let mut bytes = vec![0; loaded as usize];
    reader.ReadBytes(&mut bytes)?;
    Ok(bytes)
}

/// The image in the bytes the clipboard gave. PNG is kept as a file; the rest is
/// decoded by WIC.
fn image_of(bytes: &[u8]) -> Option<Bitmap> {
    if naui_core::media::raster_info(bytes).is_some_and(|info| info.mime == "image/png") {
        if let Ok(image) = Bitmap::from_bytes(bytes) {
            return Some(image);
        }
    }
    let (width, height, mut rgba) =
        crate::canvas::decode_file(bytes, &GUID_WICPixelFormat32bppRGBA)
            .map_err(|error| eprintln!("naui-windows: could not read the clipboard image: {error}"))
            .ok()?;
    opaque_if_all_transparent(&mut rgba);
    Bitmap::from_pixels(width, height, &rgba).ok()
}

/// Makes every pixel opaque when none has any alpha. 32-bit bitmaps written by
/// older apps often leave the fourth byte at 0 without meaning transparency, and
/// a picture that is entirely transparent is not worth pasting either.
fn opaque_if_all_transparent(rgba: &mut [u8]) {
    if rgba.as_chunks::<4>().0.iter().all(|pixel| pixel[3] == 0) {
        for pixel in rgba.as_chunks_mut::<4>().0 {
            pixel[3] = 255;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_transparent_pixels_become_opaque() {
        let mut rgba = [1, 2, 3, 0, 4, 5, 6, 0];
        opaque_if_all_transparent(&mut rgba);
        assert_eq!(rgba, [1, 2, 3, 255, 4, 5, 6, 255]);

        let mut rgba = [1, 2, 3, 0, 4, 5, 6, 10];
        opaque_if_all_transparent(&mut rgba);
        assert_eq!(
            rgba,
            [1, 2, 3, 0, 4, 5, 6, 10],
            "一部でも透けていれば触らない"
        );
    }

    #[test]
    fn png_files_are_kept_as_they_are() {
        let png = naui_core::media::encode_png(2, 1, &[0; 8]).unwrap();
        let image = image_of(&png).expect("PNG");
        assert!(matches!(image.data(), BitmapData::Encoded(bytes) if bytes == png));
        let bitmap = Bitmap::from_pixels(1, 1, &[9, 8, 7, 6]).unwrap();
        let written = png_of(&bitmap).unwrap();
        assert_eq!(
            naui_core::media::raster_info(&written).map(|info| info.mime),
            Some("image/png")
        );
    }
}
