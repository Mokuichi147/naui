//! A frame with a heading around related controls, and a thin dividing line.
//!
//! UIKit has no group box. The frame is a rounded, lightly filled view and the heading
//! sits above it, the way a section of a grouped list looks.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use naui_core::{Orientation, Padding, Sizing, TextColor, TextStyle, DEFAULT_GROUP_PADDING};
use objc2::rc::Retained;
use objc2::MainThreadMarker;
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_ui_kit::{UIColor, UIView};

use crate::label::Label;
use crate::layout::{self, Arrange, Available, Container, Host, Size};
use crate::widgets::{impl_widget, Widget};

/// A separator's thickness.
const THICKNESS: f64 = 1.0;

struct SeparatorInner {
    native: Retained<UIView>,
}

/// A thin line that divides controls (a `UIView` in the system's separator color).
#[derive(Clone)]
pub struct Separator(Rc<SeparatorInner>);
impl_widget!(Separator);

impl Separator {
    pub(crate) fn new(mtm: MainThreadMarker, orientation: Orientation) -> Self {
        let native = UIView::new(mtm);
        native.setUserInteractionEnabled(false);
        native.setBackgroundColor(Some(&UIColor::separatorColor()));
        let vertical = orientation.is_vertical();
        layout::set_natural(&native, move |_| {
            if vertical {
                (THICKNESS, 0.0)
            } else {
                (0.0, THICKNESS)
            }
        });
        // 線の向きには、頼まれなくても伸びる。
        layout::apply_sizing(
            &native,
            if vertical {
                Sizing::fill_height()
            } else {
                Sizing::fill_width()
            },
        );
        Self(Rc::new(SeparatorInner { native }))
    }
}

/// The space between the heading and the frame.
const HEADING_SPACING: f64 = 6.0;

/// The heading's color unless the app sets a role: dimmed, like a grouped list's
/// section headers.
const HEADING_COLOR: TextColor = TextColor::Secondary;

/// How far the heading is inset from the frame's edge.
const HEADING_INSET: f64 = 12.0;

/// The roundness of the frame's corners, that of a grouped list's sections.
const CORNER_RADIUS: f64 = 10.0;

struct GroupInner {
    native: Retained<Container>,
    heading: Label,
    frame: Host,
    text: RefCell<String>,
    /// Whether there is a heading.
    titled: Cell<bool>,
}

/// A frame with a heading around related controls.
#[derive(Clone)]
pub struct Group(Rc<GroupInner>);
impl_widget!(Group);

impl GroupInner {
    /// The size of the heading, the gap below it included.
    fn heading_size(&self, width: f64) -> Size {
        if !self.titled.get() {
            return (0.0, 0.0);
        }
        let room = (width - HEADING_INSET * 2.0).max(0.0);
        let (width, height) =
            layout::measure(&self.heading.native_view(), Available::at_most(room));
        (width + HEADING_INSET * 2.0, height + HEADING_SPACING)
    }
}

impl Arrange for GroupInner {
    fn measure(&self, available: Available) -> Size {
        let heading = self.heading_size(available.width);
        let frame = layout::measure(
            self.frame.view(),
            Available {
                height: (available.height - heading.1).max(0.0),
                ..available
            },
        );
        (heading.0.max(frame.0), heading.1 + frame.1)
    }

    fn arrange(&self, host: &UIView, (width, height): Size) {
        let top = self.heading_size(width).1;
        if self.titled.get() {
            layout::place(
                host,
                &self.heading.native_view(),
                CGRect::new(
                    CGPoint::new(HEADING_INSET, 0.0),
                    CGSize::new(
                        (width - HEADING_INSET * 2.0).max(0.0),
                        (top - HEADING_SPACING).max(0.0),
                    ),
                ),
            );
        }
        layout::place(
            host,
            self.frame.view(),
            CGRect::new(
                CGPoint::new(0.0, top),
                CGSize::new(width, (height - top).max(0.0)),
            ),
        );
    }
}

impl Group {
    pub(crate) fn new(mtm: MainThreadMarker, text: &str) -> Self {
        let heading = Label::new(mtm, "");
        heading.set_style(TextStyle::Caption);
        heading.set_color(HEADING_COLOR);
        heading.set_wrap(true);
        let frame = Host::new(mtm, DEFAULT_GROUP_PADDING, true);
        // 透ける塗りなので、入れ子にしても枠の違いが見える。
        frame
            .view()
            .setBackgroundColor(Some(&UIColor::quaternarySystemFillColor()));
        frame.view().layer().setCornerRadius(CORNER_RADIUS);
        let inner = Rc::new(GroupInner {
            native: Container::new(mtm),
            heading,
            frame,
            text: RefCell::new(String::new()),
            titled: Cell::new(false),
        });
        inner
            .native
            .set_arrange(Rc::downgrade(&inner) as Weak<dyn Arrange>);
        inner.native.addSubview(inner.frame.view());
        inner.native.addSubview(&inner.heading.native_view());
        let this = Self(inner);
        this.set_text(text);
        this
    }

    /// The heading text. Empty when there is none.
    pub fn text(&self) -> String {
        self.0.text.borrow().clone()
    }

    /// The heading text. An empty string removes the heading, leaving only the frame.
    pub fn set_text(&self, text: &str) {
        *self.0.text.borrow_mut() = text.to_owned();
        self.0.titled.set(!text.is_empty());
        self.0.heading.set_text(text);
        self.0.heading.native_view().setHidden(text.is_empty());
        layout::invalidate(&self.0.native);
    }

    /// The heading's color role. The default is [`TextColor::Default`].
    ///
    /// The default is the dimmed color of a grouped list's section headers.
    pub fn set_color(&self, color: TextColor) {
        self.0.heading.set_color(match color {
            TextColor::Default => HEADING_COLOR,
            role => role,
        });
    }

    /// The space between the frame and the content. The default is
    /// [`DEFAULT_GROUP_PADDING`](naui_core::DEFAULT_GROUP_PADDING).
    ///
    /// `start` is the side where the content starts: the right in a right-to-left
    /// layout.
    pub fn set_padding(&self, padding: Padding) {
        self.0.frame.set_padding(padding);
    }

    /// The content inside the frame. Each call replaces it.
    ///
    /// The content fills the inside of the frame.
    pub fn set_child(&self, child: &dyn Widget) {
        self.0.frame.set(Some(child));
    }

    /// The view that draws the frame. Public as a backend-specific escape hatch.
    pub fn native_frame(&self) -> Retained<UIView> {
        Retained::into_super(self.0.frame.view().clone())
    }
}
