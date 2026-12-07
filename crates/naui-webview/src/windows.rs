//! Windows: WinUI 3's `WebView2` control (Microsoft Edge WebView2).
//!
//! naui-winui3's projection does not have `WebView2`, and projecting the class
//! with `windows-bindgen` brings in every member it inherits, many of whose types
//! naui-winui3 leaves out. So the few members used here are projected by hand in
//! [`abi`]: the IIDs and the order of `IWebView2`'s and `ICoreWebView2`'s vtables are
//! those `windows-bindgen` 0.62 writes from `Microsoft.UI.Xaml.winmd` (Windows App
//! SDK 2.3) and `Microsoft.Web.WebView2.Core.winmd` (WebView2 1.0.3719), and match
//! C++/WinRT's headers.
//!
//! The control's engine (`CoreWebView2`) lives in `Microsoft.Web.WebView2.Core.dll`,
//! which `build.rs` places next to the exe. Pages are loaded through the engine
//! (`Navigate`, `NavigateToString`), which is ready only after
//! `CoreWebView2Initialized`, so a page asked for before that waits for it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::thread::ThreadId;

use naui::{Error, NativeHost, Result};
use naui_winui3::Microsoft::UI::Xaml::UIElement;
use windows::Foundation::{TypedEventHandler, Uri};
use windows_core::{Interface, HSTRING};

use crate::Events;

use abi::{
    CoreWebView2, CoreWebView2InitializedEventArgs, CoreWebView2NavigationCompletedEventArgs,
    WebView2,
};

pub(crate) struct Platform {
    view: WebView2,
    state: Rc<State>,
}

/// A page asked for.
enum Page {
    Url(String),
    Html(String),
}

struct State {
    events: Rc<Events>,
    /// The engine, once `CoreWebView2Initialized` has come without an error.
    core: RefCell<Option<CoreWebView2>>,
    /// Whether the engine has been asked to load (`EnsureCoreWebView2Async`).
    starting: Cell<bool>,
    /// The page asked for before the engine had loaded.
    pending: RefCell<Option<Page>>,
    /// The HTML given last to `load_html`, for reloading it.
    html: RefCell<Option<String>>,
    /// The URL given last to `load_url`. The engine reports an empty `Source` for a
    /// `data:` URL, so it is read back from here then.
    requested_url: RefCell<Option<String>>,
    /// Whether a load started here has not finished yet.
    loading: Cell<bool>,
    /// A reload asked for while loading, done once the load has finished.
    reload_after_load: Cell<bool>,
}

fn error(what: impl std::fmt::Display) -> Error {
    Error::new("WebView", what.to_string())
}

impl State {
    /// Starts loading `page`, or keeps it until the engine has loaded.
    fn open(&self, view: &WebView2, page: Page) {
        match &page {
            Page::Url(url) => *self.requested_url.borrow_mut() = Some(url.clone()),
            Page::Html(html) => *self.html.borrow_mut() = Some(html.clone()),
        }
        self.reload_after_load.set(false);
        let core = self.core.borrow().clone();
        match core {
            Some(core) => self.start(&core, &page),
            None => {
                *self.pending.borrow_mut() = Some(page);
                if !self.starting.replace(true) {
                    // 完了は CoreWebView2Initialized で受ける。
                    let _ = view.ensure_core_webview2();
                }
            }
        }
    }

    /// Loads `page` in the engine.
    ///
    /// URLs go to the engine's `Navigate`, not to the XAML control's `Source`: the
    /// control's `NavigationCompleted` does not come for a `data:` URL, while the
    /// engine's does, so the loads are followed on the engine.
    fn start(&self, core: &CoreWebView2, page: &Page) {
        let started = match page {
            Page::Url(url) => core.navigate(&HSTRING::from(url.as_str())),
            Page::Html(html) => core.navigate_to_string(&HSTRING::from(html.as_str())),
        };
        self.loading.set(started.is_ok());
    }

    /// The URL of the page shown, as the engine reports it.
    fn source(&self, core: &CoreWebView2) -> Option<String> {
        let url = core.source().ok()?;
        if url.is_empty() {
            // data: の URL では Source が空になる。
            return self.requested_url.borrow().clone();
        }
        Some(url)
    }

    /// Whether the page shown is the one given to `load_html` (and not a page reached
    /// from it through a link).
    fn shows_html(&self, core: &CoreWebView2) -> bool {
        self.html.borrow().is_some() && core.source().is_ok_and(|url| is_string_page(&url))
    }

    fn reload(&self) {
        let core = self.core.borrow().clone();
        let Some(core) = core else {
            // 待っているページは、エンジンが起動すれば読み込まれる。
            return;
        };
        if self.loading.get() {
            // 読み込み中に頼まれた再読み込みは、終わってから行う (取りこぼさない)。
            self.reload_after_load.set(true);
            return;
        }
        if self.shows_html(&core) {
            // 文字列のページは、同じ文字列で開き直す。
            let html = self.html.borrow().clone();
            if let Some(html) = html {
                self.start(&core, &Page::Html(html));
            }
        } else if core.reload().is_ok() {
            self.loading.set(true);
        }
    }

    /// The engine's `NavigationCompleted`.
    fn loaded(&self) {
        self.loading.set(false);
        self.events.loaded();
        if self.reload_after_load.replace(false) {
            self.reload();
        }
    }
}

/// The URL the engine reports for a page given to `NavigateToString`: `about:blank`,
/// or with older engines a `data:` URL of the string.
fn is_string_page(url: &str) -> bool {
    url == "about:blank" || url.starts_with("data:text/html;charset=utf-8;base64,")
}

/// The environment variable the WebView2 loader reads the user data folder from.
const USER_DATA_FOLDER: &str = "WEBVIEW2_USER_DATA_FOLDER";

/// Points the engine's user data folder (cookies, cache, local storage) at
/// `%LOCALAPPDATA%\<exe name>\WebView2`, unless `WEBVIEW2_USER_DATA_FOLDER` is set
/// already.
///
/// Left alone, the XAML control of an unpackaged app puts the folder next to the exe
/// (`<exe>.WebView2`), which fails when the exe is installed somewhere the user cannot
/// write to, such as `Program Files`.
///
/// The folder is given through the environment variable rather than through a
/// `CoreWebView2Environment` handed to `EnsureCoreWebView2Async`: the loader reads the
/// variable for every engine the process starts, including one the control starts by
/// itself, and it needs no more of the engine's API projected by hand (the
/// environment's asynchronous factory and its options). The variable is set once,
/// before the first control is made.
fn place_user_data() {
    static PLACED: std::sync::Once = std::sync::Once::new();
    PLACED.call_once(|| {
        if std::env::var_os(USER_DATA_FOLDER).is_some() {
            return;
        }
        let Some(local) = std::env::var_os("LOCALAPPDATA") else {
            return;
        };
        let Some(name) = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.file_stem().map(|stem| stem.to_os_string()))
        else {
            return;
        };
        let folder = std::path::Path::new(&local).join(name).join("WebView2");
        std::env::set_var(USER_DATA_FOLDER, folder);
    });
}

impl Platform {
    pub(crate) fn new(host: &NativeHost, events: Rc<Events>) -> Result<Platform> {
        place_user_data();
        let view = WebView2::new().map_err(error)?;
        let state = Rc::new(State {
            events,
            core: RefCell::new(None),
            starting: Cell::new(false),
            pending: RefCell::new(None),
            html: RefCell::new(None),
            requested_url: RefCell::new(None),
            loading: Cell::new(false),
            reload_after_load: Cell::new(false),
        });

        let initialized = UiThread::new(state.clone());
        view.core_webview2_initialized(&TypedEventHandler::<
            WebView2,
            CoreWebView2InitializedEventArgs,
        >::new(move |sender, args| {
            let state = initialized.get();
            let failed = args
                .as_ref()
                .is_some_and(|args| args.exception().is_ok_and(|code| code.is_err()));
            let Some(view) = sender.as_ref() else {
                return Ok(());
            };
            if failed {
                return Ok(());
            }
            let core = view.core_webview2()?;
            let completed = UiThread::new(Rc::downgrade(initialized.get()));
            core.navigation_completed(&TypedEventHandler::<
                CoreWebView2,
                CoreWebView2NavigationCompletedEventArgs,
            >::new(move |_, _| {
                if let Some(state) = completed.get().upgrade() {
                    state.loaded();
                }
                Ok(())
            }))?;
            *state.core.borrow_mut() = Some(core);
            let page = state.pending.borrow_mut().take();
            if let Some(page) = page {
                state.start(&state.core.borrow().clone().expect("just set"), &page);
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

    pub(crate) fn load_url(&self, url: &str) -> Result<()> {
        // エンジンの起動前でも、開けない URL (相対の URL など) はここで呼び出し側へ
        // 返す。Navigate も同じく絶対 URI でないものを断る。
        Uri::CreateUri(&HSTRING::from(url))
            .map_err(|e| Error::new("WebView", format!("cannot load {url:?}: {e}")))?;
        self.state.open(&self.view, Page::Url(url.to_string()));
        Ok(())
    }

    pub(crate) fn load_html(&self, html: &str) {
        self.state.open(&self.view, Page::Html(html.to_string()));
    }

    pub(crate) fn reload(&self) {
        self.state.reload();
    }

    pub(crate) fn url(&self) -> Option<String> {
        let core = self.state.core.borrow().clone();
        let Some(core) = core else {
            return match &*self.state.pending.borrow() {
                Some(Page::Url(url)) => Some(url.clone()),
                _ => None,
            };
        };
        if self.state.shows_html(&core) {
            return None;
        }
        self.state.source(&core)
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

/// The members of `WebView2` and `CoreWebView2` used here, projected by hand.
#[allow(non_snake_case, non_camel_case_types, clippy::upper_case_acronyms)]
mod abi {
    use std::ffi::c_void;

    use windows::Foundation::TypedEventHandler;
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
        CoreWebView2: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT,
        EnsureCoreWebView2Async:
            unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT,
        ExecuteScriptAsync: Unused,
        Source: Unused,
        SetSource: Unused,
        CanGoForward: Unused,
        SetCanGoForward: Unused,
        CanGoBack: Unused,
        SetCanGoBack: Unused,
        DefaultBackgroundColor: Unused,
        SetDefaultBackgroundColor: Unused,
        Reload: Unused,
        GoForward: Unused,
        GoBack: Unused,
        NavigateToString: Unused,
        Close: Unused,
        NavigationCompleted: Unused,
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

        /// The engine. Fails before `CoreWebView2Initialized`.
        pub fn core_webview2(&self) -> Result<CoreWebView2> {
            unsafe {
                let mut result = core::ptr::null_mut();
                (self.vtable().CoreWebView2)(self.as_raw(), &mut result).ok()?;
                Type::from_abi(result)
            }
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
        ICoreWebView2,
        ICoreWebView2_Vtbl,
        0x3a3f559a_e5e9_5338_bb67_4eb0504a4f14
    );
    impl RuntimeType for ICoreWebView2 {
        const SIGNATURE: windows_core::imp::ConstBuffer =
            windows_core::imp::ConstBuffer::for_interface::<Self>();
    }

    type StringArg = unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT;

    /// `ICoreWebView2`'s vtable up to `Reload`, in its order. Slots not used are left
    /// as `usize`.
    #[repr(C)]
    pub struct ICoreWebView2_Vtbl {
        pub base__: IInspectable_Vtbl,
        Settings: Unused,
        Source: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT,
        BrowserProcessId: Unused,
        CanGoBack: Unused,
        CanGoForward: Unused,
        DocumentTitle: Unused,
        ContainsFullScreenElement: Unused,
        NavigationStarting: Unused,
        RemoveNavigationStarting: Unused,
        ContentLoading: Unused,
        RemoveContentLoading: Unused,
        SourceChanged: Unused,
        RemoveSourceChanged: Unused,
        HistoryChanged: Unused,
        RemoveHistoryChanged: Unused,
        NavigationCompleted: Event,
        RemoveNavigationCompleted: Unused,
        FrameNavigationStarting: Unused,
        RemoveFrameNavigationStarting: Unused,
        FrameNavigationCompleted: Unused,
        RemoveFrameNavigationCompleted: Unused,
        ScriptDialogOpening: Unused,
        RemoveScriptDialogOpening: Unused,
        PermissionRequested: Unused,
        RemovePermissionRequested: Unused,
        ProcessFailed: Unused,
        RemoveProcessFailed: Unused,
        WebMessageReceived: Unused,
        RemoveWebMessageReceived: Unused,
        NewWindowRequested: Unused,
        RemoveNewWindowRequested: Unused,
        DocumentTitleChanged: Unused,
        RemoveDocumentTitleChanged: Unused,
        ContainsFullScreenElementChanged: Unused,
        RemoveContainsFullScreenElementChanged: Unused,
        WebResourceRequested: Unused,
        RemoveWebResourceRequested: Unused,
        WindowCloseRequested: Unused,
        RemoveWindowCloseRequested: Unused,
        Navigate: StringArg,
        NavigateToString: StringArg,
        AddScriptToExecuteOnDocumentCreatedAsync: Unused,
        RemoveScriptToExecuteOnDocumentCreated: Unused,
        ExecuteScriptAsync: Unused,
        CapturePreviewAsync: Unused,
        Reload: unsafe extern "system" fn(*mut c_void) -> HRESULT,
    }

    /// `Microsoft.Web.WebView2.Core.CoreWebView2`.
    #[repr(transparent)]
    #[derive(Clone, PartialEq, Eq, Debug)]
    pub struct CoreWebView2(IUnknown);
    windows_core::imp::interface_hierarchy!(CoreWebView2, IUnknown, IInspectable);
    impl RuntimeType for CoreWebView2 {
        const SIGNATURE: windows_core::imp::ConstBuffer =
            windows_core::imp::ConstBuffer::for_class::<Self, ICoreWebView2>();
    }
    unsafe impl Interface for CoreWebView2 {
        type Vtable = ICoreWebView2_Vtbl;
        const IID: windows_core::GUID = <ICoreWebView2 as Interface>::IID;
    }
    impl RuntimeName for CoreWebView2 {
        const NAME: &'static str = "Microsoft.Web.WebView2.Core.CoreWebView2";
    }

    impl CoreWebView2 {
        /// The URL of the page shown.
        pub fn source(&self) -> Result<String> {
            unsafe {
                // 空の HSTRING は null。呼び出し側が受け取った文字列を持つ。
                let mut result = core::mem::MaybeUninit::<HSTRING>::zeroed();
                (self.vtable().Source)(self.as_raw(), result.as_mut_ptr().cast()).ok()?;
                Ok(result.assume_init().to_string())
            }
        }

        pub fn navigate(&self, url: &HSTRING) -> Result<()> {
            unsafe { (self.vtable().Navigate)(self.as_raw(), core::mem::transmute_copy(url)).ok() }
        }

        pub fn navigate_to_string(&self, html: &HSTRING) -> Result<()> {
            unsafe {
                (self.vtable().NavigateToString)(self.as_raw(), core::mem::transmute_copy(html))
                    .ok()
            }
        }

        pub fn navigation_completed(
            &self,
            handler: &TypedEventHandler<CoreWebView2, CoreWebView2NavigationCompletedEventArgs>,
        ) -> Result<i64> {
            unsafe {
                let mut token = 0;
                (self.vtable().NavigationCompleted)(self.as_raw(), handler.as_raw(), &mut token)
                    .map(|| token)
            }
        }

        pub fn reload(&self) -> Result<()> {
            unsafe { (self.vtable().Reload)(self.as_raw()).ok() }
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
