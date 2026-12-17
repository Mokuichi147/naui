//! Sliders, progress bars and spinners.

use std::cell::Cell;
use std::rc::Rc;

use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_ui_kit::{
    UIActivityIndicatorView, UIActivityIndicatorViewStyle, UIControlEvents, UIProgressView,
    UIProgressViewStyle, UISlider, UIView,
};

use crate::layout::{self, Container};
use crate::row::Row;
use crate::trampoline::{ActionTarget, ValueHandler};
use crate::widgets::impl_widget;

/// The width asked for by controls that stretch to whatever they are given.
const TRACK_WIDTH: f64 = 200.0;

/// Asks for [`TRACK_WIDTH`], and for the height the control itself wants.
fn set_track_size(view: &UIView) {
    let height = view.intrinsicContentSize().height.max(4.0);
    layout::set_natural(view, move |available| {
        (TRACK_WIDTH.min(available.width), height)
    });
}

// ----------------------------------------------------------------- Slider

struct SliderInner {
    native: Retained<UISlider>,
    /// The value with the precision it was set with; `UISlider` keeps an `f32`.
    value: Rc<Cell<f64>>,
    handler: Rc<ValueHandler<f64>>,
    _target: Retained<ActionTarget>,
}

/// A slider (`UISlider`).
#[derive(Clone)]
pub struct Slider(Rc<SliderInner>);
impl_widget!(Slider);

impl Slider {
    pub(crate) fn new(mtm: MainThreadMarker, min: f64, max: f64) -> Self {
        let native = UISlider::new(mtm);
        native.setMinimumValue(min as f32);
        native.setMaximumValue(max as f32);
        native.setValue(min as f32);
        set_track_size(&native);
        let value = Rc::new(Cell::new(min));
        let handler: Rc<ValueHandler<f64>> = Rc::default();
        let target = ActionTarget::on_control(&native, UIControlEvents::ValueChanged, {
            let slider = objc2::rc::Weak::from_retained(&native);
            let (value, handler) = (value.clone(), handler.clone());
            move || {
                if let Some(slider) = slider.load() {
                    let moved = f64::from(slider.value()).clamp(min.min(max), max.max(min));
                    value.set(moved);
                    handler.emit(moved);
                }
            }
        });
        Self(Rc::new(SliderInner {
            native,
            value,
            handler,
            _target: target,
        }))
    }

    pub fn value(&self) -> f64 {
        self.0.value.get()
    }

    /// Moves the knob. Values outside the range are brought into it.
    pub fn set_value(&self, value: f64) {
        let (min, max) = (
            f64::from(self.0.native.minimumValue()),
            f64::from(self.0.native.maximumValue()),
        );
        let value = value.max(min).min(max.max(min));
        self.0.value.set(value);
        if self.0.native.value() != value as f32 {
            self.0.native.setValue(value as f32);
        }
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.0.native.setEnabled(enabled);
    }

    /// Called with the value every time the knob moves.
    pub fn on_change(&self, f: impl FnMut(f64) + 'static) {
        self.0.handler.put(Box::new(f));
    }
}

// ------------------------------------------------------------ ProgressBar

struct ProgressInner {
    native: Retained<Container>,
    _row: Row,
    bar: Retained<UIProgressView>,
    busy: Retained<UIActivityIndicatorView>,
    value: Cell<f64>,
    indeterminate: Cell<bool>,
}

/// A progress bar (`UIProgressView`).
///
/// UIKit has no bar for progress that is not known. While
/// [indeterminate](Self::set_indeterminate), an activity indicator is shown in the
/// bar's place.
#[derive(Clone)]
pub struct ProgressBar(Rc<ProgressInner>);
impl_widget!(ProgressBar);

impl ProgressBar {
    pub(crate) fn new(mtm: MainThreadMarker) -> Self {
        let bar = UIProgressView::initWithProgressViewStyle(
            UIProgressView::alloc(mtm),
            UIProgressViewStyle::Default,
        );
        set_track_size(&bar);
        let busy = UIActivityIndicatorView::initWithActivityIndicatorStyle(
            UIActivityIndicatorView::alloc(mtm),
            UIActivityIndicatorViewStyle::Medium,
        );
        busy.setHidden(true);
        let row = Row::new(mtm, 0.0);
        row.push(&bar, true);
        row.push(&busy, true);
        Self(Rc::new(ProgressInner {
            native: row.view(),
            _row: row,
            bar,
            busy,
            value: Cell::new(0.0),
            indeterminate: Cell::new(false),
        }))
    }

    /// 0.0..=1.0.
    pub fn set_value(&self, value: f64) {
        let value = value.clamp(0.0, 1.0);
        self.0.value.set(value);
        self.0.bar.setProgress(value as f32);
    }

    pub fn value(&self) -> f64 {
        self.0.value.get()
    }

    /// Whether to show work whose progress is unknown (indeterminate progress).
    ///
    /// While `true`, an activity indicator spins in place of the bar. Turning it off
    /// returns to showing the value set with [`set_value`](Self::set_value) (the value
    /// is remembered).
    pub fn set_indeterminate(&self, indeterminate: bool) {
        if self.0.indeterminate.replace(indeterminate) == indeterminate {
            return;
        }
        self.0.bar.setHidden(indeterminate);
        self.0.busy.setHidden(!indeterminate);
        if indeterminate {
            self.0.busy.startAnimating();
        } else {
            self.0.busy.stopAnimating();
        }
        layout::invalidate(&self.0.native);
    }

    pub fn is_indeterminate(&self) -> bool {
        self.0.indeterminate.get()
    }

    /// The inner `UIProgressView`. Public as a backend-specific escape hatch.
    pub fn native_progress_view(&self) -> Retained<UIProgressView> {
        self.0.bar.clone()
    }
}

// ---------------------------------------------------------------- Spinner

struct SpinnerInner {
    native: Retained<UIActivityIndicatorView>,
    spinning: Cell<bool>,
}

/// A spinning indicator (`UIActivityIndicatorView`).
#[derive(Clone)]
pub struct Spinner(Rc<SpinnerInner>);
impl_widget!(Spinner);

impl Spinner {
    pub(crate) fn new(mtm: MainThreadMarker) -> Self {
        let native = UIActivityIndicatorView::initWithActivityIndicatorStyle(
            UIActivityIndicatorView::alloc(mtm),
            UIActivityIndicatorViewStyle::Medium,
        );
        // 止めると UIKit が hidden にするが、場所は残す約束なので透明にして止める。
        native.setHidesWhenStopped(false);
        native.startAnimating();
        Self(Rc::new(SpinnerInner {
            native,
            spinning: Cell::new(true),
        }))
    }

    /// Whether it spins. Spins from creation.
    ///
    /// While stopped it is not drawn but keeps its space. Use `set_visible(false)` to
    /// give the space up as well.
    pub fn set_spinning(&self, spinning: bool) {
        if self.0.spinning.replace(spinning) == spinning {
            return;
        }
        self.0.native.setAlpha(if spinning { 1.0 } else { 0.0 });
        if spinning {
            self.0.native.startAnimating();
        } else {
            self.0.native.stopAnimating();
        }
    }

    pub fn is_spinning(&self) -> bool {
        self.0.spinning.get()
    }
}
