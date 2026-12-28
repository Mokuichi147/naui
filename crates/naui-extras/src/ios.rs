//! iOS: a `UILabel` on a `UIView`.
//!
//! The host pins what it holds to its four edges, so the outer view is transparent
//! and takes the room, and lays the colored view out inside it at its own size. It
//! answers that size as its `intrinsicContentSize`, so the host fits it.
//!
//! `UIColor`'s system colors follow the appearance by themselves. The text's color
//! goes with the fill and the font with the user's text size, so both are chosen again
//! in `traitCollectionDidChange:`.

use std::cell::Cell;

use naui::{Error, NativeHost, Result, Sizing};
use objc2::rc::Retained;
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{NSObject, NSObjectProtocol, NSString};
use objc2_ui_kit::{
    NSLineBreakMode, NSObjectUIAccessibility as _, NSTextAlignment, UIAccessibilityTraitNone,
    UIAccessibilityTraitStaticText, UIColor, UIFont, UIFontMetrics, UIFontTextStyleCaption1,
    UIFontWeightMedium, UIFontWeightSemibold, UILabel, UIResponder, UITraitCollection,
    UITraitEnvironment as _, UIUserInterfaceLayoutDirection, UIView,
};

use crate::contrast::white_on;
use crate::{Look, Shape, Tone};

/// The diameter of a dot.
const DOT: f64 = 8.0;
/// The corner radius of a tag.
const TAG_RADIUS: f64 = 6.0;
/// How strongly a tag is tinted.
const TINT: f64 = 0.18;
/// The font size at the user's default text size.
const FONT_SIZE: f64 = 12.0;

/// The room around the text: (left and right, top and bottom).
fn padding(shape: Shape) -> (f64, f64) {
    match shape {
        Shape::Tag => (7.0, 3.0),
        Shape::Badge => (6.0, 2.0),
        Shape::Dot => (0.0, 0.0),
    }
}

/// The system color of the tone.
fn system_color(tone: Tone) -> Retained<UIColor> {
    match tone {
        Tone::Neutral => UIColor::systemGrayColor(),
        Tone::Accent => UIColor::tintColor(),
        Tone::Success => UIColor::systemGreenColor(),
        Tone::Warning => UIColor::systemOrangeColor(),
        Tone::Danger => UIColor::systemRedColor(),
    }
}

struct MarkState {
    shape: Cell<Shape>,
    tone: Cell<Tone>,
    /// The colored part.
    fill: Retained<UIView>,
    /// The text on it.
    text: Retained<UILabel>,
}

define_class!(
    // SAFETY: UIView はサブクラス化してよく、Drop も持たない。
    #[unsafe(super(UIView, UIResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "NauiExtrasMarkView"]
    #[ivars = MarkState]
    /// The transparent view the host holds.
    struct MarkView;

    unsafe impl NSObjectProtocol for MarkView {}

    impl MarkView {
        #[unsafe(method(intrinsicContentSize))]
        fn intrinsic_content_size(&self) -> CGSize {
            self.fitting()
        }

        #[unsafe(method(layoutSubviews))]
        fn layout_subviews(&self) {
            let _: () = unsafe { msg_send![super(self), layoutSubviews] };
            self.place();
        }

        // 明暗・コントラスト・アクセントの色・文字の大きさが変わると呼ばれる。
        #[unsafe(method(traitCollectionDidChange:))]
        fn trait_collection_did_change(&self, previous: Option<&UITraitCollection>) {
            let _: () = unsafe { msg_send![super(self), traitCollectionDidChange: previous] };
            self.paint();
            self.resized();
        }

        #[unsafe(method(tintColorDidChange))]
        fn tint_color_did_change(&self) {
            let _: () = unsafe { msg_send![super(self), tintColorDidChange] };
            self.paint();
        }
    }
);

impl MarkView {
    fn new(mtm: MainThreadMarker, look: &Look) -> Retained<Self> {
        let text = UILabel::new(mtm);
        text.setTextAlignment(NSTextAlignment::Center);
        text.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        let fill = UIView::new(mtm);
        fill.addSubview(&text);
        let this = Self::alloc(mtm).set_ivars(MarkState {
            shape: Cell::new(look.shape),
            tone: Cell::new(look.tone),
            fill,
            text,
        });
        // SAFETY: UIView の指定イニシャライザ。
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        this.addSubview(&this.ivars().fill);
        this
    }

    /// Chooses the font and the colors for the current traits.
    fn paint(&self) {
        let state = self.ivars();
        let traits = self.traitCollection();
        let (shape, tone) = (state.shape.get(), state.tone.get());
        // SAFETY: UIKit が持つ定数。
        let (weight, caption) = unsafe {
            let weight = match shape {
                Shape::Tag => UIFontWeightMedium,
                _ => UIFontWeightSemibold,
            };
            (weight, UIFontTextStyleCaption1)
        };
        let font = UIFontMetrics::metricsForTextStyle(caption)
            .scaledFontForFont_compatibleWithTraitCollection(
                &UIFont::monospacedDigitSystemFontOfSize_weight(FONT_SIZE, weight),
                Some(&traits),
            );
        // SAFETY: フォントを渡すだけ。None は渡さない。
        unsafe { state.text.setFont(Some(&font)) };

        let (fill, text) = if shape == Shape::Tag {
            let fill = match tone {
                Tone::Neutral => UIColor::tertiarySystemFillColor(),
                _ => system_color(tone).colorWithAlphaComponent(TINT),
            };
            (fill, UIColor::labelColor())
        } else {
            let fill = system_color(tone);
            let shown = if tone == Tone::Accent {
                // tintColor は特性ではなくビューの階層から決まる。
                self.tintColor().unwrap_or_else(|| fill.clone())
            } else {
                fill.clone()
            };
            let shown = shown.resolvedColorWithTraitCollection(&traits);
            let (mut red, mut green, mut blue, mut alpha) = (0.0, 0.0, 0.0, 0.0);
            // SAFETY: 書き込み先はどれもこの場の変数。
            let read = unsafe {
                shown.getRed_green_blue_alpha(&mut red, &mut green, &mut blue, &mut alpha)
            };
            let text = if !read || white_on(red, green, blue) {
                UIColor::whiteColor()
            } else {
                UIColor::blackColor()
            };
            (fill, text)
        };
        state.fill.setBackgroundColor(Some(&fill));
        // SAFETY: 色を渡すだけ。None は渡さない。
        unsafe { state.text.setTextColor(Some(&text)) };
    }

    /// The size that fits the text.
    fn fitting(&self) -> CGSize {
        let state = self.ivars();
        let shape = state.shape.get();
        if shape == Shape::Dot {
            return CGSize::new(DOT, DOT);
        }
        let text = state.text.intrinsicContentSize();
        let (x, y) = padding(shape);
        let height = text.height.ceil() + 2.0 * y;
        let width = text.width.ceil() + 2.0 * x;
        // 1 桁のバッジは円にする。
        let least = if shape == Shape::Badge { height } else { 0.0 };
        CGSize::new(width.max(least), height)
    }

    /// Puts the colored part at the leading edge, centered vertically, no larger than
    /// the room there is.
    fn place(&self) {
        let state = self.ivars();
        let shape = state.shape.get();
        let room = self.bounds().size;
        let wanted = self.fitting();
        let size = CGSize::new(wanted.width.min(room.width), wanted.height.min(room.height));
        let mirrored = self.effectiveUserInterfaceLayoutDirection()
            == UIUserInterfaceLayoutDirection::RightToLeft;
        let x = if mirrored {
            room.width - size.width
        } else {
            0.0
        };
        let y = ((room.height - size.height) / 2.0).round();
        state.fill.setFrame(CGRect::new(CGPoint::new(x, y), size));
        let (inset, _) = padding(shape);
        state.text.setFrame(CGRect::new(
            CGPoint::new(inset, 0.0),
            CGSize::new((size.width - 2.0 * inset).max(0.0), size.height),
        ));
        state.fill.layer().setCornerRadius(match shape {
            Shape::Tag => TAG_RADIUS,
            _ => size.height / 2.0,
        });
    }

    /// Tells the host that the size asked for may have changed. It compares the sizes
    /// when it lays out what it holds.
    fn resized(&self) {
        self.invalidateIntrinsicContentSize();
        self.setNeedsLayout();
        if let Some(host) = self.superview() {
            host.setNeedsLayout();
        }
    }
}

pub(crate) struct Platform {
    view: Retained<MarkView>,
}

impl Platform {
    pub(crate) fn new(host: &NativeHost, look: &Look) -> Result<Platform> {
        let mtm = MainThreadMarker::new()
            .ok_or_else(|| Error::new("make a tag or a badge", "not on the main thread"))?;
        let platform = Platform {
            view: MarkView::new(mtm, look),
        };
        platform.show(host, look);
        host.backend().set_hosted_view(Some(&platform.view));
        Ok(platform)
    }

    pub(crate) fn show(&self, _host: &NativeHost, look: &Look) {
        let state = self.view.ivars();
        state.shape.set(look.shape);
        state.tone.set(look.tone);
        state.text.setText(Some(&NSString::from_str(&look.text)));
        state.text.setHidden(look.shape == Shape::Dot);
        self.view.paint();
        self.describe(look.label.as_deref());
        self.view.resized();
    }

    /// With a description the outer view is read, as a text of its own, in place of
    /// the label inside.
    fn describe(&self, label: Option<&str>) {
        let mtm = MainThreadMarker::from(&*self.view);
        self.view.setIsAccessibilityElement(label.is_some(), mtm);
        let traits = if label.is_some() {
            // SAFETY: UIKit が持つ定数。
            unsafe { UIAccessibilityTraitStaticText }
        } else {
            // SAFETY: UIKit が持つ定数。
            unsafe { UIAccessibilityTraitNone }
        };
        self.view.setAccessibilityTraits(traits, mtm);
        let label = label.map(NSString::from_str);
        self.view.setAccessibilityLabel(label.as_deref(), mtm);
    }

    pub(crate) fn sized(&self, _sizing: Sizing) {}

    pub(crate) fn mark_size(&self) -> (f64, f64) {
        let size = self.view.ivars().fill.frame().size;
        (size.width, size.height)
    }

    pub(crate) fn shown_text(&self) -> String {
        self.view
            .ivars()
            .text
            .text()
            .map(|text| text.to_string())
            .unwrap_or_default()
    }

    pub(crate) fn is_cut_off(&self) -> bool {
        let text = &self.view.ivars().text;
        text.intrinsicContentSize().width > text.bounds().size.width + 0.5
    }

    /// The fill's color, resolved for the view's appearance.
    pub(crate) fn paint(&self) -> String {
        let Some(color) = self.view.ivars().fill.backgroundColor() else {
            return String::new();
        };
        let color = color.resolvedColorWithTraitCollection(&self.view.traitCollection());
        let (mut red, mut green, mut blue, mut alpha) = (0.0, 0.0, 0.0, 0.0);
        // SAFETY: 書き込み先はどれもこの場の変数。
        let _ =
            unsafe { color.getRed_green_blue_alpha(&mut red, &mut green, &mut blue, &mut alpha) };
        format!("[{red:.3}, {green:.3}, {blue:.3}, {alpha:.3}]")
    }

    pub(crate) fn described_as(&self) -> Option<String> {
        let mtm = MainThreadMarker::from(&*self.view);
        self.view
            .accessibilityLabel(mtm)
            .map(|label| label.to_string())
    }
}
