//! Handles wrapping the DOM's standard controls.
//!
//! The look stays the browser's default. CSS is used only for Flexbox layout.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use naui_core::{
    Align, Breakpoint, ButtonRole, EventResponse, LinkHandler, Orientation, Padding, Result,
    RichText, StackArrangement, TextColor, TextRun, TextStyle,
};
use wasm_bindgen::closure::Closure;
use wasm_bindgen::JsCast;
use web_sys::{
    Document, Element, HtmlElement, HtmlInputElement, HtmlProgressElement, HtmlTextAreaElement,
    KeyboardEvent,
};

use crate::keys::{impl_key_down, KeyDown};
use crate::to_error;
use crate::Slot;

/// The common interface implemented by naui's widgets.
pub trait Widget: 'static {
    /// The corresponding DOM element. Public as a backend-specific escape hatch.
    fn native_element(&self) -> Element;

    #[doc(hidden)]
    fn boxed_clone(&self) -> Box<dyn Widget>;
}

/// `after_sizing` is for widgets whose own work depends on the `Sizing`: it runs at the end
/// of every `set_sizing`, once the new one is in effect.
macro_rules! impl_widget {
    ($t:ty, $field:ident) => {
        crate::widgets::impl_widget!($t, $field, after_sizing: |_: &$t| {});
    };
    ($t:ty, $field:ident, after_sizing: $after:expr) => {
        impl Widget for $t {
            fn native_element(&self) -> Element {
                self.0.$field.clone().unchecked_into()
            }
            fn boxed_clone(&self) -> Box<dyn Widget> {
                Box::new(self.clone())
            }
        }

        impl $t {
            /// Sets the size. Each call discards the previous setting.
            ///
            /// The actual size is decided by the browser's CSS layout, so what you pass here is
            /// only settings such as `width` / `min-width`.
            pub fn set_sizing(&self, sizing: naui_core::Sizing) {
                let element = <$t as Widget>::native_element(self);
                crate::layout::apply_sizing(&element, sizing);
                let after: fn(&$t) = $after;
                after(self);
            }

            /// Whether it is shown. Shown by default.
            ///
            /// A hidden widget takes no space in a `Stack`. In a `Grid`, its cell remains.
            pub fn set_visible(&self, visible: bool) {
                crate::interaction::set_visible(&<$t as Widget>::native_element(self), visible);
            }

            /// The visibility set with [`set_visible`](Self::set_visible). Stays `true` even
            /// if a parent is hidden.
            pub fn is_visible(&self) -> bool {
                crate::interaction::is_visible(&<$t as Widget>::native_element(self))
            }

            /// Moves keyboard focus here. `true` if it moved.
            ///
            /// If the widget itself cannot take focus (containers, for example), focus moves to
            /// the first thing inside that can. `false` before it is in the document, while
            /// hidden, or while disabled.
            pub fn request_focus(&self) -> bool {
                crate::interaction::request_focus(&<$t as Widget>::native_element(self))
            }

            /// The description shown when the pointer hovers over it (the `title` attribute).
            /// `None` removes it.
            pub fn set_tooltip(&self, text: Option<&str>) {
                crate::interaction::set_tooltip(&<$t as Widget>::native_element(self), text);
            }

            /// The name reported to screen readers. `None` removes it (the visible text is
            /// used).
            ///
            /// Set it when there is no visible text, or the text does not fully convey the
            /// meaning, as with icon-only buttons.
            pub fn set_accessible_label(&self, text: Option<&str>) {
                crate::interaction::set_accessible_label(
                    &<$t as Widget>::native_element(self),
                    text,
                );
            }

            /// Called with the files dropped onto this widget from the OS.
            ///
            /// When widgets with this closure are nested, the innermost one under the
            /// pointer takes the drop, and the window's
            /// [`on_file_drop`](crate::Window::on_file_drop) gets only drops no widget
            /// takes. Setting it again replaces the previous closure.
            ///
            /// The browser hands over contents, not paths:
            /// [`FileEntry::path`](naui_core::FileEntry::path) is `None`, and
            /// [`FileEntry::source`](naui_core::FileEntry::source) is a `blob:` URL that
            /// stays valid until the next drop onto this widget, or until the widget is
            /// dropped. A dropped folder comes with only its name. Drops onto text
            /// fields do not arrive.
            pub fn on_file_drop(&self, f: impl FnMut(&[naui_core::FileEntry]) + 'static) {
                self.0
                    .file_drop
                    .set(&<$t as Widget>::native_element(self), f);
            }

            /// Drops `files` onto this widget the way the user drops files from the
            /// OS (for tests and automation). A `drop` event carrying an empty file
            /// named after each entry is dispatched at its element and bubbles, so it
            /// goes where a real drop goes: this widget's `on_file_drop`, or else the
            /// nearest enclosing widget's, or else the window's. The receiver gets a
            /// `blob:` URL and no path for each, and is called before this returns.
            /// Nothing happens if `files` is empty or nothing takes the drop; a drop
            /// onto a text field arrives nowhere, as a real one does.
            pub fn drop_files(&self, files: &[naui_core::FileEntry]) {
                crate::file_drop::dispatch_drop(&<$t as Widget>::native_element(self), files);
            }

            /// Lets data dragged from the rows of a `List` (`set_row_drag`) or the items
            /// of a `Tree` (`set_item_drag`) of this page be dropped onto this widget.
            ///
            /// `accepts` is asked while the drag is over the widget and decides whether it
            /// can be dropped; `f` runs when it is. Moving the app's own data is up to
            /// `f`: naui moves no rows between widgets. When widgets with this closure are
            /// nested, the innermost one under the pointer that accepts the data takes it.
            /// Setting it again replaces the previous closures. A drop onto a text field
            /// inserts the text of the data instead, and drags from other pages and
            /// applications do not arrive.
            pub fn on_drop(
                &self,
                accepts: impl Fn(&naui_core::DragData) -> bool + 'static,
                f: impl FnMut(&naui_core::DragData) + 'static,
            ) {
                self.0
                    .file_drop
                    .set_data(&<$t as Widget>::native_element(self), accepts, f);
            }

            /// Drops `data` onto this widget the way the user drops rows (for tests and
            /// automation): this widget's `on_drop`, or else the nearest enclosing
            /// widget's that accepts it, is called before this returns. `false` if none
            /// takes it. A drop onto a text field arrives nowhere.
            pub fn drop_data(&self, data: &naui_core::DragData) -> bool {
                crate::file_drop::dispatch_data(&<$t as Widget>::native_element(self), data)
            }

            /// Runs `f` when `shortcut` is pressed while keyboard focus is inside this
            /// widget (on it or on anything it contains). Giving the same shortcut again
            /// replaces the closure.
            ///
            /// The focused widget's `on_key_down` comes first, then the shortcuts of the
            /// widgets around the focus from the inside out, then the window's
            /// `on_key_down` and shortcuts, then the menu bar. A shortcut that fires
            /// takes the key (its default action is prevented), so the focused control
            /// does not get it. Invalid shortcuts never fire.
            pub fn on_shortcut(&self, shortcut: naui_core::Shortcut, f: impl FnMut() + 'static) {
                crate::keys::set_element_shortcut(&<$t as Widget>::native_element(self), shortcut, f);
            }

            /// Removes a shortcut given with [`on_shortcut`](Self::on_shortcut). Nothing
            /// happens if it was not given.
            pub fn remove_shortcut(&self, shortcut: naui_core::Shortcut) {
                crate::keys::remove_element_shortcut(&<$t as Widget>::native_element(self), shortcut);
            }

            /// Creates a weak reference. Capture it when touching this widget from its own
            /// notification closures (capturing a `clone()` creates a cycle and it is never
            /// freed).
            pub fn downgrade(&self) -> naui_core::WeakWidget<Self> {
                let weak = std::rc::Rc::downgrade(&self.0);
                naui_core::WeakWidget::new(move || weak.upgrade().map(Self))
            }
        }
    };
}

pub(crate) use impl_widget;

type SelectCallback = Box<dyn FnMut(usize)>;

/// The handler for the selected index.
///
/// The closure is taken out only while it is being called, so operating on the same
/// widget from inside the notification does not double-borrow the `RefCell`. If
/// `on_select` is called again during the notification, the new closure is kept.
#[derive(Default)]
pub(crate) struct SelectionHandler(RefCell<Option<SelectCallback>>);

impl SelectionHandler {
    pub(crate) fn set(&self, f: impl FnMut(usize) + 'static) {
        *self.0.borrow_mut() = Some(Box::new(f));
    }

    pub(crate) fn emit(&self, index: usize) {
        let Some(mut f) = self.0.borrow_mut().take() else {
            return;
        };
        f(index);
        let mut slot = self.0.borrow_mut();
        if slot.is_none() {
            *slot = Some(f);
        }
    }
}

/// A handler that receives a string.
///
/// The same re-entrancy handling as [`SelectionHandler`], with `&str`.
/// `ValueHandler<T>` cannot receive borrowed values (it would need a lifetime
/// parameter), so this is provided separately.
#[derive(Default)]
pub(crate) struct TextHandler(Slot<dyn FnMut(&str)>);

impl TextHandler {
    pub(crate) fn set(&self, f: impl FnMut(&str) + 'static) {
        *self.0.borrow_mut() = Some(Box::new(f));
    }

    pub(crate) fn emit(&self, text: &str) {
        let Some(mut f) = self.0.borrow_mut().take() else {
            return;
        };
        f(text);
        let mut slot = self.0.borrow_mut();
        if slot.is_none() {
            *slot = Some(f);
        }
    }
}

/// A handler that receives one value.
///
/// For using the same re-entrancy handling as [`SelectionHandler`] with values other
/// than indices (the date picker's `on_change`, for example).
pub(crate) struct ValueHandler<T>(Slot<dyn FnMut(T)>);

impl<T> Default for ValueHandler<T> {
    fn default() -> Self {
        Self(RefCell::new(None))
    }
}

impl<T> ValueHandler<T> {
    pub(crate) fn set(&self, f: impl FnMut(T) + 'static) {
        *self.0.borrow_mut() = Some(Box::new(f));
    }

    /// Whether a closure is set.
    pub(crate) fn is_set(&self) -> bool {
        self.0.borrow().is_some()
    }

    pub(crate) fn emit(&self, value: T) {
        let Some(mut f) = self.0.borrow_mut().take() else {
            return;
        };
        f(value);
        let mut slot = self.0.borrow_mut();
        if slot.is_none() {
            *slot = Some(f);
        }
    }
}

pub(crate) fn create(doc: &Document, tag: &str) -> Result<Element> {
    doc.create_element(tag)
        .map_err(|e| to_error("create the DOM element", e))
}

/// Subscribes to events such as clicks, valid only while the handle is alive.
pub(crate) struct Listener {
    target: web_sys::EventTarget,
    event: &'static str,
    closure: Callback,
    capture: bool,
}

/// The body of a subscription. wasm-bindgen throws if an `FnMut` closure is called
/// again while it is being called (as when `focus()` fires `focusin`
/// synchronously). Things that may be called re-entrantly are held as `Fn`.
enum Callback {
    Mut(Closure<dyn FnMut(web_sys::Event)>),
    Shared(Closure<dyn Fn(web_sys::Event)>),
}

impl Callback {
    fn function(&self) -> &js_sys::Function {
        match self {
            Self::Mut(closure) => closure.as_ref().unchecked_ref(),
            Self::Shared(closure) => closure.as_ref().unchecked_ref(),
        }
    }
}

impl Listener {
    pub(crate) fn attach(
        target: &web_sys::EventTarget,
        event: &'static str,
        mut f: impl FnMut() + 'static,
    ) -> Result<Self> {
        Self::attach_event(target, event, move |_event| f())
    }

    pub(crate) fn attach_event(
        target: &web_sys::EventTarget,
        event: &'static str,
        f: impl FnMut(web_sys::Event) + 'static,
    ) -> Result<Self> {
        let closure = Callback::Mut(Closure::<dyn FnMut(web_sys::Event)>::new(f));
        Self::add(target, event, closure, false)
    }

    /// A subscription that may be called re-entrantly. Even if the same event fires
    /// synchronously from inside it (calling `focus()` inside `focusin`, for example),
    /// the inner call is delivered too.
    pub(crate) fn attach_reentrant(
        target: &web_sys::EventTarget,
        event: &'static str,
        f: impl Fn(web_sys::Event) + 'static,
    ) -> Result<Self> {
        let closure = Callback::Shared(Closure::<dyn Fn(web_sys::Event)>::new(f));
        Self::add(target, event, closure, false)
    }

    /// Subscribes in the capture phase. On the target element, it is called before
    /// regular subscriptions.
    pub(crate) fn attach_capture(
        target: &web_sys::EventTarget,
        event: &'static str,
        f: impl FnMut(web_sys::Event) + 'static,
    ) -> Result<Self> {
        let closure = Callback::Mut(Closure::<dyn FnMut(web_sys::Event)>::new(f));
        Self::add(target, event, closure, true)
    }

    fn add(
        target: &web_sys::EventTarget,
        event: &'static str,
        closure: Callback,
        capture: bool,
    ) -> Result<Self> {
        target
            .add_event_listener_with_callback_and_bool(event, closure.function(), capture)
            .map_err(|e| to_error("subscribe to the event", e))?;
        Ok(Self {
            target: target.clone(),
            event,
            closure,
            capture,
        })
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = self.target.remove_event_listener_with_callback_and_bool(
            self.event,
            self.closure.function(),
            self.capture,
        );
    }
}

// ------------------------------------------------------------------ Label

struct LabelInner {
    element: HtmlElement,
    /// The formatted content being shown. `None` while showing plain text.
    rich: RefCell<Option<RichText>>,
    on_link: LinkHandler,
    /// The click listener that hears about links, attached when first needed. Held
    /// with the handle, since content can be replaced from inside the notification.
    link_listener: RefCell<Option<Listener>>,
    /// `on_file_drop`.
    file_drop: crate::file_drop::FileDrop,
}

/// Text display (`<span>`).
#[derive(Clone)]
pub struct Label(Rc<LabelInner>);
impl_widget!(Label, element);

impl Label {
    pub(crate) fn new(doc: &Document, text: &str) -> Result<Self> {
        let element: HtmlElement = create(doc, "span")?.unchecked_into();
        element.set_text_content(Some(text));
        let this = Self(Rc::new(LabelInner {
            element,
            rich: RefCell::new(None),
            on_link: LinkHandler::default(),
            link_listener: RefCell::new(None),
            file_drop: Default::default(),
        }));
        this.set_wrap(false);
        // 他の 3 環境のラベルと同じく、既定では選べない。
        this.set_selectable(false);
        Ok(this)
    }

    pub fn text(&self) -> String {
        self.0.element.text_content().unwrap_or_default()
    }

    pub fn set_text(&self, text: &str) {
        // 表示中と同じ値なら何もしない。書き直すと編集中のカーソルが動き、
        // 変換中の文字が確定してしまう (render が毎回同じ値を渡すため)。
        // 飾りが付いているときは、文字が同じでも飾りを外す必要がある。
        if self.0.rich.borrow().is_none() && self.text() == text {
            return;
        }
        self.0.rich.borrow_mut().take();
        self.0.element.set_text_content(Some(text));
    }

    /// Shows text that mixes bold, colors and links (`<b>`, `<span>`, `<a>`).
    ///
    /// Setting the content already shown does nothing, so the elements, and with them
    /// the selection and the keyboard focus, survive, and `render` can call it every
    /// time. [`text`](Self::text) returns the text without its formatting, and
    /// [`set_text`](Self::set_text) goes back to plain text.
    pub fn set_rich_text(&self, text: &RichText) {
        if text.is_plain() {
            self.set_text(&text.plain_text());
            return;
        }
        if self.0.rich.borrow().as_ref() == Some(text) {
            return;
        }
        let Some(document) = self.0.element.owner_document() else {
            return;
        };
        if text.has_links() {
            LabelInner::listen_for_links(&self.0);
        }
        self.0.element.set_text_content(None);
        for run in text.runs() {
            if let Err(error) = append_run(&document, &self.0.element, run) {
                web_sys::console::error_1(&error.to_string().into());
            }
        }
        *self.0.rich.borrow_mut() = Some(text.clone());
    }

    /// Called with the `href` when a link in the text is clicked. Calling it again
    /// removes the previous one.
    ///
    /// Answering [`EventResponse::Continue`] then lets the browser follow the link, in
    /// a new tab as with `Link`; [`EventResponse::Handled`] keeps it from being
    /// followed, for links that act inside the app.
    pub fn on_link(&self, f: impl FnMut(&str) -> EventResponse + 'static) {
        self.0.on_link.set(f);
        LabelInner::listen_for_links(&self.0);
    }

    /// Whether the text can be selected and copied. Not selectable by default.
    ///
    /// Use it for text readers will want to copy, such as chat messages or error
    /// details. Unlike a text field, the text cannot be edited.
    ///
    /// All text in a browser is selectable by default, so when it should not be, naui
    /// adds `user-select: none` to match the other platforms.
    pub fn set_selectable(&self, selectable: bool) {
        let style = self.0.element.style();
        if selectable {
            let _ = style.remove_property("user-select");
            let _ = style.remove_property("-webkit-user-select");
        } else {
            let _ = style.set_property("user-select", "none");
            let _ = style.set_property("-webkit-user-select", "none");
        }
    }

    pub fn is_selectable(&self) -> bool {
        // WebKit は接頭辞の無い `user-select` を style に残さないので、両方を見る。
        let style = self.0.element.style();
        ["user-select", "-webkit-user-select"]
            .iter()
            .all(|name| style.get_property_value(name).map_or(true, |v| v != "none"))
    }

    /// Whether long text wraps. Does not wrap by default.
    ///
    /// When not wrapping, it stays on one line and whatever does not fit is cut off
    /// with a trailing ellipsis (…) (`text-overflow: ellipsis`). **A `<span>` wraps by
    /// default**, so this is one place where naui uses CSS to match the other platforms.
    pub fn set_wrap(&self, wrap: bool) {
        let style = self.0.element.style();
        if wrap {
            let _ = style.remove_property("white-space");
            let _ = style.remove_property("overflow");
            let _ = style.remove_property("text-overflow");
        } else {
            let _ = style.set_property("white-space", "nowrap");
            let _ = style.set_property("overflow", "hidden");
            let _ = style.set_property("text-overflow", "ellipsis");
        }
    }

    /// The level of text size and weight. The default is [`TextStyle::Body`].
    ///
    /// **Browsers have no heading levels as such**, so this is one place where naui uses
    /// CSS to match the other platforms (the same treatment as label wrapping).
    /// Sizes are relative `em` values, so they follow the base font size set by the
    /// browser and the user.
    pub fn set_style(&self, style: TextStyle) {
        set_or_clear(&self.0.element, "font-size", style.css_font_size());
        set_or_clear(&self.0.element, "font-weight", style.css_font_weight());
    }

    /// The text color role. The default is [`TextColor::Default`].
    ///
    /// The secondary and accent colors use the CSS system colors (`GrayText` /
    /// `AccentColor`) as is, so they follow the browser and OS settings. There are no
    /// system colors for success, warning and danger, so naui decides just those with
    /// `light-dark()`.
    pub fn set_color(&self, color: TextColor) {
        set_or_clear(&self.0.element, "color", color.css_color());
    }
}

impl LabelInner {
    /// Attaches the listener for clicks on links, once.
    fn listen_for_links(this: &Rc<Self>) {
        if this.link_listener.borrow().is_some() {
            return;
        }
        let weak = Rc::downgrade(this);
        let listener = Listener::attach_event(this.element.as_ref(), "click", move |event| {
            let Some(inner) = weak.upgrade() else {
                return;
            };
            // リンクの中の `<b>` などが当たるので、外側の `<a>` までさかのぼる。
            let anchor = event
                .target()
                .and_then(|target| target.dyn_into::<Element>().ok())
                .and_then(|target| target.closest("a").ok().flatten());
            let Some(anchor) = anchor else {
                return;
            };
            let href = anchor.get_attribute("href").unwrap_or_default();
            if inner.on_link.emit(&href) == EventResponse::Handled || href.is_empty() {
                event.prevent_default();
            }
        });
        *this.link_listener.borrow_mut() = listener.ok();
    }
}

/// Appends the elements of one run. A run without formatting is a bare text node.
fn append_run(document: &Document, parent: &HtmlElement, run: &TextRun) -> Result<()> {
    let mut inner: Element = parent.clone().into();
    if let Some(href) = run.href() {
        let anchor = create(document, "a")?;
        let _ = anchor.set_attribute("href", href);
        let _ = anchor.set_attribute("target", "_blank");
        let _ = anchor.set_attribute("rel", "noopener noreferrer");
        inner = nest(&inner, anchor)?;
    }
    if run.is_bold() {
        inner = nest(&inner, create(document, "b")?)?;
    }
    if let Some(color) = run.text_color().css_color() {
        let span: HtmlElement = create(document, "span")?.unchecked_into();
        let _ = span.style().set_property("color", color);
        inner = nest(&inner, span.into())?;
    }
    inner
        .append_with_str_1(run.text())
        .map_err(|e| to_error("append the text of a run", e))
}

fn nest(parent: &Element, child: Element) -> Result<Element> {
    parent
        .append_child(&child)
        .map_err(|e| to_error("nest the elements of a run", e))?;
    Ok(child)
}

/// Writes a CSS property, or with `None`, removes it to return to the browser's
/// default.
pub(crate) fn set_or_clear(element: &HtmlElement, property: &str, value: Option<&str>) {
    let style = element.style();
    match value {
        Some(value) => {
            let _ = style.set_property(property, value);
        }
        None => {
            let _ = style.remove_property(property);
        }
    }
}

// ----------------------------------------------------------------- Button

struct ButtonInner {
    element: HtmlElement,
    /// The text and the icon before it, drawn again when either changes.
    text: RefCell<String>,
    icon: Cell<Option<naui_core::ToolbarIcon>>,
    listener: RefCell<Option<Listener>>,
    /// `on_file_drop`.
    file_drop: crate::file_drop::FileDrop,
}

/// The attribute that holds the button's role.
const ROLE_ATTR: &str = "data-naui-role";

/// A push button (`<button>`).
#[derive(Clone)]
pub struct Button(Rc<ButtonInner>);
impl_widget!(Button, element);

impl Button {
    pub(crate) fn new(doc: &Document, text: &str) -> Result<Self> {
        let element: HtmlElement = create(doc, "button")?.unchecked_into();
        element.set_text_content(Some(text));
        Ok(Self(Rc::new(ButtonInner {
            element,
            text: RefCell::new(text.to_string()),
            icon: Cell::new(None),
            listener: RefCell::new(None),
            file_drop: Default::default(),
        })))
    }

    pub fn set_text(&self, text: &str) {
        *self.0.text.borrow_mut() = text.to_string();
        self.draw();
    }

    pub fn set_enabled(&self, enabled: bool) {
        set_disabled(&self.0.element, !enabled);
    }

    /// An icon before the text (naui's line drawing, the toolbar's), or `None`.
    /// With an empty text only the icon shows.
    pub fn set_icon(&self, icon: Option<naui_core::ToolbarIcon>) {
        self.0.icon.set(icon);
        self.draw();
    }

    /// Writes the text, with the icon's inline SVG before it.
    fn draw(&self) {
        let element = &self.0.element;
        let text = self.0.text.borrow();
        element.set_text_content(Some(&text));
        let (Some(icon), Some(doc)) = (self.0.icon.get(), element.owner_document()) else {
            return;
        };
        let Ok(svg) = crate::toolbar::icon_svg(&doc, icon) else {
            return;
        };
        let _ = svg.set_attribute(
            "style",
            if text.is_empty() {
                "vertical-align: middle"
            } else {
                "vertical-align: middle; margin-inline-end: 0.4em"
            },
        );
        let _ = element.insert_before(&svg, element.first_child().as_ref());
    }

    /// The button's role. The default is [`ButtonRole::Normal`].
    ///
    /// Browsers have no look for primary or destructive buttons, so **the look does
    /// not change**. naui only writes the role as the `data-naui-role` attribute
    /// (`"primary"` / `"destructive"`), which an app's own CSS can select.
    pub fn set_role(&self, role: ButtonRole) {
        match role.web_attribute() {
            Some(value) => {
                let _ = self.0.element.set_attribute(ROLE_ATTR, value);
            }
            None => {
                let _ = self.0.element.remove_attribute(ROLE_ATTR);
            }
        }
    }

    /// Called on click. Setting it again removes the previous one.
    pub fn on_click(&self, f: impl FnMut() + 'static) {
        let listener = Listener::attach(self.0.element.as_ref(), "click", f).ok();
        *self.0.listener.borrow_mut() = listener;
    }

    /// Clicks it through the same path as a user's click (for tests and
    /// automation). Does nothing while disabled.
    pub fn click(&self) {
        // 無効な `<button>` の `click()` はブラウザが何もしない。
        self.0.element.click();
    }
}

/// Clicks a check box or switch as a user does: flips it and fires `input` and
/// `change`. Does nothing while disabled.
///
/// A browser runs this activation behavior only for an element in the document;
/// outside it, `click()` flips `checked` without firing `change`. Widgets are
/// often clicked before their window is shown (in tests, for example), so the
/// same events are fired here instead.
pub(crate) fn click_check(input: &HtmlInputElement) {
    if input.disabled() {
        return;
    }
    if input.is_connected() {
        input.click();
        return;
    }
    input.set_checked(!input.checked());
    for name in ["input", "change"] {
        if let Ok(event) = web_sys::Event::new(name) {
            let _ = input.dispatch_event(&event);
        }
    }
}

// --------------------------------------------------------------- Checkbox

struct CheckboxInner {
    /// `<label><input type="checkbox"><span>text</span></label>`
    element: HtmlElement,
    input: HtmlInputElement,
    text: HtmlElement,
    listener: RefCell<Option<Listener>>,
    /// `on_file_drop`.
    file_drop: crate::file_drop::FileDrop,
}

/// A check box (`<input type="checkbox">`).
#[derive(Clone)]
pub struct Checkbox(Rc<CheckboxInner>);
impl_widget!(Checkbox, element);

impl Checkbox {
    pub(crate) fn new(doc: &Document, label: &str) -> Result<Self> {
        let element: HtmlElement = create(doc, "label")?.unchecked_into();
        let input: HtmlInputElement = create(doc, "input")?.unchecked_into();
        input.set_type("checkbox");
        let text: HtmlElement = create(doc, "span")?.unchecked_into();
        text.set_text_content(Some(label));
        element
            .append_child(&input)
            .map_err(|e| to_error("build the checkbox", e))?;
        element
            .append_child(&text)
            .map_err(|e| to_error("build the checkbox", e))?;
        // ラベルと四角を横に並べる。
        let style = element.style();
        let _ = style.set_property("display", "inline-flex");
        let _ = style.set_property("align-items", "center");
        let _ = style.set_property("gap", "0.4em");

        Ok(Self(Rc::new(CheckboxInner {
            element,
            input,
            text,
            listener: RefCell::new(None),
            file_drop: Default::default(),
        })))
    }

    pub fn is_checked(&self) -> bool {
        self.0.input.checked()
    }

    pub fn set_checked(&self, checked: bool) {
        self.0.input.set_checked(checked);
    }

    /// The label's color role. The default is [`TextColor::Default`].
    ///
    /// Only the text takes the color, not the box. The colors are those of
    /// [`Label::set_color`].
    pub fn set_color(&self, color: TextColor) {
        set_or_clear(&self.0.text, "color", color.css_color());
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.0.input.set_disabled(!enabled);
    }

    /// Called with the new value when the state changes.
    pub fn on_toggle(&self, mut f: impl FnMut(bool) + 'static) {
        let input = self.0.input.clone();
        let listener = Listener::attach(self.0.input.as_ref(), "change", move || {
            f(input.checked());
        })
        .ok();
        *self.0.listener.borrow_mut() = listener;
    }

    /// Clicks it through the same path as a user's click, flipping it and
    /// notifying `on_toggle` (for tests and automation). Does nothing while
    /// disabled.
    pub fn click(&self) {
        click_check(&self.0.input);
    }
}

// -------------------------------------------------------------- TextInput

struct TextInputInner {
    input: HtmlInputElement,
    on_change: RefCell<Option<Listener>>,
    on_submit: EnterHandler,
    key_down: KeyDown,
    focus: crate::focus::Focus,
    /// `on_file_drop`.
    file_drop: crate::file_drop::FileDrop,
}

/// Single-line text input (`<input type="text">`). The browser handles the IME.
#[derive(Clone)]
pub struct TextInput(Rc<TextInputInner>);
impl_key_down!(TextInput);
crate::focus::impl_focus_change!(TextInput);
impl_widget!(TextInput, input);

impl TextInput {
    pub(crate) fn new(doc: &Document, text: &str) -> Result<Self> {
        let input: HtmlInputElement = create(doc, "input")?.unchecked_into();
        input.set_type("text");
        input.set_value(text);
        Ok(Self(Rc::new(TextInputInner {
            input,
            on_change: RefCell::new(None),
            on_submit: EnterHandler::default(),
            key_down: KeyDown::default(),
            focus: Default::default(),
            file_drop: Default::default(),
        })))
    }

    pub fn text(&self) -> String {
        self.0.input.value()
    }

    pub fn set_text(&self, text: &str) {
        // 表示中と同じ値なら何もしない。書き直すと編集中のカーソルが動き、
        // 変換中の文字が確定してしまう (render が毎回同じ値を渡すため)。
        if self.text() == text {
            return;
        }
        self.0.input.set_value(text);
    }

    pub fn set_placeholder(&self, text: &str) {
        self.0.input.set_placeholder(text);
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.0.input.set_disabled(!enabled);
    }

    /// Called with the current text every time a character is typed.
    pub fn on_change(&self, mut f: impl FnMut(&str) + 'static) {
        let input = self.0.input.clone();
        let listener = Listener::attach(self.0.input.as_ref(), "input", move || {
            f(&input.value());
        })
        .ok();
        *self.0.on_change.borrow_mut() = listener;
    }

    /// Called with the current text when the user confirms with Enter.
    ///
    /// Not called for an Enter pressed while an IME is composing (which confirms the
    /// conversion). Not called while read-only either.
    pub fn on_submit(&self, mut f: impl FnMut(&str) + 'static) {
        self.0.on_submit.set(&self.0.input, move |input| {
            if !input.read_only() {
                f(&input.value());
            }
        });
    }

    /// Replaces the text the way typing does, so `on_change` is called (for tests
    /// and automation). It writes the value and dispatches the `input` event typing fires.
    pub fn enter_text(&self, text: &str) {
        enter_input_text(&self.0.input, text);
    }

    /// Confirms it as Enter does, so `on_submit` is called (for tests and
    /// automation). Does nothing while disabled or read-only.
    pub fn submit(&self) {
        self.0.on_submit.press(&self.0.input);
    }

    /// Whether it is read-only. Editable by default.
    ///
    /// While read-only, the text can still be selected and copied, and it still takes
    /// focus (unlike `set_enabled(false)`, it is not dimmed). Use it for fields that
    /// show logs or generated output.
    pub fn set_read_only(&self, read_only: bool) {
        self.0.input.set_read_only(read_only);
    }

    pub fn is_read_only(&self) -> bool {
        self.0.input.read_only()
    }
}

// ----------------------------------------------------------- PasswordInput

struct PasswordInputInner {
    input: HtmlInputElement,
    on_change: RefCell<Option<Listener>>,
    on_submit: EnterHandler,
    key_down: KeyDown,
    focus: crate::focus::Focus,
    /// `on_file_drop`.
    file_drop: crate::file_drop::FileDrop,
}

/// Password input (`<input type="password">`).
///
/// The API is the same as [`TextInput`]; the only difference is that **typed
/// characters are masked**. A mechanism to temporarily reveal the text is not part
/// of what all the platforms share, so there is none.
#[derive(Clone)]
pub struct PasswordInput(Rc<PasswordInputInner>);
impl_key_down!(PasswordInput);
crate::focus::impl_focus_change!(PasswordInput);
impl_widget!(PasswordInput, input);

impl PasswordInput {
    pub(crate) fn new(doc: &Document) -> Result<Self> {
        let input: HtmlInputElement = create(doc, "input")?.unchecked_into();
        input.set_type("password");
        Ok(Self(Rc::new(PasswordInputInner {
            input,
            on_change: RefCell::new(None),
            on_submit: EnterHandler::default(),
            key_down: KeyDown::default(),
            focus: Default::default(),
            file_drop: Default::default(),
        })))
    }

    /// The text currently entered.
    pub fn text(&self) -> String {
        self.0.input.value()
    }

    /// Replaces the text. `on_change` is not called.
    pub fn set_text(&self, text: &str) {
        // 表示中と同じ値なら何もしない。書き直すと編集中のカーソルが動き、
        // 変換中の文字が確定してしまう (render が毎回同じ値を渡すため)。
        if self.text() == text {
            return;
        }
        self.0.input.set_value(text);
    }

    pub fn set_placeholder(&self, text: &str) {
        self.0.input.set_placeholder(text);
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.0.input.set_disabled(!enabled);
    }

    /// Called with the current text every time a character is typed.
    pub fn on_change(&self, mut f: impl FnMut(&str) + 'static) {
        let input = self.0.input.clone();
        let listener = Listener::attach(self.0.input.as_ref(), "input", move || {
            f(&input.value());
        })
        .ok();
        *self.0.on_change.borrow_mut() = listener;
    }

    /// Called with the current text when the user confirms with Enter.
    pub fn on_submit(&self, mut f: impl FnMut(&str) + 'static) {
        self.0
            .on_submit
            .set(&self.0.input, move |input| f(&input.value()));
    }

    /// Replaces the text the way typing does, so `on_change` is called (for tests
    /// and automation). It writes the value and dispatches the `input` event typing fires.
    pub fn enter_text(&self, text: &str) {
        enter_input_text(&self.0.input, text);
    }

    /// Confirms it as Enter does, so `on_submit` is called (for tests and
    /// automation). Does nothing while disabled.
    pub fn submit(&self) {
        self.0.on_submit.press(&self.0.input);
    }
}

// ------------------------------------------------------------- SearchInput

struct SearchInputInner {
    input: HtmlInputElement,
    on_change: RefCell<Option<Listener>>,
    on_search: EnterHandler,
    key_down: KeyDown,
    focus: crate::focus::Focus,
    /// `on_file_drop`.
    file_drop: crate::file_drop::FileDrop,
}

/// A search field (`<input type="search">`).
///
/// The magnifying glass and the clear button (✕) are shown by the browser (whether
/// they appear depends on the browser; naui builds no visuals).
#[derive(Clone)]
pub struct SearchInput(Rc<SearchInputInner>);
impl_key_down!(SearchInput);
crate::focus::impl_focus_change!(SearchInput);
impl_widget!(SearchInput, input);

impl SearchInput {
    pub(crate) fn new(doc: &Document) -> Result<Self> {
        let input: HtmlInputElement = create(doc, "input")?.unchecked_into();
        input.set_type("search");
        Ok(Self(Rc::new(SearchInputInner {
            input,
            on_change: RefCell::new(None),
            on_search: EnterHandler::default(),
            key_down: KeyDown::default(),
            focus: Default::default(),
            file_drop: Default::default(),
        })))
    }

    /// The text currently entered.
    pub fn text(&self) -> String {
        self.0.input.value()
    }

    /// Replaces the text. `on_change` is not called.
    pub fn set_text(&self, text: &str) {
        // 表示中と同じ値なら何もしない。書き直すと編集中のカーソルが動き、
        // 変換中の文字が確定してしまう (render が毎回同じ値を渡すため)。
        if self.text() == text {
            return;
        }
        self.0.input.set_value(text);
    }

    pub fn set_placeholder(&self, text: &str) {
        self.0.input.set_placeholder(text);
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.0.input.set_disabled(!enabled);
    }

    /// Called with the current text every time a character is typed.
    pub fn on_change(&self, mut f: impl FnMut(&str) + 'static) {
        let input = self.0.input.clone();
        let listener = Listener::attach(self.0.input.as_ref(), "input", move || {
            f(&input.value());
        })
        .ok();
        *self.0.on_change.borrow_mut() = listener;
    }

    /// Called with the current text when the user confirms with Enter.
    ///
    /// Some browsers do not support the `search` event, so it is picked up from key
    /// presses. **An Enter during composition does not count** (the IME is merely
    /// confirming a conversion, not the search).
    pub fn on_search(&self, mut f: impl FnMut(&str) + 'static) {
        self.0
            .on_search
            .set(&self.0.input, move |input| f(&input.value()));
    }

    /// Replaces the text the way typing does, so `on_change` is called (for tests
    /// and automation). It writes the value and dispatches the `input` event typing fires.
    pub fn enter_text(&self, text: &str) {
        enter_input_text(&self.0.input, text);
    }

    /// Confirms it as Enter does, so `on_search` is called (for tests and
    /// automation). Does nothing while disabled.
    pub fn search(&self) {
        self.0.on_search.press(&self.0.input);
    }
}

/// The app's closure for Enter in a single-line field, and the key listener that
/// calls it. `submit` and `search` call the same closure as Enter does.
#[derive(Default)]
pub(crate) struct EnterHandler {
    f: EnterSlot,
    listener: RefCell<Option<Listener>>,
}

/// The slot for the closure called on Enter. May be empty.
type EnterSlot = Rc<RefCell<Option<Box<dyn FnMut(&HtmlInputElement)>>>>;

impl EnterHandler {
    /// Replaces the closure, listening for Enter on `input` from the first call.
    pub(crate) fn set(&self, input: &HtmlInputElement, f: impl FnMut(&HtmlInputElement) + 'static) {
        *self.f.borrow_mut() = Some(Box::new(f));
        if self.listener.borrow().is_none() {
            let slot = self.f.clone();
            *self.listener.borrow_mut() = on_enter(input, move |input| Self::call(&slot, input));
        }
    }

    /// Calls the closure as Enter does, for `submit` and `search` (tests and
    /// automation). No key event is dispatched, so `on_key_down` is not called.
    /// Does nothing while `input` is disabled.
    pub(crate) fn press(&self, input: &HtmlInputElement) {
        if !input.disabled() {
            Self::call(&self.f, input);
        }
    }

    /// Takes the closure out for the call, so that setting it again from inside
    /// does not double-borrow.
    fn call(slot: &EnterSlot, input: &HtmlInputElement) {
        let Some(mut f) = slot.borrow_mut().take() else {
            return;
        };
        f(input);
        let mut slot = slot.borrow_mut();
        if slot.is_none() {
            *slot = Some(f);
        }
    }
}

/// Replaces the value of an `<input>` the way typing does, for `enter_text` (tests
/// and automation): the value is written and an `input` event is dispatched, the
/// event typed text fires, so `on_change` is called before this returns. Does
/// nothing while it is disabled or read-only.
///
/// The event is not trusted (`isTrusted` is false) and no key event comes before
/// it, so `on_key_down` is not called. A browser sanitizes the value as it does for
/// typing: an `<input type="number">` keeps only a valid number.
pub(crate) fn enter_input_text(input: &HtmlInputElement, text: &str) {
    if input.disabled() || input.read_only() {
        return;
    }
    input.set_value(text);
    dispatch_input(input.as_ref(), text);
}

/// Dispatches the `input` event typing fires, after the value was replaced.
pub(crate) fn dispatch_input(target: &web_sys::EventTarget, text: &str) {
    let init = web_sys::InputEventInit::new();
    init.set_bubbles(true);
    init.set_input_type("insertText");
    init.set_data(Some(text));
    if let Ok(event) = web_sys::InputEvent::new_with_event_init_dict("input", &init) {
        let _ = target.dispatch_event(&event);
    }
}

/// Calls `f` when Enter is pressed in a single-line field.
///
/// `<input>` has no event that reports only confirmation (`change` also fires when
/// leaving the field), so it is picked up from key presses. **An Enter during
/// composition does not count** ([`is_submit_key`](crate::keys::is_submit_key)).
/// Keys for which `on_key_down` returned `Handled` are stopped in the capture phase
/// and never reach here.
pub(crate) fn on_enter(
    input: &HtmlInputElement,
    mut f: impl FnMut(&HtmlInputElement) + 'static,
) -> Option<Listener> {
    let target = input.clone();
    Listener::attach_event(input.as_ref(), "keydown", move |event| {
        let Some(key) = event.dyn_ref::<KeyboardEvent>() else {
            return;
        };
        if crate::keys::is_submit_key(key) {
            f(&target);
        }
    })
    .ok()
}

// --------------------------------------------------------------- TextArea

struct TextAreaInner {
    element: HtmlTextAreaElement,
    on_change: RefCell<Option<Listener>>,
    key_down: KeyDown,
    focus: crate::focus::Focus,
    /// `on_file_drop`.
    file_drop: crate::file_drop::FileDrop,
}

/// Multi-line text input (`<textarea>`). The browser handles the IME.
#[derive(Clone)]
pub struct TextArea(Rc<TextAreaInner>);
impl_key_down!(TextArea);
crate::focus::impl_focus_change!(TextArea);
impl_widget!(TextArea, element);

impl TextArea {
    pub(crate) fn new(doc: &Document, text: &str) -> Result<Self> {
        let element: HtmlTextAreaElement = create(doc, "textarea")?.unchecked_into();
        element.set_value(text);
        Ok(Self(Rc::new(TextAreaInner {
            element,
            on_change: RefCell::new(None),
            key_down: KeyDown::default(),
            focus: Default::default(),
            file_drop: Default::default(),
        })))
    }

    /// The current text. Newlines are included as is.
    pub fn text(&self) -> String {
        self.0.element.value()
    }

    /// Replaces the text. `on_change` is not called.
    pub fn set_text(&self, text: &str) {
        // 表示中と同じ値なら何もしない。書き直すと編集中のカーソルが動き、
        // 変換中の文字が確定してしまう (render が毎回同じ値を渡すため)。
        // <textarea> の value は改行を \n にそろえて返すので、渡された側も
        // そろえてから比べる。そうしないと \r\n を含む文字列は毎回違う値に見える。
        if self.text() == text.replace("\r\n", "\n").replace('\r', "\n") {
            return;
        }
        self.0.element.set_value(text);
    }

    /// Text shown faintly when nothing has been entered.
    pub fn set_placeholder(&self, text: &str) {
        self.0.element.set_placeholder(text);
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.0.element.set_disabled(!enabled);
    }

    /// Called with the current text every time a character is typed.
    ///
    /// Also called for newlines. Not called for `set_text`.
    pub fn on_change(&self, mut f: impl FnMut(&str) + 'static) {
        let element = self.0.element.clone();
        let listener = Listener::attach(self.0.element.as_ref(), "input", move || {
            f(&element.value());
        })
        .ok();
        *self.0.on_change.borrow_mut() = listener;
    }

    /// Replaces the text the way typing does: the value is written and an `input`
    /// event is dispatched, so `on_change` is called before this returns (for tests
    /// and automation). Does nothing while disabled or read-only. See
    /// `enter_input_text`.
    pub fn enter_text(&self, text: &str) {
        let element = &self.0.element;
        if element.disabled() || element.read_only() {
            return;
        }
        element.set_value(text);
        dispatch_input(element.as_ref(), text);
    }

    /// Whether it is read-only. Editable by default.
    ///
    /// While read-only, the text can still be selected and copied, and it still takes
    /// focus (unlike `set_enabled(false)`, it is not dimmed). Use it for fields that
    /// show logs or generated output.
    pub fn set_read_only(&self, read_only: bool) {
        self.0.element.set_read_only(read_only);
    }

    pub fn is_read_only(&self) -> bool {
        self.0.element.read_only()
    }
}

// ----------------------------------------------------------------- Slider

struct SliderInner {
    input: HtmlInputElement,
    listener: RefCell<Option<Listener>>,
    min: f64,
    max: f64,
    /// `on_file_drop`.
    file_drop: crate::file_drop::FileDrop,
}

/// A slider (`<input type="range">`).
#[derive(Clone)]
pub struct Slider(Rc<SliderInner>);
impl_widget!(Slider, input);

impl Slider {
    pub(crate) fn new(doc: &Document, min: f64, max: f64) -> Result<Self> {
        let input: HtmlInputElement = create(doc, "input")?.unchecked_into();
        input.set_type("range");
        input.set_min(&min.to_string());
        input.set_max(&max.to_string());
        // 既定の step は 1 なので、連続値を扱えるように細かくする。
        input.set_step(&((max - min) / 1000.0).to_string());
        input.set_value(&min.to_string());
        Ok(Self(Rc::new(SliderInner {
            input,
            listener: RefCell::new(None),
            min,
            max,
            file_drop: Default::default(),
        })))
    }

    pub fn value(&self) -> f64 {
        self.0.input.value_as_number()
    }

    pub fn set_value(&self, value: f64) {
        self.0
            .input
            .set_value(&value.clamp(self.0.min, self.0.max).to_string());
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.0.input.set_disabled(!enabled);
    }

    /// Called with the value every time the knob moves.
    pub fn on_change(&self, mut f: impl FnMut(f64) + 'static) {
        let input = self.0.input.clone();
        let listener = Listener::attach(self.0.input.as_ref(), "input", move || {
            f(input.value_as_number());
        })
        .ok();
        *self.0.listener.borrow_mut() = listener;
    }
}

// ------------------------------------------------------------ ProgressBar

struct ProgressInner {
    element: HtmlProgressElement,
    /// The value that was set. While indeterminate the `value` attribute is removed, so
    /// it is kept separately.
    value: Cell<f64>,
    indeterminate: Cell<bool>,
    /// `on_file_drop`.
    file_drop: crate::file_drop::FileDrop,
}

/// A progress bar (`<progress>`).
#[derive(Clone)]
pub struct ProgressBar(Rc<ProgressInner>);
impl_widget!(ProgressBar, element);

impl ProgressBar {
    pub(crate) fn new(doc: &Document) -> Result<Self> {
        let element: HtmlProgressElement = create(doc, "progress")?.unchecked_into();
        element.set_max(1.0);
        element.set_value(0.0);
        Ok(Self(Rc::new(ProgressInner {
            element,
            value: Cell::new(0.0),
            indeterminate: Cell::new(false),
            file_drop: Default::default(),
        })))
    }

    /// 0.0..=1.0.
    pub fn set_value(&self, value: f64) {
        let value = value.clamp(0.0, 1.0);
        self.0.value.set(value);
        if !self.0.indeterminate.get() {
            self.0.element.set_value(value);
        }
    }

    pub fn value(&self) -> f64 {
        self.0.value.get()
    }

    /// Whether to show work whose progress is unknown (indeterminate progress).
    ///
    /// While `true`, motion shows "working" instead of a value. Turning it off returns
    /// to showing the value set with [`set_value`](Self::set_value) (the value is
    /// remembered).
    ///
    /// `<progress>` shows as indeterminate when it has no `value` attribute.
    pub fn set_indeterminate(&self, indeterminate: bool) {
        self.0.indeterminate.set(indeterminate);
        if indeterminate {
            let _ = self.0.element.remove_attribute("value");
        } else {
            self.0.element.set_value(self.0.value.get());
        }
    }

    pub fn is_indeterminate(&self) -> bool {
        self.0.indeterminate.get()
    }
}

// ---------------------------------------------------------------- Spinner

struct SpinnerInner {
    element: HtmlProgressElement,
    spinning: Cell<bool>,
    /// `on_file_drop`.
    file_drop: crate::file_drop::FileDrop,
}

/// A spinning indicator. The DOM has no spinner, so it is an indeterminate
/// `<progress>` (a bar).
#[derive(Clone)]
pub struct Spinner(Rc<SpinnerInner>);
impl_widget!(Spinner, element);

impl Spinner {
    pub(crate) fn new(doc: &Document) -> Result<Self> {
        // `value` 属性を持たない `<progress>` は不確定の表示になる。
        let element: HtmlProgressElement = create(doc, "progress")?.unchecked_into();
        Ok(Self(Rc::new(SpinnerInner {
            element,
            spinning: Cell::new(true),
            file_drop: Default::default(),
        })))
    }

    /// Whether it spins. Spins from creation.
    ///
    /// While stopped it is not drawn but keeps its space (`visibility: hidden`). Use
    /// `set_visible(false)` to give the space up as well.
    pub fn set_spinning(&self, spinning: bool) {
        self.0.spinning.set(spinning);
        let style = self.0.element.style();
        let _ = if spinning {
            style.remove_property("visibility").map(drop)
        } else {
            style.set_property("visibility", "hidden")
        };
    }

    pub fn is_spinning(&self) -> bool {
        self.0.spinning.get()
    }
}

// ------------------------------------------------------------------ Stack

struct StackInner {
    element: HtmlElement,
    /// The orientation the children are laid out in now.
    orientation: Cell<Orientation>,
    children: RefCell<Vec<Box<dyn Widget>>>,
    /// `on_file_drop`.
    file_drop: crate::file_drop::FileDrop,
    /// The orientation the app gave and the breakpoint, which decide `orientation`.
    arrangement: Cell<StackArrangement>,
    /// Whether [`WidthWatch`] watches this stack (from its first breakpoint on).
    watched: Cell<bool>,
}

impl WidthWatcher for StackInner {
    fn check_width(self: Rc<Self>) -> bool {
        Stack(self).check_width()
    }
}

impl Drop for StackInner {
    fn drop(&mut self) {
        if self.watched.get() {
            WidthWatch::forget(&self.element);
        }
    }
}

/// The handler passed to `ResizeObserver`.
type ObserverCallback = Closure<dyn FnMut(js_sys::Array)>;

/// A widget that rearranges itself by its width, watched by [`WidthWatch`].
pub(crate) trait WidthWatcher {
    /// Called after layout and before paint, with the widget's new size. Returns
    /// whether the widget rearranged itself.
    fn check_width(self: Rc<Self>) -> bool;
}

/// One `ResizeObserver` for every widget that rearranges itself by its width
/// (stacks with a breakpoint, `AdaptivePanes`).
///
/// A stack that switches inside the observer's callback resizes more than itself:
/// its height changes, a parent with an `Auto` height follows, and in a row the
/// siblings sharing the leftover width get another width. The browser reports an
/// observed element that changed at the depth just delivered or above it as a loop
/// ("ResizeObserver loop completed with undelivered notifications"), so after a
/// switch every widget stops being watched until the next frame. Watching again
/// reports each widget once, which catches up with any change in between before
/// that frame is painted.
pub(crate) struct WidthWatch {
    observer: web_sys::ResizeObserver,
    _callback: ObserverCallback,
    watched: Vec<(web_sys::Element, Weak<dyn WidthWatcher>)>,
    /// Watching stopped after a switch, until the next frame.
    paused: bool,
}

thread_local! {
    static WIDTH_WATCH: RefCell<Option<WidthWatch>> = const { RefCell::new(None) };
}

impl WidthWatch {
    /// Starts watching `element`, telling `watcher` its new widths.
    pub(crate) fn watch(element: &web_sys::Element, watcher: Weak<dyn WidthWatcher>) {
        WIDTH_WATCH.with(|cell| {
            let mut watch = cell.borrow_mut();
            if watch.is_none() {
                let callback = ObserverCallback::new(Self::resized);
                let Ok(observer) = web_sys::ResizeObserver::new(callback.as_ref().unchecked_ref())
                else {
                    return;
                };
                *watch = Some(Self {
                    observer,
                    _callback: callback,
                    watched: Vec::new(),
                    paused: false,
                });
            }
            let Some(watch) = watch.as_mut() else {
                return;
            };
            if !watch.paused {
                observe_border_box(&watch.observer, element);
            }
            watch.watched.push((element.clone(), watcher));
        });
    }

    pub(crate) fn forget(element: &web_sys::Element) {
        let _ = WIDTH_WATCH.try_with(|cell| {
            // 借りられている間は外せない。消えた分は付け直すときに除く。
            let Ok(mut watch) = cell.try_borrow_mut() else {
                return;
            };
            let Some(watch) = watch.as_mut() else {
                return;
            };
            watch.watched.retain(|(watched, _)| watched != element);
            if !watch.paused {
                watch.observer.unobserve(element);
            }
        });
    }

    /// Called after layout and before paint.
    fn resized(entries: js_sys::Array) {
        let watchers: Vec<Rc<dyn WidthWatcher>> = WIDTH_WATCH.with(|cell| {
            let watch = cell.borrow();
            let Some(watch) = watch.as_ref() else {
                return Vec::new();
            };
            entries
                .iter()
                .filter_map(|entry| {
                    let target = entry
                        .unchecked_into::<web_sys::ResizeObserverEntry>()
                        .target();
                    let (_, watcher) = watch
                        .watched
                        .iter()
                        .find(|(element, _)| *element == target)?;
                    watcher.upgrade()
                })
                .collect()
        });
        let mut switched = false;
        for watcher in watchers {
            switched |= watcher.check_width();
        }
        if switched {
            Self::pause();
        }
    }

    /// Stops watching every widget until the next frame.
    fn pause() {
        let paused = WIDTH_WATCH.with(|cell| {
            let mut watch = cell.borrow_mut();
            let Some(watch) = watch.as_mut() else {
                return false;
            };
            if !watch.paused {
                watch.observer.disconnect();
                watch.paused = true;
            }
            true
        });
        if !paused {
            return;
        }
        let resume = Closure::once_into_js(Self::resume);
        let requested =
            web_sys::window().map(|window| window.request_animation_frame(resume.unchecked_ref()));
        if !matches!(requested, Some(Ok(_))) {
            Self::resume();
        }
    }

    fn resume() {
        WIDTH_WATCH.with(|cell| {
            let mut watch = cell.borrow_mut();
            let Some(watch) = watch.as_mut() else {
                return;
            };
            if !watch.paused {
                return;
            }
            watch.paused = false;
            watch
                .watched
                .retain(|(_, watcher)| watcher.strong_count() > 0);
            for (element, _) in &watch.watched {
                observe_border_box(&watch.observer, element);
            }
        });
    }
}

/// Watches `element`'s border box, the box the breakpoint is measured on. The
/// default content box would miss a change of padding alone.
fn observe_border_box(observer: &web_sys::ResizeObserver, element: &web_sys::Element) {
    let options = web_sys::ResizeObserverOptions::new();
    options.set_box(web_sys::ResizeObserverBoxOptions::BorderBox);
    observer.observe_with_options(element, &options);
}

/// A container that lays out its children vertically / horizontally (a Flexbox
/// `<div>`).
#[derive(Clone)]
pub struct Stack(Rc<StackInner>);
impl_widget!(Stack, element);

impl Stack {
    pub(crate) fn new(doc: &Document, orientation: Orientation) -> Result<Self> {
        let element: HtmlElement = create(doc, "div")?.unchecked_into();
        let style = element.style();
        let _ = style.set_property("display", "flex");
        let _ = style.set_property("align-items", "center");
        let this = Self(Rc::new(StackInner {
            element,
            orientation: Cell::new(orientation),
            children: RefCell::new(Vec::new()),
            file_drop: Default::default(),
            arrangement: Cell::new(StackArrangement::new(orientation)),
            watched: Cell::new(false),
        }));
        this.apply_direction();
        Ok(this)
    }

    /// Switches between laying out vertically and horizontally (`flex-direction`).
    ///
    /// The children stay in the element. Their `flex-grow` and `align-self` are
    /// rewritten for the new main axis, the same as when they are put into a `Stack`.
    ///
    /// With a [`set_breakpoint`](Self::set_breakpoint), this is the orientation used
    /// below the breakpoint's width.
    pub fn set_orientation(&self, orientation: Orientation) {
        let mut arrangement = self.0.arrangement.get();
        arrangement.set_base(orientation);
        self.0.arrangement.set(arrangement);
        self.arrange(arrangement.orientation());
    }

    /// The orientation given at creation or with
    /// [`set_orientation`](Self::set_orientation).
    pub fn orientation(&self) -> Orientation {
        self.0.arrangement.get().base()
    }

    /// Declares the width from which the children are laid out in another
    /// orientation. `None` removes it.
    ///
    /// A CSS container query would switch `flex-direction` without script, but it
    /// needs a wrapping element (a query styles only what is inside the container),
    /// and `container-type: inline-size` stops the container from taking its width
    /// from its content: in an `Auto` grid column or a horizontal stack it would
    /// shrink to nothing. The children's `flex-grow` and `align-self`, which depend on
    /// the direction, are inline styles too. So naui watches the element's width with
    /// a `ResizeObserver` and switches before the page is painted at that width.
    pub fn set_breakpoint(&self, breakpoint: Option<Breakpoint>) {
        let mut arrangement = self.0.arrangement.get();
        arrangement.resized(self.outer_width());
        arrangement.set_breakpoint(breakpoint);
        self.0.arrangement.set(arrangement);
        if breakpoint.is_some() && !self.0.watched.replace(true) {
            let weak: Weak<StackInner> = Rc::downgrade(&self.0);
            WidthWatch::watch(&self.0.element, weak);
        }
        self.arrange(arrangement.orientation());
    }

    pub fn breakpoint(&self) -> Option<Breakpoint> {
        self.0.arrangement.get().breakpoint()
    }

    /// The orientation the children are laid out in now.
    pub fn current_orientation(&self) -> Orientation {
        self.0.orientation.get()
    }

    /// The element's width including its padding. 0 while it is not laid out.
    fn outer_width(&self) -> f64 {
        self.0.element.get_bounding_client_rect().width()
    }

    /// Called by [`WidthWatch`], after layout and before paint. If the width crossed
    /// the breakpoint, switches right away, so the page is painted in the new
    /// orientation. Returns whether it switched.
    fn check_width(&self) -> bool {
        let mut arrangement = self.0.arrangement.get();
        let changed = arrangement.resized(self.outer_width());
        self.0.arrangement.set(arrangement);
        if changed {
            self.arrange(arrangement.orientation());
        }
        changed
    }

    /// Lays the children out in `orientation`.
    fn arrange(&self, orientation: Orientation) {
        if self.0.orientation.replace(orientation) == orientation {
            return;
        }
        self.apply_direction();
        let parent = self.parent_layout();
        for element in self.placed_children() {
            crate::layout::layout_for_parent(&element, parent);
        }
    }

    /// The elements of the children still directly in this stack. A child added to
    /// another container without being removed from this one moved there, and is left
    /// alone (see [`crate::handover`]).
    fn placed_children(&self) -> Vec<Element> {
        self.0
            .children
            .borrow()
            .iter()
            .map(|child| child.native_element())
            .filter(|element| crate::handover::is_placed_in(element, &self.0.element))
            .collect()
    }

    /// Forgets the record of `element`, for a child added again: one that moved to
    /// another container and is coming back, or one moved within this stack.
    fn forget(children: &mut Vec<Box<dyn Widget>>, element: &Element) {
        children.retain(|child| child.native_element() != *element);
    }

    fn apply_direction(&self) {
        let direction = if self.0.orientation.get().is_vertical() {
            "column"
        } else {
            "row"
        };
        let _ = self
            .0
            .element
            .style()
            .set_property("flex-direction", direction);
        crate::layout::mark_parent(&self.0.element, self.parent_layout());
    }

    fn parent_layout(&self) -> crate::layout::ParentLayout {
        crate::layout::ParentLayout::Flex(self.0.orientation.get())
    }

    pub fn set_spacing(&self, spacing: f64) {
        let _ = self
            .0
            .element
            .style()
            .set_property("gap", &format!("{spacing}px"));
    }

    pub fn set_padding(&self, padding: Padding) {
        apply_padding(&self.0.element, padding);
    }

    pub fn set_align(&self, align: Align) {
        let value = match align {
            Align::Start => "flex-start",
            Align::Center => "center",
            Align::End => "flex-end",
            Align::Fill => "stretch",
        };
        let _ = self.0.element.style().set_property("align-items", value);
    }

    /// Appends a child at the end.
    ///
    /// If the child specifies [`naui_core::Length::Fill`], `flex-grow` is added for the
    /// main axis, or `align-self: stretch` for the cross axis, here.
    pub fn append(&self, child: &dyn Widget) {
        let element = child.native_element();
        if self.0.element.append_child(&element).is_ok() {
            crate::layout::apply_child_layout(&element, self.parent_layout());
            let mut children = self.0.children.borrow_mut();
            Self::forget(&mut children, &element);
            children.push(child.boxed_clone());
        }
    }

    /// Inserts a child at the given position. If `index` is at least the current
    /// count, it is appended at the end.
    pub fn insert(&self, index: usize, child: &dyn Widget) {
        let element = child.native_element();
        let mut children = self.0.children.borrow_mut();
        let mut index = index.min(children.len());
        // 同じ子が記録に残っていれば (外さずに入れ直した子)、その分を詰めて数える。
        if let Some(old) = children
            .iter()
            .position(|child| child.native_element() == element)
        {
            if old < index {
                index -= 1;
            }
            children.remove(old);
        }
        // 前に置く相手は、まだこの中にいる子から選ぶ。外さずにほかへ移った子の
        // 前には入れられない。
        let anchor = children[index..]
            .iter()
            .map(|next| next.native_element())
            .find(|next| crate::handover::is_placed_in(next, &self.0.element));
        let inserted = self.0.element.insert_before(&element, anchor.as_deref());
        if inserted.is_ok() {
            crate::layout::apply_child_layout(&element, self.parent_layout());
            children.insert(index, child.boxed_clone());
        }
    }

    /// Removes the child at the given position. Does nothing if out of range.
    pub fn remove(&self, index: usize) {
        let mut children = self.0.children.borrow_mut();
        if index >= children.len() {
            return;
        }
        let child = children.remove(index);
        let _ = self.0.element.remove_child(&child.native_element());
    }

    /// Removes every child.
    pub fn clear(&self) {
        for child in std::mem::take(&mut *self.0.children.borrow_mut()) {
            let _ = self.0.element.remove_child(&child.native_element());
        }
    }

    pub fn len(&self) -> usize {
        self.0.children.borrow().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

pub(crate) fn set_disabled(element: &HtmlElement, disabled: bool) {
    if disabled {
        let _ = element.set_attribute("disabled", "");
    } else {
        element.remove_attribute("disabled").ok();
    }
}

/// Writes `padding` as CSS padding, `start` and `end` on the inline start and end,
/// so that they are mirrored with the rest of a right-to-left layout (`dir`).
pub(crate) fn apply_padding(element: &HtmlElement, padding: Padding) {
    let style = element.style();
    let _ = style.set_property(
        "padding-block",
        &format!("{}px {}px", padding.top, padding.bottom),
    );
    let _ = style.set_property(
        "padding-inline",
        &format!("{}px {}px", padding.start, padding.end),
    );
}
