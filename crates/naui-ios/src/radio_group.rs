//! A radio group that lays out options and lets the user choose exactly one.
//!
//! UIKit has no radio button, so each option is a `UIButton` with the system's circle
//! symbols. naui keeps the exclusive state.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use naui_core::{Align, Orientation, TextColor};
use objc2::rc::Retained;
use objc2::{MainThreadMarker, Message};
use objc2_core_foundation::CGSize;
use objc2_ui_kit::{UIButton, UIControlEvents, UIView};

use crate::button::{bare_configuration, configured_button, set_symbol, set_text_color};
use crate::layout::{self, Flow, RetainView, Stack};
use crate::trampoline::{ActionTarget, ValueHandler};
use crate::widgets::{impl_widget, Widget};

/// A view that is part of a composite widget, so that it can go into a [`Stack`].
pub(crate) struct Part(pub(crate) Retained<UIView>);

impl Part {
    pub(crate) fn of(view: &UIView) -> Self {
        Self(view.retain_view())
    }
}

impl Widget for Part {
    fn native_view(&self) -> Retained<UIView> {
        self.0.clone()
    }

    fn boxed_clone(&self) -> Box<dyn Widget> {
        Box::new(Self(self.0.clone()))
    }
}

/// A button and the target of its taps.
pub(crate) type Tappable = (Retained<UIButton>, Retained<ActionTarget>);

/// Lets go of buttons replaced while one of them may be running its closure.
pub(crate) fn release_later(mtm: MainThreadMarker, buttons: Vec<Tappable>) {
    crate::main_thread::defer(mtm, move || drop(buttons));
}

const NO_LIMIT: CGSize = CGSize {
    width: f64::MAX,
    height: f64::MAX,
};

struct RadioGroupInner {
    native: Retained<UIView>,
    /// Holds the buttons, or `flow` with the buttons in it while they are in a row.
    stack: Stack,
    /// Starts a new line when the row does not fit, as on a phone.
    flow: Flow,
    orientation: Cell<Orientation>,
    buttons: RefCell<Vec<Tappable>>,
    selected: Cell<Option<usize>>,
    handler: ValueHandler<usize>,
    /// The setting from [`set_enabled`](RadioGroup::set_enabled). Remembered so the
    /// buttons recreated by `set_items` get the same state.
    enabled: Cell<bool>,
    /// The setting from [`set_color`](RadioGroup::set_color), remembered likewise.
    color: Cell<TextColor>,
}

/// A radio group that lays out options and lets the user choose exactly one
/// (`UIButton`s with circle symbols).
///
/// Right after creation and right after [`set_items`](Self::set_items), nothing is
/// selected.
#[derive(Clone)]
pub struct RadioGroup(Rc<RadioGroupInner>);
impl_widget!(RadioGroup);

impl RadioGroup {
    pub(crate) fn new(mtm: MainThreadMarker) -> Self {
        let stack = Stack::new(mtm, Orientation::Vertical);
        let this = Self(Rc::new(RadioGroupInner {
            native: stack.native_view(),
            stack,
            flow: Flow::new(mtm),
            orientation: Cell::new(Orientation::Vertical),
            buttons: RefCell::new(Vec::new()),
            selected: Cell::new(None),
            handler: ValueHandler::default(),
            enabled: Cell::new(true),
            color: Cell::new(TextColor::default()),
        }));
        this.0.flow.set_spacing(20.0, 0.0);
        this.0.stack.set_align(Align::Start);
        let weak = Rc::downgrade(&this.0);
        layout::set_min_content_width(&this.0.native, move || {
            let widest = |inner: Rc<RadioGroupInner>| {
                let buttons = inner.buttons.borrow();
                let widths = buttons
                    .iter()
                    .map(|(button, _)| button.sizeThatFits(NO_LIMIT).width);
                widths.fold(0.0, f64::max).ceil()
            };
            weak.upgrade().map_or(0.0, widest)
        });
        // ボタンの余白があるので詰める。
        this.0.stack.set_spacing(0.0);
        this
    }

    /// Rebuilds the options and clears the selection. No selection notification is
    /// sent.
    pub fn set_items<S: AsRef<str>>(&self, items: &[S]) {
        let mtm = MainThreadMarker::from(&*self.0.native);
        self.0.selected.set(None);
        let buttons: Vec<Tappable> = items
            .iter()
            .enumerate()
            .map(|(index, item)| {
                let configuration = bare_configuration(mtm, item.as_ref(), "circle");
                let button = configured_button(mtm, &configuration);
                button.setEnabled(self.0.enabled.get());
                set_text_color(&button, self.0.color.get());
                show_circle(&button, false);
                let weak = Rc::downgrade(&self.0);
                let target =
                    ActionTarget::on_control(&button, UIControlEvents::TouchUpInside, move || {
                        if let Some(inner) = weak.upgrade() {
                            RadioGroup(inner).select(index);
                        }
                    });
                (button, target)
            })
            .collect();
        let old = self.0.buttons.replace(buttons);
        self.place();
        release_later(mtm, old);
    }

    /// The number of options.
    pub fn len(&self) -> usize {
        self.0.buttons.borrow().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The currently selected option. `None` if nothing is selected.
    pub fn selected(&self) -> Option<usize> {
        self.0.selected.get()
    }

    /// Selects an in-range option without notifying. Does nothing if out of range.
    pub fn set_selected(&self, index: usize) {
        if index < self.len() {
            self.write_selected(Some(index));
        }
    }

    /// Clears the selection without notifying.
    pub fn clear_selection(&self) {
        self.write_selected(None);
    }

    /// Selects an in-range option and notifies, as if the user had chosen it.
    pub fn select(&self, index: usize) {
        if index < self.len() {
            self.write_selected(Some(index));
            self.0.handler.emit(index);
        }
    }

    /// The direction the options are laid out in. Vertical by default.
    ///
    /// Options in a row that does not fit the width go on to the next line.
    pub fn set_orientation(&self, orientation: Orientation) {
        if self.0.orientation.replace(orientation) != orientation {
            self.place();
        }
    }

    /// Puts the buttons where the orientation wants them.
    fn place(&self) {
        let inner = &self.0;
        inner.stack.clear();
        inner.flow.clear();
        let buttons = inner.buttons.borrow();
        for (button, _) in buttons.iter() {
            if inner.orientation.get().is_vertical() {
                inner.stack.append(&Part::of(button));
            } else {
                inner.flow.append(&Part::of(button));
            }
        }
        if !inner.orientation.get().is_vertical() {
            inner.stack.append(&inner.flow);
        }
    }

    /// The color role of the options' text. The default is [`TextColor::Default`].
    ///
    /// Only the text takes the color, not the circles. While disabled, the text has the
    /// disabled look.
    pub fn set_color(&self, color: TextColor) {
        self.0.color.set(color);
        for (button, _) in self.0.buttons.borrow().iter() {
            set_text_color(button, color);
        }
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.0.enabled.set(enabled);
        let selected = self.selected();
        for (position, (button, _)) in self.0.buttons.borrow().iter().enumerate() {
            button.setEnabled(enabled);
            show_circle(button, Some(position) == selected);
        }
    }

    /// Called with the index when an option is chosen. Setting it again removes the
    /// previous callback.
    pub fn on_select(&self, f: impl FnMut(usize) + 'static) {
        self.0.handler.put(Box::new(f));
    }

    /// The real UIKit buttons. Public as a backend-specific escape hatch.
    pub fn native_buttons(&self) -> Vec<Retained<UIButton>> {
        let buttons = self.0.buttons.borrow();
        buttons.iter().map(|(button, _)| button.retain()).collect()
    }

    /// Writes the exclusive state. With `None`, all are off.
    fn write_selected(&self, index: Option<usize>) {
        let previous = self.0.selected.replace(index);
        if previous == index {
            return;
        }
        for (position, (button, _)) in self.0.buttons.borrow().iter().enumerate() {
            let on = Some(position) == index;
            if on || Some(position) == previous {
                show_circle(button, on);
            }
        }
    }
}

/// Draws the circle for the button's state, tinted when `on`.
fn show_circle(button: &UIButton, on: bool) {
    let name = if on {
        "largecircle.fill.circle"
    } else {
        "circle"
    };
    set_symbol(button, name, on);
}
