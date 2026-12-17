//! Time picking (a `UIDatePicker` showing only hours and minutes).
//!
//! Whether it is 12- or 24-hour and where `AM` / `PM` goes follow the locale.
//!
//! The calendar is **fixed to Gregorian** (for the same reason as `DatePicker`).
//! The date part is not shown, so it is fixed to the day of
//! [`DateTime::TIME_ORIGIN`] and only hours and minutes are exchanged.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use naui_core::{DateTime, Time};
use objc2::rc::Retained;
use objc2::MainThreadMarker;
use objc2_foundation::{NSCalendar, NSDate};
use objc2_ui_kit::{UIControlEvents, UIDatePicker, UIDatePickerMode, UIDatePickerStyle};

use crate::date_picker::{fit_content, from_ns_date, gregorian_calendar, now_in, to_ns_date};
use crate::trampoline::{ActionTarget, ValueHandler};
use crate::widgets::impl_widget;

struct TimePickerInner {
    native: Retained<UIDatePicker>,
    /// The calendar used for conversion. The same as the one passed to the picker.
    calendar: Retained<NSCalendar>,
    value: Cell<Time>,
    min: Cell<Option<Time>>,
    max: Cell<Option<Time>>,
    handler: ValueHandler<Time>,
    target: RefCell<Option<Retained<ActionTarget>>>,
}

/// A control for picking a time of day (the hours and minutes of a `UIDatePicker`).
///
/// Its value right after creation is the platform's current time (local time).
#[derive(Clone)]
pub struct TimePicker(Rc<TimePickerInner>);
impl_widget!(TimePicker);

impl TimePicker {
    pub(crate) fn new(mtm: MainThreadMarker) -> Self {
        let native = UIDatePicker::new(mtm);
        native.setDatePickerMode(UIDatePickerMode::Time);
        native.setPreferredDatePickerStyle(UIDatePickerStyle::Compact);
        fit_content(&native);
        let calendar = gregorian_calendar();
        native.setCalendar(Some(&calendar));
        let now = now_in(&calendar).time_of_day();
        let this = Self(Rc::new(TimePickerInner {
            native,
            calendar,
            value: Cell::new(now),
            min: Cell::new(None),
            max: Cell::new(None),
            handler: ValueHandler::default(),
            target: RefCell::new(None),
        }));
        this.write_native(now);
        let weak = Rc::downgrade(&this.0);
        let target =
            ActionTarget::on_control(&this.0.native, UIControlEvents::ValueChanged, move || {
                if let Some(inner) = weak.upgrade() {
                    TimePicker(inner).native_changed();
                }
            });
        *this.0.target.borrow_mut() = Some(target);
        this
    }

    /// The currently selected time.
    pub fn value(&self) -> Time {
        self.0.value.get()
    }

    /// Changes the value without notifying. Out-of-range values are clamped to the
    /// ends, and values that are not valid times are normalized.
    pub fn set_value(&self, value: Time) {
        let value = self.clamp(value);
        self.0.value.set(value);
        self.write_native(value);
    }

    /// Sets the selectable range. `None` places no limit on that side.
    ///
    /// If the current value falls outside the range, it is clamped to the end without
    /// notifying.
    pub fn set_range(&self, min: Option<Time>, max: Option<Time>) {
        self.0.min.set(min.map(Time::normalized));
        self.0.max.set(max.map(Time::normalized));
        self.write_native_range();
        self.set_value(self.value());
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.0.native.setEnabled(enabled);
    }

    /// Called with the new value when the value changes. Setting it again removes the
    /// previous callback.
    pub fn on_change(&self, f: impl FnMut(Time) + 'static) {
        self.0.handler.put(Box::new(f));
    }

    /// The real UIKit control. Public as a backend-specific escape hatch.
    pub fn native_picker(&self) -> Retained<UIDatePicker> {
        self.0.native.clone()
    }

    fn native_changed(&self) {
        let shown = from_ns_date(&self.0.calendar, &self.0.native.date()).time_of_day();
        let accepted = self.clamp(shown);
        if accepted != shown {
            // 範囲で押し戻したときは表示のほうを直す。
            self.write_native(accepted);
        }
        if self.0.value.replace(accepted) != accepted {
            self.0.handler.emit(accepted);
        }
    }

    fn clamp(&self, value: Time) -> Time {
        value.clamped(self.0.min.get(), self.0.max.get())
    }

    /// Writes the value to the native side, which does not notify it.
    fn write_native(&self, value: Time) {
        if let Some(date) = self.date_of(value) {
            self.0.native.setDate(&date);
        }
    }

    /// Passes the minimum and maximum to the native side.
    ///
    /// The date is fixed, so comparing `NSDate`s is directly a comparison of times. When
    /// the minimum is after the maximum, both are set to the maximum, the same as
    /// naui's clamping.
    fn write_native_range(&self) {
        let (min, max) = (self.0.min.get(), self.0.max.get());
        let min = match (min, max) {
            (Some(min), Some(max)) if min > max => Some(max),
            (min, _) => min,
        };
        let date = |time: Option<Time>| time.and_then(|time| self.date_of(time));
        self.0.native.setMinimumDate(date(min).as_deref());
        self.0.native.setMaximumDate(date(max).as_deref());
    }

    /// `time` on the fixed day.
    fn date_of(&self, time: Time) -> Option<Retained<NSDate>> {
        let (year, month, day) = DateTime::TIME_ORIGIN;
        let time = time.normalized();
        let value = DateTime::date(year, month, day).with_time(time.hour, time.minute);
        to_ns_date(&self.0.calendar, value)
    }
}
