//! iOS: `WKWebView`.
//!
//! The same shape as on macOS: `WKWebView` holds its navigation delegate weakly, so
//! the view itself is the delegate, a subclass that answers `WKNavigationDelegate` and
//! carries the shared [`Events`] in its instance variables.
//!
//! `objc2-web-kit` declares `WKWebView` for macOS only, so the parts used here are
//! declared below.

use std::rc::Rc;

use naui::{Error, NativeHost, Result};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{
    define_class, extern_class, extern_conformance, extern_methods, extern_protocol, msg_send,
    DefinedClass, MainThreadMarker, MainThreadOnly,
};
use objc2_core_foundation::CGRect;
use objc2_foundation::{NSError, NSObject, NSObjectProtocol, NSString, NSURLRequest, NSURL};
use objc2_ui_kit::{UIResponder, UIView};

use crate::Events;

#[link(name = "WebKit", kind = "framework")]
extern "C" {}

extern_class!(
    /// WebKit's web view.
    #[unsafe(super(UIView, UIResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    struct WKWebView;
);

extern_conformance!(
    unsafe impl NSObjectProtocol for WKWebView {}
);

extern_protocol!(
    // extern_protocol! が作る内部の trait へは doc が渡らない。
    #[allow(clippy::missing_safety_doc)]
    /// The notifications used here. All of them are optional in WebKit's protocol.
    ///
    /// # Safety
    ///
    /// The methods have to keep the signatures WebKit calls them with.
    unsafe trait WKNavigationDelegate: NSObjectProtocol + MainThreadOnly {
        #[optional]
        #[unsafe(method(webView:didFinishNavigation:))]
        fn did_finish(&self, view: &WKWebView, navigation: Option<&AnyObject>);

        #[optional]
        #[unsafe(method(webView:didFailNavigation:withError:))]
        fn did_fail(&self, view: &WKWebView, navigation: Option<&AnyObject>, error: &NSError);

        #[optional]
        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        fn did_fail_provisional(
            &self,
            view: &WKWebView,
            navigation: Option<&AnyObject>,
            error: &NSError,
        );
    }
);

impl WKWebView {
    extern_methods!(
        // 参照は弱い (WebKit が weak と宣言している)。
        #[unsafe(method(setNavigationDelegate:))]
        fn set_navigation_delegate(
            &self,
            delegate: Option<&ProtocolObject<dyn WKNavigationDelegate>>,
        );

        // 戻り値の WKNavigation は使わない。
        #[unsafe(method(loadRequest:))]
        fn load_request(&self, request: &NSURLRequest) -> Option<Retained<AnyObject>>;

        #[unsafe(method(loadHTMLString:baseURL:))]
        fn load_html_string(
            &self,
            html: &NSString,
            base: Option<&NSURL>,
        ) -> Option<Retained<AnyObject>>;

        #[unsafe(method(reload))]
        fn reload(&self) -> Option<Retained<AnyObject>>;

        #[unsafe(method(URL))]
        fn url(&self) -> Option<Retained<NSURL>>;
    );
}

define_class!(
    // SAFETY: WKWebView はサブクラス化してよく、Drop も持たない。
    #[unsafe(super(WKWebView, UIView, UIResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "NauiWebViewWKWebView"]
    #[ivars = Rc<Events>]
    struct NauiWebView;

    unsafe impl NSObjectProtocol for NauiWebView {}

    unsafe impl WKNavigationDelegate for NauiWebView {
        #[unsafe(method(webView:didFinishNavigation:))]
        fn did_finish(&self, _view: &WKWebView, _navigation: Option<&AnyObject>) {
            self.ivars().loaded();
        }

        #[unsafe(method(webView:didFailNavigation:withError:))]
        fn did_fail(&self, _view: &WKWebView, _navigation: Option<&AnyObject>, _error: &NSError) {
            self.ivars().loaded();
        }

        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        fn did_fail_provisional(
            &self,
            _view: &WKWebView,
            _navigation: Option<&AnyObject>,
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
        let this = NauiWebView::alloc(mtm).set_ivars(events);
        // SAFETY: initWithFrame: は WKWebView の初期化メソッド (既定の設定になる)。
        let view: Retained<NauiWebView> =
            unsafe { msg_send![super(this), initWithFrame: CGRect::ZERO] };
        view.set_navigation_delegate(Some(ProtocolObject::from_ref(&*view)));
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
        self.view
            .load_request(&NSURLRequest::requestWithURL(&ns_url));
        Ok(())
    }

    pub(crate) fn load_html(&self, html: &str) {
        self.view.load_html_string(&NSString::from_str(html), None);
    }

    pub(crate) fn reload(&self) {
        self.view.reload();
    }

    pub(crate) fn url(&self) -> Option<String> {
        Some(self.view.url()?.absoluteString()?.to_string())
    }
}
