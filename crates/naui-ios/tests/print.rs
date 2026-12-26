//! 印刷 (`Window::print`) のページを、UIKit が印刷に使うのと同じレンダラーを通して
//! PDF へ描き、画素で確かめる。
//!
//! ```sh
//! cargo test --target aarch64-apple-ios-sim -p naui-ios --test print
//! ```
//!
//! 印刷の設定画面は出さず、**プリンターへは送らない**。画面の中での操作 (用紙の変更、
//! 取り消し) はここでは見ていない。

#[cfg(not(target_os = "ios"))]
fn main() {}

#[cfg(target_os = "ios")]
fn main() {
    ios::main();
}

#[cfg(target_os = "ios")]
mod ios {
    use std::cell::{Cell, RefCell};
    use std::panic::{catch_unwind, AssertUnwindSafe};
    use std::rc::Rc;

    use naui_core::{
        Bitmap, Color, PageOrientation, Paper, PaperEdges, PaperSize, Point, PrintJob, Rect,
        TextColor,
    };
    use naui_ios::print_to_pdf_for_test;
    use objc2::MainThreadMarker;
    use objc2_core_foundation::{CFData, CFRetained};
    use objc2_core_graphics::{
        CGBitmapContextCreate, CGColorSpace, CGContext, CGDataProvider, CGImageAlphaInfo, CGPDFBox,
        CGPDFDocument, CGPDFPage,
    };

    type Case = (&'static str, fn(MainThreadMarker));

    const CASES: &[Case] = &[
        ("pages_come_out_on_the_paper", pages_come_out_on_the_paper),
        (
            "the_unreachable_edges_widen_the_margins",
            the_unreachable_edges_widen_the_margins,
        ),
        (
            "roles_print_in_the_light_colors",
            roles_print_in_the_light_colors,
        ),
    ];

    pub fn main() {
        let mtm = MainThreadMarker::new().expect("メインスレッドで走ること");
        let filters: Vec<String> = std::env::args()
            .skip(1)
            .filter(|argument| !argument.starts_with('-'))
            .collect();
        let selected: Vec<Case> = CASES
            .iter()
            .filter(|(name, _)| filters.is_empty() || filters.iter().any(|f| name.contains(f)))
            .copied()
            .collect();
        println!("\nrunning {} tests", selected.len());
        let mut failed = 0;
        for (name, case) in &selected {
            let passed = catch_unwind(AssertUnwindSafe(|| case(mtm))).is_ok();
            println!("test {name} ... {}", if passed { "ok" } else { "FAILED" });
            failed += usize::from(!passed);
        }
        println!(
            "\ntest result: {}. {} passed; {failed} failed; 0 ignored; 0 measured; {} filtered out\n",
            if failed == 0 { "ok" } else { "FAILED" },
            selected.len() - failed,
            CASES.len() - selected.len(),
        );
        std::process::exit(i32::from(failed > 0));
    }

    /// 描いた PDF。
    struct Printed(CFRetained<CGPDFDocument>);

    impl Printed {
        fn new(mtm: MainThreadMarker, job: &PrintJob, paper: &Paper) -> Self {
            let bytes = print_to_pdf_for_test(mtm, job, paper);
            let provider = CGDataProvider::with_cf_data(Some(&CFData::from_bytes(&bytes)));
            Self(CGPDFDocument::with_provider(provider.as_deref()).expect("PDF として読めること"))
        }

        fn page_count(&self) -> usize {
            CGPDFDocument::number_of_pages(Some(&self.0))
        }

        /// 0 から数えたページを、1 ポイント 1 画素で白い紙へ描く。
        fn page(&self, index: usize) -> Pixels {
            let page = CGPDFDocument::page(Some(&self.0), index + 1).expect("ページがあること");
            let size = CGPDFPage::box_rect(Some(&page), CGPDFBox::MediaBox).size;
            let (width, height) = (size.width.ceil() as usize, size.height.ceil() as usize);
            let mut bytes = vec![255_u8; width * height * 4];
            let space = CGColorSpace::new_device_rgb();
            // SAFETY: 画素の置き場は、描き終えるまで生きている。
            let context = unsafe {
                CGBitmapContextCreate(
                    bytes.as_mut_ptr().cast(),
                    width,
                    height,
                    8,
                    width * 4,
                    space.as_deref(),
                    CGImageAlphaInfo::PremultipliedLast.0,
                )
            }
            .expect("描く先を作れること");
            CGContext::draw_pdf_page(Some(&context), Some(&page));
            drop(context);
            Pixels {
                width,
                height,
                bytes,
            }
        }
    }

    struct Pixels {
        width: usize,
        height: usize,
        bytes: Vec<u8>,
    }

    impl Pixels {
        /// 左上を原点にした位置の色。
        fn at(&self, x: f64, y: f64) -> (u8, u8, u8) {
            let start = (y as usize * self.width + x as usize) * 4;
            (
                self.bytes[start],
                self.bytes[start + 1],
                self.bytes[start + 2],
            )
        }

        fn has_ink(&self, area: Rect) -> bool {
            (area.y as usize..area.bottom() as usize).any(|y| {
                (area.x as usize..area.right() as usize).any(|x| self.at(x as f64, y as f64).0 < 80)
            })
        }
    }

    const WHITE: (u8, u8, u8) = (255, 255, 255);

    fn pages_come_out_on_the_paper(mtm: MainThreadMarker) {
        let laid_out = Rc::new(Cell::new(0));
        let times = laid_out.clone();
        let picture = Bitmap::from_pixels(1, 1, &[0, 0x80, 0, 255]).unwrap();
        let job = PrintJob::new("naui テスト", move |doc| {
            times.set(times.get() + 1);
            for number in 1..=3 {
                let page = doc.add_page();
                page.fill_rect(
                    Rect::new(0.0, 0.0, 100.0, 50.0 * f64::from(number)),
                    Color::rgb(0xff, 0, 0),
                );
                page.draw_image(&picture, Rect::new(0.0, 200.0, 40.0, 40.0));
                page.text("naui 印刷", Point::new(0.0, 300.0), 24.0, Color::BLACK);
            }
        });
        for orientation in [PageOrientation::Portrait, PageOrientation::Landscape] {
            let paper = Paper::new(PaperSize::A4, orientation);
            laid_out.set(0);
            let printed = Printed::new(mtm, &job, &paper);
            assert_eq!(printed.page_count(), 3);
            assert_eq!(laid_out.get(), 1, "用紙が同じ間は並べ直さないこと");
            for number in 1..=3 {
                let page = printed.page(number - 1);
                assert_eq!(page.width, paper.width.ceil() as usize);
                assert_eq!(page.height, paper.height.ceil() as usize);
                let bottom = 36.0 + 50.0 * number as f64;
                assert_ne!(page.at(60.0, bottom - 15.0), WHITE, "{number} ページ目");
                assert_eq!(page.at(60.0, bottom + 15.0), WHITE, "{number} ページ目の下");
                assert_eq!(page.at(30.0, 60.0), WHITE, "余白");
                let (r, g, b) = page.at(56.0, 256.0);
                assert!(g > r && g > b, "画像の緑: {r} {g} {b}");
                assert!(page.has_ink(Rect::new(36.0, 336.0, 100.0, 24.0)), "文字");
            }
        }
    }

    fn the_unreachable_edges_widen_the_margins(mtm: MainThreadMarker) {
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
        let printed = Printed::new(mtm, &job, &paper);
        assert_eq!(size.get(), (370.0, 540.0));
        let page = printed.page(0);
        for (x, y) in [(5.0, 300.0), (385.0, 300.0), (200.0, 5.0), (200.0, 555.0)] {
            assert_eq!(page.at(x, y), WHITE, "余白 ({x}, {y})");
        }
        for (x, y) in [(15.0, 15.0), (375.0, 545.0)] {
            assert_eq!(page.at(x, y), (0, 0, 0), "余白の内側 ({x}, {y})");
        }
    }

    fn roles_print_in_the_light_colors(mtm: MainThreadMarker) {
        let colors = Rc::new(RefCell::new(Vec::new()));
        let seen = colors.clone();
        let job = PrintJob::new("naui colors", move |doc| {
            let page = doc.add_page();
            assert!(!page.is_dark(), "紙は明るい配色");
            seen.borrow_mut()
                .extend(TextColor::ALL.map(|role| page.role_color(role).0));
        });
        Printed::new(mtm, &job, &Paper::with_size(300.0, 300.0));
        let (r, g, b) = colors.borrow()[0].to_unit();
        assert!(r + g + b < 1.0, "本文は黒に近い: {r} {g} {b}");
    }
}
