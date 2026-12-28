//! `on_focus_change` (text-input widgets).
//!
//! One `GotFocus` is attached to the window's root. `GotFocus` is a bubbling routed
//! event, so it reaches the root whichever element gains focus. Walking up the
//! parents from its source (`OriginalSource`), the first registered widget found
//! becomes that window's focus owner ([`FocusOwner`]). Notifications go out only
//! when the owner changes, so moving within a widget, such as into the input field
//! inside a `NumberBox`, does not notify.
//!
//! WinUI does not change the focused element when the window becomes inactive, so
//! nothing is notified then (the same as the other platforms).
//!
//! A `ContentDialog` or a `Flyout` is a popup: it hangs off the XAML root, not the
//! window's content, so its `GotFocus` does not reach the window's root. Each popup
//! naui puts widgets in gets a `GotFocus` of its own ([`watch_popup`]), which reports to
//! the watcher of the window it is shown over (the one with the same `XamlRoot`). The
//! window keeps one owner, so opening a sheet tells the field below `false`. When a
//! popup goes away and focus does not come back to anything, [`popup_closed`] tells the
//! field that was in it. A popup's subscription holds neither the popup nor a watcher.
//!
//! The registry holds elements and weak references to the handlers. The handler
//! itself is held by the widget ([`Focus`]), and the table entry is removed when the
//! widget is freed. If the table held handlers strongly, a discarded field's handler
//! and the state it captures would stay until the next registration. It has the
//! same lifetime as the widget's other handlers, so on the shutdown path too it is
//! released together with the widget tree.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak as RcWeak};
use std::sync::Arc;

use naui_core::{FocusHandler, FocusOwner};
use naui_winui3::Microsoft::UI::Xaml::Controls::Control;
use naui_winui3::Microsoft::UI::Xaml::Media::VisualTreeHelper;
use naui_winui3::Microsoft::UI::Xaml::{
    DependencyObject, FocusState, RoutedEventArgs, RoutedEventHandler, UIElement,
};
use windows_core::{Interface, Weak};

use crate::keys::{focused_within, same};
use crate::ui_thread::{Registry, UiThreadCell};

/// The watcher for one window: its root and the popups shown over it.
struct Tracker {
    root: Weak<UIElement>,
    owner: FocusOwner,
    /// The element that last gained focus. Used, when a handler is set, to check whether
    /// focus is already inside it.
    focused: RefCell<Option<Weak<DependencyObject>>>,
    /// The popup that element is in. `None` while focus is under the root.
    popup: RefCell<Option<Weak<UIElement>>>,
}

impl Tracker {
    /// Records that focus moved to `source`, inside `popup` or under the root, and
    /// notifies.
    fn moved(&self, source: Option<DependencyObject>, popup: Option<&UIElement>) {
        *self.focused.borrow_mut() = source.as_ref().and_then(|s| s.downgrade().ok());
        *self.popup.borrow_mut() = popup.and_then(|popup| popup.downgrade().ok());
        // 通知の中で要素を操作してもよいよう、借用の外で知らせる。
        self.owner.move_to(owner_of(source));
    }

    /// Whether the last element to gain focus is in `popup`.
    fn is_in(&self, popup: &UIElement) -> bool {
        let current = self.popup.borrow().as_ref().and_then(Weak::upgrade);
        current.is_some_and(|current| same(&current, popup))
    }

    /// Whether the last control to gain focus no longer has it.
    fn has_lost_focus(&self) -> bool {
        let focused = self.focused.borrow().as_ref().and_then(Weak::upgrade);
        focused
            .and_then(|focused| focused.cast::<Control>().ok())
            .is_some_and(|control| control.FocusState() == Ok(FocusState::Unfocused))
    }
}

type Entries = Registry<(Weak<UIElement>, RcWeak<FocusHandler>)>;

thread_local! {
    static WIDGETS: Entries = const { Registry::new() };
    /// The live watchers. The watchers themselves are held by the root's subscription.
    static TRACKERS: RefCell<Vec<RcWeak<Tracker>>> = const { RefCell::new(Vec::new()) };
}

/// The handler held by a widget.
#[derive(Default)]
pub(crate) struct Focus {
    handler: Rc<FocusHandler>,
    registered: Cell<bool>,
}

impl Focus {
    /// Sets the handler. Each call replaces it.
    pub(crate) fn set(&self, element: &UIElement, f: impl FnMut(bool) + 'static) {
        self.handler.set(f);
        if self.registered.get() {
            return;
        }
        let Ok(weak) = element.downgrade() else {
            return;
        };
        self.registered.set(true);
        WIDGETS.with(|entries| {
            entries
                .borrow_mut()
                .push((weak, Rc::downgrade(&self.handler)))
        });
        adopt_current_focus(&self.handler);
    }
}

impl Drop for Focus {
    fn drop(&mut self) {
        if !self.registered.get() {
            return;
        }
        // 外す項目は弱参照だけなので、捨てても表を触り直すことはない。
        // スレッドの後始末で表が先に消えていれば、外すものも無い。
        let _ = WIDGETS.try_with(|entries| {
            entries
                .borrow_mut()
                .retain(|(_, handler)| !std::ptr::eq(handler.as_ptr(), Rc::as_ptr(&self.handler)))
        });
    }
}

/// The watchers still alive, oldest first. None once the thread is being torn down.
fn live_trackers() -> Vec<Rc<Tracker>> {
    let live = TRACKERS.try_with(|trackers| {
        let mut trackers = trackers.borrow_mut();
        trackers.retain(|weak| weak.strong_count() > 0);
        trackers.iter().filter_map(RcWeak::upgrade).collect()
    });
    live.unwrap_or_default()
}

/// The watcher of the window `popup` is shown over.
fn tracker_over(popup: &UIElement) -> Option<Rc<Tracker>> {
    let shown_over = popup.XamlRoot().ok()?;
    // 根を作り直した直後は前の見張りが残っていることがあるので、新しいほうから探す。
    live_trackers().into_iter().rev().find(|tracker| {
        let root = tracker.root.upgrade();
        root.and_then(|root| root.XamlRoot().ok())
            .is_some_and(|root| same(&root, &shown_over))
    })
}

/// If focus is already inside a newly registered widget, records it as the owner
/// without notifying (such as focus moving to the first field when the window is
/// shown). Otherwise the `false` for leaving later would never arrive.
fn adopt_current_focus(handler: &Rc<FocusHandler>) {
    for tracker in live_trackers() {
        let focused = tracker.focused.borrow().as_ref().and_then(Weak::upgrade);
        if owner_of(focused).is_some_and(|owner| Rc::ptr_eq(&owner, handler)) {
            tracker.owner.reset(Some(handler.clone()));
        }
    }
}

/// Releases every handler. Called on the shutdown path, before XAML's cleanup.
///
/// The handlers themselves are held by the widgets, but the owners remembered by the
/// watchers also hold handlers, so they are removed. The weak references to elements
/// remaining in the table are discarded too.
pub(crate) fn release_handlers() {
    for tracker in live_trackers() {
        tracker.owner.reset(None);
    }
    // 借用の外で捨てる。
    drop(WIDGETS.with(Registry::take));
}

fn lookup(object: &DependencyObject) -> Option<Rc<FocusHandler>> {
    WIDGETS.with(|entries| {
        entries
            .borrow()
            .iter()
            .find(|(weak, _)| weak.upgrade().is_some_and(|other| same(&other, object)))
            .and_then(|(_, handler)| handler.upgrade())
    })
}

/// The registered widget containing `object`.
fn owner_of(object: Option<DependencyObject>) -> Option<Rc<FocusHandler>> {
    let mut current = object;
    while let Some(object) = current {
        if let Some(handler) = lookup(&object) {
            return Some(handler);
        }
        current = VisualTreeHelper::GetParent(&object).ok();
    }
    None
}

/// Attaches the focus watcher to a window root. Called every time the root is
/// recreated.
pub(crate) fn install(root: &UIElement) -> windows_core::Result<()> {
    let tracker = Rc::new(Tracker {
        root: root.downgrade()?,
        owner: FocusOwner::default(),
        focused: RefCell::default(),
        popup: RefCell::default(),
    });
    TRACKERS.with(|trackers| trackers.borrow_mut().push(Rc::downgrade(&tracker)));
    let tracker = Arc::new(UiThreadCell::new(tracker));
    let handler = RoutedEventHandler::new(move |_, args| {
        let Some(tracker) = tracker.try_with_mut(|tracker| tracker.clone()) else {
            return Ok(());
        };
        tracker.moved(source_of(args.as_ref()), None);
        Ok(())
    });
    root.GotFocus(&handler)?;
    Ok(())
}

/// The element that gained focus.
fn source_of(args: Option<&RoutedEventArgs>) -> Option<DependencyObject> {
    args?.OriginalSource().ok()?.cast().ok()
}

/// Attaches the focus watcher to a popup's topmost element. Called once per element; it
/// stays attached while the popup is closed.
pub(crate) fn watch_popup(popup: &UIElement) -> windows_core::Result<()> {
    // ポップアップは送り手として届く (閉包に持たせると循環になる)。
    let handler = RoutedEventHandler::new(|sender, args| {
        let popup = sender
            .as_ref()
            .and_then(|sender| sender.cast::<UIElement>().ok());
        if let Some(popup) = popup {
            if let Some(tracker) = tracker_over(&popup) {
                tracker.moved(source_of(args.as_ref()), Some(&popup));
            }
        }
        Ok(())
    });
    popup.GotFocus(&handler)?;
    Ok(())
}

/// Reports that `popup`, already watched, was shown, for what its `GotFocus` does not
/// tell. A `Flyout` moves focus in before anything can be attached to it the first time.
/// With nothing inside that takes focus, it still takes focus away from the field below,
/// and no `GotFocus` comes at all.
pub(crate) fn popup_opened(popup: &UIElement) {
    let Some(tracker) = tracker_over(popup) else {
        return;
    };
    if tracker.is_in(popup) {
        return;
    }
    let inside = popup.cast().ok().as_ref().and_then(focused_within);
    if inside.is_some() || tracker.has_lost_focus() {
        tracker.moved(inside, Some(popup));
    }
}

/// Reports that `popup` went away. If focus was in it and has not moved on, nothing has
/// focus now.
pub(crate) fn popup_closed(popup: &UIElement) {
    for tracker in live_trackers() {
        if tracker.is_in(popup) {
            tracker.moved(None, None);
        }
    }
}

/// Adds `on_focus_change` to text-input widgets. The `Inner` must hold a
/// `focus: Focus`.
macro_rules! impl_focus_change {
    ($t:ty) => {
        impl $t {
            /// Notified when focus enters (`true`) and leaves (`false`).
            ///
            /// Called only when focus moves within the window, including the sheets, dialogs
            /// and popovers shown over it. Not called when the window itself becomes
            /// inactive.
            pub fn on_focus_change(&self, f: impl FnMut(bool) + 'static) {
                let element = <$t as crate::widgets::Widget>::native_element(self);
                self.0.focus.set(&element, f);
            }
        }
    };
}

pub(crate) use impl_focus_change;
