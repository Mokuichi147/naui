//! The drawing surface (`<canvas>` + a 2D context).
//!
//! In the browser, "a surface the app draws itself" is the `<canvas>` itself. naui
//! just replays the commands `on_draw` recorded in the [`Painter`] with
//! `CanvasRenderingContext2D`'s `moveTo` / `lineTo` / `bezierCurveTo` / `fill` /
//! `stroke` / `fillText`; rasterization, antialiasing and text drawing are done by
//! the browser.
//!
//! On high-resolution displays (`devicePixelRatio` > 1), the backing pixel count is
//! multiplied by the ratio and `scale` is applied before drawing. The coordinates
//! the app sees stay in CSS pixels.
//!
//! The surface's size is decided by CSS layout (`set_sizing`). Size changes are
//! caught with `ResizeObserver`, redrawing each time. Changes in only the ratio
//! while the CSS size stays the same (moving to another monitor, changing the
//! browser zoom) are not visible to `ResizeObserver`, so they are caught with the
//! `change` of a `matchMedia("(resolution: …dppx)")` conditioned on the current
//! ratio. Redraw requests (`redraw`) are batched into `requestAnimationFrame` and
//! not drawn on the spot (the same rule as the other platforms).
//!
//! Color roles are read with `getComputedStyle` on the `<canvas>`: body text is the
//! color it inherits (`CanvasText` unless the page sets one), and the other roles
//! are the same CSS colors a `Label` uses (`GrayText`, `AccentColor` and naui's
//! `light-dark()` values), set on the element for a moment and read back. Light or
//! dark follows the element's `color-scheme` (naui writes it on `html` as the
//! theme); where it allows both, `prefers-color-scheme` decides. A change of either
//! redraws: the media query's `change`, and an event naui fires on the document
//! when the theme is set.
//!
//! The button is identified by `PointerEvent.button`. Browsers report presses and
//! releases of second and later buttons (pressing right while holding left, for
//! example) through `pointermove` rather than `pointerdown` / `pointerup` (a
//! `pointermove` whose `button` is not -1), so those are delivered as presses and
//! releases too. The browser's context menu on right-click is not shown over the
//! surface (the drawing surfaces of the other platforms have none either).
//!
//! The modifier keys come from `shiftKey` / `ctrlKey` / `altKey` / `metaKey`, which
//! pointer and wheel events inherit from `MouseEvent`. Ctrl and ⌘ are delivered as
//! they are; [`Modifiers::primary`] counts either one, as for key events.
//!
//! The cursor shape is the `<canvas>`'s CSS `cursor`. A press captures the pointer
//! (`setPointerCapture`), and the browser shows the capturing element's cursor until
//! the release, so the shape also holds while a drag leaves the surface. `Arrow`
//! removes the property.
//!
//! The wheel comes from `wheel` events. When `deltaMode` is lines (as in older
//! Firefox defaults), one line becomes 1/3 of [`WHEEL_STEP`]; when pages, the
//! surface's size. For pixels the browser's amount is delivered as is, so the amount
//! per notch of a notched wheel differs between browsers. Only when the app returns
//! `Handled` is `preventDefault` called to stop page scrolling.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use naui_core::{
    text_baseline_offset, Align, Bitmap, BitmapData, Color, CursorShape, DrawCommand,
    EventResponse, Gradient, GradientShape, Modifiers, Paint, Painter, Path, PathSegment, Point,
    PointerButton, PointerEvent, PointerPhase, Rect, Result, TextColor, WheelHandler, WHEEL_STEP,
};
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{Clamped, JsCast, JsValue};
use web_sys::{
    CanvasGradient, CanvasRenderingContext2d, Document, Element, HtmlCanvasElement, HtmlElement,
    HtmlImageElement, ImageData, ResizeObserver,
};

use crate::to_error;
use crate::widgets::{create, impl_widget, Listener, ValueHandler, Widget};

/// The event naui fires on the document when the theme is set, so that surfaces
/// draw again in the new appearance.
pub(crate) const THEME_CHANGE_EVENT: &str = "naui-themechange";

/// The media query whose answer decides light or dark where `color-scheme` allows
/// both.
const DARK_QUERY: &str = "(prefers-color-scheme: dark)";

/// The slot for the closure that decides what to draw. Taken out while it is being
/// called.
type DrawSlot = RefCell<Option<Box<dyn FnMut(&mut Painter)>>>;
/// The slot for closures passed to the JS side. Held with the same lifetime as the
/// handle.
type JsSlot<F> = RefCell<Option<Closure<F>>>;

struct CanvasInner {
    canvas: HtmlCanvasElement,
    context: CanvasRenderingContext2d,
    draw: DrawSlot,
    pointer: ValueHandler<PointerEvent>,
    wheel: WheelHandler,
    /// Whether a `requestAnimationFrame` is already scheduled.
    scheduled: Cell<bool>,
    /// The closure that runs the scheduled draw. Created once and reused.
    frame: JsSlot<dyn FnMut()>,
    /// The subscription to size changes. Dropping it also unsubscribes.
    observer: RefCell<Option<ResizeObserver>>,
    _observer_callback: JsSlot<dyn FnMut(JsValue)>,
    _listeners: RefCell<Vec<Listener>>,
    /// The ratio at the last draw, and the subscription reporting a departure from that
    /// ratio.
    ///
    /// When the ratio changes the condition stops matching and `change` fires, so it is
    /// re-attached with the new ratio each time.
    ratio_watch: RefCell<Option<(f64, Listener)>>,
    /// `on_file_drop`.
    file_drop: crate::file_drop::FileDrop,
}

/// A surface the app draws on itself (`<canvas>`).
///
/// Its size is not determined by its contents, so set it with `set_sizing` (the
/// same as `Scroll`).
#[derive(Clone)]
pub struct Canvas(Rc<CanvasInner>);
impl_widget!(Canvas, canvas);

impl Canvas {
    pub(crate) fn new(document: &Document) -> Result<Self> {
        let canvas: HtmlCanvasElement = create(document, "canvas")?.unchecked_into();
        // 描画面は反転しない。文字の向きの既定 (2D 文脈の `direction` は要素から
        // 継ぐ) も左から右に固定し、ほかの環境の描画面とそろえる。
        let _ = canvas.set_attribute("dir", "ltr");
        // インライン要素の行送りのすき間を作らない。
        let style = canvas.style();
        let _ = style.set_property("display", "block");
        // タッチでのスクロールに取られず、ポインターの動きを全部受ける。
        let _ = style.set_property("touch-action", "none");
        let context = canvas
            .get_context("2d")
            .map_err(|e| to_error("get the 2D context", e))?
            .ok_or_else(|| naui_core::Error::new("get the 2D context", "not supported"))?
            .dyn_into::<CanvasRenderingContext2d>()
            .map_err(|e| to_error("get the 2D context", JsValue::from(e)))?;

        let inner = Rc::new(CanvasInner {
            canvas,
            context,
            draw: RefCell::new(None),
            pointer: ValueHandler::default(),
            wheel: WheelHandler::default(),
            scheduled: Cell::new(false),
            frame: RefCell::new(None),
            observer: RefCell::new(None),
            _observer_callback: RefCell::new(None),
            _listeners: RefCell::new(Vec::new()),
            ratio_watch: RefCell::new(None),
            file_drop: Default::default(),
        });

        // 予約した描画。
        let frame = Closure::<dyn FnMut()>::new({
            let weak = Rc::downgrade(&inner);
            move || {
                if let Some(inner) = weak.upgrade() {
                    inner.scheduled.set(false);
                    inner.paint();
                }
            }
        });
        *inner.frame.borrow_mut() = Some(frame);

        // 大きさが変わったら描き直す。載せた直後にも 1 回呼ばれるので、
        // 最初の描画もここから始まる。
        let observer_callback = Closure::<dyn FnMut(JsValue)>::new({
            let weak = Rc::downgrade(&inner);
            move |_entries: JsValue| {
                if let Some(inner) = weak.upgrade() {
                    inner.paint();
                }
            }
        });
        let observer = ResizeObserver::new(observer_callback.as_ref().unchecked_ref())
            .map_err(|e| to_error("create the ResizeObserver", e))?;
        observer.observe(inner.canvas.as_ref());
        *inner.observer.borrow_mut() = Some(observer);
        *inner._observer_callback.borrow_mut() = Some(observer_callback);

        let this = Self(inner);
        this.track_pointer()?;
        Ok(this)
    }

    fn track_pointer(&self) -> Result<()> {
        let target: &web_sys::EventTarget = self.0.canvas.as_ref();
        let mut listeners = Vec::new();
        for (name, phase) in [
            ("pointerdown", PointerPhase::Down),
            ("pointermove", PointerPhase::Move),
            ("pointerup", PointerPhase::Up),
        ] {
            let weak = Rc::downgrade(&self.0);
            listeners.push(Listener::attach_event(target, name, move |event| {
                let (Some(inner), Ok(event)) =
                    (weak.upgrade(), event.dyn_into::<web_sys::PointerEvent>())
                else {
                    return;
                };
                let button = event.button();
                // 2 つ目以降のボタンは `pointermove` で届く。押されたボタンが
                // `buttons` に残っていれば押下、消えていれば解放。
                let bit = web_buttons_bit(button);
                let phase = match phase {
                    PointerPhase::Move if bit != 0 => {
                        if event.buttons() & bit != 0 {
                            PointerPhase::Down
                        } else {
                            PointerPhase::Up
                        }
                    }
                    phase => phase,
                };
                // 押している間は面の外へ出ても動きと解放が届くようにする。
                if phase == PointerPhase::Down {
                    let _ = inner.canvas.set_pointer_capture(event.pointer_id());
                }
                let mut pointer = PointerEvent::new(phase, inner.local_point(&event))
                    .modifiers(modifiers_of(&event));
                if phase != PointerPhase::Move {
                    pointer = pointer.button(PointerButton::from_web_button(button));
                }
                inner.pointer.emit(pointer);
            })?);
        }

        let weak = Rc::downgrade(&self.0);
        listeners.push(Listener::attach_event(target, "wheel", move |event| {
            let (Some(inner), Ok(event)) =
                (weak.upgrade(), event.dyn_into::<web_sys::WheelEvent>())
            else {
                return;
            };
            // 量を先に読む (Firefox は `deltaMode` を先に読むと行で返す)。
            let (dx, dy) = (event.delta_x(), event.delta_y());
            let (width, height) = inner.css_size();
            let (scale_x, scale_y) = match event.delta_mode() {
                web_sys::WheelEvent::DOM_DELTA_LINE => (WHEEL_STEP / 3.0, WHEEL_STEP / 3.0),
                web_sys::WheelEvent::DOM_DELTA_PAGE => (width, height),
                _ => (1.0, 1.0),
            };
            let wheel = PointerEvent::wheel(inner.local_point(&event), dx * scale_x, dy * scale_y)
                .modifiers(modifiers_of(&event));
            if inner.wheel.emit(wheel) == EventResponse::Handled {
                event.prevent_default();
            }
        })?);

        // 右クリックでブラウザのコンテキストメニューを出さない。
        listeners.push(Listener::attach_event(target, "contextmenu", |event| {
            event.prevent_default();
        })?);

        // 明暗が変わったら描き直す。OS の設定はメディアクエリ、アプリが決めた
        // テーマは `apply_theme` が文書へ送るイベントで分かる。
        let window = web_sys::window();
        let media = window
            .as_ref()
            .and_then(|window| window.match_media(DARK_QUERY).ok().flatten());
        let document = self.0.canvas.owner_document();
        let sources: [Option<&web_sys::EventTarget>; 2] = [
            media.as_ref().map(|list| list.as_ref()),
            document.as_ref().map(|document| document.as_ref()),
        ];
        for (source, event) in sources.into_iter().zip(["change", THEME_CHANGE_EVENT]) {
            let Some(source) = source else { continue };
            let weak = Rc::downgrade(&self.0);
            listeners.push(Listener::attach(source, event, move || {
                if let Some(inner) = weak.upgrade() {
                    inner.schedule();
                }
            })?);
        }
        *self.0._listeners.borrow_mut() = listeners;
        Ok(())
    }

    /// The closure that decides what to draw. Called with a fresh [`Painter`] every
    /// time it is redrawn.
    ///
    /// It is called after [`redraw`](Self::redraw) and when the surface changes size.
    pub fn on_draw(&self, f: impl FnMut(&mut Painter) + 'static) {
        *self.0.draw.borrow_mut() = Some(Box::new(f));
        self.redraw();
    }

    /// Requests a redraw. Nothing is drawn on the spot; `on_draw` is called on the next
    /// frame.
    pub fn redraw(&self) {
        self.0.schedule();
    }

    /// Pointer (mouse, touch, pen) presses, moves and releases. Positions are CSS
    /// pixels with the surface's top left as origin. Moves also arrive while nothing is
    /// pressed (hover). Presses and releases carry which button
    /// ([`PointerEvent::button`]).
    /// Every event carries the modifier keys held at that moment
    /// ([`PointerEvent::modifiers`]).
    pub fn on_pointer(&self, f: impl FnMut(PointerEvent) + 'static) {
        self.0.pointer.set(f);
    }

    /// The wheel (including two-finger scrolling on a trackpad). Amounts are CSS
    /// pixels.
    ///
    /// The modifier keys held come with it ([`PointerEvent::modifiers`]), for
    /// example to zoom only while Ctrl or ⌘ is held.
    ///
    /// Returning `Handled` calls `preventDefault` to stop page scrolling. With
    /// `Continue`, the page or an outer `Scroll` scrolls as usual.
    pub fn on_wheel(&self, f: impl FnMut(PointerEvent) -> EventResponse + 'static) {
        self.0.wheel.set(f);
    }

    /// The current size of the surface (width, height). 0 if not laid out yet.
    pub fn size(&self) -> (f64, f64) {
        self.0.css_size()
    }

    /// The shape of the pointer while it is over the surface (and while a press that
    /// started on it lasts). It can be changed at any time, from `on_pointer` too.
    ///
    /// Sets the `<canvas>`'s CSS `cursor` to the shape's name (`Arrow` removes it).
    pub fn set_cursor(&self, shape: CursorShape) {
        let style = self.0.canvas.style();
        let _ = if shape == CursorShape::Arrow {
            style.remove_property("cursor").map(|_| ())
        } else {
            style.set_property("cursor", shape.css_name())
        };
    }

    /// The shape last given to [`set_cursor`](Self::set_cursor) (`Arrow` at first),
    /// read back from the `<canvas>`'s CSS `cursor`.
    pub fn cursor(&self) -> CursorShape {
        let value = self
            .0
            .canvas
            .style()
            .get_property_value("cursor")
            .unwrap_or_default();
        CursorShape::from_css_name(&value).unwrap_or_default()
    }

    /// Delivers `event` as if the user had pressed, moved or released the pointer:
    /// `on_pointer` is called with it as given, before this returns (for tests and
    /// automation). An event whose phase is `Wheel` goes to `on_wheel` instead.
    ///
    /// No DOM event is dispatched, so the value arrives unchanged (no rounding or
    /// conversion of the position), no pointer is captured, and no other listener
    /// sees it.
    pub fn send_pointer(&self, event: PointerEvent) {
        if event.phase == PointerPhase::Wheel {
            self.0.wheel.emit(event);
        } else {
            self.0.pointer.emit(event);
        }
    }

    /// Delivers `event` as if the user had turned the wheel: `on_wheel` is called
    /// with it, and its answer is returned (`Continue` without `on_wheel`), for tests
    /// and automation. No DOM event is dispatched, so nothing scrolls when the answer
    /// is `Continue`.
    pub fn send_wheel(&self, event: PointerEvent) -> EventResponse {
        self.0.wheel.emit(event)
    }

    /// Draws on the spot. **For automated tests only.**
    #[doc(hidden)]
    pub fn draw_for_test(&self) {
        self.0.paint();
    }

    /// The `<canvas>` itself. Public as a backend-specific escape hatch.
    pub fn native_canvas(&self) -> HtmlCanvasElement {
        self.0.canvas.clone()
    }
}

/// The modifier keys held at the time of a pointer or wheel event.
fn modifiers_of(event: &web_sys::MouseEvent) -> Modifiers {
    Modifiers {
        shift: event.shift_key(),
        control: event.ctrl_key(),
        alt: event.alt_key(),
        meta: event.meta_key(),
    }
}

/// The bit of `MouseEvent.buttons` corresponding to a `MouseEvent.button` number.
///
/// The two numberings swap middle and right (`button` has middle as 1 and right as
/// 2; `buttons` has right as 2 and middle as 4).
fn web_buttons_bit(button: i16) -> u16 {
    match button {
        0 => 1,
        1 => 4,
        2 => 2,
        3 => 8,
        4 => 16,
        _ => 0,
    }
}

impl CanvasInner {
    /// Draws on the next frame. Requests made before it runs collapse into one.
    fn schedule(&self) {
        if self.scheduled.replace(true) {
            return;
        }
        let frame = self.frame.borrow();
        let (Some(window), Some(frame)) = (web_sys::window(), frame.as_ref()) else {
            self.scheduled.set(false);
            return;
        };
        if window
            .request_animation_frame(frame.as_ref().unchecked_ref())
            .is_err()
        {
            self.scheduled.set(false);
        }
    }

    /// Converts a mouse event's position into CSS pixels with the surface's top left as
    /// origin.
    ///
    /// `offsetX` is unreliable while dragging, so it is subtracted from the surface's
    /// position.
    fn local_point(&self, event: &web_sys::MouseEvent) -> Point {
        let rect = self.canvas.get_bounding_client_rect();
        Point::new(
            f64::from(event.client_x()) - rect.left(),
            f64::from(event.client_y()) - rect.top(),
        )
    }

    /// The size in CSS.
    fn css_size(&self) -> (f64, f64) {
        let element: &HtmlElement = self.canvas.as_ref();
        (
            f64::from(element.client_width()),
            f64::from(element.client_height()),
        )
    }

    /// The current display ratio (`devicePixelRatio`). 1 if it cannot be read.
    fn ratio(&self) -> f64 {
        web_sys::window()
            .map(|w| w.device_pixel_ratio())
            .filter(|r| r.is_finite() && *r > 0.0)
            .unwrap_or(1.0)
    }

    /// Re-attaches the subscription so that it redraws when the ratio departs from
    /// `ratio`.
    ///
    /// Does nothing if it is already attached for the same ratio.
    fn watch_ratio(self: &Rc<Self>, ratio: f64) {
        if matches!(&*self.ratio_watch.borrow(), Some((watched, _)) if *watched == ratio) {
            return;
        }
        let Some(list) = web_sys::window()
            .and_then(|w| w.match_media(&format!("(resolution: {ratio}dppx)")).ok())
            .flatten()
        else {
            return;
        };
        let weak = Rc::downgrade(self);
        let listener = Listener::attach(list.as_ref(), "change", move || {
            if let Some(inner) = weak.upgrade() {
                inner.paint();
            }
        });
        // 前の購読は、ここで置き換わるときに落ちて外れる。
        *self.ratio_watch.borrow_mut() = listener.ok().map(|listener| (ratio, listener));
    }

    /// Whether the surface is shown dark: its `color-scheme` (inherited from `html`,
    /// where naui writes the theme) when that names only one, otherwise the answer of
    /// `prefers-color-scheme`.
    fn is_dark(&self) -> bool {
        let Some(window) = web_sys::window() else {
            return false;
        };
        let scheme = window
            .get_computed_style(&self.canvas)
            .ok()
            .flatten()
            .and_then(|style| style.get_property_value("color-scheme").ok())
            .unwrap_or_default();
        let words: Vec<&str> = scheme.split_whitespace().collect();
        match (words.contains(&"light"), words.contains(&"dark")) {
            (false, true) => true,
            (true, true) => window
                .match_media(DARK_QUERY)
                .ok()
                .flatten()
                .is_some_and(|list| list.matches()),
            // `normal` (どちらも名指ししない) はブラウザの既定の明るい側で描かれる。
            _ => false,
        }
    }

    /// Sets the backing pixel count to the CSS size × the ratio, then calls `on_draw`
    /// and draws.
    fn paint(self: &Rc<Self>) {
        let (width, height) = self.css_size();
        if width <= 0.0 || height <= 0.0 {
            return;
        }
        let ratio = self.ratio();
        self.watch_ratio(ratio);
        let pixel_width = (width * ratio).round() as u32;
        let pixel_height = (height * ratio).round() as u32;
        if self.canvas.width() != pixel_width {
            self.canvas.set_width(pixel_width);
        }
        if self.canvas.height() != pixel_height {
            self.canvas.set_height(pixel_height);
        }

        let measured = self.context.clone();
        let painter = Painter::with_text_measure(width, height, move |text, size| {
            measured.set_font(&font(size));
            measured
                .measure_text(text)
                .map(|metrics| metrics.width())
                .unwrap_or(0.0)
        });
        let colored = self.canvas.clone();
        let mut painter =
            painter.with_role_colors(self.is_dark(), move |role| role_color(&colored, role));
        let Some(mut draw) = self.draw.borrow_mut().take() else {
            return;
        };
        draw(&mut painter);
        let mut slot = self.draw.borrow_mut();
        if slot.is_none() {
            *slot = Some(draw);
        }
        drop(slot);

        let context = &self.context;
        let _ = context.reset_transform();
        context.clear_rect(0.0, 0.0, f64::from(pixel_width), f64::from(pixel_height));
        let _ = context.scale(ratio, ratio);
        replay(self, &painter.into_commands());
    }
}

impl Drop for CanvasInner {
    fn drop(&mut self) {
        if let Some(observer) = self.observer.borrow_mut().take() {
            observer.disconnect();
        }
    }
}

/// The color and opacity of `role` on `canvas`, read with `getComputedStyle`.
///
/// Body text is the color the element inherits. The other roles are given the CSS
/// color a `Label` uses for a moment; a browser without that color (`AccentColor` in
/// some) ignores it, leaving the inherited color, as it does for a `Label`.
pub(crate) fn role_color(element: &HtmlElement, role: TextColor) -> (Color, f64) {
    let fallback = (Color::BLACK, 1.0);
    let Some(window) = web_sys::window() else {
        return fallback;
    };
    let style = element.style();
    let css = role.css_color();
    let before = style.get_property_value("color").unwrap_or_default();
    if let Some(css) = css {
        let _ = style.set_property("color", css);
    }
    let computed = window
        .get_computed_style(element)
        .ok()
        .flatten()
        .and_then(|computed| computed.get_property_value("color").ok());
    if css.is_some() {
        let _ = if before.is_empty() {
            style.remove_property("color").map(drop)
        } else {
            style.set_property("color", &before)
        };
    }
    computed.as_deref().and_then(parse_rgb).unwrap_or(fallback)
}

/// Reads a computed color, which browsers give as `rgb(r, g, b)` or
/// `rgba(r, g, b, a)` (with commas, or spaces and a slash).
fn parse_rgb(text: &str) -> Option<(Color, f64)> {
    let inner = text
        .trim()
        .strip_prefix("rgba(")
        .or_else(|| text.trim().strip_prefix("rgb("))?
        .strip_suffix(')')?;
    let values: Vec<f64> = inner
        .split(|c: char| c == ',' || c == '/' || c.is_whitespace())
        .filter(|part| !part.is_empty())
        .map(|part| part.parse().ok())
        .collect::<Option<_>>()?;
    let channel = |value: f64| value.round().clamp(0.0, 255.0) as u8;
    match values[..] {
        [r, g, b] => Some((Color::rgb(channel(r), channel(g), channel(b)), 1.0)),
        [r, g, b, a] => Some((Color::rgb(channel(r), channel(g), channel(b)), a)),
        _ => None,
    }
}

/// Draws the commands recorded in the [`Painter`] into the 2D context.
///
/// The context keeps its state from one draw to the next, so the whole replay sits
/// inside one `save` and every `Save` left open is restored at the end: a clip or
/// transform must not reach the next frame.
fn replay(inner: &Rc<CanvasInner>, commands: &[DrawCommand]) {
    let context = &inner.context;
    context.save();
    let mut depth = 0_usize;
    for command in commands {
        match command {
            DrawCommand::Fill {
                path,
                paint,
                opacity,
            } => {
                trace(context, path);
                context.set_global_alpha(*opacity);
                match paint {
                    Paint::Color(color) => context.set_fill_style_str(&color.to_hex()),
                    // `Painter` は役割を色にしてから記録する。
                    Paint::Role(_) => {}
                    Paint::Gradient(gradient) => {
                        context.set_fill_style_canvas_gradient(&canvas_gradient(context, gradient))
                    }
                }
                context.fill();
            }
            DrawCommand::Stroke {
                path,
                color,
                width,
                dash,
                opacity,
            } => {
                trace(context, path);
                context.set_global_alpha(*opacity);
                context.set_stroke_style_str(&color.to_hex());
                context.set_line_width(*width);
                context.set_line_cap("butt");
                context.set_line_join("miter");
                let segments = js_sys::Array::new();
                for value in dash {
                    segments.push(&JsValue::from_f64(*value));
                }
                let _ = context.set_line_dash(&segments);
                context.stroke();
            }
            DrawCommand::Text {
                text,
                at,
                size,
                color,
                align,
                opacity,
            } => {
                context.set_global_alpha(*opacity);
                context.set_fill_style_str(&color.to_hex());
                context.set_font(&font(*size));
                // `textBaseline = "top"` の em box はブラウザが決める (Chrome の
                // Segoe UI では baseline の 0.776 倍上で、ascent と descent の比の
                // 0.812 と違う) ので、ほかの環境と同じくフォントの ascent と
                // descent から baseline を決めて描く。
                // 測れないブラウザでは NaN になり、大きさの 0.8 倍に落ちる。
                context.set_text_baseline("alphabetic");
                let (ascent, descent) = context.measure_text(text).map_or((0.0, 0.0), |m| {
                    (m.font_bounding_box_ascent(), m.font_bounding_box_descent())
                });
                context.set_text_align(match align {
                    Align::Center => "center",
                    Align::End => "right",
                    Align::Start | Align::Fill => "left",
                });
                let baseline = at.y + text_baseline_offset(*size, ascent, descent);
                let _ = context.fill_text(text, at.x, baseline);
            }
            DrawCommand::Image {
                bitmap,
                source,
                dest,
                opacity,
            } => draw_image(inner, bitmap, *source, *dest, *opacity),
            DrawCommand::Save => {
                context.save();
                depth += 1;
            }
            DrawCommand::Restore => {
                if depth > 0 {
                    context.restore();
                    depth -= 1;
                }
            }
            DrawCommand::Transform(t) => {
                // 今の変換の前に掛ける (`setTransform` は描画面の倍率を消すので使わない)。
                let _ = context.transform(t.a, t.b, t.c, t.d, t.e, t.f);
            }
            DrawCommand::Clip(path) => {
                trace(context, path);
                context.clip();
            }
        }
    }
    for _ in 0..=depth {
        context.restore();
    }
}

/// The CSS font of text drawn at `size` (CSS pixels).
pub(crate) fn font(size: f64) -> String {
    format!("{size}px system-ui, sans-serif")
}

/// A `CanvasGradient` with `gradient`'s stops. Both kinds carry the end colors on
/// past their ends.
fn canvas_gradient(context: &CanvasRenderingContext2d, gradient: &Gradient) -> CanvasGradient {
    let made = match gradient.shape() {
        GradientShape::Linear { start, end } => {
            context.create_linear_gradient(start.x, start.y, end.x, end.y)
        }
        GradientShape::Radial { center, radius } => context
            .create_radial_gradient(center.x, center.y, 0.0, center.x, center.y, radius)
            .unwrap_or_else(|_| context.create_linear_gradient(0.0, 0.0, 0.0, 0.0)),
    };
    for stop in gradient.stops() {
        let _ = made.add_color_stop(stop.offset as f32, &rgba(stop.color, stop.opacity));
    }
    made
}

/// A CSS color with alpha.
fn rgba(color: Color, opacity: f64) -> String {
    format!("rgb({} {} {} / {opacity})", color.r, color.g, color.b)
}

/// What `drawImage` draws a [`Bitmap`] from, kept with it.
///
/// Pixels are put into a `<canvas>` of their size, ready at once (`putImageData`
/// ignores the transform, the clip and the opacity, so it cannot draw them
/// directly). Files are handed to an `<img>` through a `Blob` URL: the browser
/// decodes them in the background, so a file is not drawn until it has loaded, and
/// every surface that tried to draw it before then is drawn again when it has.
struct WebBitmap {
    source: ImageSource,
    load: Rc<Load>,
    /// The `Blob` URL of a file, released with the image.
    url: Option<String>,
    _listeners: Vec<crate::widgets::Listener>,
}

enum ImageSource {
    Image(HtmlImageElement),
    Canvas(HtmlCanvasElement),
    /// It could not be made; nothing is drawn.
    None,
}

#[derive(Default)]
struct Load {
    ready: Cell<bool>,
    /// The surfaces to draw again once it has loaded.
    waiting: RefCell<Vec<Weak<CanvasInner>>>,
}

impl WebBitmap {
    fn new(bitmap: &Bitmap) -> Self {
        let load = Rc::new(Load::default());
        let mut this = Self {
            source: ImageSource::None,
            load,
            url: None,
            _listeners: Vec::new(),
        };
        match bitmap.data() {
            BitmapData::Pixels(rgba) => {
                if let Some(canvas) = pixel_canvas(bitmap.width(), bitmap.height(), rgba) {
                    this.source = ImageSource::Canvas(canvas);
                    this.load.ready.set(true);
                }
            }
            BitmapData::Encoded(bytes) => {
                let _ = this.load_file(bytes, bitmap.mime().unwrap_or(""));
            }
        }
        this
    }

    fn load_file(&mut self, bytes: &[u8], kind: &str) -> Option<()> {
        let parts = js_sys::Array::of1(&js_sys::Uint8Array::from(bytes));
        let options = web_sys::BlobPropertyBag::new();
        options.set_type(kind);
        let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(&parts, &options).ok()?;
        let url = web_sys::Url::create_object_url_with_blob(&blob).ok()?;
        // 途中で抜けても `Drop` が手放せるよう、作ったらすぐ持つ。
        self.url = Some(url.clone());
        let image = HtmlImageElement::new().ok()?;
        let target: &web_sys::EventTarget = image.as_ref();
        let load = self.load.clone();
        self._listeners.push(
            crate::widgets::Listener::attach(target, "load", move || {
                load.ready.set(true);
                let waiting = std::mem::take(&mut *load.waiting.borrow_mut());
                for canvas in waiting.iter().filter_map(Weak::upgrade) {
                    canvas.schedule();
                }
            })
            .ok()?,
        );
        let load = self.load.clone();
        self._listeners.push(
            crate::widgets::Listener::attach(target, "error", move || {
                load.waiting.borrow_mut().clear();
            })
            .ok()?,
        );
        image.set_src(&url);
        self.source = ImageSource::Image(image);
        Some(())
    }
}

impl Drop for WebBitmap {
    fn drop(&mut self) {
        if let Some(url) = self.url.take() {
            let _ = web_sys::Url::revoke_object_url(&url);
        }
    }
}

/// A `<canvas>` of `width` × `height` holding the pixels.
fn pixel_canvas(width: u32, height: u32, rgba: &[u8]) -> Option<HtmlCanvasElement> {
    let document = web_sys::window()?.document()?;
    let canvas: HtmlCanvasElement = document.create_element("canvas").ok()?.dyn_into().ok()?;
    canvas.set_width(width);
    canvas.set_height(height);
    let context: CanvasRenderingContext2d = canvas.get_context("2d").ok()??.dyn_into().ok()?;
    let data = ImageData::new_with_u8_clamped_array_and_sh(Clamped(rgba), width, height).ok()?;
    context.put_image_data(&data, 0.0, 0.0).ok()?;
    Some(canvas)
}

/// Draws the `source` part of the image over `dest`, or, for a file still loading,
/// asks to be drawn again once it has.
fn draw_image(inner: &Rc<CanvasInner>, bitmap: &Bitmap, source: Rect, dest: Rect, opacity: f64) {
    let native = bitmap.native(WebBitmap::new);
    if !native.load.ready.get() {
        if matches!(native.source, ImageSource::Image(_)) {
            let mut waiting = native.load.waiting.borrow_mut();
            waiting.retain(|canvas| canvas.strong_count() != 0);
            if !waiting
                .iter()
                .any(|canvas| canvas.ptr_eq(&Rc::downgrade(inner)))
            {
                waiting.push(Rc::downgrade(inner));
            }
        }
        return;
    }
    let context = &inner.context;
    context.set_global_alpha(opacity);
    let (sx, sy, sw, sh) = (source.x, source.y, source.width, source.height);
    let (dx, dy, dw, dh) = (dest.x, dest.y, dest.width, dest.height);
    let _ = match &native.source {
        ImageSource::Image(image) => context
            .draw_image_with_html_image_element_and_sw_and_sh_and_dx_and_dy_and_dw_and_dh(
                image, sx, sy, sw, sh, dx, dy, dw, dh,
            ),
        ImageSource::Canvas(canvas) => context
            .draw_image_with_html_canvas_element_and_sw_and_sh_and_dx_and_dy_and_dw_and_dh(
                canvas, sx, sy, sw, sh, dx, dy, dw, dh,
            ),
        ImageSource::None => Ok(()),
    };
}

fn trace(context: &CanvasRenderingContext2d, path: &Path) {
    context.begin_path();
    for segment in path.segments() {
        match *segment {
            PathSegment::MoveTo(p) => context.move_to(p.x, p.y),
            PathSegment::LineTo(p) => context.line_to(p.x, p.y),
            PathSegment::CubicTo {
                control1,
                control2,
                to,
            } => {
                context.bezier_curve_to(control1.x, control1.y, control2.x, control2.y, to.x, to.y)
            }
            PathSegment::Close => context.close_path(),
        }
    }
}
