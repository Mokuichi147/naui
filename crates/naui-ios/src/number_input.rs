//! Number input (`UITextField` + `UIStepper`).
//!
//! UIKit has no number field, so a text field with a keyboard for numbers and the
//! up/down buttons are laid out in a row. The rounding and range rules are in
//! [`NumberSpec`], shared by all backends.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use naui_core::NumberSpec;
use objc2::rc::Retained;
use objc2::runtime::Sel;
use objc2::{sel, MainThreadMarker};
use objc2_core_foundation::CGSize;
use objc2_ui_kit::{
    NSTextAlignment, UIControlEvents, UIKeyboardType, UISemanticContentAttribute, UIStepper,
    UITextField,
};

use crate::interaction;
use crate::layout::{self, Container};
use crate::row::Row;
use crate::text_input::Field;
use crate::trampoline::{ActionTarget, ValueHandler};
use crate::widgets::impl_widget;

/// The width the field asks for when its size specification leaves it to the content.
const FIELD_WIDTH: f64 = 96.0;

/// The bound passed to `UIStepper` when no range is specified.
///
/// `UIStepper` always has a minimum and maximum, so a magnitude unreachable in
/// practice is used in place of "no limit". [`NumberSpec`] holds the rounding and
/// range, so stopping here does not change naui's answer.
const STEPPER_LIMIT: f64 = 1.0e15;

struct NumberInputInner {
    native: Retained<Container>,
    _row: Row,
    field: Field,
    stepper: Retained<UIStepper>,
    spec: Cell<NumberSpec>,
    value: Cell<f64>,
    handler: ValueHandler<f64>,
    submit: ValueHandler<f64>,
    targets: RefCell<Vec<Retained<ActionTarget>>>,
}

/// A control for entering a number (`UITextField` + `UIStepper`).
///
/// The default is integers (step 1, 0 decimal places, no range limit).
#[derive(Clone)]
pub struct NumberInput(Rc<NumberInputInner>);
crate::keys::impl_key_down!(NumberInput);
crate::focus::impl_focus_change!(NumberInput);
impl_widget!(NumberInput);

impl NumberInput {
    pub(crate) fn new(mtm: MainThreadMarker, value: f64) -> Self {
        let field = Field::new(mtm, UITextField::new(mtm));
        // 数字だけのキーボードには負号も Return も無いので、両方あるものを使う。
        set_keyboard_type(&field.native, UIKeyboardType::NumbersAndPunctuation);
        field.native.setTextAlignment(NSTextAlignment::Right);
        layout::set_natural(&field.native, {
            let field = objc2::rc::Weak::from_retained(&field.native);
            move |available| {
                let height = field.load().map_or(34.0, |field| {
                    let free = CGSize::new(FIELD_WIDTH, f64::from(f32::MAX));
                    field.sizeThatFits(free).height.ceil().max(34.0)
                });
                (FIELD_WIDTH.min(available.width), height)
            }
        });
        let stepper = UIStepper::new(mtm);
        let row = Row::new(mtm, 8.0);
        row.push(&field.native, true);
        row.push(&stepper, false);
        let native = row.view();
        interaction::set_accessible_target(&native, &field.native);
        // 右から左の配置でも、数の欄は左から右のまま見せる (欄が左・ボタンが右)。
        native.setSemanticContentAttribute(UISemanticContentAttribute::ForceLeftToRight);
        field
            .native
            .setSemanticContentAttribute(UISemanticContentAttribute::ForceLeftToRight);

        let spec = NumberSpec::default();
        let this = Self(Rc::new(NumberInputInner {
            native,
            _row: row,
            field,
            stepper,
            spec: Cell::new(spec),
            value: Cell::new(spec.clamp(value)),
            handler: ValueHandler::default(),
            submit: ValueHandler::default(),
            targets: RefCell::new(Vec::new()),
        }));
        this.write_native_spec();
        this.write_native(this.value());
        this.connect();
        this
    }

    /// The current value.
    pub fn value(&self) -> f64 {
        self.0.value.get()
    }

    /// Changes the value without notifying. Rounds to the decimal places and clamps to
    /// the range.
    pub fn set_value(&self, value: f64) {
        // 表示中と同じ値なら何もしない (`TextInput::set_text` と同じ理由)。比べるのは
        // 丸めと範囲制限の後の値。
        let value = self.0.spec.get().clamp(value);
        if self.value() != value {
            self.0.value.set(value);
            self.write_native(value);
        }
    }

    /// Sets the range of accepted values. `None` places no limit on that side.
    ///
    /// If the current value falls outside the range, it is clamped to the end without
    /// notifying.
    pub fn set_range(&self, min: Option<f64>, max: Option<f64>) {
        self.update_spec(|spec| spec.range(min, max));
    }

    /// How much one press of the up/down buttons moves the value (default 1).
    pub fn set_step(&self, step: f64) {
        self.update_spec(|spec| spec.step(step));
    }

    /// The number of decimal places shown (default 0 = integers).
    pub fn set_decimals(&self, decimals: u32) {
        self.update_spec(|spec| spec.decimals(decimals));
    }

    /// The current value rules (range, step, decimal places).
    pub fn spec(&self) -> NumberSpec {
        self.0.spec.get()
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.0.field.set_enabled(enabled);
        self.0.stepper.setEnabled(enabled);
    }

    /// Called with the new value when the value changes. Setting it again removes the
    /// previous callback.
    pub fn on_change(&self, f: impl FnMut(f64) + 'static) {
        self.0.handler.put(Box::new(f));
    }

    /// Called with the confirmed value when the user confirms with the Return key.
    ///
    /// What has been typed so far is read into the value first (if the value changes,
    /// `on_change` is called first). Text that cannot be read as a number is reverted
    /// to the previous value before the call.
    pub fn on_submit(&self, f: impl FnMut(f64) + 'static) {
        self.0.submit.put(Box::new(f));
    }

    /// Replaces the field's text the way typing does (for tests and automation).
    /// Text that reads as a number is taken at once, so `on_change` is called if the
    /// value changes; other text waits for confirmation, as typing does. Does
    /// nothing while disabled.
    pub fn enter_text(&self, text: &str) {
        self.0.field.enter_text(text);
    }

    /// Confirms it as Return does: the typed text is read into the value (or
    /// reverted if it is not a number) and `on_submit` is called (for tests and
    /// automation). Does nothing while disabled.
    pub fn submit(&self) {
        self.0.field.submit();
    }

    /// The field for typing digits. Public as a backend-specific escape hatch.
    pub fn native_field(&self) -> Retained<UITextField> {
        self.0.field.native.clone()
    }

    /// The up/down buttons.
    pub fn native_stepper(&self) -> Retained<UIStepper> {
        self.0.stepper.clone()
    }

    /// Connects the subscriptions for typing, confirmation and the up/down buttons.
    fn connect(&self) {
        // 打鍵のたびに、読める値なら受け取る。読めないもの (途中の `-` や
        // 空欄) は確定まで放っておく。
        self.0.field.on_change({
            let weak = Rc::downgrade(&self.0);
            move |text: &str| {
                if let Some(this) = weak.upgrade().map(NumberInput) {
                    if let Some(shown) = this.spec().parse(text) {
                        this.accept(shown, false);
                    }
                }
            }
        });
        self.0.field.on_submit({
            let weak = Rc::downgrade(&self.0);
            move |_text: &str| {
                if let Some(this) = weak.upgrade().map(NumberInput) {
                    this.commit_field();
                    this.0.submit.emit(this.value());
                }
            }
        });
        // 欄を離れたとき。読めなかった表示はここで元へ戻す。
        let left = {
            let weak = Rc::downgrade(&self.0);
            ActionTarget::on_control(
                &self.0.field.native,
                UIControlEvents::EditingDidEnd,
                move || {
                    if let Some(inner) = weak.upgrade() {
                        NumberInput(inner).commit_field();
                    }
                },
            )
        };
        let stepped = {
            let weak = Rc::downgrade(&self.0);
            ActionTarget::on_control(&self.0.stepper, UIControlEvents::ValueChanged, move || {
                if let Some(this) = weak.upgrade().map(NumberInput) {
                    this.accept(this.0.stepper.value(), true);
                }
            })
        };
        *self.0.targets.borrow_mut() = vec![left, stepped];
    }

    /// Confirms the field's text as the value. Unreadable text is reverted to the
    /// previous value.
    fn commit_field(&self) {
        let shown = self
            .spec()
            .parse(&self.0.field.text())
            .unwrap_or_else(|| self.value());
        self.accept(shown, true);
    }

    /// Replaces the rules and applies them to the native side and the current value.
    fn update_spec(&self, edit: impl FnOnce(NumberSpec) -> NumberSpec) {
        self.0.spec.set(edit(self.spec()));
        self.write_native_spec();
        let value = self.spec().clamp(self.value());
        self.0.value.set(value);
        self.write_native(value);
    }

    /// Receives the value on screen. With `commit`, rewrites the display too.
    fn accept(&self, shown: f64, commit: bool) {
        let accepted = self.spec().clamp(shown);
        if commit {
            self.write_native(accepted);
        } else {
            // 打っている最中でも、上下のボタンの位置だけは合わせておく。
            self.0.stepper.setValue(accepted);
        }
        if self.0.value.replace(accepted) != accepted {
            self.0.handler.emit(accepted);
        }
    }

    /// Writes the value into the field and the buttons. UIKit notifies neither.
    fn write_native(&self, value: f64) {
        self.0.field.set_text(&self.spec().format(value));
        self.0.stepper.setValue(value);
    }

    /// Passes the range and step to the `UIStepper`.
    fn write_native_spec(&self) {
        let spec = self.spec();
        let min = spec.min.unwrap_or(-STEPPER_LIMIT);
        let max = spec.max.unwrap_or(STEPPER_LIMIT);
        // UIStepper は最小が最大以上になると例外を投げる。一度いっぱいに広げてから
        // 書き、逆さまの範囲は naui の丸めと同じく最大へ寄せる。
        self.0.stepper.setMinimumValue(-STEPPER_LIMIT * 2.0);
        self.0.stepper.setMaximumValue(STEPPER_LIMIT * 2.0);
        if min < max {
            self.0.stepper.setMinimumValue(min);
            self.0.stepper.setMaximumValue(max);
        }
        self.0.stepper.setStepValue(spec.step);
    }
}

/// `-[UITextField setKeyboardType:]`.
///
/// `UITextField` forwards the text input traits to an object inside it instead of
/// implementing them, so objc2, which looks the method up on the class in debug builds,
/// panics on an ordinary message send.
fn set_keyboard_type(field: &UITextField, keyboard: UIKeyboardType) {
    // SAFETY: UITextField は UITextInputTraits に従うので、このセレクターに答える。
    // 引数は宣言のとおり NSInteger 1 つで、戻り値は無い。
    unsafe {
        let send: unsafe extern "C-unwind" fn(*const UITextField, Sel, isize) =
            std::mem::transmute(objc2::ffi::objc_msgSend as unsafe extern "C-unwind" fn());
        send(field, sel!(setKeyboardType:), keyboard.0);
    }
}
