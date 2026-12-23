//! General-purpose dialogs (AppKit).
//!
//! AppKit's modal with "a title, body text, buttons and an optional view" is
//! **`NSAlert`**, and AppKit handles the layout, the look of the default button and
//! the Esc / Return assignments. naui only copies the settings onto it and maps the
//! clicked button back to a role.
//!
//! The optional widget goes into `NSAlert`'s `accessoryView`.
//!
//! ## Differences from other platforms
//!
//! `NSAlert`'s [`runModal`](NSAlert::runModal) is **app-modal** and does not return
//! until it is closed. So [`Dialog::open`] does not return until it is closed, and
//! `on_response` is called inside `open()` (on the Web / Windows, `open()` returns
//! right away and the notification arrives later). The same property as
//! `FilePicker`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use naui_core::{DialogButtons, DialogResponse};
use objc2::rc::Retained;
use objc2::MainThreadMarker;
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSApplication, NSModalResponse, NSModalResponseAbort,
    NSView, NSWindow,
};
use objc2_foundation::{NSSize, NSString};

use crate::row_cell::CellOwner;
use crate::trampoline::SharedSlot;
use crate::widgets::Widget;

/// The order in which buttons are added to the `NSAlert`.
///
/// `NSAlert` places **earlier buttons further right** and makes the first one the
/// default. Adding them in this order gives the macOS order of "secondary, cancel,
/// primary" from the left.
const BUTTON_ORDER: [DialogResponse; 3] = [
    DialogResponse::Primary,
    DialogResponse::Cancel,
    DialogResponse::Secondary,
];

/// The Esc key. Assigned to the cancel button.
const ESCAPE_KEY: &str = "\u{1b}";

/// The handler notified on close. Shares a single replaceable closure.
///
/// So that usage such as opening the dialog again from inside the notification does
/// not double-borrow, the closure is taken out only for the duration of the call
/// (the same design as `FilePicker`'s notification).
#[derive(Clone, Default)]
struct ResponseHandler(SharedSlot<dyn FnMut(DialogResponse)>);

impl ResponseHandler {
    fn set(&self, f: impl FnMut(DialogResponse) + 'static) {
        *self.0.borrow_mut() = Some(Box::new(f));
    }

    fn emit(&self, response: DialogResponse) {
        let Some(mut f) = self.0.borrow_mut().take() else {
            return;
        };
        f(response);
        let mut slot = self.0.borrow_mut();
        if slot.is_none() {
            *slot = Some(f);
        }
    }
}

struct DialogInner {
    mtm: MainThreadMarker,
    title: RefCell<String>,
    message: RefCell<String>,
    /// The content widget. Kept alive along with its trampolines.
    child: RefCell<Option<Box<dyn Widget>>>,
    /// The window of the last `NSAlert` that took the content. The content is taken
    /// again only from there (see [`Dialog::build`]).
    last_window: RefCell<Option<Retained<NSWindow>>>,
    /// The mark telling whether this dialog took the content last
    /// ([`crate::row_cell::claim`]).
    owner: CellOwner,
    buttons: RefCell<DialogButtons>,
    on_response: ResponseHandler,
    open: Cell<bool>,
    /// Whether it was closed with [`Dialog::close`]. A marker so that the reason for
    /// closing is not notified.
    closed_by_app: Cell<bool>,
    /// The `NSAlert` being shown and the roles of its buttons, while open.
    running: RefCell<Option<(Retained<NSAlert>, Vec<DialogResponse>)>>,
    /// The answer [`Dialog::respond`] keeps for the next time it opens.
    pending: Cell<Option<DialogResponse>>,
}

/// A modal dialog (NSAlert).
#[derive(Clone)]
pub struct Dialog(Rc<DialogInner>);

impl Dialog {
    pub(crate) fn new(mtm: MainThreadMarker, title: &str) -> Self {
        Self(Rc::new(DialogInner {
            mtm,
            title: RefCell::new(title.to_string()),
            message: RefCell::new(String::new()),
            child: RefCell::new(None),
            last_window: RefCell::new(None),
            owner: CellOwner::new(),
            buttons: RefCell::new(DialogButtons::new()),
            on_response: ResponseHandler::default(),
            open: Cell::new(false),
            closed_by_app: Cell::new(false),
            running: RefCell::new(None),
            pending: Cell::new(None),
        }))
    }

    pub fn set_title(&self, title: &str) {
        *self.0.title.borrow_mut() = title.to_string();
    }

    pub fn title(&self) -> String {
        self.0.title.borrow().clone()
    }

    /// The body text shown below the title. Not shown if empty.
    pub fn set_message(&self, message: &str) {
        *self.0.message.borrow_mut() = message.to_string();
    }

    pub fn message(&self) -> String {
        self.0.message.borrow().clone()
    }

    /// The widget placed between the body text and the buttons. Each call replaces it.
    ///
    /// The widget leaves its current parent now, though it is put in place only when
    /// the dialog is built.
    pub fn set_child(&self, child: &dyn Widget) {
        crate::row_cell::claim(&child.native_view(), self.0.owner);
        *self.0.child.borrow_mut() = Some(child.boxed_clone());
    }

    /// The buttons to show. By default there are none, in which case only "OK" is
    /// shown.
    pub fn set_buttons(&self, buttons: DialogButtons) {
        *self.0.buttons.borrow_mut() = buttons;
    }

    pub fn buttons(&self) -> DialogButtons {
        self.0.buttons.borrow().clone()
    }

    /// Called with the reason when it closes. Setting it again removes the previous
    /// one.
    ///
    /// Not called when it is closed with [`Dialog::close`].
    pub fn on_response(&self, f: impl FnMut(DialogResponse) + 'static) {
        self.0.on_response.set(f);
    }

    /// Shows the dialog.
    ///
    /// **`NSAlert` is app-modal, so this does not return until it is closed.**
    /// `on_response` is called inside this call. Does nothing if it is already shown.
    pub fn open(&self) {
        if self.0.open.get() {
            return;
        }
        let (alert, roles) = self.build();
        self.0.open.set(true);
        self.0.closed_by_app.set(false);
        *self.0.running.borrow_mut() = Some((alert.clone(), roles.clone()));
        if let Some(response) = self.0.pending.take() {
            // `runModal` は閉じるまで戻らないので、答えは入れ子のループの中で
            // 押す。main queue はここが main queue の仕事の中 (`Tasks` の poll
            // など) だと回らないので、run loop のブロックで届ける。
            let weak = Rc::downgrade(&self.0);
            crate::main_thread::on_main_run_loop(move || {
                if let Some(inner) = weak.upgrade() {
                    Dialog(inner).click(response);
                }
            });
        }
        let code = alert.runModal();
        self.0.running.borrow_mut().take();
        self.0.open.set(false);
        if self.0.closed_by_app.replace(false) {
            return; // アプリ側から閉じた。通知はしない。
        }
        let Some(response) = response_for(&roles, code) else {
            return;
        };
        self.0.on_response.emit(response);
    }

    /// Closes the dialog being shown. `on_response` is not called.
    pub fn close(&self) {
        if !self.0.open.get() {
            return;
        }
        self.0.closed_by_app.set(true);
        NSApplication::sharedApplication(self.0.mtm).abortModal();
    }

    /// Whether it is showing now.
    pub fn is_open(&self) -> bool {
        self.0.open.get()
    }

    /// Answers it the way the user does, by clicking the button for `response`
    /// (`performClick:`), so `on_response` is called with it (for tests and
    /// automation).
    ///
    /// If it is not open, the answer is kept and given right after it next opens,
    /// inside `open()`'s modal loop. That is how a test answers a dialog that a
    /// click opens, since the click does not return until the dialog is closed.
    /// Nothing happens if it has no button for `response`.
    pub fn respond(&self, response: DialogResponse) {
        if self.0.open.get() {
            self.click(response);
        } else {
            self.0.pending.set(Some(response));
        }
    }

    /// Clicks the button for `response` on the `NSAlert` being shown.
    fn click(&self, response: DialogResponse) {
        let button = {
            let running = self.0.running.borrow();
            let Some((alert, roles)) = running.as_ref() else {
                return;
            };
            let Some(index) = roles.iter().position(|role| *role == response) else {
                return;
            };
            let buttons = alert.buttons();
            if index >= buttons.count() {
                return;
            }
            buttons.objectAtIndex(index)
        };
        // 押すと `NSAlert` が `stopModalWithCode:` を呼ぶ。借用は先に手放す。
        unsafe { button.performClick(None) };
    }

    /// Builds and returns an `NSAlert` reflecting the current settings. **It is not
    /// shown yet.**
    ///
    /// A backend-specific escape hatch. AppKit-specific uses, such as showing it as a
    /// sheet (`beginSheetModalForWindow:completionHandler:`) or changing the icon or
    /// `alertStyle`, start from here.
    pub fn native_alert(&self) -> Retained<NSAlert> {
        self.build().0
    }

    /// Whether a new `NSAlert` may take the content `view`: it is still in the window of
    /// the last alert that took it, or in no parent with this dialog as its last taker.
    /// A widget the app moved or handed elsewhere after [`set_child`](Self::set_child)
    /// stays there.
    fn may_take(&self, view: &NSView) -> bool {
        if unsafe { view.superview() }.is_none() {
            return self.0.owner.is_last_taker_of(view);
        }
        let last = self.0.last_window.borrow();
        match (view.window(), last.as_deref()) {
            (Some(window), Some(last)) => std::ptr::eq::<NSWindow>(&*window, last),
            _ => false,
        }
    }

    /// Creates the `NSAlert` and the sequence of roles of the added buttons.
    ///
    /// Response codes come back in the order the buttons were added, so that order is
    /// remembered.
    fn build(&self) -> (Retained<NSAlert>, Vec<DialogResponse>) {
        let alert = NSAlert::new(self.0.mtm);
        alert.setMessageText(&NSString::from_str(&self.0.title.borrow()));
        alert.setInformativeText(&NSString::from_str(&self.0.message.borrow()));
        if let Some(icon) = crate::app_icon::current() {
            // SAFETY: メインスレッドから、アプリのアイコンの画像を渡すだけ。
            unsafe { alert.setIcon(Some(&icon)) };
        }

        // 渡したあとにアプリが別の親へ移した中身は、そこから取り返さない。
        // 取るのは、どこにもないときと、前に組み立てた alert の中にあるときだけ。
        let child = self
            .0
            .child
            .borrow()
            .as_deref()
            .map(|child| child.native_view());
        if let Some(view) = child.filter(|view| self.may_take(view)) {
            // `NSAlert` は accessoryView の **frame** を見て場所を空ける。
            // 制約に任せる (translatesAutoresizingMaskIntoConstraints = false)
            // ままだと、frame を入れても潰れてしまうので戻しておく。
            view.setTranslatesAutoresizingMaskIntoConstraints(true);
            view.setFrameSize(accessory_size(&view));
            alert.setAccessoryView(Some(&view));
            *self.0.last_window.borrow_mut() = Some(alert.window());
        }

        let buttons = self.0.buttons.borrow().resolved();
        let mut roles = Vec::new();
        for (role, label) in buttons.in_order(&BUTTON_ORDER) {
            let button = alert.addButtonWithTitle(&NSString::from_str(&label));
            if role == DialogResponse::Cancel {
                // 取り消しは Esc で閉じられるようにする。文字列が
                // "Cancel" のときは AppKit も同じことをするが、
                // 日本語のラベルでも同じにそろえる。
                button.setKeyEquivalent(&NSString::from_str(ESCAPE_KEY));
            }
            roles.push(role);
        }
        (alert, roles)
    }
}

/// The width given to content that cannot decide its own width. About the same as
/// `NSAlert`'s body text area.
const ACCESSORY_WIDTH: f64 = 260.0;
/// The height given to content that cannot decide its own height (one line).
const ACCESSORY_HEIGHT: f64 = 22.0;

/// The size of the frame put into the accessoryView.
///
/// The size from the constraints (`fittingSize`) is used, but widgets with nothing
/// to decide their width (`NSTextField` and the like) return 0. Only then is the
/// default used. A size specified with `set_sizing` takes precedence.
fn accessory_size(view: &NSView) -> NSSize {
    let fitting = view.fittingSize();
    NSSize::new(
        if fitting.width > 0.0 {
            fitting.width
        } else {
            ACCESSORY_WIDTH
        },
        if fitting.height > 0.0 {
            fitting.height
        } else {
            ACCESSORY_HEIGHT
        },
    )
}

/// Maps the return value of `runModal` back to the role of the clicked button.
///
/// `NSAlert` numbers buttons from `NSAlertFirstButtonReturn` in the order they were
/// added. An abort by [`Dialog::close`] (`NSModalResponseAbort`) and out-of-range
/// values give `None`, meaning "not clicked".
fn response_for(roles: &[DialogResponse], code: NSModalResponse) -> Option<DialogResponse> {
    if code == NSModalResponseAbort {
        return None;
    }
    let index = code.checked_sub(NSAlertFirstButtonReturn)?;
    let index = usize::try_from(index).ok()?;
    roles.get(index).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn response_follows_the_order_buttons_were_added() {
        let roles = [
            DialogResponse::Primary,
            DialogResponse::Cancel,
            DialogResponse::Secondary,
        ];
        assert_eq!(
            response_for(&roles, NSAlertFirstButtonReturn),
            Some(DialogResponse::Primary)
        );
        assert_eq!(
            response_for(&roles, NSAlertFirstButtonReturn + 1),
            Some(DialogResponse::Cancel)
        );
        assert_eq!(
            response_for(&roles, NSAlertFirstButtonReturn + 2),
            Some(DialogResponse::Secondary)
        );
    }

    #[test]
    fn aborting_and_unknown_codes_do_not_map_to_a_button() {
        let roles = [DialogResponse::Cancel];
        assert_eq!(response_for(&roles, NSModalResponseAbort), None);
        assert_eq!(response_for(&roles, NSAlertFirstButtonReturn + 1), None);
        assert_eq!(response_for(&roles, 0), None);
    }

    #[test]
    fn button_order_puts_the_default_button_first() {
        // 先に足したものが右端かつ既定のボタンになる。
        assert_eq!(BUTTON_ORDER[0], DialogResponse::Primary);
    }
}
