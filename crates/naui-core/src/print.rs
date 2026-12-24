//! What an app prints, and how its pages are laid out.
//!
//! No platform prints a tree of widgets, and the formatted documents some of them take
//! (HTML, attributed text, XAML) have no form in common, so an app draws its pages
//! with the same [`Painter`] a `Canvas` uses. The commands a `Painter` records are replayed by each platform's 2D
//! API into its print system (Core Graphics, cairo, Direct2D, SVG in the browser's
//! print), so lines and text reach the printer as lines and text, not as pixels.
//!
//! A [`PrintJob`] holds the closure that draws the pages. The platform's print dialog
//! decides the paper, so the closure is run with the paper known, and again whenever
//! the user picks another one; the pages it adds are the pages there are. Everything
//! else about a print (the printer, copies, which pages, both sides) stays in the
//! dialog.

use std::cell::RefCell;
use std::fmt;
use std::rc::Rc;

use crate::{DrawCommand, Error, Painter, Path, Rect, Transform};

/// A paper size all the platforms can ask for.
///
/// It is a starting point for the print dialog, where the user can pick another.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PaperSize {
    /// 297 × 420 mm.
    A3,
    /// 210 × 297 mm.
    A4,
    /// 148 × 210 mm.
    A5,
    /// 8.5 × 11 in.
    Letter,
    /// 8.5 × 14 in.
    Legal,
    /// 11 × 17 in.
    Tabloid,
}

impl PaperSize {
    /// All of them.
    pub const ALL: [PaperSize; 6] = [
        PaperSize::A3,
        PaperSize::A4,
        PaperSize::A5,
        PaperSize::Letter,
        PaperSize::Legal,
        PaperSize::Tabloid,
    ];

    /// The width and height in points (1/72 inch) with the paper upright.
    ///
    /// ```
    /// # use naui_core::PaperSize;
    /// assert_eq!(PaperSize::Letter.size(), (612.0, 792.0));
    /// ```
    pub fn size(self) -> (f64, f64) {
        let mm = |width: f64, height: f64| (width * 72.0 / 25.4, height * 72.0 / 25.4);
        match self {
            PaperSize::A3 => mm(297.0, 420.0),
            PaperSize::A4 => mm(210.0, 297.0),
            PaperSize::A5 => mm(148.0, 210.0),
            PaperSize::Letter => (612.0, 792.0),
            PaperSize::Legal => (612.0, 1008.0),
            PaperSize::Tabloid => (792.0, 1224.0),
        }
    }

    /// The everyday paper where `language` (a tag such as `en-US`) is used: Letter in
    /// North America and the countries that follow it, A4 elsewhere. For the backend
    /// with no system default to ask (the Web).
    #[doc(hidden)]
    pub fn for_language(language: &str) -> Self {
        let region = language
            .split(['-', '_'])
            .skip(1)
            .find(|part| part.len() == 2 && part.chars().all(|c| c.is_ascii_alphabetic()))
            .map(str::to_ascii_uppercase);
        match region.as_deref() {
            Some(
                "US" | "CA" | "MX" | "PH" | "PR" | "CL" | "CO" | "CR" | "GT" | "NI" | "PA" | "SV"
                | "VE" | "DO",
            ) => PaperSize::Letter,
            _ => PaperSize::A4,
        }
    }
}

/// Which way up the paper is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PageOrientation {
    /// Upright.
    #[default]
    Portrait,
    /// On its side.
    Landscape,
}

/// How a print ended.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum PrintOutcome {
    /// The pages were handed over: to the printer's queue, or to a file when the user
    /// chose to save them. Whether paper comes out is not known. On Linux, where the
    /// dialog is the desktop portal's, it also covers a preview from the dialog and a
    /// file that could not be written, which the portal does not tell apart.
    Sent,
    /// The user closed the dialog without printing.
    Canceled,
    /// It could not be printed.
    Failed(Error),
    /// The dialog was closed, and the platform does not tell which of the others it
    /// was (the Web, and a preview from GTK's own dialog on Linux).
    Unknown,
}

/// The paper the pages are laid out on, in points (1/72 inch): what a backend reads
/// from its print system, or what a test makes up.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Paper {
    /// The width and height the way the paper is turned.
    pub width: f64,
    pub height: f64,
    /// The edges the printer cannot reach.
    pub unprintable: PaperEdges,
}

/// A width for each edge of the paper, in points.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PaperEdges {
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
    pub left: f64,
}

impl Paper {
    /// Paper of `size` turned to `orientation`, printable up to its edges.
    pub fn new(size: PaperSize, orientation: PageOrientation) -> Self {
        let (width, height) = size.size();
        let (width, height) = match orientation {
            PageOrientation::Portrait => (width, height),
            PageOrientation::Landscape => (height, width),
        };
        Self::with_size(width, height)
    }

    /// Paper of any size, printable up to its edges.
    pub fn with_size(width: f64, height: f64) -> Self {
        Self {
            width,
            height,
            unprintable: PaperEdges::default(),
        }
    }

    /// The part of the paper inside the margins: `margin` on every edge, or as much as
    /// the printer needs where that is more. Margins that would leave nothing are
    /// given up, the app's first.
    fn content(&self, margin: f64) -> Rect {
        let edge = |value: f64| {
            if value.is_finite() {
                value.max(0.0)
            } else {
                0.0
            }
        };
        let inside = |margin: f64| {
            let edges = self.unprintable;
            let left = edge(edges.left).max(margin);
            let top = edge(edges.top).max(margin);
            Rect::new(
                left,
                top,
                self.width - left - edge(edges.right).max(margin),
                self.height - top - edge(edges.bottom).max(margin),
            )
        };
        [inside(edge(margin)), inside(0.0)]
            .into_iter()
            .find(|rect| rect.width > 0.0 && rect.height > 0.0)
            .unwrap_or(Rect::new(0.0, 0.0, self.width, self.height))
    }
}

/// The pages being drawn. The closure of a [`PrintJob`] adds them one by one.
///
/// Each page is a [`Painter`] whose surface is **the paper inside the margins**, with
/// the origin at its top left. The unit is **the point (1/72 inch)**, so text of size
/// 12 is 12-point text. Everything is drawn in the platform's light colors, whatever
/// appearance the app is shown in: [`TextColor`](crate::TextColor) roles are dark
/// enough to read on paper, and [`Painter::is_dark`] is `false`.
pub struct PrintDocument {
    width: f64,
    height: f64,
    /// A painter with nothing on it. Its clones measure text and resolve colors.
    blank: Painter,
    pages: Vec<Painter>,
}

impl PrintDocument {
    /// The width inside the margins, in points. It depends on the paper.
    pub fn width(&self) -> f64 {
        self.width
    }

    /// The height inside the margins, in points. It depends on the paper.
    pub fn height(&self) -> f64 {
        self.height
    }

    /// Starts a new page after the ones there are, and returns it to be drawn on.
    pub fn add_page(&mut self) -> &mut Painter {
        self.pages.push(self.blank.clone());
        self.pages.last_mut().expect("a page was just added")
    }

    /// The number of pages added so far.
    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    /// A page already added, counted from 0, to draw more on it. Use it for what is
    /// only known at the end, such as "3 of 10" at the foot of every page.
    pub fn page(&mut self, index: usize) -> Option<&mut Painter> {
        self.pages.get_mut(index)
    }

    /// The width of one line of text drawn at `size`, the same as
    /// [`Painter::text_width`]. For deciding where lines break before a page is added.
    pub fn text_width(&self, text: &str, size: f64) -> f64 {
        self.blank.text_width(text, size)
    }
}

impl fmt::Debug for PrintDocument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PrintDocument")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("pages", &self.pages.len())
            .finish()
    }
}

/// The pages of a [`PrintJob`] laid out on a [`Paper`]. There is always at least one.
#[derive(Debug, Clone, PartialEq)]
pub struct PrintedPages {
    width: f64,
    height: f64,
    content: Rect,
    pages: Vec<Vec<DrawCommand>>,
}

impl PrintedPages {
    /// The width of the whole paper in points.
    pub fn width(&self) -> f64 {
        self.width
    }

    /// The height of the whole paper in points.
    pub fn height(&self) -> f64 {
        self.height
    }

    /// The part of the paper inside the margins, where the pages were drawn.
    pub fn content(&self) -> Rect {
        self.content
    }

    /// The commands of each page. Their coordinates are points from the **top left of
    /// the paper**: the first ones move to the inside of the margins and clip to it.
    pub fn pages(&self) -> &[Vec<DrawCommand>] {
        &self.pages
    }
}

type DrawFn = dyn FnMut(&mut PrintDocument);
type FinishFn = dyn FnMut(&PrintOutcome);

/// Something to print: a title and the closure that draws its pages.
///
/// Pass it to `Window::print`, which shows the platform's print dialog. The closure
/// runs when the paper is known, and **again each time it changes**, so it lays its
/// pages out from the size it is given and adds as many as it needs. It may run
/// several times for one print, and must draw the same content each time.
///
/// ```
/// # use naui_core::{PrintJob, TextColor, Point};
/// let lines: Vec<String> = (1..=200).map(|n| format!("Line {n}")).collect();
/// let job = PrintJob::new("Report", move |doc| {
///     let per_page = (doc.height() / 16.0).floor().max(1.0) as usize;
///     for lines in lines.chunks(per_page) {
///         let page = doc.add_page();
///         for (row, line) in lines.iter().enumerate() {
///             page.text(line, Point::new(0.0, row as f64 * 16.0), 12.0, TextColor::Default);
///         }
///     }
/// });
/// ```
///
/// Like widget handles, clones share the same contents.
#[derive(Clone)]
pub struct PrintJob(Rc<PrintJobInner>);

struct PrintJobInner {
    title: String,
    options: RefCell<PrintOptions>,
    draw: RefCell<Option<Box<DrawFn>>>,
    finish: RefCell<Option<Box<FinishFn>>>,
}

#[derive(Debug, Clone, Copy)]
struct PrintOptions {
    paper: Option<PaperSize>,
    orientation: PageOrientation,
    margin: f64,
}

impl PrintJob {
    /// The margin used until [`set_margin`](Self::set_margin): half an inch.
    pub const DEFAULT_MARGIN: f64 = 36.0;

    /// A job named `title` (shown in the print queue, and offered as the file name
    /// when the user saves a PDF) whose pages `draw` adds.
    ///
    /// A closure that adds no page prints one empty page.
    pub fn new(title: &str, draw: impl FnMut(&mut PrintDocument) + 'static) -> Self {
        Self(Rc::new(PrintJobInner {
            title: title.to_string(),
            options: RefCell::new(PrintOptions {
                paper: None,
                orientation: PageOrientation::default(),
                margin: Self::DEFAULT_MARGIN,
            }),
            draw: RefCell::new(Some(Box::new(draw))),
            finish: RefCell::new(None),
        }))
    }

    /// The name of the job.
    pub fn title(&self) -> &str {
        &self.0.title
    }

    /// The paper the dialog starts with. Without it, it is the system's default (on the
    /// Web, which cannot be asked, the usual paper for the browser's language). On iOS it
    /// is used once a printer is chosen; until then the default is shown.
    pub fn set_paper(&self, paper: PaperSize) {
        self.0.options.borrow_mut().paper = Some(paper);
    }

    /// The paper given to [`set_paper`](Self::set_paper).
    pub fn paper(&self) -> Option<PaperSize> {
        self.0.options.borrow().paper
    }

    /// Which way up the paper is when the dialog opens. Portrait unless set.
    pub fn set_orientation(&self, orientation: PageOrientation) {
        self.0.options.borrow_mut().orientation = orientation;
    }

    /// The orientation the dialog starts with.
    pub fn orientation(&self) -> PageOrientation {
        self.0.options.borrow().orientation
    }

    /// The margin on every edge, in points. Where the printer cannot print that close
    /// to an edge, the margin there is as wide as it needs. Negative values, infinities
    /// and NaN are treated as 0.
    pub fn set_margin(&self, margin: f64) {
        self.0.options.borrow_mut().margin = if margin.is_finite() {
            margin.max(0.0)
        } else {
            0.0
        };
    }

    /// The margin on every edge, in points.
    pub fn margin(&self) -> f64 {
        self.0.options.borrow().margin
    }

    /// Called once when a print is over, however it ended. Setting it again replaces
    /// the previous closure.
    pub fn on_finish(&self, f: impl FnMut(&PrintOutcome) + 'static) {
        *self.0.finish.borrow_mut() = Some(Box::new(f));
    }

    /// Reports `outcome` to [`on_finish`](Self::on_finish), as when the dialog closes.
    ///
    /// Backends call it. Tests and automation can too, instead of printing: the real
    /// dialog cannot be answered from code.
    pub fn finish(&self, outcome: PrintOutcome) {
        let taken = self.0.finish.borrow_mut().take();
        let Some(mut f) = taken else {
            return;
        };
        f(&outcome);
        self.0.finish.borrow_mut().get_or_insert(f);
    }

    /// Lays the pages out on `paper` without printing anything, and returns their
    /// drawing commands. Backends replay these; tests can check them.
    ///
    /// `painter` makes the painter for a surface of a width and height. Backends pass
    /// one that measures text and resolves the light colors as the platform does.
    /// [`Painter::new`] will do in a test, with estimated text widths.
    ///
    /// ```
    /// # use naui_core::{PageOrientation, Painter, Paper, PaperSize, PrintJob};
    /// let job = PrintJob::new("Two pages", |doc| {
    ///     doc.add_page();
    ///     doc.add_page();
    /// });
    /// let paper = Paper::new(PaperSize::A4, PageOrientation::Portrait);
    /// assert_eq!(job.lay_out(&paper, Painter::new).pages().len(), 2);
    /// ```
    pub fn lay_out(
        &self,
        paper: &Paper,
        painter: impl FnOnce(f64, f64) -> Painter,
    ) -> PrintedPages {
        let content = paper.content(self.margin());
        let mut document = PrintDocument {
            width: content.width,
            height: content.height,
            blank: painter(content.width, content.height),
            pages: Vec::new(),
        };
        // クロージャの中からもう一度並べられても借用が重ならないよう、取り出して呼ぶ。
        let taken = self.0.draw.borrow_mut().take();
        if let Some(mut draw) = taken {
            draw(&mut document);
            *self.0.draw.borrow_mut() = Some(draw);
        }
        // ページが無い印刷は、断る環境と落ちる環境がある。白紙を 1 枚にして揃える。
        if document.pages.is_empty() {
            document.add_page();
        }
        PrintedPages {
            width: paper.width,
            height: paper.height,
            content,
            pages: document
                .pages
                .into_iter()
                .map(|page| on_paper(content, page))
                .collect(),
        }
    }
}

impl fmt::Debug for PrintJob {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PrintJob")
            .field("title", &self.0.title)
            .field("options", &self.0.options.borrow())
            .finish()
    }
}

/// The page's commands with the paper's top left as origin: moved inside the margins,
/// and clipped there as a `Canvas` clips to its surface.
fn on_paper(content: Rect, page: Painter) -> Vec<DrawCommand> {
    let surface = Rect::new(0.0, 0.0, content.width, content.height);
    let drawn = page.into_commands();
    let mut commands = Vec::with_capacity(drawn.len() + 4);
    commands.push(DrawCommand::Save);
    commands.push(DrawCommand::Transform(Transform::translation(
        content.x, content.y,
    )));
    commands.push(DrawCommand::Clip(Path::new().rect(surface)));
    commands.extend(drawn);
    commands.push(DrawCommand::Restore);
    commands
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Color, Point, TextColor};
    use std::cell::Cell;

    fn a4() -> Paper {
        Paper::new(PaperSize::A4, PageOrientation::Portrait)
    }

    #[test]
    fn paper_turns_with_the_orientation() {
        let portrait = a4();
        assert!((portrait.width - 595.28).abs() < 0.01 && (portrait.height - 841.89).abs() < 0.01);
        let landscape = Paper::new(PaperSize::A4, PageOrientation::Landscape);
        assert_eq!(
            (landscape.width, landscape.height),
            (portrait.height, portrait.width)
        );
        for size in PaperSize::ALL {
            let (width, height) = size.size();
            assert!(width < height, "{size:?} は縦長");
        }
    }

    #[test]
    fn margins_give_way_to_what_the_printer_needs() {
        let mut paper = Paper::with_size(600.0, 800.0);
        assert_eq!(paper.content(36.0), Rect::new(36.0, 36.0, 528.0, 728.0));
        // プリンターが届かない縁が広いところだけ広がる。
        paper.unprintable = PaperEdges {
            top: 10.0,
            right: 20.0,
            bottom: 50.0,
            left: 40.0,
        };
        assert_eq!(paper.content(36.0), Rect::new(40.0, 36.0, 524.0, 714.0));
        assert_eq!(paper.content(0.0), Rect::new(40.0, 10.0, 540.0, 740.0));
        // 何も残らない余白は、アプリの分から捨てる。
        assert_eq!(paper.content(500.0), paper.content(0.0));
        paper.unprintable.left = 900.0;
        assert_eq!(paper.content(0.0), Rect::new(0.0, 0.0, 600.0, 800.0));
        paper.unprintable.left = f64::NAN;
        assert_eq!(paper.content(0.0).x, 0.0);
    }

    #[test]
    fn a_margin_that_is_not_a_length_is_none() {
        let job = PrintJob::new("", |_| {});
        assert_eq!(job.margin(), PrintJob::DEFAULT_MARGIN);
        for bad in [-1.0, f64::NAN, f64::INFINITY] {
            job.set_margin(bad);
            assert_eq!(job.margin(), 0.0);
        }
    }

    #[test]
    fn pages_follow_the_paper() {
        // 1 ページ 100pt の行を、紙に入るだけ並べる。
        let job = PrintJob::new("Rows", |doc| {
            let per_page = (doc.height() / 100.0) as usize;
            for _ in 0..10_usize.div_ceil(per_page) {
                doc.add_page();
            }
        });
        job.set_margin(0.0);
        let tall = job.lay_out(&Paper::with_size(300.0, 500.0), Painter::new);
        let short = job.lay_out(&Paper::with_size(500.0, 300.0), Painter::new);
        assert_eq!((tall.pages().len(), short.pages().len()), (2, 4));
        assert_eq!((short.width(), short.height()), (500.0, 300.0));
    }

    #[test]
    fn commands_are_placed_inside_the_margins() {
        let job = PrintJob::new("One", |doc| {
            assert_eq!((doc.width(), doc.height()), (100.0, 200.0));
            let page = doc.add_page();
            assert_eq!((page.width(), page.height()), (100.0, 200.0));
            page.save(); // 戻し忘れも閉じられる。
            page.fill_rect(Rect::new(0.0, 0.0, 10.0, 10.0), Color::BLACK);
        });
        job.set_margin(20.0);
        let pages = job.lay_out(&Paper::with_size(140.0, 240.0), Painter::new);
        assert_eq!(pages.content(), Rect::new(20.0, 20.0, 100.0, 200.0));
        let commands = &pages.pages()[0];
        assert_eq!(commands[0], DrawCommand::Save);
        assert_eq!(
            commands[1],
            DrawCommand::Transform(Transform::translation(20.0, 20.0))
        );
        assert_eq!(
            commands[2],
            DrawCommand::Clip(Path::new().rect(Rect::new(0.0, 0.0, 100.0, 200.0)))
        );
        let count = |wanted: &DrawCommand| commands.iter().filter(|c| *c == wanted).count();
        assert_eq!(count(&DrawCommand::Save), 2);
        assert_eq!(count(&DrawCommand::Restore), 2);
    }

    #[test]
    fn a_job_without_pages_prints_an_empty_one() {
        let job = PrintJob::new("Empty", |doc| assert_eq!(doc.page_count(), 0));
        assert_eq!(job.lay_out(&a4(), Painter::new).pages().len(), 1);
    }

    #[test]
    fn earlier_pages_can_be_drawn_on_again() {
        let job = PrintJob::new("Numbered", |doc| {
            for _ in 0..3 {
                doc.add_page();
            }
            let count = doc.page_count();
            for index in 0..count {
                let page = doc.page(index).unwrap();
                let text = format!("{} / {count}", index + 1);
                page.text(&text, Point::new(0.0, 0.0), 9.0, TextColor::Secondary);
            }
            assert!(doc.page(count).is_none());
        });
        let pages = job.lay_out(&a4(), Painter::new);
        for (index, page) in pages.pages().iter().enumerate() {
            let expected = format!("{} / 3", index + 1);
            assert!(page
                .iter()
                .any(|c| matches!(c, DrawCommand::Text { text, .. } if *text == expected)));
        }
    }

    #[test]
    fn every_page_measures_and_colors_as_the_platform_does() {
        let job = PrintJob::new("Colors", |doc| {
            assert_eq!(doc.text_width("ab", 10.0), 14.0);
            for _ in 0..2 {
                let page = doc.add_page();
                assert_eq!(page.text_width("ab", 10.0), 14.0);
                assert!(!page.is_dark());
                page.fill_rect(Rect::new(0.0, 0.0, 1.0, 1.0), TextColor::Accent);
            }
        });
        let pages = job.lay_out(&a4(), |width, height| {
            Painter::with_text_measure(width, height, |text, size| {
                text.chars().count() as f64 * size * 0.7
            })
            .with_role_colors(false, |_| (Color::rgb(1, 2, 3), 1.0))
        });
        for page in pages.pages() {
            assert!(page.iter().any(|c| matches!(
                c,
                DrawCommand::Fill { paint: crate::Paint::Color(color), .. }
                    if *color == Color::rgb(1, 2, 3)
            )));
        }
    }

    #[test]
    fn finishing_calls_the_closure_and_keeps_it() {
        let seen = Rc::new(Cell::new(0));
        let job = PrintJob::new("Done", |_| {});
        job.finish(PrintOutcome::Sent); // 閉包が無くても何も起きない。
        let count = seen.clone();
        job.on_finish(move |outcome| {
            assert!(matches!(outcome, PrintOutcome::Canceled));
            count.set(count.get() + 1);
        });
        job.finish(PrintOutcome::Canceled);
        job.clone().finish(PrintOutcome::Canceled);
        assert_eq!(seen.get(), 2);
    }

    #[test]
    fn the_closure_can_replace_itself_or_print_again() {
        let seen = Rc::new(Cell::new(""));
        let job = PrintJob::new("Again", |_| {});
        let (inner, first) = (job.clone(), seen.clone());
        job.on_finish(move |_| {
            first.set("first");
            let second = first.clone();
            inner.on_finish(move |_| second.set("second"));
            inner.lay_out(&Paper::with_size(10.0, 10.0), Painter::new);
        });
        job.finish(PrintOutcome::Unknown);
        assert_eq!(seen.get(), "first");
        job.finish(PrintOutcome::Unknown);
        assert_eq!(seen.get(), "second");
    }

    #[test]
    fn the_default_paper_follows_the_region() {
        for (language, paper) in [
            ("en-US", PaperSize::Letter),
            ("es_mx", PaperSize::Letter),
            ("ja-JP", PaperSize::A4),
            ("zh-Hant-TW", PaperSize::A4),
            ("en", PaperSize::A4),
            ("", PaperSize::A4),
        ] {
            assert_eq!(PaperSize::for_language(language), paper, "{language}");
        }
    }
}
