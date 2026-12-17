//! Saving files (`UIDocumentPickerViewController` for exporting).
//!
//! As with [`crate::FilePicker`], UIKit has no "control for saving". A push button is
//! placed, and tapping it shows the document picker, where the user chooses a folder and
//! can change the name.
//!
//! The picker exports a file that already exists, so the bytes passed with
//! [`FileSaver::set_contents`] are first written to the app's temporary directory, and
//! the system copies that file to the chosen location.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};

use naui_core::{with_default_extension, Error, FileEntry, FileFilter, Result};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_foundation::{NSArray, NSString, NSURL};
use objc2_ui_kit::{UIButton, UIDocumentPickerViewController};

use crate::button::Button;
use crate::file_picker::{entry_of, native_button, Opener, PickerDelegate};
use crate::trampoline::Handler;
use crate::widgets::impl_widget;

/// The name of the exported file when the app gives none.
const DEFAULT_NAME: &str = "untitled";

struct FileSaverInner {
    native: Retained<UIButton>,
    button: Button,
    delegate: Retained<PickerDelegate>,
    opener: Opener,
    file_name: RefCell<String>,
    filters: RefCell<Vec<FileFilter>>,
    contents: RefCell<Vec<u8>>,
    destination: RefCell<Option<FileEntry>>,
    /// The folder holding the file being exported. Removed when the picker closes.
    staged: RefCell<Option<PathBuf>>,
    on_save: Handler<dyn FnMut(&FileEntry)>,
    on_error: Handler<dyn FnMut(&Error)>,
}

impl FileSaverInner {
    fn remove_staged(&self) {
        if let Some(folder) = self.staged.borrow_mut().take() {
            // 一時フォルダーなので、消せなくてもシステムが片付ける。
            let _ = std::fs::remove_dir_all(folder);
        }
    }
}

impl Drop for FileSaverInner {
    fn drop(&mut self) {
        self.remove_staged();
    }
}

/// A button that lets the user write contents to a file (`UIButton` +
/// `UIDocumentPickerViewController`).
#[derive(Clone)]
pub struct FileSaver(Rc<FileSaverInner>);
impl_widget!(FileSaver);

impl FileSaver {
    pub(crate) fn new(mtm: MainThreadMarker, text: &str) -> Self {
        let button = Button::new(mtm, text);
        let this = Self(Rc::new_cyclic(|weak: &Weak<FileSaverInner>| {
            let weak = weak.clone();
            FileSaverInner {
                native: native_button(&button),
                button,
                delegate: PickerDelegate::new(mtm, move |urls| {
                    if let Some(inner) = weak.upgrade() {
                        FileSaver(inner).finished(urls);
                    }
                }),
                opener: Opener::default(),
                file_name: RefCell::new(String::new()),
                filters: RefCell::new(Vec::new()),
                contents: RefCell::new(Vec::new()),
                destination: RefCell::new(None),
                staged: RefCell::new(None),
                on_save: Handler::default(),
                on_error: Handler::default(),
            }
        }));
        let weak = Rc::downgrade(&this.0);
        this.0.button.on_click(move || {
            if let Some(inner) = weak.upgrade() {
                FileSaver(inner).open();
            }
        });
        this
    }

    pub fn set_text(&self, text: &str) {
        self.0.button.set_text(text);
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.0.button.set_enabled(enabled);
    }

    /// The name prefilled in the picker. If empty, `untitled`.
    pub fn set_file_name(&self, name: &str) {
        *self.0.file_name.borrow_mut() = name.to_string();
    }

    pub fn file_name(&self) -> String {
        self.0.file_name.borrow().clone()
    }

    /// The file types. The first extension becomes the default extension. The document
    /// picker has no choice of type when saving, so the others have no effect.
    pub fn set_filters(&self, filters: &[FileFilter]) {
        *self.0.filters.borrow_mut() = filters.to_vec();
    }

    /// The contents to write. Every save writes exactly these bytes.
    pub fn set_contents(&self, contents: &[u8]) {
        *self.0.contents.borrow_mut() = contents.to_vec();
    }

    /// The size of the contents to write (in bytes).
    pub fn contents_len(&self) -> usize {
        self.0.contents.borrow().len()
    }

    /// Where the contents were last written. `None` if nothing has been saved yet.
    pub fn destination(&self) -> Option<FileEntry> {
        self.0.destination.borrow().clone()
    }

    /// Called when writing succeeds. Not called when the user cancels. Setting it again
    /// removes the previous one.
    pub fn on_save(&self, f: impl FnMut(&FileEntry) + 'static) {
        self.0.on_save.put(Box::new(f));
    }

    /// Called when writing fails. A failure to copy to the chosen location is shown to
    /// the user by the document picker itself and does not arrive here.
    pub fn on_error(&self, f: impl FnMut(&Error) + 'static) {
        self.0.on_error.put(Box::new(f));
    }

    /// Shows the picker. Tapping the button calls the same thing.
    ///
    /// The contents are those set at this moment. Returns at once; the result arrives
    /// through [`on_save`](Self::on_save). Does nothing while the picker is already
    /// shown.
    pub fn open(&self) {
        if self.0.opener.is_open() {
            return;
        }
        match self.native_picker() {
            Ok(picker) => {
                let weak = Rc::downgrade(&self.0);
                self.0.opener.open(picker, move || weak.strong_count() > 0);
            }
            Err(error) => self.fail(&error),
        }
    }

    /// Saves as if `destination` had been chosen in the picker, without showing it:
    /// the contents are written to its path, and `on_save` (or `on_error`) is called.
    /// An entry without a path is reported through `on_error`. Nothing happens while
    /// the button is disabled. For tests and automation.
    pub fn choose(&self, destination: &FileEntry) {
        if !self.0.native.isEnabled() {
            return;
        }
        let result = match destination.path() {
            Some(path) => write_contents(path, &self.0.contents.borrow()),
            None => Err(Error::new(
                "get the save location",
                "the destination has no path",
            )),
        };
        match result {
            Ok(entry) => self.saved(entry),
            Err(error) => self.fail(&error),
        }
    }

    /// Writes the contents to a temporary file and returns a document picker that
    /// exports it. **It is not shown yet.** Fails if the file cannot be written.
    ///
    /// A backend-specific escape hatch. Its delegate is naui's.
    pub fn native_picker(&self) -> Result<Retained<UIDocumentPickerViewController>> {
        let mtm = MainThreadMarker::from(&*self.0.native);
        self.0.remove_staged();
        let folder = staging_folder();
        std::fs::create_dir_all(&folder)
            .map_err(|e| Error::new("write the file", e.to_string()))?;
        *self.0.staged.borrow_mut() = Some(folder.clone());
        let name = export_name(&self.0.file_name.borrow(), &self.0.filters.borrow());
        let path = folder.join(name);
        write_contents(&path, &self.0.contents.borrow())?;
        let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
        let picker = UIDocumentPickerViewController::initForExportingURLs_asCopy(
            UIDocumentPickerViewController::alloc(mtm),
            &NSArray::from_retained_slice(&[url]),
            true,
        );
        picker.setShouldShowFileExtensions(true);
        picker.setDelegate(Some(ProtocolObject::from_ref(&*self.0.delegate)));
        Ok(picker)
    }

    /// The picker closed. `None` if cancelled.
    fn finished(&self, urls: Option<&NSArray<NSURL>>) {
        self.0.remove_staged();
        let Some(urls) = urls else {
            return; // 取り消された。
        };
        match urls.iter().find_map(|url| entry_of(&url)) {
            Some(entry) => self.saved(entry),
            None => self.fail(&Error::new(
                "get the save location",
                "could not get the path",
            )),
        }
    }

    fn saved(&self, entry: FileEntry) {
        *self.0.destination.borrow_mut() = Some(entry.clone());
        self.0.on_save.with(|f| f(&entry));
    }

    fn fail(&self, error: &Error) {
        self.0.on_error.with(|f| f(error));
    }
}

/// A folder of its own for each export, so that the file can have exactly the wanted
/// name.
fn staging_folder() -> PathBuf {
    thread_local! {
        static COUNT: Cell<u64> = const { Cell::new(0) };
    }
    let count = COUNT.with(|count| count.replace(count.get() + 1));
    std::env::temp_dir().join(format!("naui-export-{}-{count}", std::process::id()))
}

/// The name of the exported file: never empty, and never a path.
fn export_name(name: &str, filters: &[FileFilter]) -> String {
    let name = name.trim().replace('/', "-");
    let name = match name.as_str() {
        "" | "." | ".." => DEFAULT_NAME,
        name => name,
    };
    with_default_extension(name, filters)
}

/// Writes to the chosen location and returns a [`FileEntry`] pointing at it.
fn write_contents(path: &Path, contents: &[u8]) -> Result<FileEntry> {
    std::fs::write(path, contents).map_err(|e| Error::new("write the file", e.to_string()))?;
    Ok(FileEntry::from_path(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contents_are_written_to_the_chosen_path() {
        let path = std::env::temp_dir().join("naui-file-saver-テスト.txt");
        let _ = std::fs::remove_file(&path);

        let entry = write_contents(&path, "こんにちは".as_bytes()).expect("書き出せること");
        assert_eq!(entry.path(), Some(path.as_path()));
        assert_eq!(entry.name(), "naui-file-saver-テスト.txt");
        assert_eq!(std::fs::read(&path).unwrap(), "こんにちは".as_bytes());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_failed_write_is_reported_as_an_error() {
        // 存在しないフォルダーの下へは書けない。
        let path = std::env::temp_dir()
            .join("naui-無いフォルダー")
            .join("a.txt");
        let error = write_contents(&path, b"x").expect_err("失敗すること");
        assert_eq!(error.context(), "write the file");
        assert!(!error.detail().is_empty());
    }

    #[test]
    fn the_exported_name_is_never_empty_or_a_path() {
        let filters = [FileFilter::new("文書", ["txt"])];
        assert_eq!(export_name("", &filters), "untitled.txt");
        assert_eq!(export_name("a/b.txt", &filters), "a-b.txt");
        assert_eq!(export_name("..", &[]), "untitled");
    }
}
