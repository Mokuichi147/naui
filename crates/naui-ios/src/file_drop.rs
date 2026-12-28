//! Receiving files dropped from other apps (Files, on iPad).
//!
//! One `UIDropInteraction` is attached to the view a naui window puts its content in.
//! It asks this module which widget is under the finger: the nearest one that has a
//! closure, or else the window's own closure.
//!
//! A drop hands over item providers rather than files. Each is loaded as a file, which
//! exists only during the callback, so it is moved to the app's temporary directory
//! and the closure is called once all of them have arrived.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use block2::RcBlock;
use dispatch2::MainThreadBound;
use naui_core::FileEntry;
use objc2::rc::Retained;
use objc2::runtime::{NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_foundation::{NSArray, NSError, NSItemProvider, NSObject, NSString, NSURL};
use objc2_ui_kit::{
    UIDragDropSession as _, UIDropInteraction, UIDropInteractionDelegate, UIDropOperation,
    UIDropProposal, UIDropSession, UIView,
};

use crate::layout::RetainView;
use crate::trampoline::Handler;
use crate::view_data;

/// The closure notified with dropped files.
pub(crate) type FileDropHandler = Handler<dyn FnMut(&[FileEntry])>;

/// The type of anything that has contents.
const ANY_DATA: &str = "public.data";
const FOLDER: &str = "public.folder";

/// Lets the widget whose view is `view` take file drops. Setting it again replaces
/// the previous closure.
pub(crate) fn set_handler(view: &UIView, f: impl FnMut(&[FileEntry]) + 'static) {
    let handler = Rc::new(FileDropHandler::default());
    handler.put(Box::new(f));
    *view_data::of(view).file_drop.borrow_mut() = Some(handler);
}

fn emit(handler: &FileDropHandler, files: &[FileEntry]) {
    handler.with(|f| f(files));
}

/// Who takes a drop onto `view`: the nearest widget from `view` outward that has a
/// closure, or the window's own closure.
fn target_from(
    view: Option<Retained<UIView>>,
    window: Option<Rc<FileDropHandler>>,
) -> Option<Rc<FileDropHandler>> {
    let mut view = view;
    while let Some(current) = view {
        if let Some(handler) =
            view_data::existing(&current).and_then(|data| data.file_drop.borrow().clone())
        {
            return Some(handler);
        }
        view = current.superview();
    }
    window.filter(|handler| handler.is_set())
}

/// Drops `files` onto the widget whose view is `view`, handing them to whoever a
/// real drop there would reach. For `drop_files`.
pub(crate) fn drop_onto_view(view: &UIView, files: &[FileEntry]) {
    if files.is_empty() {
        return;
    }
    let window = crate::window::file_drop_handler_of(view);
    if let Some(handler) = target_from(Some(view.retain_view()), window) {
        emit(&handler, files);
    }
}

/// Drops `files` onto the window where no widget takes them. For `drop_files`.
pub(crate) fn drop_onto_window(window: &FileDropHandler, files: &[FileEntry]) {
    if !files.is_empty() {
        emit(window, files);
    }
}

pub(crate) struct DropState {
    view: objc2::rc::Weak<UIView>,
    window: Rc<FileDropHandler>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "NauiDropDelegate"]
    #[ivars = DropState]
    pub(crate) struct DropDelegate;

    unsafe impl NSObjectProtocol for DropDelegate {}

    unsafe impl UIDropInteractionDelegate for DropDelegate {
        #[unsafe(method(dropInteraction:canHandleSession:))]
        fn can_handle(
            &self,
            _interaction: &UIDropInteraction,
            session: &ProtocolObject<dyn UIDropSession>,
        ) -> bool {
            let types = NSArray::from_retained_slice(&[
                NSString::from_str(ANY_DATA),
                NSString::from_str(FOLDER),
            ]);
            crate::drag::carries_rows(session)
                || session.hasItemsConformingToTypeIdentifiers(&types)
        }

        #[unsafe(method_id(dropInteraction:sessionDidUpdate:))]
        fn session_did_update(
            &self,
            _interaction: &UIDropInteraction,
            session: &ProtocolObject<dyn UIDropSession>,
        ) -> Retained<UIDropProposal> {
            let taken = if crate::drag::carries_rows(session) {
                crate::drag::accepted_from(self.view_under(session))
            } else {
                self.target(session).is_some()
            };
            let operation = if taken {
                UIDropOperation::Copy
            } else {
                UIDropOperation::Cancel
            };
            UIDropProposal::initWithDropOperation(UIDropProposal::alloc(self.mtm()), operation)
        }

        #[unsafe(method(dropInteraction:performDrop:))]
        fn perform_drop(
            &self,
            _interaction: &UIDropInteraction,
            session: &ProtocolObject<dyn UIDropSession>,
        ) {
            if crate::drag::carries_rows(session) {
                crate::drag::drop_from(self.view_under(session));
                return;
            }
            let Some(target) = self.target(session) else {
                return;
            };
            let providers: Vec<Retained<NSItemProvider>> = session
                .items()
                .iter()
                .map(|item| item.itemProvider())
                .collect();
            load(self.mtm(), providers, target);
        }
    }
);

impl DropDelegate {
    /// Makes `view` a destination for drops of files and of rows (`drag`). The delegate is held by the caller.
    pub(crate) fn attach(view: &UIView, window: Rc<FileDropHandler>) -> Retained<Self> {
        let mtm = MainThreadMarker::from(view);
        let this = Self::alloc(mtm).set_ivars(DropState {
            view: objc2::rc::Weak::from_retained(&view.retain_view()),
            window,
        });
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        let interaction = UIDropInteraction::initWithDelegate(
            UIDropInteraction::alloc(mtm),
            ProtocolObject::from_ref(&*this),
        );
        view.addInteraction(ProtocolObject::from_ref(&*interaction));
        this
    }

    fn target(&self, session: &ProtocolObject<dyn UIDropSession>) -> Option<Rc<FileDropHandler>> {
        self.ivars().view.load()?;
        target_from(self.view_under(session), Some(self.ivars().window.clone()))
    }

    /// The deepest view under the finger.
    fn view_under(&self, session: &ProtocolObject<dyn UIDropSession>) -> Option<Retained<UIView>> {
        let view = self.ivars().view.load()?;
        view.hitTest_withEvent(session.locationInView(&view), None)
    }
}

/// Loads every provider as a file and hands them to `target` in the dropped order.
fn load(
    mtm: MainThreadMarker,
    providers: Vec<Retained<NSItemProvider>>,
    target: Rc<FileDropHandler>,
) {
    let count = providers.len();
    if count == 0 {
        return;
    }
    // (残りの数, 届いたファイル)。読み込みの完了は別スレッドで届く。
    let state = Arc::new(Mutex::new((count, vec![None::<PathBuf>; count])));
    let target = Arc::new(Mutex::new(Some(MainThreadBound::new(target, mtm))));
    for (index, provider) in providers.into_iter().enumerate() {
        let state = state.clone();
        let target = target.clone();
        let done = RcBlock::new(move |url: *mut NSURL, _error: *mut NSError| {
            // SAFETY: 失敗すると nil。成功すれば、この呼び出しの間だけ生きている。
            let path = unsafe { url.as_ref() }
                .and_then(|url| url.path())
                .and_then(|path| keep(&PathBuf::from(path.to_string())));
            let files = {
                let mut state = state.lock().unwrap_or_else(|e| e.into_inner());
                state.1[index] = path;
                state.0 -= 1;
                if state.0 > 0 {
                    return;
                }
                std::mem::take(&mut state.1)
            };
            let Some(target) = target.lock().unwrap_or_else(|e| e.into_inner()).take() else {
                return;
            };
            dispatch2::DispatchQueue::main().exec_async(move || {
                let Some(mtm) = MainThreadMarker::new() else {
                    return;
                };
                let files: Vec<FileEntry> = files
                    .into_iter()
                    .flatten()
                    .map(FileEntry::from_path)
                    .collect();
                if !files.is_empty() {
                    emit(&target.into_inner(mtm), &files);
                }
            });
        });
        let folder = NSString::from_str(FOLDER);
        let data = NSString::from_str(ANY_DATA);
        let kind = if provider.hasItemConformingToTypeIdentifier(&folder) {
            &folder
        } else {
            &data
        };
        // SAFETY: 完了ブロックは Send な値だけを捕まえている。
        unsafe {
            provider.loadFileRepresentationForTypeIdentifier_completionHandler(kind, &done);
        }
    }
}

/// Moves a file that is about to disappear into a directory of its own, keeping its
/// name.
fn keep(path: &std::path::Path) -> Option<PathBuf> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let name = path.file_name()?;
    let directory = std::env::temp_dir().join(format!(
        "naui-drop-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&directory).ok()?;
    let kept = directory.join(name);
    if std::fs::rename(path, &kept).is_err() {
        std::fs::copy(path, &kept).ok()?;
    }
    Some(kept)
}
