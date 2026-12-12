//! Windows: WinUI 3's `RichEditBox`, colored through its text document.
//!
//! naui-winui3's projection has neither `RichEditBox` nor `Microsoft.UI.Text`, so
//! the few members used here are projected by hand in [`abi`]: the IIDs and the
//! order of the vtables are those `windows-bindgen` 0.62 writes from
//! `Microsoft.UI.Xaml.winmd` and `Microsoft.UI.Text.winmd` (Windows App SDK 2.3).
//!
//! The document holds paragraphs ending in `\r`, which [`read_text`] turns into
//! `\n`; the two are one UTF-16 unit each, so positions in the text read with `\n`
//! are positions in the document. After each change of the text (`TextChanged`,
//! which also comes for changes of format only, told apart by comparing the text)
//! the lines it reaches are given the document's default format (dropping what a
//! paste from a rich source brought) and the foreground colors of their kinds, in a
//! palette for the control's light or dark theme, painted again when the theme
//! changes. Nothing is colored while the IME composes (`TextCompositionStarted` to
//! `TextCompositionEnded`).
//!
//! Format changes go into a rich edit's undo history like typing does. When the
//! document answers the Text Object Model's `ITextDocument`, undo is suspended
//! while coloring (`Undo(tomSuspend)` and `Undo(tomResume)`), so undo takes back
//! what was typed.
//!
//! The event handlers hold the shared [`State`], which holds nothing of the
//! control's (they take the document from the control that sends the event), so the
//! control keeps coloring and reporting when the `CodeEditor` is dropped, with no
//! cycle through it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::thread::ThreadId;

use naui::{Error, NativeHost, Result, Ui};
use naui_winui3::Microsoft::UI::Xaml::Controls::Control;
use naui_winui3::Microsoft::UI::Xaml::{
    DependencyObject, ElementTheme, FrameworkElement, RoutedEventHandler, TextWrapping, UIElement,
};
use windows::Foundation::TypedEventHandler;
use windows::UI::Color;
use windows_core::{IInspectable, Interface, HSTRING};

use crate::highlight::{find_syntax, paint_utf16, Highlighter, Kind};
use crate::Events;

use abi::{
    FontFamily, ITextDocument, RichEditBox, TextCompositionEndedEventArgs,
    TextCompositionStartedEventArgs, TomDocument,
};

pub(crate) struct Platform {
    view: RichEditBox,
    state: Rc<State>,
}

struct State {
    events: Rc<Events>,
    highlighter: RefCell<Highlighter>,
    /// The text as last seen, to tell a change of the text from one of format only.
    text: RefCell<String>,
    /// Whether the IME is composing.
    composing: Cell<bool>,
    dark: Cell<bool>,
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

/// The plain text's color, which `TextControlForeground` has in WinUI's themes.
fn plain(dark: bool) -> Color {
    if dark {
        rgb(0xffffff)
    } else {
        rgb(0x1b1b1b)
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

/// The document's text with `\n` for its paragraph marks, without the final one the
/// document always has.
fn read_text(document: &ITextDocument) -> String {
    let Ok(mut text) = document.get_text() else {
        return String::new();
    };
    // GetText が最後の段落記号まで返したときだけ 1 つ落とす (文書の長さで見分ける)。
    let story = document
        .get_range(0, 0)
        .and_then(|range| range.story_length())
        .unwrap_or(i32::MAX);
    if text.ends_with('\r') && text.encode_utf16().count() as i32 >= story {
        text.pop();
    }
    text.replace('\r', "\n")
}

/// Runs `f` with the control writable. A read-only `RichEditBox` refuses changes
/// from code as well as from the user (the document's `SetText` leaves the text as
/// it was), so read-only is lifted for a moment while code sets the text and its
/// colors.
fn writable(view: &RichEditBox, f: impl FnOnce()) {
    let read_only = view.is_read_only().unwrap_or(false);
    if read_only {
        let _ = view.set_is_read_only(false);
    }
    f();
    if read_only {
        let _ = view.set_is_read_only(true);
    }
}

fn is_dark(element: &FrameworkElement) -> bool {
    element
        .ActualTheme()
        .is_ok_and(|theme| theme == ElementTheme::Dark)
}

impl State {
    /// Runs `f` with undo suspended, where the document allows it.
    fn without_undo(document: &ITextDocument, f: impl FnOnce()) {
        let tom = document.cast::<TomDocument>().ok();
        let suspended = tom.as_ref().is_some_and(|tom| tom.suspend_undo().is_ok());
        let _ = document.batch_display_updates();
        f();
        let _ = document.apply_display_updates();
        if suspended {
            if let Some(tom) = &tom {
                let _ = tom.resume_undo();
            }
        }
    }

    /// Colors what changed since the highlighter last saw `text`.
    fn paint(&self, document: &ITextDocument, text: &str) {
        if self.composing.get() {
            return;
        }
        let Some(paint) = self.highlighter.borrow_mut().update(text) else {
            return;
        };
        let paint = paint_utf16(text, &paint);
        let dark = self.dark.get();
        // 既定の書式 (等幅のフォント) に色だけ変えて当てる。貼り付けで入った
        // フォントや太字も、塗り直す範囲では落ちる。
        let Ok(format) = document.get_default_character_format() else {
            return;
        };
        let apply = |start: usize, end: usize, color: Color| {
            if start >= end {
                return;
            }
            if let Ok(range) = document.get_range(start as i32, end as i32) {
                if format.set_foreground_color(color).is_ok() {
                    let _ = range.set_character_format(&format);
                }
            }
        };
        State::without_undo(document, || {
            apply(paint.range.start, paint.range.end, plain(dark));
            for (range, kind) in &paint.spans {
                apply(range.start, range.end, color(*kind, dark));
            }
        });
    }

    /// Colors everything again, after the theme, the language or the whole text
    /// changed.
    fn repaint(&self, document: &ITextDocument) {
        self.highlighter.borrow_mut().invalidate();
        let text = self.text.borrow().clone();
        self.paint(document, &text);
    }

    /// `TextChanged`: reports and colors a change of the text.
    fn text_changed(&self, document: &ITextDocument) {
        let text = read_text(document);
        if *self.text.borrow() == text {
            // 書式だけの変更 (色を塗ったときなど) か、set_text の入れ替え。
            return;
        }
        *self.text.borrow_mut() = text.clone();
        self.paint(document, &text);
        self.events.changed(&text);
    }
}

impl Platform {
    pub(crate) fn new(_ui: &Ui, host: &NativeHost, events: Rc<Events>) -> Result<Platform> {
        let view = RichEditBox::new().map_err(error)?;
        // コードは打ったとおりに残す: 折り返し・綴りの検査・予測入力・書式のショート
        // カット (Ctrl+B など) をやめ、コピーは書式なしにする。
        let _ = view.set_text_wrapping(TextWrapping::NoWrap);
        let _ = view.set_is_spell_check_enabled(false);
        let _ = view.set_is_text_prediction_enabled(false);
        let _ = view.set_disabled_formatting_accelerators(u32::MAX);
        let _ = view.set_clipboard_copy_format_plain_text();
        // 等幅のフォント (Windows に必ずある Consolas)。文書の既定の書式に名前を
        // 入れても、テンプレートが当たるときにコントロールの FontFamily で上書き
        // されるので、コントロールの側に指定する。
        if let (Ok(property), Ok(font)) = (
            Control::FontFamilyProperty(),
            FontFamily::new(&HSTRING::from("Consolas")),
        ) {
            let _ = view
                .cast::<DependencyObject>()
                .and_then(|object| object.SetValue(&property, &font));
        }

        let element: FrameworkElement = view.cast().map_err(error)?;
        let state = Rc::new(State {
            events,
            highlighter: RefCell::new(Highlighter::new()),
            text: RefCell::new(String::new()),
            composing: Cell::new(false),
            dark: Cell::new(is_dark(&element)),
        });

        let changed = UiThread::new(state.clone());
        view.text_changed(&RoutedEventHandler::new(move |sender, _| {
            let document = sender
                .as_ref()
                .and_then(|sender| sender.cast::<RichEditBox>().ok())
                .and_then(|view| view.document().ok());
            if let Some(document) = document {
                changed.get().text_changed(&document);
            }
            Ok(())
        }))
        .map_err(error)?;

        let started = UiThread::new(state.clone());
        view.text_composition_started(&TypedEventHandler::<
            RichEditBox,
            TextCompositionStartedEventArgs,
        >::new(move |_, _| {
            started.get().composing.set(true);
            Ok(())
        }))
        .map_err(error)?;

        let ended = UiThread::new(state.clone());
        view.text_composition_ended(&TypedEventHandler::<
            RichEditBox,
            TextCompositionEndedEventArgs,
        >::new(move |sender, _| {
            let state = ended.get();
            state.composing.set(false);
            // 確定した文字を塗る (変換中の TextChanged では塗らなかった)。
            if let Some(document) = sender.as_ref().and_then(|view| view.document().ok()) {
                let text = read_text(&document);
                state.paint(&document, &text);
            }
            Ok(())
        }))
        .map_err(error)?;

        let themed = UiThread::new(state.clone());
        element
            .ActualThemeChanged(&TypedEventHandler::<FrameworkElement, IInspectable>::new(
                move |sender, _| {
                    let state = themed.get();
                    let Some(element) = sender.as_ref() else {
                        return Ok(());
                    };
                    let dark = is_dark(element);
                    if state.dark.replace(dark) != dark {
                        if let Ok(view) = element.cast::<RichEditBox>() {
                            if let Ok(document) = view.document() {
                                writable(&view, || state.repaint(&document));
                            }
                        }
                    }
                    Ok(())
                },
            ))
            .map_err(error)?;

        let element: UIElement = view.cast().map_err(error)?;
        host.backend().set_hosted_element(Some(&element));
        Ok(Platform { view, state })
    }

    pub(crate) fn events(&self) -> &Events {
        &self.state.events
    }

    fn document(&self) -> Option<ITextDocument> {
        self.view.document().ok()
    }

    pub(crate) fn text(&self) -> String {
        self.document()
            .map(|document| read_text(&document))
            .unwrap_or_default()
    }

    pub(crate) fn set_text(&self, text: &str) {
        let Some(document) = self.document() else {
            return;
        };
        // 先に覚えておけば、続く TextChanged は変更として知らせない。
        *self.state.text.borrow_mut() = text.to_string();
        writable(&self.view, || {
            let _ = document.set_text(&HSTRING::from(text.replace('\n', "\r").as_str()));
            // 文書を入れ替えたので、取り消しの履歴も消す。
            let _ = document.clear_undo_redo_history();
            self.state.repaint(&document);
        });
    }

    pub(crate) fn set_language(&self, language: Option<&str>) {
        let syntax = language.and_then(find_syntax);
        self.state.highlighter.borrow_mut().set_syntax(syntax);
        if let Some(document) = self.document() {
            writable(&self.view, || self.state.repaint(&document));
        }
    }

    pub(crate) fn set_read_only(&self, read_only: bool) {
        let _ = self.view.set_is_read_only(read_only);
    }

    pub(crate) fn is_read_only(&self) -> bool {
        self.view.is_read_only().unwrap_or(false)
    }

    pub(crate) fn enter_text(&self, text: &str) {
        // 全体を選んで打ち込む。打った文字と同じく取り消せて、TextChanged も来る。
        let Some(document) = self.document() else {
            return;
        };
        let Ok(selection) = document.selection() else {
            return;
        };
        let length = selection.story_length().unwrap_or(i32::MAX);
        let _ = selection.set_range(0, length);
        let _ = selection.type_text(&HSTRING::from(text.replace('\n', "\r").as_str()));
        // TextChanged は後から来ることがあるので、ここで片付けて on_change を呼ぶ。
        self.state.text_changed(&document);
    }

    pub(crate) fn undo(&self) {
        if let Some(document) = self.document() {
            let _ = document.undo();
            self.state.text_changed(&document);
        }
    }

    pub(crate) fn redo(&self) {
        if let Some(document) = self.document() {
            let _ = document.redo();
            self.state.text_changed(&document);
        }
    }

    pub(crate) fn is_colored(&self, index: usize) -> bool {
        let Some(document) = self.document() else {
            return false;
        };
        let text = read_text(&document);
        let Some(offset) = text.char_indices().nth(index).map(|(byte, _)| byte) else {
            return false;
        };
        let at = text[..offset].encode_utf16().count() as i32;
        let Ok(color) = document
            .get_range(at, at + 1)
            .and_then(|range| range.character_format())
            .and_then(|format| format.foreground_color())
        else {
            return false;
        };
        color != plain(self.state.dark.get())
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

/// The members of `RichEditBox` and `Microsoft.UI.Text` used here, projected by
/// hand, and the Text Object Model's `ITextDocument` (a COM interface of rich edit).
#[allow(non_snake_case, non_camel_case_types, clippy::upper_case_acronyms)]
mod abi {
    use std::ffi::c_void;

    use naui_winui3::Microsoft::UI::Xaml::{RoutedEventHandler, TextWrapping};
    use windows::Foundation::TypedEventHandler;
    use windows::UI::Color;
    use windows_core::{
        IInspectable, IInspectable_Vtbl, IUnknown, IUnknown_Vtbl, Interface, Result, RuntimeName,
        RuntimeType, Type, HRESULT, HSTRING,
    };

    type Unused = usize;
    type Event = unsafe extern "system" fn(*mut c_void, *mut c_void, *mut i64) -> HRESULT;
    type GetObject = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT;
    type SetObject = unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT;
    type GetBool = unsafe extern "system" fn(*mut c_void, *mut bool) -> HRESULT;
    type SetBool = unsafe extern "system" fn(*mut c_void, bool) -> HRESULT;
    type SetI32 = unsafe extern "system" fn(*mut c_void, i32) -> HRESULT;
    type SetU32 = unsafe extern "system" fn(*mut c_void, u32) -> HRESULT;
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

    // ------------------------------------------------------------- RichEditBox

    interface!(
        IRichEditBox,
        IRichEditBox_Vtbl,
        0x699163db_723d_5514_a8c9_2c64d99e1ea6
    );

    /// `IRichEditBox`'s vtable up to `ClipboardCopyFormat`, in its order. Slots not
    /// used are left as `usize`.
    #[repr(C)]
    pub struct IRichEditBox_Vtbl {
        pub base__: IInspectable_Vtbl,
        IsReadOnly: GetBool,
        SetIsReadOnly: SetBool,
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
        InputScope: Unused,
        SetInputScope: Unused,
        Header: Unused,
        SetHeader: Unused,
        HeaderTemplate: Unused,
        SetHeaderTemplate: Unused,
        PlaceholderText: Unused,
        SetPlaceholderText: Unused,
        SelectionHighlightColor: Unused,
        SetSelectionHighlightColor: Unused,
        PreventKeyboardDisplayOnProgrammaticFocus: Unused,
        SetPreventKeyboardDisplayOnProgrammaticFocus: Unused,
        IsColorFontEnabled: Unused,
        SetIsColorFontEnabled: Unused,
        SelectionHighlightColorWhenNotFocused: Unused,
        SetSelectionHighlightColorWhenNotFocused: Unused,
        MaxLength: Unused,
        SetMaxLength: Unused,
        HorizontalTextAlignment: Unused,
        SetHorizontalTextAlignment: Unused,
        CharacterCasing: Unused,
        SetCharacterCasing: Unused,
        DisabledFormattingAccelerators: Unused,
        SetDisabledFormattingAccelerators: SetU32,
        TextDocument: Unused,
        SelectionFlyout: Unused,
        SetSelectionFlyout: Unused,
        ProofingMenuFlyout: Unused,
        Description: Unused,
        SetDescription: Unused,
        TextChanged: Event,
        RemoveTextChanged: Unused,
        SelectionChanged: Unused,
        RemoveSelectionChanged: Unused,
        ContextMenuOpening: Unused,
        RemoveContextMenuOpening: Unused,
        Paste: Unused,
        RemovePaste: Unused,
        TextCompositionStarted: Event,
        RemoveTextCompositionStarted: Unused,
        TextCompositionChanged: Unused,
        RemoveTextCompositionChanged: Unused,
        TextCompositionEnded: Event,
        RemoveTextCompositionEnded: Unused,
        CopyingToClipboard: Unused,
        RemoveCopyingToClipboard: Unused,
        CuttingToClipboard: Unused,
        RemoveCuttingToClipboard: Unused,
        SelectionChanging: Unused,
        RemoveSelectionChanging: Unused,
        GetLinguisticAlternativesAsync: Unused,
        TextReadingOrder: Unused,
        SetTextReadingOrder: Unused,
        ClipboardCopyFormat: Unused,
        SetClipboardCopyFormat: SetI32,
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

        pub fn is_read_only(&self) -> Result<bool> {
            unsafe {
                let mut result = false;
                (self.vtable().IsReadOnly)(self.as_raw(), &mut result).map(|| result)
            }
        }

        pub fn set_is_read_only(&self, value: bool) -> Result<()> {
            unsafe { (self.vtable().SetIsReadOnly)(self.as_raw(), value).ok() }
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

        /// `DisabledFormattingAccelerators`, a set of flags (`u32::MAX` is `All`).
        pub fn set_disabled_formatting_accelerators(&self, value: u32) -> Result<()> {
            unsafe { (self.vtable().SetDisabledFormattingAccelerators)(self.as_raw(), value).ok() }
        }

        /// `ClipboardCopyFormat` to `RichEditClipboardFormat.PlainText`.
        pub fn set_clipboard_copy_format_plain_text(&self) -> Result<()> {
            unsafe { (self.vtable().SetClipboardCopyFormat)(self.as_raw(), 1).ok() }
        }

        pub fn document(&self) -> Result<ITextDocument> {
            unsafe {
                let mut result = core::ptr::null_mut();
                (self.vtable().Document)(self.as_raw(), &mut result).ok()?;
                Type::from_abi(result)
            }
        }

        fn add(&self, slot: Event, handler: *mut c_void) -> Result<i64> {
            unsafe {
                let mut token = 0;
                slot(self.as_raw(), handler, &mut token).map(|| token)
            }
        }

        pub fn text_changed(&self, handler: &RoutedEventHandler) -> Result<i64> {
            self.add(self.vtable().TextChanged, handler.as_raw())
        }

        pub fn text_composition_started(
            &self,
            handler: &TypedEventHandler<RichEditBox, TextCompositionStartedEventArgs>,
        ) -> Result<i64> {
            self.add(self.vtable().TextCompositionStarted, handler.as_raw())
        }

        pub fn text_composition_ended(
            &self,
            handler: &TypedEventHandler<RichEditBox, TextCompositionEndedEventArgs>,
        ) -> Result<i64> {
            self.add(self.vtable().TextCompositionEnded, handler.as_raw())
        }
    }

    interface!(
        ITextCompositionStartedEventArgs,
        ITextCompositionStartedEventArgs_Vtbl,
        0xa604ff71_5d44_5859_8d71_72030ed78bc8
    );

    #[repr(C)]
    pub struct ITextCompositionStartedEventArgs_Vtbl {
        pub base__: IInspectable_Vtbl,
    }

    // 型だけが要る (イベントのデリゲートの IID を決めるため)。
    class!(
        TextCompositionStartedEventArgs,
        ITextCompositionStartedEventArgs,
        "Microsoft.UI.Xaml.Controls.TextCompositionStartedEventArgs"
    );

    interface!(
        ITextCompositionEndedEventArgs,
        ITextCompositionEndedEventArgs_Vtbl,
        0x19d0a5c5_8d0f_5118_8c30_e709326f1283
    );

    #[repr(C)]
    pub struct ITextCompositionEndedEventArgs_Vtbl {
        pub base__: IInspectable_Vtbl,
    }

    class!(
        TextCompositionEndedEventArgs,
        ITextCompositionEndedEventArgs,
        "Microsoft.UI.Xaml.Controls.TextCompositionEndedEventArgs"
    );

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
        Selection: GetObject,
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
        GetDefaultCharacterFormat: GetObject,
        GetDefaultParagraphFormat: Unused,
        GetRange: unsafe extern "system" fn(*mut c_void, i32, i32, *mut *mut c_void) -> HRESULT,
        GetRangeFromPoint: Unused,
        GetText: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HRESULT,
        LoadFromStream: Unused,
        Redo: Call,
        SaveToStream: Unused,
        SetDefaultCharacterFormat: SetObject,
        SetDefaultParagraphFormat: Unused,
        SetText: unsafe extern "system" fn(*mut c_void, u32, *mut c_void) -> HRESULT,
        Undo: Call,
        AlignmentIncludesTrailingWhitespace: Unused,
        SetAlignmentIncludesTrailingWhitespace: Unused,
        IgnoreTrailingCharacterSpacing: Unused,
        SetIgnoreTrailingCharacterSpacing: Unused,
        ClearUndoRedoHistory: Call,
    }

    impl ITextDocument {
        pub fn selection(&self) -> Result<ITextSelection> {
            unsafe {
                let mut result = core::ptr::null_mut();
                (self.vtable().Selection)(self.as_raw(), &mut result).ok()?;
                Type::from_abi(result)
            }
        }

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

        pub fn get_default_character_format(&self) -> Result<ITextCharacterFormat> {
            unsafe {
                let mut result = core::ptr::null_mut();
                (self.vtable().GetDefaultCharacterFormat)(self.as_raw(), &mut result).ok()?;
                Type::from_abi(result)
            }
        }

        pub fn set_default_character_format(&self, format: &ITextCharacterFormat) -> Result<()> {
            unsafe {
                (self.vtable().SetDefaultCharacterFormat)(self.as_raw(), format.as_raw()).ok()
            }
        }

        pub fn get_range(&self, start: i32, end: i32) -> Result<ITextRange> {
            unsafe {
                let mut result = core::ptr::null_mut();
                (self.vtable().GetRange)(self.as_raw(), start, end, &mut result).ok()?;
                Type::from_abi(result)
            }
        }

        /// The text, with `TextGetOptions.None` (paragraphs end in `\r`, without the
        /// final paragraph mark the document always has).
        pub fn get_text(&self) -> Result<String> {
            unsafe {
                let mut result = core::mem::MaybeUninit::<HSTRING>::zeroed();
                (self.vtable().GetText)(self.as_raw(), 0, result.as_mut_ptr().cast()).ok()?;
                Ok(result.assume_init().to_string())
            }
        }

        /// Replaces the text, with `TextSetOptions.None`.
        pub fn set_text(&self, text: &HSTRING) -> Result<()> {
            unsafe {
                (self.vtable().SetText)(self.as_raw(), 0, core::mem::transmute_copy(text)).ok()
            }
        }

        pub fn undo(&self) -> Result<()> {
            unsafe { (self.vtable().Undo)(self.as_raw()).ok() }
        }

        pub fn redo(&self) -> Result<()> {
            unsafe { (self.vtable().Redo)(self.as_raw()).ok() }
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

    /// `Microsoft.UI.Text.ITextRange`'s vtable up to `SetRange`, in its order.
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
        ParagraphFormat: Unused,
        SetParagraphFormat: Unused,
        StartPosition: Unused,
        SetStartPosition: Unused,
        StoryLength: unsafe extern "system" fn(*mut c_void, *mut i32) -> HRESULT,
        Text: Unused,
        SetText: Unused,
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
        GetRect: Unused,
        GetText: Unused,
        GetTextViaStream: Unused,
        InRange: Unused,
        InsertImage: Unused,
        InStory: Unused,
        IsEqual: Unused,
        Move: Unused,
        MoveEnd: Unused,
        MoveStart: Unused,
        Paste: Unused,
        ScrollIntoView: Unused,
        MatchSelection: Unused,
        SetIndex: Unused,
        SetPoint: Unused,
        SetRange: unsafe extern "system" fn(*mut c_void, i32, i32) -> HRESULT,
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

        pub fn story_length(&self) -> Result<i32> {
            unsafe {
                let mut result = 0;
                (self.vtable().StoryLength)(self.as_raw(), &mut result).map(|| result)
            }
        }

        pub fn set_range(&self, start: i32, end: i32) -> Result<()> {
            unsafe { (self.vtable().SetRange)(self.as_raw(), start, end).ok() }
        }
    }

    interface!(
        ITextSelection,
        ITextSelection_Vtbl,
        0x8f5e6cb1_2b04_589f_bd24_54e5cd8dd399
    );

    /// `Microsoft.UI.Text.ITextSelection`'s vtable, in its order. The selection is
    /// also an `ITextRange`.
    #[repr(C)]
    pub struct ITextSelection_Vtbl {
        pub base__: IInspectable_Vtbl,
        Options: Unused,
        SetOptions: Unused,
        Type: Unused,
        EndKey: Unused,
        HomeKey: Unused,
        MoveDown: Unused,
        MoveLeft: Unused,
        MoveRight: Unused,
        MoveUp: Unused,
        TypeText: SetObject,
    }

    impl ITextSelection {
        fn range(&self) -> Result<ITextRange> {
            self.cast()
        }

        pub fn story_length(&self) -> Result<i32> {
            self.range()?.story_length()
        }

        pub fn set_range(&self, start: i32, end: i32) -> Result<()> {
            self.range()?.set_range(start, end)
        }

        /// Types `text` over the selection, as the keyboard does.
        pub fn type_text(&self, text: &HSTRING) -> Result<()> {
            unsafe { (self.vtable().TypeText)(self.as_raw(), core::mem::transmute_copy(text)).ok() }
        }
    }

    interface!(
        ITextCharacterFormat,
        ITextCharacterFormat_Vtbl,
        0xf5710050_98e5_5788_b1e3_32191eebf94d
    );

    /// `Microsoft.UI.Text.ITextCharacterFormat`'s vtable up to `SetName`, in its order.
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
        Hidden: Unused,
        SetHidden: Unused,
        Italic: Unused,
        SetItalic: Unused,
        Kerning: Unused,
        SetKerning: Unused,
        LanguageTag: Unused,
        SetLanguageTag: Unused,
        LinkType: Unused,
        Name: Unused,
        SetName: SetObject,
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

        /// The font's name.
        pub fn set_name(&self, name: &HSTRING) -> Result<()> {
            unsafe { (self.vtable().SetName)(self.as_raw(), core::mem::transmute_copy(name)).ok() }
        }
    }

    // ---------------------------------------------- the Text Object Model (COM)

    windows_core::imp::define_interface!(
        TomDocument,
        TomDocument_Vtbl,
        0x8cc497c0_a1df_11ce_8098_00aa0047be5d
    );

    /// TOM's `ITextDocument` (tom.h), an `IDispatch` interface, up to `Undo`.
    #[repr(C)]
    pub struct TomDocument_Vtbl {
        pub base__: IUnknown_Vtbl,
        GetTypeInfoCount: Unused,
        GetTypeInfo: Unused,
        GetIDsOfNames: Unused,
        Invoke: Unused,
        GetName: Unused,
        GetSelection: Unused,
        GetStoryCount: Unused,
        GetStoryRanges: Unused,
        GetSaved: Unused,
        SetSaved: Unused,
        GetDefaultTabStop: Unused,
        SetDefaultTabStop: Unused,
        New: Unused,
        Open: Unused,
        Save: Unused,
        Freeze: Unused,
        Unfreeze: Unused,
        BeginEditCollection: Unused,
        EndEditCollection: Unused,
        Undo: unsafe extern "system" fn(*mut c_void, i32, *mut i32) -> HRESULT,
    }

    /// `tomSuspend` and `tomResume`, the counts `Undo` takes to stop and start
    /// recording changes for undo.
    const TOM_SUSPEND: i32 = -9999995;
    const TOM_RESUME: i32 = -9999994;

    impl TomDocument {
        pub fn suspend_undo(&self) -> Result<()> {
            unsafe {
                let mut count = 0;
                (self.vtable().Undo)(self.as_raw(), TOM_SUSPEND, &mut count).ok()
            }
        }

        pub fn resume_undo(&self) -> Result<()> {
            unsafe {
                let mut count = 0;
                (self.vtable().Undo)(self.as_raw(), TOM_RESUME, &mut count).ok()
            }
        }
    }
}
