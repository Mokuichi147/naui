//! Text input: single-line fields (`UITextField`) and the multi-line `UITextView`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use objc2::rc::Retained;
use objc2::runtime::{NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{NSObject, NSRange, NSString};
use objc2_ui_kit::{
    UIColor, UIContentSizeCategoryAdjusting as _, UIControlEvents, UILabel, UIResponder,
    UIReturnKeyType, UIScrollView, UIScrollViewDelegate, UISearchTextField, UITextBorderStyle,
    UITextField, UITextFieldDelegate, UITextView, UITextViewDelegate, UIView,
};

use crate::label::preferred_font;
use crate::layout;
use crate::trampoline::{ActionTarget, TextHandler};
use crate::widgets::impl_widget;

/// The width a field asks for when its size specification leaves it to the content.
pub(crate) const FIELD_WIDTH: f64 = 200.0;
/// The height of a multi-line field without a size specification.
const AREA_HEIGHT: f64 = 120.0;

// ------------------------------------------------------------------- 1 行の欄

define_class!(
    /// Keeps a read-only field from being edited, while its text can still be selected.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "NauiFieldDelegate"]
    #[ivars = Cell<bool>]
    struct FieldDelegate;

    unsafe impl NSObjectProtocol for FieldDelegate {}

    unsafe impl UITextFieldDelegate for FieldDelegate {
        #[unsafe(method(textField:shouldChangeCharactersInRange:replacementString:))]
        fn should_change(&self, field: &UITextField, range: NSRange, text: &NSString) -> bool {
            !self.ivars().get()
                && crate::keys::allows_edit(field, range.length, text, || text_of(field))
        }

        #[unsafe(method(textFieldShouldReturn:))]
        fn should_return(&self, _field: &UITextField) -> bool {
            crate::keys::allows_return()
        }
    }
);

/// A single-line field and what it notifies.
pub(crate) struct Field {
    pub(crate) native: Retained<UITextField>,
    delegate: Retained<FieldDelegate>,
    change: Rc<TextHandler>,
    submit: Rc<TextHandler>,
    _targets: [Retained<ActionTarget>; 2],
}

impl Field {
    pub(crate) fn new(mtm: MainThreadMarker, native: Retained<UITextField>) -> Self {
        native.setBorderStyle(UITextBorderStyle::RoundedRect);
        native.setFont(Some(&preferred_font(naui_core::TextStyle::Body)));
        native.setAdjustsFontForContentSizeCategory(true);
        let delegate = FieldDelegate::alloc(mtm).set_ivars(Cell::new(false));
        let delegate: Retained<FieldDelegate> = unsafe { msg_send![super(delegate), init] };
        native.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        // 中身の文字数で幅が変わらないようにする。
        layout::set_natural(&native, {
            let field = objc2::rc::Weak::from_retained(&native);
            move |available| {
                let height = field.load().map_or(34.0, |field| {
                    let free = CGSize::new(FIELD_WIDTH, f64::from(f32::MAX));
                    field.sizeThatFits(free).height.ceil().max(34.0)
                });
                (FIELD_WIDTH.min(available.width), height)
            }
        });

        let change: Rc<TextHandler> = Rc::default();
        let submit: Rc<TextHandler> = Rc::default();
        let relay = |events, handler: &Rc<TextHandler>, submits: bool| {
            let handler = handler.clone();
            let field = objc2::rc::Weak::from_retained(&native);
            let delegate = objc2::rc::Weak::from_retained(&delegate);
            ActionTarget::on_control(&native, events, move || {
                let read_only = delegate
                    .load()
                    .is_some_and(|delegate| delegate.ivars().get());
                if let Some(field) = field.load().filter(|_| !(submits && read_only)) {
                    handler.emit_text(&text_of(&field));
                }
            })
        };
        let targets = [
            relay(UIControlEvents::EditingChanged, &change, false),
            // Return で確定したとき。この通知を受ける的があると、キーボードも閉じる。
            relay(UIControlEvents::EditingDidEndOnExit, &submit, true),
        ];
        Self {
            native,
            delegate,
            change,
            submit,
            _targets: targets,
        }
    }

    pub(crate) fn text(&self) -> String {
        text_of(&self.native)
    }

    pub(crate) fn set_text(&self, text: &str) {
        // 表示中と同じ値なら何もしない。書き直すと編集中のカーソルが動き、
        // 変換中の文字が確定してしまう (render が毎回同じ値を渡すため)。
        if self.text() != text {
            self.native.setText(Some(&NSString::from_str(text)));
        }
    }

    pub(crate) fn set_placeholder(&self, text: &str) {
        self.native.setPlaceholder(Some(&NSString::from_str(text)));
    }

    pub(crate) fn set_enabled(&self, enabled: bool) {
        self.native.setEnabled(enabled);
        // UITextField は無効にしても見た目が変わらない。
        self.native.setTextColor(Some(&color_for(enabled)));
    }

    pub(crate) fn on_change(&self, f: impl FnMut(&str) + 'static) {
        self.change.put(Box::new(f));
    }

    pub(crate) fn on_submit(&self, f: impl FnMut(&str) + 'static) {
        self.submit.put(Box::new(f));
    }

    /// Replaces the text the way typing does.
    pub(crate) fn enter_text(&self, text: &str) {
        if self.native.isEnabled() && !self.is_read_only() {
            self.native.setText(Some(&NSString::from_str(text)));
            self.native
                .sendActionsForControlEvents(UIControlEvents::EditingChanged);
        }
    }

    /// Confirms it as the Return key does.
    pub(crate) fn submit(&self) {
        if self.native.isEnabled() {
            self.native
                .sendActionsForControlEvents(UIControlEvents::EditingDidEndOnExit);
        }
    }

    pub(crate) fn is_read_only(&self) -> bool {
        self.delegate.ivars().get()
    }

    pub(crate) fn set_read_only(&self, read_only: bool) {
        if self.delegate.ivars().replace(read_only) == read_only {
            return;
        }
        // 打てない欄で画面のキーボードを出さない。空のビューを出すとキーボードが隠れ、
        // 選択とコピーは残る。
        let keyboard = read_only.then(|| UIView::new(MainThreadMarker::from(&*self.native)));
        self.native.setInputView(keyboard.as_deref());
        self.native.reloadInputViews();
    }
}

/// UIKit does not dim a disabled text view by itself.
fn color_for(enabled: bool) -> Retained<UIColor> {
    if enabled {
        UIColor::labelColor()
    } else {
        UIColor::tertiaryLabelColor()
    }
}

fn text_of(field: &UITextField) -> String {
    field
        .text()
        .map(|text| text.to_string())
        .unwrap_or_default()
}

struct TextInputInner {
    native: Retained<UITextField>,
    field: Field,
}

/// Single-line text input (`UITextField`). Japanese input works through UIKit's IME as
/// is.
#[derive(Clone)]
pub struct TextInput(Rc<TextInputInner>);
crate::keys::impl_key_down!(TextInput);
crate::focus::impl_focus_change!(TextInput);
impl_widget!(TextInput);

impl TextInput {
    pub(crate) fn new(mtm: MainThreadMarker, text: &str) -> Self {
        let field = Field::new(mtm, UITextField::new(mtm));
        field.set_text(text);
        Self(Rc::new(TextInputInner {
            native: field.native.clone(),
            field,
        }))
    }

    pub fn text(&self) -> String {
        self.0.field.text()
    }

    /// Replaces the text. `on_change` is not called.
    pub fn set_text(&self, text: &str) {
        self.0.field.set_text(text);
    }

    pub fn set_placeholder(&self, text: &str) {
        self.0.field.set_placeholder(text);
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.0.field.set_enabled(enabled);
    }

    /// Called with the current text every time a character is typed.
    pub fn on_change(&self, f: impl FnMut(&str) + 'static) {
        self.0.field.on_change(f);
    }

    /// Called with the current text when the user confirms with the Return key, which
    /// also puts the keyboard away.
    ///
    /// Not called for a Return pressed while an IME is composing (which confirms the
    /// conversion). Not called while read-only either.
    pub fn on_submit(&self, f: impl FnMut(&str) + 'static) {
        self.0.field.on_submit(f);
    }

    /// Replaces the text the way typing does, so `on_change` is called (for tests and
    /// automation).
    pub fn enter_text(&self, text: &str) {
        self.0.field.enter_text(text);
    }

    /// Confirms it as Return does, so `on_submit` is called (for tests and
    /// automation). Does nothing while disabled or read-only.
    pub fn submit(&self) {
        self.0.field.submit();
    }

    /// Whether it is read-only. Editable by default.
    ///
    /// While read-only, the text can still be selected and copied, and it still takes
    /// focus (unlike `set_enabled(false)`, it is not dimmed), but the on-screen keyboard
    /// does not appear. Use it for fields that show logs or generated output.
    pub fn set_read_only(&self, read_only: bool) {
        self.0.field.set_read_only(read_only);
    }

    pub fn is_read_only(&self) -> bool {
        self.0.field.is_read_only()
    }
}

struct PasswordInputInner {
    native: Retained<UITextField>,
    field: Field,
}

/// Password input (a `UITextField` with `secureTextEntry`).
///
/// The API is the same as [`TextInput`]; the only difference is that **typed
/// characters are masked**.
#[derive(Clone)]
pub struct PasswordInput(Rc<PasswordInputInner>);
crate::keys::impl_key_down!(PasswordInput);
crate::focus::impl_focus_change!(PasswordInput);
impl_widget!(PasswordInput);

impl PasswordInput {
    pub(crate) fn new(mtm: MainThreadMarker) -> Self {
        let field = Field::new(mtm, UITextField::new(mtm));
        set_input_trait(&field.native, objc2::sel!(setSecureTextEntry:), 1);
        Self(Rc::new(PasswordInputInner {
            native: field.native.clone(),
            field,
        }))
    }

    /// The text currently entered.
    pub fn text(&self) -> String {
        self.0.field.text()
    }

    /// Replaces the text. `on_change` is not called.
    pub fn set_text(&self, text: &str) {
        self.0.field.set_text(text);
    }

    pub fn set_placeholder(&self, text: &str) {
        self.0.field.set_placeholder(text);
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.0.field.set_enabled(enabled);
    }

    /// Called with the current text every time a character is typed.
    pub fn on_change(&self, f: impl FnMut(&str) + 'static) {
        self.0.field.on_change(f);
    }

    /// Called with the current text when the user confirms with the Return key.
    pub fn on_submit(&self, f: impl FnMut(&str) + 'static) {
        self.0.field.on_submit(f);
    }

    /// Replaces the text the way typing does, so `on_change` is called (for tests and
    /// automation).
    pub fn enter_text(&self, text: &str) {
        self.0.field.enter_text(text);
    }

    /// Confirms it as Return does, so `on_submit` is called (for tests and
    /// automation). Does nothing while disabled.
    pub fn submit(&self) {
        self.0.field.submit();
    }
}

struct SearchInputInner {
    native: Retained<UITextField>,
    field: Field,
}

/// A search field (`UISearchTextField`).
///
/// The magnifying glass and the clear button (✕) that appears once you start
/// typing are shown by UIKit. [`on_change`](SearchInput::on_change) is called on
/// every keystroke, and [`on_search`](SearchInput::on_search) when the user
/// confirms with the keyboard's search key.
#[derive(Clone)]
pub struct SearchInput(Rc<SearchInputInner>);
crate::keys::impl_key_down!(SearchInput);
crate::focus::impl_focus_change!(SearchInput);
impl_widget!(SearchInput);

impl SearchInput {
    pub(crate) fn new(mtm: MainThreadMarker) -> Self {
        let search: Retained<UITextField> = Retained::into_super(UISearchTextField::new(mtm));
        set_input_trait(
            &search,
            objc2::sel!(setReturnKeyType:),
            UIReturnKeyType::Search.0,
        );
        let field = Field::new(mtm, search);
        Self(Rc::new(SearchInputInner {
            native: field.native.clone(),
            field,
        }))
    }

    pub fn text(&self) -> String {
        self.0.field.text()
    }

    /// Replaces the text. `on_change` is not called.
    pub fn set_text(&self, text: &str) {
        self.0.field.set_text(text);
    }

    pub fn set_placeholder(&self, text: &str) {
        self.0.field.set_placeholder(text);
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.0.field.set_enabled(enabled);
    }

    /// Called with the current text every time a character is typed, and when it is
    /// cleared with the clear button.
    pub fn on_change(&self, f: impl FnMut(&str) + 'static) {
        self.0.field.on_change(f);
    }

    /// Called with the current text when the user confirms.
    pub fn on_search(&self, f: impl FnMut(&str) + 'static) {
        self.0.field.on_submit(f);
    }

    /// Replaces the text the way typing does, so `on_change` is called (for tests and
    /// automation).
    pub fn enter_text(&self, text: &str) {
        self.0.field.enter_text(text);
    }

    /// Confirms it as the search key does, so `on_search` is called (for tests and
    /// automation). Does nothing while disabled.
    pub fn search(&self) {
        self.0.field.submit();
    }
}

// --------------------------------------------------------------- TextArea

struct AreaState {
    change: TextHandler,
    placeholder: Retained<UILabel>,
    enabled: Cell<bool>,
    read_only: Cell<bool>,
}

define_class!(
    /// The text view, which also keeps its placeholder in place.
    #[unsafe(super(UITextView, UIScrollView, UIView, UIResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "NauiTextView"]
    #[ivars = AreaState]
    struct NauiTextView;

    unsafe impl NSObjectProtocol for NauiTextView {}

    impl NauiTextView {
        #[unsafe(method(layoutSubviews))]
        fn layout_subviews(&self) {
            let _: () = unsafe { msg_send![super(self), layoutSubviews] };
            let label = &self.ivars().placeholder;
            let inset = self.textContainerInset();
            let side = self.textContainer().lineFragmentPadding();
            let bounds = self.bounds().size;
            let width = (bounds.width - inset.left - inset.right - side * 2.0).max(0.0);
            let wanted = label.sizeThatFits(CGSize::new(width, f64::from(f32::MAX)));
            layout::place(
                self,
                label,
                CGRect::new(
                    CGPoint::new(inset.left + side, inset.top),
                    CGSize::new(width, wanted.height),
                ),
            );
        }
    }

    unsafe impl UIScrollViewDelegate for NauiTextView {}

    unsafe impl UITextViewDelegate for NauiTextView {
        #[unsafe(method(textViewDidChange:))]
        fn did_change(&self, _view: &UITextView) {
            self.changed();
        }

        #[unsafe(method(textView:shouldChangeTextInRange:replacementText:))]
        fn should_change(&self, _view: &UITextView, range: NSRange, text: &NSString) -> bool {
            crate::keys::allows_edit(self, range.length, text, || self.plain_text())
        }
    }
);

impl NauiTextView {
    fn plain_text(&self) -> String {
        self.text().to_string()
    }

    fn sync_placeholder(&self) {
        let empty = self.text().length() == 0;
        self.ivars().placeholder.setHidden(!empty);
    }

    fn changed(&self) {
        self.sync_placeholder();
        self.ivars().change.emit_text(&self.plain_text());
    }
}

struct TextAreaInner {
    native: Retained<NauiTextView>,
    /// The text and the placeholder that tell whether a write changes anything.
    placeholder: RefCell<String>,
}

/// Multi-line text input (`UITextView`).
///
/// It handles text including newlines as is, and wrapping, scrolling, IME and undo are
/// done by UIKit. **It scrolls, so it has no height that fits its contents**: set the
/// height with `set_sizing` (the same as [`crate::Scroll`] and [`crate::List`]).
#[derive(Clone)]
pub struct TextArea(Rc<TextAreaInner>);
crate::keys::impl_key_down!(TextArea);
crate::focus::impl_focus_change!(TextArea);
impl_widget!(TextArea);

impl TextArea {
    pub(crate) fn new(mtm: MainThreadMarker, text: &str) -> Self {
        let font = preferred_font(naui_core::TextStyle::Body);
        let placeholder = UILabel::new(mtm);
        // SAFETY: どちらも空を受けない属性で、空は渡していない。
        unsafe {
            placeholder.setFont(Some(&font));
            placeholder.setTextColor(Some(&UIColor::placeholderTextColor()));
        }
        placeholder.setAdjustsFontForContentSizeCategory(true);
        placeholder.setNumberOfLines(0);
        let native = NauiTextView::alloc(mtm).set_ivars(AreaState {
            change: TextHandler::default(),
            placeholder: placeholder.clone(),
            enabled: Cell::new(true),
            read_only: Cell::new(false),
        });
        let native: Retained<NauiTextView> = unsafe {
            msg_send![super(native), initWithFrame: CGRect::ZERO,
                textContainer: None::<&objc2_ui_kit::NSTextContainer>]
        };
        native.addSubview(&placeholder);
        native.setFont(Some(&font));
        native.setAdjustsFontForContentSizeCategory(true);
        // UITextView に枠は無い。入力する場所だと分かるよう、系統色で塗る。
        native.setBackgroundColor(Some(&UIColor::tertiarySystemFillColor()));
        native.layer().setCornerRadius(8.0);
        // SAFETY: 自分自身なので、先に消えることはない。
        unsafe { native.setDelegate(Some(ProtocolObject::from_ref(&*native))) };
        layout::set_natural(&native, |available| {
            (
                FIELD_WIDTH.min(available.width),
                AREA_HEIGHT.min(available.height),
            )
        });
        layout::set_shrinks(&native, true);
        let this = Self(Rc::new(TextAreaInner {
            native,
            placeholder: RefCell::new(String::new()),
        }));
        this.set_text(text);
        this.0.native.sync_placeholder();
        this
    }

    /// The current text. Newlines are included as is.
    pub fn text(&self) -> String {
        self.0.native.plain_text()
    }

    /// Replaces the text. `on_change` is not called.
    pub fn set_text(&self, text: &str) {
        // 表示中と同じ値なら何もしない (`TextInput::set_text` と同じ理由)。
        if self.text() != text {
            self.0.native.setText(Some(&NSString::from_str(text)));
            self.0.native.sync_placeholder();
        }
    }

    /// Text shown faintly when nothing has been entered.
    pub fn set_placeholder(&self, text: &str) {
        if self.0.placeholder.replace(text.to_string()) != text {
            let label = &self.0.native.ivars().placeholder;
            label.setText(Some(&NSString::from_str(text)));
            self.0.native.setNeedsLayout();
        }
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.0.native.ivars().enabled.set(enabled);
        self.sync_editable();
        self.0.native.setTextColor(Some(&color_for(enabled)));
    }

    fn sync_editable(&self) {
        let state = self.0.native.ivars();
        let enabled = state.enabled.get();
        self.0.native.setEditable(enabled && !state.read_only.get());
        self.0.native.setSelectable(enabled);
    }

    /// Called with the current text every time a character is typed.
    ///
    /// Also called for newlines. Not called for `set_text`.
    pub fn on_change(&self, f: impl FnMut(&str) + 'static) {
        self.0.native.ivars().change.put(Box::new(f));
    }

    /// Replaces the text the way typing does, so `on_change` is called before this
    /// returns (for tests and automation). Does nothing while disabled or read-only.
    pub fn enter_text(&self, text: &str) {
        if self.0.native.isEditable() {
            self.0.native.setText(Some(&NSString::from_str(text)));
            self.0.native.changed();
        }
    }

    /// The `UITextView`. Public as a backend-specific escape hatch.
    pub fn native_text_view(&self) -> Retained<UITextView> {
        Retained::into_super(self.0.native.clone())
    }

    /// Whether it is read-only. Editable by default.
    ///
    /// While read-only, the text can still be selected and copied (unlike
    /// `set_enabled(false)`, it is not dimmed). Use it for fields that show logs or
    /// generated output.
    pub fn set_read_only(&self, read_only: bool) {
        self.0.native.ivars().read_only.set(read_only);
        self.sync_editable();
    }

    pub fn is_read_only(&self) -> bool {
        self.0.native.ivars().read_only.get()
    }
}

/// Sets a property of `UITextInputTraits`.
///
/// `UITextField` answers these by forwarding, so its class has no method for objc2's
/// check in debug builds to find, and the message is sent directly.
fn set_input_trait(field: &UITextField, sel: objc2::runtime::Sel, value: isize) {
    // SAFETY: UITextField は UITextInputTraits に従うので、このセレクターに答える。
    // どれも整数 1 つ (BOOL か NSInteger の列挙) を受ける。
    unsafe {
        let send: unsafe extern "C-unwind" fn(*const UITextField, objc2::runtime::Sel, isize) =
            std::mem::transmute(objc2::ffi::objc_msgSend as unsafe extern "C-unwind" fn());
        send(field, sel, value);
    }
}
