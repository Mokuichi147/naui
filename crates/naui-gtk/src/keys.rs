//! `on_key_down` and `on_shortcut` (widgets and `Window`).
//!
//! Each window gets one capture-phase `GtkEventControllerKey`, which receives keys
//! before they reach the field (and the IME). It walks up the parents from the
//! focused widget, collects the widgets that have an `on_key_down` or shortcuts,
//! and delivers the key in naui's order ([`naui_core::deliver_key`]): the innermost
//! `on_key_down`, the widgets' shortcuts from the inside out, the window's
//! `on_key_down`, then the window's shortcuts. With `Handled`, propagation stops, so
//! the key does not reach the field either.
//!
//! The menu bar's accelerators are the `GtkApplication`'s, which GTK handles in a
//! capture-phase `GtkShortcutController` the window adds when it is created. A
//! widget's controllers run newest first, so naui's controller, added after it,
//! comes before the menu bar. Shortcuts are not given to GTK as
//! `GtkShortcutController`s for the same reason: one on a widget would run after the
//! window's capture phase, so the menu bar would come first.
//!
//! `Dialog` and `Sheet` open in an `AdwDialog` inside the window. Keys pressed in
//! one reach the widgets in it but not the window, as on the other platforms, where
//! those are windows of their own. Libadwaita does not pass those keys through the
//! window's capture phase, so each `AdwDialog` gets a receiver of its own.
//!
//! A `Popover` is the same: its `GtkPopover` closes on a click outside (`autohide`)
//! by holding GTK's grab, and GTK propagates keys only from the widget holding it
//! down, so the window's capture phase never sees them. It gets a receiver too, and
//! its keys reach neither the widget it points at nor the window, as on Windows and
//! macOS.
//!
//! A key belongs to the innermost of these around the focus ([`host_of`]), and only
//! that one's receiver delivers it. So a key passing several receivers (if another
//! version of the libraries let it through) is still delivered once.
//!
//! Modifier keys pressed on their own are not delivered (the same as macOS).
//!
//! Keys during composition belong to the IME and are not delivered. GTK4 has no way
//! to ask whether composition is in progress, so `preedit-changed` on `GtkText` /
//! `GtkTextView` is watched and remembered.
//!
//! The registry holds widgets by weak reference. When a widget is freed, its
//! handlers are removed from the table too.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use gtk::gdk;
use gtk::glib;
use gtk::glib::translate::IntoGlib;
use gtk::prelude::*;
use naui_core::{
    EventResponse, Key, KeyEvent, KeyHandler, KeyTarget, Modifiers, Shortcut, ShortcutHandlers,
};

type Entries<H> = RefCell<Vec<(glib::WeakRef<gtk::Widget>, Rc<H>)>>;

thread_local! {
    static WIDGETS: Entries<KeyHandler> = const { RefCell::new(Vec::new()) };
    static WINDOWS: Entries<KeyHandler> = const { RefCell::new(Vec::new()) };
    static WIDGET_SHORTCUTS: Entries<ShortcutHandlers> = const { RefCell::new(Vec::new()) };
    static WINDOW_SHORTCUTS: Entries<ShortcutHandlers> = const { RefCell::new(Vec::new()) };
    /// The text inputs whose `preedit-changed` is already subscribed.
    static WATCHED: RefCell<Vec<glib::WeakRef<gtk::Widget>>> = const { RefCell::new(Vec::new()) };
    /// The text inputs currently composing.
    static COMPOSING: RefCell<Vec<glib::WeakRef<gtk::Widget>>> = const { RefCell::new(Vec::new()) };
    /// The keys (hardware codes) held down, to tell repeats. Shared by the receivers,
    /// because a key that opens or closes a popover or a dialog is pressed in one and
    /// released in another.
    static PRESSED: RefCell<HashSet<u32>> = RefCell::new(HashSet::new());
}

/// Sets the handler on the widget. Each call replaces it.
pub(crate) fn set_widget_handler(
    widget: &gtk::Widget,
    f: impl FnMut(&KeyEvent) -> EventResponse + 'static,
) {
    WIDGETS.with(|entries| handler_for(&mut entries.borrow_mut(), widget).set(f));
}

/// Sets the handler on the window. Each call replaces it.
pub(crate) fn set_window_handler(
    window: &gtk::Widget,
    f: impl FnMut(&KeyEvent) -> EventResponse + 'static,
) {
    WINDOWS.with(|entries| handler_for(&mut entries.borrow_mut(), window).set(f));
}

/// Gives the widget a shortcut, replacing the closure it had.
pub(crate) fn set_widget_shortcut(
    widget: &gtk::Widget,
    shortcut: Shortcut,
    f: impl FnMut() + 'static,
) {
    WIDGET_SHORTCUTS
        .with(|entries| handler_for(&mut entries.borrow_mut(), widget).set(shortcut, f));
}

/// Removes a shortcut from the widget.
pub(crate) fn remove_widget_shortcut(widget: &gtk::Widget, shortcut: Shortcut) {
    if let Some(handlers) = lookup(&WIDGET_SHORTCUTS, widget) {
        handlers.remove(shortcut);
    }
}

/// Gives the window a shortcut, replacing the closure it had.
pub(crate) fn set_window_shortcut(
    window: &gtk::Widget,
    shortcut: Shortcut,
    f: impl FnMut() + 'static,
) {
    WINDOW_SHORTCUTS
        .with(|entries| handler_for(&mut entries.borrow_mut(), window).set(shortcut, f));
}

/// Removes a shortcut from the window.
pub(crate) fn remove_window_shortcut(window: &gtk::Widget, shortcut: Shortcut) {
    if let Some(handlers) = lookup(&WINDOW_SHORTCUTS, window) {
        handlers.remove(shortcut);
    }
}

fn handler_for<H: Default>(
    entries: &mut Vec<(glib::WeakRef<gtk::Widget>, Rc<H>)>,
    widget: &gtk::Widget,
) -> Rc<H> {
    entries.retain(|(weak, _)| weak.upgrade().is_some());
    if let Some((_, handler)) = entries
        .iter()
        .find(|(weak, _)| weak.upgrade().as_ref() == Some(widget))
    {
        return handler.clone();
    }
    let handler = Rc::new(H::default());
    entries.push((widget.downgrade(), handler.clone()));
    handler
}

fn lookup<H>(
    entries: &'static std::thread::LocalKey<Entries<H>>,
    widget: &gtk::Widget,
) -> Option<Rc<H>> {
    entries.with(|entries| {
        entries
            .borrow()
            .iter()
            .find(|(weak, _)| weak.upgrade().as_ref() == Some(widget))
            .map(|(_, handler)| handler.clone())
    })
}

/// What `widget` has for keys: its `on_key_down` and its shortcuts (if any are
/// given).
fn target_of(
    key_downs: &'static std::thread::LocalKey<Entries<KeyHandler>>,
    shortcuts: &'static std::thread::LocalKey<Entries<ShortcutHandlers>>,
    widget: &gtk::Widget,
) -> KeyTarget {
    KeyTarget {
        key_down: lookup(key_downs, widget),
        shortcuts: lookup(shortcuts, widget).filter(|s| !s.is_empty()),
    }
}

/// Attaches the key receiver to a window. Called exactly once when the window is
/// created.
pub(crate) fn install(window: &impl IsA<gtk::Window>) {
    let window = window.as_ref();
    window.add_controller(receiver(window.upcast_ref()));
    // ほかのアプリへ移っている間に離したキーは、離したことが届かない。
    window.connect_is_active_notify(|_| PRESSED.with(|pressed| pressed.borrow_mut().clear()));
}

/// Attaches the key receiver to an `AdwDialog` (`Dialog` and `Sheet`). Called once
/// when the dialog is built.
///
/// Libadwaita (1.9 at least) does not pass keys typed in a dialog shown inside a
/// window through the window's capture phase, so the window's receiver never sees
/// them. The dialog's receiver delivers them to the widgets in it, not to the
/// window ([`dispatch`] stops at the dialog).
pub(crate) fn install_dialog(dialog: &impl IsA<adw::Dialog>) {
    let dialog = dialog.as_ref();
    dialog.add_controller(receiver(dialog.upcast_ref()));
}

/// Attaches the key receiver to a `Popover`'s `GtkPopover`. Called once when it is
/// created.
///
/// The window's receiver never sees the keys typed in it (see the module docs). This
/// one delivers them to the widgets in it, not to the window ([`dispatch`] stops at
/// the popover).
pub(crate) fn install_popover(popover: &gtk::Popover) {
    popover.add_controller(receiver(popover.upcast_ref()));
}

/// A capture-phase key controller for `host` (a window, an `AdwDialog` or a
/// `GtkPopover`), delivering the keys that belong to it through [`dispatch`].
fn receiver(host: &gtk::Widget) -> gtk::EventControllerKey {
    let host = host.downgrade();
    let controller = gtk::EventControllerKey::new();
    controller.set_propagation_phase(gtk::PropagationPhase::Capture);
    controller.connect_key_pressed(move |_, keyval, keycode, state| {
        let Some(host) = host.upgrade() else {
            return glib::Propagation::Proceed;
        };
        // 窓の根は、窓自身。
        let Some(window) = host.root().and_upcast::<gtk::Widget>() else {
            return glib::Propagation::Proceed;
        };
        if host_of(&window) != host {
            return glib::Propagation::Proceed;
        }
        // 押しっぱなしの繰り返しを見分けるため、押されているキーを覚える。
        let repeat = PRESSED.with(|pressed| !pressed.borrow_mut().insert(keycode));
        if is_modifier(keyval) {
            return glib::Propagation::Proceed;
        }
        let event = KeyEvent::new(key_of(keyval), modifiers_of(state)).repeat(repeat);
        match dispatch(&window, &event) {
            EventResponse::Handled => glib::Propagation::Stop,
            EventResponse::Continue => glib::Propagation::Proceed,
        }
    });
    controller.connect_key_released(|_, _, keycode, _| {
        PRESSED.with(|pressed| pressed.borrow_mut().remove(&keycode));
    });
    controller
}

/// What the keys pressed in `window` belong to: the innermost [host](is_host) around
/// the window's focus, or the window.
fn host_of(window: &gtk::Widget) -> gtk::Widget {
    let mut current = focus_of(window);
    while let Some(widget) = current {
        if is_host(&widget) {
            return widget;
        }
        current = widget.parent();
    }
    window.clone()
}

/// Whether `widget` keeps the keys pressed in it from the window: a `Dialog` or
/// `Sheet`, or a popover holding GTK's grab.
///
/// A popover without a grab, such as a list of suggestions, leaves the keys to the
/// window. So does one that has just closed, where the focus stays for a moment.
fn is_host(widget: &gtk::Widget) -> bool {
    widget.is::<adw::Dialog>()
        || widget
            .downcast_ref::<gtk::Popover>()
            .is_some_and(|popover| popover.is_autohide() && popover.is_visible())
}

fn focus_of(window: &gtk::Widget) -> Option<gtk::Widget> {
    window
        .downcast_ref::<gtk::Window>()
        .and_then(gtk::prelude::GtkWindowExt::focus)
}

/// Delivers `event` to the widgets around the window's focus and to the window, in
/// naui's order. Used for real keys and by `Window::send_key`.
pub(crate) fn dispatch(window: &gtk::Widget, event: &KeyEvent) -> EventResponse {
    let focus = focus_of(window);
    if let Some(focus) = &focus {
        watch_preedit(focus);
        if is_composing(focus) {
            return EventResponse::Continue;
        }
    }
    let mut widgets = Vec::new();
    let mut in_window = true;
    let mut current = focus;
    while let Some(widget) = current {
        if &widget == window {
            break;
        }
        let target = target_of(&WIDGETS, &WIDGET_SHORTCUTS, &widget);
        if !target.is_empty() {
            widgets.push(target);
        }
        // `Dialog`・`Sheet` は窓の中の `AdwDialog` に、`Popover` は指しているウィジェット
        // の子に出る。macOS と Windows では窓の外なので、その中のキーは外へ渡さない。
        if is_host(&widget) {
            in_window = false;
            break;
        }
        current = widget.parent();
    }
    let window = if in_window {
        target_of(&WINDOWS, &WINDOW_SHORTCUTS, window)
    } else {
        KeyTarget::default()
    };
    naui_core::deliver_key(event, &widgets, &window)
}

/// Remembers when composition starts and ends in a text input (`GtkText` /
/// `GtkTextView`).
///
/// Subscriptions are made as widgets receive focus, so the very key that starts
/// composition may still be delivered (if it arrives before the subscription).
fn watch_preedit(widget: &gtk::Widget) {
    let already = WATCHED.with(|watched| {
        let mut watched = watched.borrow_mut();
        watched.retain(|weak| weak.upgrade().is_some());
        if watched
            .iter()
            .any(|weak| weak.upgrade().as_ref() == Some(widget))
        {
            return true;
        }
        watched.push(widget.downgrade());
        false
    });
    if already {
        return;
    }
    let update = |widget: &gtk::Widget, preedit: &str| {
        COMPOSING.with(|composing| {
            let mut composing = composing.borrow_mut();
            composing.retain(|weak| weak.upgrade().is_some_and(|other| &other != widget));
            if !preedit.is_empty() {
                composing.push(widget.downgrade());
            }
        });
    };
    if let Some(text) = widget.downcast_ref::<gtk::Text>() {
        text.connect_preedit_changed(move |text, preedit| update(text.upcast_ref(), preedit));
    } else if let Some(view) = widget.downcast_ref::<gtk::TextView>() {
        view.connect_preedit_changed(move |view, preedit| update(view.upcast_ref(), preedit));
    }
}

fn is_composing(widget: &gtk::Widget) -> bool {
    COMPOSING.with(|composing| {
        composing
            .borrow()
            .iter()
            .any(|weak| weak.upgrade().as_ref() == Some(widget))
    })
}

/// The modifier keys in an event's state (keys, pointer and wheel alike).
pub(crate) fn modifiers_of(state: gdk::ModifierType) -> Modifiers {
    Modifiers {
        shift: state.contains(gdk::ModifierType::SHIFT_MASK),
        control: state.contains(gdk::ModifierType::CONTROL_MASK),
        alt: state.contains(gdk::ModifierType::ALT_MASK),
        meta: state.intersects(gdk::ModifierType::SUPER_MASK | gdk::ModifierType::META_MASK),
    }
}

/// ⇧, Ctrl, Alt, Meta, Super, Hyper (left and right) and AltGr.
fn is_modifier(keyval: gdk::Key) -> bool {
    use gdk::Key as K;
    matches!(
        keyval,
        K::Shift_L
            | K::Shift_R
            | K::Control_L
            | K::Control_R
            | K::Alt_L
            | K::Alt_R
            | K::Meta_L
            | K::Meta_R
            | K::Super_L
            | K::Super_R
            | K::Hyper_L
            | K::Hyper_R
            | K::ISO_Level3_Shift
    )
}

/// Maps a GDK key value to a naui key.
fn key_of(keyval: gdk::Key) -> Key {
    use gdk::Key as K;
    match keyval {
        K::Return | K::KP_Enter | K::ISO_Enter => Key::Enter,
        K::Escape => Key::Escape,
        K::Tab | K::ISO_Left_Tab | K::KP_Tab => Key::Tab,
        K::BackSpace => Key::Backspace,
        K::Delete | K::KP_Delete => Key::Delete,
        K::space | K::KP_Space => Key::Space,
        K::Up | K::KP_Up => Key::ArrowUp,
        K::Down | K::KP_Down => Key::ArrowDown,
        K::Left | K::KP_Left => Key::ArrowLeft,
        K::Right | K::KP_Right => Key::ArrowRight,
        K::Home | K::KP_Home => Key::Home,
        K::End | K::KP_End => Key::End,
        K::Page_Up | K::KP_Page_Up => Key::PageUp,
        K::Page_Down | K::KP_Page_Down => Key::PageDown,
        other => function_key(other)
            .or_else(|| other.to_unicode().map(Key::character))
            .unwrap_or(Key::Other),
    }
}

fn function_key(keyval: gdk::Key) -> Option<Key> {
    let first = gdk::Key::F1.into_glib();
    let value = keyval.into_glib();
    (first..first + 24)
        .contains(&value)
        .then(|| Key::F((value - first + 1) as u8))
}

/// Adds `on_key_down` to text-input widgets.
macro_rules! impl_key_down {
    ($t:ty) => {
        impl $t {
            /// Notified when a key is pressed. Returning `Handled` keeps the key from reaching
            /// the field and the window (so you can stop newlines or confirmation).
            ///
            /// Keys pressed while an IME is composing are not delivered.
            pub fn on_key_down(
                &self,
                f: impl FnMut(&naui_core::KeyEvent) -> naui_core::EventResponse + 'static,
            ) {
                let widget = <$t as crate::widgets::Widget>::native_widget(self);
                crate::keys::set_widget_handler(&widget, f);
            }
        }
    };
}

pub(crate) use impl_key_down;
