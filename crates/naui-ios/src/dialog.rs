//! General-purpose dialogs (UIKit).
//!
//! UIKit's modal with "a title, body text and buttons" is **`UIAlertController`**, and
//! UIKit handles the layout and the look of the buttons. naui only copies the settings
//! onto it and maps the tapped button back to a role.
//!
//! An alert has no public place for a view (`NSAlert` has `accessoryView`). So a
//! dialog with a widget ([`Dialog::set_child`]) is shown as a [`Sheet`] instead: the
//! same title and buttons, with the body text above the widget.
//!
//! [`Dialog::open`] returns right away and the response arrives later, as on Windows
//! and the Web.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use naui_core::{default_response, DialogButtons, DialogResponse, Orientation, Sizing};
use objc2::rc::Retained;
use objc2::MainThreadMarker;
use objc2_foundation::NSString;
use objc2_ui_kit::{
    UIAlertAction, UIAlertActionStyle, UIAlertController, UIAlertControllerStyle, UIViewController,
};

use crate::label::Label;
use crate::layout::Stack;
use crate::sheet::Sheet;
use crate::trampoline::ValueHandler;
use crate::widgets::Widget;

/// The space between the body text and the widget.
const MESSAGE_SPACING: f64 = 12.0;

/// What shows a dialog that has a widget.
struct Panel {
    sheet: Sheet,
    message: Label,
    /// The body text and the widget. The widget is always the second child.
    content: Stack,
}

struct DialogInner {
    mtm: MainThreadMarker,
    title: RefCell<String>,
    message: RefCell<String>,
    buttons: RefCell<DialogButtons>,
    on_response: ValueHandler<DialogResponse>,
    /// Made when a widget is given.
    panel: RefCell<Option<Panel>>,
    /// The alert being shown, while open without a widget.
    running: RefCell<Option<Retained<UIAlertController>>>,
    /// The answer [`Dialog::respond`] keeps for the next time it opens.
    pending: Cell<Option<DialogResponse>>,
}

/// A modal dialog (`UIAlertController`).
#[derive(Clone)]
pub struct Dialog(Rc<DialogInner>);

impl Dialog {
    pub(crate) fn new(mtm: MainThreadMarker, title: &str) -> Self {
        Self(Rc::new(DialogInner {
            mtm,
            title: RefCell::new(title.to_string()),
            message: RefCell::new(String::new()),
            buttons: RefCell::new(DialogButtons::new()),
            on_response: ValueHandler::default(),
            panel: RefCell::new(None),
            running: RefCell::new(None),
            pending: Cell::new(None),
        }))
    }

    /// The heading. Takes effect from the next time it opens, like the body text and
    /// the buttons.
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
    /// `UIAlertController` takes no view, so a dialog with a widget is presented as a
    /// sheet with the same title, body text and buttons. The user can also close that
    /// one by swiping it down, which counts as [`DialogResponse::Cancel`].
    pub fn set_child(&self, child: &dyn Widget) {
        let mut slot = self.0.panel.borrow_mut();
        let panel = slot.get_or_insert_with(|| self.new_panel());
        panel.content.remove(1);
        panel.content.append(child);
    }

    fn new_panel(&self) -> Panel {
        let mtm = self.0.mtm;
        let message = Label::new(mtm, "");
        message.set_wrap(true);
        message.set_sizing(Sizing::fill_width());
        let content = Stack::new(mtm, Orientation::Vertical);
        content.set_spacing(MESSAGE_SPACING);
        content.append(&message);
        let sheet = Sheet::new(mtm, "");
        sheet.set_child(&content);
        let weak = Rc::downgrade(&self.0);
        sheet.on_response(move |response| {
            if let Some(inner) = weak.upgrade() {
                inner.on_response.emit(response);
            }
        });
        Panel {
            sheet,
            message,
            content,
        }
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
        self.0.on_response.put(Box::new(f));
    }

    /// The sheet used when there is a widget.
    fn sheet(&self) -> Option<Sheet> {
        self.0
            .panel
            .borrow()
            .as_ref()
            .map(|panel| panel.sheet.clone())
    }

    /// Shows the dialog and returns right away. Does nothing if it is already shown.
    ///
    /// While another dialog is being put up or taken down, it waits for that to finish.
    pub fn open(&self) {
        if self.is_open() {
            return;
        }
        let pending = self.0.pending.take();
        if let Some(sheet) = self.sheet() {
            if let Some(panel) = self.0.panel.borrow().as_ref() {
                let message = self.message();
                panel.message.set_text(&message);
                panel.message.set_visible(!message.is_empty());
            }
            sheet.set_title(&self.title());
            sheet.set_buttons(self.buttons());
            sheet.open();
        } else {
            let alert = self.build();
            *self.0.running.borrow_mut() = Some(alert.clone());
            let weak = Rc::downgrade(&self.0);
            let shown = alert.clone();
            let controller: Retained<UIViewController> = Retained::into_super(alert);
            crate::window::present(self.0.mtm, controller, move || {
                weak.upgrade()
                    .is_some_and(|inner| Dialog(inner).is_running(&shown))
            });
        }
        if let Some(response) = pending {
            // 利用者と同じく、`open` が戻ってから答える。
            let weak = Rc::downgrade(&self.0);
            crate::main_thread::defer(self.0.mtm, move || {
                if let Some(inner) = weak.upgrade() {
                    Dialog(inner).answer(response);
                }
            });
        }
    }

    /// Whether `alert` is the one being shown now.
    fn is_running(&self, alert: &UIAlertController) -> bool {
        self.0
            .running
            .borrow()
            .as_deref()
            .is_some_and(|running| std::ptr::eq(running, alert))
    }

    /// Closes the dialog being shown. `on_response` is not called.
    pub fn close(&self) {
        if let Some(sheet) = self.sheet() {
            sheet.close();
        }
        self.take_down();
    }

    /// Takes the alert down. `false` if none was shown.
    fn take_down(&self) -> bool {
        let Some(alert) = self.0.running.borrow_mut().take() else {
            return false;
        };
        crate::window::dismiss(self.0.mtm, Retained::into_super(alert), || {});
        true
    }

    /// Whether it is showing now.
    pub fn is_open(&self) -> bool {
        self.0.running.borrow().is_some() || self.sheet().is_some_and(|sheet| sheet.is_open())
    }

    /// Answers it the way the user does, so `on_response` is called with `response`
    /// (for tests and automation).
    ///
    /// UIKit has no public way to press an alert's button from code, so the alert is
    /// taken down and the response notified directly.
    ///
    /// If it is not open, the answer is kept and given right after it next opens.
    /// Nothing happens if it has no button for `response`.
    pub fn respond(&self, response: DialogResponse) {
        if self.is_open() {
            self.answer(response);
        } else {
            self.0.pending.set(Some(response));
        }
    }

    fn answer(&self, response: DialogResponse) {
        if let Some(sheet) = self.sheet().filter(Sheet::is_open) {
            sheet.respond(response);
            return;
        }
        let has_button = self.buttons().resolved().label(response).is_some();
        if has_button && self.take_down() {
            self.0.on_response.emit(response);
        }
    }

    /// Builds and returns a `UIAlertController` reflecting the current title, body text
    /// and buttons. **It is not shown yet.**
    ///
    /// A backend-specific escape hatch, for what naui does not offer, such as text
    /// fields in the alert. Its buttons notify only while it is the one `open` shows,
    /// so add actions of your own to one you present yourself.
    pub fn native_alert(&self) -> Retained<UIAlertController> {
        self.build()
    }

    fn build(&self) -> Retained<UIAlertController> {
        let mtm = self.0.mtm;
        let message = self.message();
        let alert = UIAlertController::alertControllerWithTitle_message_preferredStyle(
            Some(&NSString::from_str(&self.0.title.borrow())),
            (!message.is_empty()).then_some(&*NSString::from_str(&message)),
            UIAlertControllerStyle::Alert,
            mtm,
        );
        let buttons = self.0.buttons.borrow().resolved();
        let default = default_response(&buttons);
        for (role, label) in buttons.in_order(order_for(&buttons)) {
            let style = if role == DialogResponse::Cancel {
                UIAlertActionStyle::Cancel
            } else {
                UIAlertActionStyle::Default
            };
            let weak = Rc::downgrade(&self.0);
            let shown = objc2::rc::Weak::from_retained(&alert);
            // UIKit は押されたあと自分でアラートを下ろし、それからここを呼ぶ。
            let handler = block2::RcBlock::new(move |_: std::ptr::NonNull<UIAlertAction>| {
                let (Some(inner), Some(alert)) = (weak.upgrade(), shown.load()) else {
                    return;
                };
                let dialog = Dialog(inner);
                if dialog.is_running(&alert) {
                    dialog.0.running.borrow_mut().take();
                    dialog.0.on_response.emit(role);
                }
            });
            let action = UIAlertAction::actionWithTitle_style_handler(
                Some(&NSString::from_str(&label)),
                style,
                Some(&handler),
                mtm,
            );
            alert.addAction(&action);
            if Some(role) == default {
                alert.setPreferredAction(Some(&action));
            }
        }
        alert
    }
}

/// The order in which buttons are added. `UIAlertController` places the cancel button
/// itself. The others are laid out from the leading edge when two fit side by side,
/// and from the top otherwise, so that the main one ends up at the trailing edge or at
/// the top.
fn order_for(buttons: &DialogButtons) -> &'static [DialogResponse] {
    if buttons.label(DialogResponse::Cancel).is_some() {
        &[
            DialogResponse::Primary,
            DialogResponse::Secondary,
            DialogResponse::Cancel,
        ]
    } else {
        &[DialogResponse::Secondary, DialogResponse::Primary]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_primary_button_comes_last_when_two_sit_side_by_side() {
        let buttons = DialogButtons::new().primary("Save").secondary("Discard");
        assert_eq!(
            order_for(&buttons),
            [DialogResponse::Secondary, DialogResponse::Primary]
        );
        let buttons = buttons.cancel("Cancel");
        assert_eq!(order_for(&buttons)[0], DialogResponse::Primary);
    }
}
