//! Printing (`window.print()`).
//!
//! The browser prints the document, so the pages of a [`PrintJob`] are put in it: one
//! `<svg>` per page, measured in points, holding the drawing commands as shapes and
//! text. The browser lays those out again for the printer, so lines and text stay
//! sharp (a `<canvas>` would be printed as the pixels it holds). A style sheet that
//! lives as long as the pages hides them on the screen, and hides everything else on
//! paper.
//!
//! The paper has to be known before the dialog opens, and the browser tells neither
//! which one it has nor which one the user picks. It is asked for with
//! `@page { size }`, which browsers follow (Safari from 18.2). For the same reason the
//! edges the printer cannot reach are not known.
//!
//! `window.print()` does not say whether anything was printed, only when the dialog is
//! gone, so the outcome is always `Unknown`. That is once `afterprint` was fired and the
//! call returned: Firefox fires `afterprint` as the dialog opens, and returns when it
//! closes. Some browsers fire `afterprint` while they are still reading the page (iPhone
//! Safari), so the pages stay in the document, unseen, until the user does something
//! next: presses the page or a key, or prints again.
//!
//! Color roles are read as a `Canvas` reads them, from an element whose `color-scheme`
//! is `light`.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use naui_core::{
    text_baseline_offset, Align, Bitmap, BitmapData, DrawCommand, Error, Gradient, GradientShape,
    Paint, Painter, Paper, PaperSize, Path, PathSegment, PrintJob, PrintOutcome, PrintedPages,
    Rect, Result,
};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{CanvasRenderingContext2d, Document, Element, HtmlCanvasElement, HtmlElement};

use crate::canvas;
use crate::to_error;
use crate::widgets::{create, Listener};

const SVG: &str = "http://www.w3.org/2000/svg";

/// The class of the element holding the pages.
const CLASS: &str = "naui-print";

thread_local! {
    /// The print under way, or the last one while its pages are still in the document.
    static CURRENT: RefCell<Option<Rc<Printing>>> = const { RefCell::new(None) };
}

/// The pages of one print in the document, and what waits for its end.
struct Printing {
    job: PrintJob,
    document: Document,
    container: HtmlElement,
    /// The page's title before the job's took its place. Browsers offer the title as
    /// the file name.
    title: RefCell<Option<String>>,
    /// The images not loaded yet.
    loading: Cell<usize>,
    /// Whether `window.print()` was called.
    called: Cell<bool>,
    /// Whether `beforeprint` came for that call.
    started: Cell<bool>,
    /// Whether that call returned.
    returned: Cell<bool>,
    /// Whether `afterprint` came for it.
    ended: Cell<bool>,
    finished: Cell<bool>,
    /// The `Blob` URLs of the images.
    urls: Vec<String>,
    listeners: RefCell<Vec<Listener>>,
}

impl Drop for Printing {
    fn drop(&mut self) {
        self.restore_title();
        self.container.remove();
        for url in &self.urls {
            let _ = web_sys::Url::revoke_object_url(url);
        }
    }
}

impl Printing {
    fn restore_title(&self) {
        // 印刷の間にアプリが付け直していたら、そちらを残す。
        if let Some(title) = self.title.borrow_mut().take() {
            if self.document.title() == self.job.title() {
                self.document.set_title(&title);
            }
        }
    }

    /// Finishes once both signs that the dialog is gone are there.
    fn finish_if_gone(&self) {
        if self.returned.get() && self.ended.get() {
            self.finish();
        }
    }

    /// The dialog is gone.
    fn finish(&self) {
        if !self.finished.replace(true) {
            self.restore_title();
            self.job.finish(PrintOutcome::Unknown);
        }
    }
}

/// Removes the pages of `printing`, if they are still the ones in the document. A
/// browser that ignored `window.print()` never said it ended, so that is done here.
fn clean_up(printing: &Weak<Printing>) {
    let Some(printing) = printing.upgrade() else {
        return;
    };
    CURRENT.with(|current| {
        let mut current = current.borrow_mut();
        if matches!(&*current, Some(now) if Rc::ptr_eq(now, &printing)) {
            *current = None;
        }
    });
    printing.container.remove();
    printing.finish();
    // 購読のクロージャの中から呼ばれるので、そのクロージャは戻ってから手放す。
    next_turn(move || drop(printing));
}

/// Opens the print dialog for `job`.
pub(crate) fn print(document: &Document, job: &PrintJob) -> Result<()> {
    let window = web_sys::window().ok_or_else(|| Error::new("print", "there is no window"))?;
    // アプリ内のブラウザーなど、印刷を持たないものがある。
    let has_print = js_sys::Reflect::get(&window, &JsValue::from_str("print"))
        .is_ok_and(|method| method.is_function());
    if !has_print {
        return Err(Error::new("print", "the browser cannot print"));
    }
    let printing = prepare(document, job)?;
    // すぐ呼ぶと、ダイアログが閉じて `on_finish` が済むまでここから戻らない。
    if printing.loading.get() == 0 {
        open_later(&printing);
    }
    Ok(())
}

/// Calls `window.print()` on the next turn of the event loop.
fn open_later(printing: &Rc<Printing>) {
    let weak = Rc::downgrade(printing);
    next_turn(move || {
        let (Some(printing), Some(window)) = (weak.upgrade(), web_sys::window()) else {
            return;
        };
        printing.called.set(true);
        if window.print().is_err() {
            clean_up(&weak);
            return;
        }
        printing.returned.set(true);
        printing.finish_if_gone();
    });
}

/// Runs `work` on the next turn of the event loop.
fn next_turn(work: impl FnOnce() + 'static) {
    if let Some(window) = web_sys::window() {
        let callback = wasm_bindgen::closure::Closure::once_into_js(work);
        let _ = window.set_timeout_with_callback(callback.unchecked_ref());
    }
}

/// Puts the pages of `job` in the document as [`print`] does, and returns the element
/// holding them, without opening the dialog: `beforeprint` and `afterprint` fired by
/// the test stand for it. **For automated tests only.**
#[doc(hidden)]
pub fn prepare_print_for_test(window: &crate::Window, job: &PrintJob) -> Result<Element> {
    let document = window
        .native_element()
        .owner_document()
        .ok_or_else(|| Error::new("print", "there is no document"))?;
    let printing = prepare(&document, job)?;
    printing.called.set(true);
    printing.returned.set(true);
    Ok(printing.container.clone().into())
}

/// Lays `job` out and puts its pages in the document.
fn prepare(document: &Document, job: &PrintJob) -> Result<Rc<Printing>> {
    let previous = CURRENT.with(|current| current.borrow().clone());
    if let Some(previous) = previous {
        if !previous.finished.get() {
            return Err(Error::new("print", "another print is in progress"));
        }
        clean_up(&Rc::downgrade(&previous));
    }
    let body = document
        .body()
        .ok_or_else(|| Error::new("print", "there is no body"))?;

    let context = measuring_context(document)?;
    let container: HtmlElement = create(document, "div")?.unchecked_into();
    container.set_class_name(CLASS);
    let paper = Paper::new(job.paper().unwrap_or_else(usual_paper), job.orientation());
    let style = create(document, "style")?;
    style.set_text_content(Some(&style_sheet(paper.width, paper.height)));
    append(&container, &style)?;
    // 色は文書の中にある要素からしか読めない。
    body.append_child(&container)
        .map_err(|e| to_error("print", e))?;

    let pages = job.lay_out(&paper, |width, height| {
        let measure = context.clone();
        let colored = container.clone();
        Painter::with_text_measure(width, height, move |text, size| {
            measure.set_font(&canvas::font(size));
            measure.measure_text(text).map_or(0.0, |m| m.width())
        })
        .with_role_colors(false, move |role| canvas::role_color(&colored, role))
    });

    let mut builder = Builder {
        document: document.clone(),
        context,
        rtl: is_rtl(document),
        next_id: 0,
        images: Vec::new(),
        loads: Vec::new(),
    };
    let built = builder.build(&container, &pages);
    // 途中で失敗しても `Drop` が片付けられるよう、先に持ち主を作る。
    let printing = Rc::new(Printing {
        job: job.clone(),
        document: document.clone(),
        container,
        title: RefCell::new(None),
        loading: Cell::new(builder.loads.len()),
        called: Cell::new(false),
        started: Cell::new(false),
        returned: Cell::new(false),
        ended: Cell::new(false),
        finished: Cell::new(false),
        urls: builder.images.into_iter().map(|(_, url)| url).collect(),
        listeners: RefCell::default(),
    });
    built?;
    listen(&printing, &builder.loads)?;
    *printing.title.borrow_mut() = Some(document.title());
    document.set_title(job.title());
    CURRENT.with(|current| *current.borrow_mut() = Some(printing.clone()));
    Ok(printing)
}

/// Subscribes to the images and to the end of the print.
fn listen(printing: &Rc<Printing>, images: &[Element]) -> Result<()> {
    let mut listeners = Vec::new();
    for image in images {
        // 読めなかった画像は抜けたまま刷る (`Canvas` と同じ)。
        for event in ["load", "error"] {
            let weak = Rc::downgrade(printing);
            let mut waiting = true;
            listeners.push(Listener::attach(image, event, move || {
                let Some(printing) = weak.upgrade() else {
                    return;
                };
                if !std::mem::take(&mut waiting) {
                    return;
                }
                let left = printing.loading.get().saturating_sub(1);
                printing.loading.set(left);
                if left == 0 && !printing.called.get() {
                    open_later(&printing);
                }
            })?);
        }
    }

    let window = web_sys::window().ok_or_else(|| Error::new("print", "there is no window"))?;
    let weak = Rc::downgrade(printing);
    listeners.push(Listener::attach(&window, "beforeprint", move || {
        // 自分の印刷の合図の次は、ユーザーがページを印刷しようとしたもの。
        let again = weak
            .upgrade()
            .is_some_and(|printing| printing.called.get() && printing.started.replace(true));
        if again {
            clean_up(&weak);
        }
    })?);
    let weak = Rc::downgrade(printing);
    listeners.push(Listener::attach(&window, "afterprint", move || {
        if let Some(printing) = weak.upgrade() {
            if printing.called.get() {
                printing.ended.set(true);
                printing.finish_if_gone();
            }
        }
    })?);
    for event in ["pointerdown", "keydown"] {
        let weak = Rc::downgrade(printing);
        listeners.push(Listener::attach(&window, event, move || {
            if weak.upgrade().is_some_and(|printing| printing.called.get()) {
                clean_up(&weak);
            }
        })?);
    }
    *printing.listeners.borrow_mut() = listeners;
    Ok(())
}

/// The paper used where the browser's language is spoken.
fn usual_paper() -> PaperSize {
    let language = web_sys::window().and_then(|window| window.navigator().language());
    PaperSize::for_language(language.as_deref().unwrap_or(""))
}

fn is_rtl(document: &Document) -> bool {
    document
        .document_element()
        .and_then(|root| {
            web_sys::window()?
                .get_computed_style(&root)
                .ok()
                .flatten()?
                .get_property_value("direction")
                .ok()
        })
        .is_some_and(|direction| direction == "rtl")
}

fn measuring_context(document: &Document) -> Result<CanvasRenderingContext2d> {
    let canvas: HtmlCanvasElement = create(document, "canvas")?.unchecked_into();
    canvas
        .get_context("2d")
        .ok()
        .flatten()
        .and_then(|context| context.dyn_into().ok())
        .ok_or_else(|| Error::new("print", "there is no 2D context to measure text with"))
}

/// The rules for the screen and for the paper.
fn style_sheet(width: f64, height: f64) -> String {
    // 紙とちょうど同じ高さにすると、丸めでこぼれた分が白紙のページになる。
    let page_height = height - 1.0;
    // `all` はアプリが `body` に付けた文字の指定などを紙へ持ち込まないため。
    // `print-color-adjust` は、文字を濃くするなどのブラウザの調整を断るため。
    format!(
        ".{CLASS} {{ all: initial; display: block; color-scheme: light; color: CanvasText; \
         -webkit-print-color-adjust: exact; print-color-adjust: exact }}\n\
         @page {{ size: {width}pt {height}pt; margin: 0 }}\n\
         @media screen {{\n\
         .{CLASS} {{ position: fixed !important; left: 0; top: 0; width: 0; height: 0; \
         overflow: hidden; visibility: hidden; pointer-events: none }}\n\
         }}\n\
         @media print {{\n\
         html {{ color-scheme: light !important }}\n\
         html, body {{ display: block !important; width: auto !important; \
         height: auto !important; min-height: 0 !important; margin: 0 !important; \
         padding: 0 !important; overflow: visible !important; background: none !important }}\n\
         body > *:not(.{CLASS}) {{ display: none !important }}\n\
         .{CLASS} > div {{ width: {width}pt; max-width: 100%; height: {page_height}pt; \
         overflow: hidden; break-inside: avoid; break-after: page }}\n\
         .{CLASS} > div:last-child {{ break-after: auto }}\n\
         .{CLASS} > div > svg {{ display: block; max-width: 100% }}\n\
         }}"
    )
}

/// Turns drawing commands into SVG elements.
struct Builder {
    document: Document,
    /// For the ascent and descent of the font.
    context: CanvasRenderingContext2d,
    rtl: bool,
    next_id: usize,
    /// The images used so far and their `Blob` URLs.
    images: Vec<(Bitmap, String)>,
    /// The elements showing them.
    loads: Vec<Element>,
}

impl Builder {
    fn build(&mut self, container: &Element, pages: &PrintedPages) -> Result<()> {
        let (width, height) = (pages.width(), pages.height());
        for commands in pages.pages() {
            let page = create(&self.document, "div")?;
            append(container, &page)?;
            let svg = self.element("svg")?;
            set(&svg, "width", format!("{width}pt"));
            set(&svg, "height", format!("{height}pt"));
            set(&svg, "viewBox", format!("0 0 {width} {height}"));
            append(&page, &svg)?;
            self.replay(&svg, commands)?;
        }
        Ok(())
    }

    /// Draws `commands` in `page`. A transform or a clip opens a group that holds what
    /// is drawn after it, until the `Restore` that ends it.
    fn replay(&mut self, page: &Element, commands: &[DrawCommand]) -> Result<()> {
        let mut parent = page.clone();
        let mut saved = Vec::new();
        for command in commands {
            match command {
                DrawCommand::Fill {
                    path,
                    paint,
                    opacity,
                } => {
                    let shape = self.path(path)?;
                    match paint {
                        Paint::Color(color) => set(&shape, "fill", color.to_hex()),
                        // `Painter` は役割を色にしてから記録する。
                        Paint::Role(_) => continue,
                        Paint::Gradient(gradient) => {
                            let id = self.gradient(&parent, gradient)?;
                            set(&shape, "fill", format!("url(#{id})"));
                        }
                    }
                    set(&shape, "fill-opacity", opacity);
                    append(&parent, &shape)?;
                }
                DrawCommand::Stroke {
                    path,
                    color,
                    width,
                    dash,
                    opacity,
                } => {
                    let shape = self.path(path)?;
                    set(&shape, "fill", "none");
                    set(&shape, "stroke", color.to_hex());
                    set(&shape, "stroke-width", width);
                    set(&shape, "stroke-opacity", opacity);
                    // SVG の既定は 4 で、`<canvas>` は 10。
                    set(&shape, "stroke-miterlimit", 10);
                    if !dash.is_empty() {
                        let dash: Vec<String> = dash.iter().map(f64::to_string).collect();
                        set(&shape, "stroke-dasharray", dash.join(" "));
                    }
                    append(&parent, &shape)?;
                }
                DrawCommand::Text {
                    text,
                    at,
                    size,
                    color,
                    align,
                    opacity,
                } => {
                    let element = self.element("text")?;
                    // `<canvas>` と同じく、フォントの ascent と descent から baseline を決める。
                    let font = canvas::font(*size);
                    self.context.set_font(&font);
                    let (ascent, descent) =
                        self.context.measure_text(text).map_or((0.0, 0.0), |m| {
                            (m.font_bounding_box_ascent(), m.font_bounding_box_descent())
                        });
                    set(&element, "x", at.x);
                    set(
                        &element,
                        "y",
                        at.y + text_baseline_offset(*size, ascent, descent),
                    );
                    // `start` と `end` は文字の向きで左右が入れ替わる。
                    let anchor = match (align, self.rtl) {
                        (Align::Center, _) => "middle",
                        (Align::End, false) | (Align::Start | Align::Fill, true) => "end",
                        (Align::End, true) | (Align::Start | Align::Fill, false) => "start",
                    };
                    // `geometricPrecision` が無いと、WebKit は拡大した後の大きさの字形を選び、
                    // 測った幅とずれる。
                    let direction = if self.rtl { "rtl" } else { "ltr" };
                    set(
                        &element,
                        "style",
                        format!(
                            "font: {font}; text-rendering: geometricPrecision; white-space: pre; \
                             direction: {direction}; \
                             text-anchor: {anchor}"
                        ),
                    );
                    set(&element, "fill", color.to_hex());
                    set(&element, "fill-opacity", opacity);
                    element.set_text_content(Some(text));
                    append(&parent, &element)?;
                }
                DrawCommand::Image {
                    bitmap,
                    source,
                    dest,
                    opacity,
                } => self.image(&parent, bitmap, *source, *dest, *opacity)?,
                DrawCommand::Save => saved.push(parent.clone()),
                DrawCommand::Restore => {
                    if let Some(outer) = saved.pop() {
                        parent = outer;
                    }
                }
                DrawCommand::Transform(t) => {
                    let group = self.element("g")?;
                    set(
                        &group,
                        "transform",
                        format!("matrix({} {} {} {} {} {})", t.a, t.b, t.c, t.d, t.e, t.f),
                    );
                    append(&parent, &group)?;
                    parent = group;
                }
                DrawCommand::Clip(path) => {
                    let id = self.id();
                    let clip = self.element("clipPath")?;
                    set(&clip, "id", &id);
                    append(&clip, &self.path(path)?)?;
                    append(&parent, &clip)?;
                    let group = self.element("g")?;
                    set(&group, "clip-path", format!("url(#{id})"));
                    append(&parent, &group)?;
                    parent = group;
                }
            }
        }
        Ok(())
    }

    fn element(&self, name: &str) -> Result<Element> {
        self.document
            .create_element_ns(Some(SVG), name)
            .map_err(|e| to_error("print", e))
    }

    /// An `id` nothing else in the document has.
    fn id(&mut self) -> String {
        self.next_id += 1;
        format!("{CLASS}-{}", self.next_id)
    }

    fn path(&self, path: &Path) -> Result<Element> {
        let element = self.element("path")?;
        set(&element, "d", path_data(path));
        Ok(element)
    }

    /// Adds the definition of `gradient` to `parent` and returns its `id`.
    fn gradient(&mut self, parent: &Element, gradient: &Gradient) -> Result<String> {
        let element = match gradient.shape() {
            GradientShape::Linear { start, end } => {
                let element = self.element("linearGradient")?;
                set(&element, "x1", start.x);
                set(&element, "y1", start.y);
                set(&element, "x2", end.x);
                set(&element, "y2", end.y);
                element
            }
            GradientShape::Radial { center, radius } => {
                let element = self.element("radialGradient")?;
                set(&element, "cx", center.x);
                set(&element, "cy", center.y);
                set(&element, "r", radius);
                element
            }
        };
        let id = self.id();
        set(&element, "id", &id);
        set(&element, "gradientUnits", "userSpaceOnUse");
        for stop in gradient.stops() {
            let child = self.element("stop")?;
            set(&child, "offset", stop.offset);
            set(&child, "stop-color", stop.color.to_hex());
            set(&child, "stop-opacity", stop.opacity);
            append(&element, &child)?;
        }
        append(parent, &element)?;
        Ok(id)
    }

    /// Draws the `source` part of `bitmap` over `dest`: a nested `<svg>` whose view box
    /// is that part, which also cuts the rest off.
    fn image(
        &mut self,
        parent: &Element,
        bitmap: &Bitmap,
        source: Rect,
        dest: Rect,
        opacity: f64,
    ) -> Result<()> {
        let Some(url) = self.url(bitmap) else {
            return Ok(());
        };
        let view = self.element("svg")?;
        set(&view, "x", dest.x);
        set(&view, "y", dest.y);
        set(&view, "width", dest.width);
        set(&view, "height", dest.height);
        set(
            &view,
            "viewBox",
            format!(
                "{} {} {} {}",
                source.x, source.y, source.width, source.height
            ),
        );
        set(&view, "preserveAspectRatio", "none");
        set(&view, "overflow", "hidden");
        let image = self.element("image")?;
        set(&image, "width", bitmap.width());
        set(&image, "height", bitmap.height());
        set(&image, "preserveAspectRatio", "none");
        set(&image, "opacity", opacity);
        set(&image, "href", url);
        append(&view, &image)?;
        append(parent, &view)?;
        self.loads.push(image);
        Ok(())
    }

    /// A `Blob` URL for `bitmap`, one for all the places it is drawn. `None` when it
    /// cannot be made.
    fn url(&mut self, bitmap: &Bitmap) -> Option<String> {
        if let Some((_, url)) = self.images.iter().find(|(known, _)| known == bitmap) {
            return Some(url.clone());
        }
        let png;
        let (bytes, mime) = match bitmap.data() {
            BitmapData::Encoded(bytes) => (bytes, bitmap.mime().unwrap_or("")),
            BitmapData::Pixels(rgba) => {
                png = naui_core::media::encode_png(bitmap.width(), bitmap.height(), rgba).ok()?;
                (&png[..], "image/png")
            }
        };
        let parts = js_sys::Array::of1(&js_sys::Uint8Array::from(bytes));
        let options = web_sys::BlobPropertyBag::new();
        options.set_type(mime);
        let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(&parts, &options).ok()?;
        let url = web_sys::Url::create_object_url_with_blob(&blob).ok()?;
        self.images.push((bitmap.clone(), url.clone()));
        Some(url)
    }
}

fn append(parent: &Element, child: &Element) -> Result<()> {
    parent
        .append_child(child)
        .map(drop)
        .map_err(|e| to_error("print", e))
}

fn set(element: &Element, name: &str, value: impl ToString) {
    let _ = element.set_attribute(name, &value.to_string());
}

fn path_data(path: &Path) -> String {
    use std::fmt::Write as _;
    let mut data = String::new();
    for segment in path.segments() {
        let _ = match *segment {
            PathSegment::MoveTo(p) => write!(data, "M{} {}", p.x, p.y),
            PathSegment::LineTo(p) => write!(data, "L{} {}", p.x, p.y),
            PathSegment::CubicTo {
                control1: a,
                control2: b,
                to,
            } => write!(data, "C{} {} {} {} {} {}", a.x, a.y, b.x, b.y, to.x, to.y),
            PathSegment::Close => write!(data, "Z"),
        };
    }
    data
}
