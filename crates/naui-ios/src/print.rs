//! Printing (`UIPrintInteractionController`).
//!
//! UIKit asks a `UIPrintPageRenderer` how many pages there are on the paper it has
//! chosen (`numberOfPages`), then to draw each one (`drawPageAtIndex:inRect:`), for the
//! preview and for the printer. When the user picks another paper or orientation, it
//! asks again, and the [`PrintJob`] is laid out again.
//!
//! UIKit may draw pages away from the main thread, where the job and its images cannot
//! be touched. So the pages are drawn once, on the main thread, into a PDF in memory
//! with the same code a `Canvas` draws with, and the renderer copies them from it. A
//! PDF holds lines and text, not pixels.
//!
//! The PDF's pages are the whole paper; the margins are naui's, widened where
//! `printableRect` says the printer cannot reach.
//!
//! Color roles are resolved with traits of the light appearance.

use std::cell::Cell;
use std::sync::{Mutex, PoisonError};

use block2::RcBlock;
use dispatch2::{run_on_main, MainThreadBound};
use naui_core::{
    Color, Error, PageOrientation, Painter, Paper, PaperEdges, PrintJob, PrintOutcome, Result,
    TextColor,
};
use objc2::rc::Retained;
use objc2::runtime::{Bool, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_core_foundation::{CFData, CFRetained, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{CGContext, CGDataProvider, CGPDFDocument};
use objc2_foundation::{ns_string, NSArray, NSError, NSInteger, NSMutableData, NSObject, NSString};
use objc2_ui_kit::{
    UIDevice, UIGraphicsBeginPDFContextToData, UIGraphicsBeginPDFPageWithInfo,
    UIGraphicsEndPDFContext, UIGraphicsGetCurrentContext, UIPrintInfo, UIPrintInfoOrientation,
    UIPrintInfoOutputType, UIPrintInteractionController, UIPrintInteractionControllerDelegate,
    UIPrintPageRenderer, UIPrintPaper, UITraitCollection, UIUserInterfaceIdiom,
    UIUserInterfaceStyle,
};

use crate::canvas;

/// The pages, and the paper they were laid out on.
struct LaidOut {
    paper: Paper,
    page_count: usize,
    /// `None` when the PDF could not be read back.
    document: Option<Pdf>,
}

/// The PDF the pages were drawn into.
struct Pdf(CFRetained<CGPDFDocument>);

// SAFETY: 中身は作った後に変わらず、参照数の増減はどのスレッドからでもよい。描くのは
// `Renderer` の Mutex を取っている間だけなので、同時に読まれることもない。
unsafe impl Send for Pdf {}

struct RendererState {
    job: MainThreadBound<PrintJob>,
    laid_out: Mutex<Option<LaidOut>>,
}

define_class!(
    #[unsafe(super(UIPrintPageRenderer, NSObject))]
    #[name = "NauiPrintPageRenderer"]
    #[ivars = RendererState]
    struct Renderer;

    unsafe impl NSObjectProtocol for Renderer {}

    impl Renderer {
        #[unsafe(method(numberOfPages))]
        fn number_of_pages(&self) -> NSInteger {
            self.lay_out();
            let laid_out = self.lock();
            laid_out
                .as_ref()
                .map_or(1, |laid_out| laid_out.page_count as NSInteger)
        }

        #[unsafe(method(drawPageAtIndex:inRect:))]
        fn draw_page(&self, index: NSInteger, _printable: CGRect) {
            self.lay_out();
            let laid_out = self.lock();
            let (Some(laid_out), Some(context)) = (&*laid_out, UIGraphicsGetCurrentContext())
            else {
                return;
            };
            let Some(document) = &laid_out.document else {
                return;
            };
            // PDF のページは 1 から数える。
            let page = CGPDFDocument::page(Some(&document.0), index.max(0) as usize + 1);
            let context = Some(&*context);
            CGContext::save_g_state(context);
            // UIKit の原点は左上、PDF の原点は左下。
            CGContext::translate_ctm(context, 0.0, laid_out.paper.height);
            CGContext::scale_ctm(context, 1.0, -1.0);
            CGContext::draw_pdf_page(context, page.as_deref());
            CGContext::restore_g_state(context);
        }
    }
);

impl Renderer {
    fn new(mtm: MainThreadMarker, job: &PrintJob) -> Retained<Self> {
        let this = Self::alloc().set_ivars(RendererState {
            job: MainThreadBound::new(job.clone(), mtm),
            laid_out: Mutex::new(None),
        });
        // SAFETY: `UIPrintPageRenderer` の指定イニシャライザ。
        unsafe { msg_send![super(this), init] }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<LaidOut>> {
        self.ivars()
            .laid_out
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Lays the job out on the paper UIKit has chosen, unless it already is.
    fn lay_out(&self) {
        let paper = paper_of(self.paperRect(), self.printableRect());
        if matches!(&*self.lock(), Some(laid_out) if laid_out.paper == paper) {
            return;
        }
        // 錠を持ったままメインスレッドを待つと、そちらが錠を待つときに止まる。
        let job = &self.ivars().job;
        let laid_out = run_on_main(|mtm| draw_pdf(job.get(mtm), paper));
        *self.lock() = Some(laid_out);
    }
}

/// The paper chosen, the way it is turned.
fn paper_of(paper: CGRect, printable: CGRect) -> Paper {
    let mut chosen = Paper::with_size(paper.size.width, paper.size.height);
    if printable.size.width > 0.0 && printable.size.height > 0.0 {
        chosen.unprintable = PaperEdges {
            top: printable.origin.y,
            right: paper.size.width - printable.origin.x - printable.size.width,
            bottom: paper.size.height - printable.origin.y - printable.size.height,
            left: printable.origin.x,
        };
    }
    chosen
}

/// Lays `job` out on `paper` and draws its pages into a PDF.
fn draw_pdf(job: &PrintJob, paper: Paper) -> LaidOut {
    let pages = job.lay_out(&paper, |width, height| {
        Painter::with_text_measure(width, height, canvas::text_width)
            .with_role_colors(false, light_role_color)
    });
    let sheet = CGRect::new(
        CGPoint::new(0.0, 0.0),
        CGSize::new(paper.width, paper.height),
    );
    let data = NSMutableData::new();
    // SAFETY: `data` は描き終えるまで生きている。
    unsafe { UIGraphicsBeginPDFContextToData(&data, sheet, None) };
    for commands in pages.pages() {
        // SAFETY: 直前に始めた PDF のコンテキストの中。
        unsafe { UIGraphicsBeginPDFPageWithInfo(sheet, None) };
        canvas::replay(commands);
    }
    UIGraphicsEndPDFContext();

    let bytes = CFData::from_bytes(&data.to_vec());
    let provider = CGDataProvider::with_cf_data(Some(&bytes));
    LaidOut {
        paper,
        page_count: pages.pages().len(),
        document: CGPDFDocument::with_provider(provider.as_deref()).map(Pdf),
    }
}

/// The color of `role` in the light appearance, whatever the app is shown in.
fn light_role_color(role: TextColor) -> (Color, f64) {
    let light =
        UITraitCollection::traitCollectionWithUserInterfaceStyle(UIUserInterfaceStyle::Light);
    canvas::role_color(role, &light)
}

define_class!(
    /// Picks the paper the job asks for among those the printer has. UIKit asks only once
    /// a printer is chosen; until then it shows its default paper.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "NauiPrintDelegate"]
    #[ivars = CGSize]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl UIPrintInteractionControllerDelegate for Delegate {
        #[unsafe(method_id(printInteractionController:choosePaper:))]
        fn choose_paper(
            &self,
            _controller: &UIPrintInteractionController,
            papers: &NSArray<UIPrintPaper>,
        ) -> Retained<UIPrintPaper> {
            UIPrintPaper::bestPaperForPageSize_withPapersFromArray(*self.ivars(), papers)
        }
    }
);

impl Delegate {
    fn new(mtm: MainThreadMarker, size: CGSize) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(size);
        // SAFETY: `NSObject` の指定イニシャライザ。
        unsafe { msg_send![super(this), init] }
    }
}

thread_local! {
    /// Whether the print options are shown. The controller is shared, so preparing the
    /// next print would change the one under way.
    static PRINTING: Cell<bool> = const { Cell::new(false) };
}

/// Shows the print options for `job`.
pub(crate) fn print(mtm: MainThreadMarker, job: &PrintJob) -> Result<()> {
    if !UIPrintInteractionController::isPrintingAvailable(mtm) {
        return Err(Error::new("print", "this device cannot print"));
    }
    if PRINTING.replace(true) {
        return Err(Error::new("print", "another print is in progress"));
    }
    let info = UIPrintInfo::printInfo(mtm);
    info.setJobName(&NSString::from_str(job.title()));
    info.setOutputType(UIPrintInfoOutputType::General);
    info.setOrientation(match job.orientation() {
        PageOrientation::Portrait => UIPrintInfoOrientation::Portrait,
        PageOrientation::Landscape => UIPrintInfoOrientation::Landscape,
    });
    // コントローラはデリゲートを弱く持つので、終わりを受けるブロックに持たせておく。
    let delegate = job.paper().map(|paper| {
        let (width, height) = paper.size();
        Delegate::new(mtm, CGSize::new(width, height))
    });

    let controller = UIPrintInteractionController::sharedPrintController(mtm);
    controller.setPrintInfo(Some(&info));
    controller.setPrintPageRenderer(Some(&Renderer::new(mtm, job)));
    controller.setDelegate(delegate.as_deref().map(ProtocolObject::from_ref));

    let job = job.clone();
    let completion = RcBlock::new(
        move |controller: std::ptr::NonNull<UIPrintInteractionController>,
              completed: Bool,
              error: *mut NSError| {
            // SAFETY: UIKit が呼び出しの間だけ生かしている引数。
            let (controller, error) = unsafe { (controller.as_ref(), error.as_ref()) };
            // 共有のコントローラに、済んだ印刷を抱えさせておかない。
            if delegate.is_some() {
                controller.setDelegate(None);
            }
            controller.setPrintPageRenderer(None);
            PRINTING.set(false);
            job.finish(match error {
                Some(error) => PrintOutcome::Failed(Error::new(
                    "print",
                    error.localizedDescription().to_string(),
                )),
                None if completed.as_bool() => PrintOutcome::Sent,
                None => PrintOutcome::Canceled,
            });
        },
    );
    let animated = !crate::window::is_testing();
    let pad = UIDevice::currentDevice(mtm).userInterfaceIdiom() == UIUserInterfaceIdiom::Pad;
    // iPad では指す先を渡す (iPadOS 27 はシートで出すが、吹き出しで出す版もある)。
    // 押した場所は分からないので画面の中央を指す。
    let shown = match crate::window::base_view().filter(|_| pad) {
        Some(view) => {
            let bounds = view.bounds();
            let center = CGRect::new(
                CGPoint::new(bounds.size.width / 2.0, bounds.size.height / 2.0),
                CGSize::new(1.0, 1.0),
            );
            // SAFETY: ブロックの引数は UIKit が求める形に合わせてある。
            unsafe {
                controller.presentFromRect_inView_animated_completionHandler(
                    center,
                    &view,
                    animated,
                    RcBlock::as_ptr(&completion),
                )
            }
        }
        // SAFETY: 上と同じ。
        None => unsafe {
            controller.presentAnimated_completionHandler(animated, RcBlock::as_ptr(&completion))
        },
    };
    if shown {
        Ok(())
    } else {
        PRINTING.set(false);
        Err(Error::new("print", "the print options cannot be shown now"))
    }
}

/// Draws the pages of `job` through the renderer UIKit prints with, on `paper`, into a
/// PDF, and returns its bytes. Nothing is shown and no printer is involved.
/// **For automated tests only.**
#[doc(hidden)]
pub fn print_to_pdf_for_test(mtm: MainThreadMarker, job: &PrintJob, paper: &Paper) -> Vec<u8> {
    let renderer = Renderer::new(mtm, job);
    let sheet = CGRect::new(
        CGPoint::new(0.0, 0.0),
        CGSize::new(paper.width, paper.height),
    );
    let edges = paper.unprintable;
    let printable = CGRect::new(
        CGPoint::new(edges.left, edges.top),
        CGSize::new(
            paper.width - edges.left - edges.right,
            paper.height - edges.top - edges.bottom,
        ),
    );
    // UIKit だけが決める値だが、KVC では置ける (PDF を作るときによく使われる方法)。
    for (key, rect) in [
        (ns_string!("paperRect"), sheet),
        (ns_string!("printableRect"), printable),
    ] {
        let value = objc2_foundation::NSValue::new(rect);
        // SAFETY: どちらのキーも CGRect を包んだ NSValue を受け取る。
        let _: () = unsafe { msg_send![&renderer, setValue: &*value, forKey: key] };
    }
    let data = NSMutableData::new();
    // SAFETY: `data` は描き終えるまで生きている。
    unsafe { UIGraphicsBeginPDFContextToData(&data, sheet, None) };
    for index in 0..renderer.numberOfPages() {
        // SAFETY: 直前に始めた PDF のコンテキストの中。
        unsafe { UIGraphicsBeginPDFPageWithInfo(sheet, None) };
        renderer.drawPageAtIndex_inRect(index, printable);
    }
    UIGraphicsEndPDFContext();
    data.to_vec()
}
