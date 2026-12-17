//! A code editor for [naui](https://crates.io/crates/naui): each platform's own
//! text view, placed among naui's widgets through [`NativeHost`], with syntax
//! highlighting where the view can show colors.
//!
//! | macOS | iOS | Linux | Windows | Web |
//! | --- | --- | --- | --- | --- |
//! | `NSTextView` | `UITextView` | `GtkSourceView` (GtkSourceView 5) | `TextBox` (WinUI 3) | `<textarea>` |
//! | colored by this crate | colored by this crate | colored by GtkSourceView | colored by this crate, on a `RichEditBox` laid over it | no colors |
//!
//! ```no_run
//! use naui::Settings;
//! use naui_code_editor::CodeEditor;
//!
//! fn main() -> naui::Result<()> {
//!     naui::run(Settings::new("editor"), |ui| {
//!         let window = ui.window("Editor", 800.0, 600.0)?;
//!         let editor = CodeEditor::new(ui)?;
//!         editor.set_language(Some("rs"));
//!         editor.set_text("fn main() {\n    println!(\"hello\");\n}\n");
//!         editor.on_change(|text| println!("{} bytes", text.len()));
//!         window.set_child(&editor);
//!         window.show();
//!         Ok(())
//!     })
//! }
//! ```
//!
//! # What all five share
//!
//! The API is what a `<textarea>` can do as well: read and replace the text
//! ([`CodeEditor::text`], [`CodeEditor::set_text`]), be told when the user changes it
//! ([`CodeEditor::on_change`]) and make it read-only. The text is shown in a
//! monospaced font, is not wrapped, and is left as typed: no spelling correction,
//! no smart quotes. Undo, find and the IME are the platform's own.
//!
//! [`CodeEditor::set_language`] picks the grammar the colors come from. Line
//! numbers, the tab width and other editor settings are not part of it yet.
//!
//! # Highlighting
//!
//! On macOS, iOS and Windows the colors are worked out in this crate by
//! [syntect](https://crates.io/crates/syntect) with the Sublime Text grammars it
//! bundles (about 75 languages), sorted into comments, strings, keywords, constants,
//! types, functions and attributes, and painted for the light or dark appearance
//! (in the system's colors on macOS and iOS, in Visual Studio Code's palettes on Windows).
//! Only the lines a change reaches are colored again. On
//! Linux GtkSourceView colors the text with its own grammars and its style scheme
//! for the light or dark appearance. A `<textarea>` cannot show colors, so the Web
//! shows plain text.
//!
//! On Windows the user types into a `TextBox`, and the colors are drawn by a
//! `RichEditBox` laid over it, which takes no input. A `RichEditBox` alone records
//! each change of color in the undo history as it does typing, with no way to stop
//! that, so undo would take back the colors before the text; the `TextBox`'s undo
//! is the typing alone.
//!
//! The two sets of grammars differ a little: a language one of them does not know is
//! shown as plain text there.
//!
//! # Requirements
//!
//! - **Linux** needs GtkSourceView 5 (`libgtksourceview-5-dev` on Debian and Ubuntu,
//!   `gtksourceview5-devel` on Fedora) to build and run.

use std::cell::RefCell;
use std::rc::Rc;

use naui::{AsWidget, NativeHost, Result, Sizing, Ui, Widget};

// 色を自前で決めるのは macOS と iOS と Windows。単体テストはどこでも走らせる。
#[cfg(any(
    target_os = "macos",
    target_os = "ios",
    target_os = "windows",
    all(test, not(target_arch = "wasm32"))
))]
mod highlight;

#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod platform;

#[cfg(target_os = "ios")]
#[path = "ios.rs"]
mod platform;

#[cfg(all(
    unix,
    not(any(target_os = "macos", target_os = "ios", target_os = "android")),
    not(target_arch = "wasm32")
))]
#[path = "gtk.rs"]
mod platform;

#[cfg(target_os = "windows")]
#[path = "windows.rs"]
mod platform;

#[cfg(target_arch = "wasm32")]
#[path = "web.rs"]
mod platform;

/// A field for editing code among naui's widgets.
///
/// It implements [`AsWidget`], so it goes into a container as it is
/// (`stack.append(&editor)`), and the common methods
/// ([`set_sizing`](AsWidget::set_sizing), [`set_visible`](AsWidget::set_visible) and
/// the others) reach the [`NativeHost`] holding the platform's view. Like a scroll
/// view it has no size of its own; it starts filling its parent and at least 120 by
/// 80 pixels.
///
/// It keeps coloring (where it colors) and [`on_change`](Self::on_change) keeps being
/// called when the `CodeEditor` is dropped, as long as it is in a window: the
/// platform's view holds what it needs. Clones share the same view.
#[derive(Clone)]
pub struct CodeEditor {
    host: NativeHost,
    inner: Rc<platform::Platform>,
}

impl CodeEditor {
    /// An empty, editable code editor with no language (plain text).
    pub fn new(ui: &Ui) -> Result<CodeEditor> {
        let host = ui.native_host()?;
        host.set_sizing(Sizing::fill().min_width(120.0).min_height(80.0));
        let events = Rc::new(Events::default());
        let inner = platform::Platform::new(ui, &host, events)?;
        Ok(CodeEditor {
            host,
            inner: Rc::new(inner),
        })
    }

    /// The text. Lines end in `\n` on every platform.
    pub fn text(&self) -> String {
        self.inner.text()
    }

    /// Replaces the text. [`on_change`](Self::on_change) is not called. Nothing happens
    /// when the text is the same, so the cursor and the undo history stay.
    pub fn set_text(&self, text: &str) {
        if self.inner.text() == text {
            return;
        }
        self.inner.set_text(text);
    }

    /// Called with the text each time the user changes it: typing, pasting, cutting,
    /// undoing. Not called for [`set_text`](Self::set_text). Calling it again replaces
    /// the previous closure.
    ///
    /// | macOS | iOS | Linux | Windows | Web |
    /// | --- | --- | --- | --- | --- |
    /// | `textDidChange:` | `textViewDidChange:` | the buffer's `changed`, outside `set_text` | `TextChanged`, outside `set_text` | the `input` event |
    pub fn on_change(&self, f: impl FnMut(&str) + 'static) {
        *self.inner.events().on_change.borrow_mut() = Some(Box::new(f));
    }

    /// Picks the grammar to color the text with, by a file extension (`"rs"`), a file
    /// name (`"main.rs"`, `"Makefile"`) or the language's name (`"Rust"`,
    /// `"python"`). `None`, or a language not known, shows plain text. The Web shows plain
    /// text whatever the language.
    pub fn set_language(&self, language: Option<&str>) {
        self.inner.set_language(language);
    }

    /// Whether the text can be changed by the user. Editable by default. While
    /// read-only the text can still be selected, copied and scrolled.
    pub fn set_read_only(&self, read_only: bool) {
        self.inner.set_read_only(read_only);
    }

    pub fn is_read_only(&self) -> bool {
        self.inner.is_read_only()
    }

    /// Replaces the text the way the user does by selecting everything and typing
    /// over it, so [`on_change`](Self::on_change) is called with the new text and the
    /// change can be undone. Does nothing while read-only.
    ///
    /// For tests and automation: no key is pressed.
    pub fn enter_text(&self, text: &str) {
        if self.inner.is_read_only() {
            return;
        }
        self.inner.enter_text(text);
    }

    /// Undoes the last change, as the platform's undo command does. For this crate's
    /// tests.
    #[doc(hidden)]
    pub fn __undo(&self) {
        self.inner.undo();
    }

    /// Redoes the last change undone. For this crate's tests.
    #[doc(hidden)]
    pub fn __redo(&self) {
        self.inner.redo();
    }

    /// Whether the character at `index` (counted in `char`s) is shown in a color
    /// other than the plain text's. For this crate's tests.
    #[doc(hidden)]
    pub fn __is_colored(&self, index: usize) -> bool {
        self.inner.is_colored(index)
    }

    /// Whether the colors are drawn on the lines the text is laid out on: Windows
    /// draws them apart from the text, on a view laid over it. For this crate's
    /// tests.
    #[cfg(target_os = "windows")]
    #[doc(hidden)]
    pub fn __lines_line_up(&self) -> bool {
        self.inner.lines_line_up()
    }

    /// The [`NativeHost`] the platform's view is placed in, to read its size or know
    /// when it joins a window.
    pub fn host(&self) -> &NativeHost {
        &self.host
    }
}

impl AsWidget for CodeEditor {
    fn as_widget(&self) -> &dyn Widget {
        &self.host
    }
}

type ChangeFn = dyn FnMut(&str);

/// What the platform's view reports, shared with the closures it calls.
#[derive(Default)]
pub(crate) struct Events {
    on_change: RefCell<Option<Box<ChangeFn>>>,
}

impl Events {
    pub(crate) fn changed(&self, text: &str) {
        // 呼んでいる間は取り出しておく。通知の中から on_change や set_text を
        // 呼んでもよいように。
        let Some(mut f) = self.on_change.borrow_mut().take() else {
            return;
        };
        f(text);
        let mut slot = self.on_change.borrow_mut();
        if slot.is_none() {
            *slot = Some(f);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn a_change_handler_can_replace_itself() {
        let events = Rc::new(Events::default());
        let calls = Rc::new(Cell::new(0));
        *events.on_change.borrow_mut() = Some(Box::new({
            let events = events.clone();
            let calls = calls.clone();
            move |_| {
                calls.set(calls.get() + 1);
                let calls = calls.clone();
                *events.on_change.borrow_mut() =
                    Some(Box::new(move |_| calls.set(calls.get() + 10)));
            }
        }));
        events.changed("a");
        events.changed("b");
        assert_eq!(calls.get(), 11);
        Events::default().changed("nothing to call");
    }
}
