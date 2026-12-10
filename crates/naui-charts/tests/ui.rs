//! Charts drawn on each platform's real `Canvas`: the platform measures the text
//! and resolves the colors of the roles, and the surface draws again when the
//! chart changes or the appearance switches.
//!
//! ```sh
//! cargo test -p naui-charts --test ui                                  # macOS, Linux, Windows
//! cargo test -p naui-charts --test ui --target wasm32-unknown-unknown  # the Web, in a browser
//! ```

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use naui::{
    testing, AsWidget, Color, DrawCommand, EventResponse, Modifiers, Paint, Point, PointerButton,
    PointerEvent, PointerPhase, Result, Sizing, Theme, Ui, WHEEL_STEP,
};
use naui_charts::{series_color, Axis, Chart, ChartView, Hit, Series, Zoom};

naui::test_cases!(
    chart_view_draws_and_redraws,
    a_dropped_view_keeps_drawing,
    chart_follows_light_and_dark,
    hovering_a_point_shows_its_value,
    dragging_zooms_into_the_range,
    the_wheel_zooms_only_with_the_primary_key,
    small_wheel_steps_add_up
);

fn sales() -> Chart {
    Chart::new()
        .categories(["Apr", "May", "Jun", "Jul"])
        .y_axis(Axis::new().title("Units"))
        .series(Series::bar("2025", [120.0, 90.0, 140.0, 160.0]))
        .series(Series::line("2026", [130.0, 110.0, 150.0, 175.0]))
}

/// A `ChartView` is drawn once it is shown, inside its `Canvas`, and again after
/// `update`.
async fn chart_view_draws_and_redraws(ui: Ui) -> Result<()> {
    let window = ui.window("chart", 480.0, 320.0)?;
    let view = ChartView::new(&ui, sales())?;
    window.set_child(&view);
    window.show();
    testing::wait_until(&ui, || view.layout().is_some()).await?;
    testing::wait_until(&ui, || view.canvas().size().0 > 0.0).await?;
    let (width, height) = view.canvas().size();
    let layout = view.layout().unwrap();
    let plot = layout.plot();
    assert!(
        plot.x > 0.0 && plot.right() <= width,
        "{plot:?} in {width} x {height}"
    );
    assert!(
        plot.y > 0.0 && plot.bottom() <= height,
        "{plot:?} in {width} x {height}"
    );
    assert_eq!(layout.x_range(), (-0.5, 3.5));

    view.update(|chart| {
        chart
            .series_mut()
            .push(Series::scatter("Peak", [(2.0, 1000.0)]));
    });
    testing::wait_until(&ui, || {
        view.layout()
            .is_some_and(|layout| layout.y_range().1 >= 1000.0)
    })
    .await?;

    // 大きさが変わっても描き直す。大きさは AsWidget を通して Canvas へ届く。
    view.set_sizing(Sizing::fixed(300.0, 200.0));
    testing::wait_until(&ui, || {
        view.layout()
            .is_some_and(|layout| layout.plot().right() <= 300.0)
    })
    .await?;
    testing::wait_until(&ui, || view.canvas().size() == (300.0, 200.0)).await?;
    view.set_visible(false);
    assert!(!view.canvas().is_visible());
    assert!(!view.is_visible());
    window.close();
    Ok(())
}

/// A `ChartView` let go of once its `Canvas` is in the window still draws: the
/// `Canvas` keeps what it draws.
async fn a_dropped_view_keeps_drawing(ui: Ui) -> Result<()> {
    let window = ui.window("chart dropped", 480.0, 320.0)?;
    // y の目盛りを書くたびに数える (描かれたことの印)。
    let labels = Rc::new(Cell::new(0));
    let chart = sales().y_axis(Axis::new().format({
        let labels = labels.clone();
        move |value| {
            labels.set(labels.get() + 1);
            format!("{value}")
        }
    }));
    let view = ChartView::new(&ui, chart)?;
    window.set_child(&view);
    drop(view);
    window.show();
    testing::wait_until(&ui, || labels.get() > 0).await?;
    window.close();
    Ok(())
}

/// What one draw on the real surface used.
#[derive(Debug, Clone, PartialEq)]
struct Drawn {
    dark: bool,
    /// The color of the legend's text (`TextColor::Default`).
    legend_text: Option<Color>,
    fills: Vec<Color>,
    widest_label: f64,
}

/// The chart takes the platform's text colors for the appearance it is shown in,
/// and the palette for light or dark, and draws again on a switch.
async fn chart_follows_light_and_dark(ui: Ui) -> Result<()> {
    let window = ui.window("chart theme", 480.0, 320.0)?;
    let canvas = ui.canvas()?;
    canvas.set_sizing(Sizing::fill());
    let drawn: Rc<RefCell<Option<Drawn>>> = Rc::default();
    canvas.on_draw({
        let drawn = drawn.clone();
        move |painter| {
            sales().draw(painter);
            let mut legend_text = None;
            let mut fills = Vec::new();
            for command in painter.commands() {
                match command {
                    DrawCommand::Text { text, color, .. } if text == "2025" => {
                        legend_text = Some(*color)
                    }
                    DrawCommand::Fill {
                        paint: Paint::Color(color),
                        ..
                    } => fills.push(*color),
                    _ => {}
                }
            }
            *drawn.borrow_mut() = Some(Drawn {
                dark: painter.is_dark(),
                legend_text,
                fills,
                widest_label: painter.text_width("160", 11.0),
            });
        }
    });
    window.set_child(&canvas);
    window.show();

    let drawn_in = |dark: bool| {
        let drawn = drawn.clone();
        move || drawn.borrow().as_ref().is_some_and(|d| d.dark == dark)
    };
    ui.set_theme(Theme::Light)?;
    testing::wait_until(&ui, drawn_in(false)).await?;
    let light = drawn.borrow().clone().unwrap();
    // 文字幅は環境のフォントで測っている (固定の推定は 1 文字に大きさの半分)。
    assert!(light.widest_label > 0.0);
    assert!(light.fills.contains(&series_color(0, false)), "{light:?}");

    ui.set_theme(Theme::Dark)?;
    let switched = testing::wait_until(&ui, drawn_in(true)).await;
    ui.set_theme(Theme::System)?;
    switched?;
    let dark = drawn.borrow().clone().unwrap();
    assert!(dark.fills.contains(&series_color(0, true)), "{dark:?}");
    assert!(!dark.fills.contains(&series_color(0, false)), "{dark:?}");
    // 文字色は環境が外観に合わせて解決する: 明るい外観では暗く、暗い外観では明るい。
    // 副次の色 (Web の GrayText など) は中ほどの灰色のことがあるので、本文の色で見る。
    let luminance = |c: Color| 0.2126 * c.r as f64 + 0.7152 * c.g as f64 + 0.0722 * c.b as f64;
    assert!(
        light.legend_text.is_some_and(|c| luminance(c) < 128.0),
        "{light:?}"
    );
    assert!(
        dark.legend_text.is_some_and(|c| luminance(c) > 128.0),
        "{dark:?}"
    );
    window.close();
    Ok(())
}

/// Pointer events sent to the `Canvas` find the point under the pointer and draw a
/// tooltip with its value; moving off the plot takes it away.
async fn hovering_a_point_shows_its_value(ui: Ui) -> Result<()> {
    let window = ui.window("chart hover", 480.0, 320.0)?;
    // y の値を書くたびに記録する (目盛りとツールチップの両方)。
    let written: Rc<RefCell<Vec<f64>>> = Rc::default();
    let chart = sales().y_axis(Axis::new().format({
        let written = written.clone();
        move |value| {
            written.borrow_mut().push(value);
            format!("{value}")
        }
    }));
    let view = ChartView::new(&ui, chart)?;
    window.set_child(&view);
    window.show();
    testing::wait_until(&ui, || view.layout().is_some_and(|l| l.plot().width > 0.0)).await?;
    let hovered: Rc<RefCell<Vec<Option<Hit>>>> = Rc::default();
    view.on_hover({
        let hovered = hovered.clone();
        move |hit| hovered.borrow_mut().push(hit)
    });

    // 5 月の 1 本目の棒 (90) の根元の近く。2 本目の線の点 (110) からは遠い。
    let layout = view.layout().unwrap();
    assert!(!written.borrow().contains(&90.0), "{:?}", written.borrow());
    let point = layout.to_point(1.0 - 0.2, 20.0);
    let canvas = view.canvas();
    canvas.send_pointer(PointerEvent::new(PointerPhase::Move, point));
    let hit = view.hovered().expect("棒");
    assert_eq!((hit.series, hit.index, hit.value), (0, 1, (1.0, 90.0)));
    assert_eq!(*hovered.borrow(), [Some(hit)]);
    // 同じ点の上で動いても、知らせは増えない。
    canvas.send_pointer(PointerEvent::new(
        PointerPhase::Move,
        Point::new(point.x + 1.0, point.y),
    ));
    assert_eq!(hovered.borrow().len(), 1);
    // 描き直すと、ツールチップに値 (目盛りに無い 90) が書かれる。
    testing::wait_until(&ui, || written.borrow().contains(&90.0)).await?;

    // 描画域の外へ出ると消える。
    canvas.send_pointer(PointerEvent::new(PointerPhase::Move, Point::new(1.0, 1.0)));
    assert_eq!(view.hovered(), None);
    assert_eq!(*hovered.borrow(), [Some(hit), None]);

    // 切ると、点の上でも出ない。
    view.set_tooltips(false);
    canvas.send_pointer(PointerEvent::new(PointerPhase::Move, point));
    assert_eq!(view.hovered(), None);
    window.close();
    Ok(())
}

/// Dragging across the plot of a zoomable view zooms `x` into the range dragged
/// over; without `set_zoomable` it does nothing.
async fn dragging_zooms_into_the_range(ui: Ui) -> Result<()> {
    let window = ui.window("chart drag", 480.0, 320.0)?;
    let chart = Chart::new().series(Series::line("Line", (0..=100).map(f64::from)));
    let view = ChartView::new(&ui, chart)?;
    window.set_child(&view);
    window.show();
    testing::wait_until(&ui, || view.layout().is_some_and(|l| l.plot().width > 0.0)).await?;
    let zooms: Rc<RefCell<Vec<Zoom>>> = Rc::default();
    view.on_zoom({
        let zooms = zooms.clone();
        move |zoom| zooms.borrow_mut().push(zoom)
    });
    let canvas = view.canvas();
    let layout = view.layout().unwrap();
    let y = layout.plot().center().y;
    let from = Point::new(layout.to_point(20.0, 0.0).x, y);
    let to = Point::new(layout.to_point(40.0, 0.0).x, y);
    let drag = |canvas: &naui::Canvas| {
        let press = |phase| PointerEvent::new(phase, from).button(Some(PointerButton::Primary));
        canvas.send_pointer(press(PointerPhase::Down));
        canvas.send_pointer(PointerEvent::new(PointerPhase::Move, to));
        canvas.send_pointer(
            PointerEvent::new(PointerPhase::Up, to).button(Some(PointerButton::Primary)),
        );
    };

    drag(canvas);
    assert_eq!(view.zoom(), Zoom::new(), "set_zoomable の前は何もしない");

    view.set_zoomable(true);
    drag(canvas);
    let zoom = view.zoom();
    let (low, high) = zoom.x_range().expect("x を拡大");
    assert!(
        (low - 20.0).abs() < 0.5 && (high - 40.0).abs() < 0.5,
        "{zoom:?}"
    );
    assert_eq!(zoom.y_range(), None);
    assert_eq!(*zooms.borrow(), [zoom]);
    testing::wait_until(&ui, || {
        view.layout().is_some_and(|l| l.x_range() == (low, high))
    })
    .await?;
    // y は見えている点に合わせる。
    let (y_low, y_high) = view.layout().unwrap().y_range();
    assert!(y_low >= 10.0 && y_high <= 50.0, "{y_low}..{y_high}");

    // 外から全体に戻す。on_zoom は呼ばれない。
    view.set_zoom(Zoom::new());
    assert_eq!(zooms.borrow().len(), 1);
    testing::wait_until(&ui, || {
        view.layout().is_some_and(|l| l.x_range().1 >= 100.0)
    })
    .await?;

    // 押して離しただけでは拡大しない。
    let layout = view.layout().unwrap();
    let at = Point::new(layout.plot().center().x, y);
    canvas.send_pointer(
        PointerEvent::new(PointerPhase::Down, at).button(Some(PointerButton::Primary)),
    );
    canvas
        .send_pointer(PointerEvent::new(PointerPhase::Up, at).button(Some(PointerButton::Primary)));
    assert_eq!(view.zoom(), Zoom::new());
    window.close();
    Ok(())
}

/// The wheel zooms only with the platform's primary key held, so that a chart in a
/// scroll view lets the page scroll.
async fn the_wheel_zooms_only_with_the_primary_key(ui: Ui) -> Result<()> {
    let window = ui.window("chart wheel", 480.0, 320.0)?;
    let chart = Chart::new().series(Series::line("Line", (0..=100).map(f64::from)));
    let view = ChartView::new(&ui, chart)?;
    window.set_child(&view);
    window.show();
    testing::wait_until(&ui, || view.layout().is_some_and(|l| l.plot().width > 0.0)).await?;
    let canvas = view.canvas();
    let center = view.layout().unwrap().plot().center();
    let primary = Modifiers {
        control: true,
        meta: true,
        ..Modifiers::default()
    };
    let wheel = |amount: f64, modifiers: Modifiers| {
        canvas.send_wheel(PointerEvent::wheel(center, 0.0, amount).modifiers(modifiers))
    };

    // set_zoomable の前は、修飾キーがあっても外へ流す。
    assert_eq!(wheel(-WHEEL_STEP, primary), EventResponse::Continue);
    view.set_zoomable(true);
    assert_eq!(
        wheel(-WHEEL_STEP, Modifiers::default()),
        EventResponse::Continue
    );
    assert_eq!(view.zoom(), Zoom::new());

    // 奥へ回すと拡大する。
    assert_eq!(wheel(-WHEEL_STEP, primary), EventResponse::Handled);
    let (low, high) = view.zoom().x_range().expect("拡大");
    let layout = view.layout().unwrap();
    let (x0, x1) = layout.x_range();
    assert!(low > x0 && high < x1, "{low}..{high} in {x0}..{x1}");

    // 拡大中は横のスクロールで x に沿って動く。
    testing::wait_until(&ui, || {
        view.layout().is_some_and(|l| l.x_range() == (low, high))
    })
    .await?;
    assert_eq!(
        canvas.send_wheel(PointerEvent::wheel(center, 40.0, 0.0)),
        EventResponse::Handled
    );
    let (moved, _) = view.zoom().x_range().unwrap();
    assert!(moved > low, "{moved} > {low}");

    // 手前へ大きく回すと全体に戻る。
    testing::wait_until(&ui, || {
        view.layout().is_some_and(|l| l.x_range().0 == moved)
    })
    .await?;
    assert_eq!(wheel(WHEEL_STEP * 10.0, primary), EventResponse::Handled);
    assert_eq!(view.zoom(), Zoom::new());
    window.close();
    Ok(())
}

/// A trackpad's small amounts zoom in from the first one, even when the axis was
/// widened past the data to whole ticks, and amounts that arrive before the next
/// draw add up.
async fn small_wheel_steps_add_up(ui: Ui) -> Result<()> {
    let window = ui.window("chart small wheel", 480.0, 320.0)?;
    // 12..58 は目盛りに丸めると 10..60 になる。
    let chart = Chart::new().series(Series::scatter(
        "Dots",
        [(12.0, 1.0), (35.0, 3.0), (58.0, 2.0)],
    ));
    let view = ChartView::new(&ui, chart)?;
    view.set_zoomable(true);
    window.set_child(&view);
    window.show();
    testing::wait_until(&ui, || view.layout().is_some_and(|l| l.plot().width > 0.0)).await?;
    let layout = view.layout().unwrap();
    let (x0, x1) = layout.x_range();
    assert!(x0 < 12.0 && x1 > 58.0, "{x0}..{x1}");
    let canvas = view.canvas();
    let primary = Modifiers {
        control: true,
        meta: true,
        ..Modifiers::default()
    };
    let center = layout.plot().center();
    let small = PointerEvent::wheel(center, 0.0, -4.0).modifiers(primary);

    assert_eq!(canvas.send_wheel(small), EventResponse::Handled);
    let (low, high) = view.zoom().x_range().expect("最初の少しで拡大する");
    let first = high - low;
    assert!(first < x1 - x0, "{first}");
    // 描き直す前の 2 つ目も、1 つ目に重ねて効く。
    canvas.send_wheel(small);
    let (low, high) = view.zoom().x_range().unwrap();
    assert!(high - low < first, "{} < {first}", high - low);
    window.close();
    Ok(())
}
