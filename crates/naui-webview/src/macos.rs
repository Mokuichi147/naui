//! macOS: `WKWebView`.
//!
//! `WKWebView` holds its navigation delegate weakly, so the view itself is the
//! delegate: a subclass that answers `WKNavigationDelegate` and carries the shared
//! [`Events`] in its instance variables. It lives as long as naui's host holds it,
//! with nothing else to keep alive.

use std::rc::Rc;

use naui::{Error, NativeHost, Result};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSResponder, NSView};
use objc2_foundation::{
    NSError, NSObject, NSObjectProtocol, NSRect, NSString, NSURLRequest, NSURL,
};
use objc2_web_kit::{WKNavigation, WKNavigationDelegate, WKWebView, WKWebViewConfiguration};

use crate::Events;

define_class!(
    // SAFETY: WKWebView はサブクラス化してよく、Drop も持たない。
    #[unsafe(super(WKWebView, NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "NauiWebViewWKWebView"]
    #[ivars = Rc<Events>]
    struct NauiWebView;

    unsafe impl NSObjectProtocol for NauiWebView {}

    unsafe impl WKNavigationDelegate for NauiWebView {
        #[unsafe(method(webView:didFinishNavigation:))]
        fn did_finish(&self, _view: &WKWebView, _navigation: Option<&WKNavigation>) {
            self.ivars().loaded();
        }

        #[unsafe(method(webView:didFailNavigation:withError:))]
        fn did_fail(&self, _view: &WKWebView, _navigation: Option<&WKNavigation>, _error: &NSError) {
            self.ivars().loaded();
        }

        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        fn did_fail_provisional(
            &self,
            _view: &WKWebView,
            _navigation: Option<&WKNavigation>,
            _error: &NSError,
        ) {
            self.ivars().loaded();
        }
    }
);

pub(crate) struct Platform {
    view: Retained<NauiWebView>,
}

impl Platform {
    pub(crate) fn new(host: &NativeHost, events: Rc<Events>) -> Result<Platform> {
        let mtm = MainThreadMarker::new()
            .ok_or_else(|| Error::new("WebView", "must be made on the main thread"))?;
        let configuration = unsafe { WKWebViewConfiguration::new(mtm) };
        let this = NauiWebView::alloc(mtm).set_ivars(events);
        let view: Retained<NauiWebView> = unsafe {
            msg_send![super(this), initWithFrame: NSRect::ZERO, configuration: &*configuration]
        };
        unsafe { view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*view))) };
        host.backend().set_hosted_view(Some(&view));
        Ok(Platform { view })
    }

    pub(crate) fn events(&self) -> &Events {
        self.view.ivars()
    }

    pub(crate) fn load_url(&self, url: &str) -> Result<()> {
        let Some(ns_url) = NSURL::URLWithString(&NSString::from_str(url)) else {
            return Err(Error::new(
                "WebView",
                format!("cannot load {url:?}: not a URL"),
            ));
        };
        let request = NSURLRequest::requestWithURL(&ns_url);
        unsafe { self.view.loadRequest(&request) };
        Ok(())
    }

    pub(crate) fn load_html(&self, html: &str) {
        unsafe {
            self.view
                .loadHTMLString_baseURL(&NSString::from_str(html), None)
        };
    }

    pub(crate) fn reload(&self) {
        unsafe { self.view.reload() };
    }

    pub(crate) fn url(&self) -> Option<String> {
        let url = unsafe { self.view.URL() }?;
        Some(url.absoluteString()?.to_string())
    }
}
