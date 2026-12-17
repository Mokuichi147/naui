//! Two panes whose sizes the user changes by dragging the divider between them.
//!
//! UIKit's `UISplitViewController` splits a whole screen between view controllers, not
//! a part of it between views, so the panes are placed by naui and the divider is a
//! view with a `UIPanGestureRecognizer`.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use naui_core::{clamp_split_position, Orientation, Padding, DEFAULT_SPLIT_POSITION};
use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_ui_kit::{UIColor, UIGestureRecognizerState, UIPanGestureRecognizer, UIView};

use crate::layout::{self, Arrange, Available, Container, Host, Size};
use crate::trampoline::{ActionTarget, ValueHandler};
use crate::widgets::{impl_widget, Widget};

/// The room the divider takes, wide enough to put a finger on.
const DIVIDER: f64 = 16.0;

/// The length and thickness of the grip drawn on the divider.
const GRIP: Size = (36.0, 5.0);

struct SplitViewInner {
    native: Retained<Container>,
    orientation: Orientation,
    start: Host,
    end: Host,
    divider: Retained<UIView>,
    line: Retained<UIView>,
    grip: Retained<UIView>,
    /// The size asked for. A container too small for it shows less without forgetting
    /// it.
    position: Cell<f64>,
    minimums: Cell<(f64, f64)>,
    /// The position when the drag under way began.
    dragged_from: Cell<f64>,
    handler: ValueHandler<f64>,
    target: RefCell<Option<Retained<ActionTarget>>>,
}

/// Two panes with a movable divider between them.
#[derive(Clone)]
pub struct SplitView(Rc<SplitViewInner>);
impl_widget!(SplitView);

impl SplitViewInner {
    /// Whether the panes are side by side.
    fn side_by_side(&self) -> bool {
        !self.orientation.is_vertical()
    }

    /// The size the two panes share. 0 before the first layout.
    fn total(&self) -> f64 {
        let size = self.native.bounds().size;
        let extent = if self.side_by_side() {
            size.width
        } else {
            size.height
        };
        (extent - DIVIDER).max(0.0)
    }

    fn clamp(&self, position: f64, total: f64) -> f64 {
        let (start, end) = self.minimums.get();
        clamp_split_position(position, total, start, end)
    }

    /// Follows the finger.
    fn dragged(&self, gesture: &UIPanGestureRecognizer) {
        let moved = gesture.translationInView(Some(&self.native));
        match gesture.state() {
            UIGestureRecognizerState::Began => {
                self.dragged_from
                    .set(self.clamp(self.position.get(), self.total()));
            }
            UIGestureRecognizerState::Changed => {}
            _ => return,
        }
        let moved = match (self.side_by_side(), layout::is_rtl(&self.native)) {
            (true, true) => -moved.x,
            (true, false) => moved.x,
            (false, _) => moved.y,
        };
        self.move_by_user(self.dragged_from.get() + moved, false);
    }

    /// Moves the divider for the user and notifies, unless it stayed where it was and
    /// `always` is off.
    fn move_by_user(&self, position: f64, always: bool) {
        let position = self.clamp(position, self.total());
        let before = self.position.replace(position);
        if always || (before - position).abs() > f64::EPSILON {
            self.native.setNeedsLayout();
            self.handler.emit(position);
        }
    }
}

impl Arrange for SplitViewInner {
    fn measure(&self, available: Available) -> Size {
        let (start, end) = (self.start.view(), self.end.view());
        if self.side_by_side() {
            let first = if available.width.is_finite() {
                self.clamp(self.position.get(), (available.width - DIVIDER).max(0.0))
            } else {
                self.position.get()
            };
            let rest = (available.width - DIVIDER - first).max(0.0);
            let first_size = layout::measure(start, Available::exactly(first));
            let second = layout::measure(
                end,
                Available {
                    width: rest,
                    height: f64::INFINITY,
                    exact_width: available.exact_width,
                },
            );
            return (first + DIVIDER + second.0, first_size.1.max(second.1));
        }
        let offered = Available {
            height: f64::INFINITY,
            ..available
        };
        let first = layout::measure(start, offered);
        let second = layout::measure(end, offered);
        (
            first.0.max(second.0),
            self.position.get() + DIVIDER + second.1,
        )
    }

    fn arrange(&self, host: &UIView, (width, height): Size) {
        let side_by_side = self.side_by_side();
        // 主軸と交差軸で考え、置くときに戻す。
        let (extent, across) = if side_by_side {
            (width, height)
        } else {
            (height, width)
        };
        let rect = |at: f64, length: f64| {
            if side_by_side {
                CGRect::new(CGPoint::new(at, 0.0), CGSize::new(length, across))
            } else {
                CGRect::new(CGPoint::new(0.0, at), CGSize::new(across, length))
            }
        };
        let total = (extent - DIVIDER).max(0.0);
        let first = self.clamp(self.position.get(), total);
        layout::place(host, self.start.view(), rect(0.0, first));
        layout::place(host, &self.divider, rect(first, DIVIDER));
        layout::place(
            host,
            self.end.view(),
            rect(first + DIVIDER, (total - first).max(0.0)),
        );
        let centered = |length: f64, thickness: f64| {
            let (x, y) = (
                (DIVIDER - thickness) / 2.0,
                ((across - length) / 2.0).max(0.0),
            );
            if side_by_side {
                CGRect::new(CGPoint::new(x, y), CGSize::new(thickness, length))
            } else {
                CGRect::new(CGPoint::new(y, x), CGSize::new(length, thickness))
            }
        };
        self.line.setFrame(centered(across, 1.0));
        self.grip.setFrame(centered(GRIP.0.min(across), GRIP.1));
    }
}

impl SplitView {
    pub(crate) fn new(mtm: MainThreadMarker, orientation: Orientation) -> Self {
        let pane = || {
            let pane = Host::new(mtm, Padding::ZERO, true);
            pane.view().setClipsToBounds(true);
            pane
        };
        let part = |color: &UIColor| {
            let view = UIView::new(mtm);
            view.setUserInteractionEnabled(false);
            view.setBackgroundColor(Some(color));
            view
        };
        let divider = UIView::new(mtm);
        let line = part(&UIColor::separatorColor());
        let grip = part(&UIColor::systemGray3Color());
        grip.layer().setCornerRadius(GRIP.1 / 2.0);
        divider.addSubview(&line);
        divider.addSubview(&grip);
        let inner = Rc::new(SplitViewInner {
            native: Container::new(mtm),
            orientation,
            start: pane(),
            end: pane(),
            divider,
            line,
            grip,
            position: Cell::new(DEFAULT_SPLIT_POSITION),
            minimums: Cell::new((0.0, 0.0)),
            dragged_from: Cell::new(0.0),
            handler: ValueHandler::default(),
            target: RefCell::new(None),
        });
        inner
            .native
            .set_arrange(Rc::downgrade(&inner) as Weak<dyn Arrange>);
        inner.native.addSubview(inner.start.view());
        inner.native.addSubview(inner.end.view());
        inner.native.addSubview(&inner.divider);

        // SAFETY: ターゲットとアクションは下で足す。
        let gesture = unsafe {
            UIPanGestureRecognizer::initWithTarget_action(
                UIPanGestureRecognizer::alloc(mtm),
                None,
                None,
            )
        };
        let weak = Rc::downgrade(&inner);
        let target = ActionTarget::new(mtm, {
            // ジェスチャはビューが持ち、ビューは inner が持つ。ここでは弱く見る。
            let gesture = objc2::rc::Weak::from_retained(&gesture);
            move || {
                if let (Some(inner), Some(gesture)) = (weak.upgrade(), gesture.load()) {
                    inner.dragged(&gesture);
                }
            }
        });
        target.watch(&gesture);
        inner.divider.addGestureRecognizer(&gesture);
        *inner.target.borrow_mut() = Some(target);
        Self(inner)
    }

    /// The layout direction. With `Horizontal`, the panes are side by side (the divider
    /// is vertical).
    pub fn orientation(&self) -> Orientation {
        self.0.orientation
    }

    /// The leading (or top) pane. Each call replaces it.
    pub fn set_start(&self, child: &dyn Widget) {
        self.0.start.set(Some(child));
    }

    /// The trailing (or bottom) pane. Each call replaces it.
    pub fn set_end(&self, child: &dyn Widget) {
        self.0.end.set(Some(child));
    }

    /// The current divider position (size of the start side, logical pixels).
    ///
    /// It is kept when the container becomes too small to show it, and shown again once
    /// there is room.
    pub fn position(&self) -> f64 {
        self.0.position.get()
    }

    /// Moves the divider. `on_resize` is not called.
    pub fn set_position(&self, position: f64) {
        let position = self.0.clamp(position, self.0.total());
        self.0.position.set(position);
        layout::invalidate(&self.0.native);
    }

    /// Moves the divider as if the user had dragged it. Calls `on_resize`.
    pub fn drag_to(&self, position: f64) {
        self.0.move_by_user(position, true);
    }

    /// The minimum sizes of the two panes. Both default to 0.
    ///
    /// A divider outside the new range moves into it, without notifying.
    pub fn set_min_sizes(&self, start: f64, end: f64) {
        self.0.minimums.set((start.max(0.0), end.max(0.0)));
        self.set_position(self.0.position.get());
    }

    /// Called with the new position every time the user moves the divider.
    pub fn on_resize(&self, f: impl FnMut(f64) + 'static) {
        self.0.handler.put(Box::new(f));
    }

    /// The view the user drags. Public as a backend-specific escape hatch.
    pub fn native_divider(&self) -> Retained<UIView> {
        self.0.divider.clone()
    }
}
