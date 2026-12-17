//! `on_focus_change` (text-input widgets).
//!
//! UIKit posts a notification when a text field or text view starts and stops being
//! edited, which is when it becomes and stops being the first responder. One observer
//! for the app receives them, walks up the parent views from the field, and the first
//! registered widget found is the focus owner ([`FocusOwner`]).

use std::cell::Cell;
use std::rc::Rc;

use naui_core::{FocusHandler, FocusOwner};
use objc2::rc::Retained;
use objc2::runtime::NSObjectProtocol;
use objc2::{define_class, msg_send, sel, MainThreadMarker, MainThreadOnly};
use objc2_foundation::{NSNotification, NSNotificationCenter, NSObject};
use objc2_ui_kit::{
    UITextFieldTextDidBeginEditingNotification, UITextFieldTextDidEndEditingNotification,
    UITextViewTextDidBeginEditingNotification, UITextViewTextDidEndEditingNotification, UIView,
};

use crate::layout::RetainView;
use crate::view_data;

thread_local! {
    static OWNER: FocusOwner = FocusOwner::default();
    static OBSERVING: Cell<bool> = const { Cell::new(false) };
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "NauiFocusObserver"]
    #[ivars = ()]
    struct FocusObserver;

    unsafe impl NSObjectProtocol for FocusObserver {}

    impl FocusObserver {
        #[unsafe(method(began:))]
        fn began(&self, notification: &NSNotification) {
            move_to(owner_of(field_of(notification)));
        }

        #[unsafe(method(ended:))]
        fn ended(&self, _notification: &NSNotification) {
            move_to(None);
        }
    }
);

fn field_of(notification: &NSNotification) -> Option<Retained<UIView>> {
    notification
        .object()
        .and_then(|object| object.downcast::<UIView>().ok())
}

fn move_to(next: Option<Rc<FocusHandler>>) {
    OWNER.with(|owner| owner.move_to(next));
}

/// The registered widget containing `view`.
fn owner_of(view: Option<Retained<UIView>>) -> Option<Rc<FocusHandler>> {
    let mut view = view;
    while let Some(current) = view {
        if let Some(handler) =
            view_data::existing(&current).and_then(|data| data.focus.borrow().clone())
        {
            return Some(handler);
        }
        view = current.superview();
    }
    None
}

/// Sets the handler on the widget's view. Each call replaces it.
pub(crate) fn set_view_handler(view: &UIView, f: impl FnMut(bool) + 'static) {
    observe(MainThreadMarker::from(view));
    let data = view_data::of(view);
    let handler = data.focus.borrow_mut().get_or_insert_default().clone();
    handler.set(f);
    // もうフォーカスを持っているなら、知らせずに持ち主として覚える。
    // 覚えないと、離れるときの false が届かない。
    if crate::keys::first_responder_in(view).is_some() {
        let owner = owner_of(crate::keys::first_responder_in(view).or(Some(view.retain_view())));
        OWNER.with(|current| current.reset(owner));
    }
}

/// Starts listening. Kept for the life of the process.
fn observe(mtm: MainThreadMarker) {
    if OBSERVING.replace(true) {
        return;
    }
    let observer = FocusObserver::alloc(mtm).set_ivars(());
    let observer: Retained<FocusObserver> = unsafe { msg_send![super(observer), init] };
    let center = NSNotificationCenter::defaultCenter();
    // SAFETY: どのセレクタも通知を 1 つ受け取る。
    unsafe {
        for (name, selector) in [
            (UITextFieldTextDidBeginEditingNotification, sel!(began:)),
            (UITextViewTextDidBeginEditingNotification, sel!(began:)),
            (UITextFieldTextDidEndEditingNotification, sel!(ended:)),
            (UITextViewTextDidEndEditingNotification, sel!(ended:)),
        ] {
            center.addObserver_selector_name_object(&observer, selector, Some(name), None);
        }
    }
    // 通知センターは観測者を強く持たない。外さないので手放す。
    std::mem::forget(observer);
}

/// Adds `on_focus_change` to text-input widgets.
macro_rules! impl_focus_change {
    ($t:ty) => {
        impl $t {
            /// Notified when focus enters (`true`) and leaves (`false`).
            pub fn on_focus_change(&self, f: impl FnMut(bool) + 'static) {
                let view = <$t as crate::widgets::Widget>::native_view(self);
                crate::focus::set_view_handler(&view, f);
            }
        }
    };
}

pub(crate) use impl_focus_change;
