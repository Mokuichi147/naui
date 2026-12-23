//! 印刷 (`Window::print`) が GTK の印刷の仕組みを通ることを、PDF への書き出しで
//! 確かめる。
//!
//! 窓も印刷ダイアログも出さず、**プリンターへは送らない**
//! (`GTK_PRINT_OPERATION_ACTION_EXPORT`)。ダイアログの中での操作はここでは見ていない。
//! ページの寸法と文字は poppler の `pdfinfo` と `pdftotext` がある環境でだけ見る。

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::process::Command;
use std::rc::Rc;

use naui_core::{Bitmap, Color, PageOrientation, PaperSize, Point, PrintJob, Rect, TextColor};

fn main() {
    // 画面が暗くても紙は明るい配色で刷ることを、すべての場合で確かめる。
    if adw::init().is_err() {
        println!("SKIP ... 印刷 (ディスプレイが無い)");
        std::process::exit(1);
    }
    adw::StyleManager::default().set_color_scheme(adw::ColorScheme::ForceDark);
    let cases: [(&str, fn()); 3] = [
        ("each_paper_lays_out_its_own_pages", each_paper),
        ("landscape_turns_the_paper", landscape),
        ("roles_print_in_the_light_colors", light_colors),
    ];
    for (name, case) in cases {
        case();
        println!("test {name} ... ok");
    }
}

/// 書き出した PDF。
struct Printed(PathBuf);

impl Printed {
    fn new(name: &str, job: &PrintJob) -> Self {
        let path =
            std::env::temp_dir().join(format!("naui-gtk-print-{}-{name}.pdf", std::process::id()));
        let _ = std::fs::remove_file(&path);
        naui_gtk::print_to_pdf_for_test(job, &path).expect("書き出せること");
        let bytes = std::fs::read(&path).expect("PDF ができていること");
        assert!(bytes.starts_with(b"%PDF"), "{name}: PDF であること");
        Self(path)
    }

    /// poppler の道具の出力。道具が無ければ `None`。
    fn read(&self, tool: &str, args: &[&str]) -> Option<String> {
        let output = Command::new(tool).arg(&self.0).args(args).output().ok()?;
        assert!(output.status.success(), "{tool}: {output:?}");
        Some(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    fn assert_pages(&self, count: usize, (width, height): (f64, f64)) {
        let Some(info) = self.read("pdfinfo", &[]) else {
            println!("SKIP ... PDF の寸法 (pdfinfo が無い)");
            return;
        };
        let field = |name: &str| {
            info.lines()
                .find_map(|line| line.strip_prefix(name))
                .unwrap_or_else(|| panic!("{name} が無い: {info}"))
                .trim()
                .to_string()
        };
        assert_eq!(field("Pages:"), count.to_string());
        let size = field("Page size:");
        let mut numbers = size.split_whitespace().filter_map(|n| n.parse().ok());
        let (w, h): (f64, f64) = (numbers.next().unwrap(), numbers.next().unwrap());
        // 用紙をミリの整数で持つ分だけずれる。
        assert!(
            (w - width).abs() < 1.5 && (h - height).abs() < 1.5,
            "{size} ではなく {width} x {height}"
        );
    }
}

impl Drop for Printed {
    fn drop(&mut self) {
        if std::env::var_os("NAUI_KEEP_PDF").is_none() {
            let _ = std::fs::remove_file(&self.0);
        }
    }
}

fn each_paper() {
    let sizes = Rc::new(RefCell::new(Vec::new()));
    let seen = sizes.clone();
    let picture = Bitmap::from_pixels(1, 1, &[0, 0x80, 0, 255]).unwrap();
    let job = PrintJob::new("naui テスト", move |doc| {
        seen.borrow_mut().push((doc.width(), doc.height()));
        for number in 1..=3 {
            let page = doc.add_page();
            let text = format!("Page {number} 印刷");
            assert!(page.text_width(&text, 24.0) > 60.0);
            page.text(&text, Point::new(0.0, 0.0), 24.0, Color::BLACK);
            page.draw_image(&picture, Rect::new(0.0, 100.0, 40.0, 40.0));
        }
    });
    for paper in PaperSize::ALL {
        job.set_paper(paper);
        sizes.borrow_mut().clear();
        let printed = Printed::new(&format!("{paper:?}"), &job);
        let (width, height) = paper.size();
        // 書き出しにはプリンターの届かない縁が無いので、余白は指定どおり。
        let laid_out = sizes.borrow().clone();
        assert_eq!(laid_out.len(), 1, "用紙が決まってから 1 度だけ並べること");
        let (w, h) = laid_out[0];
        assert!(
            (w - (width - 72.0)).abs() < 1.5 && (h - (height - 72.0)).abs() < 1.5,
            "{paper:?}: {w} x {h}"
        );
        printed.assert_pages(3, (width, height));
        if let Some(text) = printed.read("pdftotext", &["-"]) {
            assert!(text.contains("Page 1") && text.contains("Page 3"), "{text}");
        }
    }
}

fn landscape() {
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
    let _printed = Printed::new("landscape", &job);
    let (width, height) = size.get();
    assert!(
        (width - 769.89).abs() < 1.5 && (height - 523.28).abs() < 1.5,
        "横長に並べること: {width} x {height}"
    );
}

fn light_colors() {
    let colors = Rc::new(RefCell::new(Vec::new()));
    let seen = colors.clone();
    let job = PrintJob::new("naui colors", move |doc| {
        let page = doc.add_page();
        assert!(!page.is_dark(), "紙は明るい配色");
        for (index, role) in TextColor::ALL.into_iter().enumerate() {
            seen.borrow_mut().push(page.role_color(role));
            page.fill_rect(Rect::new(0.0, index as f64 * 50.0, 40.0, 40.0), role);
        }
    });
    let _printed = Printed::new("colors", &job);
    let colors = colors.borrow();
    assert_eq!(colors.len(), TextColor::ALL.len());
    let (r, g, b) = colors[0].0.to_unit();
    assert!(r + g + b < 1.0, "本文は黒に近い: {r} {g} {b}");
}
