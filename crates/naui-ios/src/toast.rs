//! Toasts (UIKit).
//!
//! UIKit has no control equivalent to a toast. iOS's notifications are shown by the
//! system, which is different from naui's toast ("shown briefly over the screen you are
//! looking at, then goes away by itself"), so it is built by overlaying a
//! `UIVisualEffectView` on the app's `UIWindow`, above anything presented.
//!
//! An `NSTimer` counts down until it disappears. Which toast is on screen and which
//! wait is decided by [`naui_core::ToastQueue`], shared with the other backends.
//!
//! The position (six places along the top and bottom edges, inside the safe area and
//! above the keyboard), the row of action buttons and the rounded corners are decided
//! here.

use std::cell::RefCell;
use std::rc::Rc;

use naui_core::{Align, TextStyle, ToastPosition, ToastPriority, ToastQueue, ToastSlot, ToastSpec};
use objc2::rc::Retained;
use objc2::{sel, MainThreadMarker, MainThreadOnly};
use objc2_foundation::{NSArray, NSString, NSTimer};
use objc2_ui_kit::{
    NSDirectionalEdgeInsets, NSLayoutConstraint, UIAccessibilityAnnouncementNotification,
    UIAccessibilityPostNotification, UIBlurEffect, UIBlurEffectStyle, UIButton,
    UIButtonConfiguration, UIControlEvents, UILabel, UILayoutConstraintAxis, UIStackView,
    UIStackViewAlignment, UIView, UIVisualEffectView,
};

use crate::button::{configured_button, press};
use crate::label::preferred_font;
use crate::trampoline::{ActionTarget, EventHandler, ValueHandler};
use crate::window::{base_view, WeakWindow};

/// The distance from the top or bottom edge.
const EDGE_MARGIN: f64 = 16.0;
/// The margin left at the sides. On a narrow screen the text wraps.
const SIDE_MARGIN: f64 = 16.0;
/// The corner radius.
const CORNER_RADIUS: f64 = 16.0;
/// Above the views of what gets presented while it is up.
const Z_POSITION: f64 = 1000.0;
/// The name given to the overlaid view. Used to identify the toast from the native
/// side.
const IDENTIFIER: &str = "naui.toast";
/// The spacing between the text and the buttons.
const SPACING: f64 = 12.0;
/// The padding around the content.
const PADDING: NSDirectionalEdgeInsets = NSDirectionalEdgeInsets {
    top: 10.0,
    leading: 16.0,
    bottom: 10.0,
    trailing: 16.0,
};

thread_local! {
    /// The toast on screen and the ones waiting their turn.
    static QUEUE: RefCell<ToastQueue<ToastInner>> = const { RefCell::new(ToastQueue::new()) };
}

/// What is held only while it is on screen.
struct Presentation {
    /// The view overlaid on the window. It casts a shadow, so it is separate from the
    /// `UIVisualEffectView` that rounds the corners and clips the content.
    container: Retained<UIView>,
    /// The row laying out the text and the buttons horizontally.
    row: Retained<UIStackView>,
    /// The text being shown.
    label: Retained<UILabel>,
    /// The action buttons, in order.
    buttons: Vec<Retained<UIButton>>,
    /// The timer for disappearing automatically. Absent if it never disappears.
    timer: Option<Retained<NSTimer>>,
    /// The window that was in front when it came up.
    window: WeakWindow,
}

struct ToastInner {
    mtm: MainThreadMarker,
    spec: RefCell<ToastSpec>,
    shown: RefCell<Option<Presentation>>,
    /// The relays for the action buttons (one per index) and the timer. **Kept alive
    /// as long as the toast**, and the button relays only ever grow, so that
    /// dismissing it or changing the buttons from inside a relay does not free the
    /// relay that is currently running.
    action_targets: RefCell<Vec<Retained<ActionTarget>>>,
    timer_target: RefCell<Option<Retained<ActionTarget>>>,
    on_action: ValueHandler<usize>,
    on_dismiss: EventHandler,
}

impl ToastSlot for ToastInner {
    fn present(this: &Rc<Self>) -> bool {
        let (Some(host), Some(window)) = (crate::window::overlay_view(), crate::window::active())
        else {
            return false;
        };
        let presentation = Toast(this.clone()).build(&host, window.downgrade());
        *this.shown.borrow_mut() = Some(presentation);
        true
    }

    fn withdraw(this: &Rc<Self>) {
        let Some(shown) = this.shown.borrow_mut().take() else {
            return;
        };
        if let Some(timer) = shown.timer {
            timer.invalidate();
        }
        shown.container.removeFromSuperview();
    }

    fn is_stranded(this: &Rc<Self>) -> bool {
        this.shown.borrow().as_ref().is_some_and(|shown| {
            shown.container.window().is_none()
                || shown
                    .window
                    .upgrade()
                    .is_none_or(|window| !window.is_visible())
        })
    }
}

/// A transient notification (an overlaid `UIVisualEffectView`).
///
/// It is not a widget, so it does not go into containers (the same as `Dialog`).
#[derive(Clone)]
pub struct Toast(Rc<ToastInner>);

impl Toast {
    pub(crate) fn new(mtm: MainThreadMarker, message: &str) -> Self {
        let this = Self(Rc::new(ToastInner {
            mtm,
            spec: RefCell::new(ToastSpec::new(message)),
            shown: RefCell::new(None),
            action_targets: RefCell::new(Vec::new()),
            timer_target: RefCell::new(None),
            on_action: ValueHandler::default(),
            on_dismiss: EventHandler::default(),
        }));
        let for_timer = Rc::downgrade(&this.0);
        *this.0.timer_target.borrow_mut() = Some(ActionTarget::new(mtm, move || {
            if let Some(inner) = for_timer.upgrade() {
                Toast(inner).finish(None);
            }
        }));
        this
    }

    /// The relay for the button at `index`, created on first use.
    fn action_target(&self, index: usize) -> Retained<ActionTarget> {
        let mut targets = self.0.action_targets.borrow_mut();
        while targets.len() <= index {
            let i = targets.len();
            let weak = Rc::downgrade(&self.0);
            targets.push(ActionTarget::new(self.0.mtm, move || {
                if let Some(inner) = weak.upgrade() {
                    Toast(inner).finish(Some(i));
                }
            }));
        }
        targets[index].clone()
    }

    /// The string to show. Calling it while shown updates it on the spot (the time until
    /// it disappears is not restarted).
    pub fn set_message(&self, message: &str) {
        self.0.spec.borrow_mut().set_message(message);
        if let Some(shown) = self.0.shown.borrow().as_ref() {
            shown.label.setText(Some(&NSString::from_str(message)));
        }
    }

    pub fn message(&self) -> String {
        self.0.spec.borrow().message().to_string()
    }

    /// The action buttons' labels, laid out in this order. **Passing an empty list
    /// removes the buttons.**
    ///
    /// Calling it while shown replaces them on the spot.
    pub fn set_actions<S: AsRef<str>>(&self, labels: &[S]) {
        self.0.spec.borrow_mut().set_actions(labels);
        let labels = self.0.spec.borrow().actions().to_vec();
        if let Some(shown) = self.0.shown.borrow_mut().as_mut() {
            self.apply_actions(shown, &labels);
        }
    }

    /// The action buttons' labels. Empty if there are none.
    pub fn actions(&self) -> Vec<String> {
        self.0.spec.borrow().actions().to_vec()
    }

    /// Seconds until it disappears automatically. **Passing 0 means it never
    /// disappears automatically.**
    ///
    /// Takes effect from the next time it comes up.
    pub fn set_timeout(&self, seconds: f64) {
        self.0.spec.borrow_mut().set_timeout(seconds);
    }

    pub fn timeout(&self) -> f64 {
        self.0.spec.borrow().timeout()
    }

    /// How it takes its turn when shown. Takes effect from the next
    /// [`show`](Self::show).
    pub fn set_priority(&self, priority: ToastPriority) {
        self.0.spec.borrow_mut().set_priority(priority);
    }

    pub fn priority(&self) -> ToastPriority {
        self.0.spec.borrow().priority()
    }

    /// Where on the screen it appears. Takes effect from the next time it comes up.
    ///
    /// On an iPhone held upright a toast takes most of the width, so the start, center
    /// and end look much the same.
    pub fn set_position(&self, position: ToastPosition) {
        self.0.spec.borrow_mut().set_position(position);
    }

    pub fn position(&self) -> ToastPosition {
        self.0.spec.borrow().position()
    }

    /// The current settings.
    pub fn spec(&self) -> ToastSpec {
        self.0.spec.borrow().clone()
    }

    /// Called with the index of the tapped action button. Setting it again removes
    /// the previous one.
    ///
    /// Tapping it makes the toast disappear, so `on_dismiss` is called next.
    pub fn on_action(&self, f: impl FnMut(usize) + 'static) {
        self.0.on_action.put(Box::new(f));
    }

    /// Called when it disappears. Setting it again removes the previous one.
    ///
    /// It is called **when it times out** and **when it is closed by an action
    /// button**. It is not called when it is closed with [`dismiss`](Self::dismiss)
    /// or put back in the queue by a `High` toast (the same rule as
    /// [`Dialog::close`](crate::Dialog::close): the app's own actions are not
    /// notified).
    pub fn on_dismiss(&self, f: impl FnMut() + 'static) {
        self.0.on_dismiss.put(Box::new(f));
    }

    /// Shows the toast: on screen at once, or at the back of the queue (see
    /// [`naui_core::ToastQueue`]).
    pub fn show(&self) {
        let priority = self.0.spec.borrow().priority();
        ToastQueue::show(&QUEUE, &self.0, priority);
    }

    /// Closes the toast, or takes it out of the queue. `on_dismiss` is not called.
    pub fn dismiss(&self) {
        ToastQueue::remove(&QUEUE, &self.0);
    }

    /// Whether it is on screen now.
    pub fn is_visible(&self) -> bool {
        self.0.shown.borrow().is_some()
    }

    /// Whether it is waiting its turn in the queue.
    pub fn is_queued(&self) -> bool {
        ToastQueue::is_waiting_in(&QUEUE, &self.0)
    }

    /// Clicks the action button at `index` through the same path as the user's tap, so
    /// `on_action(index)` and then `on_dismiss` are called before it returns. Nothing
    /// happens unless it is on screen with a button at `index`.
    pub fn click_action(&self, index: usize) {
        // 押した中でトーストが取り下げられ `shown` を借りるので、先に取り出す。
        let button = self
            .0
            .shown
            .borrow()
            .as_ref()
            .and_then(|shown| shown.buttons.get(index).cloned());
        if let Some(button) = button {
            press(&button);
        }
    }

    /// The overlaid view. `None` if it is not on screen.
    ///
    /// Public as a backend-specific escape hatch.
    pub fn native_view(&self) -> Option<Retained<UIView>> {
        self.0
            .shown
            .borrow()
            .as_ref()
            .map(|shown| shown.container.clone())
    }

    /// Replaces the action buttons.
    fn apply_actions(&self, shown: &mut Presentation, labels: &[String]) {
        for button in shown.buttons.drain(..) {
            shown.row.removeArrangedSubview(&button);
            button.removeFromSuperview();
        }
        for (index, label) in labels.iter().enumerate() {
            let button = self.action_button(index, label);
            shown.row.addArrangedSubview(&button);
            shown.buttons.push(button);
        }
    }

    /// A button that dismisses the toast through `on_action(index)` when tapped.
    fn action_button(&self, index: usize, label: &str) -> Retained<UIButton> {
        let configuration = UIButtonConfiguration::plainButtonConfiguration(self.0.mtm);
        configuration.setTitle(Some(&NSString::from_str(label)));
        configuration.setContentInsets(NSDirectionalEdgeInsets {
            top: 6.0,
            leading: 6.0,
            bottom: 6.0,
            trailing: 6.0,
        });
        let button = configured_button(self.0.mtm, &configuration);
        // 長い文字はボタンではなく本文の側で折り返す。
        button.setContentCompressionResistancePriority_forAxis(
            1000.0,
            UILayoutConstraintAxis::Horizontal,
        );
        button.setContentHuggingPriority_forAxis(1000.0, UILayoutConstraintAxis::Horizontal);
        let target = self.action_target(index);
        // SAFETY: `invoke:` は送り手を 1 つ受け取るアクションで、的はトーストが持つ。
        unsafe {
            button.addTarget_action_forControlEvents(
                Some(&target),
                sel!(invoke:),
                UIControlEvents::TouchUpInside,
            );
        }
        button
    }

    /// Builds the view, overlays it on `host`, and starts counting down.
    fn build(&self, host: &UIView, window: WeakWindow) -> Presentation {
        let mtm = self.0.mtm;
        let spec = self.0.spec.borrow().clone();
        let container = UIView::new(mtm);
        container.setTranslatesAutoresizingMaskIntoConstraints(false);
        // SAFETY: UIView が `UIAccessibilityIdentification` で持つ、写して持つ文字列。
        let _: () = unsafe {
            objc2::msg_send![
                &*container,
                setAccessibilityIdentifier: &*NSString::from_str(IDENTIFIER)
            ]
        };
        let layer = container.layer();
        layer.setZPosition(Z_POSITION);
        layer.setShadowOpacity(0.2);
        layer.setShadowRadius(12.0);
        layer.setShadowOffset(objc2_core_foundation::CGSize::new(0.0, 4.0));

        let effect = UIBlurEffect::effectWithStyle(UIBlurEffectStyle::SystemMaterial, mtm);
        let surface =
            UIVisualEffectView::initWithEffect(UIVisualEffectView::alloc(mtm), Some(&effect));
        surface.setTranslatesAutoresizingMaskIntoConstraints(false);
        surface.setClipsToBounds(true);
        surface.layer().setCornerRadius(CORNER_RADIUS);
        container.addSubview(&surface);

        let row = UIStackView::new(mtm);
        row.setTranslatesAutoresizingMaskIntoConstraints(false);
        row.setAxis(UILayoutConstraintAxis::Horizontal);
        row.setAlignment(UIStackViewAlignment::Center);
        row.setSpacing(SPACING);
        row.setLayoutMarginsRelativeArrangement(true);
        row.setInsetsLayoutMarginsFromSafeArea(false);
        row.setDirectionalLayoutMargins(PADDING);
        surface.contentView().addSubview(&row);

        let label = UILabel::new(mtm);
        label.setNumberOfLines(0);
        // SAFETY: 空を受けない属性で、空は渡していない。
        unsafe { label.setFont(Some(&preferred_font(TextStyle::Body))) };
        label.setText(Some(&NSString::from_str(spec.message())));
        // 幅の上限 (必須) に届くまでは折り返さない。
        label.setContentCompressionResistancePriority_forAxis(
            999.0,
            UILayoutConstraintAxis::Horizontal,
        );
        row.addArrangedSubview(&label);

        let mut presentation = Presentation {
            container,
            row,
            label,
            buttons: Vec::new(),
            timer: None,
            window,
        };
        self.apply_actions(&mut presentation, spec.actions());
        let Presentation { container, row, .. } = &presentation;

        host.addSubview(container);
        let safe = host.safeAreaLayoutGuide();
        let position = spec.position();
        let vertical = if position.is_top() {
            container
                .topAnchor()
                .constraintEqualToAnchor_constant(&safe.topAnchor(), EDGE_MARGIN)
        } else {
            // キーボードが出ている間は、その上へ逃がす。
            let bottom = base_view().map_or_else(
                || safe.bottomAnchor(),
                |base| base.keyboardLayoutGuide().topAnchor(),
            );
            container
                .bottomAnchor()
                .constraintEqualToAnchor_constant(&bottom, -EDGE_MARGIN)
        };
        // 始まり・終わりは leading / trailing なので、右から左の配置では入れ替わる。
        let horizontal = match position.align() {
            Align::Start => container
                .leadingAnchor()
                .constraintEqualToAnchor_constant(&safe.leadingAnchor(), SIDE_MARGIN),
            Align::End => container
                .trailingAnchor()
                .constraintEqualToAnchor_constant(&safe.trailingAnchor(), -SIDE_MARGIN),
            _ => container
                .centerXAnchor()
                .constraintEqualToAnchor(&safe.centerXAnchor()),
        };
        let mut constraints = vec![
            vertical,
            horizontal,
            // 文字が長くても画面からはみ出さない。
            container
                .widthAnchor()
                .constraintLessThanOrEqualToAnchor_constant(
                    &safe.widthAnchor(),
                    -SIDE_MARGIN * 2.0,
                ),
        ];
        constraints.extend(pinned(&surface, container));
        constraints.extend(pinned(row, &surface.contentView()));
        NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&constraints), mtm);

        presentation.timer = self.0.timer_target.borrow().as_ref().and_then(|target| {
            // SAFETY: `invoke:` は引数を 1 つ受け取り、的はトーストが持つ。
            spec.timeout_millis().map(|_| unsafe {
                NSTimer::scheduledTimerWithTimeInterval_target_selector_userInfo_repeats(
                    spec.timeout(),
                    target,
                    sel!(invoke:),
                    None,
                    false,
                )
            })
        });
        // 画面の端に出るだけでは、読み上げの利用者に伝わらない。
        // SAFETY: この通知の引数は、読み上げる文字列。
        unsafe {
            UIAccessibilityPostNotification(
                UIAccessibilityAnnouncementNotification,
                Some(&NSString::from_str(spec.message())),
            );
        }
        presentation
    }

    /// Tells the app it disappeared by itself. `action` is the index of the action
    /// button that closed it, if one did.
    ///
    /// The next toast in the queue comes up before the app is told.
    fn finish(&self, action: Option<usize>) {
        if !self.is_visible() {
            return;
        }
        ToastQueue::remove(&QUEUE, &self.0);
        if let Some(index) = action {
            self.0.on_action.emit(index);
        }
        self.0.on_dismiss.fire();
    }
}

/// Constraints making `view` cover `around`.
fn pinned(view: &UIView, around: &UIView) -> [Retained<NSLayoutConstraint>; 4] {
    [
        view.leadingAnchor()
            .constraintEqualToAnchor(&around.leadingAnchor()),
        view.trailingAnchor()
            .constraintEqualToAnchor(&around.trailingAnchor()),
        view.topAnchor()
            .constraintEqualToAnchor(&around.topAnchor()),
        view.bottomAnchor()
            .constraintEqualToAnchor(&around.bottomAnchor()),
    ]
}
