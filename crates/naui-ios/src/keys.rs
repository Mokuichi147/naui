//! `on_key_down` and `on_shortcut` (widgets and `Window`).
//!
//! Keys of a hardware keyboard come to `UIWindow`'s `sendEvent:` as a press event
//! **before UIKit dispatches them**. naui walks up the parent views from the first
//! responder, collects the widgets that have an `on_key_down` or shortcuts, and
//! delivers the key in naui's order ([`naui_core::deliver_key`]). With `Handled`, the
//! event goes no further, so it does not reach the field being edited.
//!
//! The on-screen keyboard sends no keys, only edits to the text. The fields ask their
//! delegate before an edit, and one that amounts to a key (a single character, a line
//! break, a deletion) is delivered as that key, before the text changes. A hardware
//! key makes the same edit after its press event, so edits that follow one are left out.
//!
//! Keys of a hardware keyboard during composition belong to the IME and are not
//! delivered. On the on-screen keyboard every kana is typed while composing, so there the
//! characters and deletions are delivered, and only what the IME itself does to the text
//! (converting and confirming it) is left out.

use std::cell::Cell;
use std::time::{Duration, Instant};

use naui_core::{EventResponse, Key, KeyEvent, KeyTarget, Modifiers, Shortcut};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol};
use objc2::{msg_send, sel, MainThreadMarker};
use objc2_foundation::NSString;
use objc2_ui_kit::{
    UIEvent, UIEventType, UIKey, UIKeyModifierFlags, UIPressPhase, UIPressesEvent, UIView,
};

use crate::layout::RetainView;
use crate::view_data;

thread_local! {
    /// Whether a hardware key is held, and when one was last pressed or released.
    static HARDWARE: Cell<(bool, Option<Instant>)> = const { Cell::new((false, None)) };
    /// Whether naui itself is making an edit, which is not a key.
    static EDITING: Cell<bool> = const { Cell::new(false) };
}

/// How long after a hardware key's press event its edit can arrive. A held key repeats
/// its edit without new press events.
const HARDWARE_EDIT: Duration = Duration::from_millis(300);

/// Sets the handler on the widget's view. Each call replaces it.
pub(crate) fn set_view_handler(view: &UIView, f: impl FnMut(&KeyEvent) -> EventResponse + 'static) {
    let data = view_data::of(view);
    let handler = data.key_down.borrow_mut().get_or_insert_default().clone();
    handler.set(f);
}

/// Gives the widget's view a shortcut, replacing the closure it had.
pub(crate) fn set_view_shortcut(view: &UIView, shortcut: Shortcut, f: impl FnMut() + 'static) {
    let data = view_data::of(view);
    let handlers = data.shortcuts.borrow_mut().get_or_insert_default().clone();
    handlers.set(shortcut, f);
}

/// Removes a shortcut from the widget's view.
pub(crate) fn remove_view_shortcut(view: &UIView, shortcut: Shortcut) {
    let handlers = view_data::existing(view).and_then(|data| data.shortcuts.borrow().clone());
    if let Some(handlers) = handlers {
        handlers.remove(shortcut);
    }
}

/// The first responder inside `view` (or `view` itself).
pub(crate) fn first_responder_in(view: &UIView) -> Option<Retained<UIView>> {
    if view.isFirstResponder() {
        return Some(view.retain_view());
    }
    view.subviews()
        .iter()
        .find_map(|child| first_responder_in(&child))
}

/// Delivers `event` to the widgets around the first responder in `root` and then to
/// the window. Used for real keys and by `Window::send_key`. While the IME composes,
/// nothing is delivered without `composing`.
pub(crate) fn deliver(
    root: Option<&UIView>,
    window: &KeyTarget,
    event: &KeyEvent,
    composing: bool,
) -> EventResponse {
    let mut view = root.and_then(first_responder_in);
    if !composing && view.as_deref().is_some_and(is_composing) {
        return EventResponse::Continue;
    }
    let mut widgets = Vec::new();
    while let Some(current) = view {
        if let Some(data) = view_data::existing(&current) {
            let target = KeyTarget {
                key_down: data.key_down.borrow().clone(),
                shortcuts: data.shortcuts.borrow().clone().filter(|s| !s.is_empty()),
            };
            if !target.is_empty() {
                widgets.push(target);
            }
        }
        view = current.superview();
    }
    naui_core::deliver_key(event, &widgets, window)
}

/// Whether the IME is in the middle of composing.
fn is_composing(view: &UIView) -> bool {
    if !view.respondsToSelector(sel!(markedTextRange)) {
        return false;
    }
    // SAFETY: `UITextInput` の `markedTextRange` は、変換中でなければ nil を返す。
    let range: Option<Retained<AnyObject>> = unsafe { msg_send![view, markedTextRange] };
    range.is_some()
}

/// The keys newly pressed in `event`.
pub(crate) fn pressed_keys(event: &UIEvent) -> Vec<KeyEvent> {
    if event.r#type() != UIEventType::Presses {
        return Vec::new();
    }
    let Some(event) = event.downcast_ref::<UIPressesEvent>() else {
        return Vec::new();
    };
    let mtm = MainThreadMarker::from(event);
    event
        .allPresses()
        .iter()
        .filter(|press| press.phase() == UIPressPhase::Began)
        .filter_map(|press| press.key(mtm))
        .map(|key| KeyEvent::new(key_of(&key), modifiers_of(key.modifierFlags())))
        .collect()
}

pub(crate) fn modifiers_of(flags: UIKeyModifierFlags) -> Modifiers {
    Modifiers {
        shift: flags.contains(UIKeyModifierFlags::Shift),
        control: flags.contains(UIKeyModifierFlags::Control),
        alt: flags.contains(UIKeyModifierFlags::Alternate),
        meta: flags.contains(UIKeyModifierFlags::Command),
    }
}

/// Named keys are read by their HID usage (independent of the layout), and others by
/// their character with modifiers removed.
fn key_of(key: &UIKey) -> Key {
    match key.keyCode().0 {
        0x28 | 0x58 => return Key::Enter, // Return / テンキーの Enter
        0x29 => return Key::Escape,
        0x2A => return Key::Backspace,
        0x2B => return Key::Tab,
        0x2C => return Key::Space,
        code @ 0x3A..=0x45 => return Key::F((code - 0x3A) as u8 + 1),
        0x4A => return Key::Home,
        0x4B => return Key::PageUp,
        0x4C => return Key::Delete,
        0x4D => return Key::End,
        0x4E => return Key::PageDown,
        0x4F => return Key::ArrowRight,
        0x50 => return Key::ArrowLeft,
        0x51 => return Key::ArrowDown,
        0x52 => return Key::ArrowUp,
        _ => {}
    }
    key.charactersIgnoringModifiers()
        .to_string()
        .chars()
        .next()
        .map_or(Key::Other, Key::character)
}

/// Remembers the hardware keys in `event`, to tell their edits from the on-screen
/// keyboard's.
pub(crate) fn note_presses(event: &UIEvent) {
    if event.r#type() != UIEventType::Presses {
        return;
    }
    let Some(event) = event.downcast_ref::<UIPressesEvent>() else {
        return;
    };
    let held = event.allPresses().iter().any(|press| {
        let phase = press.phase();
        phase != UIPressPhase::Ended && phase != UIPressPhase::Cancelled
    });
    HARDWARE.set((held, Some(Instant::now())));
}

/// Forgets the held keys. Their release is not told to an app that is not active.
pub(crate) fn forget_presses() {
    HARDWARE.set((false, None));
}

fn from_hardware() -> bool {
    let (held, last) = HARDWARE.get();
    held || last.is_some_and(|at| at.elapsed() < HARDWARE_EDIT)
}

/// The key an edit amounts to: `text` in place of `replaced` UTF-16 units. `None` for
/// edits no single key makes (pasting, dictation, autocorrection), and while `composing`
/// for those the IME makes: confirming replaces the composed text, with a single
/// character too, and a line break would only confirm.
fn key_of_edit(replaced: usize, text: &str, composing: bool) -> Option<KeyEvent> {
    if composing && !text.is_empty() && (replaced > 0 || text == "\n") {
        return None;
    }
    let mut chars = text.chars();
    let (key, shift) = match (chars.next(), chars.next()) {
        (None, _) if replaced > 0 => (Key::Backspace, false),
        (Some(c), None) => (Key::character(c), c.is_uppercase()),
        _ => return None,
    };
    let modifiers = Modifiers {
        shift,
        ..Modifiers::default()
    };
    Some(KeyEvent::new(key, modifiers))
}

/// Delivers the key behind an edit the on-screen keyboard is about to make in `field`,
/// and says whether UIKit may make the edit. `text_of` reads the field.
pub(crate) fn allows_edit(
    field: &UIView,
    replaced: usize,
    text: &NSString,
    text_of: impl Fn() -> String,
) -> bool {
    if EDITING.get() || from_hardware() {
        return true;
    }
    let Some(event) = key_of_edit(replaced, &text.to_string(), is_composing(field)) else {
        return true;
    };
    let before = text_of();
    if typed(&event) == EventResponse::Handled {
        return false;
    }
    if text_of() == before {
        return true;
    }
    // 知らせの中で文が変わると、UIKit が持っている範囲は当てにならない
    // (短くなっていれば範囲外で落ちる)。いまのカーソルの位置で編集し直す。
    EDITING.set(true);
    // SAFETY: 呼び出し元はどれも `UITextInput` の欄で、`UIKeyInput` に従う。
    unsafe {
        if text.length() == 0 {
            let _: () = msg_send![field, deleteBackward];
        } else {
            let _: () = msg_send![field, insertText: text];
        }
    }
    EDITING.set(false);
    false
}

/// Delivers Return of the on-screen keyboard in a single-line field, and says whether
/// the field may confirm its text.
pub(crate) fn allows_return() -> bool {
    from_hardware()
        || crate::window::active().is_none_or(|window| {
            let enter = KeyEvent::new(Key::Enter, Modifiers::default());
            window.deliver_key(&enter, false) != EventResponse::Handled
        })
}

fn typed(event: &KeyEvent) -> EventResponse {
    crate::window::active().map_or(EventResponse::Continue, |window| {
        window.deliver_key(event, true)
    })
}

/// Adds `on_key_down` to text-input widgets.
macro_rules! impl_key_down {
    ($t:ty) => {
        impl $t {
            /// Notified when a key is pressed. Returning `Handled` keeps the key from
            /// reaching the field and the window.
            ///
            /// The on-screen keyboard sends edits rather than keys. naui delivers those a
            /// key would make: characters (a capital as its letter with `shift`), Enter,
            /// Space and Backspace, the last only when there is text to delete. Pasted,
            /// dictated and autocorrected text is not delivered.
            ///
            /// Keys pressed on a hardware keyboard while an IME is composing are not
            /// delivered. On the on-screen keyboard the characters and Backspace are, but
            /// not the key that confirms the composition.
            pub fn on_key_down(
                &self,
                f: impl FnMut(&naui_core::KeyEvent) -> naui_core::EventResponse + 'static,
            ) {
                let view = <$t as crate::widgets::Widget>::native_view(self);
                crate::keys::set_view_handler(&view, f);
            }
        }
    };
}

pub(crate) use impl_key_down;
