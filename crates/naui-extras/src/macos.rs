//! macOS: an `NSTextField` label on a layer-backed `NSView`.
//!
//! The host pins what it holds to its four edges, so the outer view is transparent
//! and takes the room, and lays the colored view out inside it at its own size. It
//! answers that size as its `intrinsicContentSize`, so the host fits it.
//!
//! A layer keeps a `CGColor`, which does not follow the appearance. The colored view
//! sets it in `updateLayer`, which AppKit calls again, with the view's appearance
//! current, when the appearance changes.

use std::cell::Cell;

use naui::{Error, NativeHost, Result, Sizing};
use objc2::rc::Retained;
use objc2::runtime::NSObjectProtocol;
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAccessibility, NSAccessibilityStaticTextRole, NSColor, NSColorSpace, NSFont,
    NSFontWeightMedium, NSFontWeightSemibold, NSLayoutConstraintOrientation, NSLineBreakMode,
    NSTextField, NSUserInterfaceLayoutDirection, NSView,
};
use objc2_core_graphics::CGColor;
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

use crate::contrast::white_on;
use crate::{Look, Shape, Tone};

/// The diameter of a dot.
const DOT: f64 = 8.0;
/// The corner radius of a tag.
const TAG_RADIUS: f64 = 5.0;
/// How strongly a tag is tinted.
const TINT: f64 = 0.18;

/// The room around the text: (left and right, top and bottom).
fn padding(shape: Shape) -> (f64, f64) {
    match shape {
        Shape::Tag => (6.0, 2.0),
        Shape::Badge => (4.0, 1.0),
        Shape::Dot => (0.0, 0.0),
    }
}

/// The system color of the tone.
fn system_color(tone: Tone) -> Retained<NSColor> {
    match tone {
        Tone::Neutral => NSColor::systemGrayColor(),
        Tone::Accent => NSColor::controlAccentColor(),
        Tone::Success => NSColor::systemGreenColor(),
        Tone::Warning => NSColor::systemOrangeColor(),
        Tone::Danger => NSColor::systemRedColor(),
    }
}

struct FillState {
    shape: Cell<Shape>,
    tone: Cell<Tone>,
    /// The text on it, whose color goes with the fill. A subview.
    text: Retained<NSTextField>,
}

define_class!(
    // SAFETY: NSView はサブクラス化してよく、Drop も持たない。
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "NauiExtrasFillView"]
    #[ivars = FillState]
    /// The colored part.
    struct FillView;

    unsafe impl NSObjectProtocol for FillView {}

    impl FillView {
        #[unsafe(method(wantsUpdateLayer))]
        fn wants_update_layer(&self) -> bool {
            true
        }

        #[unsafe(method(updateLayer))]
        fn update_layer(&self) {
            self.paint();
        }
    }
);

impl FillView {
    fn new(mtm: MainThreadMarker, look: &Look) -> Retained<Self> {
        let text = NSTextField::labelWithString(&NSString::from_str(&look.text), mtm);
        text.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        let this = Self::alloc(mtm).set_ivars(FillState {
            shape: Cell::new(look.shape),
            tone: Cell::new(look.tone),
            text,
        });
        // SAFETY: NSView の指定イニシャライザ。
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        this.setWantsLayer(true);
        this.addSubview(&this.ivars().text);
        this
    }

    /// Writes the colors into the layer. Runs with the view's appearance current.
    fn paint(&self) {
        let state = self.ivars();
        let Some(layer) = self.layer() else {
            return;
        };
        let (shape, tone) = (state.shape.get(), state.tone.get());
        let (fill, text) = if shape == Shape::Tag {
            let fill = match tone {
                Tone::Neutral => NSColor::labelColor().colorWithAlphaComponent(0.1),
                _ => system_color(tone).colorWithAlphaComponent(TINT),
            };
            (fill, NSColor::labelColor())
        } else {
            let fill = system_color(tone);
            // 色の成分は、いまの外観で sRGB に解決してから読む。
            let white = fill
                .colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())
                .is_none_or(|rgb| {
                    white_on(
                        rgb.redComponent(),
                        rgb.greenComponent(),
                        rgb.blueComponent(),
                    )
                });
            let text = if white {
                NSColor::whiteColor()
            } else {
                NSColor::blackColor()
            };
            (fill, text)
        };
        layer.setBackgroundColor(Some(&fill.CGColor()));
        layer.setCornerRadius(match shape {
            Shape::Tag => TAG_RADIUS,
            _ => self.bounds().size.height / 2.0,
        });
        if state.text.textColor().as_deref() != Some(&*text) {
            state.text.setTextColor(Some(&text));
        }
    }

    /// The size that fits the text.
    fn fitting(&self) -> NSSize {
        let state = self.ivars();
        let shape = state.shape.get();
        if shape == Shape::Dot {
            return NSSize::new(DOT, DOT);
        }
        let text = state.text.intrinsicContentSize();
        let (x, y) = padding(shape);
        let height = text.height.ceil() + 2.0 * y;
        let width = text.width.ceil() + 2.0 * x;
        // 1 桁のバッジは円にする。
        let least = if shape == Shape::Badge { height } else { 0.0 };
        NSSize::new(width.max(least), height)
    }
}

define_class!(
    // SAFETY: NSView はサブクラス化してよく、Drop も持たない。
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "NauiExtrasMarkView"]
    #[ivars = Retained<FillView>]
    /// The transparent view the host holds.
    struct MarkView;

    unsafe impl NSObjectProtocol for MarkView {}

    impl MarkView {
        #[unsafe(method(intrinsicContentSize))]
        fn intrinsic_content_size(&self) -> NSSize {
            self.ivars().fitting()
        }

        #[unsafe(method(layout))]
        fn layout(&self) {
            let _: () = unsafe { msg_send![super(self), layout] };
            self.place();
        }
    }
);

impl MarkView {
    fn new(mtm: MainThreadMarker, fill: Retained<FillView>) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(fill);
        // SAFETY: NSView の指定イニシャライザ。
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        this.addSubview(this.ivars());
        this
    }

    /// Puts the colored part at the leading edge, centered vertically, no larger than
    /// the room there is.
    fn place(&self) {
        let fill = self.ivars();
        let room = self.bounds().size;
        let wanted = fill.fitting();
        let size = NSSize::new(wanted.width.min(room.width), wanted.height.min(room.height));
        let x =
            if self.userInterfaceLayoutDirection() == NSUserInterfaceLayoutDirection::RightToLeft {
                room.width - size.width
            } else {
                0.0
            };
        let y = ((room.height - size.height) / 2.0).round();
        fill.setFrame(NSRect::new(NSPoint::new(x, y), size));

        let state = fill.ivars();
        let (inset, _) = padding(state.shape.get());
        let text = state.text.intrinsicContentSize();
        let width = text.width.ceil().min((size.width - 2.0 * inset).max(0.0));
        let height = text.height.ceil();
        // intrinsicContentSize は配置矩形の大きさで、欄の枠はそれより左右に 2 ずつ広い。
        // 枠にそのまま使うと、入りきる文字まで省略記号で切られる。
        let place = state.text.frameForAlignmentRect(NSRect::new(
            NSPoint::new(
                (size.width - width) / 2.0,
                ((size.height - height) / 2.0).round(),
            ),
            NSSize::new(width, height),
        ));
        state.text.setFrame(place);
        // 角の丸みは高さで決まる。
        fill.setNeedsDisplay(true);
    }
}

pub(crate) struct Platform {
    view: Retained<MarkView>,
}

impl Platform {
    pub(crate) fn new(host: &NativeHost, look: &Look) -> Result<Platform> {
        let mtm = MainThreadMarker::new()
            .ok_or_else(|| Error::new("make a tag or a badge", "not on the main thread"))?;
        let view = MarkView::new(mtm, FillView::new(mtm, look));
        let platform = Platform { view };
        platform.show(host, look);
        platform.sized(Sizing::new());
        host.backend().set_hosted_view(Some(&platform.view));
        Ok(platform)
    }

    fn fill(&self) -> &FillView {
        self.view.ivars()
    }

    pub(crate) fn show(&self, _host: &NativeHost, look: &Look) {
        let fill = self.fill();
        let state = fill.ivars();
        state.shape.set(look.shape);
        state.tone.set(look.tone);
        let size = NSFont::smallSystemFontSize();
        // SAFETY: AppKit が持つ定数。
        let font = unsafe {
            if look.shape == Shape::Tag {
                NSFont::systemFontOfSize_weight(size, NSFontWeightMedium)
            } else {
                NSFont::monospacedDigitSystemFontOfSize_weight(size, NSFontWeightSemibold)
            }
        };
        state.text.setFont(Some(&font));
        state.text.setStringValue(&NSString::from_str(&look.text));
        state.text.setHidden(look.shape == Shape::Dot);
        self.describe(look.label.as_deref());
        fill.setNeedsDisplay(true);

        // 要る大きさが変わったことを親の連なりへ伝える。伝えないと、`Grid` の
        // `Auto` の行や列が前の大きさのまま残る (naui の Label と同じ)。
        let mut current: Option<Retained<NSView>> = Some(self.view.clone().into_super());
        while let Some(view) = current {
            view.invalidateIntrinsicContentSize();
            view.setNeedsLayout(true);
            // SAFETY: メインスレッドで、生きているビューの親を読むだけ。
            current = unsafe { view.superview() };
        }
    }

    /// With a description the outer view is read, as a text of its own, in place of
    /// the text field inside.
    fn describe(&self, label: Option<&str>) {
        let text = &self.fill().ivars().text;
        let described = label.is_some();
        self.view.setAccessibilityElement(described);
        // SAFETY: AppKit が持つ定数。
        self.view
            .setAccessibilityRole(described.then_some(unsafe { NSAccessibilityStaticTextRole }));
        let label = label.map(NSString::from_str);
        // SAFETY: 静的テキストの値は NSString。
        unsafe {
            self.view
                .setAccessibilityValue(label.as_deref().map(|label| label.as_ref()));
        }
        // 読み上げられるのは欄ではなくセルの方。欄を要素にすると、役割の無い要素が増える。
        if let Some(cell) = text.cell() {
            cell.setAccessibilityElement(!described);
        }
    }

    /// Along an axis that fills its parent, the view must not hold on to its own size.
    pub(crate) fn sized(&self, sizing: Sizing) {
        for (orientation, length) in [
            (NSLayoutConstraintOrientation::Horizontal, sizing.width),
            (NSLayoutConstraintOrientation::Vertical, sizing.height),
        ] {
            // naui のウィジェットの Fill と Auto と同じ値。
            let priority = if length.is_fill() { 1.0 } else { 750.0 };
            self.view
                .setContentHuggingPriority_forOrientation(priority, orientation);
            self.view
                .setContentCompressionResistancePriority_forOrientation(priority, orientation);
        }
    }

    pub(crate) fn mark_size(&self) -> (f64, f64) {
        let size = self.fill().frame().size;
        (size.width, size.height)
    }

    pub(crate) fn shown_text(&self) -> String {
        self.fill().ivars().text.stringValue().to_string()
    }

    pub(crate) fn is_cut_off(&self) -> bool {
        let text = &self.fill().ivars().text;
        // 全部見えているときは空の矩形が返る。
        text.cell().is_some_and(|cell| {
            cell.expansionFrameWithFrame_inView(text.bounds(), text)
                .size
                .width
                > 0.0
        })
    }

    /// The layer's color.
    pub(crate) fn paint(&self) -> String {
        // 隠れた窓では AppKit が描きに来ないので、ここで描かせる。
        self.fill().display();
        let color = self
            .fill()
            .layer()
            .and_then(|layer| layer.backgroundColor());
        let Some(color) = color else {
            return String::new();
        };
        let count = CGColor::number_of_components(Some(&color));
        let components = CGColor::components(Some(&color));
        if components.is_null() {
            return String::new();
        }
        // SAFETY: CGColor が持つ `count` 個の成分を、生きている間に読む。
        let components = unsafe { std::slice::from_raw_parts(components, count) };
        format!("{components:.3?}")
    }

    pub(crate) fn described_as(&self) -> Option<String> {
        let value = self.view.accessibilityValue()?;
        value
            .downcast::<NSString>()
            .ok()
            .map(|value| value.to_string())
    }
}
