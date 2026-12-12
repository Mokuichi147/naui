//! Windows: WinUI 3's `TextBox`, plain text like the Web's `<textarea>`.
//!
//! The text is not colored on Windows yet. A `RichEditBox` can show colors, but its
//! document records each change of format in the undo history as it does typing,
//! and WinUI 3's document answers neither the Text Object Model's `ITextDocument`
//! (whose `Undo(tomSuspend)` stops that recording) nor a lower `UndoLimit`: colored
//! as the user typed, Ctrl+Z took back colors and hardly any text, and redo was lost
//! to the next coloring. A `TextBox` holds plain text only, so a paste from a rich
//! source brings no fonts or bold, and its undo is the user's typing alone.
//!
//! The `TextBox` holds lines ending in `\r`, turned into `\n` when read. Its
//! `TextChanged` comes after each change (later, not while the text is being set),
//! for changes code makes too: the text last seen tells the user's changes from
//! those of [`Platform::set_text`]. Tab inserts a tab, as in the other platforms'
//! code editors, instead of moving the focus on. Tab with a modifier is left to the
//! `TextBox`: Shift+Tab moves the focus back, Ctrl+Tab inserts a tab of its own.
//!
//! The event handlers hold the shared [`State`], which holds nothing of the control's
//! (they take the control from the event), so the control keeps reporting when the
//! `CodeEditor` is dropped, with no cycle through it.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::thread::ThreadId;

use naui::{Error, NativeHost, Result, Ui};
use naui_winui3::Microsoft::UI::Xaml::Controls::{
    Control, ScrollBarVisibility, ScrollViewer, TextBox, TextChangedEventHandler,
};
use naui_winui3::Microsoft::UI::Xaml::Input::KeyEventHandler;
use naui_winui3::Microsoft::UI::Xaml::{DependencyObject, TextWrapping, UIElement};
use windows::System::VirtualKey;
use windows_core::{Interface, HSTRING};

use crate::Events;

use abi::FontFamily;

pub(crate) struct Platform {
    view: TextBox,
    state: Rc<State>,
}

struct State {
    events: Rc<Events>,
    /// The text as last seen, to tell the user's changes from `set_text`'s.
    text: RefCell<String>,
}

fn error(what: impl std::fmt::Display) -> Error {
    Error::new("CodeEditor", what.to_string())
}

/// The control's text with `\n` for its line breaks.
fn read_text(view: &TextBox) -> String {
    view.Text()
        .map(|text| text.to_string().replace('\r', "\n"))
        .unwrap_or_default()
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

impl State {
    /// Reports the control's text when it is not the text last seen.
    fn text_changed(&self, view: &TextBox) {
        let text = read_text(view);
        if *self.text.borrow() == text {
            // set_text の入れ替え (TextChanged は後から来る)。
            return;
        }
        *self.text.borrow_mut() = text.clone();
        self.events.changed(&text);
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
        if let Ok(object) = view.cast::<DependencyObject>() {
            let _ =
                ScrollViewer::SetHorizontalScrollBarVisibility2(&object, ScrollBarVisibility::Auto);
            let _ =
                ScrollViewer::SetVerticalScrollBarVisibility2(&object, ScrollBarVisibility::Auto);
            // 等幅のフォント (Windows に必ずある Consolas)。
            if let (Ok(property), Ok(font)) = (
                Control::FontFamilyProperty(),
                FontFamily::new(&HSTRING::from("Consolas")),
            ) {
                let _ = object.SetValue(&property, &font);
            }
        }

        let state = Rc::new(State {
            events,
            text: RefCell::new(String::new()),
        });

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

        // Tab は次へ移らずに打ち込む。TextBox が受ける前に取る。
        let element: UIElement = view.cast().map_err(error)?;
        element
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
    }

    pub(crate) fn set_language(&self, _language: Option<&str>) {
        // 色はまだ付けない (冒頭の説明を参照)。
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

    pub(crate) fn is_colored(&self, _index: usize) -> bool {
        false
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

/// `Microsoft.UI.Xaml.Media.FontFamily`, which naui-winui3's projection does not
/// have, projected by hand: the IIDs are those of `Microsoft.UI.Xaml.winmd` (Windows
/// App SDK 2.3).
#[allow(non_snake_case, non_camel_case_types)]
mod abi {
    use std::ffi::c_void;

    use windows_core::{
        IInspectable, IInspectable_Vtbl, IUnknown, Interface, Result, RuntimeName, RuntimeType,
        Type, HRESULT, HSTRING,
    };

    windows_core::imp::define_interface!(
        IFontFamily,
        IFontFamily_Vtbl,
        0x18fa5bc1_7294_527c_bb02_b213e0b3a2a3
    );

    impl RuntimeType for IFontFamily {
        const SIGNATURE: windows_core::imp::ConstBuffer =
            windows_core::imp::ConstBuffer::for_interface::<Self>();
    }

    #[repr(C)]
    pub struct IFontFamily_Vtbl {
        pub base__: IInspectable_Vtbl,
    }

    windows_core::imp::define_interface!(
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

    #[repr(transparent)]
    #[derive(Clone, PartialEq, Eq, Debug)]
    pub struct FontFamily(IUnknown);
    windows_core::imp::interface_hierarchy!(FontFamily, IUnknown, IInspectable);

    impl RuntimeType for FontFamily {
        const SIGNATURE: windows_core::imp::ConstBuffer =
            windows_core::imp::ConstBuffer::for_class::<Self, IFontFamily>();
    }

    unsafe impl Interface for FontFamily {
        type Vtable = IFontFamily_Vtbl;
        const IID: windows_core::GUID = <IFontFamily as Interface>::IID;
    }

    impl RuntimeName for FontFamily {
        const NAME: &'static str = "Microsoft.UI.Xaml.Media.FontFamily";
    }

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
}
