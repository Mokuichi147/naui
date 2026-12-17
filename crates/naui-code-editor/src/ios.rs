//! iOS: a `UITextView` that does not wrap, colored through its text storage.
//!
//! The text view is a subclass that is its own delegate (held weakly) and carries the
//! shared [`Events`] and the [`Highlighter`] in its instance variables, so it lives as
//! long as naui's host holds it, with nothing else to keep alive.
//!
//! Typing, undo and redo all report through `textViewDidChange:`. After each change the
//! lines it reaches get the foreground colors of their kinds, set straight on the text
//! storage: attributes set there are not recorded for undo, so undo takes back what was
//! typed and the colors follow. The colors are UIKit's system colors, which change with
//! the light and dark appearance by themselves. Nothing is colored while the IME has
//! marked text: the change that ends the composition colors it.
//!
//! `UITextView` wraps lines at the width of the view. To keep them whole, its text
//! container is given a width without a practical limit, and the view (a
//! `UIScrollView`) is told that its content is as wide as the longest line. That takes
//! the width of the laid out text, which TextKit 1 answers, so the view is made with it.

use std::cell::RefCell;
use std::rc::Rc;

use naui::{Error, NativeHost, Result, Ui};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject, Sel};
use objc2::{
    define_class, msg_send, sel, AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly,
};
use objc2_core_foundation::{CGRect, CGSize};
use objc2_foundation::{NSObject, NSObjectProtocol, NSRange, NSString};
use objc2_ui_kit::{
    NSForegroundColorAttributeName, NSLayoutManager, NSLineBreakMode, NSTextContainer,
    NSTextStorage, UIColor, UIContentSizeCategoryAdjusting as _, UIFont, UIFontMetrics,
    UIFontWeightRegular, UIKeyInput, UIResponder, UIScrollView, UIScrollViewDelegate,
    UIScrollViewKeyboardDismissMode, UITextAutocapitalizationType, UITextAutocorrectionType,
    UITextInput, UITextSmartDashesType, UITextSmartInsertDeleteType, UITextSmartQuotesType,
    UITextSpellCheckingType, UITextView, UITextViewDelegate, UIView,
};

use crate::highlight::{find_syntax, paint_utf16, Highlighter, Kind};
use crate::Events;

/// Wider than any line of code, and small enough for the text system to keep its
/// precision.
const UNLIMITED: f64 = 1.0e6;
/// The font size at the user's default text size.
const FONT_SIZE: f64 = 14.0;

pub(crate) struct State {
    events: Rc<Events>,
    highlighter: RefCell<Highlighter>,
    /// The text last reported or set.
    known: RefCell<String>,
}

define_class!(
    // SAFETY: UITextView はサブクラス化してよく、Drop も持たない。
    #[unsafe(super(UITextView, UIScrollView, UIView, UIResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "NauiCodeEditorTextView"]
    #[ivars = State]
    struct EditorTextView;

    unsafe impl NSObjectProtocol for EditorTextView {}
    unsafe impl UIScrollViewDelegate for EditorTextView {}

    unsafe impl UITextViewDelegate for EditorTextView {
        #[unsafe(method(textViewDidChange:))]
        fn did_change(&self, _view: &UITextView) {
            self.changed();
        }
    }

    impl EditorTextView {
        #[unsafe(method(layoutSubviews))]
        fn layout_subviews(&self) {
            let _: () = unsafe { msg_send![super(self), layoutSubviews] };
            // 行が長く (短く) なっても高さが同じなら、UITextView は中身の大きさを
            // 決め直さないことがある。
            let size = self.contentSize();
            if size.width != self.content_width() {
                self.setContentSize(size);
            }
        }

        /// The height is `UITextView`'s answer, and the width that of the longest line.
        #[unsafe(method(setContentSize:))]
        fn set_content_size(&self, size: CGSize) {
            let size = CGSize::new(self.content_width(), size.height);
            let _: () = unsafe { msg_send![super(self), setContentSize: size] };
        }
    }
);

impl EditorTextView {
    fn string(&self) -> String {
        self.text().to_string()
    }

    /// The width of the longest line with the margins around it, and at least the
    /// view's.
    fn content_width(&self) -> f64 {
        let container = self.textContainer();
        let used = self.layoutManager().usedRectForTextContainer(&container);
        let inset = self.textContainerInset();
        let width = used.origin.x
            + used.size.width
            + container.lineFragmentPadding()
            + inset.left
            + inset.right;
        width.ceil().max(self.bounds().size.width)
    }

    /// Colors the change and reports it.
    fn changed(&self) {
        let state = self.ivars();
        let text = self.string();
        if *state.known.borrow() == text {
            return;
        }
        *state.known.borrow_mut() = text.clone();
        self.paint(&text);
        self.setNeedsLayout();
        state.events.changed(&text);
    }

    /// Colors what changed since the highlighter last saw the text.
    fn paint(&self, text: &str) {
        // 変換中の文字に属性を付けると IME の下線や候補が崩れる。確定の変更で塗る。
        if self.markedTextRange().is_some() {
            return;
        }
        let Some(paint) = self.ivars().highlighter.borrow_mut().update(text) else {
            return;
        };
        let paint = paint_utf16(text, &paint);
        let storage = self.textStorage();
        storage.beginEditing();
        let set = |range: &std::ops::Range<usize>, color: &UIColor| {
            let color: &AnyObject = color;
            // SAFETY: NSForegroundColorAttributeName の値は UIColor。範囲は今の文字列の
            // 中に収まる (同じ文字列から求めた)。
            unsafe {
                storage.addAttribute_value_range(
                    NSForegroundColorAttributeName,
                    color,
                    NSRange::new(range.start, range.len()),
                )
            };
        };
        set(&paint.range, &UIColor::labelColor());
        for (range, kind) in &paint.spans {
            set(range, &color(*kind));
        }
        storage.endEditing();
    }
}

/// The color of `kind`: UIKit's system colors, which follow the appearance.
fn color(kind: Kind) -> Retained<UIColor> {
    match kind {
        Kind::Comment => UIColor::systemGrayColor(),
        Kind::String => UIColor::systemRedColor(),
        Kind::Keyword => UIColor::systemPinkColor(),
        Kind::Constant => UIColor::systemPurpleColor(),
        Kind::Type => UIColor::systemTealColor(),
        Kind::Function => UIColor::systemBlueColor(),
        Kind::Attribute => UIColor::systemBrownColor(),
    }
}

/// Sets a property of `UITextInputTraits`, all of them `NSInteger` enumerations here.
///
/// `UITextView` answers these by forwarding, so its class has no method for objc2's
/// check in debug builds to find, and the message is sent directly.
fn set_input_trait(view: &EditorTextView, property: Sel, value: isize) {
    // SAFETY: UITextView は UITextInputTraits に従うので、このセレクターに答える。
    // 引数は NSInteger 1 つで、戻り値は無い。
    unsafe {
        let send: unsafe extern "C-unwind" fn(*const EditorTextView, Sel, isize) =
            std::mem::transmute(objc2::ffi::objc_msgSend as unsafe extern "C-unwind" fn());
        send(view, property, value);
    }
}

pub(crate) struct Platform {
    view: Retained<EditorTextView>,
}

impl Platform {
    pub(crate) fn new(_ui: &Ui, host: &NativeHost, events: Rc<Events>) -> Result<Platform> {
        let mtm = MainThreadMarker::new()
            .ok_or_else(|| Error::new("CodeEditor", "must be made on the main thread"))?;
        let this = EditorTextView::alloc(mtm).set_ivars(State {
            events,
            highlighter: RefCell::new(Highlighter::new()),
            known: RefCell::new(String::new()),
        });
        let container = NSTextContainer::initWithSize(
            NSTextContainer::alloc(),
            CGSize::new(UNLIMITED, UNLIMITED),
        );
        container.setWidthTracksTextView(false);
        container.setLineBreakMode(NSLineBreakMode::ByClipping);
        let manager = NSLayoutManager::new();
        manager.addTextContainer(&container);
        let storage = NSTextStorage::new();
        storage.addLayoutManager(&manager);
        // SAFETY: initWithFrame:textContainer: は UITextView の指定イニシャライザ。
        let view: Retained<EditorTextView> = unsafe {
            msg_send![super(this), initWithFrame: CGRect::ZERO, textContainer: &*container]
        };

        // SAFETY: UIKit が持つ定数を読むだけ。
        let font =
            UIFont::monospacedSystemFontOfSize_weight(FONT_SIZE, unsafe { UIFontWeightRegular });
        view.setFont(Some(
            &UIFontMetrics::defaultMetrics().scaledFontForFont(&font),
        ));
        view.setAdjustsFontForContentSizeCategory(true);
        view.setTextColor(Some(&UIColor::labelColor()));
        view.setAlwaysBounceVertical(true);
        view.setKeyboardDismissMode(UIScrollViewKeyboardDismissMode::Interactive);
        view.setFindInteractionEnabled(true);

        // コードは打ったとおりに残す: 置き換えや訂正なし。
        for (property, value) in [
            (
                sel!(setAutocapitalizationType:),
                UITextAutocapitalizationType::None.0,
            ),
            (sel!(setAutocorrectionType:), UITextAutocorrectionType::No.0),
            (sel!(setSpellCheckingType:), UITextSpellCheckingType::No.0),
            (sel!(setSmartQuotesType:), UITextSmartQuotesType::No.0),
            (sel!(setSmartDashesType:), UITextSmartDashesType::No.0),
            (
                sel!(setSmartInsertDeleteType:),
                UITextSmartInsertDeleteType::No.0,
            ),
        ] {
            set_input_trait(&view, property, value);
        }

        // SAFETY: デリゲートはビュー自身で、弱く持たれる。
        unsafe {
            UITextView::setDelegate(&view, Some(ProtocolObject::from_ref(&*view)));
        }
        host.backend().set_hosted_view(Some(&view));
        Ok(Platform { view })
    }

    pub(crate) fn events(&self) -> &Events {
        &self.view.ivars().events
    }

    pub(crate) fn text(&self) -> String {
        self.view.string()
    }

    pub(crate) fn set_text(&self, text: &str) {
        // setText: は文字ごと属性を入れ替えるので、全体を塗り直す。
        // textViewDidChange: は来ない (on_change を呼ばない約束どおり)。
        let state = self.view.ivars();
        *state.known.borrow_mut() = text.to_string();
        self.view.setText(Some(&NSString::from_str(text)));
        // 文書を入れ替えたので、前の文字への取り消しは捨てる (残すと範囲が合わない)。
        if let Some(undo) = self.view.undoManager() {
            undo.removeAllActions();
        }
        state.highlighter.borrow_mut().invalidate();
        self.view.paint(text);
        self.view.setNeedsLayout();
    }

    pub(crate) fn set_language(&self, language: Option<&str>) {
        let syntax = language.and_then(find_syntax);
        self.view
            .ivars()
            .highlighter
            .borrow_mut()
            .set_syntax(syntax);
        self.view.paint(&self.text());
    }

    pub(crate) fn set_read_only(&self, read_only: bool) {
        self.view.setEditable(!read_only);
        self.view.setSelectable(true);
    }

    pub(crate) fn is_read_only(&self) -> bool {
        !self.view.isEditable()
    }

    pub(crate) fn enter_text(&self, text: &str) {
        let whole = NSRange::new(0, self.view.text().length());
        // SAFETY: 範囲は今の文字列の全体。
        let _: () = unsafe { msg_send![&*self.view, setSelectedRange: whole] };
        // 打った文字と同じ入力の道を通るので、取り消せて textViewDidChange: も来る。
        if text.is_empty() {
            self.view.deleteBackward();
        } else {
            self.view.insertText(&NSString::from_str(text));
        }
    }
}

// テストのためだけの入口 (CodeEditor の doc(hidden) のメソッドから呼ぶ)。
impl Platform {
    pub(crate) fn undo(&self) {
        if let Some(undo) = self.view.undoManager() {
            undo.undo();
        }
    }

    pub(crate) fn redo(&self) {
        if let Some(undo) = self.view.undoManager() {
            undo.redo();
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
        // SAFETY: at は今の文字列の中 (index 番目の文字がある)。範囲は受け取らない。
        let value = unsafe {
            self.view.textStorage().attribute_atIndex_effectiveRange(
                NSForegroundColorAttributeName,
                at,
                std::ptr::null_mut(),
            )
        };
        value
            .and_then(|value| value.downcast::<UIColor>().ok())
            .is_some_and(|color| *color != *UIColor::labelColor())
    }
}
