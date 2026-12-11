//! macOS: an `NSTextView` in an `NSScrollView`, colored through its text storage.
//!
//! The scroll view is a subclass that is also the text view's delegate and its text
//! storage's (both held weakly) and carries the shared [`Events`], the
//! [`Highlighter`] and the editor's own undo manager in its instance variables, so
//! it lives as long as naui's host holds it, with nothing else to keep alive.
//!
//! After each change the lines it reaches get the foreground colors of their kinds,
//! set straight on the text storage: attributes set there are not recorded for
//! undo, so undo takes back what was typed and the colors follow. Typing reports
//! through `textDidChange:`. Undo and redo replace the characters without it, so
//! the text storage's `didProcessEditing` marks the change and, if nothing has
//! reported it by the time the run loop is free, it is colored and reported then.
//! The colors are AppKit's system colors, which change with the light and dark
//! appearance by themselves. Nothing is colored while the IME has marked text: the
//! change that ends the composition colors it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use naui::{Error, NativeHost, Result, Tasks, Ui};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSBorderType, NSColor, NSFont, NSFontWeightRegular,
    NSForegroundColorAttributeName, NSResponder, NSScrollView, NSTextDelegate, NSTextInputClient,
    NSTextStorage, NSTextStorageDelegate, NSTextStorageEditActions, NSTextView, NSTextViewDelegate,
    NSView,
};
use objc2_foundation::{
    NSNotification, NSObject, NSObjectProtocol, NSPoint, NSRange, NSRect, NSSize, NSString,
    NSUndoManager,
};

use crate::highlight::{find_syntax, paint_utf16, Highlighter, Kind};
use crate::Events;

pub(crate) struct State {
    events: Rc<Events>,
    highlighter: RefCell<Highlighter>,
    tasks: Tasks,
    /// Whether the characters changed and the change has not been colored and
    /// reported yet.
    unreported: Cell<bool>,
    /// Whether a check for an unreported change is waiting to run.
    scheduled: Cell<bool>,
    /// Whether `set_text` is replacing the text, which is not reported.
    setting: Cell<bool>,
    undo: Retained<NSUndoManager>,
}

define_class!(
    // SAFETY: NSScrollView はサブクラス化してよく、Drop も持たない。
    #[unsafe(super(NSScrollView, NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "NauiCodeEditorScrollView"]
    #[ivars = State]
    struct EditorScrollView;

    unsafe impl NSObjectProtocol for EditorScrollView {}

    unsafe impl NSTextDelegate for EditorScrollView {
        #[unsafe(method(textDidChange:))]
        fn text_did_change(&self, _notification: &NSNotification) {
            self.changed();
        }
    }

    unsafe impl NSTextViewDelegate for EditorScrollView {
        /// The editor's own undo history, rather than the window's, so that
        /// `set_text` can clear it without touching other fields'.
        #[unsafe(method_id(undoManagerForTextView:))]
        fn undo_manager_for(&self, _view: &NSTextView) -> Option<Retained<NSUndoManager>> {
            Some(self.ivars().undo.clone())
        }
    }

    unsafe impl NSTextStorageDelegate for EditorScrollView {
        #[unsafe(method(textStorage:didProcessEditing:range:changeInLength:))]
        fn did_process_editing(
            &self,
            _storage: &NSTextStorage,
            edited: NSTextStorageEditActions,
            _range: NSRange,
            _delta: isize,
        ) {
            // 色を塗っただけの変更と、set_text の入れ替えは知らせない。
            let state = self.ivars();
            if !edited.contains(NSTextStorageEditActions::EditedCharacters) || state.setting.get() {
                return;
            }
            // 打った文字なら、この後すぐ textDidChange: が来て片付ける。取り消しと
            // やり直しは textDidChange: を出さずに文字を入れ替えるので、手が空いたときに
            // まだ片付いていなければここで塗って知らせる。
            state.unreported.set(true);
            if state.scheduled.replace(true) {
                return;
            }
            let this = objc2::rc::Weak::from(self);
            state.tasks.after(Duration::ZERO, move || {
                let Some(this) = this.load() else { return };
                this.ivars().scheduled.set(false);
                if this.ivars().unreported.get() {
                    this.changed();
                }
            });
        }
    }
);

impl EditorScrollView {
    fn text_view(&self) -> Option<Retained<NSTextView>> {
        self.documentView()?.downcast::<NSTextView>().ok()
    }

    /// Colors the change and reports it.
    fn changed(&self) {
        let state = self.ivars();
        state.unreported.set(false);
        let Some(view) = self.text_view() else { return };
        paint(&view, &state.highlighter);
        let text = view.string().to_string();
        state.events.changed(&text);
    }
}

/// The color of `kind`: AppKit's system colors, which follow the appearance.
fn color(kind: Kind) -> Retained<NSColor> {
    match kind {
        Kind::Comment => NSColor::systemGrayColor(),
        Kind::String => NSColor::systemRedColor(),
        Kind::Keyword => NSColor::systemPinkColor(),
        Kind::Constant => NSColor::systemPurpleColor(),
        Kind::Type => NSColor::systemTealColor(),
        Kind::Function => NSColor::systemBlueColor(),
        Kind::Attribute => NSColor::systemBrownColor(),
    }
}

/// Sets the foreground color of `range` (UTF-16) of the text storage.
fn set_color(view: &NSTextView, range: NSRange, color: &NSColor) {
    let Some(storage) = (unsafe { view.textStorage() }) else {
        return;
    };
    let color: &AnyObject = color;
    // SAFETY: NSForegroundColorAttributeName の値は NSColor。範囲は呼び出し側が
    // 今の文字列の中に収めている。
    unsafe { storage.addAttribute_value_range(NSForegroundColorAttributeName, color, range) };
}

/// Colors what changed since the highlighter last saw the text.
fn paint(view: &NSTextView, highlighter: &RefCell<Highlighter>) {
    // 変換中の文字に属性を付けると IME の下線や候補が崩れる。確定の変更で塗る。
    if view.hasMarkedText() {
        return;
    }
    let text = view.string().to_string();
    let Some(paint) = highlighter.borrow_mut().update(&text) else {
        return;
    };
    let paint = paint_utf16(&text, &paint);
    let Some(storage) = (unsafe { view.textStorage() }) else {
        return;
    };
    storage.beginEditing();
    set_color(
        view,
        NSRange::new(paint.range.start, paint.range.len()),
        &NSColor::textColor(),
    );
    for (range, kind) in &paint.spans {
        set_color(view, NSRange::new(range.start, range.len()), &color(*kind));
    }
    storage.endEditing();
}

/// Gives the whole text the plain color.
fn clear_colors(view: &NSTextView) {
    let length = view.string().length();
    if let Some(storage) = unsafe { view.textStorage() } {
        storage.beginEditing();
        set_color(view, NSRange::new(0, length), &NSColor::textColor());
        storage.endEditing();
    }
}

pub(crate) struct Platform {
    scroll: Retained<EditorScrollView>,
    text_view: Retained<NSTextView>,
}

impl Platform {
    pub(crate) fn new(ui: &Ui, host: &NativeHost, events: Rc<Events>) -> Result<Platform> {
        let mtm = MainThreadMarker::new()
            .ok_or_else(|| Error::new("CodeEditor", "must be made on the main thread"))?;
        let this = EditorScrollView::alloc(mtm).set_ivars(State {
            events,
            highlighter: RefCell::new(Highlighter::new()),
            tasks: ui.tasks(),
            unreported: Cell::new(false),
            scheduled: Cell::new(false),
            setting: Cell::new(false),
            undo: NSUndoManager::new(mtm),
        });
        let scroll: Retained<EditorScrollView> =
            unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] };
        scroll.setHasVerticalScroller(true);
        scroll.setHasHorizontalScroller(true);
        // TextArea と同じ、へこんだ枠。
        scroll.setBorderType(NSBorderType::BezelBorder);

        // 折り返さない NSTextView の組み方 (Text System の「横にスクロールする
        // テキストビュー」): 入れ物の幅を無制限にし、テキストビューは横にも伸びる。
        let content = scroll.contentSize();
        let text_view = NSTextView::initWithFrame(
            NSTextView::alloc(mtm),
            NSRect::new(NSPoint::new(0.0, 0.0), content),
        );
        let unlimited = f64::from(f32::MAX);
        text_view.setMinSize(NSSize::new(0.0, 0.0));
        text_view.setMaxSize(NSSize::new(unlimited, unlimited));
        text_view.setVerticallyResizable(true);
        text_view.setHorizontallyResizable(true);
        text_view.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        if let Some(container) = unsafe { text_view.textContainer() } {
            container.setContainerSize(NSSize::new(unlimited, unlimited));
            container.setWidthTracksTextView(false);
        }

        // コードは打ったとおりに残す: 書式なし、置き換えや訂正なし。
        text_view.setRichText(false);
        text_view.setImportsGraphics(false);
        text_view.setAllowsUndo(true);
        text_view.setUsesFindBar(true);
        text_view.setIncrementalSearchingEnabled(true);
        text_view.setSmartInsertDeleteEnabled(false);
        text_view.setAutomaticQuoteSubstitutionEnabled(false);
        text_view.setAutomaticDashSubstitutionEnabled(false);
        text_view.setAutomaticTextReplacementEnabled(false);
        text_view.setAutomaticSpellingCorrectionEnabled(false);
        text_view.setAutomaticLinkDetectionEnabled(false);
        text_view.setAutomaticDataDetectionEnabled(false);
        text_view.setAutomaticTextCompletionEnabled(false);
        text_view.setContinuousSpellCheckingEnabled(false);
        text_view.setGrammarCheckingEnabled(false);
        let font = NSFont::monospacedSystemFontOfSize_weight(NSFont::systemFontSize(), unsafe {
            NSFontWeightRegular
        });
        text_view.setFont(Some(&font));
        text_view.setTextColor(Some(&NSColor::textColor()));

        text_view.setDelegate(Some(ProtocolObject::from_ref(&*scroll)));
        if let Some(storage) = unsafe { text_view.textStorage() } {
            storage.setDelegate(Some(ProtocolObject::from_ref(&*scroll)));
        }
        scroll.setDocumentView(Some(&text_view));
        host.backend().set_hosted_view(Some(&scroll));
        Ok(Platform { scroll, text_view })
    }

    pub(crate) fn events(&self) -> &Events {
        &self.scroll.ivars().events
    }

    fn highlighter(&self) -> &RefCell<Highlighter> {
        &self.scroll.ivars().highlighter
    }

    pub(crate) fn text(&self) -> String {
        self.text_view.string().to_string()
    }

    pub(crate) fn set_text(&self, text: &str) {
        // setString: は文字ごと属性を入れ替えるので、全体を塗り直す。
        // textDidChange: は来ない (on_change を呼ばない約束どおり)。
        let state = self.scroll.ivars();
        state.setting.set(true);
        self.text_view.setString(&NSString::from_str(text));
        state.setting.set(false);
        // 文書を入れ替えたので、前の文字への取り消しは捨てる (残すと範囲が合わない)。
        state.undo.removeAllActions();
        let mut highlighter = self.highlighter().borrow_mut();
        if highlighter.has_syntax() {
            highlighter.invalidate();
            drop(highlighter);
            paint(&self.text_view, self.highlighter());
        } else {
            drop(highlighter);
            clear_colors(&self.text_view);
        }
    }

    pub(crate) fn set_language(&self, language: Option<&str>) {
        let syntax = language.and_then(find_syntax);
        self.highlighter().borrow_mut().set_syntax(syntax);
        if syntax.is_some() {
            paint(&self.text_view, self.highlighter());
        } else {
            clear_colors(&self.text_view);
        }
    }

    pub(crate) fn set_read_only(&self, read_only: bool) {
        self.text_view.setEditable(!read_only);
        self.text_view.setSelectable(true);
    }

    pub(crate) fn is_read_only(&self) -> bool {
        !self.text_view.isEditable()
    }

    pub(crate) fn enter_text(&self, text: &str) {
        let whole = NSRange::new(0, self.text_view.string().length());
        let text = NSString::from_str(text);
        // SAFETY: 渡すのは NSString で、範囲は今の文字列全体 (UTF-16 の長さ)。
        // 打った文字と同じ入力の道を通るので、取り消せて textDidChange: も来る。
        unsafe { NSTextInputClient::insertText_replacementRange(&*self.text_view, &text, whole) };
    }
}

// テストのためだけの入口 (CodeEditor の doc(hidden) のメソッドから呼ぶ)。
impl Platform {
    pub(crate) fn undo(&self) {
        if let Some(manager) = self.text_view.undoManager() {
            manager.undo();
        }
    }

    /// Whether the character at `index` (counted in `char`s) has a color other than
    /// the plain one.
    pub(crate) fn is_colored(&self, index: usize) -> bool {
        let text = self.text();
        let Some(offset) = text.char_indices().nth(index).map(|(byte, _)| byte) else {
            return false;
        };
        let at = text[..offset].encode_utf16().count();
        let Some(storage) = (unsafe { self.text_view.textStorage() }) else {
            return false;
        };
        // SAFETY: at は今の文字列の中 (index 番目の文字がある)。
        let value = unsafe {
            storage.attribute_atIndex_effectiveRange(
                NSForegroundColorAttributeName,
                at,
                std::ptr::null_mut(),
            )
        };
        value
            .and_then(|value| value.downcast::<NSColor>().ok())
            .is_some_and(|color| *color != *NSColor::textColor())
    }
}
