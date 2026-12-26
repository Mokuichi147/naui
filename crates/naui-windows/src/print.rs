//! Printing (`PrintManager` + Direct2D's print control).
//!
//! The dialog, with its preview, is Windows' own (`IPrintManagerInterop` shows it for an
//! `HWND`). It asks the app for a document source, an object with three interfaces of
//! Windows' printing API, and calls it as the user changes the settings:
//!
//! - `Paginate`: the paper is known or changed. The [`PrintJob`] is laid out on it.
//! - `MakePage`: a page for the preview, drawn on a Direct3D surface.
//! - `MakeDocument`: the user pressed Print. The pages are recorded as Direct2D command
//!   lists and handed to an `ID2D1PrintControl`, so lines and text reach the printer as
//!   lines and text.
//!
//! WinUI has an element-based way too (`PrintDocument`), which prints XAML elements; the
//! pages here are the commands a `Canvas` replays with Direct2D, so they take the direct
//! way.
//!
//! **Windows calls the source from threads of its own**, while the job, its images and
//! the renderer belong to the UI thread. So each call hands that part over and waits for
//! it ([`on_ui`]), then talks to the print system on the thread it was called on. The
//! source holds no reference to the job, only the number of the [`Session`] kept on the
//! UI thread; once the print is over, late calls find nothing and fail.
//!
//! Color roles are the light values of WinUI's text brushes. The brushes themselves
//! follow the theme on the screen.

use std::cell::{Cell, RefCell};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::rc::Rc;
use std::sync::{mpsc, Mutex, PoisonError};

use naui_core::{
    Color, Error, PageOrientation, Painter, Paper, PaperEdges, PaperSize, PrintJob, PrintOutcome,
    PrintedPages, Result, TextColor,
};
use naui_winui3::Microsoft::UI::Dispatching::{DispatcherQueue, DispatcherQueueHandler};
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Printing::{
    IPrintDocumentSource, IPrintDocumentSource_Impl, PrintManager, PrintMediaSize,
    PrintOrientation, PrintTask, PrintTaskCompletedEventArgs, PrintTaskCompletion,
    PrintTaskOptions, PrintTaskRequestedEventArgs, PrintTaskSourceRequestedHandler,
    StandardPrintTaskOptions,
};
use windows::Win32::Foundation::{E_ABORT, E_FAIL, HWND};
use windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_F;
use windows::Win32::Graphics::Direct2D::{ID2D1CommandList, ID2D1Device};
use windows::Win32::Graphics::Dxgi::IDXGISurface;
use windows::Win32::Graphics::Imaging::{CLSID_WICImagingFactory, IWICImagingFactory};
use windows::Win32::Graphics::Printing::{FinalPageCount, IPrintPreviewDxgiPackageTarget};
use windows::Win32::Storage::Xps::Printing::IPrintDocumentPackageTarget;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::WinRT::Printing::{
    IPrintDocumentPageSource, IPrintDocumentPageSource_Impl, IPrintManagerInterop,
    IPrintPreviewPageCollection, IPrintPreviewPageCollection_Impl,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::UI::ViewManagement::{UIColorType, UISettings};
use windows_core::{
    implement, AgileReference, IInspectable, IUnknownImpl as _, Interface, Ref, HSTRING,
};
use windows_future::{AsyncOperationCompletedHandler, AsyncStatus, IAsyncOperation};

use crate::canvas;
use crate::to_error;

/// The page number Windows passes when it leaves the choice to the app
/// (`JOB_PAGE_APPLICATION_DEFINED`).
const APPLICATION_DEFINED: u32 = u32::MAX;

/// A DIP (1/96 inch, the unit of the printing API) in points.
const POINTS_PER_DIP: f64 = 72.0 / 96.0;

/// The print under way, on the UI thread.
struct Session {
    id: u64,
    /// The window the dialog is shown over.
    hwnd: HWND,
    job: PrintJob,
    manager: PrintManager,
    /// The subscription to `PrintTaskRequested`. `None` until it is made.
    token: Option<i64>,
    /// Whether the dialog has asked for its task: from then on, its end is reported.
    requested: bool,
    laid_out: Option<(Paper, Rc<PrintedPages>)>,
    /// Why the document could not be made. Windows only tells that the task failed.
    error: Option<Error>,
}

/// Where the session is kept. One still here when the process ends is leaked: releasing
/// COM objects that late can crash (see `Registry` in `ui_thread`).
struct Slot(Option<Session>);

impl Drop for Slot {
    fn drop(&mut self) {
        std::mem::forget(self.0.take());
    }
}

thread_local! {
    static SESSION: RefCell<Slot> = const { RefCell::new(Slot(None)) };
    static NEXT_ID: Cell<u64> = const { Cell::new(0) };
}

/// Runs `f` on the session `id`. `E_ABORT` when that print is over.
fn with_session<R>(id: u64, f: impl FnOnce(&mut Session) -> R) -> windows_core::Result<R> {
    SESSION.with(|session| {
        session
            .borrow_mut()
            .0
            .as_mut()
            .filter(|session| session.id == id)
            .map(f)
            .ok_or_else(|| E_ABORT.into())
    })
}

/// Shows the print dialog for `job` over the window `hwnd`.
pub(crate) fn print(hwnd: HWND, job: &PrintJob) -> Result<()> {
    if SESSION.with(|session| session.borrow().0.is_some()) {
        return Err(Error::new("print", "another print is in progress"));
    }
    if !PrintManager::IsSupported().unwrap_or(true) {
        return Err(Error::new("print", "this device cannot print"));
    }
    let id = NEXT_ID.with(|next| next.replace(next.get() + 1));
    let shown = show(id, hwnd, job);
    if shown.is_err() {
        // ダイアログは出ていないので、`on_finish` は呼ばずに片付ける。
        drop(take_session(id));
    }
    shown.map_err(|e| to_error("print", e))
}

fn show(id: u64, hwnd: HWND, job: &PrintJob) -> windows_core::Result<()> {
    let queue = DispatcherQueue::GetForCurrentThread()?;
    let interop = windows_core::factory::<PrintManager, IPrintManagerInterop>()?;
    // SAFETY: 生きているウィンドウの HWND を、その UI スレッドから渡す。
    let manager: PrintManager = unsafe { interop.GetForWindow(hwnd)? };
    SESSION.with(|session| {
        session.borrow_mut().0 = Some(Session {
            id,
            hwnd,
            job: job.clone(),
            manager: manager.clone(),
            token: None,
            requested: false,
            laid_out: None,
            error: None,
        });
    });

    let request = Request {
        id,
        queue: queue.clone(),
        title: HSTRING::from(job.title()),
        paper: job.paper(),
        orientation: job.orientation(),
    };
    let token = manager.PrintTaskRequested(&TypedEventHandler::new(
        move |_, args: Ref<PrintTaskRequestedEventArgs>| request.answer(args.ok()?),
    ))?;
    with_session(id, |session| session.token = Some(token))?;

    // SAFETY: 上と同じ。
    let showing: IAsyncOperation<bool> = unsafe { interop.ShowPrintUIForWindowAsync(hwnd)? };
    showing.SetCompleted(&AsyncOperationCompletedHandler::new(
        move |showing: Ref<IAsyncOperation<bool>>, status| {
            let shown = status == AsyncStatus::Completed && showing.ok()?.GetResults()?;
            if !shown {
                post(&queue, move || {
                    // 印刷の終わりが届くはずの段階まで進んでいたら、そちらに任せる。
                    if matches!(with_session(id, |session| session.requested), Ok(false)) {
                        let error = Error::new("print", "the print dialog could not be shown");
                        end(id, PrintOutcome::Failed(error));
                    }
                });
            }
            Ok(())
        },
    ))
}

/// Ends the session `id`, which lets the next print start.
fn take_session(id: u64) -> Option<Session> {
    let session = SESSION.with(|session| {
        let session = &mut session.borrow_mut().0;
        let ours = matches!(&*session, Some(session) if session.id == id);
        if ours {
            session.take()
        } else {
            None
        }
    })?;
    if let Some(token) = session.token {
        let _ = session.manager.RemovePrintTaskRequested(token);
    }
    Some(session)
}

/// The print is over.
fn end(id: u64, outcome: PrintOutcome) {
    let Some(mut session) = take_session(id) else {
        return;
    };
    let outcome = match (outcome, session.error.take()) {
        (PrintOutcome::Failed(_), Some(error)) => PrintOutcome::Failed(error),
        (outcome, _) => outcome,
    };
    session.job.finish(outcome);
}

/// What the dialog is told when it asks for the task.
struct Request {
    id: u64,
    queue: DispatcherQueue,
    title: HSTRING,
    paper: Option<PaperSize>,
    orientation: PageOrientation,
}

impl Request {
    fn answer(&self, args: &PrintTaskRequestedEventArgs) -> windows_core::Result<()> {
        let id = self.id;
        let queue = self.queue.clone();
        let source = PrintTaskSourceRequestedHandler::new(move |args| {
            let source: IPrintDocumentSource = Source {
                id,
                queue: queue.clone(),
                preview: Mutex::new(None),
            }
            .into();
            args.ok()?.SetSource(&source)
        });
        let task = args.Request()?.CreatePrintTask(&self.title, &source)?;

        let queue = self.queue.clone();
        task.Completed(&TypedEventHandler::new(
            move |_, args: Ref<PrintTaskCompletedEventArgs>| {
                let completion = args.ok()?.Completion()?;
                post(&queue, move || end(id, outcome(completion)));
                Ok(())
            },
        ))?;
        post(&self.queue, move || {
            let _ = with_session(id, |session| session.requested = true);
        });

        // 設定できないプリンターや古い Windows では、既定のまま出す。
        let options = task.Options()?;
        if let Some(size) = self.paper.and_then(media_size) {
            let _ = options.SetMediaSize(size);
        }
        let _ = options.SetOrientation(match self.orientation {
            PageOrientation::Portrait => PrintOrientation::Portrait,
            PageOrientation::Landscape => PrintOrientation::Landscape,
        });
        let _ = offer_paper(&options);
        let _ = offer_page_ranges(&task);
        Ok(())
    }
}

fn outcome(completion: PrintTaskCompletion) -> PrintOutcome {
    match completion {
        PrintTaskCompletion::Submitted => PrintOutcome::Sent,
        PrintTaskCompletion::Failed => {
            PrintOutcome::Failed(Error::new("print", "the print failed"))
        }
        _ => PrintOutcome::Canceled,
    }
}

fn media_size(paper: PaperSize) -> Option<PrintMediaSize> {
    Some(match paper {
        PaperSize::A3 => PrintMediaSize::IsoA3,
        PaperSize::A4 => PrintMediaSize::IsoA4,
        PaperSize::A5 => PrintMediaSize::IsoA5,
        PaperSize::Letter => PrintMediaSize::NorthAmericaLetter,
        PaperSize::Legal => PrintMediaSize::NorthAmericaLegal,
        PaperSize::Tabloid => PrintMediaSize::NorthAmericaTabloid,
        // 新しい用紙が足されたら、ここで対応する値を選ぶ。
        _ => return None,
    })
}

/// Lets the paper be chosen in the dialog itself. By default it is only under "more
/// settings".
fn offer_paper(options: &PrintTaskOptions) -> windows_core::Result<()> {
    offer(options, StandardPrintTaskOptions::MediaSize()?)
}

/// Lets the user print some of the pages (Windows 10 2004 and later).
fn offer_page_ranges(task: &PrintTask) -> windows_core::Result<()> {
    let options = task.Options()?;
    let ranges = options.PageRangeOptions()?;
    ranges.SetAllowAllPages(true)?;
    ranges.SetAllowCustomSetOfPages(true)?;
    offer(&options, StandardPrintTaskOptions::CustomPageRanges()?)
}

fn offer(options: &PrintTaskOptions, option: HSTRING) -> windows_core::Result<()> {
    let shown = options.DisplayedOptions()?;
    for index in 0..shown.Size()? {
        if shown.GetAt(index)? == option {
            return Ok(());
        }
    }
    shown.Append(&option)
}

/// Queues `work` on the UI thread.
fn post(queue: &DispatcherQueue, work: impl FnOnce() + Send + 'static) {
    let slot = Mutex::new(Some(work));
    let _ = queue.TryEnqueue(&DispatcherQueueHandler::new(move || {
        let work = slot.lock().ok().and_then(|mut slot| slot.take());
        if let Some(work) = work {
            // WinRT のデリゲートから panic を巻き戻すとアクセス違反になる。
            let _ = catch_unwind(AssertUnwindSafe(work));
        }
        Ok(())
    }));
}

/// Runs `work` on the UI thread and waits for its result: on the spot when called
/// there.
fn on_ui<R: Send + 'static>(
    queue: &DispatcherQueue,
    work: impl FnOnce() -> windows_core::Result<R> + Send + 'static,
) -> windows_core::Result<R> {
    let guarded =
        move || catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|_| Err(E_FAIL.into()));
    if queue.HasThreadAccess()? {
        return guarded();
    }
    let (sender, receiver) = mpsc::sync_channel(1);
    post(queue, move || {
        let _ = sender.send(guarded());
    });
    // UI スレッドがもう無ければ、送り手が捨てられてここへ戻る。
    receiver.recv().unwrap_or_else(|_| Err(E_ABORT.into()))
}

/// A COM object handed between the UI thread and the print system's.
///
/// Used only for objects of the renderer's Direct2D and Direct3D devices: the factory is
/// multithreaded, and the Direct3D device is protected before it is shared. Work on the
/// Direct3D device itself also needs a [`DeviceLock`](canvas::render::DeviceLock).
struct Handed<T>(T);

// SAFETY: 上のとおり、どのスレッドからも使えるものだけを入れる。
unsafe impl<T> Send for Handed<T> {}

/// The document source the dialog draws its preview and its document from.
#[implement(
    IPrintDocumentSource,
    IPrintDocumentPageSource,
    IPrintPreviewPageCollection
)]
struct Source {
    id: u64,
    queue: DispatcherQueue,
    /// Where the pages of the preview go.
    preview: Mutex<Option<AgileReference<IPrintPreviewDxgiPackageTarget>>>,
}

impl Source {
    fn preview(&self) -> windows_core::Result<IPrintPreviewDxgiPackageTarget> {
        self.preview
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .ok_or_else(|| windows_core::Error::from(E_FAIL))?
            .resolve()
    }

    /// The number of pages on the paper of `options`, laid out if it changed.
    fn lay_out(&self, options: &PrintTaskOptions) -> windows_core::Result<u32> {
        let (id, paper) = (self.id, paper_of(options)?);
        on_ui(&self.queue, move || {
            let (job, current) = with_session(id, |session| {
                (session.job.clone(), session.laid_out.clone())
            })?;
            let pages = match current {
                Some((laid_out_on, pages)) if laid_out_on == paper => pages,
                // アプリのクロージャを、セッションを借りたまま呼ばない。
                _ => {
                    let pages = Rc::new(job.lay_out(&paper, painter));
                    with_session(id, |session| {
                        session.laid_out = Some((paper, pages.clone()));
                    })?;
                    pages
                }
            };
            Ok(pages.pages().len() as u32)
        })
    }

    fn make_document(
        &self,
        options: &PrintTaskOptions,
        target: &IPrintDocumentPackageTarget,
    ) -> windows_core::Result<()> {
        let count = self.lay_out(options)?;
        let chosen = chosen_pages(options, count);
        let id = self.id;
        let recorded = on_ui(&self.queue, move || {
            let pages = laid_out_pages(id)?;
            canvas::render::with_renderer(|renderer| -> windows_core::Result<_> {
                let mut lists = Vec::with_capacity(chosen.len());
                for index in chosen {
                    lists.push(renderer.record_page(&pages.pages()[index])?);
                }
                Ok(Handed(Recorded {
                    device: renderer.d2d_device(),
                    lists,
                    width: pages.width(),
                    height: pages.height(),
                }))
            })
            .unwrap_or_else(|| Err(E_FAIL.into()))
        })?;
        recorded.0.send(target)
    }
}

/// The pages laid out for the session `id`.
fn laid_out_pages(id: u64) -> windows_core::Result<Rc<PrintedPages>> {
    with_session(id, |session| {
        session.laid_out.as_ref().map(|(_, pages)| pages.clone())
    })?
    .ok_or_else(|| E_FAIL.into())
}

/// The pixels per DIP of the display `hwnd` is on.
fn display_scale(hwnd: HWND) -> f64 {
    // SAFETY: HWND を渡すだけ。もう無い窓なら 0 が返る。
    match unsafe { GetDpiForWindow(hwnd) } {
        0 => 1.0,
        dpi => f64::from(dpi) / 96.0,
    }
}

/// The pages to print, as command lists.
struct Recorded {
    device: ID2D1Device,
    lists: Vec<ID2D1CommandList>,
    /// The paper, in points.
    width: f64,
    height: f64,
}

impl Recorded {
    fn send(&self, target: &IPrintDocumentPackageTarget) -> windows_core::Result<()> {
        let size = D2D_SIZE_F {
            width: (self.width / POINTS_PER_DIP) as f32,
            height: (self.height / POINTS_PER_DIP) as f32,
        };
        // SAFETY: 生きているオブジェクトを渡すだけ。`Close` は失敗しても必ず 1 度呼ぶ。
        unsafe {
            let wic: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let control = self.device.CreatePrintControl(&wic, target, None)?;
            let added = self
                .lists
                .iter()
                .try_for_each(|list| control.AddPage(list, size, None, None, None));
            let closed = control.Close();
            added.and(closed)
        }
    }
}

/// The paper chosen in the dialog, the way it is turned.
fn paper_of(options: &PrintTaskOptions) -> windows_core::Result<Paper> {
    // 用紙はすべてのページで同じ。
    let page = options.GetPageDescription(1)?;
    let points = |dips: f32| f64::from(dips) * POINTS_PER_DIP;
    let mut paper = Paper::with_size(points(page.PageSize.Width), points(page.PageSize.Height));
    let reach = page.ImageableRect;
    if reach.Width > 0.0 && reach.Height > 0.0 {
        paper.unprintable = PaperEdges {
            top: points(reach.Y),
            right: paper.width - points(reach.X + reach.Width),
            bottom: paper.height - points(reach.Y + reach.Height),
            left: points(reach.X),
        };
    }
    Ok(paper)
}

/// The pages the user asked for, counted from 0, in the order of the document. All of
/// them when no range was given, or where Windows does not offer ranges.
fn chosen_pages(options: &PrintTaskOptions, count: u32) -> Vec<usize> {
    let ranges = || -> windows_core::Result<Vec<(i32, i32)>> {
        let ranges = options.CustomPageRanges()?;
        (0..ranges.Size()?)
            .map(|index| {
                let range = ranges.GetAt(index)?;
                Ok((range.FirstPageNumber()?, range.LastPageNumber()?))
            })
            .collect()
    };
    pages_in(&ranges().unwrap_or_default(), count)
}

/// The pages of a document of `count` pages in `ranges` (from 1, both ends included).
fn pages_in(ranges: &[(i32, i32)], count: u32) -> Vec<usize> {
    let wanted = |page: i64| {
        ranges.is_empty()
            || ranges
                .iter()
                .any(|&(first, last)| (i64::from(first)..=i64::from(last)).contains(&page))
    };
    (0..count)
        .filter(|&index| wanted(i64::from(index) + 1))
        .map(|index| index as usize)
        .collect()
}

impl IPrintDocumentSource_Impl for Source_Impl {}

impl IPrintDocumentPageSource_Impl for Source_Impl {
    fn GetPreviewPageCollection(
        &self,
        target: Ref<IPrintDocumentPackageTarget>,
    ) -> windows_core::Result<IPrintPreviewPageCollection> {
        // SAFETY: 渡された宛先から、プレビュー用のものを取り出すだけ。その種類の番号は
        // インターフェイスの IID と同じ (`ID_PREVIEWPACKAGETARGET_DXGI`)。
        let preview: IPrintPreviewDxgiPackageTarget = unsafe {
            target
                .ok()?
                .GetPackageTarget(&IPrintPreviewDxgiPackageTarget::IID)?
        };
        *self.preview.lock().unwrap_or_else(PoisonError::into_inner) =
            Some(AgileReference::new(&preview)?);
        Ok(self.to_interface())
    }

    fn MakeDocument(
        &self,
        options: Ref<IInspectable>,
        target: Ref<IPrintDocumentPackageTarget>,
    ) -> windows_core::Result<()> {
        let made = self.make_document(&options.ok()?.cast()?, target.ok()?);
        if let Err(error) = &made {
            let (id, error) = (self.id, to_error("print", error.clone()));
            post(&self.queue, move || {
                let _ = with_session(id, |session| session.error = Some(error));
            });
        }
        made
    }
}

impl IPrintPreviewPageCollection_Impl for Source_Impl {
    fn Paginate(&self, _page: u32, options: Ref<IInspectable>) -> windows_core::Result<()> {
        let count = self.lay_out(&options.ok()?.cast()?)?;
        let preview = self.preview()?;
        // SAFETY: ダイアログが渡した宛先へ、枚数を伝えるだけ。
        unsafe {
            // 前の用紙で描いたページを捨てさせる。
            preview.InvalidatePreview()?;
            preview.SetJobPageCount(FinalPageCount, count)
        }
    }

    fn MakePage(&self, page: u32, width: f32, height: f32) -> windows_core::Result<()> {
        let page = if page == APPLICATION_DEFINED { 1 } else { page };
        let id = self.id;
        let room = (f64::from(width), f64::from(height));
        let drawn = on_ui(&self.queue, move || {
            let pages = laid_out_pages(id)?;
            let display_scale = display_scale(with_session(id, |session| session.hwnd)?);
            let commands = (page as usize)
                .checked_sub(1)
                .and_then(|index| pages.pages().get(index))
                .ok_or_else(|| windows_core::Error::from(E_FAIL))?;
            let paper = (pages.width(), pages.height());
            canvas::render::with_renderer(|renderer| {
                let (surface, dpi) = renderer.preview_page(paper, room, display_scale, commands)?;
                Ok(Handed((renderer.d2d_device(), surface, dpi)))
            })
            .unwrap_or_else(|| Err(E_FAIL.into()))
        })?;
        let (device, surface, dpi): &(ID2D1Device, IDXGISurface, f32) = &drawn.0;
        let preview = self.preview()?;
        // `DrawPage` は面を持つ Direct3D の装置を、このスレッドから直接使う。UI スレッドの
        // 描画と混ざると、プレビューが白紙や崩れた絵になり、GPU が止まることもある。
        let _lock = canvas::render::DeviceLock::new(device)?;
        // SAFETY: 描き終えた面を渡すだけ。
        unsafe { preview.DrawPage(page, surface, *dpi, *dpi) }
    }
}

/// A painter measuring with the font it draws in, with the light colors.
fn painter(width: f64, height: f64) -> Painter {
    canvas::measured_painter(width, height).with_role_colors(false, light_role_color)
}

/// The color of `role` in WinUI's light theme: the values of the `TextFillColor*`,
/// `AccentTextFillColorPrimary` and `SystemFillColor*` resources.
fn light_role_color(role: TextColor) -> (Color, f64) {
    match role {
        TextColor::Default => (Color::BLACK, f64::from(0xE4_u8) / 255.0),
        TextColor::Secondary => (Color::BLACK, f64::from(0x9E_u8) / 255.0),
        TextColor::Accent => {
            // 明るい配色の文字は、アクセントの色を 2 段暗くしたもの。
            let accent = UISettings::new()
                .and_then(|settings| settings.GetColorValue(UIColorType::AccentDark2))
                .map_or(Color::rgb(0x00, 0x3E, 0x92), |c| Color::rgb(c.R, c.G, c.B));
            (accent, 1.0)
        }
        TextColor::Success => (Color::rgb(0x0F, 0x7B, 0x0F), 1.0),
        TextColor::Warning => (Color::rgb(0x9D, 0x5D, 0x00), 1.0),
        TextColor::Danger => (Color::rgb(0xC4, 0x2B, 0x1C), 1.0),
    }
}

/// One page drawn by [`draw_print_for_test`].
#[doc(hidden)]
#[derive(Debug)]
pub struct DrawnPage {
    /// The size of the surface made for the preview, in pixels.
    pub preview: (u32, u32),
    /// The DPI the preview is told the surface has.
    pub preview_dpi: f32,
    /// The size of `pixels`: one pixel per point.
    pub width: u32,
    pub height: u32,
    /// Premultiplied BGRA, transparent where nothing is drawn.
    pub pixels: Vec<u8>,
}

/// Lays `job` out on `paper` and draws every page the three ways: recorded for the
/// printer, on a surface for a preview of `room` DIPs on a display of `display_scale`
/// pixels per DIP, and into pixels to look at.
/// Nothing is shown and no printer is involved. **For automated tests only.**
///
/// `None` where the drawing devices cannot be made.
#[doc(hidden)]
pub fn draw_print_for_test(
    job: &PrintJob,
    paper: &Paper,
    room: (f64, f64),
    display_scale: f64,
) -> Option<Result<Vec<DrawnPage>>> {
    let pages = job.lay_out(paper, painter);
    let (width, height) = (pages.width(), pages.height());
    canvas::render::with_renderer(|renderer| {
        let mut draw = |commands: &[naui_core::DrawCommand]| -> windows_core::Result<DrawnPage> {
            renderer.record_page(commands)?;
            let (surface, preview_dpi) =
                renderer.preview_page((width, height), room, display_scale, commands)?;
            // SAFETY: 作ったばかりの面の寸法を読むだけ。
            let description = unsafe { surface.GetDesc()? };
            let (pixel_width, pixel_height, pixels) =
                renderer.pixels(width, height, 1.0, commands)?;
            Ok(DrawnPage {
                preview: (description.Width, description.Height),
                preview_dpi,
                width: pixel_width,
                height: pixel_height,
                pixels,
            })
        };
        pages
            .pages()
            .iter()
            .map(|commands| draw(commands).map_err(|e| to_error("print", e)))
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_pick_pages_in_document_order() {
        assert_eq!(pages_in(&[], 3), [0, 1, 2]);
        assert_eq!(pages_in(&[(2, 2)], 3), [1]);
        assert_eq!(pages_in(&[(4, 9), (1, 2), (2, 2)], 5), [0, 1, 3, 4]);
        assert_eq!(pages_in(&[(7, 9)], 3), [0_usize; 0]);
    }
}
