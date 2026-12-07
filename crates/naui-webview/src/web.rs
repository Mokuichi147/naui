//! The Web: an `<iframe>`.
//!
//! `src` loads a URL and `srcdoc` a string of HTML (`srcdoc` wins while it is set,
//! so loading a URL removes it). The `load` event's listener is handed to the
//! browser for good (`forget`), so it keeps reporting when the `WebView` is dropped.

use std::cell::Cell;
use std::rc::Rc;

use naui::{Error, NativeHost, Result};
use wasm_bindgen::closure::Closure;
use wasm_bindgen::JsCast;
use web_sys::HtmlIFrameElement;

use crate::Events;

pub(crate) struct Platform {
    frame: HtmlIFrameElement,
    events: Rc<Events>,
    /// Whether something was asked to load. An `<iframe>` with neither `src` nor
    /// `srcdoc` loads `about:blank` and fires `load` as it joins the page, which is
    /// not a page the app loaded.
    requested: Rc<Cell<bool>>,
}

fn error(what: &str) -> Error {
    Error::new("WebView", what)
}

impl Platform {
    pub(crate) fn new(host: &NativeHost, events: Rc<Events>) -> Result<Platform> {
        let document = web_sys::window()
            .and_then(|window| window.document())
            .ok_or_else(|| error("no document"))?;
        let frame: HtmlIFrameElement = document
            .create_element("iframe")
            .map_err(|_| error("could not make an <iframe>"))?
            .dyn_into()
            .map_err(|_| error("could not make an <iframe>"))?;
        let style = frame.style();
        let _ = style.set_property("border", "0");
        let _ = style.set_property("display", "block");
        let requested = Rc::new(Cell::new(false));
        let on_load = Closure::<dyn FnMut()>::new({
            let events = events.clone();
            let requested = requested.clone();
            move || {
                if requested.get() {
                    events.loaded();
                }
            }
        });
        let _ = frame.add_event_listener_with_callback("load", on_load.as_ref().unchecked_ref());
        on_load.forget();
        host.backend().set_hosted_element(Some(&frame));
        Ok(Platform {
            frame,
            events,
            requested,
        })
    }

    pub(crate) fn events(&self) -> &Events {
        &self.events
    }

    pub(crate) fn load_url(&self, url: &str) -> Result<()> {
        self.requested.set(true);
        let _ = self.frame.remove_attribute("srcdoc");
        self.frame.set_src(url);
        Ok(())
    }

    pub(crate) fn load_html(&self, html: &str) {
        self.requested.set(true);
        self.frame.set_srcdoc(html);
    }

    pub(crate) fn reload(&self) {
        if !self.requested.get() {
            return;
        }
        // 同じオリジンなら location.reload()。別のオリジンでは触れないので、
        // 属性を書き直して読み込み直させる。
        let reloaded = self
            .frame
            .content_window()
            .is_some_and(|window| window.location().reload().is_ok());
        if !reloaded {
            if let Some(html) = self.frame.get_attribute("srcdoc") {
                self.frame.set_srcdoc(&html);
            } else {
                self.frame.set_src(&self.frame.src());
            }
        }
    }

    pub(crate) fn url(&self) -> Option<String> {
        // 同じオリジンなら中のページの URL (リンクをたどった先も) が読める。
        // 別のオリジンでは読めないので、最後に読み込ませた URL を返す。
        let href = self
            .frame
            .content_window()
            .and_then(|window| window.location().href().ok());
        if self.frame.has_attribute("srcdoc") {
            // srcdoc のページは親と同じオリジンなので、いつも読める。
            return href;
        }
        match href {
            Some(href) if !href.starts_with("about:") => Some(href),
            _ => Some(self.frame.src()),
        }
    }
}
