//! Handles wrapping real WinUI 3 (Fluent 2) controls.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use naui_core::{
    Align, Breakpoint, ButtonRole, EventResponse, LinkHandler, Orientation, Padding, Result,
    RichText, StackArrangement, TextColor, TextRun, TextStyle,
};
use naui_winui3::Microsoft::UI::Dispatching::{
    DispatcherQueue, DispatcherQueueHandler, DispatcherQueueTimer,
};
use naui_winui3::Microsoft::UI::Xaml::Controls::{
    Button as XamlButton, CheckBox as XamlCheckBox, Control, Grid, PasswordBox, ProgressRing,
    ScrollBarVisibility, ScrollViewer, Slider as XamlSlider, TextBlock, TextBox,
};
use naui_winui3::Microsoft::UI::Xaml::Documents::{
    Hyperlink, HyperlinkClickEventArgs, Inline, Run,
};
use naui_winui3::Microsoft::UI::Xaml::Markup::XamlReader;
use naui_winui3::Microsoft::UI::Xaml::{
    Application, DependencyPropertyChangedEventHandler, FrameworkElement, ResourceDictionary,
    RoutedEventHandler, SizeChangedEventHandler, Style, TextWrapping, Thickness, UIElement,
};
use windows::Foundation::{EventHandler, PropertyValue, TypedEventHandler};
use windows_core::{IInspectable, Interface, HSTRING};

use crate::to_error;
use crate::ui_thread::{TextHandler, UiThreadCell};

/// The common interface implemented by naui's widgets.
pub trait Widget: 'static {
    /// The corresponding WinUI 3 element. Public as a backend-specific escape hatch.
    fn native_element(&self) -> UIElement;

    #[doc(hidden)]
    fn boxed_clone(&self) -> Box<dyn Widget>;
}

macro_rules! impl_widget {
    ($t:ty, $field:ident) => {
        impl Widget for $t {
            fn native_element(&self) -> UIElement {
                self.0
                    .$field
                    .cast::<UIElement>()
                    .expect("a WinUI control is a UIElement")
            }
            fn boxed_clone(&self) -> Box<dyn Widget> {
                Box::new(self.clone())
            }
        }

        impl Drop for $t {
            fn drop(&mut self) {
                if std::rc::Rc::strong_count(&self.0) != 1 {
                    return;
                }
                let element = <$t as Widget>::native_element(self);
                crate::layout::clear_layout_state(&element);
            }
        }

        impl $t {
            /// Sets the size. Each call replaces the previous setting.
            ///
            /// The actual size is decided by WinUI's layout pass, so what you pass here is only
            /// settings such as `Width` / `MinWidth`.
            pub fn set_sizing(&self, sizing: naui_core::Sizing) {
                let element = <$t as Widget>::native_element(self);
                crate::layout::apply_sizing(&element, sizing);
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
            /// the first thing inside that can. `false` before it is shown, while hidden, or
            /// while disabled.
            pub fn request_focus(&self) -> bool {
                crate::interaction::request_focus(&<$t as Widget>::native_element(self))
            }

            /// The description shown when the pointer hovers over it (`ToolTipService`).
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

            /// Called with the files dropped onto this widget from Explorer or another
            /// app.
            ///
            /// When widgets with this closure are nested, the innermost one under the
            /// pointer takes the drop, and the window's
            /// [`on_file_drop`](crate::Window::on_file_drop) gets only drops no widget
            /// takes. Text fields (`TextBox`) handle drags themselves, so drops onto them
            /// do not arrive. The closure is called after the files have been read, a
            /// moment after the drop. Setting it again replaces the previous closure.
            pub fn on_file_drop(&self, f: impl FnMut(&[naui_core::FileEntry]) + 'static) {
                crate::file_drop::set_widget_handler(&<$t as Widget>::native_element(self), f);
            }

            /// Drops `files` onto this widget as the user drops files from Explorer, for
            /// tests and automation. It goes where a real drop onto it would: this
            /// widget's `on_file_drop`, or else the nearest enclosing widget's, or else
            /// its window's. Unlike a real drop, the closure is called on the spot with
            /// `files` as given. Nothing happens if `files` is empty or nothing takes
            /// them.
            pub fn drop_files(&self, files: &[naui_core::FileEntry]) {
                crate::file_drop::drop_on(&<$t as Widget>::native_element(self), files);
            }

            /// Lets data dragged from the rows of a `List` (`set_row_drag`) or the items
            /// of a `Tree` (`set_item_drag`) of this app be dropped onto this widget.
            ///
            /// `accepts` is asked while the drag is over the widget and decides whether
            /// it can be dropped; `f` runs when it is, right after the drop. Moving the
            /// app's own data is up to `f`: naui moves no rows between widgets. When
            /// widgets with this closure are nested, the innermost one under the pointer
            /// that accepts the data takes it. Setting it again replaces the previous
            /// closures. A drop onto a text field inserts the text of the data instead,
            /// and drags from other apps do not arrive.
            pub fn on_drop(
                &self,
                accepts: impl Fn(&naui_core::DragData) -> bool + 'static,
                f: impl FnMut(&naui_core::DragData) + 'static,
            ) {
                crate::drag::set_handler(&<$t as Widget>::native_element(self), accepts, f);
            }

            /// Drops `data` onto this widget the way the user drops rows (for tests and
            /// automation): this widget's `on_drop`, or else the nearest enclosing
            /// widget's that accepts it, is called before this returns. `false` if none
            /// takes it. A drop onto a text field arrives nowhere.
            pub fn drop_data(&self, data: &naui_core::DragData) -> bool {
                crate::drag::drop_data(&<$t as Widget>::native_element(self), data)
            }

            /// Runs `f` when `shortcut` is pressed while keyboard focus is inside this
            /// widget (on it or on anything it contains). Giving the same shortcut again
            /// replaces the closure.
            ///
            /// The focused widget's `on_key_down` comes first, then the shortcuts of the
            /// widgets around the focus from the inside out, then the window's
            /// `on_key_down` and shortcuts, then the menu bar. A shortcut that fires
            /// takes the key, so the focused control does not get it. Invalid shortcuts
            /// never fire.
            pub fn on_shortcut(&self, shortcut: naui_core::Shortcut, f: impl FnMut() + 'static) {
                crate::keys::set_widget_shortcut(
                    &<$t as Widget>::native_element(self),
                    shortcut,
                    f,
                );
            }

            /// Removes a shortcut given with [`on_shortcut`](Self::on_shortcut). Nothing
            /// happens if it was not given.
            pub fn remove_shortcut(&self, shortcut: naui_core::Shortcut) {
                crate::keys::remove_widget_shortcut(
                    &<$t as Widget>::native_element(self),
                    shortcut,
                );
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

/// The handler notified when the selection changes.
///
/// The callback is taken out of the cell once while it is being called. This keeps
/// borrows from conflicting on re-entry when the callback operates on the same
/// widget, and if `on_select` is called again to replace the callback, the new one
/// is not overwritten.
type SelectCallback = Box<dyn FnMut(usize)>;

#[derive(Clone)]
pub(crate) struct SelectHandler(std::sync::Arc<UiThreadCell<Option<SelectCallback>>>);

impl SelectHandler {
    pub(crate) fn new() -> Self {
        Self(std::sync::Arc::new(UiThreadCell::new(None)))
    }

    pub(crate) fn set(&self, f: impl FnMut(usize) + 'static) {
        self.0.with_mut(|slot| *slot = Some(Box::new(f)));
    }

    pub(crate) fn is_set(&self) -> bool {
        self.0.try_with_mut(|slot| slot.is_some()).unwrap_or(false)
    }

    pub(crate) fn emit(&self, index: usize) {
        let Some(Some(mut f)) = self.0.try_with_mut(|slot| slot.take()) else {
            return;
        };
        f(index);
        let _ = self.0.try_with_mut(|slot| {
            if slot.is_none() {
                *slot = Some(f);
            }
        });
    }
}

// ------------------------------------------------------------------ Label

struct LabelInner {
    native: TextBlock,
    /// The level and role currently applied. Remembered so that a `Style` holding both
    /// can be rebuilt even when only one of them changes.
    style: Cell<TextStyle>,
    color: Cell<TextColor>,
    /// Whether the text is dimmed as disabled (the color role is then not used).
    disabled: Cell<bool>,
    /// The formatted content being shown. `None` while showing plain text.
    rich: RefCell<Option<RichText>>,
    on_link: LinkHandler,
}

/// Text display (TextBlock).
#[derive(Clone)]
pub struct Label(Rc<LabelInner>);
impl_widget!(Label, native);

/// The base of a label.
///
/// The ellipsis (`TextTrimming`) is set in XAML. It is a setting that applies only
/// when not wrapping, so it need not be switched at runtime (what is switched is
/// `TextWrapping`).
const LABEL_XAML: &str = r##"<TextBlock
    xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"
    TextTrimming="CharacterEllipsis"/>"##;

impl Label {
    pub(crate) fn new(text: &str) -> Result<Self> {
        let native = match XamlReader::Load(&HSTRING::from(LABEL_XAML))
            .and_then(|element| element.cast::<TextBlock>())
        {
            Ok(native) => native,
            Err(error) => {
                eprintln!("naui-windows: failed to create the label (continuing without an ellipsis): {error}");
                TextBlock::new().map_err(|e| to_error("create the TextBlock", e))?
            }
        };
        native
            .SetText(&HSTRING::from(text))
            .map_err(|e| to_error("set the TextBlock text", e))?;
        let this = Self(Rc::new(LabelInner {
            native,
            style: Cell::new(TextStyle::default()),
            color: Cell::new(TextColor::default()),
            disabled: Cell::new(false),
            rich: RefCell::new(None),
            on_link: LinkHandler::default(),
        }));
        this.set_wrap(false);
        Ok(this)
    }

    /// Whether the text can be selected and copied. Not selectable by default.
    ///
    /// Use it for text readers will want to copy, such as chat messages or error
    /// details. Unlike a text field, the text cannot be edited.
    pub fn set_selectable(&self, selectable: bool) {
        let _ = self.0.native.SetIsTextSelectionEnabled(selectable);
    }

    pub fn is_selectable(&self) -> bool {
        self.0.native.IsTextSelectionEnabled().unwrap_or(false)
    }

    /// Whether long text wraps. Does not wrap by default.
    ///
    /// When not wrapping, it stays on one line and whatever does not fit is cut off
    /// with a trailing ellipsis (…) (`TextTrimming="CharacterEllipsis"`).
    pub fn set_wrap(&self, wrap: bool) {
        let _ = self.0.native.SetTextWrapping(if wrap {
            TextWrapping::Wrap
        } else {
            TextWrapping::NoWrap
        });
    }

    pub fn text(&self) -> String {
        if let Some(rich) = self.0.rich.borrow().as_ref() {
            return rich.plain_text();
        }
        self.0
            .native
            .Text()
            .map(|s| s.to_string())
            .unwrap_or_default()
    }

    pub fn set_text(&self, text: &str) {
        // 表示中と同じ値なら何もしない。書き直すと編集中のカーソルが動き、
        // 変換中の文字が確定してしまう (render が毎回同じ値を渡すため)。
        // 飾りが付いているときは、文字が同じでも飾りを外す必要がある。
        if self.0.rich.borrow().is_none() && self.text() == text {
            return;
        }
        self.0.rich.borrow_mut().take();
        // `Text` を書くと `Inlines` は入れ替わる。
        let _ = self.0.native.SetText(&HSTRING::from(text));
    }

    /// Shows text that mixes bold, colors and links (`TextBlock.Inlines`).
    ///
    /// Setting the content already shown does nothing, so the selection and the
    /// keyboard focus survive, and `render` can call it every time.
    /// [`text`](Self::text) returns the text without its formatting, and
    /// [`set_text`](Self::set_text) goes back to plain text.
    ///
    /// A run's color is set as a `{ThemeResource}`, so it follows when the window's
    /// `RequestedTheme` is switched, as with [`set_color`](Self::set_color).
    pub fn set_rich_text(&self, text: &RichText) {
        if text.is_plain() {
            self.set_text(&text.plain_text());
            return;
        }
        if self.0.rich.borrow().as_ref() == Some(text) {
            return;
        }
        if let Err(error) = LabelInner::write_inlines(&self.0, text) {
            // 飾りを諦めても、文字は見せる。
            eprintln!("naui-windows: could not format the label text: {error}");
            self.set_text(&text.plain_text());
            return;
        }
        *self.0.rich.borrow_mut() = Some(text.clone());
    }

    /// Called with the `href` when a link in the text is clicked. Calling it again
    /// removes the previous one.
    ///
    /// Answering [`EventResponse::Continue`] then opens the `href` with the default
    /// handler; [`EventResponse::Handled`] keeps it from being opened, for links that
    /// act inside the app.
    pub fn on_link(&self, f: impl FnMut(&str) -> EventResponse + 'static) {
        self.0.on_link.set(f);
    }

    /// The level of text size and weight. The default is [`TextStyle::Body`].
    ///
    /// The `Style`s of WinUI 3's type ramp (`TitleTextBlockStyle` and so on) are applied
    /// as they are. The Fluent theme decides the point size and weight.
    pub fn set_style(&self, style: TextStyle) {
        self.0.style.set(style);
        self.apply_text_style();
    }

    /// The text color role. The default is [`TextColor::Default`].
    ///
    /// The color is set as a `{ThemeResource}`, so it follows when the window's
    /// `RequestedTheme` is switched (colors written directly into `Foreground` do not
    /// follow the switch).
    pub fn set_color(&self, color: TextColor) {
        self.0.color.set(color);
        self.apply_text_style();
    }

    /// Dims the text as disabled (the theme's disabled text color), whatever the color
    /// role is. Used for the rows of a list that cannot be selected.
    pub(crate) fn set_disabled(&self, disabled: bool) {
        self.0.disabled.set(disabled);
        self.apply_text_style();
    }

    /// Applies the level and role together as a single `Style`.
    ///
    /// An element can have only one `Style`, so a `Style` holding just the color
    /// `Setter` is layered on top of the type ramp's `Style` (`BasedOn`). If either
    /// cannot be obtained, nothing is done (the previous look continues).
    fn apply_text_style(&self) {
        let style = match self.0.disabled.get() {
            true => label_disabled_style(self.0.style.get()),
            false => label_style(self.0.style.get(), self.0.color.get()),
        };
        let Some(style) = style else {
            eprintln!("naui-windows: could not find the label style");
            return;
        };
        let _ = self.0.native.SetStyle(&style);
    }
}

impl LabelInner {
    /// Replaces the `TextBlock`'s `Inlines` with the runs.
    fn write_inlines(this: &Rc<Self>, text: &RichText) -> Result<()> {
        // 途中で失敗しても表示中の中身を壊さないよう、先に全部作る。
        let inlines = text
            .runs()
            .iter()
            .map(|run| rich_inline(this, run))
            .collect::<Result<Vec<_>>>()?;
        let target = this
            .native
            .Inlines()
            .map_err(|e| to_error("get the TextBlock inlines", e))?;
        target
            .Clear()
            .map_err(|e| to_error("clear the TextBlock inlines", e))?;
        for inline in &inlines {
            target
                .Append(inline)
                .map_err(|e| to_error("append a TextBlock inline", e))?;
        }
        Ok(())
    }
}

/// The inline for one run: a `Run`, inside a `Hyperlink` if it is a link.
fn rich_inline(this: &Rc<LabelInner>, run: &TextRun) -> Result<Inline> {
    let text = rich_run(run)?;
    let Some(href) = run.href() else {
        return text
            .cast()
            .map_err(|e| to_error("use a Run as an inline", e));
    };
    let link = Hyperlink::new().map_err(|e| to_error("create the Hyperlink", e))?;
    link.Inlines()
        .and_then(|inlines| inlines.Append(&text))
        .map_err(|e| to_error("put the Run into the Hyperlink", e))?;
    // `NavigateUri` を入れると、`Handled` と答えても WinUI が開いてしまう。
    // 開くのは押下の通知で決める。
    let inner = UiThreadCell::new(Rc::downgrade(this));
    let href = href.to_string();
    let handler = TypedEventHandler::<Hyperlink, HyperlinkClickEventArgs>::new(move |_, _| {
        inner.with_mut(|inner| {
            let Some(inner) = inner.upgrade() else {
                return;
            };
            if inner.on_link.emit(&href) == EventResponse::Continue && !href.is_empty() {
                if let Err(error) = crate::open_url(&href) {
                    eprintln!("naui-windows: could not open the link: {error}");
                }
            }
        });
        Ok(())
    });
    link.Click(&handler)
        .map_err(|e| to_error("listen to the Hyperlink", e))?;
    link.cast()
        .map_err(|e| to_error("use a Hyperlink as an inline", e))
}

/// The `Run` holding a run's text, bold and color.
///
/// The bold and the color are written in XAML: only there can a color be a
/// `{ThemeResource}`, which is what makes it follow the theme.
fn rich_run(run: &TextRun) -> Result<Run> {
    let mut attributes = String::new();
    if run.is_bold() {
        attributes.push_str(r#" FontWeight="Bold""#);
    }
    if let Some(key) = run.text_color().xaml_brush_key() {
        attributes.push_str(&format!(r#" Foreground="{{ThemeResource {key}}}""#));
    }
    let native = if attributes.is_empty() {
        Run::new().map_err(|e| to_error("create the Run", e))?
    } else {
        let xaml = format!(
            r#"<Run xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"{attributes}/>"#
        );
        XamlReader::Load(&HSTRING::from(xaml))
            .and_then(|element| element.cast::<Run>())
            .map_err(|e| to_error("create the formatted Run", e))?
    };
    native
        .SetText(&HSTRING::from(run.text()))
        .map_err(|e| to_error("set the Run text", e))?;
    Ok(native)
}

/// The base of the `Style` holding the color `Setter`. `{brush}` is replaced with
/// the theme resource's name.
///
/// `x:Key` must be the same string as [`LABEL_COLOR_STYLE_KEY`].
const LABEL_COLOR_STYLE_XAML: &str = r##"<ResourceDictionary
    xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"
    xmlns:x="http://schemas.microsoft.com/winfx/2006/xaml">
    <Style x:Key="NauiLabelColorStyle" TargetType="TextBlock">
        <Setter Property="Foreground" Value="{ThemeResource {brush}}"/>
    </Style>
</ResourceDictionary>"##;

const LABEL_COLOR_STYLE_KEY: &str = "NauiLabelColorStyle";

/// The `Style` for the level and role. `None` if it cannot be obtained.
///
/// Exposed so that the same look can be applied even where naui's `Label` cannot be
/// used (such as table cells, which decide text alignment directly).
pub(crate) fn label_style(style: TextStyle, color: TextColor) -> Option<Style> {
    ramp_with_brush(style, color.xaml_brush_key())
}

/// The `Style` of a disabled label: the type ramp of `style`, with the theme's disabled
/// text color on top.
fn label_disabled_style(style: TextStyle) -> Option<Style> {
    ramp_with_brush(style, Some("TextFillColorDisabledBrush"))
}

/// The type ramp's `Style` for `style`, with a color `Style` for `brush_key` layered on
/// top (`BasedOn`). Without a brush key, the type ramp's `Style` as it is.
fn ramp_with_brush(style: TextStyle, brush_key: Option<&str>) -> Option<Style> {
    let ramp = app_resource(style.xaml_style_key())?.cast::<Style>().ok()?;
    let Some(brush_key) = brush_key else {
        return Some(ramp);
    };
    let tinted = label_color_style(brush_key)?;
    tinted.SetBasedOn(&ramp).ok()?;
    Some(tinted)
}

/// Creates a `Style` that decides only the text color.
///
/// Once applied, a `Style` is sealed and cannot be changed, so it is recreated on
/// every application.
fn label_color_style(brush_key: &str) -> Option<Style> {
    let xaml = LABEL_COLOR_STYLE_XAML.replace("{brush}", brush_key);
    let dictionary = XamlReader::Load(&HSTRING::from(xaml))
        .and_then(|element| element.cast::<ResourceDictionary>())
        .ok()?;
    PropertyValue::CreateString(&HSTRING::from(LABEL_COLOR_STYLE_KEY))
        .and_then(|key| dictionary.Lookup(&key))
        .and_then(|value| value.cast::<Style>())
        .ok()
}

/// Writes the text of a check box, a radio button, a switch or a heading in a color
/// role.
///
/// The `Style` holds only the color, so the font stays the control's. Without a role,
/// or while `control` is disabled, there is no `Style` and the text takes the color
/// the control's template gives it. A control inside a disabled one (an `Expander`) is
/// disabled too, so call it again on every [`on_enabled_change`].
pub(crate) fn apply_control_text_color(
    control: &impl Interface,
    text: &TextBlock,
    color: TextColor,
) {
    let enabled = control
        .cast::<Control>()
        .and_then(|control| control.IsEnabled())
        .unwrap_or(true);
    let style = color
        .xaml_brush_key()
        .filter(|_| enabled)
        .and_then(label_color_style);
    let _ = text.SetStyle(style.as_ref());
}

/// Calls `apply` whenever `control` becomes enabled or disabled, by its own setting or
/// by that of a control around it.
pub(crate) fn on_enabled_change<T: 'static>(
    control: &impl Interface,
    target: &Rc<T>,
    apply: fn(&T),
) -> Result<()> {
    let target = UiThreadCell::new(Rc::downgrade(target));
    let handler = DependencyPropertyChangedEventHandler::new(move |_sender, _args| {
        if let Some(target) = target.try_with_mut(|weak| weak.upgrade()).flatten() {
            apply(&target);
        }
        Ok(())
    });
    control
        .cast::<Control>()
        .and_then(|control| control.IsEnabledChanged(&handler))
        .map(|_| ())
        .map_err(|e| to_error("subscribe to the enabled state", e))
}

/// Looks up one entry in the app's resource dictionary. Fluent's type ramp and
/// theme resources are there via `XamlControlsResources`.
fn app_resource(key: &str) -> Option<IInspectable> {
    let resources = Application::Current()
        .and_then(|app| app.Resources())
        .ok()?;
    PropertyValue::CreateString(&HSTRING::from(key))
        .and_then(|key| resources.Lookup(&key))
        .ok()
}

// ----------------------------------------------------------------- Button

struct ButtonInner {
    native: XamlButton,
    label: TextBlock,
    /// The icon and the label in a row, while there is an icon.
    row: RefCell<Option<naui_winui3::Microsoft::UI::Xaml::Controls::StackPanel>>,
    /// The token of the registered event. Removed when reattaching.
    token: RefCell<Option<i64>>,
}

/// A push button (Button).
#[derive(Clone)]
pub struct Button(Rc<ButtonInner>);
impl_widget!(Button, native);

impl Button {
    pub(crate) fn new(text: &str) -> Result<Self> {
        let native = XamlButton::new().map_err(|e| to_error("create the Button", e))?;
        let label = TextBlock::new().map_err(|e| to_error("create the Button label", e))?;
        label
            .SetText(&HSTRING::from(text))
            .map_err(|e| to_error("set the Button label", e))?;
        native
            .SetContent(&label)
            .map_err(|e| to_error("set the Button content", e))?;
        Ok(Self(Rc::new(ButtonInner {
            native,
            label,
            row: RefCell::new(None),
            token: RefCell::new(None),
        })))
    }

    pub fn set_text(&self, text: &str) {
        let _ = self.0.label.SetText(&HSTRING::from(text));
        self.show_label();
    }

    /// A Segoe Fluent Icons glyph (`FontIcon`) before the text, or `None`. With
    /// an empty text only the icon shows.
    pub fn set_icon(&self, icon: Option<naui_core::ToolbarIcon>) {
        use naui_winui3::Microsoft::UI::Xaml::Controls::{
            Orientation as XamlOrientation, StackPanel,
        };
        let native = &self.0.native;
        // 文字は一度に一つの親にしか置けないので、先に今の親から外す。
        if let Some(row) = self.0.row.borrow_mut().take() {
            if let Ok(children) = row.Children() {
                let _ = children.Clear();
            }
        }
        let _ = native.SetContent(None::<&IInspectable>);
        let Some(icon) = icon else {
            let _ = native.SetContent(&self.0.label);
            self.show_label();
            return;
        };
        let row = (|| -> windows_core::Result<StackPanel> {
            let row = StackPanel::new()?;
            row.SetOrientation(XamlOrientation::Horizontal)?;
            row.SetSpacing(6.0)?;
            let glyph = crate::toolbar::icon_glyph(icon)?;
            glyph.SetFontSize(16.0)?;
            let children = row.Children()?;
            children.Append(&glyph)?;
            children.Append(&self.0.label)?;
            Ok(row)
        })();
        match row {
            Ok(row) => {
                let _ = native.SetContent(&row);
                *self.0.row.borrow_mut() = Some(row);
            }
            Err(_) => {
                let _ = native.SetContent(&self.0.label);
            }
        }
        self.show_label();
    }

    /// The label takes no room when it is empty beside an icon.
    fn show_label(&self) {
        use naui_winui3::Microsoft::UI::Xaml::Visibility;
        let empty = self
            .0
            .label
            .Text()
            .map(|text| text.is_empty())
            .unwrap_or(false);
        let hidden = empty && self.0.row.borrow().is_some();
        let _ = self.0.label.SetVisibility(if hidden {
            Visibility::Collapsed
        } else {
            Visibility::Visible
        });
    }

    pub fn set_enabled(&self, enabled: bool) {
        let _ = self.0.native.SetIsEnabled(enabled);
    }

    /// The button's role. The default is [`ButtonRole::Normal`].
    ///
    /// `Primary` gets `AccentButtonStyle` from the theme resources. WinUI has no style
    /// for destructive actions, so `Destructive` looks like an ordinary button
    /// (the `Style` is cleared, the same as `Normal`).
    pub fn set_role(&self, role: ButtonRole) {
        let style = role
            .xaml_style_key()
            .and_then(app_resource)
            .and_then(|style| style.cast::<Style>().ok());
        if role.xaml_style_key().is_some() && style.is_none() {
            eprintln!("naui-windows: could not find the button style");
            return;
        }
        let _ = self.0.native.SetStyle(style.as_ref());
    }

    /// Called on click. Setting it again removes the previous one.
    pub fn on_click(&self, f: impl FnMut() + 'static) {
        if let Some(token) = self.0.token.borrow_mut().take() {
            let _ = self.0.native.RemoveClick(token);
        }
        let f = UiThreadCell::new(f);
        let handler = RoutedEventHandler::new(move |_sender, _args| {
            f.with_mut(|f| f());
            Ok(())
        });
        if let Ok(token) = self.0.native.Click(&handler) {
            *self.0.token.borrow_mut() = Some(token);
        }
    }

    /// Clicks it through the same path as a user's click (UI Automation's Invoke
    /// pattern, so WinUI itself raises `Click`), for tests and automation. Does
    /// nothing while disabled.
    pub fn click(&self) {
        if self.0.native.IsEnabled().unwrap_or(false) {
            if let Ok(element) = self.0.native.cast::<UIElement>() {
                let _ = crate::automation::invoke(&element);
            }
        }
    }
}

// --------------------------------------------------------------- Checkbox

struct CheckboxInner {
    native: XamlCheckBox,
    label: TextBlock,
    color: Cell<TextColor>,
    tokens: RefCell<Vec<(bool, i64)>>,
    /// Set during `set_checked`. `Checked` / `Unchecked` also fire when `IsChecked`
    /// is rewritten from code.
    silent: Cell<bool>,
}

impl CheckboxInner {
    fn apply_color(&self) {
        apply_control_text_color(&self.native, &self.label, self.color.get());
    }
}

/// A check box (CheckBox).
#[derive(Clone)]
pub struct Checkbox(Rc<CheckboxInner>);
impl_widget!(Checkbox, native);

impl Checkbox {
    pub(crate) fn new(label: &str) -> Result<Self> {
        let native = XamlCheckBox::new().map_err(|e| to_error("create the CheckBox", e))?;
        let text = TextBlock::new().map_err(|e| to_error("create the CheckBox label", e))?;
        text.SetText(&HSTRING::from(label))
            .map_err(|e| to_error("set the CheckBox label", e))?;
        native
            .SetContent(&text)
            .map_err(|e| to_error("set the CheckBox content", e))?;
        native
            .SetIsChecked(&bool_ref(false)?)
            .map_err(|e| to_error("initialize the CheckBox", e))?;
        let this = Self(Rc::new(CheckboxInner {
            native,
            label: text,
            color: Cell::new(TextColor::default()),
            tokens: RefCell::new(Vec::new()),
            silent: Cell::new(false),
        }));
        on_enabled_change(&this.0.native, &this.0, CheckboxInner::apply_color)?;
        Ok(this)
    }

    pub fn is_checked(&self) -> bool {
        self.0
            .native
            .IsChecked()
            .and_then(|r| r.Value())
            .unwrap_or(false)
    }

    /// Changes the state from code. `on_toggle` is not called.
    pub fn set_checked(&self, checked: bool) {
        self.0.silent.set(true);
        let _ = self.0.native.SetIsChecked(bool_ref(checked).ok().as_ref());
        self.0.silent.set(false);
    }

    pub fn set_enabled(&self, enabled: bool) {
        let _ = self.0.native.SetIsEnabled(enabled);
        self.0.apply_color();
    }

    /// The label's color role. The default is [`TextColor::Default`].
    ///
    /// Only the text takes the color, not the box. While disabled, the text has the
    /// disabled look.
    pub fn set_color(&self, color: TextColor) {
        self.0.color.set(color);
        self.0.apply_color();
    }

    /// Called with the new value every time the user toggles it.
    pub fn on_toggle(&self, f: impl FnMut(bool) + 'static) {
        for (checked, token) in self.0.tokens.borrow_mut().drain(..) {
            let _ = if checked {
                self.0.native.RemoveChecked(token)
            } else {
                self.0.native.RemoveUnchecked(token)
            };
        }
        let f = std::sync::Arc::new(UiThreadCell::new(f));
        let target = std::sync::Arc::new(UiThreadCell::new(Rc::downgrade(&self.0)));
        let mut tokens = Vec::new();
        for checked in [true, false] {
            let f = f.clone();
            let target = target.clone();
            let handler = RoutedEventHandler::new(move |_sender, _args| {
                let silent = target
                    .try_with_mut(|weak| weak.upgrade().is_some_and(|inner| inner.silent.get()))
                    .unwrap_or(false);
                if !silent {
                    f.with_mut(|f| f(checked));
                }
                Ok(())
            });
            let registered = if checked {
                self.0.native.Checked(&handler)
            } else {
                self.0.native.Unchecked(&handler)
            };
            if let Ok(token) = registered {
                tokens.push((checked, token));
            }
        }
        *self.0.tokens.borrow_mut() = tokens;
    }

    /// Clicks it through the same path as a user's click (UI Automation's Toggle
    /// pattern), flipping it and notifying `on_toggle`, for tests and automation.
    /// Does nothing while disabled.
    pub fn click(&self) {
        if self.0.native.IsEnabled().unwrap_or(false) {
            if let Ok(element) = self.0.native.cast::<UIElement>() {
                let _ = crate::automation::toggle(&element);
            }
        }
    }
}

// -------------------------------------------------------------- TextInput

struct TextInputInner {
    native: TextBox,
    token: RefCell<Option<i64>>,
    change: ChangeHandler,
    on_submit: TextHandler,
    /// The `on_focus_change` handler.
    focus: crate::focus::Focus,
}

/// Single-line text input (TextBox). Windows handles the IME.
#[derive(Clone)]
pub struct TextInput(Rc<TextInputInner>);
crate::keys::impl_key_down!(TextInput);
crate::focus::impl_focus_change!(TextInput);
impl_widget!(TextInput, native);

impl TextInput {
    pub(crate) fn new(text: &str) -> Result<Self> {
        let native = TextBox::new().map_err(|e| to_error("create the TextBox", e))?;
        native
            .SetText(&HSTRING::from(text))
            .map_err(|e| to_error("set the TextBox text", e))?;
        let inner = Rc::new(TextInputInner {
            native,
            token: RefCell::new(None),
            change: ChangeHandler::new(),
            on_submit: TextHandler::new(),
            focus: Default::default(),
        });
        let element: UIElement = inner
            .native
            .cast()
            .map_err(|e| to_error("get the TextBox element", e))?;
        let weak = Rc::downgrade(&inner);
        crate::keys::on_enter(&element, move || {
            if let Some(inner) = weak.upgrade() {
                TextInput(inner).confirm();
            }
        })
        .map_err(|e| to_error("subscribe to Enter on the TextBox", e))?;
        Ok(Self(inner))
    }

    /// What Enter does: notifies `on_submit`, unless read-only.
    fn confirm(&self) {
        // 読み取り専用の間は書き換えられないので、確定もしない。
        if self.0.native.IsReadOnly().unwrap_or(false) {
            return;
        }
        let text = self.0.native.Text().unwrap_or_default().to_string();
        self.0.on_submit.emit(&text);
    }

    /// Replaces the text the way typing does, so `on_change` is called with it once,
    /// before this returns (for tests and automation). It writes the text without
    /// going through UI Automation, the same on every window. Does nothing while
    /// disabled or read-only.
    pub fn enter_text(&self, text: &str) {
        enter_text_box(&self.0.native, &self.0.change, text, text);
    }

    /// Confirms it as Enter does, so `on_submit` is called (for tests and
    /// automation). No key event is sent: it runs naui's handling of Enter.
    /// Does nothing while disabled or read-only.
    pub fn submit(&self) {
        if self.0.native.IsEnabled().unwrap_or(false) {
            self.confirm();
        }
    }

    pub fn text(&self) -> String {
        self.0
            .native
            .Text()
            .map(|s| s.to_string())
            .unwrap_or_default()
    }

    pub fn set_text(&self, text: &str) {
        // 表示中と同じ値なら何もしない。書き直すと編集中のカーソルが動き、
        // 変換中の文字が確定してしまう (render が毎回同じ値を渡すため)。
        if self.text() == text {
            return;
        }
        let _ = self.0.native.SetText(&HSTRING::from(text));
    }

    pub fn set_placeholder(&self, text: &str) {
        let _ = self.0.native.SetPlaceholderText(&HSTRING::from(text));
    }

    pub fn set_enabled(&self, enabled: bool) {
        let _ = self.0.native.SetIsEnabled(enabled);
    }

    /// Called with the current text every time a character is typed.
    pub fn on_change(&self, f: impl FnMut(&str) + 'static) {
        self.0.change.set(f);
        if self.0.token.borrow().is_none() {
            let token = subscribe_text_changed(&self.0.native, &self.0.change, |text| text);
            *self.0.token.borrow_mut() = token;
        }
    }

    /// Called with the current text when the user confirms with Enter.
    ///
    /// Not called for an Enter pressed while an IME is composing (which confirms the
    /// conversion). Not called while read-only either.
    pub fn on_submit(&self, f: impl FnMut(&str) + 'static) {
        self.0.on_submit.set(f);
    }

    /// Whether it is read-only. Editable by default.
    ///
    /// While read-only, the text can still be selected and copied, and it still takes
    /// focus (unlike `set_enabled(false)`, it is not dimmed). Use it for fields that
    /// show logs or generated output.
    pub fn set_read_only(&self, read_only: bool) {
        let _ = self.0.native.SetIsReadOnly(read_only);
    }

    pub fn is_read_only(&self) -> bool {
        self.0.native.IsReadOnly().unwrap_or(false)
    }
}

/// Replaces a `TextBox`'s text the way typing does, for `enter_text` (tests and
/// automation). Does nothing while it is disabled or read-only.
///
/// It writes `Text` and notifies `change` with `notified` right away, the same on
/// every window, drawn or not. It does not go through UI Automation: from inside
/// the process, the `TextBox`'s peer (`TextBoxAutomationPeer`) hands out no Value
/// pattern even once the window is drawn (`GetPattern` returns empty for every
/// pattern; only UI Automation clients in other processes see one). The
/// `TextChanged` WinUI raises later for the written text is not notified again.
pub(crate) fn enter_text_box(native: &TextBox, change: &ChangeHandler, text: &str, notified: &str) {
    if !is_typable(native) {
        return;
    }
    let _ = native.SetText(&HSTRING::from(text));
    change.emit_typed(notified);
}

/// Whether a user could type into the `TextBox` (enabled and not read-only).
pub(crate) fn is_typable(native: &TextBox) -> bool {
    native.IsEnabled().unwrap_or(false) && !native.IsReadOnly().unwrap_or(true)
}

/// The app's `on_change` for a field whose native change event naui subscribes to.
///
/// It also remembers the text `enter_text` notified for itself, so that the native
/// events that follow for it are not notified twice.
#[derive(Clone)]
pub(crate) struct ChangeHandler {
    handler: TextHandler,
    echo: std::sync::Arc<UiThreadCell<Option<String>>>,
}

impl ChangeHandler {
    pub(crate) fn new() -> Self {
        Self {
            handler: TextHandler::new(),
            echo: std::sync::Arc::new(UiThreadCell::new(None)),
        }
    }

    pub(crate) fn set(&self, f: impl FnMut(&str) + 'static) {
        self.handler.set(f);
    }

    /// The native control changed: notifies, unless it is the text `enter_text`
    /// has already notified.
    ///
    /// The native event comes later and reads the text as it is then, so after
    /// `enter_text` twice in a row both events read the second text. That text is
    /// therefore kept until a different one arrives, rather than for one event.
    pub(crate) fn native_changed(&self, text: &str) {
        let echoed = self
            .echo
            .try_with_mut(|echo| {
                if echo.as_deref() == Some(text) {
                    true
                } else {
                    *echo = None;
                    false
                }
            })
            .unwrap_or(false);
        if echoed {
            return;
        }
        self.handler.emit(text);
    }

    /// Notifies text `enter_text` wrote without the native event.
    pub(crate) fn emit_typed(&self, text: &str) {
        let _ = self
            .echo
            .try_with_mut(|echo| *echo = Some(text.to_string()));
        self.handler.emit(text);
    }
}

/// Subscribes `change` to the `TextBox`'s `TextChanged`, with the text read through
/// `read` (to unify newlines). The token, or `None` if it could not subscribe.
fn subscribe_text_changed(
    native: &TextBox,
    change: &ChangeHandler,
    read: fn(String) -> String,
) -> Option<i64> {
    use naui_winui3::Microsoft::UI::Xaml::Controls::TextChangedEventHandler;
    let change = change.clone();
    let state = UiThreadCell::new(native.clone());
    let handler = TextChangedEventHandler::new(move |_sender, _args| {
        let text = state.with_mut(|native| read(native.Text().unwrap_or_default().to_string()));
        change.native_changed(&text);
        Ok(())
    });
    native.TextChanged(&handler).ok()
}

// ----------------------------------------------------------- PasswordInput

struct PasswordInputInner {
    native: PasswordBox,
    token: RefCell<Option<i64>>,
    change: ChangeHandler,
    on_submit: TextHandler,
    /// The `on_focus_change` handler.
    focus: crate::focus::Focus,
}

/// Password input (PasswordBox).
///
/// The API is the same as [`TextInput`]; the only difference is that **typed
/// characters are masked**. WinUI 3 has a button that temporarily reveals the text
/// (`IsPasswordRevealButtonEnabled`), but it is not shown because it is not part of
/// what all the platforms share.
#[derive(Clone)]
pub struct PasswordInput(Rc<PasswordInputInner>);
crate::keys::impl_key_down!(PasswordInput);
crate::focus::impl_focus_change!(PasswordInput);
impl_widget!(PasswordInput, native);

impl PasswordInput {
    pub(crate) fn new() -> Result<Self> {
        let native = PasswordBox::new().map_err(|e| to_error("create the PasswordBox", e))?;
        let inner = Rc::new(PasswordInputInner {
            native,
            token: RefCell::new(None),
            change: ChangeHandler::new(),
            on_submit: TextHandler::new(),
            focus: Default::default(),
        });
        let element: UIElement = inner
            .native
            .cast()
            .map_err(|e| to_error("get the PasswordBox element", e))?;
        let weak = Rc::downgrade(&inner);
        crate::keys::on_enter(&element, move || {
            if let Some(inner) = weak.upgrade() {
                PasswordInput(inner).confirm();
            }
        })
        .map_err(|e| to_error("subscribe to Enter on the PasswordBox", e))?;
        Ok(Self(inner))
    }

    /// What Enter does: notifies `on_submit`.
    fn confirm(&self) {
        let text = self.0.native.Password().unwrap_or_default().to_string();
        self.0.on_submit.emit(&text);
    }

    /// Replaces the text the way typing does, so `on_change` is called with it once,
    /// before this returns (for tests and automation). Does nothing while disabled.
    ///
    /// It writes the password and notifies right away, as
    /// [`TextInput::enter_text`] does (the `PasswordBox`'s peer hands out no Value
    /// pattern inside the process either). The `PasswordChanged` that follows is
    /// not notified again.
    pub fn enter_text(&self, text: &str) {
        let native = &self.0.native;
        if !native.IsEnabled().unwrap_or(false) {
            return;
        }
        let _ = native.SetPassword(&HSTRING::from(text));
        self.0.change.emit_typed(text);
    }

    /// Confirms it as Enter does, so `on_submit` is called (for tests and
    /// automation). No key event is sent: it runs naui's handling of Enter.
    /// Does nothing while disabled.
    pub fn submit(&self) {
        if self.0.native.IsEnabled().unwrap_or(false) {
            self.confirm();
        }
    }

    /// The text currently entered.
    pub fn text(&self) -> String {
        self.0
            .native
            .Password()
            .map(|s| s.to_string())
            .unwrap_or_default()
    }

    /// Replaces the text.
    ///
    /// WinUI fires the native `PasswordChanged`, so **on Windows only, `on_change` is
    /// called too** (the same as [`TextInput::set_text`]).
    pub fn set_text(&self, text: &str) {
        // 表示中と同じ値なら何もしない。書き直すと編集中のカーソルが動き、
        // 変換中の文字が確定してしまう (render が毎回同じ値を渡すため)。
        if self.text() == text {
            return;
        }
        let _ = self.0.native.SetPassword(&HSTRING::from(text));
    }

    pub fn set_placeholder(&self, text: &str) {
        let _ = self.0.native.SetPlaceholderText(&HSTRING::from(text));
    }

    pub fn set_enabled(&self, enabled: bool) {
        let _ = self.0.native.SetIsEnabled(enabled);
    }

    /// Called with the current text every time a character is typed.
    pub fn on_change(&self, f: impl FnMut(&str) + 'static) {
        self.0.change.set(f);
        if self.0.token.borrow().is_some() {
            return;
        }
        let change = self.0.change.clone();
        let native = UiThreadCell::new(self.0.native.clone());
        let handler = RoutedEventHandler::new(move |_sender, _args| {
            let text = native.with_mut(|native| native.Password().unwrap_or_default().to_string());
            change.native_changed(&text);
            Ok(())
        });
        if let Ok(token) = self.0.native.PasswordChanged(&handler) {
            *self.0.token.borrow_mut() = Some(token);
        }
    }

    /// Called with the current text when the user confirms with Enter.
    pub fn on_submit(&self, f: impl FnMut(&str) + 'static) {
        self.0.on_submit.set(f);
    }
}

// --------------------------------------------------------------- TextArea

struct TextAreaInner {
    native: TextBox,
    token: RefCell<Option<i64>>,
    change: ChangeHandler,
    /// The `on_focus_change` handler.
    focus: crate::focus::Focus,
}

/// Multi-line text input (a TextBox that accepts newlines). Windows handles the IME.
#[derive(Clone)]
pub struct TextArea(Rc<TextAreaInner>);
crate::keys::impl_key_down!(TextArea);
crate::focus::impl_focus_change!(TextArea);
impl_widget!(TextArea, native);

impl TextArea {
    pub(crate) fn new(text: &str) -> Result<Self> {
        let native = TextBox::new().map_err(|e| to_error("create the TextBox", e))?;
        // 1 行の TextBox との違いはこの 2 つ。Enter が改行になり、
        // 長い行は折り返す。
        native
            .SetAcceptsReturn(true)
            .map_err(|e| to_error("make the TextBox multiline", e))?;
        native
            .SetTextWrapping(TextWrapping::Wrap)
            .map_err(|e| to_error("set the TextBox wrapping", e))?;
        // はみ出した分は縦にスクロールさせる。
        ScrollViewer::SetVerticalScrollBarVisibility2(&native, ScrollBarVisibility::Auto)
            .map_err(|e| to_error("set the TextBox scrolling", e))?;
        native
            .SetText(&HSTRING::from(text))
            .map_err(|e| to_error("set the TextBox text", e))?;
        Ok(Self(Rc::new(TextAreaInner {
            native,
            token: RefCell::new(None),
            change: ChangeHandler::new(),
            focus: Default::default(),
        })))
    }

    /// The current text. Newlines are included as `\n` (the same as the other
    /// platforms).
    pub fn text(&self) -> String {
        self.0
            .native
            .Text()
            .map(|s| unix_newlines(&s.to_string()))
            .unwrap_or_default()
    }

    pub fn set_text(&self, text: &str) {
        // 表示中と同じ値なら何もしない。書き直すと編集中のカーソルが動き、
        // 変換中の文字が確定してしまう (render が毎回同じ値を渡すため)。
        // text() は改行を \n にそろえて返すので、渡された側もそろえてから比べる。
        // そうしないと \r\n を含む文字列は毎回違う値に見える。
        if self.text() == unix_newlines(text) {
            return;
        }
        let _ = self.0.native.SetText(&HSTRING::from(text));
    }

    /// Text shown faintly when nothing has been entered.
    pub fn set_placeholder(&self, text: &str) {
        let _ = self.0.native.SetPlaceholderText(&HSTRING::from(text));
    }

    pub fn set_enabled(&self, enabled: bool) {
        let _ = self.0.native.SetIsEnabled(enabled);
    }

    /// Called with the current text every time a character is typed. Also called for
    /// newlines.
    pub fn on_change(&self, f: impl FnMut(&str) + 'static) {
        self.0.change.set(f);
        if self.0.token.borrow().is_none() {
            let token =
                subscribe_text_changed(&self.0.native, &self.0.change, |text| unix_newlines(&text));
            *self.0.token.borrow_mut() = token;
        }
    }

    /// Replaces the text the way typing does, so `on_change` is called with it once,
    /// before this returns (for tests and automation). It writes the text without
    /// going through UI Automation, the same on every window. Does nothing while
    /// disabled or read-only.
    pub fn enter_text(&self, text: &str) {
        enter_text_box(&self.0.native, &self.0.change, text, &unix_newlines(text));
    }

    /// Whether it is read-only. Editable by default.
    ///
    /// While read-only, the text can still be selected and copied, and it still takes
    /// focus (unlike `set_enabled(false)`, it is not dimmed). Use it for fields that
    /// show logs or generated output.
    pub fn set_read_only(&self, read_only: bool) {
        let _ = self.0.native.SetIsReadOnly(read_only);
    }

    pub fn is_read_only(&self) -> bool {
        self.0.native.IsReadOnly().unwrap_or(false)
    }
}

/// WinUI's `TextBox` stores newlines as `\r`. They are converted to `\n` to match
/// the other platforms.
fn unix_newlines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

// ----------------------------------------------------------------- Slider

const SLIDER_XAML: &str = r#"<Slider
    xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"
    Style="{StaticResource DefaultSliderStyle}"/>"#;

struct SliderInner {
    native: XamlSlider,
    min: f64,
    max: f64,
}

/// A slider (Slider).
#[derive(Clone)]
pub struct Slider(Rc<SliderInner>);
impl_widget!(Slider, native);

impl Slider {
    pub(crate) fn new(min: f64, max: f64) -> Result<Self> {
        // ABI のコンストラクタから直接生成するのではなく XAML で作り、
        // XamlControlsResources の Fluent テンプレートを明示的に適用する。
        let native = XamlReader::Load(&HSTRING::from(SLIDER_XAML))
            .and_then(|element| element.cast::<XamlSlider>())
            .map_err(|e| to_error("create the Slider", e))?;
        native
            .SetMinimum(min)
            .map_err(|e| to_error("set the Slider range", e))?;
        native
            .SetMaximum(max)
            .map_err(|e| to_error("set the Slider range", e))?;
        native
            .SetStepFrequency((max - min) / 1000.0)
            .map_err(|e| to_error("set the Slider step", e))?;
        Ok(Self(Rc::new(SliderInner { native, min, max })))
    }

    pub fn value(&self) -> f64 {
        self.0.native.Value().unwrap_or(self.0.min)
    }

    pub fn set_value(&self, value: f64) {
        let _ = self.0.native.SetValue2(value.clamp(self.0.min, self.0.max));
    }

    pub fn set_enabled(&self, enabled: bool) {
        let _ = self.0.native.SetIsEnabled(enabled);
    }

    /// Called with the value every time the knob moves.
    pub fn on_change(&self, f: impl FnMut(f64) + 'static) {
        use naui_winui3::Microsoft::UI::Xaml::Controls::Primitives::RangeBaseValueChangedEventHandler;
        let state = UiThreadCell::new((self.0.native.clone(), f));
        let handler = RangeBaseValueChangedEventHandler::new(move |_sender, _args| {
            state.with_mut(|(native, f)| f(native.Value().unwrap_or_default()));
            Ok(())
        });
        let _ = self.0.native.ValueChanged(&handler);
    }
}

// ------------------------------------------------------------ ProgressBar

struct ProgressInner {
    native: UIElement,
    fill: FrameworkElement,
    value: Cell<f64>,
    track_width: Cell<f64>,
    /// The timer that moves the foreground band back and forth while indeterminate.
    animation: RefCell<Option<DispatcherQueueTimer>>,
    /// How far along the back-and-forth is (0.0..2.0; past 1.0 it is going back).
    phase: Cell<f64>,
}

impl Drop for ProgressInner {
    fn drop(&mut self) {
        if let Some(timer) = self.animation.borrow_mut().take() {
            let _ = timer.Stop();
        }
    }
}

/// The length of the indeterminate band (as a fraction of the bar's width).
const INDETERMINATE_SEGMENT: f64 = 0.3;
/// The interval for moving the indeterminate band, and how far it moves each time
/// (about 2 seconds per round trip).
const INDETERMINATE_TICK_MILLIS: i64 = 33;
const INDETERMINATE_STEP: f64 = 0.033;

/// A progress bar (ProgressBar).
#[derive(Clone)]
pub struct ProgressBar(Rc<ProgressInner>);
impl_widget!(ProgressBar, native);

impl ProgressBar {
    pub(crate) fn new() -> Result<Self> {
        // Windows App SDK 2.3.1 の未パッケージ起動では、ProgressBar の
        // 既定テンプレートが適用される瞬間にランタイムが fail-fast する。
        // 代替の Border でも公式テンプレートと同じテーマ資源と寸法を使う。
        let grid = XamlReader::Load(&HSTRING::from(
            r##"<Grid xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"
                HorizontalAlignment="Stretch" Height="3">
                <Border Height="1" VerticalAlignment="Center"
                    Background="{ThemeResource ProgressBarBackground}" CornerRadius="0.5"/>
                <Border Width="0" HorizontalAlignment="Left"
                    Background="{ThemeResource ProgressBarForeground}" CornerRadius="1.5"/>
            </Grid>"##,
        ))
        .map_err(|e| to_error("create the ProgressBar", e))?
        .cast::<Grid>()
        .map_err(|e| to_error("convert the ProgressBar to UIElement", e))?;
        let fill = grid
            .Children()
            .and_then(|children| children.GetAt(1))
            .and_then(|element| element.cast::<FrameworkElement>())
            .map_err(|e| to_error("get the ProgressBar foreground element", e))?;
        let native = grid
            .cast::<UIElement>()
            .map_err(|e| to_error("convert the ProgressBar to UIElement", e))?;
        let this = Self(Rc::new(ProgressInner {
            native,
            fill,
            value: Cell::new(0.0),
            // レイアウト前の一時値。LayoutUpdatedで実幅に置き換える。
            track_width: Cell::new(240.0),
            animation: RefCell::new(None),
            phase: Cell::new(0.0),
        }));
        let weak = Rc::downgrade(&this.0);
        let state = UiThreadCell::new(weak);
        let element = this
            .0
            .native
            .cast::<FrameworkElement>()
            .map_err(|e| to_error("convert the ProgressBar to FrameworkElement", e))?;
        let handler = EventHandler::<IInspectable>::new(move |_sender, _args| {
            state.with_mut(|weak| {
                let Some(inner) = weak.upgrade() else {
                    return Ok(());
                };
                let Ok(element) = inner.native.cast::<FrameworkElement>() else {
                    return Ok(());
                };
                let Ok(width) = element.ActualWidth() else {
                    return Ok(());
                };
                if width > 0.0 && (width - inner.track_width.get()).abs() > f64::EPSILON {
                    inner.track_width.set(width);
                    if inner.animation.borrow().is_none() {
                        let _ = inner.fill.SetWidth(width * inner.value.get());
                    }
                }
                Ok(())
            })
        });
        let _ = element.LayoutUpdated(&handler);
        Ok(this)
    }

    /// 0.0..=1.0.
    pub fn set_value(&self, value: f64) {
        let value = value.clamp(0.0, 1.0);
        self.0.value.set(value);
        if !self.is_indeterminate() {
            let _ = self.0.fill.SetWidth(self.0.track_width.get() * value);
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
    /// WinUI's `ProgressBar` crashes the moment its template is applied when launched
    /// unpackaged, so naui uses a band built from the same theme resources. The
    /// indeterminate display is also expressed by moving that foreground band back and
    /// forth at a fixed interval.
    pub fn set_indeterminate(&self, indeterminate: bool) {
        if self.is_indeterminate() == indeterminate {
            return;
        }
        if !indeterminate {
            if let Some(timer) = self.0.animation.borrow_mut().take() {
                let _ = timer.Stop();
            }
            let _ = self.0.fill.SetMargin(Thickness::default());
            let _ = self
                .0
                .fill
                .SetWidth(self.0.track_width.get() * self.0.value.get());
            return;
        }
        let Ok(timer) =
            DispatcherQueue::GetForCurrentThread().and_then(|queue| queue.CreateTimer())
        else {
            return;
        };
        let state = UiThreadCell::new(Rc::downgrade(&self.0));
        let handler = TypedEventHandler::<DispatcherQueueTimer, IInspectable>::new(move |_, _| {
            let _ = state.try_with_mut(|weak| {
                if let Some(inner) = weak.upgrade() {
                    inner.step_indeterminate();
                }
            });
            Ok(())
        });
        let interval = windows::Foundation::TimeSpan {
            Duration: INDETERMINATE_TICK_MILLIS * 10_000,
        };
        if timer.SetInterval(interval).is_err()
            || timer.SetIsRepeating(true).is_err()
            || timer.Tick(&handler).is_err()
            || timer.Start().is_err()
        {
            return;
        }
        self.0.phase.set(0.0);
        *self.0.animation.borrow_mut() = Some(timer);
        self.0.step_indeterminate();
    }

    pub fn is_indeterminate(&self) -> bool {
        self.0.animation.borrow().is_some()
    }
}

impl ProgressInner {
    /// Advances the foreground band one step. Turns around at the ends.
    fn step_indeterminate(&self) {
        let phase = (self.phase.get() + INDETERMINATE_STEP) % 2.0;
        self.phase.set(phase);
        let along = if phase <= 1.0 { phase } else { 2.0 - phase };
        let track = self.track_width.get();
        let segment = track * INDETERMINATE_SEGMENT;
        let _ = self.fill.SetWidth(segment);
        let _ = self.fill.SetMargin(Thickness {
            Left: (track - segment) * along,
            ..Thickness::default()
        });
    }
}

// ---------------------------------------------------------------- Spinner

/// The size of `ProgressRing` in WinUI's default style (`DefaultProgressRingStyle`).
const SPINNER_SIZE: f64 = 32.0;

struct SpinnerInner {
    native: ProgressRing,
    auto_width: Cell<bool>,
    auto_height: Cell<bool>,
}

/// A spinning indicator (ProgressRing).
#[derive(Clone)]
pub struct Spinner(Rc<SpinnerInner>);
impl_widget!(Spinner, native);

impl Spinner {
    pub(crate) fn new() -> Result<Self> {
        let native = ProgressRing::new().map_err(|e| to_error("create the ProgressRing", e))?;
        native
            .SetIsActive(true)
            .map_err(|e| to_error("start the ProgressRing", e))?;
        let this = Self(Rc::new(SpinnerInner {
            native,
            auto_width: Cell::new(true),
            auto_height: Cell::new(true),
        }));
        // Auto-sized widgets start at the left of a Grid cell, as on other backends.
        this.set_sizing(naui_core::Sizing::new());
        this.0.keep_default_size();
        // ProgressRing の中身は自然な大きさを持たない。Auto の軸には既定の
        // 大きさを与え、親が Fill で広げる軸では固定の大きさを外す。
        let target = Rc::downgrade(&this.0);
        crate::layout::on_sizing_change(&this.native_element(), move || {
            if let Some(inner) = target.upgrade() {
                inner.record_auto_axes();
                inner.keep_default_size();
            }
        });
        let target = Rc::downgrade(&this.0);
        crate::layout::on_parent_layout_change(&this.native_element(), move || {
            if let Some(inner) = target.upgrade() {
                inner.keep_default_size();
            }
        });
        Ok(this)
    }

    /// Whether it spins. Spins from creation.
    ///
    /// While stopped it is not drawn but keeps its space (`IsActive` is off). Use
    /// `set_visible(false)` to give the space up as well.
    pub fn set_spinning(&self, spinning: bool) {
        let _ = self.0.native.SetIsActive(spinning);
    }

    pub fn is_spinning(&self) -> bool {
        self.0.native.IsActive().unwrap_or(false)
    }
}

impl SpinnerInner {
    /// Records which axes are Auto before the default size is applied.
    fn record_auto_axes(&self) {
        let Ok(element) = self.native.cast::<FrameworkElement>() else {
            return;
        };
        self.auto_width.set(
            element.Width().is_ok_and(f64::is_nan) && !crate::layout::wants_fill(&element, true),
        );
        self.auto_height.set(
            element.Height().is_ok_and(f64::is_nan) && !crate::layout::wants_fill(&element, false),
        );
    }

    /// Gives Auto axes the default size unless their parent stretches them.
    fn keep_default_size(&self) {
        let Ok(element) = self.native.cast::<FrameworkElement>() else {
            return;
        };
        if self.auto_width.get() {
            let width = if crate::layout::parent_stretches_auto(&element, true) {
                f64::NAN
            } else {
                SPINNER_SIZE
            };
            let _ = element.SetWidth(width);
        }
        if self.auto_height.get() {
            let height = if crate::layout::parent_stretches_auto(&element, false) {
                f64::NAN
            } else {
                SPINNER_SIZE
            };
            let _ = element.SetHeight(height);
        }
    }
}

// ------------------------------------------------------------------ Stack

struct StackInner {
    native: Grid,
    /// The orientation the children are laid out in now.
    vertical: Cell<bool>,
    /// The default alignment of children on the cross axis. `Fill` children follow their
    /// own setting instead.
    align: Cell<Align>,
    children: RefCell<Vec<Box<dyn Widget>>>,
    /// The orientation the app gave and the breakpoint, which decide `vertical`.
    arrangement: Cell<StackArrangement>,
    /// `SizeChanged` is subscribed (once there is a breakpoint).
    watching: Cell<bool>,
    /// Switching to the orientation `arrangement` decided is queued on the dispatcher.
    switch_scheduled: Cell<bool>,
}

impl Drop for StackInner {
    fn drop(&mut self) {
        crate::layout::unregister_stack(&self.native);
        if let Ok(children) = self.children.try_borrow() {
            for child in children.iter() {
                crate::layout::clear_parent_layout(&child.native_element());
            }
        }
    }
}

/// A container that lays out its children vertically / horizontally.
///
/// Built on a `Grid` with one row (column) per child rather than on `StackPanel`,
/// which never hands out leftover space: `Fill` children and `Spacer`s get `Star`
/// tracks (see `layout::arrange_stack`).
#[derive(Clone)]
pub struct Stack(Rc<StackInner>);
impl_widget!(Stack, native);

impl Stack {
    pub(crate) fn new(orientation: Orientation) -> Result<Self> {
        let native = Grid::new().map_err(|e| to_error("create the Stack Grid", e))?;
        crate::layout::register_stack(&native);
        Ok(Self(Rc::new(StackInner {
            native,
            vertical: Cell::new(orientation.is_vertical()),
            align: Cell::new(Align::default()),
            children: RefCell::new(Vec::new()),
            arrangement: Cell::new(StackArrangement::new(orientation)),
            watching: Cell::new(false),
            switch_scheduled: Cell::new(false),
        })))
    }

    /// Switches between laying out vertically and horizontally.
    ///
    /// The children stay in the `Grid`. Each one is told the new direction (giving
    /// back the alignment the previous cross axis overrode) and gets a track on the
    /// new main axis; `arrange_stack` empties the definitions of the other axis.
    ///
    /// With a [`set_breakpoint`](Self::set_breakpoint), this is the orientation used
    /// below the breakpoint's width.
    pub fn set_orientation(&self, orientation: Orientation) {
        let mut arrangement = self.0.arrangement.get();
        arrangement.set_base(orientation);
        self.0.arrangement.set(arrangement);
        self.switch_to(arrangement.orientation());
    }

    /// The orientation given at creation or with
    /// [`set_orientation`](Self::set_orientation).
    pub fn orientation(&self) -> Orientation {
        self.0.arrangement.get().base()
    }

    /// Declares the width from which the children are laid out in another
    /// orientation. `None` removes it.
    ///
    /// `TwoPaneView` switches by its width only between two panes, and
    /// `AdaptiveTrigger` follows the window rather than the stack. So naui watches the
    /// `Grid`'s `SizeChanged` and, when the width crosses the breakpoint, switches on
    /// the next turn of the `DispatcherQueue`, after the layout pass that changed it.
    pub fn set_breakpoint(&self, breakpoint: Option<Breakpoint>) {
        let mut arrangement = self.0.arrangement.get();
        arrangement.resized(self.outer_width());
        arrangement.set_breakpoint(breakpoint);
        self.0.arrangement.set(arrangement);
        if breakpoint.is_some() {
            self.watch_width();
        }
        self.switch_to(arrangement.orientation());
    }

    pub fn breakpoint(&self) -> Option<Breakpoint> {
        self.0.arrangement.get().breakpoint()
    }

    /// The orientation the children are laid out in now.
    pub fn current_orientation(&self) -> Orientation {
        if self.0.vertical.get() {
            Orientation::Vertical
        } else {
            Orientation::Horizontal
        }
    }

    /// The `Grid`'s width, its padding included. 0 before layout.
    fn outer_width(&self) -> f64 {
        self.0.native.ActualWidth().unwrap_or(0.0)
    }

    fn watch_width(&self) {
        if self.0.watching.replace(true) {
            return;
        }
        let target = UiThreadCell::new(Rc::downgrade(&self.0));
        let changed = SizeChangedEventHandler::new(move |_, _| {
            if let Some(inner) = target.try_with_mut(|weak| weak.upgrade()).flatten() {
                Stack(inner).check_width();
            }
            Ok(())
        });
        let subscribed = self
            .0
            .native
            .cast::<FrameworkElement>()
            .and_then(|element| element.SizeChanged(&changed));
        if subscribed.is_err() {
            self.0.watching.set(false);
        }
    }

    /// Called after a layout pass changed the size. If the width crossed the
    /// breakpoint, switches on the next turn of the dispatcher.
    fn check_width(&self) {
        let mut arrangement = self.0.arrangement.get();
        let changed = arrangement.resized(self.outer_width());
        self.0.arrangement.set(arrangement);
        if !changed || self.0.switch_scheduled.replace(true) {
            return;
        }
        let Ok(queue) = DispatcherQueue::GetForCurrentThread() else {
            self.0.switch_scheduled.set(false);
            self.switch_to(arrangement.orientation());
            return;
        };
        let target = UiThreadCell::new(Rc::downgrade(&self.0));
        let enqueued = queue.TryEnqueue(&DispatcherQueueHandler::new(move || {
            if let Some(inner) = target.try_with_mut(|weak| weak.upgrade()).flatten() {
                inner.switch_scheduled.set(false);
                let stack = Stack(inner);
                // 予約のあとに幅が戻っていれば、いまの向きのままになる。
                stack.switch_to(stack.0.arrangement.get().orientation());
            }
            Ok(())
        }));
        if !matches!(enqueued, Ok(true)) {
            self.0.switch_scheduled.set(false);
            self.switch_to(arrangement.orientation());
        }
    }

    /// Lays the children out in `orientation`.
    fn switch_to(&self, orientation: Orientation) {
        let vertical = orientation.is_vertical();
        if self.0.vertical.replace(vertical) == vertical {
            return;
        }
        for child in self.0.children.borrow().iter() {
            self.adopt(&child.native_element());
        }
        self.arrange();
    }

    pub fn set_spacing(&self, spacing: f64) {
        // 交差軸は 1 本なので、両方に入れても主軸の間隔にしか効かない。
        let _ = self.0.native.SetRowSpacing(spacing);
        let _ = self.0.native.SetColumnSpacing(spacing);
    }

    pub fn set_padding(&self, padding: Padding) {
        let _ = self.0.native.SetPadding(Thickness {
            Left: padding.start,
            Top: padding.top,
            Right: padding.end,
            Bottom: padding.bottom,
        });
    }

    pub fn set_align(&self, align: Align) {
        self.0.align.set(align);
        for child in self.0.children.borrow().iter() {
            self.adopt(&child.native_element());
        }
    }

    /// Records this Stack as the child's parent and applies its alignment.
    fn adopt(&self, element: &UIElement) {
        crate::layout::set_stack_parent(
            element,
            &self.0.native,
            self.0.align.get(),
            self.0.vertical.get(),
        );
    }

    fn arrange(&self) {
        crate::layout::arrange_stack(&self.0.native, self.0.vertical.get());
    }

    /// Appends a child at the end.
    ///
    /// A child still in another container (this one included) is refused: nothing
    /// changes, neither here nor on the child.
    pub fn append(&self, child: &dyn Widget) {
        let element = child.native_element();
        // `Panel` は親のある子を断るが、`ContentControl` などの中身は親を持たない
        // ことがあるので、先に確かめる。
        if crate::layout::has_parent(&element) {
            return;
        }
        let appended = self.0.native.Children().and_then(|c| c.Append(&element));
        if appended.is_ok() {
            crate::layout::note_place(&element, crate::layout::Place::panel(&self.0.native));
            self.adopt(&element);
            self.0.children.borrow_mut().push(child.boxed_clone());
            self.arrange();
        }
    }

    /// Inserts a child at the given position. If `index` is at least the current
    /// count, it is appended at the end.
    ///
    /// A child still in another container is refused, as with
    /// [`append`](Self::append).
    pub fn insert(&self, index: usize, child: &dyn Widget) {
        let element = child.native_element();
        if crate::layout::has_parent(&element) {
            return;
        }
        let mut children = self.0.children.borrow_mut();
        let index = index.min(children.len());
        let inserted = self
            .0
            .native
            .Children()
            .and_then(|c| c.InsertAt(index as u32, &element));
        if inserted.is_ok() {
            crate::layout::note_place(&element, crate::layout::Place::panel(&self.0.native));
            self.adopt(&element);
            children.insert(index, child.boxed_clone());
            drop(children);
            self.arrange();
        }
    }

    /// Removes the child at the given position. Does nothing if out of range.
    pub fn remove(&self, index: usize) {
        let mut children = self.0.children.borrow_mut();
        if index >= children.len() {
            return;
        }
        let removed = self
            .0
            .native
            .Children()
            .and_then(|c| c.RemoveAt(index as u32));
        if removed.is_ok() {
            crate::layout::release_stack_child(&children[index].native_element());
            children.remove(index);
            drop(children);
            self.arrange();
        }
    }

    /// Removes every child.
    pub fn clear(&self) {
        let elements = self
            .0
            .children
            .borrow()
            .iter()
            .map(|child| child.native_element())
            .collect::<Vec<_>>();
        let Ok(children) = self.0.native.Children() else {
            return;
        };
        if children.Clear().is_err() {
            return;
        }
        for element in elements {
            crate::layout::release_stack_child(&element);
        }
        self.0.children.borrow_mut().clear();
        self.arrange();
    }

    pub fn len(&self) -> usize {
        self.0.children.borrow().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Wraps a `bool` in WinRT's `IReference<bool>`.
pub(crate) fn bool_ref(value: bool) -> Result<windows::Foundation::IReference<bool>> {
    use windows_core::Interface;
    windows::Foundation::PropertyValue::CreateBoolean(value)
        .and_then(|v| v.cast())
        .map_err(|e| to_error("box the bool", e))
}
