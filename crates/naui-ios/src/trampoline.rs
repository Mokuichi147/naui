//! Relays UIKit target/action to Rust closures, and the closures themselves.

use std::cell::RefCell;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_ui_kit::{UIControl, UIControlEvents, UIGestureRecognizer};

/// A place for a closure notified with a value.
///
/// The closure is taken out only for the duration of the call, so that touching the
/// same control from inside it, or setting another closure, does not double-borrow.
pub(crate) struct Handler<F: ?Sized>(RefCell<Option<Box<F>>>);

impl<F: ?Sized> Default for Handler<F> {
    fn default() -> Self {
        Self(RefCell::new(None))
    }
}

impl<F: ?Sized> Handler<F> {
    pub(crate) fn put(&self, f: Box<F>) {
        *self.0.borrow_mut() = Some(f);
    }

    pub(crate) fn is_set(&self) -> bool {
        self.0.borrow().is_some()
    }

    /// Runs `call` with the closure, if there is one.
    pub(crate) fn with<R>(&self, call: impl FnOnce(&mut F) -> R) -> Option<R> {
        let mut f = self.0.borrow_mut().take()?;
        let result = call(&mut f);
        // 呼び出し中に差し替えられていたら、新しいほうを残す。
        self.0.borrow_mut().get_or_insert(f);
        Some(result)
    }
}

/// Notified with a value.
pub(crate) type ValueHandler<T> = Handler<dyn FnMut(T)>;
/// Notified with nothing.
pub(crate) type EventHandler = Handler<dyn FnMut()>;
/// Notified with text.
pub(crate) type TextHandler = Handler<dyn FnMut(&str)>;

impl<T> Handler<dyn FnMut(T)> {
    pub(crate) fn emit(&self, value: T) {
        self.with(|f| f(value));
    }
}

impl Handler<dyn FnMut()> {
    pub(crate) fn fire(&self) {
        self.with(|f| f());
    }
}

impl Handler<dyn FnMut(&str)> {
    pub(crate) fn emit_text(&self, text: &str) {
        self.with(|f| f(text));
    }
}

define_class!(
    /// The target of a control's actions. A control does not keep its target alive,
    /// so the widget's handle holds it.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "NauiActionTarget"]
    #[ivars = EventHandler]
    pub(crate) struct ActionTarget;

    unsafe impl NSObjectProtocol for ActionTarget {}

    impl ActionTarget {
        #[unsafe(method(invoke:))]
        fn invoke(&self, _sender: Option<&AnyObject>) {
            self.ivars().fire();
        }
    }
);

impl ActionTarget {
    pub(crate) fn new(mtm: MainThreadMarker, f: impl FnMut() + 'static) -> Retained<Self> {
        let handler = EventHandler::default();
        handler.put(Box::new(f));
        let this = Self::alloc(mtm).set_ivars(handler);
        unsafe { msg_send![super(this), init] }
    }

    /// Runs `f` on the control's events, for as long as the returned target is held.
    pub(crate) fn on_control(
        control: &UIControl,
        events: UIControlEvents,
        f: impl FnMut() + 'static,
    ) -> Retained<Self> {
        let target = Self::new(MainThreadMarker::from(control), f);
        // SAFETY: `invoke:` は送り手を 1 つ受け取るアクション。
        unsafe { control.addTarget_action_forControlEvents(Some(&target), sel!(invoke:), events) };
        target
    }

    /// Adds itself to a gesture recognizer.
    pub(crate) fn watch(&self, gesture: &UIGestureRecognizer) {
        // SAFETY: 上と同じ。
        unsafe { gesture.addTarget_action(self, sel!(invoke:)) };
    }
}
