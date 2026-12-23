//! 印刷 (`Window::print`) が AppKit の印刷の仕組みを通ることを、PDF への書き出しで
//! 確かめる。
//!
//! 窓もプリントパネルも出さず、**プリンターへは送らない** (`NSPrintSaveJob`)。
//! パネルの中での操作 (用紙の変更、取り消し) はここでは見ていない。

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    macos::main();
}

#[cfg(target_os = "macos")]
mod macos {
    use std::cell::{Cell, RefCell};
    use std::path::PathBuf;
    use std::rc::Rc;

    use naui_core::{
        Bitmap, Color, Gradient, PageOrientation, PaperSize, Point, PrintJob, Rect, TextColor,
    };
    use naui_macos::print_to_pdf_for_test;
    use objc2::rc::Retained;
    use objc2::{AnyThread, MainThreadMarker};
    use objc2_app_kit::{
        NSAppearance, NSAppearanceNameDarkAqua, NSApplication, NSBitmapImageRep, NSColorSpace,
        NSDeviceRGBColorSpace, NSGraphicsContext, NSPDFImageRep,
    };
    use objc2_foundation::{NSData, NSPoint, NSRect, NSSize};

    pub fn main() {
        let mtm = MainThreadMarker::new().expect("メインスレッドで走ること");
        // 画面が暗くても紙は明るい配色で刷ることを、すべての場合で確かめる。
        let app = NSApplication::sharedApplication(mtm);
        let dark = unsafe { NSAppearance::appearanceNamed(NSAppearanceNameDarkAqua) };
        app.setAppearance(dark.as_deref());

        type Case = (&'static str, fn(MainThreadMarker));
        let cases: [Case; 4] = [
            (
                "pages_come_out_at_the_paper_size",
                pages_come_out_at_the_paper_size,
            ),
            ("landscape_turns_the_paper", landscape_turns_the_paper),
            (
                "drawing_lands_inside_the_margins",
                drawing_lands_inside_the_margins,
            ),
            (
                "roles_print_in_the_light_colors",
                roles_print_in_the_light_colors,
            ),
        ];
        for (name, case) in cases {
            case(mtm);
            println!("test {name} ... ok");
        }
    }

    /// 印刷した PDF。
    struct Printed(Retained<NSPDFImageRep>);

    impl Printed {
        fn new(mtm: MainThreadMarker, name: &str, job: &PrintJob) -> Self {
            let path: PathBuf =
                std::env::temp_dir().join(format!("naui-print-{}-{name}.pdf", std::process::id()));
            let _ = std::fs::remove_file(&path);
            assert!(
                print_to_pdf_for_test(mtm, job, &path),
                "{name}: 印刷できること"
            );
            let bytes = std::fs::read(&path).expect("PDF ができていること");
            if std::env::var_os("NAUI_KEEP_PDF").is_none() {
                let _ = std::fs::remove_file(&path);
            }
            let rep =
                NSPDFImageRep::initWithData(NSPDFImageRep::alloc(), &NSData::with_bytes(&bytes))
                    .expect("PDF として読めること");
            Self(rep)
        }

        fn page_count(&self) -> isize {
            self.0.pageCount()
        }

        fn size(&self) -> (f64, f64) {
            let bounds = self.0.bounds();
            (bounds.size.width, bounds.size.height)
        }

        /// ページを 1 ポイント 1 画素で白い紙へ描く。
        fn page(&self, index: isize) -> Pixels {
            self.0.setCurrentPage(index);
            let (width, height) = self.size();
            let (columns, rows) = (width.ceil() as isize, height.ceil() as isize);
            let rep = unsafe {
                NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
                    NSBitmapImageRep::alloc(),
                    std::ptr::null_mut(),
                    columns,
                    rows,
                    8,
                    4,
                    true,
                    false,
                    NSDeviceRGBColorSpace,
                    0,
                    0,
                )
            }
            .expect("画素の置き場を作れること");
            let context = NSGraphicsContext::graphicsContextWithBitmapImageRep(&rep)
                .expect("描く先を作れること");
            NSGraphicsContext::saveGraphicsState_class();
            NSGraphicsContext::setCurrentContext(Some(&context));
            objc2_app_kit::NSColor::whiteColor().setFill();
            let all = NSRect::new(
                NSPoint::new(0.0, 0.0),
                NSSize::new(columns as f64, rows as f64),
            );
            objc2_app_kit::NSBezierPath::fillRect(all);
            self.0.drawInRect(all);
            NSGraphicsContext::restoreGraphicsState_class();
            Pixels(rep)
        }
    }

    struct Pixels(Retained<NSBitmapImageRep>);

    impl Pixels {
        /// 左上を原点にした位置の色。
        fn at(&self, x: f64, y: f64) -> (f64, f64, f64) {
            let color = self
                .0
                .colorAtX_y(x as isize, y as isize)
                .and_then(|color| color.colorUsingColorSpace(&NSColorSpace::sRGBColorSpace()))
                .expect("色を読めること");
            (
                color.redComponent(),
                color.greenComponent(),
                color.blueComponent(),
            )
        }

        /// 範囲の中でいちばん暗い明るさ。
        fn darkest(&self, area: Rect) -> f64 {
            let mut darkest = 1.0_f64;
            for y in area.y as usize..area.bottom() as usize {
                for x in area.x as usize..area.right() as usize {
                    let (r, g, b) = self.at(x as f64, y as f64);
                    darkest = darkest.min((r + g + b) / 3.0);
                }
            }
            darkest
        }
    }

    fn is_white((r, g, b): (f64, f64, f64)) -> bool {
        r > 0.97 && g > 0.97 && b > 0.97
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1.0
    }

    fn pages_come_out_at_the_paper_size(mtm: MainThreadMarker) {
        let sizes = Rc::new(RefCell::new(Vec::new()));
        let seen = sizes.clone();
        let job = PrintJob::new("naui テスト", move |doc| {
            seen.borrow_mut().push((doc.width(), doc.height()));
            for number in 1..=3 {
                let page = doc.add_page();
                let area = Rect::new(0.0, 0.0, 100.0, 50.0 * f64::from(number));
                page.fill_rect(area, Color::rgb(0xff, 0, 0));
            }
        });
        for paper in [PaperSize::A4, PaperSize::Letter] {
            job.set_paper(paper);
            sizes.borrow_mut().clear();
            let printed = Printed::new(mtm, "pages", &job);
            assert_eq!(printed.page_count(), 3);
            let (width, height) = paper.size();
            let (w, h) = printed.size();
            assert!(close(w, width) && close(h, height), "{paper:?}: {w} x {h}");
            // 余白は指定どおりか、プリンターが届かない分だけ広い。
            let laid_out = sizes.borrow();
            assert_eq!(laid_out.len(), 1, "用紙が決まってから 1 度だけ並べること");
            let (w, h) = laid_out[0];
            assert!(w <= width - 71.0 && w > width * 0.7, "幅 {w}");
            assert!(h <= height - 71.0 && h > height * 0.7, "高さ {h}");
            // それぞれのページに、そのページの絵がある。
            for number in 1..=3 {
                let page = printed.page(number - 1);
                let bottom = 36.0 + 50.0 * number as f64;
                assert!(!is_white(page.at(60.0, bottom - 15.0)), "{number} ページ目");
                assert!(
                    is_white(page.at(60.0, bottom + 40.0)),
                    "{number} ページ目の下"
                );
            }
        }
    }

    fn landscape_turns_the_paper(mtm: MainThreadMarker) {
        let size = Rc::new(Cell::new((0.0, 0.0)));
        let seen = size.clone();
        let job = PrintJob::new("naui landscape", move |doc| {
            seen.set((doc.width(), doc.height()));
            let (width, height) = seen.get();
            let page = doc.add_page();
            let corner = Rect::new(width - 40.0, height - 40.0, 40.0, 40.0);
            page.fill_rect(corner, Color::rgb(0, 0, 0xff));
        });
        job.set_paper(PaperSize::A4);
        job.set_orientation(PageOrientation::Landscape);
        let printed = Printed::new(mtm, "landscape", &job);
        let (width, height) = printed.size();
        assert!(
            close(width, 841.89) && close(height, 595.28),
            "{width} x {height}"
        );
        assert!(
            size.get().0 > size.get().1,
            "横長に並べること: {:?}",
            size.get()
        );
        let page = printed.page(0);
        assert!(page.at(width - 60.0, height - 60.0).2 > 0.8);
        assert!(
            !is_white(page.at(width - 60.0, height - 60.0)),
            "右下の角の絵"
        );
        assert!(is_white(page.at(60.0, 60.0)));
    }

    fn drawing_lands_inside_the_margins(mtm: MainThreadMarker) {
        let bitmap = Bitmap::from_pixels(1, 1, &[0, 0x80, 0, 255]).unwrap();
        let job = PrintJob::new("naui drawing", move |doc| {
            let (width, height) = (doc.width(), doc.height());
            let page = doc.add_page();
            // 面の外へはみ出す分は余白へ出ない。
            page.fill_rect(Rect::new(-50.0, -50.0, 100.0, 100.0), Color::BLACK);
            let fade = Gradient::linear(Point::new(0.0, 0.0), Point::new(200.0, 0.0))
                .stop(0.0, Color::rgb(0xff, 0, 0))
                .stop(1.0, Color::rgb(0, 0, 0xff));
            page.fill_rect(Rect::new(0.0, 100.0, 200.0, 40.0), &fade);
            page.draw_image(&bitmap, Rect::new(0.0, 200.0, 40.0, 40.0));
            page.text("naui 印刷", Point::new(0.0, 300.0), 24.0, Color::BLACK);
            assert!(page.text_width("naui 印刷", 24.0) > 60.0);
            page.save();
            page.translate(width, height);
            page.rotate(std::f64::consts::PI);
            page.fill_rect(Rect::new(0.0, 0.0, 30.0, 30.0), Color::BLACK);
            page.restore();
        });
        job.set_paper(PaperSize::A4);
        job.set_margin(100.0);
        let printed = Printed::new(mtm, "drawing", &job);
        let page = printed.page(0);
        assert!(
            is_white(page.at(90.0, 120.0)) && is_white(page.at(120.0, 90.0)),
            "余白"
        );
        assert!(page.at(110.0, 110.0).0 < 0.1, "余白の内側の黒");
        let (left, right) = (page.at(105.0, 220.0), page.at(295.0, 220.0));
        assert!(
            left.0 > left.2 && right.2 > right.0,
            "左が赤で右が青: {left:?} {right:?}"
        );
        let (r, g, b) = page.at(120.0, 320.0);
        assert!(g > r + 0.2 && g > b + 0.2, "画像の緑: {r} {g} {b}");
        assert!(
            page.darkest(Rect::new(100.0, 400.0, 100.0, 24.0)) < 0.4,
            "文字"
        );
        assert!(page.at(485.0, 731.0).0 < 0.1, "回した四角は右下の角");
    }

    fn roles_print_in_the_light_colors(mtm: MainThreadMarker) {
        let dark = Rc::new(Cell::new(true));
        let seen = dark.clone();
        let job = PrintJob::new("naui colors", move |doc| {
            let page = doc.add_page();
            seen.set(page.is_dark());
            for (index, role) in TextColor::ALL.into_iter().enumerate() {
                page.fill_rect(Rect::new(0.0, index as f64 * 50.0, 40.0, 40.0), role);
            }
        });
        job.set_paper(PaperSize::A4);
        let printed = Printed::new(mtm, "colors", &job);
        assert!(!dark.get(), "紙は明るい配色");
        let page = printed.page(0);
        for (index, role) in TextColor::ALL.into_iter().enumerate() {
            let color = page.at(56.0, 56.0 + index as f64 * 50.0);
            assert!(!is_white(color), "{role:?} が紙の上で見えること: {color:?}");
        }
        let (r, _, _) = page.at(56.0, 56.0);
        assert!(r < 0.4, "本文は黒に近い: {r}");
    }
}
