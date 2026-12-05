//! Windows: WinUI 3's `WebView2` control (Microsoft Edge WebView2).
//!
//! naui-winui3's projection does not have `WebView2`, and projecting the class
//! with `windows-bindgen` brings in every member it inherits, many of whose types
//! naui-winui3 leaves out. So the few members used here are projected by hand in
//! [`abi`]: the IIDs and the order of `IWebView2`'s vtable are those
//! `windows-bindgen` 0.62 writes from `Microsoft.UI.Xaml.winmd` (Windows App SDK
//! 2.3) and `Microsoft.Web.WebView2.Core.winmd` (WebView2 1.0.3719).
//!
//! The control loads its engine (`CoreWebView2`) on its own the first time
//! `Source` is set, but `NavigateToString` needs it loaded already, so HTML given
//! before that waits for `CoreWebView2Initialized`.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::thread::ThreadId;

use naui::{Error, NativeHost, Result};
use naui_winui3::Microsoft::UI::Xaml::UIElement;
use windows::Foundation::{TypedEventHandler, Uri};
use windows_core::{Interface, HSTRING};

use crate::Events;

use abi::{CoreWebView2InitializedEventArgs, CoreWebView2NavigationCompletedEventArgs, WebView2};

pub(crate) struct Platform {
    view: WebView2,
    state: Rc<State>,
}

struct State {
    events: Rc<Events>,
    /// Whether the engine has loaded (`CoreWebView2Initialized` came without an
    /// error).
    ready: RefCell<bool>,
    /// HTML waiting for the engine to load.
    pending_html: RefCell<Option<String>>,
    /// Whether the page asked for last is HTML given as a string.
    showing_html: RefCell<bool>,
}

fn error(what: impl std::fmt::Display) -> Error {
    Error::new("WebView", what.to_string())
}

impl Platform {
    pub(crate) fn new(host: &NativeHost, events: Rc<Events>) -> Result<Platform> {
        let view = WebView2::new().map_err(error)?;
        let state = Rc::new(State {
            events,
            ready: RefCell::new(false),
            pending_html: RefCell::new(None),
            showing_html: RefCell::new(false),
        });

        let completed = UiThread::new(state.clone());
        view.navigation_completed(&TypedEventHandler::<
            WebView2,
            CoreWebView2NavigationCompletedEventArgs,
        >::new(move |_, _| {
            completed.get().events.loaded();
            Ok(())
        }))
        .map_err(error)?;

        let initialized = UiThread::new(state.clone());
        view.core_webview2_initialized(&TypedEventHandler::<
            WebView2,
            CoreWebView2InitializedEventArgs,
        >::new(move |sender, args| {
            let state = initialized.get();
            let failed = args
                .as_ref()
                .is_some_and(|args| args.exception().is_ok_and(|code| code.is_err()));
            if failed {
                return Ok(());
            }
            *state.ready.borrow_mut() = true;
            let html = state.pending_html.borrow_mut().take();
            if let (Some(html), Some(view)) = (html, sender.as_ref()) {
                view.navigate_to_string(&HSTRING::from(html))?;
            }
            Ok(())
        }))
        .map_err(error)?;

        let element: UIElement = view.cast().map_err(error)?;
        host.backend().set_hosted_element(Some(&element));
        Ok(Platform { view, state })
    }

    pub(crate) fn events(&self) -> &Events {
        &self.state.events
    }

    pub(crate) fn load_url(&self, url: &str) {
        self.state.pending_html.borrow_mut().take();
        *self.state.showing_html.borrow_mut() = false;
        if let Ok(uri) = Uri::CreateUri(&HSTRING::from(url)) {
            let _ = self.view.set_source(&uri);
        }
    }

    pub(crate) fn load_html(&self, html: &str) {
        *self.state.showing_html.borrow_mut() = true;
        if *self.state.ready.borrow() {
            let _ = self.view.navigate_to_string(&HSTRING::from(html));
        } else {
            let first = self.state.pending_html.borrow().is_none();
            *self.state.pending_html.borrow_mut() = Some(html.to_string());
            if first {
                // 完了は CoreWebView2Initialized で受ける。
                let _ = self.view.ensure_core_webview2();
            }
        }
    }

    pub(crate) fn reload(&self) {
        if *self.state.ready.borrow() {
            let _ = self.view.reload();
        }
    }

    pub(crate) fn url(&self) -> Option<String> {
        if *self.state.showing_html.borrow() && self.state.pending_html.borrow().is_some() {
            return None;
        }
        let url = self.view.source().ok()?.AbsoluteUri().ok()?.to_string();
        // NavigateToString のページは、版によって about:blank か data: の URL になる。
        if *self.state.showing_html.borrow() && url.starts_with("data:") {
            return None;
        }
        Some(url)
    }
}

/// A value touched only on the thread that made it (the UI thread), so that it can
/// sit in a WinRT delegate, which must be `Send + Sync`. XAML calls its events on
/// the UI thread.
struct UiThread<T> {
    owner: ThreadId,
    value: T,
}

// SAFETY: `get` は作ったスレッド以外では panic するので、中身が別のスレッドで
// 触られることはない。WinRT のデリゲートに載せるためだけに主張する。
unsafe impl<T> Send for UiThread<T> {}
unsafe impl<T> Sync for UiThread<T> {}

impl<T> UiThread<T> {
    fn new(value: T) -> Arc<Self> {
        Arc::new(UiThread {
            owner: std::thread::current().id(),
            value,
        })
    }

    fn get(&self) -> &T {
        assert_eq!(
            std::thread::current().id(),
            self.owner,
            "naui-webview: the web view was used from a thread other than the UI thread"
        );
        &self.value
    }
}

/// The members of `WebView2` used here, projected by hand.
#[allow(non_snake_case, non_camel_case_types, clippy::upper_case_acronyms)]
mod abi {
    use std::ffi::c_void;

    use windows::Foundation::{TypedEventHandler, Uri};
    use windows_core::{
        IInspectable, IInspectable_Vtbl, IUnknown, Interface, Result, RuntimeName, RuntimeType,
        Type, HRESULT, HSTRING,
    };

    windows_core::imp::define_interface!(
        IWebView2,
        IWebView2_Vtbl,
        0x2b2c76c2_997c_5069_a8f0_9b84cd7e624b
    );
    impl RuntimeType for IWebView2 {
        const SIGNATURE: windows_core::imp::ConstBuffer =
            windows_core::imp::ConstBuffer::for_interface::<Self>();
    }

    type Unused = usize;
    type Event = unsafe extern "system" fn(*mut c_void, *mut c_void, *mut i64) -> HRESULT;

    /// `IWebView2`'s vtable, in its order. Slots not used are left as `usize`.
    #[repr(C)]
    pub struct IWebView2_Vtbl {
        pub base__: IInspectable_Vtbl,
        CoreWebView2: Unused,
        EnsureCoreWebView2Async:
            unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT,
        ExecuteScriptAsync: Unused,
        Source: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT,
        SetSource: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT,
        CanGoForward: Unused,
        SetCanGoForward: Unused,
        CanGoBack: Unused,
        SetCanGoBack: Unused,
        DefaultBackgroundColor: Unused,
        SetDefaultBackgroundColor: Unused,
        Reload: unsafe extern "system" fn(*mut c_void) -> HRESULT,
        GoForward: Unused,
        GoBack: Unused,
        NavigateToString: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT,
        Close: Unused,
        NavigationCompleted: Event,
        RemoveNavigationCompleted: Unused,
        WebMessageReceived: Unused,
        RemoveWebMessageReceived: Unused,
        NavigationStarting: Unused,
        RemoveNavigationStarting: Unused,
        CoreProcessFailed: Unused,
        RemoveCoreProcessFailed: Unused,
        CoreWebView2Initialized: Event,
        RemoveCoreWebView2Initialized: Unused,
    }

    windows_core::imp::define_interface!(
        IWebView2Factory,
        IWebView2Factory_Vtbl,
        0xfb4ec2ce_3074_5c42_b655_64fb81fbd040
    );

    #[repr(C)]
    pub struct IWebView2Factory_Vtbl {
        pub base__: IInspectable_Vtbl,
        CreateInstance: unsafe extern "system" fn(
            *mut c_void,
            *mut c_void,
            *mut *mut c_void,
            *mut *mut c_void,
        ) -> HRESULT,
    }

    /// `Microsoft.UI.Xaml.Controls.WebView2`.
    #[repr(transparent)]
    #[derive(Clone, PartialEq, Eq, Debug)]
    pub struct WebView2(IUnknown);
    windows_core::imp::interface_hierarchy!(WebView2, IUnknown, IInspectable);
    impl RuntimeType for WebView2 {
        const SIGNATURE: windows_core::imp::ConstBuffer =
            windows_core::imp::ConstBuffer::for_class::<Self, IWebView2>();
    }
    unsafe impl Interface for WebView2 {
        type Vtable = IWebView2_Vtbl;
        const IID: windows_core::GUID = <IWebView2 as Interface>::IID;
    }
    impl RuntimeName for WebView2 {
        const NAME: &'static str = "Microsoft.UI.Xaml.Controls.WebView2";
    }

    impl WebView2 {
        pub fn new() -> Result<WebView2> {
            let factory = windows_core::factory::<WebView2, IWebView2Factory>()?;
            unsafe {
                let mut inner = core::ptr::null_mut();
                let mut result = core::ptr::null_mut();
                (factory.vtable().CreateInstance)(
                    factory.as_raw(),
                    core::ptr::null_mut(),
                    &mut inner,
                    &mut result,
                )
                .ok()?;
                // 合成しない (outer が null) ので、inner は返らない。
                Type::from_abi(result)
            }
        }

        pub fn source(&self) -> Result<Uri> {
            unsafe {
                let mut result = core::ptr::null_mut();
                (self.vtable().Source)(self.as_raw(), &mut result).ok()?;
                Type::from_abi(result)
            }
        }

        pub fn set_source(&self, uri: &Uri) -> Result<()> {
            unsafe { (self.vtable().SetSource)(self.as_raw(), uri.as_raw()).ok() }
        }

        pub fn navigate_to_string(&self, html: &HSTRING) -> Result<()> {
            unsafe {
                (self.vtable().NavigateToString)(self.as_raw(), core::mem::transmute_copy(html))
                    .ok()
            }
        }

        pub fn reload(&self) -> Result<()> {
            unsafe { (self.vtable().Reload)(self.as_raw()).ok() }
        }

        /// Starts loading the engine. The `IAsyncAction` it returns is let go: the
        /// end is reported by `CoreWebView2Initialized`.
        pub fn ensure_core_webview2(&self) -> Result<()> {
            unsafe {
                let mut action = core::ptr::null_mut();
                (self.vtable().EnsureCoreWebView2Async)(self.as_raw(), &mut action).ok()?;
                drop(IInspectable::from_raw(action));
                Ok(())
            }
        }

        pub fn navigation_completed(
            &self,
            handler: &TypedEventHandler<WebView2, CoreWebView2NavigationCompletedEventArgs>,
        ) -> Result<i64> {
            unsafe {
                let mut token = 0;
                (self.vtable().NavigationCompleted)(self.as_raw(), handler.as_raw(), &mut token)
                    .map(|| token)
            }
        }

        pub fn core_webview2_initialized(
            &self,
            handler: &TypedEventHandler<WebView2, CoreWebView2InitializedEventArgs>,
        ) -> Result<i64> {
            unsafe {
                let mut token = 0;
                (self.vtable().CoreWebView2Initialized)(self.as_raw(), handler.as_raw(), &mut token)
                    .map(|| token)
            }
        }
    }

    windows_core::imp::define_interface!(
        ICoreWebView2InitializedEventArgs,
        ICoreWebView2InitializedEventArgs_Vtbl,
        0xee59d277_8b2e_57ab_8631_91d27b12ebd9
    );
    impl RuntimeType for ICoreWebView2InitializedEventArgs {
        const SIGNATURE: windows_core::imp::ConstBuffer =
            windows_core::imp::ConstBuffer::for_interface::<Self>();
    }

    #[repr(C)]
    pub struct ICoreWebView2InitializedEventArgs_Vtbl {
        pub base__: IInspectable_Vtbl,
        Exception: unsafe extern "system" fn(*mut c_void, *mut HRESULT) -> HRESULT,
    }

    /// `Microsoft.UI.Xaml.Controls.CoreWebView2InitializedEventArgs`.
    #[repr(transparent)]
    #[derive(Clone, PartialEq, Eq, Debug)]
    pub struct CoreWebView2InitializedEventArgs(IUnknown);
    windows_core::imp::interface_hierarchy!(
        CoreWebView2InitializedEventArgs,
        IUnknown,
        IInspectable
    );
    impl RuntimeType for CoreWebView2InitializedEventArgs {
        const SIGNATURE: windows_core::imp::ConstBuffer =
            windows_core::imp::ConstBuffer::for_class::<Self, ICoreWebView2InitializedEventArgs>();
    }
    unsafe impl Interface for CoreWebView2InitializedEventArgs {
        type Vtable = ICoreWebView2InitializedEventArgs_Vtbl;
        const IID: windows_core::GUID = <ICoreWebView2InitializedEventArgs as Interface>::IID;
    }
    impl RuntimeName for CoreWebView2InitializedEventArgs {
        const NAME: &'static str = "Microsoft.UI.Xaml.Controls.CoreWebView2InitializedEventArgs";
    }

    impl CoreWebView2InitializedEventArgs {
        /// The error the engine failed to load with, or a success code.
        pub fn exception(&self) -> Result<HRESULT> {
            unsafe {
                let mut result = HRESULT(0);
                (self.vtable().Exception)(self.as_raw(), &mut result).map(|| result)
            }
        }
    }

    windows_core::imp::define_interface!(
        ICoreWebView2NavigationCompletedEventArgs,
        ICoreWebView2NavigationCompletedEventArgs_Vtbl,
        0x4865e238_036a_5664_95a3_447ec44cf498
    );
    impl RuntimeType for ICoreWebView2NavigationCompletedEventArgs {
        const SIGNATURE: windows_core::imp::ConstBuffer =
            windows_core::imp::ConstBuffer::for_interface::<Self>();
    }

    #[repr(C)]
    pub struct ICoreWebView2NavigationCompletedEventArgs_Vtbl {
        pub base__: IInspectable_Vtbl,
    }

    /// `Microsoft.Web.WebView2.Core.CoreWebView2NavigationCompletedEventArgs`. Only
    /// its type is needed, to name the event's delegate.
    #[repr(transparent)]
    #[derive(Clone, PartialEq, Eq, Debug)]
    pub struct CoreWebView2NavigationCompletedEventArgs(IUnknown);
    windows_core::imp::interface_hierarchy!(
        CoreWebView2NavigationCompletedEventArgs,
        IUnknown,
        IInspectable
    );
    impl RuntimeType for CoreWebView2NavigationCompletedEventArgs {
        const SIGNATURE: windows_core::imp::ConstBuffer = windows_core::imp::ConstBuffer::for_class::<
            Self,
            ICoreWebView2NavigationCompletedEventArgs,
        >();
    }
    unsafe impl Interface for CoreWebView2NavigationCompletedEventArgs {
        type Vtable = ICoreWebView2NavigationCompletedEventArgs_Vtbl;
        const IID: windows_core::GUID =
            <ICoreWebView2NavigationCompletedEventArgs as Interface>::IID;
    }
    impl RuntimeName for CoreWebView2NavigationCompletedEventArgs {
        const NAME: &'static str =
            "Microsoft.Web.WebView2.Core.CoreWebView2NavigationCompletedEventArgs";
    }
}
