//! The Web: a `<textarea>`, which cannot show colors.
//!
//! It is set up for code: a monospaced font, no wrapping, and no spelling checks or
//! automatic capitals. The `input` event reports the user's changes, undo's
//! included; setting `value` from code does not fire it. Its listener is handed to
//! the browser for good (`forget`), so it keeps reporting when the `CodeEditor` is
//! dropped.

use std::rc::Rc;

use naui::{Error, NativeHost, Result, Ui};
use wasm_bindgen::closure::Closure;
use wasm_bindgen::JsCast;
use web_sys::{HtmlDocument, HtmlTextAreaElement};

use crate::Events;

pub(crate) struct Platform {
    area: HtmlTextAreaElement,
    events: Rc<Events>,
}

fn error(what: &str) -> Error {
    Error::new("CodeEditor", what)
}

fn document() -> Option<HtmlDocument> {
    web_sys::window()?.document()?.dyn_into().ok()
}

impl Platform {
    pub(crate) fn new(_ui: &Ui, host: &NativeHost, events: Rc<Events>) -> Result<Platform> {
        let document = web_sys::window()
            .and_then(|window| window.document())
            .ok_or_else(|| error("no document"))?;
        let area: HtmlTextAreaElement = document
            .create_element("textarea")
            .map_err(|_| error("could not make a <textarea>"))?
            .dyn_into()
            .map_err(|_| error("could not make a <textarea>"))?;
        // コードは打ったとおりに残す: 折り返し・綴りの検査・自動の大文字をやめる。
        let _ = area.set_attribute("wrap", "off");
        let _ = area.set_attribute("spellcheck", "false");
        let _ = area.set_attribute("autocapitalize", "off");
        let _ = area.set_attribute("autocomplete", "off");
        let _ = area.set_attribute("autocorrect", "off");
        let style = area.style();
        let _ = style.set_property(
            "font-family",
            "ui-monospace, SFMono-Regular, Menlo, Consolas, monospace",
        );
        let _ = style.set_property("white-space", "pre");
        let _ = style.set_property("overflow", "auto");
        let _ = style.set_property("resize", "none");
        let _ = style.set_property("tab-size", "4");
        let _ = style.set_property("box-sizing", "border-box");
        let _ = style.set_property("margin", "0");

        let on_input = Closure::<dyn FnMut()>::new({
            let events = events.clone();
            let area = area.clone();
            move || events.changed(&area.value())
        });
        let _ = area.add_event_listener_with_callback("input", on_input.as_ref().unchecked_ref());
        on_input.forget();
        host.backend().set_hosted_element(Some(&area));
        Ok(Platform { area, events })
    }

    pub(crate) fn events(&self) -> &Events {
        &self.events
    }

    pub(crate) fn text(&self) -> String {
        self.area.value()
    }

    pub(crate) fn set_text(&self, text: &str) {
        self.area.set_value(text);
    }

    pub(crate) fn set_language(&self, _language: Option<&str>) {
        // <textarea> は色を出せない。
    }

    pub(crate) fn set_read_only(&self, read_only: bool) {
        self.area.set_read_only(read_only);
    }

    pub(crate) fn is_read_only(&self) -> bool {
        self.area.read_only()
    }

    pub(crate) fn enter_text(&self, text: &str) {
        // 全体を選んで insertText で打ち込む。打った文字と同じく取り消せて、input
        // イベントも出る。使えないブラウザでは値を入れて input を出す。
        let _ = self.area.focus();
        self.area.select();
        let inserted = document().is_some_and(|document| {
            document
                .exec_command_with_show_ui_and_value("insertText", false, text)
                .unwrap_or(false)
        });
        if !inserted || self.area.value() != text {
            self.area.set_value(text);
            if let Ok(event) = web_sys::Event::new("input") {
                let _ = self.area.dispatch_event(&event);
            }
        }
    }

    pub(crate) fn undo(&self) {
        let _ = self.area.focus();
        if let Some(document) = document() {
            let _ = document.exec_command("undo");
        }
    }

    pub(crate) fn redo(&self) {
        let _ = self.area.focus();
        if let Some(document) = document() {
            let _ = document.exec_command("redo");
        }
    }

    pub(crate) fn is_colored(&self, _index: usize) -> bool {
        false
    }

    /// No colors are drawn, so none lie off the text's lines.
    pub(crate) fn lines_line_up(&self) -> bool {
        true
    }
}
