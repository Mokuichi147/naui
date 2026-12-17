//! A web view for [naui](https://crates.io/crates/naui): each platform's own
//! browser engine placed among naui's widgets through
//! [`NativeHost`].
//!
//! | macOS | iOS | Linux | Windows | Web |
//! | --- | --- | --- | --- | --- |
//! | `WKWebView` (WebKit) | `WKWebView` (WebKit) | `WebKitWebView` (WebKitGTK 6.0) | `WebView2` (WinUI 3, Microsoft Edge WebView2) | `<iframe>` |
//!
//! ```no_run
//! use naui::Settings;
//! use naui_webview::WebView;
//!
//! fn main() -> naui::Result<()> {
//!     naui::run(Settings::new("browser"), |ui| {
//!         let window = ui.window("Browser", 900.0, 600.0)?;
//!         let web = WebView::new(ui)?;
//!         web.load_url("https://example.com")?;
//!         web.on_load({
//!             let web = web.clone();
//!             move || println!("loaded {:?}", web.url())
//!         });
//!         window.set_child(&web);
//!         window.show();
//!         Ok(())
//!     })
//! }
//! ```
//!
//! # What all five share
//!
//! The API is what an `<iframe>` can do as well, so it behaves the same on all
//! five: load a URL ([`WebView::load_url`]) or a string of HTML
//! ([`WebView::load_html`]), [`reload`](WebView::reload), be told when a page has
//! loaded ([`WebView::on_load`]) and read the URL shown ([`WebView::url`]).
//!
//! Going back and forward, running scripts and passing messages to the page are not
//! part of it: an `<iframe>` showing another origin allows none of them. They are
//! left for later, for the platforms that have them.
//!
//! # Requirements
//!
//! - **iOS** applies App Transport Security to the pages, so an `http:` page needs an
//!   exception in the app's `Info.plist` (`NSAppTransportSecurity`).
//! - **Linux** needs WebKitGTK 6.0 (`libwebkitgtk-6.0-dev` on Debian and Ubuntu,
//!   `webkitgtk6.0-devel` on Fedora) to build and run.
//! - **Windows** needs the Microsoft Edge WebView2 Runtime, which Windows 11 has
//!   (and Windows 10 receives with Edge). The control comes with the Windows App
//!   SDK runtime that naui already uses, but its engine is in WebView2's
//!   `Microsoft.Web.WebView2.Core.dll`, which the build script fetches from
//!   nuget.org and places next to the exes in the target directory: ship it next to
//!   your exe, or the view stays empty. The engine keeps its data in
//!   `%LOCALAPPDATA%\<exe name>\WebView2`, or in the folder
//!   `WEBVIEW2_USER_DATA_FOLDER` names when it is set before the first view is made.
//! - **The Web** shows pages in an `<iframe>`, so a site that forbids being framed
//!   (`X-Frame-Options`, `frame-ancestors`) is not shown, and the URL of a page from
//!   another origin cannot be read ([`WebView::url`] returns the URL that was
//!   loaded).

use std::cell::RefCell;
use std::rc::Rc;

use naui::{AsWidget, NativeHost, Result, Sizing, Ui, Widget};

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

/// A web page shown among naui's widgets.
///
/// It implements [`AsWidget`], so it goes into a container as it is
/// (`stack.append(&web)`), and the common methods
/// ([`set_sizing`](AsWidget::set_sizing), [`set_visible`](AsWidget::set_visible) and
/// the others) reach the [`NativeHost`] holding the platform's view. A web view has
/// no size of its own; it starts filling its parent and at least 120 by 80 pixels.
///
/// The page keeps loading and [`on_load`](Self::on_load) keeps being called when the
/// `WebView` is dropped, as long as it is in a window: the platform's view holds what
/// it needs. Clones share the same view.
#[derive(Clone)]
pub struct WebView {
    host: NativeHost,
    inner: Rc<platform::Platform>,
}

impl WebView {
    /// An empty web view. Load something with [`load_url`](Self::load_url) or
    /// [`load_html`](Self::load_html).
    pub fn new(ui: &Ui) -> Result<WebView> {
        let host = ui.native_host()?;
        host.set_sizing(Sizing::fill().min_width(120.0).min_height(80.0));
        let events = Rc::new(Events::default());
        let inner = platform::Platform::new(&host, events)?;
        Ok(WebView {
            host,
            inner: Rc::new(inner),
        })
    }

    /// Loads the page at `url` (`https:`, `file:`, `data:` and the others the engine
    /// knows).
    ///
    /// # Errors
    ///
    /// When the platform cannot take `url` as a URL: on Windows one that is not
    /// absolute (such as `example.com`), on macOS and iOS one `NSURL` cannot read. Nothing is
    /// loaded then. Linux and the Web hand any string to the engine, which shows its
    /// error page for one it cannot load.
    pub fn load_url(&self, url: &str) -> Result<()> {
        self.inner.load_url(url)
    }

    /// Shows `html`, a whole page as a string. Relative links and resources in it
    /// have no base to resolve against; give them absolute URLs.
    pub fn load_html(&self, html: &str) {
        self.inner.load_html(html)
    }

    /// Loads the page shown again.
    pub fn reload(&self) {
        self.inner.reload()
    }

    /// The URL of the page shown. `None` before anything is loaded, and while a page
    /// given to [`load_html`](Self::load_html) is shown.
    ///
    /// It follows the links the user clicks, except on the Web, where a page from
    /// another origin hides its URL: there it is the URL last given to
    /// [`load_url`](Self::load_url).
    pub fn url(&self) -> Option<String> {
        self.inner.url().filter(|url| is_page_url(url))
    }

    /// Called each time a page has finished loading: one given to
    /// [`load_url`](Self::load_url) or [`load_html`](Self::load_html), one the user
    /// went to by a link, or one loaded again. It is called after a page that failed
    /// to load too (the engine then shows its error page, or nothing). Calling it
    /// again replaces the previous closure.
    ///
    /// | macOS | iOS | Linux | Windows | Web |
    /// | --- | --- | --- | --- | --- |
    /// | `webView:didFinishNavigation:` and the two failures | the same as macOS | `load-changed` with `WEBKIT_LOAD_FINISHED` | `NavigationCompleted` | the `load` event |
    pub fn on_load(&self, f: impl FnMut() + 'static) {
        *self.inner.events().on_load.borrow_mut() = Some(Box::new(f));
    }

    /// The [`NativeHost`] the platform's view is placed in, to read its size or know
    /// when it joins a window.
    pub fn host(&self) -> &NativeHost {
        &self.host
    }
}

impl AsWidget for WebView {
    fn as_widget(&self) -> &dyn Widget {
        &self.host
    }
}

type LoadFn = dyn FnMut();

/// What the platform's view reports, shared with the closures it calls.
#[derive(Default)]
pub(crate) struct Events {
    on_load: RefCell<Option<Box<LoadFn>>>,
}

impl Events {
    pub(crate) fn loaded(&self) {
        // 呼んでいる間は取り出しておく。通知の中から on_load や load_url を
        // 呼んでもよいように。
        let Some(mut f) = self.on_load.borrow_mut().take() else {
            return;
        };
        f();
        let mut slot = self.on_load.borrow_mut();
        if slot.is_none() {
            *slot = Some(f);
        }
    }
}

/// Whether `url` names a page rather than the blank document an engine shows for
/// HTML given as a string (`about:blank`, `about:srcdoc`).
fn is_page_url(url: &str) -> bool {
    !url.is_empty() && !url.starts_with("about:")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn blank_documents_are_not_page_urls() {
        assert!(is_page_url("https://example.com/"));
        assert!(is_page_url("data:text/html,x"));
        assert!(!is_page_url("about:blank"));
        assert!(!is_page_url("about:srcdoc"));
        assert!(!is_page_url(""));
    }

    #[test]
    fn a_load_handler_can_replace_itself() {
        let events = Rc::new(Events::default());
        let calls = Rc::new(Cell::new(0));
        *events.on_load.borrow_mut() = Some(Box::new({
            let events = events.clone();
            let calls = calls.clone();
            move || {
                calls.set(calls.get() + 1);
                let calls = calls.clone();
                *events.on_load.borrow_mut() = Some(Box::new(move || calls.set(calls.get() + 10)));
            }
        }));
        events.loaded();
        events.loaded();
        assert_eq!(calls.get(), 11);
        // 何も無ければ何もしない。
        Events::default().loaded();
    }
}
