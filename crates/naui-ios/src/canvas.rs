//! The drawing surface (a `UIView` subclass + `drawRect:`).
//!
//! In UIKit, the standard form of "a surface the app draws itself" is subclassing
//! `UIView` and writing `drawRect:`. naui uses that form as is: inside `drawRect:` it
//! calls the app's `on_draw` and replays the commands recorded in the [`Painter`] with
//! `UIBezierPath`, `UIImage` and `NSString` drawing (`drawAtPoint:withAttributes:`).
//! Rasterization, antialiasing, Retina scaling and text drawing are all done by UIKit
//! (Core Graphics / Core Text). The font is the system font (`systemFontOfSize:`).
//!
//! Color roles are resolved with the view's traits, from the same dynamic `UIColor`s a
//! `Label` uses (`labelColor` and friends), alpha included. When the appearance
//! changes, the view is marked for redrawing.
//!
//! Touches, clicks and the pencil come from a `UILongPressGestureRecognizer` that
//! begins at once. A gesture recognizer, rather than `touchesBegan:`, because an outer
//! `UIScrollView` would hold touches back and then take them away as soon as a finger
//! moves; one that has begun keeps the scroll view from panning. It is enabled while
//! there is an `on_pointer`, so a surface that only draws scrolls with its
//! surroundings. Moves while nothing is pressed come from a
//! `UIHoverGestureRecognizer` (a mouse or trackpad, or a hovering Apple Pencil).
//!
//! The wheel (a mouse wheel, or two fingers on a trackpad) comes from a
//! `UIPanGestureRecognizer` that takes scroll events only. Outer scroll views wait for
//! its answer: `on_wheel` is asked when a scroll starts, and with `Continue` the whole
//! scroll goes to the outer scroll view.
//!
//! Two fingers zoom and move what is drawn. A `UIPinchGestureRecognizer` (which a
//! trackpad's pinch reaches too) becomes wheel events with ⌘, the key that zooms with a
//! wheel, much as browsers deliver pinches with Ctrl, and a `UIPanGestureRecognizer` for two touches becomes a drag with the
//! middle button. The press of the first finger is released when they begin.
//!
//! The pointer shape is a `UIPointerInteraction`. iPadOS has no named cursors, so the
//! shapes are made of what it offers (a beam, a path, arrows around a dot).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use naui_core::{
    text_baseline_offset, Align, Bitmap, BitmapData, Color, CursorShape, DrawCommand,
    EventResponse, Gradient, GradientShape, Modifiers, Paint, Painter, Path, PathSegment,
    PointerButton, PointerEvent, PointerPhase, Rect, TextColor, WheelHandler, WHEEL_STEP,
};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject};
use objc2::{
    define_class, msg_send, sel, AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly,
};
use objc2_core_foundation::{CGAffineTransform, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGBlendMode, CGColorSpace, CGContext, CGGradient, CGGradientDrawingOptions, CGImage, CGLineCap,
    CGLineJoin,
};
use objc2_foundation::{NSArray, NSAttributedStringKey, NSData, NSDictionary, NSObject, NSString};
use objc2_ui_kit::{
    NSFontAttributeName, NSForegroundColorAttributeName, NSStringDrawing, UIAxis, UIBezierPath,
    UIColor, UIEvent, UIEventButtonMask, UIEventType, UIFont, UIGestureRecognizer,
    UIGestureRecognizerDelegate, UIGestureRecognizerState, UIGraphicsGetCurrentContext,
    UIHoverGestureRecognizer, UIImage, UIImageOrientation, UIInteraction,
    UILongPressGestureRecognizer, UIPanGestureRecognizer, UIPinchGestureRecognizer,
    UIPointerAccessory, UIPointerAccessoryPosition, UIPointerAccessoryPositionBottom,
    UIPointerAccessoryPositionBottomLeft, UIPointerAccessoryPositionBottomRight,
    UIPointerAccessoryPositionLeft, UIPointerAccessoryPositionRight, UIPointerAccessoryPositionTop,
    UIPointerAccessoryPositionTopLeft, UIPointerAccessoryPositionTopRight, UIPointerInteraction,
    UIPointerInteractionDelegate, UIPointerRegion, UIPointerShape, UIPointerStyle, UIResponder,
    UIScrollTypeMask, UITouch, UITraitCollection, UITraitEnvironment as _, UIUserInterfaceStyle,
    UIView, UIViewContentMode,
};

use crate::trampoline::ValueHandler;
use crate::widgets::impl_widget;

/// The slot for the closure that decides what to draw.
///
/// Taken out while it is being called (the same rule as `ValueHandler`). Calling
/// `on_draw` again mid-draw does not double-borrow.
type DrawSlot = RefCell<Option<Box<dyn FnMut(&mut Painter)>>>;

#[derive(Default)]
struct CanvasState {
    draw: DrawSlot,
    pointer: ValueHandler<PointerEvent>,
    wheel: WheelHandler,
    cursor: Cell<CursorShape>,
    /// The button of the press under way. `None` while nothing is pressed.
    pressed: Cell<Option<PointerButton>>,
    press_gesture: RefCell<Option<Retained<UILongPressGestureRecognizer>>>,
    wheel_gesture: RefCell<Option<Retained<UIPanGestureRecognizer>>>,
    pinch_gesture: RefCell<Option<Retained<UIPinchGestureRecognizer>>>,
    two_finger_gesture: RefCell<Option<Retained<UIPanGestureRecognizer>>>,
    /// Where the drag of two fingers last was. `None` while there is none.
    two_fingers: Cell<Option<naui_core::Point>>,
    pointer_interaction: RefCell<Option<Retained<UIPointerInteraction>>>,
}

define_class!(
    #[unsafe(super(UIView, UIResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "NauiCanvasView"]
    #[ivars = CanvasState]
    struct CanvasView;

    unsafe impl NSObjectProtocol for CanvasView {}

    impl CanvasView {
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: CGRect) {
            let bounds = self.bounds();
            let traits = self.traitCollection();
            // SAFETY: 生きている特性を、メインスレッドで読むだけ。
            let dark = unsafe { traits.userInterfaceStyle() } == UIUserInterfaceStyle::Dark;
            let mut painter =
                Painter::with_text_measure(bounds.size.width, bounds.size.height, text_width)
                    .with_role_colors(dark, move |role| role_color(role, &traits));
            let Some(mut draw) = self.ivars().draw.borrow_mut().take() else {
                return;
            };
            draw(&mut painter);
            let mut slot = self.ivars().draw.borrow_mut();
            if slot.is_none() {
                *slot = Some(draw);
            }
            drop(slot);
            replay(&painter.into_commands());
        }

        // 明暗が変わると、役割の色も `Painter::is_dark` も変わる。
        #[unsafe(method(traitCollectionDidChange:))]
        fn trait_collection_did_change(&self, previous: Option<&UITraitCollection>) {
            let _: () = unsafe { msg_send![super(self), traitCollectionDidChange: previous] };
            self.setNeedsDisplay();
        }

        #[unsafe(method(nauiPress:))]
        fn press(&self, gesture: &UILongPressGestureRecognizer) {
            let pressed = &self.ivars().pressed;
            match gesture.state() {
                // 二本同時に触れたら、押下ではなく二本指の操作。
                UIGestureRecognizerState::Began if self.has_two_fingers() => {}
                UIGestureRecognizerState::Began => {
                    let button = button_of(gesture.buttonMask());
                    pressed.set(Some(button));
                    self.emit_pointer(PointerPhase::Down, gesture, Some(button));
                }
                UIGestureRecognizerState::Changed => {
                    // 二本指に替わった後は、指が全部離れるまで何も届けない。
                    if self.has_two_fingers() {
                        self.release_press();
                    } else if pressed.get().is_some() {
                        self.emit_pointer(PointerPhase::Move, gesture, None);
                    }
                }
                // 取り上げられた (電話がかかったなど) ときも、押したままにはしない。
                _ => {
                    if let Some(button) = pressed.take() {
                        self.emit_pointer(PointerPhase::Up, gesture, Some(button));
                    }
                }
            }
        }

        #[unsafe(method(nauiHover:))]
        fn hover(&self, gesture: &UIHoverGestureRecognizer) {
            let moving = matches!(
                gesture.state(),
                UIGestureRecognizerState::Began | UIGestureRecognizerState::Changed
            );
            if moving && self.ivars().pressed.get().is_none() {
                self.emit_pointer(PointerPhase::Move, gesture, None);
            }
        }

        #[unsafe(method(nauiPinch:))]
        fn pinch(&self, gesture: &UIPinchGestureRecognizer) {
            let active = matches!(
                gesture.state(),
                UIGestureRecognizerState::Began | UIGestureRecognizerState::Changed
            );
            // 1 本だけ先に離れると、中心が残った指へ飛ぶ。
            if !active || gesture.numberOfTouches() == 1 {
                return;
            }
            self.release_press();
            let amount = wheel_of_pinch(gesture.scale());
            gesture.setScale(1.0);
            if amount != 0.0 {
                let modifiers = Modifiers {
                    meta: true,
                    ..crate::keys::modifiers_of(gesture.modifierFlags())
                };
                self.ivars().wheel.emit(
                    PointerEvent::wheel(self.point_of(gesture), 0.0, amount).modifiers(modifiers),
                );
            }
        }

        #[unsafe(method(nauiTwoFingers:))]
        fn two_fingers(&self, gesture: &UIPanGestureRecognizer) {
            let last = &self.ivars().two_fingers;
            let active = matches!(
                gesture.state(),
                UIGestureRecognizerState::Began | UIGestureRecognizerState::Changed
            );
            let emit = |phase, point, button| {
                self.ivars().pointer.emit(
                    PointerEvent::new(phase, point)
                        .button(button)
                        .modifiers(crate::keys::modifiers_of(gesture.modifierFlags())),
                );
            };
            if active && gesture.numberOfTouches() >= 2 {
                let point = self.point_of(gesture);
                if last.replace(Some(point)).is_some() {
                    emit(PointerPhase::Move, point, None);
                } else {
                    self.release_press();
                    emit(PointerPhase::Down, point, Some(PointerButton::Middle));
                }
            } else if let Some(point) = last.take() {
                emit(PointerPhase::Up, point, Some(PointerButton::Middle));
            }
        }

        #[unsafe(method(nauiWheel:))]
        fn wheel(&self, gesture: &UIPanGestureRecognizer) {
            if matches!(
                gesture.state(),
                UIGestureRecognizerState::Began | UIGestureRecognizerState::Changed
            ) {
                self.emit_wheel(gesture);
            }
        }
    }

    unsafe impl UIGestureRecognizerDelegate for CanvasView {
        #[unsafe(method(gestureRecognizerShouldBegin:))]
        fn should_begin(&self, gesture: &UIGestureRecognizer) -> bool {
            match self.as_wheel(gesture) {
                // 受け取らないと答えたら、外側のスクロールへ丸ごと譲る。
                Some(pan) => self.emit_wheel(pan) == EventResponse::Handled,
                None => true,
            }
        }

        #[unsafe(method(gestureRecognizer:shouldReceiveEvent:))]
        fn should_receive(&self, gesture: &UIGestureRecognizer, event: &UIEvent) -> bool {
            self.as_wheel(gesture).is_none() || event.r#type() == UIEventType::Scroll
        }

        // 二本目の指が触れたら、拡大や移動と分かるのを待たずに押下を終わらせる。
        // 待つ間のわずかな動きが、ドラッグとして届いてしまうため。
        #[unsafe(method(gestureRecognizer:shouldReceiveTouch:))]
        fn should_receive_touch(&self, gesture: &UIGestureRecognizer, _touch: &UITouch) -> bool {
            if gesture.downcast_ref::<UIPinchGestureRecognizer>().is_some() {
                self.release_press();
            }
            true
        }

        // 外側のスクロールは、こちらが答えるまで待つ。
        #[unsafe(method(gestureRecognizer:shouldBeRequiredToFailByGestureRecognizer:))]
        fn goes_before(&self, gesture: &UIGestureRecognizer, other: &UIGestureRecognizer) -> bool {
            self.as_wheel(gesture).is_some()
                && other.downcast_ref::<UIPanGestureRecognizer>().is_some()
        }

        // 押している間に止めたいのは、外側のスクロールや下へ引いて閉じる動きだけ。
        // 二本指の移動と拡大は、押下とも互いとも同時に進む。
        #[unsafe(method(gestureRecognizer:shouldRecognizeSimultaneouslyWithGestureRecognizer:))]
        fn goes_along(&self, _gesture: &UIGestureRecognizer, other: &UIGestureRecognizer) -> bool {
            other.downcast_ref::<UIPanGestureRecognizer>().is_none()
                || other.view().is_some_and(|view| std::ptr::eq(&*view, &raw const **self))
        }
    }

    unsafe impl UIPointerInteractionDelegate for CanvasView {
        #[unsafe(method_id(pointerInteraction:styleForRegion:))]
        fn pointer_style(
            &self,
            _interaction: &UIPointerInteraction,
            _region: &UIPointerRegion,
        ) -> Option<Retained<UIPointerStyle>> {
            Some(native_style(self.ivars().cursor.get(), self.mtm()))
        }
    }
);

impl CanvasView {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(CanvasState::default());
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        this.setClipsToBounds(true);
        this.setOpaque(false);
        this.setBackgroundColor(Some(&UIColor::clearColor()));
        // 大きさが変わったら、伸ばさずに描き直す。
        this.setContentMode(UIViewContentMode::Redraw);

        let delegate = ProtocolObject::from_ref(&*this);
        // SAFETY: どのセレクタも送り手のジェスチャを 1 つ受け取る。的とデリゲートは
        // このビューで、ジェスチャはビューが持つので先には消えない。
        unsafe {
            let press = UILongPressGestureRecognizer::initWithTarget_action(
                UILongPressGestureRecognizer::alloc(mtm),
                Some(&this),
                Some(sel!(nauiPress:)),
            );
            press.setMinimumPressDuration(0.0);
            press.setAllowableMovement(f64::MAX);
            press.setDelegate(Some(delegate));
            press.setEnabled(false);
            this.addGestureRecognizer(&press);
            *this.ivars().press_gesture.borrow_mut() = Some(press);

            let hover = UIHoverGestureRecognizer::initWithTarget_action(
                UIHoverGestureRecognizer::alloc(mtm),
                Some(&this),
                Some(sel!(nauiHover:)),
            );
            hover.setDelegate(Some(delegate));
            this.addGestureRecognizer(&hover);

            let wheel = UIPanGestureRecognizer::initWithTarget_action(
                UIPanGestureRecognizer::alloc(mtm),
                Some(&this),
                Some(sel!(nauiWheel:)),
            );
            wheel.setAllowedScrollTypesMask(UIScrollTypeMask::All);
            wheel.setMaximumNumberOfTouches(0);
            wheel.setDelegate(Some(delegate));
            wheel.setEnabled(false);
            this.addGestureRecognizer(&wheel);
            *this.ivars().wheel_gesture.borrow_mut() = Some(wheel);

            let pinch = UIPinchGestureRecognizer::initWithTarget_action(
                UIPinchGestureRecognizer::alloc(mtm),
                Some(&this),
                Some(sel!(nauiPinch:)),
            );
            pinch.setDelegate(Some(delegate));
            pinch.setEnabled(false);
            this.addGestureRecognizer(&pinch);
            *this.ivars().pinch_gesture.borrow_mut() = Some(pinch);

            let two_fingers = UIPanGestureRecognizer::initWithTarget_action(
                UIPanGestureRecognizer::alloc(mtm),
                Some(&this),
                Some(sel!(nauiTwoFingers:)),
            );
            two_fingers.setMinimumNumberOfTouches(2);
            two_fingers.setMaximumNumberOfTouches(2);
            two_fingers.setDelegate(Some(delegate));
            two_fingers.setEnabled(false);
            this.addGestureRecognizer(&two_fingers);
            *this.ivars().two_finger_gesture.borrow_mut() = Some(two_fingers);
        }
        this
    }

    /// `gesture` if it is the one for the wheel.
    fn as_wheel<'a>(&self, gesture: &'a UIGestureRecognizer) -> Option<&'a UIPanGestureRecognizer> {
        let wheel = self.ivars().wheel_gesture.borrow();
        gesture
            .downcast_ref::<UIPanGestureRecognizer>()
            .filter(|pan| wheel.as_ref().is_some_and(|wheel| **wheel == **pan))
    }

    /// Whether two fingers are down on a surface that zooms (one that takes the wheel).
    fn has_two_fingers(&self) -> bool {
        self.ivars()
            .pinch_gesture
            .borrow()
            .as_ref()
            .is_some_and(|pinch| pinch.isEnabled() && pinch.numberOfTouches() > 1)
    }

    /// Releases the press of the first finger, as two fingers do something else.
    fn release_press(&self) {
        let Some(button) = self.ivars().pressed.take() else {
            return;
        };
        let gesture = self.ivars().press_gesture.borrow().clone();
        if let Some(gesture) = gesture {
            self.emit_pointer(PointerPhase::Up, &gesture, Some(button));
        }
    }

    /// Turns on the gestures the closures set so far have a use for.
    fn update_two_fingers(&self) {
        let state = self.ivars();
        let wheel = state
            .wheel_gesture
            .borrow()
            .as_ref()
            .is_some_and(|gesture| gesture.isEnabled());
        let pointer = state
            .press_gesture
            .borrow()
            .as_ref()
            .is_some_and(|gesture| gesture.isEnabled());
        if let Some(pinch) = state.pinch_gesture.borrow().as_ref() {
            pinch.setEnabled(wheel);
        }
        if let Some(two_fingers) = state.two_finger_gesture.borrow().as_ref() {
            two_fingers.setEnabled(wheel && pointer);
        }
    }

    fn emit_pointer(
        &self,
        phase: PointerPhase,
        gesture: &UIGestureRecognizer,
        button: Option<PointerButton>,
    ) {
        self.ivars().pointer.emit(
            PointerEvent::new(phase, self.point_of(gesture))
                .button(button)
                .modifiers(crate::keys::modifiers_of(gesture.modifierFlags())),
        );
    }

    /// Delivers how far the scroll has come since the last time.
    fn emit_wheel(&self, gesture: &UIPanGestureRecognizer) -> EventResponse {
        let moved = gesture.translationInView(Some(self));
        gesture.setTranslation_inView(CGPoint::new(0.0, 0.0), Some(self));
        if moved.x == 0.0 && moved.y == 0.0 {
            // 始まりの分は、始めてよいかを聞かれたときにもう渡してある。
            return EventResponse::Handled;
        }
        self.ivars().wheel.emit(
            PointerEvent::wheel(self.point_of(gesture), -moved.x, -moved.y)
                .modifiers(crate::keys::modifiers_of(gesture.modifierFlags())),
        )
    }

    fn point_of(&self, gesture: &UIGestureRecognizer) -> naui_core::Point {
        let point = gesture.locationInView(Some(self));
        naui_core::Point::new(point.x, point.y)
    }

    fn set_cursor(&self, shape: CursorShape) {
        if self.ivars().cursor.replace(shape) == shape {
            return;
        }
        let mut slot = self.ivars().pointer_interaction.borrow_mut();
        match &*slot {
            Some(interaction) => interaction.invalidate(),
            None => {
                let interaction = UIPointerInteraction::initWithDelegate(
                    UIPointerInteraction::alloc(self.mtm()),
                    Some(ProtocolObject::from_ref(self)),
                );
                let as_interaction: &ProtocolObject<dyn UIInteraction> =
                    ProtocolObject::from_ref(&*interaction);
                self.addInteraction(as_interaction);
                *slot = Some(interaction);
            }
        }
    }
}

struct CanvasInner {
    native: Retained<CanvasView>,
}

/// A surface the app draws on itself (`UIView` + `drawRect:`).
///
/// Its size is not determined by its contents, so set it with `set_sizing` (the
/// same as `Scroll`).
#[derive(Clone)]
pub struct Canvas(Rc<CanvasInner>);
impl_widget!(Canvas);

impl Canvas {
    pub(crate) fn new(mtm: MainThreadMarker) -> Self {
        let native = CanvasView::new(mtm);
        // 中身が無いので、余りを受け取る側に回る (`Spacer` と同じ)。
        crate::layout::set_natural(&native, |_| (0.0, 0.0));
        crate::layout::apply_sizing(&native, naui_core::Sizing::fill());
        Self(Rc::new(CanvasInner { native }))
    }

    /// The closure that decides what to draw. Called with a fresh [`Painter`] every
    /// time it is redrawn.
    ///
    /// It is called after [`redraw`](Self::redraw), when the surface changes size (and
    /// when UIKit asks for a redraw).
    pub fn on_draw(&self, f: impl FnMut(&mut Painter) + 'static) {
        *self.0.native.ivars().draw.borrow_mut() = Some(Box::new(f));
        self.redraw();
    }

    /// Requests a redraw. Nothing is drawn on the spot; `on_draw` is called at the next
    /// draw.
    pub fn redraw(&self) {
        self.0.native.setNeedsDisplay();
    }

    /// Pointer (touch, pencil, mouse) presses, moves and releases. Positions are
    /// logical pixels with the surface's top left as origin. A touch is the primary
    /// button, and only the first finger is followed. With a mouse or trackpad, moves
    /// also arrive while nothing is pressed (hover). Presses and releases carry which
    /// button ([`PointerEvent::button`]). Every event carries the modifier keys held at
    /// that moment ([`PointerEvent::modifiers`]).
    ///
    /// With [`on_wheel`](Self::on_wheel) set too, a second finger releases the press, and
    /// dragging two fingers arrives as a drag with the **middle button**, at the point
    /// between them.
    ///
    /// Once this is set, dragging a finger over the surface no longer scrolls an outer
    /// `Scroll`, so that drawing and dragging work inside one.
    ///
    /// UIKit tells the buttons of a mouse apart only when the app's `Info.plist` has
    /// `UIApplicationSupportsIndirectInputEvents`; without it a click is a touch.
    pub fn on_pointer(&self, f: impl FnMut(PointerEvent) + 'static) {
        let state = self.0.native.ivars();
        state.pointer.put(Box::new(f));
        if let Some(gesture) = state.press_gesture.borrow().as_ref() {
            gesture.setEnabled(true);
        }
        self.0.native.update_two_fingers();
    }

    /// The wheel (including two-finger scrolling on a trackpad). Amounts are logical
    /// pixels. A finger dragged over the screen is not a wheel.
    ///
    /// **A pinch arrives as wheel events with ⌘** ([`Modifiers::primary`] is true), much
    /// as browsers deliver one with Ctrl, at the point between the fingers. The amount is such that
    /// scaling by 1.2 per [`WHEEL_STEP`] follows the fingers. The answer to those changes
    /// nothing.
    ///
    /// The modifier keys held come with it ([`PointerEvent::modifiers`]), for
    /// example to zoom only while ⌘ is held.
    ///
    /// Returning `Handled` keeps it from reaching the outer scroll view. With
    /// `Continue`, the outer `UIScrollView` scrolls as usual. UIKit lets one view have
    /// a whole scroll, so **the answer to its first event decides**: after `Continue`
    /// the rest of that scroll does not come here, and after `Handled` later answers
    /// change nothing.
    pub fn on_wheel(&self, f: impl FnMut(PointerEvent) -> EventResponse + 'static) {
        let state = self.0.native.ivars();
        state.wheel.set(f);
        if let Some(gesture) = state.wheel_gesture.borrow().as_ref() {
            gesture.setEnabled(true);
        }
        self.0.native.update_two_fingers();
    }

    /// The current size of the surface (width, height). 0 if not laid out yet.
    pub fn size(&self) -> (f64, f64) {
        let size = self.0.native.bounds().size;
        (size.width, size.height)
    }

    /// The shape of the pointer while it is over the surface. It can be changed at any
    /// time, from `on_pointer` too. Nothing shows without a mouse or trackpad.
    ///
    /// `Text` and `Crosshair` change the pointer into a beam and a cross, and the
    /// resize shapes put arrows around it. iPadOS has no shape for `PointingHand`,
    /// `NotAllowed`, `Grab` and `Grabbing`, so those keep the system's round pointer.
    pub fn set_cursor(&self, shape: CursorShape) {
        self.0.native.set_cursor(shape);
    }

    /// The shape last given to [`set_cursor`](Self::set_cursor) (`Arrow` at first).
    pub fn cursor(&self) -> CursorShape {
        self.0.native.ivars().cursor.get()
    }

    /// Delivers `event` to `on_pointer` as given (a `Wheel` one to `on_wheel`). For
    /// tests and automation.
    ///
    /// UIKit has no public way to make a touch, so none is made.
    pub fn send_pointer(&self, event: PointerEvent) {
        if event.phase == PointerPhase::Wheel {
            self.send_wheel(event);
        } else {
            self.0.native.ivars().pointer.emit(event);
        }
    }

    /// Delivers `event` to `on_wheel` and returns its answer (`Continue` without
    /// one). Nothing scrolls on `Continue`. For tests and automation.
    pub fn send_wheel(&self, event: PointerEvent) -> EventResponse {
        self.0.native.ivars().wheel.emit(event)
    }

    /// Draws on the spot. **For automated tests only.**
    ///
    /// Real apps do not use it, because UIKit decides when to draw.
    #[doc(hidden)]
    pub fn draw_for_test(&self) {
        self.0.native.layer().displayIfNeeded();
    }
}

/// The pointer shown for `shape`.
fn native_style(shape: CursorShape, mtm: MainThreadMarker) -> Retained<UIPointerStyle> {
    let arrows = |positions: [UIPointerAccessoryPosition; 2]| {
        let style = UIPointerStyle::systemPointerStyle(mtm);
        let accessories =
            positions.map(|at| UIPointerAccessory::arrowAccessoryWithPosition(at, mtm));
        style.setAccessories(&NSArray::from_retained_slice(&accessories));
        style
    };
    // SAFETY: UIKit が持つ定数を読むだけ。
    unsafe {
        match shape {
            CursorShape::Text => UIPointerStyle::styleWithShape_constrainedAxes(
                &UIPointerShape::beamWithPreferredLength_axis(20.0, UIAxis::Vertical, mtm),
                UIAxis::empty(),
            ),
            CursorShape::Crosshair => {
                // 太さのある十字。形はポインタの位置を原点にして描く。
                let cross = UIBezierPath::bezierPathWithRect(CGRect::new(
                    CGPoint::new(-1.0, -10.0),
                    CGSize::new(2.0, 20.0),
                ));
                cross.appendPath(&UIBezierPath::bezierPathWithRect(CGRect::new(
                    CGPoint::new(-10.0, -1.0),
                    CGSize::new(20.0, 2.0),
                )));
                UIPointerStyle::styleWithShape_constrainedAxes(
                    &UIPointerShape::shapeWithPath(&cross, mtm),
                    UIAxis::empty(),
                )
            }
            CursorShape::ResizeLeftRight => arrows([
                UIPointerAccessoryPositionLeft,
                UIPointerAccessoryPositionRight,
            ]),
            CursorShape::ResizeUpDown => arrows([
                UIPointerAccessoryPositionTop,
                UIPointerAccessoryPositionBottom,
            ]),
            CursorShape::ResizeTopLeftBottomRight => arrows([
                UIPointerAccessoryPositionTopLeft,
                UIPointerAccessoryPositionBottomRight,
            ]),
            CursorShape::ResizeTopRightBottomLeft => arrows([
                UIPointerAccessoryPositionTopRight,
                UIPointerAccessoryPositionBottomLeft,
            ]),
            _ => UIPointerStyle::systemPointerStyle(mtm),
        }
    }
}

/// The wheel amount of a pinch that scaled by `scale`: a [`WHEEL_STEP`] away from the
/// user for every 1.2 times.
fn wheel_of_pinch(scale: f64) -> f64 {
    if scale.is_finite() && scale > 0.0 && scale != 1.0 {
        -WHEEL_STEP * scale.ln() / 1.2_f64.ln()
    } else {
        0.0
    }
}

/// The button a press began with. `UIEventButtonMask` numbers the buttons from 1 (left,
/// right, middle, then the side buttons), one bit each. A touch has none.
fn button_of(mask: UIEventButtonMask) -> PointerButton {
    let has = |number: usize| mask.0 as usize & (1 << (number - 1)) != 0;
    if has(1) {
        PointerButton::Primary
    } else if has(2) {
        PointerButton::Secondary
    } else if has(3) {
        PointerButton::Middle
    } else if has(4) {
        PointerButton::Back
    } else if has(5) {
        PointerButton::Forward
    } else {
        PointerButton::Primary
    }
}

/// Draws the commands recorded in the [`Painter`] into the current graphics context.
///
/// The whole replay sits inside one saved graphics state, so a transform or clip does
/// not outlast `drawRect:`.
pub(crate) fn replay(commands: &[DrawCommand]) {
    let Some(context) = UIGraphicsGetCurrentContext() else {
        return;
    };
    let context = Some(&*context);
    CGContext::save_g_state(context);
    let mut depth = 0_usize;
    for command in commands {
        match command {
            DrawCommand::Fill {
                path,
                paint,
                opacity,
            } => {
                let bezier = to_bezier(path);
                match paint {
                    Paint::Color(color) => {
                        ui_color(*color, *opacity).setFill();
                        bezier.fill();
                    }
                    Paint::Gradient(gradient) => {
                        fill_gradient(context, &bezier, gradient, *opacity);
                    }
                    // `Painter` は役割を色にしてから記録する。
                    Paint::Role(_) => {}
                }
            }
            DrawCommand::Stroke {
                path,
                color,
                width,
                dash,
                opacity,
            } => {
                let bezier = to_bezier(path);
                bezier.setLineWidth(*width);
                bezier.setLineCapStyle(CGLineCap::Butt);
                bezier.setLineJoinStyle(CGLineJoin::Miter);
                if !dash.is_empty() {
                    // SAFETY: `dash` は呼び出しの間生きている配列で、長さも一緒に渡す。
                    unsafe {
                        bezier.setLineDash_count_phase(dash.as_ptr(), dash.len() as isize, 0.0)
                    };
                }
                ui_color(*color, *opacity).setStroke();
                bezier.stroke();
            }
            DrawCommand::Text {
                text,
                at,
                size,
                color,
                align,
                opacity,
            } => draw_text(text, *at, *size, *color, *align, *opacity),
            DrawCommand::Image {
                bitmap,
                source,
                dest,
                opacity,
            } => draw_image(context, bitmap, *source, *dest, *opacity),
            DrawCommand::Save => {
                CGContext::save_g_state(context);
                depth += 1;
            }
            DrawCommand::Restore => {
                if depth > 0 {
                    CGContext::restore_g_state(context);
                    depth -= 1;
                }
            }
            // 今の変換の前に掛ける (`<canvas>` の transform と同じ向き)。
            DrawCommand::Transform(t) => CGContext::concat_ctm(
                context,
                CGAffineTransform {
                    a: t.a,
                    b: t.b,
                    c: t.c,
                    d: t.d,
                    tx: t.e,
                    ty: t.f,
                },
            ),
            DrawCommand::Clip(path) => to_bezier(path).addClip(),
        }
    }
    for _ in 0..=depth {
        CGContext::restore_g_state(context);
    }
}

/// Fills `bezier` with a gradient: clips to it, then draws the gradient over the clip,
/// carrying the end colors on past both ends.
fn fill_gradient(
    context: Option<&CGContext>,
    bezier: &UIBezierPath,
    gradient: &Gradient,
    opacity: f64,
) {
    let stops = gradient.stops();
    let components: Vec<f64> = stops
        .iter()
        .flat_map(|stop| {
            let (r, g, b) = stop.color.to_unit();
            [r, g, b, stop.opacity * opacity]
        })
        .collect();
    let locations: Vec<f64> = stops.iter().map(|stop| stop.offset).collect();
    // SAFETY: CoreGraphics が持つ定数の名前。
    let space = CGColorSpace::with_name(Some(unsafe { objc2_core_graphics::kCGColorSpaceSRGB }));
    // SAFETY: 成分は 1 段につき 4 つ、位置は 1 つで、どちらも呼び出しの間生きている。
    let Some(cg_gradient) = (unsafe {
        CGGradient::with_color_components(
            space.as_deref(),
            components.as_ptr(),
            locations.as_ptr(),
            stops.len(),
        )
    }) else {
        return;
    };
    let cg_gradient = Some(&*cg_gradient);
    let options = CGGradientDrawingOptions::DrawsBeforeStartLocation
        | CGGradientDrawingOptions::DrawsAfterEndLocation;
    CGContext::save_g_state(context);
    bezier.addClip();
    match gradient.shape() {
        GradientShape::Linear { start, end } => CGContext::draw_linear_gradient(
            context,
            cg_gradient,
            cg_point(start),
            cg_point(end),
            options,
        ),
        GradientShape::Radial { center, radius } => CGContext::draw_radial_gradient(
            context,
            cg_gradient,
            cg_point(center),
            0.0,
            cg_point(center),
            radius,
            options,
        ),
    }
    CGContext::restore_g_state(context);
}

/// The `UIImage` made from a [`Bitmap`], kept with it. `None` when UIKit cannot read
/// it.
struct NativeBitmap(Option<Retained<UIImage>>);

/// Draws the `source` part of the image over `dest`.
///
/// A `UIImage` made from data is as many points as it has pixels. A part on pixel
/// boundaries is cut out first, so that nothing around it bleeds in when it is scaled;
/// otherwise the whole image is drawn around it, clipped to `dest`.
fn draw_image(
    context: Option<&CGContext>,
    bitmap: &Bitmap,
    source: Rect,
    dest: Rect,
    opacity: f64,
) {
    let native =
        bitmap.native(|bitmap| {
            let bytes = match bitmap.data() {
                BitmapData::Encoded(bytes) => Some(bytes.to_vec()),
                // 画素は PNG に包み、ファイルと同じく sRGB として読ませる (`Image` と同じ)。
                BitmapData::Pixels(rgba) => {
                    naui_core::media::encode_png(bitmap.width(), bitmap.height(), rgba).ok()
                }
            };
            NativeBitmap(bytes.and_then(|bytes| {
                UIImage::initWithData(UIImage::alloc(), &NSData::with_bytes(&bytes))
            }))
        });
    let Some(image) = &native.0 else {
        return;
    };
    if source.width <= 0.0 || source.height <= 0.0 {
        return;
    }
    let to = cg_rect(dest);
    if let Some(part) = cut_out(image, source) {
        part.drawInRect_blendMode_alpha(to, CGBlendMode::Normal, opacity);
        return;
    }
    let (across, down) = (dest.width / source.width, dest.height / source.height);
    let whole = CGRect::new(
        CGPoint::new(dest.x - source.x * across, dest.y - source.y * down),
        CGSize::new(
            f64::from(bitmap.width()) * across,
            f64::from(bitmap.height()) * down,
        ),
    );
    CGContext::save_g_state(context);
    UIBezierPath::bezierPathWithRect(to).addClip();
    image.drawInRect_blendMode_alpha(whole, CGBlendMode::Normal, opacity);
    CGContext::restore_g_state(context);
}

/// The `source` part as an image of its own, sharing the pixels. `None` when it is not
/// on pixel boundaries, or the image is stored turned.
fn cut_out(image: &UIImage, source: Rect) -> Option<Retained<UIImage>> {
    let whole = |v: f64| v.fract() == 0.0;
    let on_pixels =
        whole(source.x) && whole(source.y) && whole(source.width) && whole(source.height);
    // SAFETY: 生きている画像の属性を読むだけ。
    let upright = unsafe { image.imageOrientation() } == UIImageOrientation::Up;
    if !on_pixels || !upright {
        return None;
    }
    // SAFETY: 上と同じ。
    let pixels = unsafe { image.CGImage() }?;
    let part = CGImage::with_image_in_rect(Some(&pixels), cg_rect(source))?;
    Some(UIImage::imageWithCGImage(&part))
}

fn to_bezier(path: &Path) -> Retained<UIBezierPath> {
    let bezier = UIBezierPath::bezierPath();
    for segment in path.segments() {
        match *segment {
            PathSegment::MoveTo(p) => bezier.moveToPoint(cg_point(p)),
            PathSegment::LineTo(p) => bezier.addLineToPoint(cg_point(p)),
            PathSegment::CubicTo {
                control1,
                control2,
                to,
            } => bezier.addCurveToPoint_controlPoint1_controlPoint2(
                cg_point(to),
                cg_point(control1),
                cg_point(control2),
            ),
            PathSegment::Close => bezier.closePath(),
        }
    }
    bezier
}

/// The attributes text is drawn and measured with: the system font at `size`, and
/// the color when there is one.
fn text_attributes(
    size: f64,
    fill: Option<&UIColor>,
) -> Retained<NSDictionary<NSAttributedStringKey, AnyObject>> {
    let font = UIFont::systemFontOfSize(size);
    let font_object: &AnyObject = font.as_ref();
    // SAFETY: UIKit が持つ定数の文字列を読むだけ。
    let (font_key, color_key) = unsafe { (NSFontAttributeName, NSForegroundColorAttributeName) };
    match fill {
        Some(fill) => {
            let color_object: &AnyObject = fill.as_ref();
            NSDictionary::from_slices(&[font_key, color_key], &[font_object, color_object])
        }
        None => NSDictionary::from_slices(&[font_key], &[font_object]),
    }
}

/// The width of one line of text as [`draw_text`] draws it.
pub(crate) fn text_width(text: &str, size: f64) -> f64 {
    width_of(&NSString::from_str(text), &text_attributes(size, None))
}

fn width_of(string: &NSString, attributes: &NSDictionary<NSAttributedStringKey, AnyObject>) -> f64 {
    // SAFETY: 属性は書体と色で、どちらもキーの求める型。
    unsafe { string.sizeWithAttributes(Some(attributes)) }.width
}

/// Draws one line of text. `at` is the top of the em box (see
/// [`Painter::text`](naui_core::Painter::text)), and the horizontal position follows
/// `align`.
///
/// The point given to `drawAtPoint:` is the top left of the line, whose baseline is the
/// font's whole ascender below it. That reaches higher than the em box, so the point is
/// moved up by the difference.
fn draw_text(
    text: &str,
    at: naui_core::Point,
    size: f64,
    color: Color,
    align: Align,
    opacity: f64,
) {
    let string = NSString::from_str(text);
    let fill = ui_color(color, opacity);
    let attributes = text_attributes(size, Some(&fill));
    let x = match align {
        Align::Start | Align::Fill => at.x,
        Align::Center => at.x - width_of(&string, &attributes) / 2.0,
        Align::End => at.x - width_of(&string, &attributes),
    };
    let font = UIFont::systemFontOfSize(size);
    // SAFETY: 書体の寸法を読むだけ。
    let (ascender, descender) = unsafe { (font.ascender(), font.descender()) };
    // `descender` は baseline より下を負で表す。
    let y = at.y + text_baseline_offset(size, ascender, -descender) - ascender;
    // SAFETY: 属性は書体と色で、どちらもキーの求める型。
    unsafe { string.drawAtPoint_withAttributes(CGPoint::new(x, y), Some(&attributes)) };
}

/// The color and opacity of `role` under `traits`: the dynamic color a `Label` uses.
pub(crate) fn role_color(role: TextColor, traits: &UITraitCollection) -> (Color, f64) {
    let color = crate::label::text_color(role).resolvedColorWithTraitCollection(traits);
    let (mut r, mut g, mut b, mut a) = (0.0, 0.0, 0.0, 0.0);
    // SAFETY: どのポインタも、呼び出しの間生きているローカル変数を指す。
    let read = unsafe { color.getRed_green_blue_alpha(&mut r, &mut g, &mut b, &mut a) };
    if read {
        (Color::from_unit(r, g, b), a)
    } else {
        // システムの色は RGB に直せるはず。できなければ塗らないより黒で描く。
        (Color::BLACK, 1.0)
    }
}

fn ui_color(color: Color, opacity: f64) -> Retained<UIColor> {
    let (r, g, b) = color.to_unit();
    UIColor::colorWithRed_green_blue_alpha(r, g, b, opacity)
}

fn cg_point(p: naui_core::Point) -> CGPoint {
    CGPoint::new(p.x, p.y)
}

fn cg_rect(rect: Rect) -> CGRect {
    CGRect::new(
        CGPoint::new(rect.x, rect.y),
        CGSize::new(rect.width, rect.height),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pinch_is_a_wheel_that_follows_the_fingers() {
        let scale = |amount: f64| 1.2_f64.powf(-amount / WHEEL_STEP);
        for pinch in [0.5, 1.0, 1.2, 3.0] {
            assert!((scale(wheel_of_pinch(pinch)) - pinch).abs() < 1e-9);
        }
        assert!(wheel_of_pinch(1.5) < 0.0);
        assert_eq!(wheel_of_pinch(0.0), 0.0);
    }

    #[test]
    fn a_touch_is_the_primary_button() {
        assert_eq!(
            button_of(UIEventButtonMask::empty()),
            PointerButton::Primary
        );
        assert_eq!(
            button_of(UIEventButtonMask::Secondary),
            PointerButton::Secondary
        );
        assert_eq!(
            button_of(UIEventButtonMask::from_bits_retain(1 << 3)),
            PointerButton::Back
        );
    }
}
