//! Printing (`NSPrintOperation`).
//!
//! AppKit prints a view: it asks which pages there are (`knowsPageRange:`), where each
//! one is in the view (`rectForPage:`), and calls `drawRect:` with the printer's (or
//! the preview's) graphics context. naui gives it a view holding the pages of a
//! [`PrintJob`] below one another, each as large as the paper, and replays their
//! commands with the same code a `Canvas` draws with. So the output holds lines and
//! text, not pixels.
//!
//! The print panel is a sheet on the window. When the user picks another paper or
//! orientation in it, AppKit asks for the pages again, and the job is laid out again.
//!
//! The view covers the whole paper and the `NSPrintInfo`'s own margins are 0; the
//! margins are naui's, widened where `imageablePageBounds` says the printer cannot
//! reach.
//!
//! Color roles are resolved in the Aqua (light) appearance.

use std::cell::{Cell, RefCell};
use std::path::Path;

use block2::RcBlock;
use naui_core::{
    Color, Error, PageOrientation, Painter, Paper, PaperEdges, PrintJob, PrintOutcome,
    PrintedPages, Result, TextColor,
};
use objc2::rc::Retained;
use objc2::runtime::NSObjectProtocol;
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAppearance, NSAppearanceNameAqua, NSPaperOrientation, NSPrintInfo, NSPrintJobSavingURL,
    NSPrintOperation, NSPrintPanelOptions, NSPrintSaveJob, NSView, NSWindow,
};
use objc2_foundation::{
    NSAffineTransform, NSCopying, NSInteger, NSPoint, NSRange, NSRect, NSSize, NSString, NSURL,
};

use crate::canvas;

struct PrintState {
    job: PrintJob,
    /// The pages, and the paper they were laid out on.
    laid_out: RefCell<Option<(Paper, PrintedPages)>>,
}

define_class!(
    /// The view AppKit prints. It is never in a window.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "NauiPrintView"]
    #[ivars = PrintState]
    struct PrintView;

    unsafe impl NSObjectProtocol for PrintView {}

    impl PrintView {
        /// Top-left origin, pointing down, as `canvas::replay` draws.
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(knowsPageRange:))]
        fn knows_page_range(&self, range: *mut NSRange) -> bool {
            self.lay_out();
            // SAFETY: AppKit が結果を受け取るために渡す有効なポインタ。
            unsafe { *range = NSRange::new(1, self.page_count()) };
            true
        }

        #[unsafe(method(rectForPage:))]
        fn rect_for_page(&self, page: NSInteger) -> NSRect {
            let (width, height) = self.paper_size();
            NSRect::new(
                NSPoint::new(0.0, (page.max(1) - 1) as f64 * height),
                NSSize::new(width, height),
            )
        }

        /// The page goes at the corner of the paper: it is as large as the paper.
        #[unsafe(method(locationOfPrintRect:))]
        fn location_of_print_rect(&self, _rect: NSRect) -> NSPoint {
            NSPoint::new(0.0, 0.0)
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, dirty: NSRect) {
            let laid_out = self.ivars().laid_out.borrow();
            let Some((_, pages)) = laid_out.as_ref() else {
                return;
            };
            let height = pages.height();
            for (index, commands) in pages.pages().iter().enumerate() {
                let top = index as f64 * height;
                // 隣のページは端が触れるだけなので、重なりは等号を含めない。
                if top + height <= dirty.origin.y || top >= dirty.origin.y + dirty.size.height {
                    continue;
                }
                let down = NSAffineTransform::transform();
                down.translateXBy_yBy(0.0, top);
                {
                    use objc2_app_kit::NSAffineTransformNSAppKitAdditions as _;
                    down.concat();
                    canvas::replay(commands);
                    down.invert();
                    down.concat();
                }
            }
        }

        #[unsafe(method(nauiPrintOperationDidRun:success:contextInfo:))]
        fn did_run(
            &self,
            _operation: &NSPrintOperation,
            success: bool,
            _context: *mut core::ffi::c_void,
        ) {
            self.ivars().job.finish(outcome(success));
        }
    }
);

/// AppKit answers only whether it went through. It shows its own alert for errors, so
/// what is left is taken as the user's cancel.
fn outcome(success: bool) -> PrintOutcome {
    if success {
        PrintOutcome::Sent
    } else {
        PrintOutcome::Canceled
    }
}

impl PrintView {
    fn new(mtm: MainThreadMarker, job: &PrintJob) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(PrintState {
            job: job.clone(),
            laid_out: RefCell::new(None),
        });
        // SAFETY: `NSView` の指定イニシャライザ。
        unsafe { msg_send![super(this), init] }
    }

    /// Lays the job out on the paper of the print under way, unless it already is.
    fn lay_out(&self) {
        let Some(operation) = NSPrintOperation::currentOperation(self.mtm()) else {
            return;
        };
        let paper = paper_of(&operation.printInfo());
        if matches!(&*self.ivars().laid_out.borrow(), Some((current, _)) if *current == paper) {
            return;
        }
        let pages = self.ivars().job.lay_out(&paper, painter);
        self.setFrameSize(NSSize::new(
            paper.width,
            paper.height * pages.pages().len() as f64,
        ));
        *self.ivars().laid_out.borrow_mut() = Some((paper, pages));
    }

    fn page_count(&self) -> usize {
        let laid_out = self.ivars().laid_out.borrow();
        laid_out
            .as_ref()
            .map_or(1, |(_, pages)| pages.pages().len())
    }

    fn paper_size(&self) -> (f64, f64) {
        let laid_out = self.ivars().laid_out.borrow();
        laid_out
            .as_ref()
            .map_or((0.0, 0.0), |(paper, _)| (paper.width, paper.height))
    }
}

/// The paper chosen in `info`, the way it is turned.
fn paper_of(info: &NSPrintInfo) -> Paper {
    let size = info.paperSize();
    // 原点は左下で、向きも込み。
    let reach = info.imageablePageBounds();
    let mut paper = Paper::with_size(size.width, size.height);
    if reach.size.width > 0.0 && reach.size.height > 0.0 {
        paper.unprintable = PaperEdges {
            top: size.height - reach.origin.y - reach.size.height,
            right: size.width - reach.origin.x - reach.size.width,
            bottom: reach.origin.y,
            left: reach.origin.x,
        };
    }
    paper
}

/// A painter measuring with the font it draws in, with the light colors.
fn painter(width: f64, height: f64) -> Painter {
    Painter::with_text_measure(width, height, canvas::text_width)
        .with_role_colors(false, light_role_color)
}

/// The color of `role` in the light appearance, whatever the app is shown in.
fn light_role_color(role: TextColor) -> (Color, f64) {
    // SAFETY: AppKit が定める定数の文字列を読むだけ。
    let Some(light) = NSAppearance::appearanceNamed(unsafe { NSAppearanceNameAqua }) else {
        return canvas::role_color(role);
    };
    let resolved = std::rc::Rc::new(Cell::new((Color::BLACK, 1.0)));
    let result = resolved.clone();
    let block = RcBlock::new(move || result.set(canvas::role_color(role)));
    light.performAsCurrentDrawingAppearance(&block);
    resolved.get()
}

/// A print operation for `job`. It is not run yet.
fn operation(mtm: MainThreadMarker, job: &PrintJob) -> Retained<NSPrintOperation> {
    // 共有の設定は、ユーザーが前に選んだプリンターと用紙を覚えている。写しを変える。
    let info = NSPrintInfo::sharedPrintInfo().copy();
    // 向きを先に戻さないと、横向きの設定へ縦長の寸法を入れることになる。
    info.setOrientation(NSPaperOrientation::Portrait);
    if let Some(paper) = job.paper() {
        let (width, height) = paper.size();
        info.setPaperSize(NSSize::new(width, height));
    }
    info.setOrientation(match job.orientation() {
        PageOrientation::Portrait => NSPaperOrientation::Portrait,
        PageOrientation::Landscape => NSPaperOrientation::Landscape,
    });
    info.setTopMargin(0.0);
    info.setRightMargin(0.0);
    info.setBottomMargin(0.0);
    info.setLeftMargin(0.0);
    info.setHorizontallyCentered(false);
    info.setVerticallyCentered(false);
    info.setScalingFactor(1.0);

    let view = PrintView::new(mtm, job);
    let operation = NSPrintOperation::printOperationWithView_printInfo(&view, &info);
    operation.setJobTitle(Some(&NSString::from_str(job.title())));
    operation
}

/// Shows the print panel for `job` as a sheet on `window`.
pub(crate) fn print(window: &NSWindow, job: &PrintJob) -> Result<()> {
    let mtm = MainThreadMarker::from(window);
    if NSPrintOperation::currentOperation(mtm).is_some() {
        return Err(Error::new("print", "another print is in progress"));
    }
    let operation = operation(mtm, job);
    let panel = operation.printPanel();
    // 用紙と向きは既定では「ページ設定」に任されて、プリントパネルに出ない。
    panel.setOptions(
        panel.options()
            | NSPrintPanelOptions::ShowsCopies
            | NSPrintPanelOptions::ShowsPageRange
            | NSPrintPanelOptions::ShowsPaperSize
            | NSPrintPanelOptions::ShowsOrientation
            | NSPrintPanelOptions::ShowsPreview,
    );
    let view = operation.view();
    // SAFETY: 終わりを受けるのは印刷するビュー自身で、操作が最後まで保持する。
    // セレクターの引数は AppKit が求める形に合わせてある。
    unsafe {
        operation.runOperationModalForWindow_delegate_didRunSelector_contextInfo(
            window,
            view.as_deref().map(|view| view.as_ref()),
            Some(sel!(nauiPrintOperationDidRun:success:contextInfo:)),
            std::ptr::null_mut(),
        );
    }
    Ok(())
}

/// Prints `job` into a PDF file at `path` through the same print operation, without
/// any panel and without a printer. **For automated tests only.**
#[doc(hidden)]
pub fn print_to_pdf_for_test(mtm: MainThreadMarker, job: &PrintJob, path: &Path) -> bool {
    let operation = operation(mtm, job);
    let info = operation.printInfo();
    let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
    // SAFETY: 行き先をファイルに変えるだけ。値の型はどちらもキーの求めるもの。
    // これが無いと既定のプリンターへ送られるので、必ず `runOperation` より前に置く。
    unsafe {
        info.setJobDisposition(NSPrintSaveJob);
        let settings = info.dictionary();
        let _: () = msg_send![&*settings, setObject: &*url, forKey: NSPrintJobSavingURL];
    }
    operation.setPrintInfo(&info);
    // SAFETY: AppKit が持つ定数と比べるだけ。
    if &*operation.printInfo().jobDisposition() != unsafe { NSPrintSaveJob } {
        return false;
    }
    operation.setShowsPrintPanel(false);
    operation.setShowsProgressPanel(false);
    operation.runOperation()
}
