//! A container whose contents are shown and hidden by tapping its heading.
//!
//! UIKit has no such container outside list cells, so the heading is a `UIButton` with
//! the chevron those cells use, above a view that holds the content. A tap turns the
//! chevron and uncovers the content, as those cells do: the content has its place from
//! the start, and only what is below it moves.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use block2::RcBlock;
use naui_core::{Padding, TextColor};
use objc2::rc::Retained;
use objc2::runtime::{Bool, NSObjectProtocol as _};
use objc2::{MainThreadMarker, MainThreadOnly as _, Message as _};
use objc2_core_foundation::{CGAffineTransform, CGPoint, CGRect, CGSize};
use objc2_foundation::NSString;
use objc2_ui_kit::{
    NSObjectUIAccessibility as _, UIAccessibilityExpandedStatus,
    UIAccessibilityIsReduceMotionEnabled, UIButton, UIColor, UIControlContentHorizontalAlignment,
    UIControlEvents, UIImage, UIImageView, UIView, UIViewAnimationOptions,
};

use crate::button::{bare_configuration, configure, configured_button, press, set_text_color};
use crate::layout::{self, Arrange, Available, Container, Host, RetainView as _, Size};
use crate::trampoline::{ActionTarget, ValueHandler};
use crate::widgets::{impl_widget, Widget};

/// The gap between the heading and the content.
const SPACING: f64 = 6.0;

/// The chevron (SF Symbols). It points to where rows end (the right, or the left in a
/// right-to-left app), and is turned to point down when expanded.
const SYMBOL: &str = "chevron.forward";

/// The room for the chevron before the heading's text.
const CHEVRON_WIDTH: f64 = 16.0;
const CHEVRON_GAP: f64 = 8.0;

/// How long opening and closing takes, in seconds.
const DURATION: f64 = 0.3;

struct ExpanderInner {
    native: Retained<Container>,
    header: Retained<UIButton>,
    chevron: Retained<UIImageView>,
    /// Holds the content. Hiding this view instead of the content leaves the content's
    /// own visibility alone, also after it moved to another parent.
    body: Host,
    text: RefCell<String>,
    expanded: Cell<bool>,
    /// Counts the changes, so that the end of an overtaken animation does nothing.
    changes: Cell<u32>,
    handler: ValueHandler<bool>,
    target: RefCell<Option<Retained<ActionTarget>>>,
}

/// A container whose contents are shown and hidden by tapping its heading.
#[derive(Clone)]
pub struct Expander(Rc<ExpanderInner>);
impl_widget!(Expander);

impl ExpanderInner {
    /// The height of the heading, and where the content starts and how tall it wants to
    /// be when it is shown.
    fn heights(&self, width: f64) -> (f64, Option<(f64, f64)>) {
        let header = layout::measure(&self.header, Available::exactly(width)).1;
        let body = self.expanded.get().then(|| {
            let wanted = layout::measure(self.body.view(), Available::exactly(width)).1;
            let gap = if wanted > 0.0 { SPACING } else { 0.0 };
            (header + gap, wanted)
        });
        (header, body)
    }
}

impl Arrange for ExpanderInner {
    fn measure(&self, available: Available) -> Size {
        let offered = Available {
            height: f64::INFINITY,
            ..available
        };
        let mut width = layout::measure(&self.header, offered).0;
        if self.expanded.get() {
            width = width.max(layout::measure(self.body.view(), offered).0);
        }
        let at = if available.exact_width {
            available.width
        } else {
            width.min(available.width)
        };
        let (header, body) = self.heights(at);
        (width, body.map_or(header, |(top, height)| top + height))
    }

    fn arrange(&self, host: &UIView, (width, height): Size) {
        let (header, body) = self.heights(width);
        let rect = |y: f64, h: f64| CGRect::new(CGPoint::new(0.0, y), CGSize::new(width, h));
        layout::place(host, &self.header, rect(0.0, header));
        let chevron = self
            .chevron
            .sizeThatFits(CGSize::new(CHEVRON_WIDTH, header));
        layout::place(
            host,
            &self.chevron,
            CGRect::new(
                CGPoint::new(
                    (CHEVRON_WIDTH - chevron.width) / 2.0,
                    (header - chevron.height) / 2.0,
                ),
                chevron,
            ),
        );
        if let Some((top, _)) = body {
            layout::place(host, self.body.view(), rect(top, (height - top).max(0.0)));
        }
    }
}

impl Expander {
    pub(crate) fn new(mtm: MainThreadMarker, text: &str) -> Self {
        let configuration = bare_configuration(mtm, text, "");
        let mut insets = configuration.contentInsets();
        insets.leading = CHEVRON_WIDTH + CHEVRON_GAP;
        configuration.setContentInsets(insets);
        let header = configured_button(mtm, &configuration);
        let image = UIImage::systemImageNamed(&NSString::from_str(SYMBOL));
        let chevron = UIImageView::initWithImage(UIImageView::alloc(mtm), image.as_deref());
        // SAFETY: 空を受けない属性で、空は渡していない (下の set_enabled も同じ)。
        unsafe { chevron.setTintColor(Some(&UIColor::labelColor())) };
        header.setContentHorizontalAlignment(UIControlContentHorizontalAlignment::Leading);
        let inner = Rc::new(ExpanderInner {
            native: Container::new(mtm),
            header,
            chevron,
            body: Host::new(mtm, Padding::ZERO, true),
            text: RefCell::new(text.to_owned()),
            expanded: Cell::new(false),
            changes: Cell::new(0),
            handler: ValueHandler::default(),
            target: RefCell::new(None),
        });
        inner
            .native
            .set_arrange(Rc::downgrade(&inner) as Weak<dyn Arrange>);
        inner.native.addSubview(&inner.header);
        inner.native.addSubview(&inner.chevron);
        inner.native.addSubview(inner.body.view());
        crate::interaction::set_accessible_target(&inner.native, &inner.header);
        let weak = Rc::downgrade(&inner);
        let target =
            ActionTarget::on_control(&inner.header, UIControlEvents::TouchUpInside, move || {
                if let Some(inner) = weak.upgrade() {
                    let this = Expander(inner);
                    let expanded = !this.is_expanded();
                    this.show(expanded, true);
                    this.0.handler.emit(expanded);
                }
            });
        *inner.target.borrow_mut() = Some(target);
        let this = Self(inner);
        this.show_state();
        this.settle();
        this
    }

    /// The heading text.
    pub fn text(&self) -> String {
        self.0.text.borrow().clone()
    }

    pub fn set_text(&self, text: &str) {
        *self.0.text.borrow_mut() = text.to_owned();
        configure(&self.0.header, |configuration| {
            configuration.setTitle(Some(&NSString::from_str(text)));
        });
    }

    /// The heading's color role. The default is [`TextColor::Default`].
    ///
    /// Only the text takes the color, not the chevron. While disabled, the text has the
    /// disabled look.
    pub fn set_color(&self, color: TextColor) {
        set_text_color(&self.0.header, color);
    }

    /// Whether it is expanded.
    pub fn is_expanded(&self) -> bool {
        self.0.expanded.get()
    }

    /// Expands or collapses it from code. `on_toggle` is not called.
    pub fn set_expanded(&self, expanded: bool) {
        self.show(expanded, false);
    }

    fn show(&self, expanded: bool, animated: bool) {
        if self.0.expanded.replace(expanded) == expanded {
            return;
        }
        let change = self.0.changes.get().wrapping_add(1);
        self.0.changes.set(change);
        let native = &self.0.native;
        let animated = animated
            && native.window().is_some()
            && !crate::window::is_testing()
            && !UIAccessibilityIsReduceMotionEnabled();
        if !animated {
            self.show_state();
            self.settle();
            return;
        }
        let mtm = MainThreadMarker::from(&***native);
        let body = self.0.body.view();
        if expanded {
            // 中身は、動き始める前に最終の場所と大きさで組んでおく。動きの中で初めて
            // 組むと、子が左上の隅から飛んでくる。
            UIView::performWithoutAnimation(
                &RcBlock::new({
                    let inner = self.0.clone();
                    move || {
                        let body = inner.body.view();
                        let width = inner.native.bounds().size.width;
                        if let (_, Some((top, height))) = inner.heights(width) {
                            let frame =
                                CGRect::new(CGPoint::new(0.0, top), CGSize::new(width, height));
                            layout::place(&inner.native, body, frame);
                        }
                        body.setHidden(false);
                        body.layoutIfNeeded();
                    }
                }),
                mtm,
            );
        }
        body.setHidden(false);
        native.setClipsToBounds(true);
        let this = self.clone();
        let animations = RcBlock::new(move || {
            this.show_state();
            let body = this.0.body.view();
            body.setAlpha(if this.is_expanded() { 1.0 } else { 0.0 });
            // 下に並ぶものも同じ動きで送る。
            let mut root = this.0.native.retain_view();
            while let Some(parent) = root.superview() {
                root = parent;
            }
            root.layoutIfNeeded();
        });
        let this = self.clone();
        let done = RcBlock::new(move |_: Bool| {
            if this.0.changes.get() == change {
                this.settle();
            }
        });
        UIView::animateWithDuration_delay_options_animations_completion(
            DURATION,
            0.0,
            UIViewAnimationOptions::BeginFromCurrentState
                | UIViewAnimationOptions::AllowUserInteraction,
            &animations,
            Some(&done),
            mtm,
        );
    }

    /// Leaves the views as they are between changes.
    fn settle(&self) {
        let body = self.0.body.view();
        let expanded = self.is_expanded();
        body.setHidden(!expanded);
        // 閉じている間から透明にしておく。動きはいま見えている状態から始まるので、
        // 開く直前に透明にしても効かない。
        body.setAlpha(if expanded { 1.0 } else { 0.0 });
        self.0.native.setClipsToBounds(false);
    }

    /// Writes the expanded state to the views.
    fn show_state(&self) {
        let expanded = self.0.expanded.get();
        let body = self.0.body.view();
        if !expanded {
            // 隠れた入力欄へ打ち続けられないようにする。
            if let Some(focused) = crate::keys::first_responder_in(body) {
                focused.resignFirstResponder();
            }
        }
        // 下を指すまで 4 分の 1 回す。右から左の言語では逆へ回る。
        let turn = match (expanded, layout::is_rtl(&self.0.native)) {
            (false, _) => 0.0,
            (true, false) => 1.0,
            (true, true) => -1.0,
        };
        self.0.chevron.setTransform(CGAffineTransform {
            a: 1.0 - f64::abs(turn),
            b: turn,
            c: -turn,
            d: 1.0 - f64::abs(turn),
            tx: 0.0,
            ty: 0.0,
        });
        // 開閉の状態を読み上げに伝える口は iOS 18 から。
        if self
            .0
            .header
            .respondsToSelector(objc2::sel!(setAccessibilityExpandedStatus:))
        {
            let status = if expanded {
                UIAccessibilityExpandedStatus::Expanded
            } else {
                UIAccessibilityExpandedStatus::Collapsed
            };
            let mtm = MainThreadMarker::from(&*self.0.header);
            self.0.header.setAccessibilityExpandedStatus(status, mtm);
        }
        layout::invalidate(&self.0.native);
    }

    /// Whether the heading can be tapped. The content is not affected.
    pub fn set_enabled(&self, enabled: bool) {
        self.0.header.setEnabled(enabled);
        let color = if enabled {
            UIColor::labelColor()
        } else {
            UIColor::tertiaryLabelColor()
        };
        unsafe { self.0.chevron.setTintColor(Some(&color)) };
    }

    /// The contents to collapse. Each call replaces them.
    pub fn set_child(&self, child: &dyn Widget) {
        self.0.body.set(Some(child));
    }

    /// Called with the new state every time the user expands or collapses it.
    pub fn on_toggle(&self, f: impl FnMut(bool) + 'static) {
        self.0.handler.put(Box::new(f));
    }

    /// Taps the heading through the same path as a user's tap (for tests and
    /// automation). Does nothing while disabled.
    pub fn click(&self) {
        press(&self.0.header);
    }

    /// The heading button. Public as a backend-specific escape hatch.
    pub fn native_header(&self) -> Retained<UIButton> {
        self.0.header.retain()
    }
}
