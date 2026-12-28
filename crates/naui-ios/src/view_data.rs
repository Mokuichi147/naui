//! What naui keeps for each view: its size specification, visibility, key and drop
//! handlers.
//!
//! It is held as an associated object of the view, so it goes away together with
//! the view and there is no registry to clean up.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use naui_core::{FocusHandler, KeyHandler, ShortcutHandlers, Sizing};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol};
use objc2::{define_class, ffi, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_foundation::NSObject;
use objc2_ui_kit::{UIToolTipInteraction, UIView};

use crate::drag::DataDrop;
use crate::file_drop::FileDropHandler;
use crate::layout::{Available, Size};

/// The associated object's key. Its contents are unused; only its address is.
static DATA_KEY: u8 = 0;

/// Answers how big a view would like to be.
pub(crate) type Natural = Rc<dyn Fn(Available) -> Size>;

#[derive(Default)]
pub(crate) struct ViewData {
    pub(crate) sizing: Cell<Sizing>,
    /// The app hid it with `set_visible(false)`.
    pub(crate) app_hidden: Cell<bool>,
    /// A container is hiding it (the content of a collapsed `Expander`). Kept apart
    /// from [`app_hidden`](Self::app_hidden) so that neither erases the other.
    pub(crate) container_hidden: Cell<bool>,
    /// How big it would like to be, for views whose `sizeThatFits:` does not say.
    pub(crate) natural: RefCell<Option<Natural>>,
    /// The narrowest it can be without its content breaking, for views that do not
    /// wrap or truncate well.
    pub(crate) min_width: RefCell<Option<Rc<dyn Fn() -> f64>>>,
    /// Whether its height may go below what its content asks for when there is no
    /// room (things that scroll or scale, and containers of them).
    pub(crate) shrinks: Cell<bool>,
    /// The answers given since the content last changed (containers only).
    pub(crate) measured: RefCell<Vec<(u64, Available, Size)>>,
    pub(crate) key_down: RefCell<Option<Rc<KeyHandler>>>,
    pub(crate) shortcuts: RefCell<Option<Rc<ShortcutHandlers>>>,
    pub(crate) focus: RefCell<Option<Rc<FocusHandler>>>,
    pub(crate) file_drop: RefCell<Option<Rc<FileDropHandler>>>,
    pub(crate) data_drop: RefCell<Option<Rc<DataDrop>>>,
    /// The part that stands for the whole widget to screen readers.
    pub(crate) accessible: RefCell<Option<Retained<UIView>>>,
    pub(crate) tooltip: RefCell<Option<Retained<UIToolTipInteraction>>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "NauiViewData"]
    #[ivars = Rc<ViewData>]
    struct DataBox;

    unsafe impl NSObjectProtocol for DataBox {}
);

fn key() -> *const std::ffi::c_void {
    std::ptr::addr_of!(DATA_KEY).cast()
}

/// What is kept for `view`, if anything was set.
pub(crate) fn existing(view: &UIView) -> Option<Rc<ViewData>> {
    // SAFETY: この鍵で付けるのは `of` だけで、付けるのは必ず `DataBox`。
    unsafe {
        ffi::objc_getAssociatedObject(view as *const UIView as *const AnyObject, key())
            .cast::<DataBox>()
            .as_ref()
    }
    .map(|data| data.ivars().clone())
}

/// What is kept for `view`, made empty when nothing was set yet.
pub(crate) fn of(view: &UIView) -> Rc<ViewData> {
    if let Some(data) = existing(view) {
        return data;
    }
    let data = Rc::new(ViewData::default());
    let holder = DataBox::alloc(MainThreadMarker::from(view)).set_ivars(data.clone());
    let holder: Retained<DataBox> = unsafe { msg_send![super(holder), init] };
    // SAFETY: 関連オブジェクトが強く持ち、ビューの解放のときに手放す。
    unsafe {
        ffi::objc_setAssociatedObject(
            view as *const UIView as *mut AnyObject,
            key(),
            Retained::as_ptr(&holder) as *mut AnyObject,
            ffi::OBJC_ASSOCIATION_RETAIN_NONATOMIC,
        );
    }
    data
}
