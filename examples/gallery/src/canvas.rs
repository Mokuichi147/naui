//! 描画面 (`Canvas`)。棒グラフと図形を、`Painter` の命令だけで描く。
//! 回転・切り抜き・グラデーション・画像・文字幅の計測も使う。
//!
//! ここで描いているものは naui の中に「棒グラフ」や「円」の部品があるわけでは
//! なく、`on_draw` の中で矩形や円の**命令を積んでいる**だけ。積んだ命令を
//! 画素にするのは各環境の 2D API (Core Graphics / cairo / Direct2D /
//! `<canvas>`) で、アンチエイリアスや高解像度の倍率もそちらが持つ。
//!
//! 色は固定の `Color` ではなく役割 (`TextColor`) で指定しているので、明暗を
//! 切り替えると各環境がその外観の色で描き直す。
//!
//! ポインタの形 (`set_cursor`) も面ごとに変えている。棒の上では指差し、
//! 拡大縮小の図では手 (つかんでいる間は握った手)。最後の面はマスごとに
//! 全部の形を並べ、上に来たマスの形にする。

use std::cell::{Cell, RefCell};
use std::f64::consts::{FRAC_PI_2, TAU};
use std::rc::Rc;

use naui::{
    Align, Bitmap, Color, CursorShape, EventResponse, Gradient, Length, Path, Point, PointerButton,
    PointerPhase, PrintDocument, PrintJob, PrintOutcome, Rect, Result, Sizing, TextColor, Ui,
    WHEEL_STEP,
};

use crate::parts::{self, Notice};

/// 棒グラフに出す値。
const SALES: [(&str, f64); 6] = [
    ("Apr", 42.0),
    ("May", 58.0),
    ("Jun", 35.0),
    ("Jul", 71.0),
    ("Aug", 64.0),
    ("Sep", 80.0),
];

/// 図の色。役割で指定するので、地は塗らずにウィンドウの地のまま、線と文字は
/// ラベルと同じ色で、明暗の切り替えにも付いてくる。
const FRAME: TextColor = TextColor::Secondary;
const INK: TextColor = TextColor::Default;
const ACCENT: TextColor = TextColor::Accent;
const ACCENT_STRONG: TextColor = TextColor::Warning;

/// 拡大縮小の図の状態。図の座標 `p` は面の `p * scale + offset` に描く。
struct ViewState {
    scale: f64,
    offset: Point,
    /// つかんで動かしている間の、前回のポインターの位置。
    dragging: Option<Point>,
}

impl Default for ViewState {
    fn default() -> Self {
        Self {
            scale: 1.0,
            offset: Point::new(0.0, 0.0),
            dragging: None,
        }
    }
}

/// 拡大縮小の範囲と、ホイール 1 刻みでの倍率。
const MIN_SCALE: f64 = 0.25;
const MAX_SCALE: f64 = 8.0;
const ZOOM_PER_STEP: f64 = 1.2;

/// 棒グラフの状態。ポインターの位置から「どの棒の上か」を決め直す。
#[derive(Default)]
struct ChartState {
    hovered: Option<usize>,
    selected: Option<usize>,
    /// いま描いている棒の場所。当たり判定に使う。
    bars: Vec<Rect>,
}

pub(crate) fn build(ui: &Ui, window: &naui::Window, notice: &Notice) -> Result<naui::Stack> {
    let pane = parts::pane(ui)?;

    // アプリが自分で描く面。矩形・円・線・パス・文字の命令を Painter に積むと、
    // その環境の 2D API が画素にする。棒の上にポインターを置くと色が変わり、
    // 主ボタンで押すと選ばれて値が出る。面の幅を変えると描き直される。
    parts::section(ui, &pane, "Canvas")?;

    let chart = ui.canvas()?;
    chart.set_sizing(
        Sizing::new()
            .width(Length::Fill)
            .height(Length::Fixed(220.0)),
    );
    let state = Rc::new(RefCell::new(ChartState::default()));

    chart.on_draw({
        let state = state.clone();
        move |painter| {
            let mut state = state.borrow_mut();
            let bounds = painter.bounds();
            painter.stroke_rect(bounds.inset(0.5), FRAME, 1.0);

            // 目盛りの線 (破線) と、その値。
            let plot = Rect::new(48.0, 16.0, bounds.width - 64.0, bounds.height - 48.0);
            let max = 100.0;
            painter.set_text_align(Align::End);
            for step in 0..=4 {
                let value = max * f64::from(step) / 4.0;
                let y = plot.bottom() - plot.height * value / max;
                painter.set_dash(&[3.0, 3.0]);
                painter.line(
                    Point::new(plot.x, y),
                    Point::new(plot.right(), y),
                    FRAME,
                    1.0,
                );
                painter.set_dash(&[]);
                painter.text(
                    &format!("{value:.0}"),
                    Point::new(plot.x - 8.0, y - 5.5),
                    11.0,
                    INK,
                );
            }

            // 棒。選ばれているものは濃く、ポインターの下にあるものは少し透ける。
            let slot = plot.width / SALES.len() as f64;
            state.bars.clear();
            painter.set_text_align(Align::Center);
            for (index, (label, value)) in SALES.iter().enumerate() {
                let height = plot.height * value / max;
                let bar = Rect::new(
                    plot.x + slot * index as f64 + slot * 0.2,
                    plot.bottom() - height,
                    slot * 0.6,
                    height,
                );
                let color = if state.selected == Some(index) {
                    ACCENT_STRONG
                } else {
                    ACCENT
                };
                painter.set_opacity(if state.hovered == Some(index) {
                    0.7
                } else {
                    1.0
                });
                painter.fill_rect(bar, color);
                painter.set_opacity(1.0);
                painter.text(
                    label,
                    Point::new(bar.center().x, plot.bottom() + 8.0),
                    11.0,
                    INK,
                );
                if state.hovered == Some(index) || state.selected == Some(index) {
                    painter.text(
                        &format!("{value:.0}"),
                        Point::new(bar.center().x, bar.y - 16.0),
                        11.0,
                        INK,
                    );
                }
                state.bars.push(bar);
            }
            painter.line(
                Point::new(plot.x, plot.bottom() + 0.5),
                Point::new(plot.right(), plot.bottom() + 0.5),
                INK,
                1.0,
            );
        }
    });

    chart.on_pointer({
        let state = state.clone();
        // chart 自身は弱参照で捕まえる (clone() で捕まえると解放されない)。
        let chart = chart.downgrade();
        let notice = notice.clone();
        move |event| {
            let hit = state
                .borrow()
                .bars
                .iter()
                .position(|bar| bar.contains(event.point));
            let mut changed = false;
            {
                let mut state = state.borrow_mut();
                if state.hovered != hit {
                    state.hovered = hit;
                    changed = true;
                    // 押せる棒の上だけ指差しにする。
                    if let Some(chart) = chart.upgrade() {
                        chart.set_cursor(if hit.is_some() {
                            CursorShape::PointingHand
                        } else {
                            CursorShape::Arrow
                        });
                    }
                }
                let primary = event.button == Some(PointerButton::Primary);
                if event.phase == PointerPhase::Down && primary && state.selected != hit {
                    state.selected = hit;
                    changed = true;
                    if let Some(index) = hit {
                        notice.show(&format!("{}: {:.0}", SALES[index].0, SALES[index].1));
                    }
                }
            }
            if changed {
                if let Some(chart) = chart.upgrade() {
                    chart.redraw();
                }
            }
        }
    });
    pane.append(&chart);

    // 円・楕円・扇形・ベジェ曲線・多角形・破線・透け具合。すぐ下のスライダーで
    // 扇形の角度を変えると描き直す。
    parts::group(ui, &pane, "Shapes")?;

    let angle = Rc::new(Cell::new(0.65));
    let shapes = ui.canvas()?;
    shapes.set_sizing(
        Sizing::new()
            .width(Length::Fill)
            .height(Length::Fixed(160.0)),
    );
    shapes.on_draw({
        let angle = angle.clone();
        move |painter| {
            let bounds = painter.bounds();
            painter.stroke_rect(bounds.inset(0.5), FRAME, 1.0);
            let cy = bounds.height / 2.0;

            // 扇形: 中心へ移ってから弧を描いて閉じる。
            let pie = Point::new(60.0, cy);
            painter.fill_circle(pie, 44.0, FRAME);
            let end = -FRAC_PI_2 + TAU * angle.get();
            let wedge = Path::new()
                .move_to(pie)
                .arc(pie, 44.0, -FRAC_PI_2, end)
                .close();
            painter.fill_path(&wedge, ACCENT);
            painter.set_text_align(Align::Center);
            painter.text(
                &format!("{:.0}%", angle.get() * 100.0),
                Point::new(pie.x, pie.y + 52.0),
                11.0,
                INK,
            );

            // 楕円の輪郭と、その上を通る破線。
            painter.set_dash(&[6.0, 3.0]);
            painter.stroke_path(
                &Path::new().ellipse(Point::new(170.0, cy), 48.0, 30.0),
                ACCENT_STRONG,
                2.0,
            );
            painter.set_dash(&[]);

            // ベジェ曲線 (波) と、その下を透けて塗る多角形。
            let wave = Path::new()
                .move_to(Point::new(240.0, cy))
                .quad_to(Point::new(270.0, cy - 50.0), Point::new(300.0, cy))
                .quad_to(Point::new(330.0, cy + 50.0), Point::new(360.0, cy));
            painter.stroke_path(&wave, INK, 2.0);
            painter.set_opacity(0.35);
            painter.fill_polygon(
                &[
                    Point::new(250.0, cy + 40.0),
                    Point::new(300.0, cy - 20.0),
                    Point::new(350.0, cy + 40.0),
                ],
                ACCENT,
            );
            painter.set_opacity(1.0);

            // 面の右端に寄せた文字。幅が変わっても右端に付いてくる。
            painter.set_text_align(Align::End);
            painter.text(
                &format!("{:.0} × {:.0}", bounds.width, bounds.height),
                Point::new(bounds.width - 8.0, 8.0),
                11.0,
                INK,
            );
        }
    });
    pane.append(&shapes);

    let angle_slider = ui.slider(0.0, 1.0)?;
    angle_slider.set_value(angle.get());
    angle_slider.set_sizing(Sizing::new().width(Length::Fixed(240.0)));
    angle_slider.on_change({
        let angle = angle.clone();
        let shapes = shapes.clone();
        move |value| {
            angle.set(value);
            shapes.redraw();
        }
    });
    let slider_row = parts::row(ui)?;
    slider_row.append(&ui.label("Pie")?);
    slider_row.append(&angle_slider);
    pane.append(&slider_row);

    // 回転・切り抜き・グラデーション・画像・文字幅。左は枠からはみ出す波を枠で
    // 切り抜き、下へ薄れるグラデーションで塗る。中央の正方形はスライダーで回り、
    // 右はアプリが作った 16 x 16 画素の画像を引き伸ばしたものと、その一部。
    // 札の背景は文字幅を測ってから敷く。
    parts::group(ui, &pane, "Transforms, clips, gradients and images")?;

    let turn = Rc::new(Cell::new(0.1));
    let sprite = Bitmap::from_pixels(16, 16, &sprite_pixels())?;
    let extras = ui.canvas()?;
    extras.set_sizing(
        Sizing::new()
            .width(Length::Fill)
            .height(Length::Fixed(180.0)),
    );
    extras.on_draw({
        let turn = turn.clone();
        move |painter| draw_extras(painter, turn.get(), &sprite)
    });
    pane.append(&extras);

    let turn_slider = ui.slider(0.0, 1.0)?;
    turn_slider.set_value(turn.get());
    turn_slider.set_sizing(Sizing::new().width(Length::Fixed(240.0)));
    turn_slider.on_change({
        let turn = turn.clone();
        let extras = extras.clone();
        move |value| {
            turn.set(value);
            extras.redraw();
        }
    });
    let turn_row = parts::row(ui)?;
    turn_row.append(&ui.label("Turn")?);
    turn_row.append(&turn_slider);
    pane.append(&turn_row);

    // ホイール (トラックパッドの 2 本指のスクロール) でポインターの位置を中心に
    // 拡大縮小する。iOS ではピンチもホイールとして届き、二本指の移動は中ボタンの
    // ドラッグとして届く。主ボタンか中ボタンでつかむと動かせて、副ボタン (右クリック)
    // で元に戻る。on_wheel で Handled を返しているので、図の上ではページは
    // スクロールしない。
    parts::group(ui, &pane, "Zoom and pan")?;

    let view = Rc::new(RefCell::new(ViewState::default()));
    let zoom = ui.canvas()?;
    zoom.set_sizing(
        Sizing::new()
            .width(Length::Fill)
            .height(Length::Fixed(200.0)),
    );
    zoom.on_draw({
        let view = view.clone();
        move |painter| draw_zoomable(painter, &view.borrow())
    });
    // つかめることを手の形で見せる。
    zoom.set_cursor(CursorShape::Grab);
    // zoom 自身は弱参照で捕まえる (clone() で捕まえると解放されない)。
    zoom.on_wheel({
        let view = view.clone();
        let zoom = zoom.downgrade();
        move |event| {
            let Some(zoom) = zoom.upgrade() else {
                return EventResponse::Continue;
            };
            let mut view = view.borrow_mut();
            // 1 刻みで ZOOM_PER_STEP 倍。トラックパッドの細かい量もそのまま効く。
            let factor = ZOOM_PER_STEP.powf(-event.wheel_y / WHEEL_STEP);
            let scale = (view.scale * factor).clamp(MIN_SCALE, MAX_SCALE);
            // ポインターの下にある図の点が、拡大後も同じ場所に残るように動かす。
            let ratio = scale / view.scale;
            let p = event.point;
            view.offset = Point::new(
                p.x - (p.x - view.offset.x) * ratio,
                p.y - (p.y - view.offset.y) * ratio,
            );
            view.scale = scale;
            zoom.redraw();
            EventResponse::Handled
        }
    });
    zoom.on_pointer({
        let view = view.clone();
        let zoom = zoom.downgrade();
        move |event| {
            let Some(zoom) = zoom.upgrade() else { return };
            let mut view = view.borrow_mut();
            match (event.phase, event.button) {
                (PointerPhase::Down, Some(PointerButton::Primary | PointerButton::Middle)) => {
                    view.dragging = Some(event.point);
                    // 押している間は面の外へ出ても握った手のまま。
                    zoom.set_cursor(CursorShape::Grabbing);
                }
                (PointerPhase::Down, Some(PointerButton::Secondary)) => {
                    *view = ViewState::default();
                    zoom.redraw();
                }
                (PointerPhase::Move, _) => {
                    if let Some(last) = view.dragging {
                        view.offset.x += event.point.x - last.x;
                        view.offset.y += event.point.y - last.y;
                        view.dragging = Some(event.point);
                        zoom.redraw();
                    }
                }
                (PointerPhase::Up, _) => {
                    view.dragging = None;
                    zoom.set_cursor(CursorShape::Grab);
                }
                _ => {}
            }
        }
    });
    pane.append(&zoom);

    // ポインタの形。4 環境が名前を持つ形をマスに並べ、ポインタが来たマスの形にする。
    // Windows には手の形が無いので、Grab と Grabbing は四方向の矢印になる。
    parts::group(ui, &pane, "Cursor shapes")?;

    let cursors = ui.canvas()?;
    cursors.set_sizing(
        Sizing::new()
            .width(Length::Fill)
            .height(Length::Fixed(CURSOR_ROWS as f64 * CURSOR_CELL_HEIGHT)),
    );
    let hovered = Rc::new(Cell::new(None::<usize>));
    cursors.on_draw({
        let hovered = hovered.clone();
        move |painter| draw_cursor_cells(painter, hovered.get())
    });
    let pressed = Cell::new(0_u32);
    cursors.on_pointer({
        let hovered = hovered.clone();
        let cursors = cursors.downgrade();
        move |event| {
            let Some(cursors) = cursors.upgrade() else {
                return;
            };
            // 押している間は、押したマスの形のまま (面の外へ出ても)。
            match event.phase {
                PointerPhase::Down => pressed.set(pressed.get() + 1),
                PointerPhase::Up => pressed.set(pressed.get().saturating_sub(1)),
                _ => {}
            }
            if pressed.get() > 0 {
                return;
            }
            let cell = cursor_cell_at(cursors.size().0, event.point);
            if cell != hovered.get() {
                hovered.set(cell);
                let shape = cell.map_or(CursorShape::Arrow, |index| CursorShape::ALL[index]);
                cursors.set_cursor(shape);
                cursors.redraw();
            }
        }
    });
    pane.append(&cursors);

    // 同じ命令を紙へ。環境標準の印刷ダイアログを出す。
    parts::section(ui, &pane, "Window::print")?;
    pane.append(&print_button(ui, window, notice)?);

    Ok(pane)
}

/// 押すと印刷ダイアログを出すボタン。用紙はダイアログで選ばれ、選び直されるたびに
/// `report` がその広さで呼ばれる。
fn print_button(ui: &Ui, window: &naui::Window, notice: &Notice) -> Result<naui::Button> {
    let job = PrintJob::new("Monthly sales", report);
    job.on_finish({
        let notice = notice.clone();
        move |outcome| {
            notice.show(&match outcome {
                PrintOutcome::Sent => "Sent to the printer".to_string(),
                PrintOutcome::Canceled => "Printing canceled".to_string(),
                PrintOutcome::Failed(error) => format!("Could not print: {error}"),
                // ブラウザは、印刷されたかどうかを教えない。
                _ => "The print dialog was closed".to_string(),
            });
        }
    });
    let button = ui.button("Print the report…")?;
    // ウィンドウの中のボタンから強く持つと、互いに手放せなくなる。
    let window = window.downgrade();
    let notice = notice.clone();
    button.on_click(move || {
        let Some(window) = window.upgrade() else {
            return;
        };
        if let Err(error) = window.print(&job) {
            notice.show(&format!("Could not print: {error}"));
        }
    });
    Ok(button)
}

/// 印刷する報告書。1 ページ目に棒グラフ、続くページに用紙に入るだけの表の行を置く。
fn report(doc: &mut PrintDocument) {
    const ROW: f64 = 22.0;
    const ROWS: usize = 60;
    let (width, height) = (doc.width(), doc.height());

    let page = doc.add_page();
    page.text("Monthly sales", Point::new(0.0, 0.0), 24.0, INK);
    let chart = Rect::new(0.0, 48.0, width, (height - 48.0).min(260.0));
    let step = chart.width / SALES.len() as f64;
    let base = chart.y + chart.height - 20.0;
    for (index, (month, value)) in SALES.iter().enumerate() {
        let left = chart.x + step * index as f64;
        let bar = (base - chart.y) * value / 100.0;
        page.fill_rect(
            Rect::new(left + step * 0.2, base - bar, step * 0.6, bar),
            ACCENT,
        );
        let center = Point::new(left + step / 2.0, base + 4.0);
        page.set_text_align(Align::Center);
        page.text(month, center, 12.0, INK);
    }
    page.line(
        Point::new(chart.x, base),
        Point::new(chart.x + chart.width, base),
        FRAME,
        1.0,
    );

    // 下の 1 行分はページ番号に空ける。
    let per_page = (((height - ROW) / ROW) as usize).max(1);
    let pages = ROWS.div_ceil(per_page);
    for number in 0..pages {
        let page = doc.add_page();
        for (line, row) in (number * per_page..ROWS).take(per_page).enumerate() {
            let y = ROW * line as f64;
            page.set_text_align(Align::Start);
            let (month, value) = SALES[row % SALES.len()];
            page.text(
                &format!("{}. {month}", row + 1),
                Point::new(0.0, y),
                12.0,
                INK,
            );
            page.set_text_align(Align::End);
            page.text(&value.to_string(), Point::new(width, y), 12.0, INK);
            page.line(
                Point::new(0.0, y + ROW - 4.0),
                Point::new(width, y + ROW - 4.0),
                FRAME,
                0.5,
            );
        }
        page.set_text_align(Align::Center);
        page.text(
            &format!("{} / {}", number + 2, pages + 1),
            Point::new(width / 2.0, height - 12.0),
            10.0,
            FRAME,
        );
    }
}

/// 形のマスの並び。
const CURSOR_COLUMNS: usize = 4;
const CURSOR_ROWS: usize = CursorShape::ALL.len().div_ceil(CURSOR_COLUMNS);
const CURSOR_CELL_HEIGHT: f64 = 44.0;

/// `point` が乗っている形のマス。
fn cursor_cell_at(width: f64, point: Point) -> Option<usize> {
    if width <= 0.0 || point.x < 0.0 || point.y < 0.0 || point.x >= width {
        return None;
    }
    let column = (point.x / (width / CURSOR_COLUMNS as f64)) as usize;
    let row = (point.y / CURSOR_CELL_HEIGHT) as usize;
    let index = row * CURSOR_COLUMNS + column;
    (column < CURSOR_COLUMNS && index < CursorShape::ALL.len()).then_some(index)
}

/// 形のマスを描く。ポインタの乗っているマスは塗る。
fn draw_cursor_cells(painter: &mut naui::Painter, hovered: Option<usize>) {
    let bounds = painter.bounds();
    let cell_width = bounds.width / CURSOR_COLUMNS as f64;
    painter.set_text_align(Align::Center);
    for (index, shape) in CursorShape::ALL.iter().enumerate() {
        let cell = Rect::new(
            (index % CURSOR_COLUMNS) as f64 * cell_width,
            (index / CURSOR_COLUMNS) as f64 * CURSOR_CELL_HEIGHT,
            cell_width,
            CURSOR_CELL_HEIGHT,
        );
        if hovered == Some(index) {
            painter.set_opacity(0.25);
            painter.fill_rect(cell, ACCENT);
            painter.set_opacity(1.0);
        }
        painter.stroke_rect(cell.inset(0.5), FRAME, 1.0);
        painter.text(
            &format!("{shape:?}"),
            Point::new(cell.center().x, cell.center().y - 7.0),
            12.0,
            INK,
        );
    }
}

/// 拡大縮小の図。方眼と、いくつかの図形を、いまの倍率と位置で描く。
fn draw_zoomable(painter: &mut naui::Painter, view: &ViewState) {
    let bounds = painter.bounds();
    let to_screen = |p: Point| {
        Point::new(
            p.x * view.scale + view.offset.x,
            p.y * view.scale + view.offset.y,
        )
    };

    // 方眼。図の座標で 20 ごとに、見えている範囲だけ引く。
    let spacing = 20.0;
    let left = (-view.offset.x / view.scale / spacing).floor() as i64;
    let right = ((bounds.width - view.offset.x) / view.scale / spacing).ceil() as i64;
    let top = (-view.offset.y / view.scale / spacing).floor() as i64;
    let bottom = ((bounds.height - view.offset.y) / view.scale / spacing).ceil() as i64;
    for i in left..=right {
        let x = to_screen(Point::new(i as f64 * spacing, 0.0)).x;
        let color = if i == 0 { INK } else { FRAME };
        painter.line(Point::new(x, 0.0), Point::new(x, bounds.height), color, 1.0);
    }
    for j in top..=bottom {
        let y = to_screen(Point::new(0.0, j as f64 * spacing)).y;
        let color = if j == 0 { INK } else { FRAME };
        painter.line(Point::new(0.0, y), Point::new(bounds.width, y), color, 1.0);
    }

    // 図形。大きさも倍率に合わせる。
    painter.fill_circle(to_screen(Point::new(80.0, 80.0)), 30.0 * view.scale, ACCENT);
    let square = to_screen(Point::new(160.0, 50.0));
    painter.fill_rect(
        Rect::new(square.x, square.y, 60.0 * view.scale, 60.0 * view.scale),
        ACCENT_STRONG,
    );
    painter.stroke_path(
        &Path::new().polygon(&[
            to_screen(Point::new(260.0, 120.0)),
            to_screen(Point::new(300.0, 40.0)),
            to_screen(Point::new(340.0, 120.0)),
        ]),
        INK,
        2.0,
    );

    painter.stroke_rect(bounds.inset(0.5), FRAME, 1.0);
    painter.set_text_align(Align::End);
    painter.text(
        &format!("{:.0}%", view.scale * 100.0),
        Point::new(bounds.width - 8.0, 8.0),
        11.0,
        INK,
    );
}

/// 16 x 16 画素の画像。左上から右下へ色が変わり、市松の目が透ける。
fn sprite_pixels() -> Vec<u8> {
    let mut rgba = Vec::with_capacity(16 * 16 * 4);
    for y in 0..16_u32 {
        for x in 0..16_u32 {
            let alpha = if (x / 4 + y / 4) % 2 == 0 { 255 } else { 120 };
            rgba.extend_from_slice(&[(x * 16) as u8, 0x66, (y * 16) as u8, alpha]);
        }
    }
    rgba
}

/// 回転・切り抜き・グラデーション・画像・文字幅を使う図。
fn draw_extras(painter: &mut naui::Painter, turn: f64, sprite: &Bitmap) {
    let bounds = painter.bounds();
    painter.stroke_rect(bounds.inset(0.5), FRAME, 1.0);

    // 枠からはみ出す波を、枠で切り抜く。下の塗りは下へ行くほど薄れる。
    let plot = Rect::new(16.0, 36.0, 180.0, 120.0);
    let wave: Vec<Point> = (0..=40)
        .map(|i| {
            let x = plot.x - 20.0 + f64::from(i) * 5.5;
            let y = plot.y + plot.height / 2.0 - (f64::from(i) * 0.2).sin() * 75.0;
            Point::new(x, y)
        })
        .collect();
    let area = Path::new()
        .polyline(&wave)
        .line_to(Point::new(wave[wave.len() - 1].x, plot.bottom()))
        .line_to(Point::new(wave[0].x, plot.bottom()))
        .close();
    // グラデーションの色は役割を色に解決してから使う。
    let (accent, _) = painter.role_color(ACCENT);
    let (accent_strong, _) = painter.role_color(ACCENT_STRONG);
    painter.save();
    painter.clip_rect(plot);
    painter.fill_path(
        &area,
        Gradient::linear(Point::new(0.0, plot.y), Point::new(0.0, plot.bottom()))
            .stop_with_opacity(0.0, accent, 0.6)
            .stop_with_opacity(1.0, accent, 0.0),
    );
    painter.polyline(&wave, ACCENT, 2.0);
    painter.restore();
    painter.stroke_rect(plot, FRAME, 1.0);

    // 中心で回る正方形。中心から外へ広がるグラデーションも一緒に回る。
    let center = Point::new(plot.right() + 90.0, plot.y + plot.height / 2.0);
    painter.save();
    painter.translate(center.x, center.y);
    painter.rotate(turn * TAU);
    painter.fill_rect(
        Rect::new(-40.0, -40.0, 80.0, 80.0),
        Gradient::radial(Point::new(0.0, 0.0), 57.0)
            .stop(0.0, accent_strong)
            .stop(1.0, accent),
    );
    // 文字も一緒に回る。
    painter.set_text_align(Align::Center);
    painter.text("naui", Point::new(0.0, -6.0), 12.0, Color::WHITE);
    painter.restore();

    // 画像を 4 倍に引き伸ばしたものと、その左上の 4 分の 1 を同じ大きさで。
    let image = Rect::new(center.x + 80.0, plot.y + 28.0, 64.0, 64.0);
    painter.draw_image(sprite, image);
    painter.draw_image_region(
        sprite,
        Rect::new(0.0, 0.0, 8.0, 8.0),
        Rect::new(image.right() + 12.0, image.y, 64.0, 64.0),
    );

    // 札。文字幅を測ってから、その幅の背景を敷く。
    let labels = [
        ("clip + gradient", Point::new(plot.x, 10.0)),
        ("rotate", Point::new(center.x - 40.0, 10.0)),
        ("draw_image", Point::new(image.x, 10.0)),
    ];
    painter.set_text_align(Align::Start);
    for (label, at) in labels {
        let width = painter.text_width(label, 11.0);
        painter.set_opacity(0.3);
        painter.fill_rect(Rect::new(at.x - 4.0, at.y - 4.0, width + 8.0, 19.0), FRAME);
        painter.set_opacity(1.0);
        painter.text(label, at, 11.0, INK);
    }
}
