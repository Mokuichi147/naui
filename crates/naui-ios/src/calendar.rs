//! An always-visible month calendar (`UIDatePicker` in the inline style).
//!
//! Like [`DatePicker`](crate::DatePicker), the calendar is fixed to Gregorian, so
//! [`DateTime::year`] means the same in every locale; the month names, weekday names
//! and the first day of the week still follow the user's settings.

use std::rc::Rc;

use naui_core::{DatePickerMode, DateTime};
use objc2::rc::Retained;
use objc2::MainThreadMarker;
use objc2_ui_kit::{UIDatePicker, UIDatePickerStyle};

use crate::date_picker::Dates;
use crate::widgets::impl_widget;

struct CalendarInner {
    native: Retained<UIDatePicker>,
    dates: Rc<Dates>,
}

/// An always-visible month calendar (`UIDatePicker` in the inline style).
///
/// Its value right after creation is the platform's current date and time (local
/// time).
#[derive(Clone)]
pub struct Calendar(Rc<CalendarInner>);
impl_widget!(Calendar);

impl Calendar {
    pub(crate) fn new(mtm: MainThreadMarker) -> Self {
        let dates = Dates::new(mtm, DatePickerMode::Date, UIDatePickerStyle::Inline);
        Self(Rc::new(CalendarInner {
            native: dates.native.clone(),
            dates,
        }))
    }

    /// The selected date. The time part is returned as it was passed.
    pub fn value(&self) -> DateTime {
        self.0.dates.value()
    }

    /// Selects a date without notifying, and shows its month. Out-of-range dates are
    /// clamped to the ends, and values that are not valid dates are normalized.
    pub fn set_value(&self, value: DateTime) {
        self.0.dates.set_value(value);
    }

    /// Sets the selectable range of days. `None` places no limit on that side. Only
    /// the dates are compared; the times of `min` and `max` are ignored.
    ///
    /// If the current value falls outside the range, it is clamped to the end without
    /// notifying. The days outside the range are dimmed and cannot be selected
    /// (`minimumDate` / `maximumDate`).
    pub fn set_range(&self, min: Option<DateTime>, max: Option<DateTime>) {
        self.0.dates.set_range(min, max);
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.0.native.setEnabled(enabled);
    }

    /// Called with the new value when the user selects another day. Setting it again
    /// removes the previous callback.
    pub fn on_change(&self, f: impl FnMut(DateTime) + 'static) {
        self.0.dates.on_change(f);
    }

    /// Selects the day of `value` the way the user does by tapping it: the
    /// calendar shows its month, the day is selected, and
    /// [`on_change`](Self::on_change) is called with the new value (the time part
    /// stays as it was). A date outside the range is clamped to the end first.
    /// Nothing is called when the day is already selected. Does nothing while
    /// disabled. For tests and automation.
    pub fn pick(&self, value: DateTime) {
        self.0.dates.pick(value);
    }

    /// The real UIKit control. Public as a backend-specific escape hatch.
    pub fn native_picker(&self) -> Retained<UIDatePicker> {
        self.0.native.clone()
    }
}
