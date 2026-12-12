//! Linux: a `GtkSourceView` from GtkSourceView 5 in a `GtkScrolledWindow`.
//!
//! GtkSourceView colors the text itself, with its own grammars (language
//! definitions) and a style scheme: `Adwaita` or `Adwaita-dark`, switched as
//! libadwaita's style manager turns dark or light (naui's GTK backend runs on
//! libadwaita, which does not set the GTK setting GtkSourceView would otherwise
//! follow).
//!
//! The buffer's `changed` signal reports every change, the user's and undo's, so the
//! ones `set_text` makes are kept from `on_change` with a flag.

use std::cell::Cell;
use std::rc::Rc;

use naui::{NativeHost, Result, Ui};
use sourceview5::gtk;
use sourceview5::prelude::*;
use sourceview5::{Buffer, LanguageManager, StyleSchemeManager, View};

use crate::Events;

pub(crate) struct Platform {
    view: View,
    buffer: Buffer,
    events: Rc<Events>,
    /// Whether the buffer is being changed by code, which is not reported.
    quiet: Rc<Cell<bool>>,
}

/// The style scheme for the light or dark appearance.
fn apply_scheme(buffer: &Buffer, dark: bool) {
    let manager = StyleSchemeManager::default();
    let names: &[&str] = if dark {
        &["Adwaita-dark", "classic-dark", "oblivion"]
    } else {
        &["Adwaita", "classic"]
    };
    if let Some(scheme) = names.iter().find_map(|name| manager.scheme(name)) {
        buffer.set_style_scheme(Some(&scheme));
    }
}

/// GtkSourceView's language for `language`: its id (`rust`, `python`), a file name
/// or extension (`main.rs`, `rs`) or its name (`JavaScript`).
fn find_language(language: &str) -> Option<sourceview5::Language> {
    let language = language.trim();
    if language.is_empty() {
        return None;
    }
    let manager = LanguageManager::default();
    let lower = language.to_lowercase();
    if let Some(found) = manager.language(&lower) {
        return Some(found);
    }
    // 名前 (表示名) で探す。
    for id in manager.language_ids() {
        if let Some(found) = manager.language(&id) {
            if found.name().to_lowercase() == lower {
                return Some(found);
            }
        }
    }
    // ファイル名 (main.rs、Makefile) として、次に拡張子として推測させる。
    manager
        .guess_language(Some(language), None)
        .or_else(|| manager.guess_language(Some(format!("file.{language}").as_str()), None))
}

impl Platform {
    pub(crate) fn new(_ui: &Ui, host: &NativeHost, events: Rc<Events>) -> Result<Platform> {
        let buffer = Buffer::new(None);
        buffer.set_highlight_syntax(true);
        let view = View::with_buffer(&buffer);
        view.set_monospace(true);
        view.set_wrap_mode(gtk::WrapMode::None);

        let style = adw::StyleManager::default();
        apply_scheme(&buffer, style.is_dark());
        style.connect_dark_notify({
            let buffer = buffer.downgrade();
            move |style| {
                if let Some(buffer) = buffer.upgrade() {
                    apply_scheme(&buffer, style.is_dark());
                }
            }
        });

        let quiet = Rc::new(Cell::new(false));
        buffer.connect_changed({
            let events = events.clone();
            let quiet = quiet.clone();
            move |buffer| {
                if quiet.get() {
                    return;
                }
                let text = buffer.text(&buffer.start_iter(), &buffer.end_iter(), true);
                events.changed(&text);
            }
        });

        let scroller = gtk::ScrolledWindow::new();
        scroller.set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::Automatic);
        // TextArea と同じ枠。
        scroller.set_has_frame(true);
        scroller.set_child(Some(&view));
        host.backend().set_hosted_widget(Some(&scroller));
        Ok(Platform {
            view,
            buffer,
            events,
            quiet,
        })
    }

    pub(crate) fn events(&self) -> &Events {
        &self.events
    }

    pub(crate) fn text(&self) -> String {
        self.buffer
            .text(&self.buffer.start_iter(), &self.buffer.end_iter(), true)
            .to_string()
    }

    pub(crate) fn set_text(&self, text: &str) {
        self.quiet.set(true);
        // 文書を入れ替えるので、取り消しの履歴も消す。
        self.buffer.begin_irreversible_action();
        self.buffer.set_text(text);
        self.buffer.end_irreversible_action();
        self.quiet.set(false);
    }

    pub(crate) fn set_language(&self, language: Option<&str>) {
        let found = language.and_then(find_language);
        self.buffer.set_language(found.as_ref());
    }

    pub(crate) fn set_read_only(&self, read_only: bool) {
        self.view.set_editable(!read_only);
        // 書き換えられない欄でカーソルが点滅すると、打てるように見える。
        self.view.set_cursor_visible(!read_only);
    }

    pub(crate) fn is_read_only(&self) -> bool {
        !self.view.is_editable()
    }

    pub(crate) fn enter_text(&self, text: &str) {
        // 選択して打ち込むときと同じ、1 回の利用者の操作としての削除と挿入。
        // 消した直後の空のテキストは知らせない (TextArea と同じ)。
        let buffer = &self.buffer;
        buffer.begin_user_action();
        let (mut start, mut end) = buffer.bounds();
        if text.is_empty() {
            buffer.delete(&mut start, &mut end);
        } else {
            self.quiet.set(true);
            buffer.delete(&mut start, &mut end);
            self.quiet.set(false);
            buffer.insert(&mut start, text);
        }
        buffer.end_user_action();
    }

    pub(crate) fn undo(&self) {
        if self.buffer.can_undo() {
            self.buffer.undo();
        }
    }

    pub(crate) fn redo(&self) {
        if self.buffer.can_redo() {
            self.buffer.redo();
        }
    }

    pub(crate) fn is_colored(&self, index: usize) -> bool {
        if index >= self.buffer.char_count() as usize {
            return false;
        }
        let iter = self.buffer.iter_at_offset(index as i32);
        // GtkSourceView は色を名前の無いタグで付ける。
        iter.tags()
            .iter()
            .any(|tag| tag.is_foreground_set() || tag.is_weight_set())
    }

    /// GtkSourceView draws its colors itself, on its own lines.
    pub(crate) fn lines_line_up(&self) -> bool {
        true
    }
}
