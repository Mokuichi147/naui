//! A combo box for choosing one of the options (`UIButton` with a `UIMenu`).
//!
//! UIKit's pop-up button is an ordinary button whose primary action opens a menu. naui
//! keeps the selection and rebuilds the menu when it changes, so that the check mark
//! follows; a `UIMenu` cannot be changed.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use objc2::rc::Retained;
use objc2::MainThreadMarker;
use objc2_foundation::NSString;
use objc2_ui_kit::{
    NSLineBreakMode, UIButton, UIButtonConfiguration, UIButtonConfigurationIndicator,
    UIControlContentHorizontalAlignment, UIMenu, UIMenuElement, UIMenuOptions,
};

use crate::button::{configure, configured_button};
use crate::trampoline::ValueHandler;
use crate::widgets::impl_widget;

struct ComboBoxInner {
    native: Retained<UIButton>,
    items: RefCell<Vec<String>>,
    selected: Cell<Option<usize>>,
    handler: ValueHandler<usize>,
}

/// A drop-down for choosing one of the options (a `UIButton` that opens a menu).
///
/// Right after creation and right after [`set_items`](Self::set_items), nothing is
/// selected.
#[derive(Clone)]
pub struct ComboBox(Rc<ComboBoxInner>);
impl_widget!(ComboBox);

impl ComboBox {
    pub(crate) fn new(mtm: MainThreadMarker) -> Self {
        let configuration = UIButtonConfiguration::grayButtonConfiguration(mtm);
        configuration.setIndicator(UIButtonConfigurationIndicator::Popup);
        configuration.setTitleLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        let native = configured_button(mtm, &configuration);
        native.setShowsMenuAsPrimaryAction(true);
        // 広げられたときは、文字を先頭、矢印を末尾に置く。
        native.setContentHorizontalAlignment(UIControlContentHorizontalAlignment::Fill);
        let this = Self(Rc::new(ComboBoxInner {
            native,
            items: RefCell::new(Vec::new()),
            selected: Cell::new(None),
            handler: ValueHandler::default(),
        }));
        this.refresh();
        this
    }

    /// Rebuilds the items and clears the selection. No selection notification is sent.
    pub fn set_items<S: AsRef<str>>(&self, items: &[S]) {
        *self.0.items.borrow_mut() = items.iter().map(|s| s.as_ref().to_string()).collect();
        self.0.selected.set(None);
        self.refresh();
    }

    /// The number of items.
    pub fn len(&self) -> usize {
        self.0.items.borrow().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The currently selected item. `None` if nothing is selected.
    pub fn selected(&self) -> Option<usize> {
        self.0.selected.get()
    }

    /// Selects an in-range item without notifying. Does nothing if out of range.
    pub fn set_selected(&self, index: usize) {
        if index < self.len() {
            self.write_selected(Some(index));
        }
    }

    /// Clears the selection without notifying.
    pub fn clear_selection(&self) {
        self.write_selected(None);
    }

    /// Selects an in-range item and notifies, as if the user had chosen it.
    pub fn select(&self, index: usize) {
        if index < self.len() {
            self.write_selected(Some(index));
            self.0.handler.emit(index);
        }
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.0.native.setEnabled(enabled);
    }

    /// Called with the index when an item is chosen. Setting it again removes the
    /// previous callback.
    pub fn on_select(&self, f: impl FnMut(usize) + 'static) {
        self.0.handler.put(Box::new(f));
    }

    /// The real UIKit control. Public as a backend-specific escape hatch.
    pub fn native_button(&self) -> Retained<UIButton> {
        self.0.native.clone()
    }

    fn write_selected(&self, index: Option<usize>) {
        if self.0.selected.replace(index) != index {
            self.refresh();
        }
    }

    /// Writes the title and the menu again.
    fn refresh(&self) {
        let items = self.0.items.borrow();
        let selected = self.0.selected.get();
        // 未選択でも高さが変わらないよう、空白を 1 つ入れておく。
        let title = selected
            .and_then(|index| items.get(index))
            .map_or(" ", String::as_str);
        configure(&self.0.native, |configuration| {
            configuration.setTitle(Some(&NSString::from_str(title)));
        });
        let weak: Weak<ComboBoxInner> = Rc::downgrade(&self.0);
        set_choice_menu(&self.0.native, &items, selected, move |index| {
            if let Some(inner) = weak.upgrade() {
                ComboBox(inner).select(index);
            }
        });
    }
}

/// Gives `button` a menu of `items`, with a check mark on the selected one.
pub(crate) fn set_choice_menu(
    button: &UIButton,
    items: &[String],
    selected: Option<usize>,
    choose: impl Fn(usize) + 'static,
) {
    let mtm = MainThreadMarker::from(button);
    let choose = Rc::new(choose);
    let elements: Vec<Retained<UIMenuElement>> = items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let choose = choose.clone();
            let checked = Some(selected == Some(index));
            crate::menu_bar::action(mtm, item, None, true, checked, move || choose(index))
        })
        .collect();
    let menu: Retained<UIMenu> = crate::menu_bar::menu(mtm, "", &elements, UIMenuOptions::empty());
    let previous = button.menu();
    button.setMenu(Some(&menu));
    // 選ばれた通知の中から来たとき、実行中のクロージャごと解放しない。
    crate::main_thread::defer(mtm, move || drop(previous));
}
