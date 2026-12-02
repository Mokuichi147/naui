//! Line, bar and scatter charts for [naui](https://crates.io/crates/naui), drawn on
//! its [`Canvas`] with each platform's own 2D API (Core Graphics, cairo, Direct2D,
//! the 2D context of `<canvas>`).
//!
//! A [`Chart`] is a value: its [`Series`], its [`Axis`] settings and its
//! [`Legend`]. [`ChartView`] shows one in a `Canvas` and draws it again when it
//! changes, when the surface is resized and when the appearance switches between
//! light and dark. [`Chart::draw`] draws one on any [`Painter`], to put a chart in
//! part of a drawing of your own or to look at the drawing commands in a test.
//!
//! ```no_run
//! use naui::Settings;
//! use naui_charts::{Axis, Chart, ChartView, Series};
//!
//! fn main() -> naui::Result<()> {
//!     naui::run(Settings::new("sales"), |ui| {
//!         let window = ui.window("Sales", 640.0, 400.0)?;
//!         let chart = Chart::new()
//!             .categories(["Apr", "May", "Jun", "Jul"])
//!             .y_axis(Axis::new().title("Units"))
//!             .series(Series::bar("2025", [120.0, 90.0, 140.0, 160.0]))
//!             .series(Series::line("2026", [130.0, 110.0, 150.0, 175.0]));
//!         let view = ChartView::new(ui, chart)?;
//!         window.set_child(&view);
//!         window.show();
//!         Ok(())
//!     })
//! }
//! ```
//!
//! # Tooltips and zooming
//!
//! A [`ChartView`] shows the value of the point under the pointer in a small box
//! drawn on the `Canvas` beside it ([`ChartView::set_tooltips`]). After
//! [`ChartView::set_zoomable`], dragging across the plot zooms into the range of
//! `x` dragged over (with ⇧ held, into the rectangle dragged), the wheel with ⌘ on
//! macOS or Ctrl elsewhere zooms in and out around the pointer, and a sideways
//! scroll moves along `x` while zoomed in. [`ChartView::set_zoom`] sets the range
//! shown from outside, and [`Chart::hit_test`] finds the point at a position for
//! charts drawn with [`Chart::draw`].
//!
//! # Colors
//!
//! Axes, tick labels, grid lines and the legend's text are drawn in the platform's
//! text colors ([`TextColor::Secondary`](naui::TextColor::Secondary) and
//! [`TextColor::Default`](naui::TextColor::Default)), which `Canvas` resolves for
//! the appearance it is shown in. Series take a fixed palette
//! ([`series_color`]) with its own colors for light and for dark, chosen so that
//! neighbors stay apart for the common kinds of color blindness. A series can have
//! a color of its own, including a role such as `TextColor::Accent`
//! ([`Series::color`]).
//!
//! # Many points
//!
//! A line with more points than about four per pixel of its width keeps, in each
//! pixel column, its first, last, highest and lowest point, so it looks the same
//! with far fewer. A scatter series with more than 2,000 points leaves out a dot
//! that would land on one already drawn. The bars, the line and the dots of a
//! series are each one shape filled or stroked once, not one command per point.

mod chart;
mod interact;
mod palette;
mod thin;
mod ticks;

#[cfg(test)]
mod tests;

use std::cell::RefCell;
use std::rc::Rc;

use naui::{
    AsWidget, Canvas, EventResponse, Painter, Point, PointerButton, PointerEvent, PointerPhase,
    Result, Sizing, Ui, Widget, WHEEL_STEP,
};

pub use chart::{Axis, Chart, ChartLayout, Legend, Series, SeriesKind};
pub use interact::{Hit, Zoom};
pub use palette::{series_color, PALETTE_LEN};
pub use ticks::Ticks;

/// How far the pointer must move with the button held before it is a drag that
/// zooms, not a click (logical pixels).
const DRAG_THRESHOLD: f64 = 4.0;
/// How much one notch of the wheel zooms: the range shown is this much wider or
/// narrower.
const WHEEL_ZOOM: f64 = 1.25;

/// A [`Chart`] shown in a [`Canvas`].
///
/// It draws the chart again when it is changed ([`set_chart`](Self::set_chart),
/// [`update`](Self::update)), when the surface changes size and when the appearance
/// switches between light and dark.
///
/// It shows the value of the point under the pointer in a tooltip drawn beside it
/// ([`set_tooltips`](Self::set_tooltips)), and can be zoomed into with the pointer
/// once [`set_zoomable`](Self::set_zoomable) allows it. See
/// [Tooltips and zooming](crate#tooltips-and-zooming).
///
/// It implements [`AsWidget`], so it goes into a container as it is
/// (`stack.append(&view)`), and the common methods ([`set_sizing`](AsWidget::set_sizing),
/// [`set_visible`](AsWidget::set_visible) and the others) reach the `Canvas` inside
/// it. A `Canvas` has no size of its own; the view starts filling its parent and at
/// least 160 by 120 pixels.
///
/// ```no_run
/// # use naui::{AsWidget, Orientation, Result, Sizing, Ui};
/// # use naui_charts::{Chart, ChartView, Series};
/// # fn build(ui: &Ui) -> Result<()> {
/// let stack = ui.stack(Orientation::Vertical)?;
/// let view = ChartView::new(ui, Chart::new().series(Series::line("Load", [0.2, 0.5, 0.4])))?;
/// view.set_sizing(Sizing::fill_width().height(naui::Length::Fixed(240.0)));
/// stack.append(&view);
/// // Later, add the latest value; the chart draws itself again.
/// view.update(|chart| chart.series_mut()[0].points_mut().push((3.0, 0.7)));
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct ChartView {
    canvas: Canvas,
    state: Rc<RefCell<State>>,
    handlers: Rc<Handlers>,
}

struct State {
    /// Shared with a draw in progress, so that drawing does not hold the borrow.
    chart: Rc<Chart>,
    layout: Option<ChartLayout>,
    zoom: Zoom,
    tooltips: bool,
    zoomable: bool,
    /// Where the pointer last moved over the surface with no button held, while it
    /// is over the plot.
    pointer: Option<Point>,
    /// The point the tooltip shows, found again at each draw from `pointer`.
    hover: Option<Hit>,
    drag: Option<Drag>,
}

/// A drag with the primary button that zooms when it is let go.
#[derive(Clone, Copy)]
struct Drag {
    from: Point,
    to: Point,
    /// ⇧ was held when it started: a rectangle, zooming both axes.
    both: bool,
    /// It has gone farther than a click.
    moved: bool,
}

/// A closure the app registered, taken out while it runs.
type Callback<T> = RefCell<Option<Box<dyn FnMut(T)>>>;

#[derive(Default)]
struct Handlers {
    hover: Callback<Option<Hit>>,
    zoom: Callback<Zoom>,
}

impl Handlers {
    fn hover(&self, hit: Option<Hit>) {
        call(&self.hover, hit);
    }

    fn zoom(&self, zoom: Zoom) {
        call(&self.zoom, zoom);
    }
}

fn call<T>(slot: &Callback<T>, value: T) {
    // 閉包の中から登録し直されてもよいよう、取り出してから呼ぶ。
    let Some(mut f) = slot.borrow_mut().take() else {
        return;
    };
    f(value);
    let mut slot = slot.borrow_mut();
    if slot.is_none() {
        *slot = Some(f);
    }
}

impl ChartView {
    /// A `Canvas` showing `chart`.
    pub fn new(ui: &Ui, chart: Chart) -> Result<ChartView> {
        let canvas = ui.canvas()?;
        canvas.set_sizing(Sizing::fill().min_width(160.0).min_height(120.0));
        let state = Rc::new(RefCell::new(State {
            chart: Rc::new(chart),
            layout: None,
            zoom: Zoom::new(),
            tooltips: true,
            zoomable: false,
            pointer: None,
            hover: None,
            drag: None,
        }));
        let handlers = Rc::new(Handlers::default());
        // 描画とポインタの閉包が状態を強く持つ。ChartView を手放しても、Canvas が
        // 窓にある限り描き続けるため (状態は Canvas を持たないので循環しない)。
        canvas.on_draw({
            let state = state.clone();
            move |painter: &mut Painter| draw(&state, painter)
        });
        canvas.on_pointer({
            let state = state.clone();
            let handlers = handlers.clone();
            let canvas = canvas.clone();
            move |event| pointer(&state, &handlers, &canvas, event)
        });
        canvas.on_wheel({
            let state = state.clone();
            let handlers = handlers.clone();
            let canvas = canvas.clone();
            move |event| wheel(&state, &handlers, &canvas, event)
        });
        canvas.redraw();
        Ok(ChartView {
            canvas,
            state,
            handlers,
        })
    }

    /// The `Canvas` the chart is drawn on, to read its size or to send it pointer
    /// events in a test ([`Canvas::send_pointer`]).
    ///
    /// The view listens to the pointer and the wheel on it for the tooltip and
    /// zooming, so do not set [`Canvas::on_pointer`] or [`Canvas::on_wheel`]: either
    /// replaces the view's own. Use [`on_hover`](Self::on_hover),
    /// [`on_zoom`](Self::on_zoom) and [`layout`](Self::layout) instead.
    ///
    /// To put the chart in a container or size it, use the view itself: it
    /// implements [`AsWidget`].
    pub fn canvas(&self) -> &Canvas {
        &self.canvas
    }

    /// The chart shown.
    pub fn chart(&self) -> Chart {
        (*self.state.borrow().chart).clone()
    }

    /// Shows `chart` instead. The [zoom](Self::zoom) stays as it is.
    pub fn set_chart(&self, chart: Chart) {
        self.state.borrow_mut().chart = Rc::new(chart);
        self.canvas.redraw();
    }

    /// Changes the chart shown in place and draws it again. The [zoom](Self::zoom)
    /// stays as it is, so new points added beyond the range shown stay out of view
    /// until it changes.
    pub fn update(&self, f: impl FnOnce(&mut Chart)) {
        {
            let mut state = self.state.borrow_mut();
            f(Rc::make_mut(&mut state.chart));
        }
        self.canvas.redraw();
    }

    /// Where the chart was drawn the last time, to turn a pointer position on the
    /// `Canvas` into values ([`ChartLayout::to_value`]). `None` until it has been
    /// drawn.
    pub fn layout(&self) -> Option<ChartLayout> {
        self.state.borrow().layout
    }

    /// Whether the value under the pointer is shown in a tooltip. On by default.
    ///
    /// The tooltip is drawn on the `Canvas`, above and to the right of the point,
    /// or on the other side near an edge. It goes away when the pointer moves off
    /// the plot. A `Canvas` is not told when the pointer leaves it, so after a
    /// quick move straight off the plot's top or right edge it can stay until the
    /// pointer comes back.
    pub fn set_tooltips(&self, shown: bool) {
        let changed = {
            let mut state = self.state.borrow_mut();
            state.tooltips = shown;
            let had = state.hover.is_some();
            if !shown {
                state.pointer = None;
                state.hover = None;
            }
            !shown && had
        };
        if changed {
            self.canvas.redraw();
            self.handlers.hover(None);
        }
    }

    /// Lets the user zoom in with the pointer. Off by default, so that a chart in a
    /// scroll view does not take the wheel.
    ///
    /// - Dragging across the plot with the primary button zooms `x` to the range
    ///   dragged over, shown as a band while dragging; `y` then fits the points in
    ///   that range. With ⇧ held at the start, it zooms both axes to the rectangle
    ///   dragged.
    /// - The wheel with the platform's primary key (⌘ on macOS, Ctrl elsewhere)
    ///   zooms in and out around the pointer, and stops at the whole chart. The
    ///   wheel without it goes on to the scroll view around the chart.
    /// - Scrolling sideways (a trackpad, or a tilting wheel) while zoomed in moves
    ///   along `x`.
    ///
    /// [`set_zoom`](Self::set_zoom) with [`Zoom::new`] shows the whole chart again,
    /// for a button that resets the zoom, say.
    pub fn set_zoomable(&self, zoomable: bool) {
        let mut state = self.state.borrow_mut();
        state.zoomable = zoomable;
        if !zoomable && state.drag.take().is_some() {
            drop(state);
            self.canvas.redraw();
        }
    }

    /// The part of the axes shown.
    pub fn zoom(&self) -> Zoom {
        self.state.borrow().zoom
    }

    /// Shows the part of the axes `zoom` gives, or the whole chart with
    /// [`Zoom::new`]. It works whether or not [`set_zoomable`](Self::set_zoomable)
    /// lets the user zoom, and [`on_zoom`](Self::on_zoom) is not called.
    pub fn set_zoom(&self, zoom: Zoom) {
        self.state.borrow_mut().zoom = zoom;
        self.canvas.redraw();
    }

    /// Called when the user zooms with the pointer, with the new zoom. Not called
    /// for [`set_zoom`](Self::set_zoom). Setting it again replaces the previous
    /// closure.
    pub fn on_zoom(&self, f: impl FnMut(Zoom) + 'static) {
        *self.handlers.zoom.borrow_mut() = Some(Box::new(f));
    }

    /// The point the pointer is on, as the tooltip shows it (and while tooltips
    /// are off, `None`).
    pub fn hovered(&self) -> Option<Hit> {
        self.state.borrow().hover
    }

    /// Called when the pointer moves onto another point, with that point, or with
    /// `None` when it moves off the points. Not called while tooltips are off.
    /// Setting it again replaces the previous closure.
    pub fn on_hover(&self, f: impl FnMut(Option<Hit>) + 'static) {
        *self.handlers.hover.borrow_mut() = Some(Box::new(f));
    }
}

fn draw(state: &Rc<RefCell<State>>, painter: &mut Painter) {
    // 描いている間は借用を持たない (書式の関数から update されてもよいように)。
    let (chart, zoom) = {
        let state = state.borrow();
        (state.chart.clone(), state.zoom)
    };
    let layout = chart.draw_zoomed(painter, zoom);
    // 指している点は、描いた配置で探し直す (大きさや値が変わっても合うように)。
    let (pointer, drag) = {
        let mut state = state.borrow_mut();
        state.layout = Some(layout);
        (state.pointer, state.drag)
    };
    let hover = pointer.and_then(|at| chart.hit_test(&layout, at));
    if let Some(drag) = drag.filter(|drag| drag.moved) {
        interact::draw_selection(&layout, drag.from, drag.to, drag.both, painter);
    } else if let Some(hit) = &hover {
        interact::draw_tooltip(&chart, &layout, hit, painter);
    }
    state.borrow_mut().hover = hover;
}

fn pointer(state: &Rc<RefCell<State>>, handlers: &Handlers, canvas: &Canvas, event: PointerEvent) {
    let mut redraw = false;
    let mut zoomed = None;
    let before;
    let after;
    {
        let mut state = state.borrow_mut();
        let Some(layout) = state.layout else {
            return;
        };
        before = state.hover;
        match event.phase {
            PointerPhase::Down => {
                let over = layout.plot.contains(event.point);
                if state.zoomable && over && event.button == Some(PointerButton::Primary) {
                    state.drag = Some(Drag {
                        from: event.point,
                        to: event.point,
                        both: event.modifiers.shift,
                        moved: false,
                    });
                }
            }
            PointerPhase::Move => {
                if let Some(drag) = &mut state.drag {
                    drag.to = event.point;
                    let distance = (drag.to.x - drag.from.x).hypot(drag.to.y - drag.from.y);
                    drag.moved |= distance >= DRAG_THRESHOLD;
                    if drag.moved {
                        // 引いている間はツールチップを出さない。
                        state.pointer = None;
                        redraw = true;
                    }
                } else if state.tooltips {
                    // 描画域の外へ出たら消す (Canvas から出たことは知らされない)。
                    let reach = layout.plot.inset(-(chart::MARKER_RADIUS + 1.0));
                    state.pointer = reach.contains(event.point).then_some(event.point);
                    let hit = state
                        .pointer
                        .and_then(|at| state.chart.hit_test(&layout, at));
                    redraw = hit != state.hover;
                    // 次の描画を待たずに、指している点を変える。
                    state.hover = hit;
                }
            }
            PointerPhase::Up => {
                if let Some(drag) = state.drag.take() {
                    if drag.moved {
                        let frame = interact::selection(layout.plot, drag.from, drag.to, drag.both);
                        if frame.width >= 1.0 && (!drag.both || frame.height >= 1.0) {
                            let zoom = interact::zoom_to(&layout, frame, drag.both, state.zoom);
                            state.zoom = zoom;
                            zoomed = Some(zoom);
                        }
                        redraw = true;
                    }
                }
            }
            _ => {}
        }
        after = state.hover;
    }
    if redraw {
        canvas.redraw();
    }
    if before != after {
        handlers.hover(after);
    }
    if let Some(zoom) = zoomed {
        handlers.zoom(zoom);
    }
}

fn wheel(
    state: &Rc<RefCell<State>>,
    handlers: &Handlers,
    canvas: &Canvas,
    event: PointerEvent,
) -> EventResponse {
    let zoom = {
        let state = state.borrow();
        let Some(layout) = state.layout else {
            return EventResponse::Continue;
        };
        if !state.zoomable || !layout.plot.contains(event.point) {
            return EventResponse::Continue;
        }
        let full = interact::full_ranges(&state.chart);
        let zoom = state.zoom;
        if event.modifiers.primary() && event.wheel_y != 0.0 {
            // 手前へ回す (正) と広く、奥へ回すと狭く。量に応じて指数で。
            let factor = WHEEL_ZOOM.powf(event.wheel_y / WHEEL_STEP);
            let (x, y) = layout.to_value(event.point);
            let mut next = zoom;
            next.x = full
                .x
                .and_then(|full| interact::scale_range(layout.x, x, factor, full));
            // y は、拡大していれば x と一緒に。していなければ見えている点に合わせたまま。
            if zoom.y.is_some() {
                next.y = full
                    .y
                    .and_then(|full| interact::scale_range(layout.y, y, factor, full));
            }
            next
        } else if zoom.x.is_some() && event.wheel_x.abs() > event.wheel_y.abs() {
            // 横へのスクロールで x に沿って動かす。
            let span = layout.x.1 - layout.x.0;
            let delta = event.wheel_x / layout.plot.width * span;
            let mut next = zoom;
            next.x = full
                .x
                .map(|full| interact::pan_range(layout.x, delta, full));
            next
        } else {
            return EventResponse::Continue;
        }
    };
    let changed = {
        let mut state = state.borrow_mut();
        let changed = state.zoom != zoom;
        state.zoom = zoom;
        changed
    };
    if changed {
        canvas.redraw();
        handlers.zoom(zoom);
    }
    EventResponse::Handled
}

impl AsWidget for ChartView {
    /// The `Canvas` the chart is drawn on.
    fn as_widget(&self) -> &dyn Widget {
        &self.canvas
    }
}
