//! A panel shown beside a widget (`UIPopoverPresentationController`).
//!
//! UIKit turns a popover into a sheet where the screen is narrow unless told not to;
//! naui keeps it a popover on iPhone too, as [`Dialog`](crate::Dialog) and
//! [`Sheet`](crate::Sheet) are there for the rest.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use naui_core::{Padding, PopoverPosition};
use objc2::rc::Retained;
use objc2::runtime::{NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::NSObject;
use objc2_ui_kit::{
    UIAdaptivePresentationControllerDelegate, UIModalPresentationStyle, UIPopoverArrowDirection,
    UIPopoverPresentationControllerDelegate, UIPresentationController, UIResponder,
    UITraitCollection, UIView, UIViewController,
};

use crate::layout::Host;
use crate::trampoline::EventHandler;
use crate::widgets::Widget;

/// The margin around the content.
const PADDING: Padding = Padding::all(12.0);

/// The room left between the popover and the edges of the screen.
const SCREEN_MARGIN: f64 = 20.0;

struct PopoverInner {
    mtm: MainThreadMarker,
    controller: Retained<PopoverController>,
    content: Host,
    position: Cell<PopoverPosition>,
    /// The handle of the widget it is shown beside.
    anchor: RefCell<Option<Box<dyn Widget>>>,
    /// Whether it is open as far as naui knows: from the call that opens it until the
    /// call or the tap that closes it, whatever the animation is doing.
    open: Cell<bool>,
    /// Counted up each time it is opened or closed, so that a presentation still
    /// waiting for its turn knows it is no longer wanted.
    turn: Cell<u64>,
    on_close: EventHandler,
}

#[derive(Default)]
struct ControllerState {
    owner: RefCell<Weak<PopoverInner>>,
    /// The turn it last appeared in.
    appeared: Cell<u64>,
}

define_class!(
    /// The controller a popover presents, and the delegate of its presentation.
    #[unsafe(super(UIViewController, UIResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "NauiPopoverController"]
    #[ivars = ControllerState]
    struct PopoverController;

    unsafe impl NSObjectProtocol for PopoverController {}

    impl PopoverController {
        // 中身が育つと `layout::invalidate` がここまで届くので、大きさもここで追う。
        #[unsafe(method(viewDidLayoutSubviews))]
        fn view_did_layout_subviews(&self) {
            let _: () = unsafe { msg_send![super(self), viewDidLayoutSubviews] };
            let inner = self.ivars().owner.borrow().upgrade();
            if let Some(inner) = inner {
                inner.fit();
                inner.lay_out();
            }
        }

        #[unsafe(method(viewDidAppear:))]
        fn view_did_appear(&self, animated: bool) {
            let _: () = unsafe { msg_send![super(self), viewDidAppear: animated] };
            let inner = self.ivars().owner.borrow().upgrade();
            if let Some(inner) = inner {
                self.ivars().appeared.set(inner.turn.get());
            }
        }

        // 窓ごと片付けられたときは、閉じたという通知が来ない。
        #[unsafe(method(viewDidDisappear:))]
        fn view_did_disappear(&self, animated: bool) {
            let _: () = unsafe { msg_send![super(self), viewDidDisappear: animated] };
            let (weak, turn) = (self.ivars().owner.borrow().clone(), self.ivars().appeared.get());
            crate::main_thread::defer(self.mtm(), move || {
                if let Some(inner) = weak.upgrade() {
                    if inner.turn.get() == turn
                        && inner.controller.presentingViewController().is_none()
                    {
                        inner.forget();
                    }
                }
            });
        }
    }

    unsafe impl UIAdaptivePresentationControllerDelegate for PopoverController {
        // 幅の狭い画面でもシートにしない。
        #[unsafe(method(adaptivePresentationStyleForPresentationController:traitCollection:))]
        fn adaptive_style(
            &self,
            _controller: &UIPresentationController,
            _traits: &UITraitCollection,
        ) -> UIModalPresentationStyle {
            UIModalPresentationStyle::None
        }

        // 利用者が閉じたときだけ来る (コードから閉じたときは来ない)。
        #[unsafe(method(presentationControllerDidDismiss:))]
        fn did_dismiss(&self, _controller: &UIPresentationController) {
            let inner = self.ivars().owner.borrow().upgrade();
            if let Some(inner) = inner {
                if inner.forget() {
                    inner.on_close.fire();
                }
            }
        }
    }

    unsafe impl UIPopoverPresentationControllerDelegate for PopoverController {}
);

impl PopoverInner {
    /// Tells UIKit how big the content wants to be.
    fn fit(&self) {
        let screen = crate::window::scene_window()
            .map_or(CGSize::new(320.0, 480.0), |window| window.bounds().size);
        let (width, height) = self
            .content
            .wanted((screen.width - SCREEN_MARGIN * 2.0).max(0.0));
        let size = CGSize::new(width.ceil(), height.ceil());
        if self.controller.preferredContentSize() != size {
            self.controller.setPreferredContentSize(size);
        }
    }

    /// Places the content beside the arrow, which UIKit reports as a safe area.
    fn lay_out(&self) {
        let Some(view) = self.controller.view() else {
            return;
        };
        let (bounds, insets) = (view.bounds(), view.safeAreaInsets());
        let frame = CGRect::new(
            CGPoint::new(insets.left, insets.top),
            CGSize::new(
                (bounds.size.width - insets.left - insets.right).max(0.0),
                (bounds.size.height - insets.top - insets.bottom).max(0.0),
            ),
        );
        let content: &UIView = self.content.view();
        if content.frame() != frame {
            content.setFrame(frame);
        }
    }

    /// Points the presentation about to start at the anchor. `false` if the anchor has
    /// left the screen meanwhile.
    fn aim(&self) -> bool {
        let anchor = self
            .anchor
            .borrow()
            .as_ref()
            .map(|widget| widget.native_view())
            .filter(|view| view.window().is_some());
        let presentation = self.controller.popoverPresentationController();
        let (Some(anchor), Some(presentation)) = (anchor, presentation) else {
            return false;
        };
        self.fit();
        // SAFETY: デリゲートは表示されるコントローラ自身で、表示の間は生きている。
        unsafe {
            presentation.setDelegate(Some(ProtocolObject::from_ref(&*self.controller)));
        }
        presentation.setSourceView(Some(&anchor));
        presentation.setSourceRect(anchor.bounds());
        presentation.setPermittedArrowDirections(self.directions(&anchor));
        true
    }

    /// The arrow for the preferred side, or for the opposite one when only that has room.
    /// With room on neither, UIKit decides.
    fn directions(&self, anchor: &UIView) -> UIPopoverArrowDirection {
        let Some(window) = anchor.window() else {
            return UIPopoverArrowDirection::Any;
        };
        let at = anchor.convertRect_toView(anchor.bounds(), Some(&window));
        let screen = window.bounds().size;
        let wanted = self.controller.preferredContentSize();
        let fits = |position: PopoverPosition| {
            let (width, height) = room(at, screen, position);
            width >= wanted.width + SCREEN_MARGIN && height >= wanted.height + SCREEN_MARGIN
        };
        let preferred = self.position.get();
        [preferred, preferred.opposite()]
            .into_iter()
            .find(|position| fits(*position))
            .map_or(UIPopoverArrowDirection::Any, arrow)
    }

    /// Notes that it is closed. `false` if it already was.
    fn forget(&self) -> bool {
        self.turn.set(self.turn.get().wrapping_add(1));
        self.anchor.borrow_mut().take();
        self.open.replace(false)
    }
}

/// The direction the arrow points in when the popover is on this side of its widget.
fn arrow(position: PopoverPosition) -> UIPopoverArrowDirection {
    match position {
        PopoverPosition::Top => UIPopoverArrowDirection::Down,
        PopoverPosition::Bottom => UIPopoverArrowDirection::Up,
        PopoverPosition::Left => UIPopoverArrowDirection::Right,
        PopoverPosition::Right => UIPopoverArrowDirection::Left,
    }
}

/// The room on one side of `anchor`, across and along: what the popover has to fit in.
fn room(anchor: CGRect, screen: CGSize, position: PopoverPosition) -> (f64, f64) {
    match position {
        PopoverPosition::Top => (screen.width, anchor.origin.y),
        PopoverPosition::Bottom => (
            screen.width,
            screen.height - anchor.origin.y - anchor.size.height,
        ),
        PopoverPosition::Left => (anchor.origin.x, screen.height),
        PopoverPosition::Right => (
            screen.width - anchor.origin.x - anchor.size.width,
            screen.height,
        ),
    }
}

/// A panel shown beside a widget (`UIPopoverPresentationController`).
///
/// It is not a widget laid out on screen, so it is not a [`Widget`]. [`crate::Ui`]
/// holds the popovers it creates, so dropping the return value does not stop
/// notifications.
#[derive(Clone)]
pub struct Popover(Rc<PopoverInner>);

impl Popover {
    pub(crate) fn new(mtm: MainThreadMarker) -> Self {
        let controller = PopoverController::alloc(mtm).set_ivars(ControllerState::default());
        let controller: Retained<PopoverController> = unsafe { msg_send![super(controller), init] };
        let view = UIView::new(mtm);
        controller.setView(Some(&view));
        controller.setModalPresentationStyle(UIModalPresentationStyle::Popover);
        let content = Host::new(mtm, PADDING, true);
        view.addSubview(content.view());
        let inner = Rc::new(PopoverInner {
            mtm,
            controller,
            content,
            position: Cell::new(PopoverPosition::default()),
            anchor: RefCell::new(None),
            open: Cell::new(false),
            turn: Cell::new(0),
            on_close: EventHandler::default(),
        });
        *inner.controller.ivars().owner.borrow_mut() = Rc::downgrade(&inner);
        Self(inner)
    }

    /// The content. Each call replaces it.
    pub fn set_child(&self, child: &dyn Widget) {
        self.0.content.set(Some(child));
        self.0.fit();
    }

    /// The side it prefers to appear on. Bottom by default.
    ///
    /// It goes to the opposite side when there is no room on this one.
    pub fn set_position(&self, position: PopoverPosition) {
        if self.0.position.replace(position) != position && self.0.open.get() {
            // UIKit は出ている間に向きを変えないので、出し直す。
            self.show();
        }
    }

    pub fn position(&self) -> PopoverPosition {
        self.0.position.get()
    }

    /// Shows it beside `widget`. If it is already open, it moves to `widget`.
    ///
    /// Does nothing if `widget` is not in a window that is on screen (a popover needs
    /// somewhere to point at). It appears once UIKit is done with any other
    /// presentation; [`is_open`](Self::is_open) is `true` right away.
    pub fn open(&self, widget: &dyn Widget) {
        if widget.native_view().window().is_none() {
            return;
        }
        *self.0.anchor.borrow_mut() = Some(widget.boxed_clone());
        self.0.open.set(true);
        self.show();
    }

    /// Presents it, taking down the presentation there already is.
    fn show(&self) {
        let inner = &self.0;
        let turn = inner.turn.get().wrapping_add(1);
        inner.turn.set(turn);
        self.take_down();
        let weak = Rc::downgrade(inner);
        let controller: Retained<UIViewController> = Retained::into_super(inner.controller.clone());
        crate::window::present(inner.mtm, controller, move || {
            let Some(inner) = weak.upgrade().filter(|inner| inner.turn.get() == turn) else {
                return false;
            };
            // 前の表示が片付くまでは、向き先を書き換えない。
            if inner.controller.presentingViewController().is_some() || inner.aim() {
                return true;
            }
            inner.forget();
            false
        });
    }

    fn take_down(&self) {
        let controller: Retained<UIViewController> =
            Retained::into_super(self.0.controller.clone());
        if controller.presentingViewController().is_some() && !controller.isBeingDismissed() {
            crate::window::dismiss(self.0.mtm, controller, || {});
        }
    }

    /// Closes it. `on_close` is not called. Does nothing if it is not open.
    pub fn close(&self) {
        if self.0.forget() {
            self.take_down();
        }
    }

    /// Whether it is open.
    pub fn is_open(&self) -> bool {
        self.0.open.get()
    }

    /// Called when the user closes it (a tap outside, Esc on a hardware keyboard).
    ///
    /// Not called when it is closed with [`close`](Self::close). Setting it again
    /// replaces the previous closure.
    pub fn on_close(&self, f: impl FnMut() + 'static) {
        self.0.on_close.put(Box::new(f));
    }

    /// Closes it the way a tap outside does, notifying `on_close` (for tests and
    /// automation).
    pub fn dismiss(&self) {
        if self.is_open() {
            self.close();
            self.0.on_close.fire();
        }
    }

    /// The view controller it presents. Public as a backend-specific escape hatch.
    ///
    /// UIKit makes a new `UIPopoverPresentationController` for every presentation; the
    /// current one is this controller's `popoverPresentationController`.
    pub fn native_view_controller(&self) -> Retained<UIViewController> {
        Retained::into_super(self.0.controller.clone())
    }
}
