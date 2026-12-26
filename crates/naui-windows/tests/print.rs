//! 印刷 (`Window::print`) のページを、印刷へ渡すのと同じコードで描いて確かめる。
//!
//! 窓も印刷ダイアログも出さず、**プリンターへは送らない**。Windows の印刷の仕組みとの
//! やりとり (ダイアログ、プレビューの表示、用紙の変更、実際の書き出し) はここでは見て
//! いない。

#![cfg(target_os = "windows")]

use std::cell::Cell;
use std::rc::Rc;

use naui_core::{
    Bitmap, Color, PageOrientation, Paper, PaperEdges, PaperSize, Point, PrintJob, Rect, TextColor,
};
use naui_windows::{draw_print_for_test, DrawnPage};

fn draw(job: &PrintJob, paper: &Paper, room: (f64, f64)) -> Vec<DrawnPage> {
    draw_scaled(job, paper, room, 1.0)
}

fn draw_scaled(
    job: &PrintJob,
    paper: &Paper,
    room: (f64, f64),
    display_scale: f64,
) -> Vec<DrawnPage> {
    draw_print_for_test(job, paper, room, display_scale)
        .expect("描画の装置を作れること (WARP でもよい)")
        .expect("描けること")
}

/// 左上を原点にしたポイントの位置の色 (赤、緑、青、不透明度)。
fn at(page: &DrawnPage, x: f64, y: f64) -> (u8, u8, u8, u8) {
    let start = (y as usize * page.width as usize + x as usize) * 4;
    let [b, g, r, a] = page.pixels[start..start + 4].try_into().unwrap();
    (r, g, b, a)
}

const EMPTY: (u8, u8, u8, u8) = (0, 0, 0, 0);

#[test]
fn pages_are_drawn_on_the_paper() {
    let picture = Bitmap::from_pixels(1, 1, &[0, 0x80, 0, 255]).unwrap();
    let job = PrintJob::new("naui テスト", move |doc| {
        for number in 1..=3 {
            let page = doc.add_page();
            page.fill_rect(
                Rect::new(-50.0, 0.0, 150.0, 50.0 * f64::from(number)),
                Color::rgb(0xff, 0, 0),
            );
            page.draw_image(&picture, Rect::new(0.0, 200.0, 40.0, 40.0));
            page.text("naui 印刷", Point::new(0.0, 300.0), 24.0, Color::BLACK);
        }
    });
    for orientation in [PageOrientation::Portrait, PageOrientation::Landscape] {
        let paper = Paper::new(PaperSize::A4, orientation);
        let pages = draw(&job, &paper, (400.0, 400.0));
        assert_eq!(pages.len(), 3);
        for (index, page) in pages.iter().enumerate() {
            assert_eq!(page.width, paper.width.ceil() as u32);
            assert_eq!(page.height, paper.height.ceil() as u32);
            let bottom = 36.0 + 50.0 * (index + 1) as f64;
            assert_eq!(at(page, 60.0, bottom - 15.0), (255, 0, 0, 255));
            assert_eq!(at(page, 60.0, bottom + 15.0), EMPTY);
            assert_eq!(at(page, 20.0, 60.0), EMPTY, "余白へはみ出さないこと");
            assert_eq!(at(page, 56.0, 256.0), (0, 0x80, 0, 255), "画像");
            let ink = (336..360).any(|y| (36..136).any(|x| at(page, x.into(), y.into()).3 > 200));
            assert!(ink, "文字");
            // プレビューの面は、与えられた広さに紙の縦横の比のまま収まる。
            let (width, height) = page.preview;
            assert_eq!(width.max(height), 400);
            let ratio = f64::from(width) / f64::from(height);
            assert!((ratio - paper.width / paper.height).abs() < 0.01);
        }
    }
}

/// プレビューの面は画面の画素の数で作り、DPI は紙の大きさによらず画面の倍率だけで決まる。
/// 紙に対する縮尺を渡すと、大きい用紙のプレビューが出ない。
#[test]
fn the_preview_has_the_pixels_of_the_display() {
    let job = PrintJob::new("naui preview", |doc| {
        doc.add_page();
    });
    let e_size = Paper::with_size(34.0 * 72.0, 44.0 * 72.0);
    for paper in [
        Paper::new(PaperSize::A5, PageOrientation::Portrait),
        Paper::new(PaperSize::A3, PageOrientation::Landscape),
        e_size,
    ] {
        for scale in [1.0, 1.5, 2.0] {
            let page = &draw_scaled(&job, &paper, (400.0, 400.0), scale)[0];
            let (width, height) = page.preview;
            assert_eq!(width.max(height), (400.0 * scale) as u32);
            assert!((f64::from(page.preview_dpi) - 96.0 * scale).abs() < 0.01);
        }
    }
    // 面の大きさの上限に当たっても、表示される大きさは枠のまま。
    let page = &draw_scaled(&job, &e_size, (400.0, 400.0), 100.0)[0];
    let pixels = f64::from(page.preview.0.max(page.preview.1));
    assert!(pixels < 40_000.0, "上限に収まること: {pixels}");
    let shown = pixels / f64::from(page.preview_dpi) * 96.0;
    assert!((shown - 400.0).abs() < 0.5, "表示される大きさ: {shown}");
}

#[test]
fn the_unreachable_edges_widen_the_margins() {
    let size = Rc::new(Cell::new((0.0, 0.0)));
    let seen = size.clone();
    let job = PrintJob::new("naui edges", move |doc| {
        seen.set((doc.width(), doc.height()));
        let (width, height) = seen.get();
        doc.add_page()
            .fill_rect(Rect::new(0.0, 0.0, width, height), Color::BLACK);
    });
    job.set_margin(10.0);
    let mut paper = Paper::with_size(400.0, 600.0);
    paper.unprintable = PaperEdges {
        top: 5.0,
        right: 20.0,
        bottom: 50.0,
        left: 0.0,
    };
    let pages = draw(&job, &paper, (100.0, 100.0));
    assert_eq!(size.get(), (370.0, 540.0));
    for (x, y) in [(5.0, 300.0), (385.0, 300.0), (200.0, 5.0), (200.0, 555.0)] {
        assert_eq!(at(&pages[0], x, y), EMPTY, "余白 ({x}, {y})");
    }
    for (x, y) in [(15.0, 15.0), (375.0, 545.0)] {
        assert_eq!(at(&pages[0], x, y), (0, 0, 0, 255), "内側 ({x}, {y})");
    }
}

#[test]
fn roles_print_in_the_light_colors() {
    let job = PrintJob::new("naui colors", |doc| {
        let page = doc.add_page();
        assert!(!page.is_dark(), "紙は明るい配色");
        for role in TextColor::ALL {
            let (color, opacity) = page.role_color(role);
            let (r, g, b) = color.to_unit();
            // 白い紙に重ねたときの明るさ。
            let light = 1.0 - opacity * (1.0 - (0.2126 * r + 0.7152 * g + 0.0722 * b));
            assert!(light < 0.6, "{role:?} が白い紙で読めること: {light}");
        }
    });
    draw(&job, &Paper::with_size(100.0, 100.0), (100.0, 100.0));
}
