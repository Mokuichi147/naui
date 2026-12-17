//! Pages loaded in each platform's real web view: WKWebView, WebKitGTK, WebView2
//! and an `<iframe>`. Nothing here reaches the network: the pages are HTML strings
//! and `data:` URLs.
//!
//! ```sh
//! cargo test -p naui-webview --test ui                                  # macOS, Linux, Windows
//! cargo test -p naui-webview --test ui --target aarch64-apple-ios-sim   # iOS, in the simulator
//! cargo test -p naui-webview --test ui --target wasm32-unknown-unknown  # the Web, in a browser
//! ```

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use naui::{Error, NativeHost, Result, Ui};
use naui_webview::WebView;

naui::test_cases!(
    html_loads_and_is_reported,
    a_url_loads_and_is_read_back,
    reload_loads_again,
    a_dropped_view_keeps_reporting
);

/// The engine starts a process of its own the first time, which takes longer than
/// naui's usual wait on a busy CI machine.
const LOAD_TIMEOUT: Duration = Duration::from_secs(30);

async fn wait_for(ui: &Ui, what: &str, mut ready: impl FnMut() -> bool) -> Result<()> {
    let step = Duration::from_millis(20);
    let mut waited = Duration::ZERO;
    while !ready() {
        if waited >= LOAD_TIMEOUT {
            return Err(Error::new(
                "web view test",
                format!("{what} did not happen within {} s", LOAD_TIMEOUT.as_secs()),
            ));
        }
        ui.tasks().sleep(step).await;
        waited += step;
    }
    Ok(())
}

/// How long to wait for the shown window to load the view.
const ATTACH_TIMEOUT: Duration = Duration::from_secs(10);

/// Waits for the view to join the shown window, which the engines need before they
/// load a page.
async fn joins_window(ui: &Ui, host: &NativeHost) -> Result<()> {
    let step = Duration::from_millis(20);
    let mut waited = Duration::ZERO;
    while !host.is_attached() {
        if waited >= ATTACH_TIMEOUT {
            return Err(Error::new(
                "web view test",
                format!(
                    "the view did not join the window within {} s",
                    ATTACH_TIMEOUT.as_secs()
                ),
            ));
        }
        ui.tasks().sleep(step).await;
        waited += step;
    }
    Ok(())
}

/// Makes a web view, first placing WebView2's `Microsoft.Web.WebView2.Core.dll` next
/// to this test exe on Windows if it is not there.
///
/// naui-webview's build.rs places the DLL where exes go. From Cargo 1.100 each test
/// exe has its own directory (`<profile>/build/<pkg>/<hash>/out/`), which build.rs
/// cannot know, so the DLL it placed in `<profile>/naui-webview/` is copied from
/// there. Up to 1.99 build.rs places it in `<profile>/deps/` itself.
fn web_view(ui: &Ui) -> Result<WebView> {
    #[cfg(target_os = "windows")]
    {
        const DLL: &str = "Microsoft.Web.WebView2.Core.dll";
        let exe = std::env::current_exe().expect("テストの exe の場所が分からない");
        let directory = exe.parent().expect("テストの exe の親が無い");
        if !directory.join(DLL).is_file() {
            let source = directory
                .ancestors()
                .skip(1)
                .map(|ancestor| ancestor.join("naui-webview").join(DLL))
                .find(|source| source.is_file())
                .expect("build.rs が並べた naui-webview/Microsoft.Web.WebView2.Core.dll が上の階層に無い");
            let target = directory.join(DLL);
            if std::fs::hard_link(&source, &target).is_err() {
                std::fs::copy(&source, &target).expect("WebView2 の DLL を写せない");
            }
        }
        // エンジンのデータは既定では %LOCALAPPDATA%\<exe 名>\WebView2 に置かれ、
        // テストの exe 名はビルドごとに変わる。ターゲットのディレクトリに留める。
        if std::env::var_os("WEBVIEW2_USER_DATA_FOLDER").is_none() {
            std::env::set_var(
                "WEBVIEW2_USER_DATA_FOLDER",
                directory.join("naui-webview-tests.WebView2"),
            );
        }
    }
    WebView::new(ui)
}

fn counter(web: &WebView) -> Rc<Cell<u32>> {
    let loads = Rc::new(Cell::new(0));
    web.on_load({
        let loads = loads.clone();
        move || loads.set(loads.get() + 1)
    });
    loads
}

/// HTML given as a string loads, `on_load` is called, and no URL is reported for
/// it.
async fn html_loads_and_is_reported(ui: Ui) -> Result<()> {
    let window = ui.window("web view", 480.0, 320.0)?;
    let web = web_view(&ui)?;
    let loads = counter(&web);
    window.set_child(&web);
    window.show();
    assert_eq!(web.url(), None, "nothing loaded yet");
    joins_window(&ui, web.host()).await?;

    web.load_html("<!doctype html><title>Hello</title><p>Hello from naui</p>");
    wait_for(&ui, "the HTML page's load", || loads.get() >= 1).await?;
    assert_eq!(web.url(), None);
    assert!(web.host().size().0 > 0.0, "the view fills the window");

    // 2 つ目の文字列も同じように読み込む。
    let before = loads.get();
    web.load_html("<!doctype html><p>Second</p>");
    wait_for(&ui, "the second page's load", || loads.get() > before).await?;
    assert_eq!(web.url(), None);
    window.close();
    Ok(())
}

/// A URL loads and is read back.
async fn a_url_loads_and_is_read_back(ui: Ui) -> Result<()> {
    let window = ui.window("web view", 480.0, 320.0)?;
    let web = web_view(&ui)?;
    let loads = counter(&web);
    window.set_child(&web);
    window.show();
    joins_window(&ui, web.host()).await?;

    // Windows は絶対 URI でないものを、読み込む前に断る。
    if cfg!(target_os = "windows") {
        assert!(
            web.load_url("example.com").is_err(),
            "a relative URL is refused"
        );
    }

    web.load_url("data:text/html,%3Cp%3EFrom%20a%20URL%3C%2Fp%3E")?;
    wait_for(&ui, "the data: URL's load", || loads.get() >= 1).await?;
    let url = web.url().expect("a URL is shown");
    assert!(url.starts_with("data:text/html"), "{url}");

    // charset を付けた data: の URL も読み込まれ、読み返せる。
    let before = loads.get();
    web.load_url("data:text/html;charset=utf-8,%3Cp%3ECharset%3C%2Fp%3E")?;
    wait_for(&ui, "the second data: URL's load", || loads.get() > before).await?;
    let url = web.url().expect("a URL is shown");
    assert!(url.starts_with("data:text/html;charset=utf-8"), "{url}");

    // URL から文字列へ戻ると、URL は無くなる。
    let before = loads.get();
    web.load_html("<p>Back to a string</p>");
    wait_for(&ui, "the HTML page's load", || loads.get() > before).await?;
    assert_eq!(web.url(), None);
    window.close();
    Ok(())
}

/// `reload` loads the page again and reports it, also when it is called right after
/// a load, for a page given as a string and for a URL.
async fn reload_loads_again(ui: Ui) -> Result<()> {
    let window = ui.window("web view", 480.0, 320.0)?;
    let web = web_view(&ui)?;
    let loads = counter(&web);
    window.set_child(&web);
    window.show();
    joins_window(&ui, web.host()).await?;
    web.load_html("<p>Reload me</p>");
    wait_for(&ui, "the first load", || loads.get() >= 1).await?;

    let before = loads.get();
    web.reload();
    wait_for(&ui, "the reload", || loads.get() > before).await?;
    assert_eq!(web.url(), None, "still the page given as a string");

    let before = loads.get();
    web.load_url("data:text/html,%3Cp%3EReload%20me%20too%3C%2Fp%3E")?;
    wait_for(&ui, "the URL's load", || loads.get() > before).await?;
    let before = loads.get();
    web.reload();
    wait_for(&ui, "the URL's reload", || loads.get() > before).await?;
    assert!(web.url().is_some_and(|url| url.starts_with("data:")));
    window.close();
    Ok(())
}

/// The view keeps loading and reporting once the `WebView` is dropped: the
/// platform's view holds what it needs.
async fn a_dropped_view_keeps_reporting(ui: Ui) -> Result<()> {
    let window = ui.window("web view", 480.0, 320.0)?;
    let loads = Rc::new(Cell::new(0));
    let host = {
        let web = web_view(&ui)?;
        web.on_load({
            let loads = loads.clone();
            move || loads.set(loads.get() + 1)
        });
        window.set_child(&web);
        web.load_html("<p>Still here</p>");
        web.host().clone()
    };
    window.show();
    joins_window(&ui, &host).await?;
    wait_for(&ui, "the load after the view was dropped", || {
        loads.get() >= 1
    })
    .await?;
    assert!(host.is_visible());
    window.close();
    Ok(())
}
