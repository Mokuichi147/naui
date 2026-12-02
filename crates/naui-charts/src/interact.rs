//! What the pointer reaches in a chart: the point under it, the tooltip that tells
//! its value, and the part of the axes shown when zoomed in.

use naui::{Align, Color, Painter, Path, Point, Rect, TextColor};

use crate::chart::{
    checked_range, x_extent, y_extent, BarSlot, LINE_HEIGHT, LINE_WIDTH, MARKER_RADIUS, TICK_TEXT,
    TITLE_TEXT,
};
use crate::{Chart, ChartLayout, SeriesKind, Ticks};

/// How close to a dot or a point of a line the pointer must be to reach it
/// (logical pixels).
const HIT_RADIUS: f64 = 12.0;
/// How far to the side of a point of a line the pointer may be and still reach it,
/// when no dot is near (logical pixels).
const LINE_REACH: f64 = 40.0;
/// The space inside the tooltip, its rounding, and its distance from the point.
const TIP_PADDING: f64 = 6.0;
const TIP_RADIUS: f64 = 4.0;
const TIP_OFFSET: f64 = 12.0;
/// The mark before the series' name in the tooltip.
const TIP_SWATCH: f64 = 8.0;
/// The opacity of the range being dragged, and of its edges.
const SELECTION_FILL: f64 = 0.15;
const SELECTION_EDGE: f64 = 0.6;

/// The part of the axes a chart shows: a range of `x`, of `y`, or both. An axis
/// with no range shows what it would without zoom.
///
/// [`ChartView`](crate::ChartView) changes it as the user zooms
/// ([`ChartView::set_zoomable`](crate::ChartView::set_zoomable)), and
/// [`ChartView::set_zoom`](crate::ChartView::set_zoom) sets it from outside.
/// [`Chart::draw_zoomed`] draws with one.
///
/// ```
/// # use naui_charts::Zoom;
/// let zoom = Zoom::new().x(10.0, 20.0);
/// assert_eq!(zoom.x_range(), Some((10.0, 20.0)));
/// assert_eq!(zoom.y_range(), None);
/// assert!(!Zoom::new().is_zoomed());
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Zoom {
    pub(crate) x: Option<(f64, f64)>,
    pub(crate) y: Option<(f64, f64)>,
}

impl Zoom {
    /// Not zoomed: the whole chart.
    pub fn new() -> Zoom {
        Zoom::default()
    }

    /// Shows `x` from `min` to `max`. On a chart with categories, `x` is in
    /// categories (the first one's band runs from -0.5 to 0.5). A range that is
    /// empty or not finite leaves `x` unzoomed.
    pub fn x(mut self, min: f64, max: f64) -> Zoom {
        self.x = checked_range(min, max);
        self
    }

    /// Shows `y` from `min` to `max`. A range that is empty or not finite leaves
    /// `y` unzoomed.
    pub fn y(mut self, min: f64, max: f64) -> Zoom {
        self.y = checked_range(min, max);
        self
    }

    pub fn x_range(&self) -> Option<(f64, f64)> {
        self.x
    }

    pub fn y_range(&self) -> Option<(f64, f64)> {
        self.y
    }

    /// Whether either axis is zoomed.
    pub fn is_zoomed(&self) -> bool {
        self.x.is_some() || self.y.is_some()
    }
}

/// A point of a series that the pointer reached ([`Chart::hit_test`]).
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct Hit {
    /// Which series, as an index into [`Chart::series_list`].
    pub series: usize,
    /// Which point, as an index into the series' [`points`](crate::Series::points).
    pub index: usize,
    /// The point's value `(x, y)`.
    pub value: (f64, f64),
    /// Where the point is drawn on the surface: the dot, or the middle of the end
    /// of the bar.
    pub position: Point,
}

impl Chart {
    /// The point of a series at `position` on a surface the chart was drawn on with
    /// `layout`, or `None` when no point is near.
    ///
    /// A dot or a point of a line is reached within 12 pixels of it. When none is
    /// that close, a bar is reached anywhere over it, and a line at the point
    /// closest to the side (within 40 pixels), so that a line can be followed by
    /// moving along it. Points outside the plot are not reached.
    ///
    /// It looks at every point of every series, so it takes about a millisecond
    /// for a million points.
    pub fn hit_test(&self, layout: &ChartLayout, position: Point) -> Option<Hit> {
        let plot = layout.plot;
        if plot.width <= 0.0 || plot.height <= 0.0 || !reach(plot).contains(position) {
            return None;
        }
        // (段, 距離): 段の小さい方を先に、同じ段では近い方を取る。
        // 0: 点の近く、1: 棒の上、2: 線の点の横。
        let mut best: Option<((u8, f64, f64), Hit)> = None;
        let mut offer = |rank: (u8, f64, f64), hit: Hit| {
            if best.is_none_or(|(old, _)| rank < old) {
                best = Some((rank, hit));
            }
        };
        let shown = reach(plot);
        for (series_index, series) in self.series.iter().enumerate() {
            let bars = match series.kind {
                SeriesKind::Bar => BarSlot::of(self, layout, series_index),
                _ => None,
            };
            for (index, &(x, y)) in series.points.iter().enumerate() {
                if !x.is_finite() || !y.is_finite() {
                    continue;
                }
                let hit = |position: Point| Hit {
                    series: series_index,
                    index,
                    value: (x, y),
                    position,
                };
                if let Some(bars) = &bars {
                    let (left, right) = bars.span(layout, x);
                    let (top, bottom) = bars.extent(layout, y);
                    let middle = (left + right) / 2.0;
                    let end = layout.to_point(0.0, y).y.clamp(plot.y, plot.bottom());
                    // 低い棒も指せるよう、上下に印の大きさだけ広げる。
                    let over = position.x >= left
                        && position.x <= right
                        && position.y >= top - MARKER_RADIUS
                        && position.y <= bottom + MARKER_RADIUS;
                    if over && middle >= plot.x && middle <= plot.right() {
                        let rank = (1, (position.x - middle).abs(), 0.0);
                        offer(rank, hit(Point::new(middle, end)));
                    }
                    continue;
                }
                let at = layout.to_point(x, y);
                if !shown.contains(at) {
                    continue;
                }
                let dx = (position.x - at.x).abs();
                let dy = (position.y - at.y).abs();
                let distance = dx.hypot(dy);
                if distance <= HIT_RADIUS {
                    offer((0, distance, 0.0), hit(at));
                } else if series.kind == SeriesKind::Line && dx <= LINE_REACH {
                    offer((2, dx, dy), hit(at));
                }
            }
        }
        best.map(|(_, hit)| hit)
    }
}

/// The plot with room for the dots on its edges.
fn reach(plot: Rect) -> Rect {
    plot.inset(-(MARKER_RADIUS + 1.0))
}

/// Draws over a chart drawn with `layout`: the point `hit` marked, and a box with
/// its series' name and its value beside it.
pub(crate) fn draw_tooltip(chart: &Chart, layout: &ChartLayout, hit: &Hit, painter: &mut Painter) {
    let Some(series) = chart.series.get(hit.series) else {
        return;
    };
    let dark = painter.is_dark();
    let ink = chart.ink(hit.series, dark);
    let background = tip_background(dark);
    painter.save();

    // 点の印: 棒は縁取り、点と線は背景の色で縁取った少し大きな点。
    match series.kind {
        SeriesKind::Bar => {
            if let Some(bars) = BarSlot::of(chart, layout, hit.series) {
                painter.save();
                painter.clip_rect(layout.plot);
                let path = bars.add(Path::new(), layout, hit.value.0, hit.value.1);
                painter.stroke_path(&path, TextColor::Default, 1.5);
                painter.restore();
            }
        }
        _ => {
            let radius = MARKER_RADIUS + 1.5;
            painter.fill_circle(hit.position, radius + 2.0, background);
            painter.fill_circle(hit.position, radius, ink);
        }
    }

    // 1 行目に x (カテゴリの名前か値)、2 行目に系列の印と名前と y。
    let x_text = x_label(chart, layout, hit.value.0);
    let y_text = format!(
        "{}: {}",
        series.name,
        value_label(&chart.y_axis, layout.y, layout.plot.height, hit.value.1)
    );
    let first = TICK_TEXT * LINE_HEIGHT;
    let second = TITLE_TEXT * LINE_HEIGHT;
    let width = painter
        .text_width(&x_text, TICK_TEXT)
        .max(TIP_SWATCH + 4.0 + painter.text_width(&y_text, TITLE_TEXT))
        + TIP_PADDING * 2.0;
    let height = first + second + TIP_PADDING * 2.0;
    let frame = tip_frame(painter.bounds(), hit.position, width, height);

    let rounded = rounded_rect(frame, TIP_RADIUS);
    painter.fill_path(&rounded, background);
    painter.set_opacity(0.5);
    painter.stroke_path(&rounded, TextColor::Secondary, 1.0);
    painter.set_opacity(1.0);

    painter.set_text_align(Align::Start);
    let left = frame.x + TIP_PADDING;
    let top = frame.y + TIP_PADDING;
    painter.text(
        &x_text,
        Point::new(left, top),
        TICK_TEXT,
        TextColor::Secondary,
    );
    let middle = top + first + TITLE_TEXT * 0.62;
    match series.kind {
        SeriesKind::Line => painter.line(
            Point::new(left, middle),
            Point::new(left + TIP_SWATCH, middle),
            ink,
            LINE_WIDTH,
        ),
        _ => painter.fill_rect(
            Rect::new(left, middle - TIP_SWATCH / 2.0, TIP_SWATCH, TIP_SWATCH),
            ink,
        ),
    }
    painter.text(
        &y_text,
        Point::new(left + TIP_SWATCH + 4.0, top + first),
        TITLE_TEXT,
        TextColor::Default,
    );
    painter.restore();
}

/// Where a tooltip `width` by `height` goes for a point at `at`: above and to the
/// right, or to the other side where there is no room, always inside `bounds`.
pub(crate) fn tip_frame(bounds: Rect, at: Point, width: f64, height: f64) -> Rect {
    let mut x = at.x + TIP_OFFSET;
    if x + width > bounds.right() {
        x = at.x - TIP_OFFSET - width;
    }
    let mut y = at.y - TIP_OFFSET - height;
    if y < bounds.y {
        y = at.y + TIP_OFFSET;
    }
    let x = x.min(bounds.right() - width).max(bounds.x);
    let y = y.min(bounds.bottom() - height).max(bounds.y);
    Rect::new(x, y, width, height)
}

/// The text for `x` in a tooltip: the category's name, or the value.
fn x_label(chart: &Chart, layout: &ChartLayout, x: f64) -> String {
    if let Some(categories) = &chart.categories {
        let index = x.round();
        if index >= 0.0 {
            if let Some(name) = categories.get(index as usize) {
                return name.clone();
            }
        }
    }
    value_label(&chart.x_axis, layout.x, layout.plot.width, x)
}

/// `value` written with the axis' format, or with as many decimals as tell apart
/// two values a pixel apart on an axis showing `range` over `pixels`.
fn value_label(axis: &crate::Axis, range: (f64, f64), pixels: f64, value: f64) -> String {
    // 1 画素ほどの刻みの目盛りの書き方を借りる (目盛りの数の上限で止まる)。
    let ticks = Ticks::within(range.0, range.1, pixels.max(2.0) as usize);
    axis.label(&ticks, value)
}

fn rounded_rect(rect: Rect, radius: f64) -> Path {
    let r = radius.min(rect.width / 2.0).min(rect.height / 2.0);
    let (left, top, right, bottom) = (rect.x, rect.y, rect.right(), rect.bottom());
    Path::new()
        .move_to(Point::new(left + r, top))
        .line_to(Point::new(right - r, top))
        .quad_to(Point::new(right, top), Point::new(right, top + r))
        .line_to(Point::new(right, bottom - r))
        .quad_to(Point::new(right, bottom), Point::new(right - r, bottom))
        .line_to(Point::new(left + r, bottom))
        .quad_to(Point::new(left, bottom), Point::new(left, bottom - r))
        .line_to(Point::new(left, top + r))
        .quad_to(Point::new(left, top), Point::new(left + r, top))
        .close()
}

/// Draws the range being dragged from `from` to `to`: the whole height of the plot
/// between them, or with `both`, the rectangle they span.
pub(crate) fn draw_selection(
    layout: &ChartLayout,
    from: Point,
    to: Point,
    both: bool,
    painter: &mut Painter,
) {
    let frame = selection(layout.plot, from, to, both);
    painter.save();
    painter.set_opacity(SELECTION_FILL);
    painter.fill_rect(frame, TextColor::Accent);
    painter.set_opacity(SELECTION_EDGE);
    painter.stroke_rect(frame.inset(0.5), TextColor::Accent, 1.0);
    painter.restore();
}

/// The rectangle a drag from `from` to `to` selects, inside `plot`.
pub(crate) fn selection(plot: Rect, from: Point, to: Point, both: bool) -> Rect {
    let clamp_x = |x: f64| x.clamp(plot.x, plot.right());
    let clamp_y = |y: f64| y.clamp(plot.y, plot.bottom());
    let (left, right) = (clamp_x(from.x.min(to.x)), clamp_x(from.x.max(to.x)));
    let (top, bottom) = if both {
        (clamp_y(from.y.min(to.y)), clamp_y(from.y.max(to.y)))
    } else {
        (plot.y, plot.bottom())
    };
    Rect::new(left, top, right - left, bottom - top)
}

/// The zoom a drag selecting `frame` on a chart drawn with `layout` gives:
/// `x` from its left to its right edge, and with `both`, `y` too.
pub(crate) fn zoom_to(layout: &ChartLayout, frame: Rect, both: bool, zoom: Zoom) -> Zoom {
    let (left, top) = layout.to_value(Point::new(frame.x, frame.y));
    let (right, bottom) = layout.to_value(Point::new(frame.right(), frame.bottom()));
    let mut next = zoom.x(left, right);
    if both {
        next = next.y(bottom, top);
    }
    next
}

/// The ranges the chart covers without zoom, as a `Zoom`: what `x` and `y` reach
/// in the data, or the ranges set on the axes. Zooming out stops at them.
pub(crate) fn full_ranges(chart: &Chart) -> Zoom {
    let x = chart.x_axis.range.or_else(|| x_extent(chart));
    let y = chart.y_axis.range.or_else(|| {
        let (low, high) = y_extent(chart, None);
        checked_range(low, high)
    });
    Zoom { x, y }
}

/// Scales `range` by `factor` around `center`, without going beyond `full`; `None`
/// once it covers all of `full` (zoomed all the way out).
pub(crate) fn scale_range(
    range: (f64, f64),
    center: f64,
    factor: f64,
    full: (f64, f64),
) -> Option<(f64, f64)> {
    let span = (range.1 - range.0) * factor;
    let full_span = full.1 - full.0;
    if !span.is_finite() || span >= full_span {
        return None;
    }
    // 浮動小数点で区別できなくなる手前で止める。
    let smallest = full_span * 1e-9;
    if span < smallest {
        return Some(range);
    }
    let share = if range.1 > range.0 {
        ((center - range.0) / (range.1 - range.0)).clamp(0.0, 1.0)
    } else {
        0.5
    };
    let low = center - span * share;
    Some(shift_into((low, low + span), full))
}

/// Moves `range` by `delta`, keeping it inside `full` (or as far inside as it was).
pub(crate) fn pan_range(range: (f64, f64), delta: f64, full: (f64, f64)) -> (f64, f64) {
    let low = range.0.min(full.0);
    let high = range.1.max(full.1);
    let span = range.1 - range.0;
    let start = (range.0 + delta).clamp(low, high - span);
    (start, start + span)
}

/// `range` moved to lie inside `full`, when it is no wider.
fn shift_into(range: (f64, f64), full: (f64, f64)) -> (f64, f64) {
    let span = range.1 - range.0;
    let start = range.0.clamp(full.0, full.1 - span);
    (start, start + span)
}

/// The color of the box behind a tooltip. There is no role for it, so it is
/// chosen for light or dark: white, or a dark gray a little lighter than windows.
pub(crate) fn tip_background(dark: bool) -> Color {
    if dark {
        Color::rgb(0x2c, 0x2c, 0x2e)
    } else {
        Color::rgb(0xff, 0xff, 0xff)
    }
}

#[cfg(test)]
mod tests {
    use naui::{DrawCommand, Painter, Point, Rect};

    use super::*;
    use crate::{Axis, Series};

    fn sales() -> Chart {
        Chart::new()
            .categories(["Apr", "May", "Jun", "Jul"])
            .series(Series::bar("2025", [120.0, 90.0, 140.0, 160.0]))
            .series(Series::bar("2026", [130.0, 110.0, 150.0, 175.0]))
            .series(Series::line("Trend", [125.0, 100.0, 145.0, 168.0]))
    }

    fn texts(painter: &Painter) -> Vec<String> {
        painter
            .commands()
            .iter()
            .filter_map(|command| match command {
                DrawCommand::Text { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn side_by_side_bars_are_told_apart() {
        let chart = sales();
        let layout = chart.draw(&mut Painter::new(480.0, 320.0));
        for series in 0..2 {
            let bars = BarSlot::of(&chart, &layout, series).unwrap();
            let (left, right) = bars.span(&layout, 2.0);
            // 線の点から離れた、棒の根元の近く。
            let (_, bottom) = bars.extent(&layout, 140.0);
            let at = Point::new((left + right) / 2.0, bottom - 3.0);
            let hit = chart.hit_test(&layout, at).expect("棒の上");
            assert_eq!((hit.series, hit.index), (series, 2), "{at:?}");
            assert_eq!(hit.value.0, 2.0);
            // 当たった位置は棒の端の中ほど。
            assert!((hit.position.x - at.x).abs() < 1e-9);
        }
    }

    #[test]
    fn a_point_near_the_pointer_wins_over_the_bar_under_it() {
        let chart = sales();
        let layout = chart.draw(&mut Painter::new(480.0, 320.0));
        let point = layout.to_point(1.0, 100.0);
        let hit = chart
            .hit_test(&layout, Point::new(point.x + 3.0, point.y + 2.0))
            .unwrap();
        assert_eq!((hit.series, hit.index), (2, 1));
        assert_eq!(hit.position, point);
    }

    #[test]
    fn a_line_is_reached_from_the_side_and_a_dot_only_up_close() {
        let chart = Chart::new()
            .series(Series::line_xy(
                "Line",
                [(0.0, 0.0), (10.0, 10.0), (5.0, 2.0)],
            ))
            .series(Series::scatter("Dots", [(2.0, 8.0)]));
        let layout = chart.draw(&mut Painter::new(400.0, 300.0));
        // 線の点の真上で遠く離れていても、横の近い点に当たる (x の順でなくてよい)。
        let at = layout.to_point(5.2, 9.0);
        let hit = chart.hit_test(&layout, at).unwrap();
        assert_eq!((hit.series, hit.index), (0, 2));
        // 点は近くでだけ。
        let dot = layout.to_point(2.0, 8.0);
        let hit = chart
            .hit_test(&layout, Point::new(dot.x + 5.0, dot.y - 5.0))
            .unwrap();
        assert_eq!(hit.series, 1);
        let far = chart.hit_test(&layout, Point::new(dot.x, dot.y + 40.0));
        assert_ne!(far.map(|hit| hit.series), Some(1));
        // 描画域の外では何にも当たらない。
        assert_eq!(chart.hit_test(&layout, Point::new(1.0, 1.0)), None);
    }

    #[test]
    fn points_zoomed_out_of_view_are_not_reached() {
        let chart = Chart::new().series(Series::line("Line", [0.0, 1.0, 2.0, 3.0, 4.0]));
        let zoom = Zoom::new().x(2.0, 4.0);
        let layout = chart.draw_zoomed(&mut Painter::new(400.0, 300.0), zoom);
        let left = Point::new(layout.plot().x + 1.0, layout.plot().center().y);
        let hit = chart.hit_test(&layout, left).unwrap();
        assert_eq!(hit.index, 2);
    }

    #[test]
    fn zooming_x_fits_y_to_the_points_shown() {
        let chart = Chart::new().series(Series::line_xy(
            "Line",
            (0..100).map(|i| (i as f64, if i < 50 { 1000.0 } else { 10.0 + i as f64 })),
        ));
        let mut painter = Painter::new(480.0, 320.0);
        let whole = chart.draw(&mut painter);
        assert!(whole.y_range().1 >= 1000.0);
        let layout = chart.draw_zoomed(&mut Painter::new(480.0, 320.0), Zoom::new().x(60.0, 80.0));
        assert_eq!(layout.x_range(), (60.0, 80.0));
        let (low, high) = layout.y_range();
        assert!(
            low <= 70.0 && (90.0..200.0).contains(&high),
            "{low}..{high}"
        );

        // y も決めれば、その通りに。
        let layout = chart.draw_zoomed(
            &mut Painter::new(480.0, 320.0),
            Zoom::new().x(60.0, 80.0).y(0.0, 50.0),
        );
        assert_eq!(layout.y_range(), (0.0, 50.0));
    }

    #[test]
    fn a_zoom_overrides_the_axis_range() {
        let chart = Chart::new()
            .x_axis(Axis::new().range(0.0, 10.0))
            .series(Series::line("Line", [0.0, 1.0, 2.0]));
        let layout = chart.draw_zoomed(&mut Painter::new(400.0, 300.0), Zoom::new().x(1.0, 2.0));
        assert_eq!(layout.x_range(), (1.0, 2.0));
        assert_eq!(full_ranges(&chart).x, Some((0.0, 10.0)));
    }

    #[test]
    fn categories_zoomed_out_of_view_are_not_labeled() {
        let chart = sales();
        let mut painter = Painter::new(480.0, 320.0);
        let layout = chart.draw_zoomed(&mut painter, Zoom::new().x(0.5, 2.5));
        assert_eq!(layout.x_range(), (0.5, 2.5));
        let texts = texts(&painter);
        assert!(texts.iter().any(|t| t == "May") && texts.iter().any(|t| t == "Jun"));
        assert!(!texts.iter().any(|t| t == "Apr" || t == "Jul"), "{texts:?}");
    }

    #[test]
    fn the_tooltip_names_the_series_and_value_and_stays_inside() {
        let chart = sales().y_axis(Axis::new().format(|v| format!("{v} units")));
        let mut painter = Painter::new(480.0, 320.0);
        let layout = chart.draw(&mut painter);
        let at = layout.to_point(3.0, 168.0);
        let hit = chart.hit_test(&layout, at).unwrap();
        let before = painter.commands().len();
        draw_tooltip(&chart, &layout, &hit, &mut painter);
        let texts: Vec<_> = texts(&painter);
        assert!(texts.iter().any(|t| t == "Jul"), "{texts:?}");
        assert!(texts.iter().any(|t| t == "Trend: 168 units"), "{texts:?}");
        // 状態は元通り。
        let added = &painter.commands()[before..];
        let saves = added.iter().filter(|c| **c == DrawCommand::Save).count();
        let restores = added.iter().filter(|c| **c == DrawCommand::Restore).count();
        assert_eq!(saves, restores);
    }

    #[test]
    fn a_value_has_the_decimals_a_pixel_needs() {
        let axis = Axis::new();
        assert_eq!(value_label(&axis, (0.0, 200.0), 200.0, 123.456), "123");
        assert_eq!(value_label(&axis, (0.0, 2.0), 200.0, 1.23456), "1.23");
        assert_eq!(value_label(&axis, (0.0, 200.0), 2000.0, 123.456), "123.5");
    }

    #[test]
    fn the_tooltip_turns_away_from_edges() {
        let bounds = Rect::new(0.0, 0.0, 300.0, 200.0);
        let frame = tip_frame(bounds, Point::new(100.0, 100.0), 80.0, 40.0);
        assert!(frame.x > 100.0 && frame.bottom() < 100.0);
        let frame = tip_frame(bounds, Point::new(280.0, 10.0), 80.0, 40.0);
        assert!(frame.right() < 280.0 && frame.y > 10.0);
        // 面より大きくても、左上は面の中。
        let frame = tip_frame(bounds, Point::new(150.0, 100.0), 400.0, 40.0);
        assert_eq!(frame.x, 0.0);
    }

    #[test]
    fn a_drag_selects_inside_the_plot() {
        let plot = Rect::new(50.0, 20.0, 300.0, 200.0);
        let band = selection(
            plot,
            Point::new(300.0, 100.0),
            Point::new(400.0, 150.0),
            false,
        );
        assert_eq!(band, Rect::new(300.0, 20.0, 50.0, 200.0));
        let both = selection(plot, Point::new(100.0, 100.0), Point::new(60.0, 0.0), true);
        assert_eq!(both, Rect::new(60.0, 20.0, 40.0, 80.0));

        let chart = Chart::new().series(Series::line("Line", [0.0, 10.0]));
        let layout = chart.draw(&mut Painter::new(400.0, 300.0));
        let plot = layout.plot();
        let frame = Rect::new(plot.x, plot.y, plot.width / 2.0, plot.height / 2.0);
        let zoom = zoom_to(&layout, frame, true, Zoom::new());
        let (x0, x1) = layout.x_range();
        let (y0, y1) = layout.y_range();
        assert_eq!(zoom.x_range(), Some((x0, (x0 + x1) / 2.0)));
        assert_eq!(zoom.y_range(), Some(((y0 + y1) / 2.0, y1)));
        let x_only = zoom_to(&layout, frame, false, Zoom::new());
        assert_eq!(x_only.y_range(), None);
    }

    #[test]
    fn the_wheel_zooms_around_a_point_and_stops_at_the_whole() {
        let full = (0.0, 100.0);
        // 中心の位置の割合は変わらない。
        let range = scale_range((0.0, 100.0), 25.0, 0.5, full).unwrap();
        assert_eq!(range, (12.5, 62.5));
        // 端を越えれば中へ寄せる。
        let range = scale_range((60.0, 100.0), 100.0, 1.2, full).unwrap();
        assert!((range.1 - 100.0).abs() < 1e-9 && (range.0 - 52.0).abs() < 1e-9);
        // 全体以上に広げると、ズームを外す。
        assert_eq!(scale_range((10.0, 90.0), 50.0, 1.5, full), None);
        // 細かすぎるところでは止まる。
        let tiny = (50.0, 50.0 + 1e-8);
        assert_eq!(scale_range(tiny, 50.0, 0.5, full), Some(tiny));
    }

    #[test]
    fn panning_stays_inside_the_whole() {
        assert_eq!(pan_range((10.0, 20.0), 5.0, (0.0, 100.0)), (15.0, 25.0));
        assert_eq!(pan_range((10.0, 20.0), -50.0, (0.0, 100.0)), (0.0, 10.0));
        assert_eq!(pan_range((85.0, 95.0), 50.0, (0.0, 100.0)), (90.0, 100.0));
        // 全体からはみ出していた分までは戻らない。
        assert_eq!(pan_range((-5.0, 5.0), -10.0, (0.0, 100.0)), (-5.0, 5.0));
    }
}
