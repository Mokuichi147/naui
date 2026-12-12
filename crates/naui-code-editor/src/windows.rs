//! Windows: WinUI 3's `TextBox`, with the colors drawn by a `RichEditBox` laid over
//! it.
//!
//! The user types into the `TextBox`, whose undo is the user's typing alone. A
//! `RichEditBox` cannot be colored as the user types into it: its document records
//! each change of format in the undo history as it does typing, and WinUI 3's
//! document answers neither the Text Object Model's `ITextDocument` (whose
//! `Undo(tomSuspend)` stops that recording) nor a lower `UndoLimit`, so Ctrl+Z took
//! back colors and hardly any text, and redo was lost to the next coloring.
//!
//! So the `RichEditBox` only shows: it lies over the `TextBox` in the same cell of a
//! `Grid`, takes no pointer and no focus, has no background, hides its scroll bars
//! and is left out of UI Automation's control view. Both controls lay their text out
//! with the same rich edit engine, font (Consolas) and padding, so its characters
//! fall on the `TextBox`'s. After each change of the `TextBox`'s text
//! (`TextChanging`, which comes before the change is drawn) the overlay's text is
//! changed to match, and the lines the change reaches are colored there, in a
//! palette for the light or dark theme. Only the color of the characters is
//! changed: rich edit draws characters Consolas lacks (Japanese, emoji) and the
//! marks after them in other fonts, as the `TextBox` does, and setting a whole
//! format would undo that. The overlay's lines are held as high as the
//! `TextBox`'s ([`State::hold_lines`]), and its scroll offsets follow the
//! `TextBox`'s.
//!
//! The overlay draws all the text, plain text in the theme's color (rich edit draws
//! a transparent color as black). The `TextBox` draws no text, its foreground
//! being transparent in every state, but still draws the caret and the selection,
//! whose color is set to one the colored text can be read on. While the IME
//! composes, the `TextBox`'s foreground is the plain color, so that it draws the
//! composition's underlines; the overlay's text lies over its text.
//!
//! The `TextBox` holds lines ending in `\r`, turned into `\n` when read; the two are
//! one UTF-16 unit each, so positions in the text read with `\n` are positions in
//! both controls. Its `TextChanged` comes after each change (later, not while the
//! text is being set), for changes code makes too: the text last reported tells the
//! user's changes from those of [`Platform::set_text`]. Tab inserts a tab, as in the
//! other platforms' code editors, instead of moving the focus on. Tab with a
//! modifier is left to the `TextBox`: Shift+Tab moves the focus back, Ctrl+Tab
//! inserts a tab of its own.
//!
//! naui-winui3's projection has neither `RichEditBox`, `Microsoft.UI.Text` nor the
//! `TextBox`'s `TextChanging`, so the few members used here are projected by hand in
//! [`abi`].
//!
//! The event handlers hold the shared [`State`], which holds the overlay but nothing
//! of the `TextBox`'s (they take the `TextBox` from the event, and the `TextBox`'s
//! scroll viewer is held weakly), so the controls keep coloring and reporting when
//! the `CodeEditor` is dropped, with no cycle through them.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::thread::ThreadId;

use naui::{Error, NativeHost, Result, Ui};
use naui_winui3::Microsoft::UI::Xaml::Automation::AutomationProperties;
use naui_winui3::Microsoft::UI::Xaml::Controls::{
    Control, Grid, ScrollBarVisibility, ScrollViewer, ScrollViewerViewChangedEventArgs, TextBox,
    TextChangedEventHandler, TextCompositionEndedEventArgs, TextCompositionStartedEventArgs,
};
use naui_winui3::Microsoft::UI::Xaml::Input::KeyEventHandler;
use naui_winui3::Microsoft::UI::Xaml::Media::{SolidColorBrush, VisualTreeHelper};
use naui_winui3::Microsoft::UI::Xaml::{
    DependencyObject, ElementTheme, FrameworkElement, RoutedEventHandler, TextWrapping, UIElement,
};
use windows::Foundation::{EventHandler, IReference, PropertyValue, TypedEventHandler};
use windows::System::VirtualKey;
use windows::UI::Color;
use windows_core::{IInspectable, Interface, HSTRING};

use crate::highlight::{common_prefix, common_suffix, find_syntax, paint_utf16, Highlighter, Kind};
use crate::Events;

use abi::{
    FontFamily, ITextDocument, ITextParagraphFormat, RichEditBox, TextBoxTextChangingEventArgs,
    EXACTLY, SINGLE,
};

pub(crate) struct Platform {
    view: TextBox,
    state: Rc<State>,
}

struct State {
    events: Rc<Events>,
    /// The `RichEditBox` that draws the colors.
    overlay: RichEditBox,
    highlighter: RefCell<Highlighter>,
    /// The text as last reported, to tell the user's changes from `set_text`'s.
    text: RefCell<String>,
    /// The text the overlay holds (with `\n`).
    shown: RefCell<String>,
    dark: Cell<bool>,
    /// The `TextBox`'s scroll viewer and the overlay's, once their templates are in.
    scrolls: RefCell<Option<Scrolls>>,
    /// The brush the `TextBox` draws its text with: transparent, but while the IME
    /// composes.
    ink: SolidColorBrush,
    composing: Cell<bool>,
    /// The `TextBox`'s selection's background.
    selection: SolidColorBrush,
    /// The `TextBox`'s line height, in twips.
    pitch: Cell<f64>,
    /// The exact height in twips given to each of the overlay's lines, or 0 for
    /// the height its fonts need.
    lines: RefCell<Vec<i32>>,
}

struct Scrolls {
    view: windows_core::Weak<ScrollViewer>,
    overlay: windows_core::Weak<ScrollViewer>,
}

fn error(what: impl std::fmt::Display) -> Error {
    Error::new("CodeEditor", what.to_string())
}

const fn rgb(value: u32) -> Color {
    Color {
        A: 0xff,
        R: (value >> 16) as u8,
        G: (value >> 8) as u8,
        B: value as u8,
    }
}

const TRANSPARENT: Color = Color {
    A: 0,
    R: 0,
    G: 0,
    B: 0,
};

/// The plain text's color, which `TextControlForeground` has in WinUI's themes.
fn plain(dark: bool) -> Color {
    if dark {
        rgb(0xffffff)
    } else {
        rgb(0x1b1b1b)
    }
}

/// The selection's background, Visual Studio Code's: the colored text stays
/// readable on it, which it does not on the accent color WinUI selects with.
fn selection(dark: bool) -> Color {
    if dark {
        rgb(0x264f78)
    } else {
        rgb(0xadd6ff)
    }
}

/// The color of `kind` in the light or dark palette (those of Visual Studio Code's
/// default themes, which read well on WinUI's text field backgrounds).
fn color(kind: Kind, dark: bool) -> Color {
    let value = match (kind, dark) {
        (Kind::Comment, false) => 0x008000,
        (Kind::String, false) => 0xa31515,
        (Kind::Keyword, false) => 0x0000ff,
        (Kind::Constant, false) => 0x098658,
        (Kind::Type, false) => 0x267f99,
        (Kind::Function, false) => 0x795e26,
        (Kind::Attribute, false) => 0xaf00db,
        (Kind::Comment, true) => 0x6a9955,
        (Kind::String, true) => 0xce9178,
        (Kind::Keyword, true) => 0x569cd6,
        (Kind::Constant, true) => 0xb5cea8,
        (Kind::Type, true) => 0x4ec9b0,
        (Kind::Function, true) => 0xdcdcaa,
        (Kind::Attribute, true) => 0xc586c0,
    };
    rgb(value)
}

/// The control's text with `\n` for its line breaks.
fn read_text(view: &TextBox) -> String {
    view.Text()
        .map(|text| text.to_string().replace('\r', "\n"))
        .unwrap_or_default()
}

fn is_dark(element: &FrameworkElement) -> bool {
    element
        .ActualTheme()
        .is_ok_and(|theme| theme == ElementTheme::Dark)
}

/// Whether Shift, Ctrl, Alt or a Windows key is held.
fn modified() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetKeyState, VIRTUAL_KEY, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
    };
    // 最上位のビットが立っていれば、そのキーは押されている。
    let down = |key: VIRTUAL_KEY| unsafe { GetKeyState(i32::from(key.0)) } < 0;
    [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN]
        .into_iter()
        .any(down)
}

/// The first scroll viewer in `element`'s visual tree (its template's).
fn find_scroll_viewer(element: &DependencyObject) -> Option<ScrollViewer> {
    let count = VisualTreeHelper::GetChildrenCount(element).unwrap_or(0);
    (0..count).find_map(|index| {
        let child = VisualTreeHelper::GetChild(element, index).ok()?;
        child
            .cast::<ScrollViewer>()
            .ok()
            .or_else(|| find_scroll_viewer(&child))
    })
}

fn offset(value: f64) -> Option<IReference<f64>> {
    PropertyValue::CreateDouble(value).ok()?.cast().ok()
}

impl State {
    fn document(&self) -> Option<ITextDocument> {
        self.overlay.document().ok()
    }

    /// Makes the overlay's text `text`, replacing only what changed, and colors the
    /// lines the change reaches.
    fn mirror(&self, text: &str) {
        let Some(document) = self.document() else {
            return;
        };
        let changed = {
            let shown = self.shown.borrow();
            (*shown != text).then(|| {
                let prefix = common_prefix(&shown, text);
                let suffix = common_suffix(&shown, text).min(shown.len().min(text.len()) - prefix);
                (
                    shown[..prefix].to_string(),
                    shown[prefix..shown.len() - suffix].to_string(),
                    text[prefix..text.len() - suffix].to_string(),
                )
            })
        };
        let _ = document.batch_display_updates();
        if let Some((before, removed, inserted)) = changed {
            let start = before.encode_utf16().count() as i32;
            let end = start + removed.encode_utf16().count() as i32;
            if let Ok(range) = document.get_range(start, end) {
                let _ = range.set_text(&HSTRING::from(inserted.replace('\n', "\r").as_str()));
            }
            // 変わった行は、まず自然な高さに戻す (高さを決めるのは hold_lines)。
            let length = inserted.encode_utf16().count() as i32;
            if let (Ok(range), Some(format)) = (
                document.get_range(start, start + length),
                line_spacing(&document, SINGLE, 1.0),
            ) {
                let _ = range.set_paragraph_format(&format);
            }
            let first = before.matches('\n').count();
            let mut lines = self.lines.borrow_mut();
            let last = (first + removed.matches('\n').count()).min(lines.len() - 1);
            lines.splice(
                first..=last,
                std::iter::repeat_n(0, inserted.matches('\n').count() + 1),
            );
            drop(lines);
            *self.shown.borrow_mut() = text.to_string();
        }
        self.hold_lines(&document, text);
        self.paint(&document, text);
        let _ = document.apply_display_updates();
        // 重ねた側の取り消しの履歴は使わないので溜めない。
        let _ = document.clear_undo_redo_history();
        self.follow_scroll();
    }

    /// Keeps the overlay's lines as high as the `TextBox`'s.
    ///
    /// The `TextBox` holds plain text, whose lines are all as high as its font's
    /// (Consolas's) line, characters drawn from other fonts included. The overlay
    /// holds rich text, where a line is as high as the highest font in it: a line
    /// with Japanese or an emoji, drawn from a taller font, would be higher, and so
    /// every line below it would lie lower than in the `TextBox`. Nor is it only
    /// those lines: after an edit, a line of ASCII near them can come out higher
    /// too (its characters drawn where the `TextBox` draws them, the line taller
    /// all the same). So once the text holds anything outside ASCII, every line is
    /// given an exact height; text all in ASCII is drawn in Consolas alone, and its
    /// lines are left as they are, which is already as high as the `TextBox`'s.
    /// Rich edit keeps exact heights in twips, and Consolas's line (16.39 DIPs at
    /// 14) is not a whole number of them, so the lines take 245 or 246 twips in
    /// turn, so that the first n lines are n lines high to within half a twip.
    fn hold_lines(&self, document: &ITextDocument, text: &str) {
        let pitch = self.pitch.get();
        let exact = !text.is_ascii();
        let mut lines = self.lines.borrow_mut();
        let mut start = 0;
        for (index, line) in text.split('\n').enumerate() {
            let height = if exact {
                let n = (index + 1) as f64;
                ((n * pitch).round() - ((n - 1.0) * pitch).round()) as i32
            } else {
                0
            };
            if lines.get(index) != Some(&height) {
                let format = if height == 0 {
                    line_spacing(document, SINGLE, 1.0)
                } else {
                    line_spacing(document, EXACTLY, height as f32 / 20.0)
                };
                if let (Some(format), Ok(range)) = (format, document.get_range(start, start)) {
                    if range.set_paragraph_format(&format).is_ok() {
                        if let Some(held) = lines.get_mut(index) {
                            *held = height;
                        }
                    }
                }
            }
            start += line.encode_utf16().count() as i32 + 1;
        }
    }

    /// Colors what changed since the highlighter last saw `text`.
    fn paint(&self, document: &ITextDocument, text: &str) {
        let Some(paint) = self.highlighter.borrow_mut().update(text) else {
            return;
        };
        let paint = paint_utf16(text, &paint);
        let dark = self.dark.get();
        // 色だけを変える。フォントは rich edit が文字を入れたときに決めたまま
        // (TextBox と同じく、Consolas に無い文字とそれに続く記号は別のフォント)。
        let apply = |start: usize, end: usize, color: Color| {
            if start >= end {
                return;
            }
            if let Ok(range) = document.get_range(start as i32, end as i32) {
                if let Ok(format) = range.character_format() {
                    if format.set_foreground_color(color).is_ok() {
                        let _ = range.set_character_format(&format);
                    }
                }
            }
        };
        apply(paint.range.start, paint.range.end, plain(dark));
        for (range, kind) in &paint.spans {
            apply(range.start, range.end, color(*kind, dark));
        }
    }

    /// Colors everything again, after the theme or the language changed.
    fn repaint(&self) {
        let Some(document) = self.document() else {
            return;
        };
        self.highlighter.borrow_mut().invalidate();
        let text = self.shown.borrow().clone();
        let _ = document.batch_display_updates();
        self.paint(&document, &text);
        let _ = document.apply_display_updates();
        let _ = document.clear_undo_redo_history();
    }

    /// Colors the `TextBox`'s text while the IME composes, and hides it otherwise;
    /// and gives the selection the theme's background.
    fn update_ink(&self) {
        let color = if self.composing.get() {
            plain(self.dark.get())
        } else {
            TRANSPARENT
        };
        let _ = self.ink.SetColor(color);
        let _ = self.selection.SetColor(selection(self.dark.get()));
    }

    /// Scrolls the overlay to where the `TextBox` is scrolled.
    fn follow_scroll(&self) {
        let scrolls = self.scrolls.borrow();
        let Some(scrolls) = scrolls.as_ref() else {
            return;
        };
        let (Some(view), Some(overlay)) = (scrolls.view.upgrade(), scrolls.overlay.upgrade())
        else {
            return;
        };
        let (Ok(x), Ok(y)) = (view.HorizontalOffset(), view.VerticalOffset()) else {
            return;
        };
        let (Ok(at_x), Ok(at_y)) = (overlay.HorizontalOffset(), overlay.VerticalOffset()) else {
            return;
        };
        if at_x != x || at_y != y {
            let _ = overlay.ChangeViewWithOptionalAnimation(
                offset(x).as_ref(),
                offset(y).as_ref(),
                None::<&IReference<f32>>,
                true,
            );
        }
    }

    /// Reports the control's text when it is not the text last reported.
    fn text_changed(&self, view: &TextBox) {
        let text = read_text(view);
        self.mirror(&text);
        if *self.text.borrow() == text {
            // set_text の入れ替え (TextChanged は後から来る)。
            return;
        }
        *self.text.borrow_mut() = text.clone();
        self.events.changed(&text);
    }
}

/// A paragraph format with the line spacing `rule` and `spacing` (in points).
fn line_spacing(document: &ITextDocument, rule: i32, spacing: f32) -> Option<ITextParagraphFormat> {
    let format = document
        .get_default_paragraph_format()
        .and_then(|format| format.get_clone())
        .ok()?;
    format.set_line_spacing(rule, spacing).ok()?;
    Some(format)
}

/// Consolas's line height in ems: its `winAscent` and `winDescent` (1884 and 514),
/// as much as its typographic ascender, descender and line gap, over its 2048 units
/// per em. Rich edit lays plain text's lines out this far apart.
const CONSOLAS_LINE: f64 = 2398.0 / 2048.0;

/// Twips (1/1440 inch) in a DIP (1/96 inch).
const TWIPS_PER_DIP: f64 = 15.0;

fn view_framework_resources(
    view: &TextBox,
) -> windows_core::Result<naui_winui3::Microsoft::UI::Xaml::ResourceDictionary> {
    view.cast::<FrameworkElement>()?.Resources()
}

/// Sets the dependency property `property` of `object`.
fn set(
    object: &DependencyObject,
    property: windows_core::Result<naui_winui3::Microsoft::UI::Xaml::DependencyProperty>,
    value: &IInspectable,
) {
    if let Ok(property) = property {
        let _ = object.SetValue(&property, value);
    }
}

impl Platform {
    pub(crate) fn new(_ui: &Ui, host: &NativeHost, events: Rc<Events>) -> Result<Platform> {
        let view = TextBox::new().map_err(error)?;
        // コードは打ったとおりに残す: 改行を受け付け、折り返し・綴りの検査・予測
        // 入力をやめる。長い行は横へスクロールする。
        let _ = view.SetAcceptsReturn(true);
        let _ = view.SetTextWrapping(TextWrapping::NoWrap);
        let _ = view.SetIsSpellCheckEnabled(false);
        let _ = view.SetIsTextPredictionEnabled(false);

        // 色を描く側。文字の並べ方を TextBox と揃え、触れられず、フォーカスも
        // 取らない。背景と枠は透明にする (枠の太さは揃えておく)。
        let overlay = RichEditBox::new().map_err(error)?;
        let _ = overlay.set_text_wrapping(TextWrapping::NoWrap);
        let _ = overlay.set_is_spell_check_enabled(false);
        let _ = overlay.set_is_text_prediction_enabled(false);

        let transparent: IInspectable = SolidColorBrush::CreateInstanceWithColor(TRANSPARENT)
            .map_err(error)?
            .cast()
            .map_err(error)?;
        let font: Option<IInspectable> = FontFamily::new(&HSTRING::from("Consolas"))
            .ok()
            .and_then(|font| font.cast().ok());
        for control in [view.cast::<DependencyObject>(), overlay.cast()] {
            let Ok(object) = control else { continue };
            // 等幅のフォント (Windows に必ずある Consolas)。
            if let Some(font) = &font {
                set(&object, Control::FontFamilyProperty(), font);
            }
            let _ =
                ScrollViewer::SetHorizontalScrollBarVisibility2(&object, ScrollBarVisibility::Auto);
            let _ =
                ScrollViewer::SetVerticalScrollBarVisibility2(&object, ScrollBarVisibility::Auto);
        }
        let overlay_object: DependencyObject = overlay.cast().map_err(error)?;
        // スクロールはできるが、バーは出さない (TextBox のバーが見える)。
        let _ = ScrollViewer::SetHorizontalScrollBarVisibility2(
            &overlay_object,
            ScrollBarVisibility::Hidden,
        );
        let _ = ScrollViewer::SetVerticalScrollBarVisibility2(
            &overlay_object,
            ScrollBarVisibility::Hidden,
        );
        let overlay_element: UIElement = overlay.cast().map_err(error)?;
        set(&overlay_object, Control::BackgroundProperty(), &transparent);
        set(
            &overlay_object,
            Control::BorderBrushProperty(),
            &transparent,
        );
        // TextBox は文字を描かない (キャレットと選択は描く)。見た目の状態 (フォーカス
        // 中など) が文字の色をテーマのリソースから当て直すので、そのリソースも同じ
        // ブラシにする。IME の変換中だけ、このブラシに色を付ける。
        let ink = SolidColorBrush::CreateInstanceWithColor(TRANSPARENT).map_err(error)?;
        let ink_object: IInspectable = ink.cast().map_err(error)?;
        if let Ok(object) = view.cast::<DependencyObject>() {
            set(&object, Control::ForegroundProperty(), &ink_object);
        }
        if let Ok(resources) = view_framework_resources(&view) {
            for key in [
                "TextControlForeground",
                "TextControlForegroundPointerOver",
                "TextControlForegroundFocused",
                "TextControlForegroundDisabled",
            ] {
                if let Ok(key) = PropertyValue::CreateString(&HSTRING::from(key)) {
                    let _ = resources.Insert(&key, &ink_object);
                }
            }
        }
        let _ = overlay_element.SetIsHitTestVisible(false);
        // 読み上げなどの UI オートメーションにも出さない (同じ文字は TextBox が持つ)。
        if let Ok(raw) = PropertyValue::CreateInt32(0) {
            set(
                &overlay_object,
                AutomationProperties::AccessibilityViewProperty(),
                &raw,
            );
        }
        if let Ok(control) = overlay.cast::<Control>() {
            let _ = control.SetIsTabStop(false);
        }

        let grid = Grid::new().map_err(error)?;
        let children = grid.Children().map_err(error)?;
        let view_element: UIElement = view.cast().map_err(error)?;
        children.Append(&view_element).map_err(error)?;
        children.Append(&overlay_element).map_err(error)?;

        let view_framework: FrameworkElement = view.cast().map_err(error)?;
        let state = Rc::new(State {
            events,
            overlay,
            highlighter: RefCell::new(Highlighter::new()),
            text: RefCell::new(String::new()),
            shown: RefCell::new(String::new()),
            dark: Cell::new(is_dark(&view_framework)),
            scrolls: RefCell::new(None),
            ink,
            composing: Cell::new(false),
            selection: SolidColorBrush::new().map_err(error)?,
            pitch: Cell::new(view.FontSize().unwrap_or(14.0) * CONSOLAS_LINE * TWIPS_PER_DIP),
            lines: RefCell::new(vec![0]),
        });
        state.update_ink();
        let _ = view.SetSelectionHighlightColor(&state.selection);

        // 変換中の文字の下線と文節は TextBox が文字の色で描くので、その間は TextBox
        // にも文字を描かせる。
        let started = UiThread::new(state.clone());
        view.TextCompositionStarted(
            &TypedEventHandler::<TextBox, TextCompositionStartedEventArgs>::new(move |_, _| {
                let state = started.get();
                state.composing.set(true);
                state.update_ink();
                Ok(())
            }),
        )
        .map_err(error)?;
        let ended = UiThread::new(state.clone());
        view.TextCompositionEnded(
            &TypedEventHandler::<TextBox, TextCompositionEndedEventArgs>::new(move |_, _| {
                let state = ended.get();
                state.composing.set(false);
                state.update_ink();
                Ok(())
            }),
        )
        .map_err(error)?;

        // 変わった文字を、描かれる前に重ねた側へ写す。
        let changing = UiThread::new(state.clone());
        abi::text_changing(
            &view,
            &TypedEventHandler::<TextBox, TextBoxTextChangingEventArgs>::new(move |sender, _| {
                if let Some(view) = sender.as_ref() {
                    changing.get().mirror(&read_text(view));
                }
                Ok(())
            }),
        )
        .map_err(error)?;

        let changed = UiThread::new(state.clone());
        view.TextChanged(&TextChangedEventHandler::new(move |sender, _| {
            if let Some(view) = sender
                .as_ref()
                .and_then(|sender| sender.cast::<TextBox>().ok())
            {
                changed.get().text_changed(&view);
            }
            Ok(())
        }))
        .map_err(error)?;

        // テンプレートが入ったら、両方のスクロールを見つけて揃える。
        let loaded = UiThread::new(Rc::downgrade(&state));
        let grid_element: FrameworkElement = grid.cast().map_err(error)?;
        grid_element
            .Loaded(&RoutedEventHandler::new(move |sender, _| {
                let Some(state) = loaded.get().upgrade() else {
                    return Ok(());
                };
                let Some(grid) = sender
                    .as_ref()
                    .and_then(|s| s.cast::<DependencyObject>().ok())
                else {
                    return Ok(());
                };
                let child = |index| VisualTreeHelper::GetChild(&grid, index).ok();
                let (Some(view), Some(overlay)) = (
                    child(0).and_then(|c| find_scroll_viewer(&c)),
                    child(1).and_then(|c| find_scroll_viewer(&c)),
                ) else {
                    return Ok(());
                };
                let follow = UiThread::new(Rc::downgrade(&state));
                let _ = view.ViewChanged(&EventHandler::<ScrollViewerViewChangedEventArgs>::new(
                    move |_, _| {
                        if let Some(state) = follow.get().upgrade() {
                            state.follow_scroll();
                        }
                        Ok(())
                    },
                ));
                if let (Ok(view), Ok(overlay)) = (view.downgrade(), overlay.downgrade()) {
                    *state.scrolls.borrow_mut() = Some(Scrolls { view, overlay });
                }
                state.follow_scroll();
                Ok(())
            }))
            .map_err(error)?;
        // 重ねた側の広さが文字に追いついてから、スクロールを合わせ直す。
        let laid_out = UiThread::new(Rc::downgrade(&state));
        grid_element
            .LayoutUpdated(&EventHandler::<IInspectable>::new(move |_, _| {
                if let Some(state) = laid_out.get().upgrade() {
                    state.follow_scroll();
                }
                Ok(())
            }))
            .map_err(error)?;

        let themed = UiThread::new(state.clone());
        view_framework
            .ActualThemeChanged(&TypedEventHandler::<FrameworkElement, IInspectable>::new(
                move |sender, _| {
                    let state = themed.get();
                    if let Some(element) = sender.as_ref() {
                        let dark = is_dark(element);
                        if state.dark.replace(dark) != dark {
                            state.update_ink();
                            state.repaint();
                        }
                    }
                    Ok(())
                },
            ))
            .map_err(error)?;

        // Tab は次へ移らずに打ち込む。TextBox が受ける前に取る。
        view_element
            .PreviewKeyDown(&KeyEventHandler::new(move |sender, args| {
                let (Some(sender), Some(args)) = (sender.as_ref(), args.as_ref()) else {
                    return Ok(());
                };
                if args.Key().unwrap_or(VirtualKey::None) != VirtualKey::Tab || modified() {
                    return Ok(());
                }
                let Ok(view) = sender.cast::<TextBox>() else {
                    return Ok(());
                };
                if view.IsReadOnly().unwrap_or(true) {
                    return Ok(());
                }
                // 選んだ範囲を置き換え、カーソルをその後ろへ (打ったのと同じく取り消せる)。
                let start = view.SelectionStart().unwrap_or(0);
                if view.SetSelectedText(&HSTRING::from("\t")).is_ok() {
                    let _ = view.Select(start + 1, 0);
                    let _ = args.SetHandled(true);
                }
                Ok(())
            }))
            .map_err(error)?;

        let element: UIElement = grid.cast().map_err(error)?;
        host.backend().set_hosted_element(Some(&element));
        Ok(Platform { view, state })
    }

    pub(crate) fn events(&self) -> &Events {
        &self.state.events
    }

    pub(crate) fn text(&self) -> String {
        read_text(&self.view)
    }

    pub(crate) fn set_text(&self, text: &str) {
        // 先に覚えておけば、続く TextChanged は変更として知らせない。
        *self.state.text.borrow_mut() = text.to_string();
        let _ = self
            .view
            .SetText(&HSTRING::from(text.replace('\n', "\r").as_str()));
        // 文字を入れ替えたので、取り消しの履歴も消す。
        let _ = self.view.ClearUndoRedoHistory();
        self.state.mirror(&read_text(&self.view));
    }

    pub(crate) fn set_language(&self, language: Option<&str>) {
        let syntax = language.and_then(find_syntax);
        self.state.highlighter.borrow_mut().set_syntax(syntax);
        self.state.repaint();
    }

    pub(crate) fn set_read_only(&self, read_only: bool) {
        let _ = self.view.SetIsReadOnly(read_only);
    }

    pub(crate) fn is_read_only(&self) -> bool {
        self.view.IsReadOnly().unwrap_or(false)
    }

    pub(crate) fn enter_text(&self, text: &str) {
        // 全体を選んで置き換える。打った文字と同じく取り消せて、TextChanged も来る。
        let _ = self.view.SelectAll();
        let _ = self
            .view
            .SetSelectedText(&HSTRING::from(text.replace('\n', "\r").as_str()));
        // TextChanged は後から来るので、ここで片付けて on_change を呼ぶ。
        self.state.text_changed(&self.view);
    }

    pub(crate) fn undo(&self) {
        let _ = self.view.Undo();
        self.state.text_changed(&self.view);
    }

    pub(crate) fn redo(&self) {
        let _ = self.view.Redo();
        self.state.text_changed(&self.view);
    }

    pub(crate) fn is_colored(&self, index: usize) -> bool {
        let Some(document) = self.state.document() else {
            return false;
        };
        let shown = self.state.shown.borrow();
        let Some(offset) = shown.char_indices().nth(index).map(|(byte, _)| byte) else {
            return false;
        };
        let at = shown[..offset].encode_utf16().count() as i32;
        let Ok(color) = document
            .get_range(at, at + 1)
            .and_then(|range| range.character_format())
            .and_then(|format| format.foreground_color())
        else {
            return false;
        };
        color != plain(self.state.dark.get())
    }

    /// Whether each of the overlay's lines lies where the `TextBox`'s does (to the
    /// DIP both report positions in).
    pub(crate) fn lines_line_up(&self) -> bool {
        let Some(document) = self.state.document() else {
            return false;
        };
        let text = read_text(&self.view);
        if *self.state.shown.borrow() != text {
            return false;
        }
        let length = text.encode_utf16().count() as i32;
        let mut start = 0;
        // 最後の改行の後ろ (文字の無いところ) は TextBox が位置を返さないので見ない。
        for line in text.split('\n') {
            if start >= length {
                break;
            }
            let view = self.view.GetRectFromCharacterIndex(start, false);
            let overlay = document
                .get_range(start, start + 1)
                .and_then(|range| range.get_rect());
            let (Ok(view), Ok(overlay)) = (view, overlay) else {
                return false;
            };
            if (view.Y - overlay.Y).abs() > 1.0 {
                return false;
            }
            start += line.encode_utf16().count() as i32 + 1;
        }
        true
    }
}

/// A value touched only on the thread that made it (the UI thread), so that it can
/// sit in a WinRT delegate, which must be `Send + Sync`. XAML calls its events on
/// the UI thread.
struct UiThread<T> {
    owner: ThreadId,
    value: T,
}

// SAFETY: `get` は作ったスレッド以外では panic するので、中身が別のスレッドで
// 触られることはない。WinRT のデリゲートに載せるためだけに主張する。
unsafe impl<T> Send for UiThread<T> {}
unsafe impl<T> Sync for UiThread<T> {}

impl<T> UiThread<T> {
    fn new(value: T) -> Arc<Self> {
        Arc::new(UiThread {
            owner: std::thread::current().id(),
            value,
        })
    }

    fn get(&self) -> &T {
        assert_eq!(
            std::thread::current().id(),
            self.owner,
            "naui-code-editor: the editor was used from a thread other than the UI thread"
        );
        &self.value
    }
}

/// The members of `RichEditBox`, `Microsoft.UI.Text`, `FontFamily` and the
/// `TextBox`'s `TextChanging` used here, projected by hand: the IIDs and the order
/// of the vtables are those of `Microsoft.UI.Xaml.winmd` and `Microsoft.UI.Text.winmd`
/// (Windows App SDK 2.3).
#[allow(non_snake_case, non_camel_case_types)]
mod abi {
    use std::ffi::c_void;

    use naui_winui3::Microsoft::UI::Xaml::Controls::TextBox;
    use naui_winui3::Microsoft::UI::Xaml::TextWrapping;
    use windows::Foundation::TypedEventHandler;
    use windows::UI::Color;
    use windows_core::{
        IInspectable, IInspectable_Vtbl, IUnknown, Interface, Result, RuntimeName, RuntimeType,
        Type, HRESULT, HSTRING,
    };

    type Unused = usize;
    type Event = unsafe extern "system" fn(*mut c_void, *mut c_void, *mut i64) -> HRESULT;
    type GetObject = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT;
    type SetObject = unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT;
    type SetBool = unsafe extern "system" fn(*mut c_void, bool) -> HRESULT;
    type Call = unsafe extern "system" fn(*mut c_void) -> HRESULT;

    /// Declares a WinRT interface: its type, IID and signature.
    macro_rules! interface {
        ($name:ident, $vtable:ident, $iid:literal) => {
            windows_core::imp::define_interface!($name, $vtable, $iid);
            impl RuntimeType for $name {
                const SIGNATURE: windows_core::imp::ConstBuffer =
                    windows_core::imp::ConstBuffer::for_interface::<Self>();
            }
        };
    }

    /// Declares a runtime class by its default interface.
    macro_rules! class {
        ($name:ident, $default:ident, $runtime_name:literal) => {
            #[repr(transparent)]
            #[derive(Clone, PartialEq, Eq, Debug)]
            pub struct $name(IUnknown);
            windows_core::imp::interface_hierarchy!($name, IUnknown, IInspectable);
            impl RuntimeType for $name {
                const SIGNATURE: windows_core::imp::ConstBuffer =
                    windows_core::imp::ConstBuffer::for_class::<Self, $default>();
            }
            unsafe impl Interface for $name {
                type Vtable = <$default as Interface>::Vtable;
                const IID: windows_core::GUID = <$default as Interface>::IID;
            }
            impl RuntimeName for $name {
                const NAME: &'static str = $runtime_name;
            }
        };
    }

    // ------------------------------------------------------ TextBox.TextChanging

    interface!(
        ITextBox,
        ITextBox_Vtbl,
        0x873af7c2_ab89_5d76_8dbe_3d6325669df5
    );

    /// `ITextBox`'s vtable up to `TextChanging`: 90 members come before it.
    #[repr(C)]
    pub struct ITextBox_Vtbl {
        pub base__: IInspectable_Vtbl,
        before: [Unused; 90],
        TextChanging: Event,
    }

    interface!(
        ITextBoxTextChangingEventArgs,
        ITextBoxTextChangingEventArgs_Vtbl,
        0xa1a08d48_e8c0_5379_b138_7eb3f8d5f5e6
    );

    #[repr(C)]
    pub struct ITextBoxTextChangingEventArgs_Vtbl {
        pub base__: IInspectable_Vtbl,
    }

    // 型だけが要る (イベントのデリゲートの IID を決めるため)。
    class!(
        TextBoxTextChangingEventArgs,
        ITextBoxTextChangingEventArgs,
        "Microsoft.UI.Xaml.Controls.TextBoxTextChangingEventArgs"
    );

    /// Adds a handler of `TextChanging`, which comes while the text changes (before
    /// it is drawn), for changes code makes too.
    pub fn text_changing(
        view: &TextBox,
        handler: &TypedEventHandler<TextBox, TextBoxTextChangingEventArgs>,
    ) -> Result<i64> {
        let this: ITextBox = view.cast()?;
        unsafe {
            let mut token = 0;
            (this.vtable().TextChanging)(this.as_raw(), handler.as_raw(), &mut token).map(|| token)
        }
    }

    // ------------------------------------------------------------- RichEditBox

    interface!(
        IRichEditBox,
        IRichEditBox_Vtbl,
        0x699163db_723d_5514_a8c9_2c64d99e1ea6
    );

    /// `IRichEditBox`'s vtable up to `Document`, in its order.
    #[repr(C)]
    pub struct IRichEditBox_Vtbl {
        pub base__: IInspectable_Vtbl,
        IsReadOnly: Unused,
        SetIsReadOnly: Unused,
        AcceptsReturn: Unused,
        SetAcceptsReturn: Unused,
        TextAlignment: Unused,
        SetTextAlignment: Unused,
        TextWrapping: Unused,
        SetTextWrapping: unsafe extern "system" fn(*mut c_void, TextWrapping) -> HRESULT,
        IsSpellCheckEnabled: Unused,
        SetIsSpellCheckEnabled: SetBool,
        IsTextPredictionEnabled: Unused,
        SetIsTextPredictionEnabled: SetBool,
        Document: GetObject,
    }

    interface!(
        IRichEditBoxFactory,
        IRichEditBoxFactory_Vtbl,
        0x7c993c60_f5b6_589f_bba8_b68b9713e4ae
    );

    #[repr(C)]
    pub struct IRichEditBoxFactory_Vtbl {
        pub base__: IInspectable_Vtbl,
        CreateInstance: unsafe extern "system" fn(
            *mut c_void,
            *mut c_void,
            *mut *mut c_void,
            *mut *mut c_void,
        ) -> HRESULT,
    }

    class!(
        RichEditBox,
        IRichEditBox,
        "Microsoft.UI.Xaml.Controls.RichEditBox"
    );

    impl RichEditBox {
        pub fn new() -> Result<RichEditBox> {
            let factory = windows_core::factory::<RichEditBox, IRichEditBoxFactory>()?;
            unsafe {
                let mut inner = core::ptr::null_mut();
                let mut result = core::ptr::null_mut();
                (factory.vtable().CreateInstance)(
                    factory.as_raw(),
                    core::ptr::null_mut(),
                    &mut inner,
                    &mut result,
                )
                .ok()?;
                // 合成しない (outer が null) ので、inner は返らない。
                Type::from_abi(result)
            }
        }

        pub fn set_text_wrapping(&self, value: TextWrapping) -> Result<()> {
            unsafe { (self.vtable().SetTextWrapping)(self.as_raw(), value).ok() }
        }

        pub fn set_is_spell_check_enabled(&self, value: bool) -> Result<()> {
            unsafe { (self.vtable().SetIsSpellCheckEnabled)(self.as_raw(), value).ok() }
        }

        pub fn set_is_text_prediction_enabled(&self, value: bool) -> Result<()> {
            unsafe { (self.vtable().SetIsTextPredictionEnabled)(self.as_raw(), value).ok() }
        }

        pub fn document(&self) -> Result<ITextDocument> {
            unsafe {
                let mut result = core::ptr::null_mut();
                (self.vtable().Document)(self.as_raw(), &mut result).ok()?;
                Type::from_abi(result)
            }
        }
    }

    // ------------------------------------------------- Microsoft.UI.Xaml.Media

    interface!(
        IFontFamily,
        IFontFamily_Vtbl,
        0x18fa5bc1_7294_527c_bb02_b213e0b3a2a3
    );

    #[repr(C)]
    pub struct IFontFamily_Vtbl {
        pub base__: IInspectable_Vtbl,
    }

    interface!(
        IFontFamilyFactory,
        IFontFamilyFactory_Vtbl,
        0x61b88a77_d0f9_5e9e_8c28_eda01fede22e
    );

    #[repr(C)]
    pub struct IFontFamilyFactory_Vtbl {
        pub base__: IInspectable_Vtbl,
        CreateInstanceWithName: unsafe extern "system" fn(
            *mut c_void,
            *mut c_void,
            *mut c_void,
            *mut *mut c_void,
            *mut *mut c_void,
        ) -> HRESULT,
    }

    class!(
        FontFamily,
        IFontFamily,
        "Microsoft.UI.Xaml.Media.FontFamily"
    );

    impl FontFamily {
        pub fn new(name: &HSTRING) -> Result<FontFamily> {
            let factory = windows_core::factory::<FontFamily, IFontFamilyFactory>()?;
            unsafe {
                let mut inner = core::ptr::null_mut();
                let mut result = core::ptr::null_mut();
                (factory.vtable().CreateInstanceWithName)(
                    factory.as_raw(),
                    core::mem::transmute_copy(name),
                    core::ptr::null_mut(),
                    &mut inner,
                    &mut result,
                )
                .ok()?;
                // 合成しない (outer が null) ので、inner は返らない。
                Type::from_abi(result)
            }
        }
    }

    // ------------------------------------------------------- Microsoft.UI.Text

    interface!(
        ITextDocument,
        ITextDocument_Vtbl,
        0x1149d57d_86a6_59dd_88d9_196f27bc5c85
    );

    /// `Microsoft.UI.Text.ITextDocument`'s vtable, in its order.
    #[repr(C)]
    pub struct ITextDocument_Vtbl {
        pub base__: IInspectable_Vtbl,
        CaretType: Unused,
        SetCaretType: Unused,
        DefaultTabStop: Unused,
        SetDefaultTabStop: Unused,
        Selection: Unused,
        UndoLimit: Unused,
        SetUndoLimit: Unused,
        CanCopy: Unused,
        CanPaste: Unused,
        CanRedo: Unused,
        CanUndo: Unused,
        ApplyDisplayUpdates: unsafe extern "system" fn(*mut c_void, *mut i32) -> HRESULT,
        BatchDisplayUpdates: unsafe extern "system" fn(*mut c_void, *mut i32) -> HRESULT,
        BeginUndoGroup: Unused,
        EndUndoGroup: Unused,
        GetDefaultCharacterFormat: Unused,
        GetDefaultParagraphFormat: GetObject,
        GetRange: unsafe extern "system" fn(*mut c_void, i32, i32, *mut *mut c_void) -> HRESULT,
        GetRangeFromPoint: Unused,
        GetText: Unused,
        LoadFromStream: Unused,
        Redo: Unused,
        SaveToStream: Unused,
        SetDefaultCharacterFormat: Unused,
        SetDefaultParagraphFormat: Unused,
        SetText: Unused,
        Undo: Unused,
        AlignmentIncludesTrailingWhitespace: Unused,
        SetAlignmentIncludesTrailingWhitespace: Unused,
        IgnoreTrailingCharacterSpacing: Unused,
        SetIgnoreTrailingCharacterSpacing: Unused,
        ClearUndoRedoHistory: Call,
    }

    impl ITextDocument {
        pub fn batch_display_updates(&self) -> Result<i32> {
            unsafe {
                let mut count = 0;
                (self.vtable().BatchDisplayUpdates)(self.as_raw(), &mut count).map(|| count)
            }
        }

        pub fn apply_display_updates(&self) -> Result<i32> {
            unsafe {
                let mut count = 0;
                (self.vtable().ApplyDisplayUpdates)(self.as_raw(), &mut count).map(|| count)
            }
        }

        pub fn get_default_paragraph_format(&self) -> Result<ITextParagraphFormat> {
            unsafe {
                let mut result = core::ptr::null_mut();
                (self.vtable().GetDefaultParagraphFormat)(self.as_raw(), &mut result).ok()?;
                Type::from_abi(result)
            }
        }

        pub fn get_range(&self, start: i32, end: i32) -> Result<ITextRange> {
            unsafe {
                let mut result = core::ptr::null_mut();
                (self.vtable().GetRange)(self.as_raw(), start, end, &mut result).ok()?;
                Type::from_abi(result)
            }
        }

        pub fn clear_undo_redo_history(&self) -> Result<()> {
            unsafe { (self.vtable().ClearUndoRedoHistory)(self.as_raw()).ok() }
        }
    }

    interface!(
        ITextRange,
        ITextRange_Vtbl,
        0x06d4abcf_0c06_5d12_a743_85537efd09ea
    );

    /// `Microsoft.UI.Text.ITextRange`'s vtable up to `Text`, in its order.
    #[repr(C)]
    pub struct ITextRange_Vtbl {
        pub base__: IInspectable_Vtbl,
        Character: Unused,
        SetCharacter: Unused,
        CharacterFormat: GetObject,
        SetCharacterFormat: SetObject,
        FormattedText: Unused,
        SetFormattedText: Unused,
        EndPosition: Unused,
        SetEndPosition: Unused,
        Gravity: Unused,
        SetGravity: Unused,
        Length: Unused,
        Link: Unused,
        SetLink: Unused,
        ParagraphFormat: GetObject,
        SetParagraphFormat: SetObject,
        StartPosition: Unused,
        SetStartPosition: Unused,
        StoryLength: Unused,
        Text: Unused,
        SetText: SetObject,
        CanPaste: Unused,
        ChangeCase: Unused,
        Collapse: Unused,
        Copy: Unused,
        Cut: Unused,
        Delete: Unused,
        EndOf: Unused,
        Expand: Unused,
        FindText: Unused,
        GetCharacterUtf32: Unused,
        GetClone: Unused,
        GetIndex: Unused,
        GetPoint: Unused,
        GetRect: unsafe extern "system" fn(
            *mut c_void,
            u32,
            *mut windows::Foundation::Rect,
            *mut i32,
        ) -> HRESULT,
    }

    impl ITextRange {
        pub fn character_format(&self) -> Result<ITextCharacterFormat> {
            unsafe {
                let mut result = core::ptr::null_mut();
                (self.vtable().CharacterFormat)(self.as_raw(), &mut result).ok()?;
                Type::from_abi(result)
            }
        }

        pub fn set_character_format(&self, format: &ITextCharacterFormat) -> Result<()> {
            unsafe { (self.vtable().SetCharacterFormat)(self.as_raw(), format.as_raw()).ok() }
        }

        pub fn set_paragraph_format(&self, format: &ITextParagraphFormat) -> Result<()> {
            unsafe { (self.vtable().SetParagraphFormat)(self.as_raw(), format.as_raw()).ok() }
        }

        /// The rectangle the range takes on screen, in the control's coordinates.
        pub fn get_rect(&self) -> Result<windows::Foundation::Rect> {
            unsafe {
                let mut rect = windows::Foundation::Rect::default();
                let mut hit = 0;
                (self.vtable().GetRect)(self.as_raw(), 0, &mut rect, &mut hit).map(|| rect)
            }
        }

        /// Replaces the range's text.
        pub fn set_text(&self, text: &HSTRING) -> Result<()> {
            unsafe { (self.vtable().SetText)(self.as_raw(), core::mem::transmute_copy(text)).ok() }
        }
    }

    interface!(
        ITextCharacterFormat,
        ITextCharacterFormat_Vtbl,
        0xf5710050_98e5_5788_b1e3_32191eebf94d
    );

    /// `Microsoft.UI.Text.ITextCharacterFormat`'s vtable up to `SetForegroundColor`,
    /// in its order.
    #[repr(C)]
    pub struct ITextCharacterFormat_Vtbl {
        pub base__: IInspectable_Vtbl,
        AllCaps: Unused,
        SetAllCaps: Unused,
        BackgroundColor: Unused,
        SetBackgroundColor: Unused,
        Bold: Unused,
        SetBold: Unused,
        FontStretch: Unused,
        SetFontStretch: Unused,
        FontStyle: Unused,
        SetFontStyle: Unused,
        ForegroundColor: unsafe extern "system" fn(*mut c_void, *mut Color) -> HRESULT,
        SetForegroundColor: unsafe extern "system" fn(*mut c_void, Color) -> HRESULT,
    }

    impl ITextCharacterFormat {
        pub fn foreground_color(&self) -> Result<Color> {
            unsafe {
                let mut result = Color::default();
                (self.vtable().ForegroundColor)(self.as_raw(), &mut result).map(|| result)
            }
        }

        pub fn set_foreground_color(&self, color: Color) -> Result<()> {
            unsafe { (self.vtable().SetForegroundColor)(self.as_raw(), color).ok() }
        }
    }

    interface!(
        ITextParagraphFormat,
        ITextParagraphFormat_Vtbl,
        0x219b6cdf_0d0b_5701_b8a1_6c906b3ebbe1
    );

    /// `Microsoft.UI.Text.ITextParagraphFormat`'s vtable up to `SetLineSpacing`: 42
    /// members come before `GetClone`.
    #[repr(C)]
    pub struct ITextParagraphFormat_Vtbl {
        pub base__: IInspectable_Vtbl,
        before: [Unused; 42],
        GetClone: GetObject,
        GetTab: Unused,
        IsEqual: Unused,
        SetClone: Unused,
        SetIndents: Unused,
        SetLineSpacing: unsafe extern "system" fn(*mut c_void, i32, f32) -> HRESULT,
    }

    /// `LineSpacingRule.Single`: a line is as high as its fonts need.
    pub const SINGLE: i32 = 1;
    /// `LineSpacingRule.Exactly`: a line is as high as the spacing, whatever its fonts.
    pub const EXACTLY: i32 = 5;

    impl ITextParagraphFormat {
        pub fn get_clone(&self) -> Result<ITextParagraphFormat> {
            unsafe {
                let mut result = core::ptr::null_mut();
                (self.vtable().GetClone)(self.as_raw(), &mut result).ok()?;
                Type::from_abi(result)
            }
        }

        /// The line spacing, by a `LineSpacingRule` and a spacing in points.
        pub fn set_line_spacing(&self, rule: i32, spacing: f32) -> Result<()> {
            unsafe { (self.vtable().SetLineSpacing)(self.as_raw(), rule, spacing).ok() }
        }
    }
}
