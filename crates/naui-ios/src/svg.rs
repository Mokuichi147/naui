//! SVG pictures in an `Image`, drawn by WebKit.
//!
//! UIKit reads no SVG, and has no public way to draw one. WebKit is the part of iOS
//! that does, so the picture is an `<img>` in a `WKWebView` laid over the image view.
//! As in a browser, an SVG in an `<img>` runs no scripts and loads nothing else.
//!
//! `objc2-web-kit` declares `WKWebView` for macOS only, so the parts used here are
//! declared below.

use std::cell::RefCell;

use naui_core::Fit;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{
    define_class, extern_class, extern_conformance, extern_methods, extern_protocol, msg_send,
    DefinedClass, MainThreadMarker, MainThreadOnly,
};
use objc2_core_foundation::CGRect;
use objc2_foundation::{
    NSData, NSDataBase64EncodingOptions, NSObject, NSObjectProtocol, NSString, NSURL,
};
use objc2_ui_kit::{
    NSObjectUIAccessibility as _, UIColor, UIResponder, UIView, UIViewAutoresizing,
};

#[link(name = "WebKit", kind = "framework")]
extern "C" {}

extern_class!(
    /// WebKit's web view.
    #[unsafe(super(UIView, UIResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    pub(crate) struct WKWebView;
);

extern_conformance!(
    unsafe impl NSObjectProtocol for WKWebView {}
);

extern_protocol!(
    // extern_protocol! が作る内部の trait へは doc が渡らない。
    #[allow(clippy::missing_safety_doc)]
    /// The one notification used here, optional in WebKit's protocol.
    ///
    /// # Safety
    ///
    /// The method has to keep the signature WebKit calls it with.
    unsafe trait WKNavigationDelegate: NSObjectProtocol + MainThreadOnly {
        #[optional]
        #[unsafe(method(webViewWebContentProcessDidTerminate:))]
        fn did_terminate(&self, view: &WKWebView);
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
        #[unsafe(method(loadHTMLString:baseURL:))]
        fn load_html_string(
            &self,
            html: &NSString,
            base: Option<&NSURL>,
        ) -> Option<Retained<AnyObject>>;
    );
}

define_class!(
    // SAFETY: WKWebView はサブクラス化してよく、Drop も持たない。
    #[unsafe(super(WKWebView, UIView, UIResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "NauiSvgView"]
    #[ivars = RefCell<String>]
    pub(crate) struct SvgView;

    unsafe impl NSObjectProtocol for SvgView {}

    unsafe impl WKNavigationDelegate for SvgView {
        // 裏にいる間に、描いているプロセスごと片付けられることがある。
        #[unsafe(method(webViewWebContentProcessDidTerminate:))]
        fn did_terminate(&self, _view: &WKWebView) {
            self.load();
        }
    }
);

impl SvgView {
    /// A view filling `parent`, put inside it.
    pub(crate) fn new_in(parent: &UIView) -> Retained<Self> {
        let mtm = MainThreadMarker::from(parent);
        let this = Self::alloc(mtm).set_ivars(RefCell::default());
        // SAFETY: initWithFrame: は WKWebView の初期化メソッド (既定の設定になる)。
        let this: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: CGRect::ZERO] };
        this.set_navigation_delegate(Some(ProtocolObject::from_ref(&*this)));
        // 絵の透けるところは、後ろの画面が見えるようにする。
        this.setOpaque(false);
        this.setBackgroundColor(Some(&UIColor::clearColor()));
        this.setUserInteractionEnabled(false);
        // 読み上げるのは、画像に付けた説明だけ。
        this.setAccessibilityElementsHidden(true, mtm);
        this.setFrame(parent.bounds());
        this.setAutoresizingMask(
            UIViewAutoresizing::FlexibleWidth | UIViewAutoresizing::FlexibleHeight,
        );
        parent.addSubview(&this);
        this
    }

    pub(crate) fn show(&self, svg: &NSData, fit: Fit) {
        let data = svg.base64EncodedStringWithOptions(NSDataBase64EncodingOptions::empty());
        *self.ivars().borrow_mut() = page(&data.to_string(), fit);
        self.load();
    }

    fn load(&self) {
        let html = NSString::from_str(&self.ivars().borrow());
        self.load_html_string(&html, None);
    }
}

/// The page showing the SVG in `base64`, fitted as `UIImageView` fits a picture.
fn page(base64: &str, fit: Fit) -> String {
    let fit = match fit {
        Fit::Contain => "contain",
        Fit::Cover => "cover",
        Fit::Fill => "fill",
        Fit::None => "none",
    };
    format!(
        "<!DOCTYPE html><meta name=\"viewport\" content=\"width=device-width\">\
         <style>html,body{{margin:0;height:100%;overflow:hidden;background:transparent}}\
         img{{display:block;width:100%;height:100%;object-fit:{fit}}}</style>\
         <img alt=\"\" src=\"data:image/svg+xml;base64,{base64}\">"
    )
}
