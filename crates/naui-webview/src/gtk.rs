//! Linux: `WebKitWebView` from WebKitGTK 6.0, the GTK 4 version.
//!
//! The signal handler holds the shared [`Events`], so it lives as long as the
//! widget, which naui's host holds.

use std::rc::Rc;

use naui::{NativeHost, Result};
use webkit6::prelude::*;
use webkit6::{LoadEvent, WebView};

use crate::Events;

pub(crate) struct Platform {
    view: WebView,
    events: Rc<Events>,
}

impl Platform {
    pub(crate) fn new(host: &NativeHost, events: Rc<Events>) -> Result<Platform> {
        let view = WebView::new();
        view.connect_load_changed({
            let events = events.clone();
            move |_, event| {
                // 失敗したときも、load-failed の後に FINISHED が来る。
                if event == LoadEvent::Finished {
                    events.loaded();
                }
            }
        });
        host.backend().set_hosted_widget(Some(&view));
        Ok(Platform { view, events })
    }

    pub(crate) fn events(&self) -> &Events {
        &self.events
    }

    pub(crate) fn load_url(&self, url: &str) -> Result<()> {
        self.view.load_uri(url);
        Ok(())
    }

    pub(crate) fn load_html(&self, html: &str) {
        self.view.load_html(html, None);
    }

    pub(crate) fn reload(&self) {
        self.view.reload();
    }

    pub(crate) fn url(&self) -> Option<String> {
        self.view.uri().map(String::from)
    }
}
