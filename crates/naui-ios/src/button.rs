//! Push buttons, check boxes and switches.

use std::cell::Cell;
use std::rc::Rc;

use naui_core::{ButtonRole, TextColor, ToolbarIcon};
use objc2::rc::Retained;
use objc2::MainThreadMarker;
use objc2_foundation::NSString;
use objc2_ui_kit::{
    NSDirectionalEdgeInsets, NSLineBreakMode, NSObjectUIAccessibility, UIAccessibilityTraitButton,
    UIAccessibilityTraitNotEnabled, UIAccessibilityTraitSelected, UIAccessibilityTraits, UIButton,
    UIButtonConfiguration, UIColor, UIControlContentHorizontalAlignment, UIControlEvents, UIImage,
    UIImageRenderingMode, UISwitch,
};

use crate::interaction;
use crate::label::{text_color, Label};
use crate::layout::{self, Container};
use crate::row::Row;
use crate::trampoline::{ActionTarget, EventHandler, ValueHandler};
use crate::widgets::{impl_widget, Widget};

/// A button drawn from `configuration`.
pub(crate) fn configured_button(
    mtm: MainThreadMarker,
    configuration: &UIButtonConfiguration,
) -> Retained<UIButton> {
    let button = UIButton::new(mtm);
    button.setConfiguration(Some(configuration));
    button
}

/// Rewrites a button's configuration.
pub(crate) fn configure(button: &UIButton, change: impl FnOnce(&UIButtonConfiguration)) {
    if let Some(configuration) = button.configuration() {
        change(&configuration);
        button.setConfiguration(Some(&configuration));
        layout::invalidate(button);
    }
}

/// Presses a button as a tap does. Nothing happens while it is disabled.
pub(crate) fn press(button: &UIButton) {
    if button.isEnabled() {
        button.sendActionsForControlEvents(UIControlEvents::TouchUpInside);
    }
}

// ----------------------------------------------------------------- Button

struct ButtonInner {
    native: Retained<UIButton>,
    handler: Rc<EventHandler>,
    _target: Retained<ActionTarget>,
    text: std::cell::RefCell<String>,
    icon: Cell<Option<ToolbarIcon>>,
}

/// A push button (`UIButton`).
#[derive(Clone)]
pub struct Button(Rc<ButtonInner>);
impl_widget!(Button);

impl Button {
    pub(crate) fn new(mtm: MainThreadMarker, text: &str) -> Self {
        let configuration = configuration_for(ButtonRole::Normal, mtm);
        configuration.setTitle(Some(&NSString::from_str(text)));
        let native = configured_button(mtm, &configuration);
        let handler: Rc<EventHandler> = Rc::default();
        let target = ActionTarget::on_control(&native, UIControlEvents::TouchUpInside, {
            let handler = handler.clone();
            move || handler.fire()
        });
        Self(Rc::new(ButtonInner {
            native,
            handler,
            _target: target,
            text: std::cell::RefCell::new(text.to_string()),
            icon: Cell::new(None),
        }))
    }

    pub fn set_text(&self, text: &str) {
        if self.0.text.replace(text.to_string()) == text {
            return;
        }
        configure(&self.0.native, |configuration| {
            configuration.setTitle(Some(&NSString::from_str(text)));
        });
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.0.native.setEnabled(enabled);
    }

    /// An SF Symbol before the title (the configuration's image), or `None`.
    pub fn set_icon(&self, icon: Option<ToolbarIcon>) {
        if self.0.icon.replace(icon) == icon {
            return;
        }
        configure(&self.0.native, |configuration| {
            set_image(configuration, icon)
        });
    }

    /// The button's role. The default is [`ButtonRole::Normal`].
    ///
    /// - `Normal`: the gray button configuration.
    /// - `Primary`: the filled configuration, in the tint color.
    /// - `Destructive`: red text on the gray configuration.
    pub fn set_role(&self, role: ButtonRole) {
        let configuration = configuration_for(role, MainThreadMarker::from(&*self.0.native));
        configuration.setTitle(Some(&NSString::from_str(&self.0.text.borrow())));
        set_image(&configuration, self.0.icon.get());
        self.0.native.setConfiguration(Some(&configuration));
        layout::invalidate(&self.0.native);
    }

    /// Called on tap. Setting it again removes the previous one.
    pub fn on_click(&self, f: impl FnMut() + 'static) {
        self.0.handler.put(Box::new(f));
    }

    /// Clicks it through the same path as a user's tap (for tests and automation).
    /// Does nothing while disabled.
    pub fn click(&self) {
        press(&self.0.native);
    }
}

/// Puts the SF Symbol of `icon` before the title, or removes the image.
fn set_image(configuration: &UIButtonConfiguration, icon: Option<ToolbarIcon>) {
    let image =
        icon.and_then(|icon| UIImage::systemImageNamed(&NSString::from_str(icon.sf_symbol())));
    configuration.setImage(image.as_deref());
    configuration.setImagePadding(6.0);
}

fn configuration_for(role: ButtonRole, mtm: MainThreadMarker) -> Retained<UIButtonConfiguration> {
    let configuration = match role {
        ButtonRole::Primary => UIButtonConfiguration::filledButtonConfiguration(mtm),
        ButtonRole::Normal => UIButtonConfiguration::grayButtonConfiguration(mtm),
        ButtonRole::Destructive => {
            let configuration = UIButtonConfiguration::grayButtonConfiguration(mtm);
            configuration.setBaseForegroundColor(Some(&UIColor::systemRedColor()));
            configuration
        }
    };
    // 幅が足りないときは、文字の途中で折り返さずに省略する。
    configuration.setTitleLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    configuration
}

/// A configuration without a background or margins: an image and text in the color of
/// ordinary text.
pub(crate) fn bare_configuration(
    mtm: MainThreadMarker,
    label: &str,
    symbol: &str,
) -> Retained<UIButtonConfiguration> {
    let configuration = UIButtonConfiguration::plainButtonConfiguration(mtm);
    configuration.setTitle(Some(&NSString::from_str(label)));
    configuration.setImage(UIImage::systemImageNamed(&NSString::from_str(symbol)).as_deref());
    configuration.setImagePadding(8.0);
    configuration.setBaseForegroundColor(Some(&UIColor::labelColor()));
    // 指で押せる高さは残す。
    configuration.setContentInsets(NSDirectionalEdgeInsets {
        top: 8.0,
        leading: 0.0,
        bottom: 8.0,
        trailing: 0.0,
    });
    configuration
}

/// Writes the text of a button made from [`bare_configuration`] in a color role.
pub(crate) fn set_text_color(button: &UIButton, color: TextColor) {
    configure(button, |configuration| {
        configuration.setBaseForegroundColor(Some(&text_color(color)));
    });
}

/// Shows `symbol` on a button made from [`bare_configuration`], tinted when `on`, and
/// tells screen readers whether it is on.
pub(crate) fn set_symbol(button: &UIButton, symbol: &str, on: bool) {
    let color = match (button.isEnabled(), on) {
        (false, _) => UIColor::tertiaryLabelColor(),
        // `UIColor::tintColor` は、ボタンの中の画像では文字の色になる。
        (true, true) => button.tintColor().unwrap_or_else(UIColor::tintColor),
        (true, false) => UIColor::secondaryLabelColor(),
    };
    // 既定の描き方では、印も文字の色になる。色を付けた画像をそのまま出させる。
    let image = UIImage::systemImageNamed(&NSString::from_str(symbol)).map(|image| {
        image.imageWithTintColor_renderingMode(&color, UIImageRenderingMode::AlwaysOriginal)
    });
    configure(button, |configuration| {
        configuration.setImage(image.as_deref());
    });
    // SAFETY: UIKit が持つ定数。
    set_traits(button, unsafe { UIAccessibilityTraitButton }, on);
}

/// Tells screen readers what the button is and whether it is the selected one.
///
/// `isSelected` would also do that, but it makes UIKit draw a tinted background.
pub(crate) fn set_traits(button: &UIButton, role: UIAccessibilityTraits, selected: bool) {
    let mut traits = role;
    // SAFETY: どちらも UIKit が持つ定数。
    unsafe {
        if selected {
            traits |= UIAccessibilityTraitSelected;
        }
        // 自分で書くと、UIKit は無効の印を足してくれない。
        if !button.isEnabled() {
            traits |= UIAccessibilityTraitNotEnabled;
        }
    }
    button.setAccessibilityTraits(traits, MainThreadMarker::from(button));
}

// --------------------------------------------------------------- Checkbox

struct CheckboxInner {
    native: Retained<UIButton>,
    checked: Cell<bool>,
    handler: ValueHandler<bool>,
    target: std::cell::RefCell<Option<Retained<ActionTarget>>>,
}

/// A check box.
///
/// UIKit has no check box, so it is a `UIButton` with the system's check box symbols
/// (`square` and `checkmark.square.fill`), as in the Reminders and Mail apps' lists.
#[derive(Clone)]
pub struct Checkbox(Rc<CheckboxInner>);
impl_widget!(Checkbox);

impl Checkbox {
    pub(crate) fn new(mtm: MainThreadMarker, label: &str) -> Self {
        let native = configured_button(mtm, &bare_configuration(mtm, label, "square"));
        // 広げられたときは、印を先頭に置く (既定では中央)。
        native.setContentHorizontalAlignment(UIControlContentHorizontalAlignment::Leading);
        let this = Self(Rc::new(CheckboxInner {
            native,
            checked: Cell::new(false),
            handler: ValueHandler::default(),
            target: std::cell::RefCell::new(None),
        }));
        this.apply();
        let weak = Rc::downgrade(&this.0);
        let target =
            ActionTarget::on_control(&this.0.native, UIControlEvents::TouchUpInside, move || {
                if let Some(inner) = weak.upgrade() {
                    let this = Checkbox(inner);
                    this.set_checked(!this.is_checked());
                    this.0.handler.emit(this.is_checked());
                }
            });
        *this.0.target.borrow_mut() = Some(target);
        this
    }

    pub fn is_checked(&self) -> bool {
        self.0.checked.get()
    }

    pub fn set_checked(&self, checked: bool) {
        if self.0.checked.replace(checked) != checked {
            self.apply();
        }
    }

    fn apply(&self) {
        let checked = self.0.checked.get();
        let symbol = if checked {
            "checkmark.square.fill"
        } else {
            "square"
        };
        set_symbol(&self.0.native, symbol, checked);
    }

    /// The label's color role. The default is [`TextColor::Default`].
    ///
    /// Only the text takes the color, not the box. While disabled, the text has the
    /// disabled look.
    pub fn set_color(&self, color: TextColor) {
        set_text_color(&self.0.native, color);
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.0.native.setEnabled(enabled);
        self.apply();
    }

    /// Called with the new value when the state changes.
    pub fn on_toggle(&self, f: impl FnMut(bool) + 'static) {
        self.0.handler.put(Box::new(f));
    }

    /// Clicks it through the same path as a user's tap (for tests and automation).
    /// Does nothing while disabled.
    pub fn click(&self) {
        press(&self.0.native);
    }
}

// ----------------------------------------------------------------- Toggle

struct ToggleInner {
    native: Retained<Container>,
    _row: Row,
    switch: Retained<UISwitch>,
    label: Label,
    color: Cell<TextColor>,
    handler: Rc<ValueHandler<bool>>,
    _target: Retained<ActionTarget>,
}

/// An on/off switch (`UISwitch` and a label next to it).
///
/// With a width to fill, the label takes the leftover width and the switch sits at the
/// trailing edge, as in the Settings app.
#[derive(Clone)]
pub struct Toggle(Rc<ToggleInner>);
impl_widget!(Toggle);

impl Toggle {
    pub(crate) fn new(mtm: MainThreadMarker, text: &str) -> Self {
        let label = Label::new(mtm, text);
        let switch = UISwitch::new(mtm);
        let row = Row::new(mtm, 12.0);
        row.push(&label.native_view(), true);
        row.push(&switch, false);
        let native = row.view();
        interaction::set_accessible_target(&native, &switch);
        interaction::set_accessible_label(&native, Some(text));
        let handler: Rc<ValueHandler<bool>> = Rc::default();
        let target = ActionTarget::on_control(&switch, UIControlEvents::ValueChanged, {
            let handler = handler.clone();
            let switch = objc2::rc::Weak::from_retained(&switch);
            move || {
                if let Some(switch) = switch.load() {
                    handler.emit(switch.isOn());
                }
            }
        });
        Self(Rc::new(ToggleInner {
            native,
            _row: row,
            switch,
            label,
            color: Cell::new(TextColor::default()),
            handler,
            _target: target,
        }))
    }

    pub fn is_on(&self) -> bool {
        self.0.switch.isOn()
    }

    /// Changes the state. `on_toggle` is not called.
    pub fn set_on(&self, on: bool) {
        if self.is_on() != on {
            self.0.switch.setOn(on);
        }
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.0.switch.setEnabled(enabled);
        self.apply_color();
    }

    /// The label's color role. The default is [`TextColor::Default`].
    ///
    /// Only the text takes the color, not the switch. While disabled, the text has the
    /// disabled look.
    pub fn set_color(&self, color: TextColor) {
        self.0.color.set(color);
        self.apply_color();
    }

    fn apply_color(&self) {
        self.0.label.set_color(if self.0.switch.isEnabled() {
            self.0.color.get()
        } else {
            TextColor::Secondary
        });
    }

    /// Called with the new value when the user flips the switch.
    pub fn on_toggle(&self, f: impl FnMut(bool) + 'static) {
        self.0.handler.put(Box::new(f));
    }

    /// Flips it as a user's tap does (for tests and automation). Does nothing while
    /// disabled.
    pub fn click(&self) {
        if self.0.switch.isEnabled() {
            self.0.switch.setOn(!self.is_on());
            self.0
                .switch
                .sendActionsForControlEvents(UIControlEvents::ValueChanged);
        }
    }

    /// The inner `UISwitch`. Public as a backend-specific escape hatch.
    pub fn native_switch(&self) -> Retained<UISwitch> {
        self.0.switch.clone()
    }
}
