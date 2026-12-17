//! Color picking (`UIColorWell`).
//!
//! Tapping it opens the system color picker, and the chosen color comes back as the
//! control's event. The picker's contents — grid, spectrum, sliders, eyedropper — are
//! all UIKit's own.
//!
//! Transparency is not handled, so `supportsAlpha` is off (since [`Color`] holds
//! only opaque colors).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use naui_core::Color;
use objc2::rc::Retained;
use objc2::MainThreadMarker;
use objc2_ui_kit::{UIColor, UIColorWell, UIControlEvents};

use crate::trampoline::{ActionTarget, ValueHandler};
use crate::widgets::impl_widget;

struct ColorPickerInner {
    native: Retained<UIColorWell>,
    value: Cell<Color>,
    handler: ValueHandler<Color>,
    target: RefCell<Option<Retained<ActionTarget>>>,
}

/// A control for picking a color (`UIColorWell`).
///
/// Its value right after creation is black ([`Color::BLACK`]).
#[derive(Clone)]
pub struct ColorPicker(Rc<ColorPickerInner>);
impl_widget!(ColorPicker);

impl ColorPicker {
    pub(crate) fn new(mtm: MainThreadMarker) -> Self {
        let native = UIColorWell::new(mtm);
        native.setSupportsAlpha(false);
        let this = Self(Rc::new(ColorPickerInner {
            native,
            value: Cell::new(Color::BLACK),
            handler: ValueHandler::default(),
            target: RefCell::new(None),
        }));
        this.set_value(Color::BLACK);
        let weak = Rc::downgrade(&this.0);
        let target =
            ActionTarget::on_control(&this.0.native, UIControlEvents::ValueChanged, move || {
                let Some(this) = weak.upgrade().map(ColorPicker) else {
                    return;
                };
                if !this.0.native.isEnabled() {
                    // 無効にした後も、開いたままの選択画面からは色が届く。
                    this.set_value(this.value());
                    return;
                }
                if let Some(color) = this.0.native.selectedColor() {
                    let color = from_ui_color(&color);
                    this.0.value.set(color);
                    this.0.handler.emit(color);
                }
            });
        *this.0.target.borrow_mut() = Some(target);
        this
    }

    /// The currently selected color.
    pub fn value(&self) -> Color {
        self.0.value.get()
    }

    /// Replaces the color from code. `on_change` is not called.
    pub fn set_value(&self, color: Color) {
        self.0.value.set(color);
        self.0.native.setSelectedColor(Some(&to_ui_color(color)));
    }

    /// Sets the color through the same path as a user's pick and notifies once.
    pub fn pick(&self, color: Color) {
        self.set_value(color);
        self.0.handler.emit(color);
    }

    /// While disabled, the well cannot be tapped, and what is picked in a color picker
    /// that is still open is ignored.
    pub fn set_enabled(&self, enabled: bool) {
        self.0.native.setEnabled(enabled);
    }

    /// Called with the new color every time the color changes.
    pub fn on_change(&self, f: impl FnMut(Color) + 'static) {
        self.0.handler.put(Box::new(f));
    }

    /// The color well itself. Public as a backend-specific escape hatch.
    pub fn native_well(&self) -> Retained<UIColorWell> {
        self.0.native.clone()
    }
}

/// Reads a `UIColor` as sRGB. Components beyond sRGB (Display P3) are cut off, and
/// colors that cannot be converted are treated as black.
fn from_ui_color(color: &UIColor) -> Color {
    let (mut r, mut g, mut b, mut a) = (0.0, 0.0, 0.0, 0.0);
    // SAFETY: どれも書き込める値への、呼び出しの間だけのポインタ。
    let read = unsafe { color.getRed_green_blue_alpha(&mut r, &mut g, &mut b, &mut a) };
    if read {
        Color::from_unit(r, g, b)
    } else {
        Color::BLACK
    }
}

fn to_ui_color(color: Color) -> Retained<UIColor> {
    let (r, g, b) = color.to_unit();
    UIColor::colorWithRed_green_blue_alpha(r, g, b, 1.0)
}
