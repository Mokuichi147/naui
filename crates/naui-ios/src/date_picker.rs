//! Date and time picking (`UIDatePicker`).
//!
//! The compact style shows the value as buttons; tapping one opens a calendar or the
//! wheels for the time.
//!
//! The calendar is **fixed to Gregorian**. `UIDatePicker` uses the locale's calendar by
//! default, so in a Japanese-calendar locale `year` would mean the 8 of "Reiwa 8", and
//! the meaning of [`DateTime::year`] would vary by environment. Month names and field
//! order follow the locale, so the display language does not change.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use naui_core::{DatePickerMode, DateTime};
use objc2::rc::Retained;
use objc2::{AnyThread, MainThreadMarker};
use objc2_foundation::{
    NSCalendar, NSCalendarIdentifierGregorian, NSCalendarUnit, NSDate, NSDateComponents,
};
use objc2_ui_kit::{
    UIControlContentHorizontalAlignment, UIControlEvents, UIDatePicker, UIDatePickerMode,
    UIDatePickerStyle, UILayoutFittingCompressedSize,
};

use crate::trampoline::{ActionTarget, ValueHandler};
use crate::widgets::impl_widget;

/// A `UIDatePicker` that reports the changed value in terms of [`DateTime`]. Shared by
/// the date picker and the calendar.
pub(crate) struct Dates {
    pub(crate) native: Retained<UIDatePicker>,
    mode: DatePickerMode,
    /// The calendar used for conversion. The same as the one passed to the picker.
    calendar: Retained<NSCalendar>,
    /// The current value, **including the parts that cannot be picked**.
    value: Cell<DateTime>,
    min: Cell<Option<DateTime>>,
    max: Cell<Option<DateTime>>,
    handler: ValueHandler<DateTime>,
    target: RefCell<Option<Retained<ActionTarget>>>,
}

impl Dates {
    pub(crate) fn new(
        mtm: MainThreadMarker,
        mode: DatePickerMode,
        style: UIDatePickerStyle,
    ) -> Rc<Self> {
        let native = UIDatePicker::new(mtm);
        native.setDatePickerMode(match mode {
            DatePickerMode::Date => UIDatePickerMode::Date,
            DatePickerMode::Time => UIDatePickerMode::Time,
            DatePickerMode::DateTime => UIDatePickerMode::DateAndTime,
        });
        native.setPreferredDatePickerStyle(style);
        fit_content(&native);
        let calendar = gregorian_calendar();
        native.setCalendar(Some(&calendar));
        let now = now_in(&calendar);
        let this = Rc::new(Self {
            native,
            mode,
            calendar,
            value: Cell::new(now),
            min: Cell::new(None),
            max: Cell::new(None),
            handler: ValueHandler::default(),
            target: RefCell::new(None),
        });
        this.write_native(now);
        let weak = Rc::downgrade(&this);
        let target =
            ActionTarget::on_control(&this.native, UIControlEvents::ValueChanged, move || {
                if let Some(this) = weak.upgrade() {
                    this.native_changed();
                }
            });
        *this.target.borrow_mut() = Some(target);
        this
    }

    pub(crate) fn mode(&self) -> DatePickerMode {
        self.mode
    }

    pub(crate) fn value(&self) -> DateTime {
        self.value.get()
    }

    pub(crate) fn set_value(&self, value: DateTime) {
        let value = self.clamp(value);
        self.value.set(value);
        self.write_native(value);
    }

    pub(crate) fn set_range(&self, min: Option<DateTime>, max: Option<DateTime>) {
        self.min.set(min.map(DateTime::normalized));
        self.max.set(max.map(DateTime::normalized));
        self.write_native_range();
        self.set_value(self.value());
    }

    pub(crate) fn on_change(&self, f: impl FnMut(DateTime) + 'static) {
        self.handler.put(Box::new(f));
    }

    /// Changes the value as the user does, through the control's event.
    pub(crate) fn pick(&self, value: DateTime) {
        if self.native.isEnabled() {
            self.write_native(self.clamp(value));
            self.native
                .sendActionsForControlEvents(UIControlEvents::ValueChanged);
        }
    }

    fn native_changed(&self) {
        let shown = from_ns_date(&self.calendar, &self.native.date());
        let accepted = self.clamp(self.mode.apply(self.value(), shown));
        // 選ばせている部分が表示と食い違うなら (範囲で押し戻したとき)、
        // 表示のほうを直す。`apply` で値が動く = その部分が違う、という意味。
        if self.mode.apply(accepted, shown) != accepted {
            self.write_native(accepted);
        }
        if self.value.replace(accepted) != accepted {
            self.handler.emit(accepted);
        }
    }

    fn clamp(&self, value: DateTime) -> DateTime {
        self.mode.clamp(value, self.min.get(), self.max.get())
    }

    /// Writes the value to the native side, which does not notify it.
    fn write_native(&self, value: DateTime) {
        if let Some(date) = to_ns_date(&self.calendar, value) {
            self.native.setDate(&date);
        }
    }

    /// Passes the minimum and maximum to the native side.
    ///
    /// When only the date can be picked, the minimum is set to 00:00 and the maximum to
    /// 23:59. `UIDatePicker` compares `NSDate`s, so without this a value on the same day
    /// would be rejected just because its time is earlier.
    ///
    /// When only the time can be picked, the date part means nothing, so the bounds are
    /// not passed to the native side (the range is enforced only by naui's clamping).
    fn write_native_range(&self) {
        let (min, max) = match self.mode {
            DatePickerMode::Time => (None, None),
            DatePickerMode::Date => (
                self.min
                    .get()
                    .map(|min| DateTime::date(min.year, min.month, min.day)),
                self.max.get().map(|max| max.with_time(23, 59)),
            ),
            DatePickerMode::DateTime => (self.min.get(), self.max.get()),
        };
        let date = |value: Option<DateTime>| value.and_then(|v| to_ns_date(&self.calendar, v));
        self.native.setMinimumDate(date(min).as_deref());
        self.native.setMaximumDate(date(max).as_deref());
    }
}

struct DatePickerInner {
    native: Retained<UIDatePicker>,
    dates: Rc<Dates>,
}

/// A control for picking a date and time (`UIDatePicker`, compact style).
///
/// Its value right after creation is the platform's current date and time (local
/// time).
#[derive(Clone)]
pub struct DatePicker(Rc<DatePickerInner>);
impl_widget!(DatePicker);

impl DatePicker {
    pub(crate) fn new(mtm: MainThreadMarker, mode: DatePickerMode) -> Self {
        let dates = Dates::new(mtm, mode, UIDatePickerStyle::Compact);
        Self(Rc::new(DatePickerInner {
            native: dates.native.clone(),
            dates,
        }))
    }

    /// What it lets the user pick. Fixed at creation and never changes.
    pub fn mode(&self) -> DatePickerMode {
        self.0.dates.mode()
    }

    /// The current value. Parts that cannot be picked are returned as they were passed.
    pub fn value(&self) -> DateTime {
        self.0.dates.value()
    }

    /// Changes the value without notifying. Out-of-range values are clamped to the
    /// ends, and values that are not valid dates are normalized.
    pub fn set_value(&self, value: DateTime) {
        self.0.dates.set_value(value);
    }

    /// Sets the selectable range. `None` places no limit on that side.
    ///
    /// If the current value falls outside the range, it is clamped to the end without
    /// notifying.
    pub fn set_range(&self, min: Option<DateTime>, max: Option<DateTime>) {
        self.0.dates.set_range(min, max);
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.0.native.setEnabled(enabled);
    }

    /// Called with the new value when the value changes. Setting it again removes the
    /// previous callback.
    pub fn on_change(&self, f: impl FnMut(DateTime) + 'static) {
        self.0.dates.on_change(f);
    }

    /// The real UIKit control. Public as a backend-specific escape hatch.
    pub fn native_picker(&self) -> Retained<UIDatePicker> {
        self.0.native.clone()
    }
}

/// Makes the picker as large as its content. `sizeThatFits:` of a `UIDatePicker` answers
/// with the width it was given.
pub(crate) fn fit_content(picker: &UIDatePicker) {
    // 広げられたときは、中身を先頭に置く (既定では末尾に寄る)。
    picker.setContentHorizontalAlignment(UIControlContentHorizontalAlignment::Leading);
    let weak = objc2::rc::Weak::from_retained(&objc2::Message::retain(picker));
    let size = move || {
        weak.load().map_or((0.0, 0.0), |picker| {
            // SAFETY: UIKit が持つ定数。
            let size = picker.systemLayoutSizeFittingSize(unsafe { UILayoutFittingCompressedSize });
            (size.width.ceil(), size.height.ceil())
        })
    };
    // 縮めると日付の字が消えるので、幅が足りないときも隣に譲らない。
    crate::layout::set_min_content_width(picker, {
        let size = size.clone();
        move || size().0
    });
    crate::layout::set_natural(picker, move |available| {
        let (width, height) = size();
        (width.min(available.width), height)
    });
}

/// The Gregorian calendar. The time zone stays the default (the system's current
/// time zone), and the first day of the week is the one the user set.
pub(crate) fn gregorian_calendar() -> Retained<NSCalendar> {
    let current = NSCalendar::currentCalendar();
    // SAFETY: Foundation が持つ定数。
    let identifier = unsafe { NSCalendarIdentifierGregorian };
    let Some(calendar) = NSCalendar::initWithCalendarIdentifier(NSCalendar::alloc(), identifier)
    else {
        return current;
    };
    // 西暦に固定した暦は、週の始まりと言葉の設定を引き継がない。いまの暦から写す。
    calendar.setLocale(current.locale().as_deref());
    calendar.setFirstWeekday(current.firstWeekday());
    calendar
}

/// The current date and time in that calendar and time zone.
pub(crate) fn now_in(calendar: &NSCalendar) -> DateTime {
    from_ns_date(calendar, &NSDate::now())
}

pub(crate) fn to_ns_date(calendar: &NSCalendar, value: DateTime) -> Option<Retained<NSDate>> {
    let value = value.normalized();
    let components = NSDateComponents::new();
    components.setYear(value.year as isize);
    components.setMonth(value.month as isize);
    components.setDay(value.day as isize);
    components.setHour(value.hour as isize);
    components.setMinute(value.minute as isize);
    components.setSecond(0);
    calendar.dateFromComponents(&components)
}

pub(crate) fn from_ns_date(calendar: &NSCalendar, date: &NSDate) -> DateTime {
    let units = NSCalendarUnit::Year
        | NSCalendarUnit::Month
        | NSCalendarUnit::Day
        | NSCalendarUnit::Hour
        | NSCalendarUnit::Minute;
    let c = calendar.components_fromDate(units, date);
    DateTime {
        year: c.year() as i32,
        month: c.month().clamp(1, 12) as u8,
        day: c.day().clamp(1, 31) as u8,
        hour: c.hour().clamp(0, 23) as u8,
        minute: c.minute().clamp(0, 59) as u8,
    }
    .normalized()
}
