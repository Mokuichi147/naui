//! File / folder picking (`UIDocumentPickerViewController`).
//!
//! UIKit has no "control that picks and shows the result". A push button is placed, and
//! tapping it shows the document picker of the Files app. The list, search and access
//! permissions are all handled by the system.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use naui_core::{FileEntry, FileFilter, FilePickerMode};
use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_foundation::{NSArray, NSString, NSURL};
use objc2_ui_kit::{UIButton, UIDocumentPickerDelegate, UIDocumentPickerViewController};
use objc2_uniform_type_identifiers::{UTType, UTTypeFolder, UTTypeItem};

use crate::button::Button;
use crate::trampoline::Handler;
use crate::widgets::{impl_widget, Widget};

/// Takes the picked URLs, or `None` when the user cancelled.
type Picked = Box<dyn Fn(Option<&Urls>)>;
type Urls = NSArray<NSURL>;

define_class!(
    /// Receives what was picked. The argument is `None` when the user cancelled.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "NauiDocumentPickerDelegate"]
    #[ivars = Picked]
    pub(crate) struct PickerDelegate;

    unsafe impl NSObjectProtocol for PickerDelegate {}

    unsafe impl UIDocumentPickerDelegate for PickerDelegate {
        #[unsafe(method(documentPicker:didPickDocumentsAtURLs:))]
        fn did_pick(&self, _controller: &UIDocumentPickerViewController, urls: &NSArray<NSURL>) {
            (self.ivars())(Some(urls));
        }

        #[unsafe(method(documentPickerWasCancelled:))]
        fn was_cancelled(&self, _controller: &UIDocumentPickerViewController) {
            (self.ivars())(None);
        }
    }
);

impl PickerDelegate {
    pub(crate) fn new(
        mtm: MainThreadMarker,
        f: impl Fn(Option<&NSArray<NSURL>>) + 'static,
    ) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Box::new(f) as Picked);
        // SAFETY: NSObject の init を呼ぶだけ。
        unsafe { msg_send![super(this), init] }
    }
}

/// Opens the pickers of one button, one at a time.
#[derive(Default)]
pub(crate) struct Opener {
    /// The picker shown last.
    picker: RefCell<Option<Retained<UIDocumentPickerViewController>>>,
}

impl Opener {
    /// Whether the picker is on screen.
    pub(crate) fn is_open(&self) -> bool {
        self.picker
            .borrow()
            .as_ref()
            .is_some_and(|picker| picker.presentingViewController().is_some())
    }

    /// Shows `picker`, unless the button is gone by the time it can be shown.
    pub(crate) fn open(
        &self,
        picker: Retained<UIDocumentPickerViewController>,
        wanted: impl Fn() -> bool + 'static,
    ) {
        *self.picker.borrow_mut() = Some(picker.clone());
        let mtm = MainThreadMarker::from(&*picker);
        crate::window::present(mtm, Retained::into_super(picker), wanted);
    }
}

/// The type of the function that receives the pick.
type SelectionFn = dyn FnMut(&[FileEntry]);

struct FilePickerInner {
    native: Retained<UIButton>,
    button: Button,
    delegate: Retained<PickerDelegate>,
    opener: Opener,
    mode: Cell<FilePickerMode>,
    filters: RefCell<Vec<FileFilter>>,
    selection: RefCell<Vec<FileEntry>>,
    on_select: Handler<SelectionFn>,
}

/// A button for picking files or folders (`UIButton` +
/// `UIDocumentPickerViewController`).
///
/// **What is picked is a copy** for files: an app can read files outside its own
/// container only for as long as the system lets it, so UIKit copies them into the
/// app's temporary directory first, and the paths point there. Writing to them does not
/// change the originals. A folder is not copied; the app may read and write inside it
/// until it ends.
#[derive(Clone)]
pub struct FilePicker(Rc<FilePickerInner>);
impl_widget!(FilePicker);

impl FilePicker {
    pub(crate) fn new(mtm: MainThreadMarker, text: &str) -> Self {
        let button = Button::new(mtm, text);
        let this = Self(Rc::new_cyclic(|weak: &std::rc::Weak<FilePickerInner>| {
            let weak = weak.clone();
            FilePickerInner {
                native: native_button(&button),
                button,
                delegate: PickerDelegate::new(mtm, move |urls| {
                    if let (Some(inner), Some(urls)) = (weak.upgrade(), urls) {
                        FilePicker(inner).picked(urls);
                    }
                }),
                opener: Opener::default(),
                mode: Cell::new(FilePickerMode::default()),
                filters: RefCell::new(Vec::new()),
                selection: RefCell::new(Vec::new()),
                on_select: Handler::default(),
            }
        }));
        let weak = Rc::downgrade(&this.0);
        this.0.button.on_click(move || {
            if let Some(inner) = weak.upgrade() {
                FilePicker(inner).open();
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

    /// Decides what to let the user pick (one file by default).
    pub fn set_mode(&self, mode: FilePickerMode) {
        self.0.mode.set(mode);
    }

    pub fn mode(&self) -> FilePickerMode {
        self.0.mode.get()
    }

    /// Filters by extension. Ignored for [`FilePickerMode::Folder`].
    pub fn set_filters(&self, filters: &[FileFilter]) {
        *self.0.filters.borrow_mut() = filters.to_vec();
    }

    /// What was picked last. Empty if nothing has been picked yet.
    pub fn selection(&self) -> Vec<FileEntry> {
        self.0.selection.borrow().clone()
    }

    /// Called when something is picked. Not called when the user cancels. Setting it
    /// again removes the previous one.
    pub fn on_select(&self, f: impl FnMut(&[FileEntry]) + 'static) {
        self.0.on_select.put(Box::new(f));
    }

    /// Shows the picker. Tapping the button calls the same thing.
    ///
    /// Returns at once; the pick arrives through [`on_select`](Self::on_select). Does
    /// nothing while the picker is already shown.
    pub fn open(&self) {
        if !self.0.opener.is_open() {
            let weak = Rc::downgrade(&self.0);
            self.0
                .opener
                .open(self.native_picker(), move || weak.strong_count() > 0);
        }
    }

    /// Picks `files` as if they had been chosen in the picker, without showing it:
    /// they become the selection and `on_select` is called. Nothing happens if
    /// `files` is empty (a cancelled picker) or the button is disabled. For tests and
    /// automation.
    pub fn choose(&self, files: &[FileEntry]) {
        if !files.is_empty() && self.0.native.isEnabled() {
            self.deliver(files);
        }
    }

    /// What follows a pick in the picker: the selection, then `on_select`.
    fn deliver(&self, entries: &[FileEntry]) {
        *self.0.selection.borrow_mut() = entries.to_vec();
        self.0.on_select.with(|f| f(entries));
    }

    fn picked(&self, urls: &NSArray<NSURL>) {
        let entries: Vec<FileEntry> = urls.iter().filter_map(|url| entry_of(&url)).collect();
        // 何も取れなかったときは、取り消しと同じ扱いにする (他のバックエンドと同じ)。
        if !entries.is_empty() {
            self.deliver(&entries);
        }
    }

    /// Builds and returns a document picker reflecting the current settings. **It is
    /// not shown yet.**
    ///
    /// A backend-specific escape hatch. UIKit-specific uses, such as setting the
    /// starting directory, start from here. Its delegate is naui's.
    pub fn native_picker(&self) -> Retained<UIDocumentPickerViewController> {
        let mtm = MainThreadMarker::from(&*self.0.native);
        let mode = self.0.mode.get();
        // SAFETY: どちらもフレームワークが持つ定数。
        let (folder, item) = unsafe { (UTTypeFolder, UTTypeItem) };
        let mut types: Vec<Retained<UTType>> = if mode.is_folder() {
            vec![objc2::Message::retain(folder)]
        } else {
            extensions(&self.0.filters.borrow())
                .iter()
                .filter_map(|extension| {
                    UTType::typeWithFilenameExtension(&NSString::from_str(extension))
                })
                .collect()
        };
        if types.is_empty() {
            types.push(objc2::Message::retain(item));
        }
        let types = NSArray::from_retained_slice(&types);
        let picker = UIDocumentPickerViewController::alloc(mtm);
        // objc2-ui-kit の型付きの版は、有効にしていない feature の向こうにある。
        // SAFETY: 型は宣言のとおり (NSArray<UTType *> *, BOOL) で、nil は返らない。
        let picker: Retained<UIDocumentPickerViewController> = unsafe {
            msg_send![
                picker,
                initForOpeningContentTypes: &*types,
                asCopy: !mode.is_folder(),
            ]
        };
        picker.setAllowsMultipleSelection(mode.allows_multiple());
        picker.setShouldShowFileExtensions(true);
        picker.setDelegate(Some(ProtocolObject::from_ref(&*self.0.delegate)));
        picker
    }
}

/// The `UIButton` of a [`Button`].
pub(crate) fn native_button(button: &Button) -> Retained<UIButton> {
    button
        .native_view()
        .downcast::<UIButton>()
        .unwrap_or_else(|_| unreachable!("Button is a UIButton"))
}

/// The path of a picked URL. The app keeps its right to use it until it ends.
pub(crate) fn entry_of(url: &NSURL) -> Option<FileEntry> {
    // コピーでないもの (フォルダーや保存先) は、使うと告げるまで読み書きできない。
    // いつまで使うかは分からないので、終わりは告げない。
    // SAFETY: 生きている URL。対になる呼び出しは省ける (権利がプロセスの終わりまで残る)。
    unsafe { url.startAccessingSecurityScopedResource() };
    url.path()
        .map(|path| FileEntry::from_path(path.to_string()))
}

/// The extensions of every filter, in order.
fn extensions(filters: &[FileFilter]) -> Vec<String> {
    filters
        .iter()
        .flat_map(|filter| filter.extensions().iter().cloned())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extensions_flatten_and_normalize_filters() {
        let filters = [
            FileFilter::new("画像", ["*.PNG", "jpg"]),
            FileFilter::new("文書", ["txt"]),
        ];
        assert_eq!(extensions(&filters), ["png", "jpg", "txt"]);
    }
}
