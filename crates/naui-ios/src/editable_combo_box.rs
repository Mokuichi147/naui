//! A combo box that accepts free input.
//!
//! [`ComboBox`](crate::ComboBox) can only choose from the options. This one is a
//! `UITextField` with a button at its trailing edge that opens the suggestions as a
//! `UIMenu`, and handles its value as a **string**. The suggestions are only an input
//! aid; strings that match none still become the value as is.

use std::cell::RefCell;
use std::rc::Rc;

use objc2::rc::Retained;
use objc2::MainThreadMarker;
use objc2_foundation::NSString;
use objc2_ui_kit::{
    NSDirectionalEdgeInsets, UIButton, UIButtonConfiguration, UIColor, UIImage, UITextField,
    UITextFieldViewMode,
};

use crate::button::configured_button;
use crate::combo_box::set_choice_menu;
use crate::text_input::Field;
use crate::trampoline::TextHandler;
use crate::widgets::impl_widget;

struct EditableComboBoxInner {
    native: Retained<UITextField>,
    field: Field,
    /// Opens the suggestions. The field's `rightView`.
    button: Retained<UIButton>,
    items: RefCell<Vec<String>>,
    on_change: TextHandler,
    /// The string last notified or written from code. The same value is not notified
    /// twice.
    last: RefCell<String>,
}

/// A field where the user can either choose from suggestions or type freely
/// (`UITextField` with a menu button).
///
/// The value is a string, empty right after creation.
#[derive(Clone)]
pub struct EditableComboBox(Rc<EditableComboBoxInner>);
crate::keys::impl_key_down!(EditableComboBox);
crate::focus::impl_focus_change!(EditableComboBox);
impl_widget!(EditableComboBox);

impl EditableComboBox {
    pub(crate) fn new(mtm: MainThreadMarker) -> Self {
        let field = Field::new(mtm, UITextField::new(mtm));
        let configuration = UIButtonConfiguration::plainButtonConfiguration(mtm);
        let image = UIImage::systemImageNamed(&NSString::from_str("chevron.down"));
        configuration.setImage(image.as_deref());
        configuration.setBaseForegroundColor(Some(&UIColor::secondaryLabelColor()));
        configuration.setContentInsets(NSDirectionalEdgeInsets {
            top: 4.0,
            leading: 8.0,
            bottom: 4.0,
            trailing: 8.0,
        });
        let button = configured_button(mtm, &configuration);
        button.setShowsMenuAsPrimaryAction(true);
        field.native.setRightView(Some(&button));
        field.native.setRightViewMode(UITextFieldViewMode::Always);

        let this = Self(Rc::new(EditableComboBoxInner {
            native: field.native.clone(),
            field,
            button,
            items: RefCell::new(Vec::new()),
            on_change: TextHandler::default(),
            last: RefCell::new(String::new()),
        }));
        let weak = Rc::downgrade(&this.0);
        this.0.field.on_change(move |_| {
            if let Some(inner) = weak.upgrade() {
                EditableComboBox(inner).changed();
            }
        });
        this.refresh_menu();
        this
    }

    /// Rebuilds the suggestions. **The entered text does not change**, and no
    /// notification is sent.
    pub fn set_items<S: AsRef<str>>(&self, items: &[S]) {
        *self.0.items.borrow_mut() = items.iter().map(|s| s.as_ref().to_string()).collect();
        self.refresh_menu();
    }

    /// The number of suggestions.
    pub fn len(&self) -> usize {
        self.0.items.borrow().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The entered text.
    pub fn text(&self) -> String {
        self.0.field.text()
    }

    /// Replaces the text from code. `on_change` is not called.
    pub fn set_text(&self, text: &str) {
        if self.text() == text {
            return;
        }
        self.0.field.set_text(text);
        *self.0.last.borrow_mut() = text.to_string();
        self.refresh_menu();
    }

    /// The position of the suggestion that **exactly matches** the entered text.
    ///
    /// `None` if the typed text matches no suggestion.
    pub fn selected(&self) -> Option<usize> {
        let text = self.text();
        self.0.items.borrow().iter().position(|item| *item == text)
    }

    /// Chooses an in-range suggestion without notifying. Does nothing if out of range.
    pub fn set_selected(&self, index: usize) {
        if let Some(text) = self.item(index) {
            self.set_text(&text);
        }
    }

    /// Empties the text without notifying.
    pub fn clear(&self) {
        self.set_text("");
    }

    /// Chooses an in-range suggestion and notifies, as if the user had chosen it.
    pub fn select(&self, index: usize) {
        if let Some(text) = self.item(index) {
            self.set_text(&text);
            self.0.on_change.emit_text(&text);
        }
    }

    pub fn set_placeholder(&self, text: &str) {
        self.0.field.set_placeholder(text);
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.0.field.set_enabled(enabled);
        self.0.button.setEnabled(enabled);
    }

    /// Called with the current contents every time the text changes. Called for both
    /// typing and choosing a suggestion. Setting it again removes the previous one.
    pub fn on_change(&self, f: impl FnMut(&str) + 'static) {
        self.0.on_change.put(Box::new(f));
    }

    /// Replaces the text the way typing does, so `on_change` is called if the text
    /// changes (for tests and automation). Does nothing while disabled. Nothing is
    /// completed from the suggestions.
    pub fn enter_text(&self, text: &str) {
        self.0.field.enter_text(text);
    }

    /// The real UIKit field. Public as a backend-specific escape hatch.
    pub fn native_field(&self) -> Retained<UITextField> {
        self.0.native.clone()
    }

    fn item(&self, index: usize) -> Option<String> {
        self.0.items.borrow().get(index).cloned()
    }

    /// The field was typed into, or a suggestion was written into it.
    fn changed(&self) {
        let text = self.text();
        if *self.0.last.borrow() == text {
            return;
        }
        *self.0.last.borrow_mut() = text.clone();
        self.refresh_menu();
        self.0.on_change.emit_text(&text);
    }

    /// Writes the menu again: the check mark is on the suggestion that matches.
    fn refresh_menu(&self) {
        let weak = Rc::downgrade(&self.0);
        let items = self.0.items.borrow();
        self.0.button.setHidden(items.is_empty());
        set_choice_menu(&self.0.button, &items, self.selected(), move |index| {
            let Some(this) = weak.upgrade().map(EditableComboBox) else {
                return;
            };
            if let Some(text) = this.item(index) {
                this.0.field.set_text(&text);
                this.changed();
            }
        });
    }
}
