//! Pages loaded in each platform's real web view: WKWebView, WebKitGTK, WebView2
//! and an `<iframe>`. Nothing here reaches the network: the pages are HTML strings
//! and `data:` URLs.
//!
//! ```sh
//! cargo test -p naui-webview --test ui                                  # macOS, Linux, Windows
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

/// Whether the view was loaded into the shown window, which the engines need
/// before they load a page.
///
/// WebView2 starts its engine (`CoreWebView2`) only once XAML loads the control.
/// On the Windows CI runners XAML loads nothing in a window
/// (`FrameworkElement::IsLoaded` stays false, and default templates are not
/// applied), so the engine never starts and no page loads. There the case is
/// passed without checking the loads, as naui-windows' own tests do for what needs
/// a loaded window; a real desktop runs them. Elsewhere a view that does not join
/// the window is a failure.
async fn view_is_loaded(ui: &Ui, host: &NativeHost) -> Result<bool> {
    let step = Duration::from_millis(20);
    let mut waited = Duration::ZERO;
    while !host.is_attached() && waited < ATTACH_TIMEOUT {
        ui.tasks().sleep(step).await;
        waited += step;
    }
    if host.is_attached() {
        return Ok(true);
    }
    if cfg!(target_os = "windows") {
        println!(
            "     (ウィンドウの要素が読み込まれない環境なので、ページの読み込みは確かめずに通す)"
        );
        return Ok(false);
    }
    Err(Error::new(
        "web view test",
        format!(
            "the view did not join the window within {} s",
            ATTACH_TIMEOUT.as_secs()
        ),
    ))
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
    let web = WebView::new(&ui)?;
    let loads = counter(&web);
    window.set_child(&web);
    window.show();
    assert_eq!(web.url(), None, "nothing loaded yet");
    if !view_is_loaded(&ui, web.host()).await? {
        window.close();
        return Ok(());
    }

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
    let web = WebView::new(&ui)?;
    let loads = counter(&web);
    window.set_child(&web);
    window.show();
    if !view_is_loaded(&ui, web.host()).await? {
        window.close();
        return Ok(());
    }

    web.load_url("data:text/html,%3Cp%3EFrom%20a%20URL%3C%2Fp%3E");
    wait_for(&ui, "the data: URL's load", || loads.get() >= 1).await?;
    let url = web.url().expect("a URL is shown");
    assert!(url.starts_with("data:text/html"), "{url}");

    // URL から文字列へ戻ると、URL は無くなる。
    let before = loads.get();
    web.load_html("<p>Back to a string</p>");
    wait_for(&ui, "the HTML page's load", || loads.get() > before).await?;
    assert_eq!(web.url(), None);
    window.close();
    Ok(())
}

/// `reload` loads the page again and reports it.
async fn reload_loads_again(ui: Ui) -> Result<()> {
    let window = ui.window("web view", 480.0, 320.0)?;
    let web = WebView::new(&ui)?;
    let loads = counter(&web);
    window.set_child(&web);
    window.show();
    if !view_is_loaded(&ui, web.host()).await? {
        window.close();
        return Ok(());
    }
    web.load_html("<p>Reload me</p>");
    wait_for(&ui, "the first load", || loads.get() >= 1).await?;

    let before = loads.get();
    web.reload();
    wait_for(&ui, "the reload", || loads.get() > before).await?;
    window.close();
    Ok(())
}

/// The view keeps loading and reporting once the `WebView` is dropped: the
/// platform's view holds what it needs.
async fn a_dropped_view_keeps_reporting(ui: Ui) -> Result<()> {
    let window = ui.window("web view", 480.0, 320.0)?;
    let loads = Rc::new(Cell::new(0));
    let host = {
        let web = WebView::new(&ui)?;
        web.on_load({
            let loads = loads.clone();
            move || loads.set(loads.get() + 1)
        });
        window.set_child(&web);
        web.load_html("<p>Still here</p>");
        web.host().clone()
    };
    window.show();
    if !view_is_loaded(&ui, &host).await? {
        window.close();
        return Ok(());
    }
    wait_for(&ui, "the load after the view was dropped", || {
        loads.get() >= 1
    })
    .await?;
    assert!(host.is_visible());
    window.close();
    Ok(())
}
