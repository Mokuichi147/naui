//! Popovers (WinUI 3's native `Flyout`).
//!
//! The content widget becomes the `Flyout`'s `Content`, and [`Popover::open`] shows
//! it with `ShowAt` against the widget's element. The presenter's look, light
//! dismiss (a click outside, Esc) and moving to another side when there is no room
//! are all `Flyout`'s own. naui only chooses the `Placement`.
//!
//! Closing a `Flyout` is asynchronous: `Hide` (or `ShowAt` against another element)
//! clears `IsOpen` on the spot, but `Closed` arrives only after the close finishes.
//! A `ShowAt` in between is queued by `Flyout` and runs after `Closed`, and a later
//! `Hide` does not cancel it. So naui never calls `ShowAt` while the flyout is shown
//! or closing. Moving it (another widget, another side) hides it and shows it again
//! on the turn of the loop after `Closed`. Inside `Closed` (including `on_close`),
//! `ShowAt` against the same element is ignored, so an `open` from there waits for
//! that turn as well.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use naui_core::{LayoutDirection, PopoverPosition, Result};
use naui_winui3::Microsoft::UI::Dispatching::{DispatcherQueue, DispatcherQueueHandler};
use naui_winui3::Microsoft::UI::Xaml::Controls::Flyout;
use naui_winui3::Microsoft::UI::Xaml::Controls::Primitives::FlyoutPlacementMode;
use naui_winui3::Microsoft::UI::Xaml::Media::VisualTreeHelper;
use naui_winui3::Microsoft::UI::Xaml::{DependencyObject, FrameworkElement, UIElement};
use windows::Foundation::EventHandler;
use windows_core::{IInspectable, Interface, Weak};

use crate::list::ActivationHandler;
use crate::to_error;
use crate::ui_thread::UiThreadCell;
use crate::widgets::Widget;

struct PopoverInner {
    flyout: Flyout,
    /// The content's handle. Kept alive along with its callbacks.
    child: RefCell<Option<Box<dyn Widget>>>,
    /// The widget it is shown beside. Held while open so it can be shown there again
    /// when the position changes.
    anchor: RefCell<Option<Box<dyn Widget>>>,
    position: Cell<PopoverPosition>,
    /// Whether it is open as far as naui knows. Cleared by `close` before `Hide`, so
    /// the `Closed` that follows is not passed on.
    open: Cell<bool>,
    /// Whether `ShowAt` has been called and its `Closed` has not arrived yet (the
    /// flyout is shown or still closing).
    shown: Cell<bool>,
    /// Set when it was hidden only to be shown again (beside another widget, or on
    /// another side). The `Closed` that follows shows it again instead of notifying.
    reshow: Cell<bool>,
    /// Set between that `Closed` and the next turn of the loop, where it is shown
    /// again. The flyout is already closed, so `Hide` would do nothing.
    queued: Cell<bool>,
    /// Set while the `Closed` handler runs, including `on_close`. `ShowAt` against
    /// the same element is ignored there, so showing waits for the next turn.
    in_closed: Cell<bool>,
    on_close: ActivationHandler,
    /// The `FlyoutPresenter` whose focus is watched. `Flyout` creates it when it is first
    /// shown, and uses it again afterwards.
    presenter: RefCell<Option<Weak<UIElement>>>,
}

impl PopoverInner {
    /// Lets the widgets inside get `on_focus_change`. Called on `Opened`: there is no
    /// presenter yet on `Opening`.
    fn watch_focus(&self) {
        let content = self.flyout.Content().and_then(|content| content.cast());
        let Some(presenter) = content.ok().and_then(presenter_of) else {
            return;
        };
        let current = self.presenter.borrow().as_ref().and_then(Weak::upgrade);
        if !current.is_some_and(|current| crate::keys::same(&current, &presenter)) {
            if crate::focus::watch_popup(&presenter).is_err() {
                return;
            }
            *self.presenter.borrow_mut() = presenter.downgrade().ok();
        }
        crate::focus::popup_opened(&presenter);
    }

    /// Reports that the focus is no longer in it.
    fn focus_left(&self) {
        let presenter = self.presenter.borrow().as_ref().and_then(Weak::upgrade);
        if let Some(presenter) = presenter {
            crate::focus::popup_closed(&presenter);
        }
    }

    /// Shows it beside `anchor` with `ShowAt`. Only while it is neither shown nor
    /// closing. Gives up being open when that is not possible.
    fn show(&self) {
        let target = self
            .anchor
            .borrow()
            .as_ref()
            .and_then(|anchor| anchor.native_element().cast::<FrameworkElement>().ok());
        let shown = target.is_some_and(|target| {
            target.IsLoaded().unwrap_or(false) && self.flyout.ShowAt(&target).is_ok()
        });
        self.shown.set(shown);
        if !shown {
            self.open.set(false);
            self.anchor.borrow_mut().take();
        }
    }

    /// Shows it beside `anchor` on the next turn of the loop. Until then it counts
    /// as closing.
    fn show_later(self: &Rc<Self>) {
        let queued = DispatcherQueue::GetForCurrentThread().is_ok_and(|queue| {
            let state = UiThreadCell::new(Rc::downgrade(self));
            queue
                .TryEnqueue(&DispatcherQueueHandler::new(move || {
                    let inner = state.try_with_mut(|weak| weak.upgrade()).flatten();
                    if let Some(inner) = inner {
                        inner.queued.set(false);
                        inner.shown.set(false);
                        inner.reshow.set(false);
                        if inner.open.get() {
                            inner.show();
                        }
                    }
                    Ok(())
                }))
                .is_ok()
        });
        self.queued.set(queued);
        self.shown.set(queued);
        if !queued {
            self.show();
        }
    }

    /// Hides it and shows it again beside `anchor` once `Closed` arrives.
    fn show_again(&self) {
        // 出し直しを待っているなら、その時に今の `anchor` で出る。
        if self.queued.get() {
            return;
        }
        self.reshow.set(true);
        // 閉じかけているなら `Hide` は何もせず、すでに来る予定の `Closed` を待つ。
        let _ = self.flyout.Hide();
    }
}

/// A panel shown beside a widget (`Flyout`).
///
/// It is not a widget laid out on screen, so it is not a [`Widget`]. [`crate::Ui`]
/// holds the popovers it creates, so dropping the return value does not stop
/// notifications.
#[derive(Clone)]
pub struct Popover(Rc<PopoverInner>);

impl Popover {
    pub(crate) fn new() -> Result<Self> {
        let flyout = Flyout::new().map_err(|e| to_error("create the Flyout", e))?;
        let this = Self(Rc::new(PopoverInner {
            flyout,
            child: RefCell::new(None),
            anchor: RefCell::new(None),
            position: Cell::new(PopoverPosition::default()),
            open: Cell::new(false),
            shown: Cell::new(false),
            reshow: Cell::new(false),
            queued: Cell::new(false),
            in_closed: Cell::new(false),
            on_close: ActivationHandler::new(),
            presenter: RefCell::new(None),
        }));
        this.apply_placement();

        let state = UiThreadCell::new(Rc::downgrade(&this.0));
        let opened = EventHandler::<IInspectable>::new(move |_, _| {
            let inner = state.try_with_mut(|weak| weak.upgrade()).flatten();
            if let Some(inner) = inner {
                inner.watch_focus();
            }
            Ok(())
        });
        this.0
            .flyout
            .Opened(&opened)
            .map_err(|e| to_error("subscribe to the Flyout opening", e))?;

        let state = UiThreadCell::new(Rc::downgrade(&this.0));
        let closed = EventHandler::<IInspectable>::new(move |_, _| {
            let inner = state.try_with_mut(|weak| weak.upgrade()).flatten();
            if let Some(inner) = inner {
                inner.focus_left();
                inner.in_closed.set(true);
                Self::closed(&inner);
                inner.in_closed.set(false);
            }
            Ok(())
        });
        this.0
            .flyout
            .Closed(&closed)
            .map_err(|e| to_error("subscribe to the Flyout closing", e))?;
        Ok(this)
    }

    /// Handles `Closed`: shows it again when it was hidden only to move, otherwise
    /// notifies `on_close` unless the app closed it.
    fn closed(inner: &Rc<PopoverInner>) {
        let reshow = inner.reshow.replace(false);
        // `close` が先に下ろしていれば、アプリが閉じたので知らせない。
        if !inner.open.get() {
            inner.shown.set(false);
            return;
        }
        // 移すために隠しただけなら、閉じ終えたあとで新しい場所に出し直す。
        if reshow {
            inner.show_later();
            return;
        }
        inner.shown.set(false);
        inner.open.set(false);
        inner.anchor.borrow_mut().take();
        // ここで `open` されても、`in_closed` を見て次の周回で出す。
        inner.on_close.emit();
    }

    /// The content. Each call replaces it.
    ///
    /// A child still in another container is refused, and the current content stays.
    pub fn set_child(&self, child: &dyn Widget) {
        let element = child.native_element();
        let current = self
            .0
            .child
            .borrow()
            .as_ref()
            .map(|child| child.native_element());
        // 前の中身を外す前に断る。
        if crate::layout::refuses(&element, current.as_ref()) {
            return;
        }
        if self.0.flyout.SetContent(None).is_err() {
            return;
        }
        if self.0.flyout.SetContent(&element).is_ok() {
            // `Flyout` の中身は開いている間しかネイティブの親を持たない。ほかの
            // コンテナが取らないよう、置いた場所を覚える。
            crate::layout::note_place(&element, crate::layout::Place::flyout(&self.0.flyout));
            *self.0.child.borrow_mut() = Some(child.boxed_clone());
        } else if let Some(current) = current {
            // 入れられなかったときは前の中身へ戻す。
            let _ = self.0.flyout.SetContent(&current);
        }
    }

    /// The side it prefers to appear on. Bottom by default.
    pub fn set_position(&self, position: PopoverPosition) {
        if self.0.position.replace(position) == position {
            return;
        }
        self.apply_placement();
        // `Placement` は次に出すときに効くので、出ている間は同じ場所で出し直す。
        if self.0.open.get() && self.0.shown.get() {
            self.0.show_again();
        }
    }

    pub fn position(&self) -> PopoverPosition {
        self.0.position.get()
    }

    fn apply_placement(&self) {
        let _ = self.0.flyout.SetPlacement(placement_mode(
            self.0.position.get(),
            crate::direction::layout_direction(),
        ));
    }

    /// Shows it beside `widget`. If it is already open, it moves to `widget`.
    ///
    /// Does nothing while `widget` is not in a shown window (`ShowAt` needs an element
    /// in the visual tree).
    pub fn open(&self, widget: &dyn Widget) {
        let Ok(target) = widget.native_element().cast::<FrameworkElement>() else {
            return;
        };
        if !target.IsLoaded().unwrap_or(false) {
            return;
        }
        // 同じウィジェットの横にもう出ているなら、そのままでよい。
        let in_place = self.0.open.get()
            && !self.0.reshow.get()
            && self.0.flyout.IsOpen().unwrap_or(false)
            && self.0.flyout.Target().ok().as_ref() == Some(&target);
        self.0.open.set(true);
        *self.0.anchor.borrow_mut() = Some(widget.boxed_clone());
        if in_place {
            return;
        }
        if self.0.shown.get() {
            self.0.show_again();
        } else if self.0.in_closed.get() {
            // `on_close` の中など。WinUI はまだ出ているつもりで `ShowAt` を無視する。
            self.0.show_later();
        } else {
            self.0.show();
        }
    }

    /// Closes it. `on_close` is not called. Does nothing if it is not open.
    pub fn close(&self) {
        if !self.0.open.replace(false) {
            return;
        }
        self.0.anchor.borrow_mut().take();
        self.0.reshow.set(false);
        let _ = self.0.flyout.Hide();
    }

    /// Whether it is open.
    pub fn is_open(&self) -> bool {
        self.0.open.get()
    }

    /// Called when the user closes it (a click outside, Esc).
    ///
    /// Not called when it is closed with [`close`](Self::close). Setting it again
    /// replaces the previous closure.
    pub fn on_close(&self, f: impl FnMut() + 'static) {
        self.0.on_close.set(f);
    }

    /// Closes it the way a click outside does, notifying `on_close` (for tests and
    /// automation).
    pub fn dismiss(&self) {
        if !self.0.open.get() {
            return;
        }
        // 出し直しを待っている間はもう閉じているので、`Closed` は来ない。ここで閉じる。
        if self.0.queued.get() {
            self.0.open.set(false);
            self.0.anchor.borrow_mut().take();
            self.0.on_close.emit();
            return;
        }
        self.0.reshow.set(false);
        let _ = self.0.flyout.Hide();
    }

    /// The `Flyout` itself. Public as a backend-specific escape hatch.
    pub fn native_flyout(&self) -> Flyout {
        self.0.flyout.clone()
    }
}

/// The `FlyoutPresenter` around a shown flyout's `content`.
fn presenter_of(content: DependencyObject) -> Option<UIElement> {
    let mut current = VisualTreeHelper::GetParent(&content).ok()?;
    loop {
        let class = current.cast::<IInspectable>().ok()?.GetRuntimeClassName();
        if class.is_ok_and(|class| class == "Microsoft.UI.Xaml.Controls.FlyoutPresenter") {
            return current.cast().ok();
        }
        current = VisualTreeHelper::GetParent(&current).ok()?;
    }
}

/// The `Placement` for `position`. `PopoverPosition::Left` and `Right` name the
/// physical sides, as on the other platforms, but `Flyout` reads its `Left` and
/// `Right` in the target's `FlowDirection` (in a right-to-left layout `Left`
/// shows it on the right), so they are swapped there.
fn placement_mode(position: PopoverPosition, direction: LayoutDirection) -> FlyoutPlacementMode {
    let rtl = direction.is_rtl();
    match position {
        PopoverPosition::Top => FlyoutPlacementMode::Top,
        PopoverPosition::Bottom => FlyoutPlacementMode::Bottom,
        PopoverPosition::Left if rtl => FlyoutPlacementMode::Right,
        PopoverPosition::Left => FlyoutPlacementMode::Left,
        PopoverPosition::Right if rtl => FlyoutPlacementMode::Left,
        PopoverPosition::Right => FlyoutPlacementMode::Right,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn left_and_right_stay_on_the_physical_sides() {
        use LayoutDirection::{Ltr, Rtl};
        use PopoverPosition::{Bottom, Left, Right, Top};
        assert_eq!(placement_mode(Left, Ltr), FlyoutPlacementMode::Left);
        assert_eq!(placement_mode(Right, Ltr), FlyoutPlacementMode::Right);
        assert_eq!(placement_mode(Left, Rtl), FlyoutPlacementMode::Right);
        assert_eq!(placement_mode(Right, Rtl), FlyoutPlacementMode::Left);
        assert_eq!(placement_mode(Top, Rtl), FlyoutPlacementMode::Top);
        assert_eq!(placement_mode(Bottom, Rtl), FlyoutPlacementMode::Bottom);
    }
}
