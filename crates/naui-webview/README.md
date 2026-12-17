# naui-webview

A web view for [naui](https://crates.io/crates/naui): each platform's own browser
engine, placed among naui's widgets through `NativeHost`.

| macOS | iOS | Linux | Windows | Web |
| --- | --- | --- | --- | --- |
| `WKWebView` (WebKit) | `WKWebView` (WebKit) | `WebKitWebView` (WebKitGTK 6.0) | `WebView2` (WinUI 3, Microsoft Edge WebView2) | `<iframe>` |

```rust,no_run
use naui::Settings;
use naui_webview::WebView;

fn main() -> naui::Result<()> {
    naui::run(Settings::new("browser"), |ui| {
        let window = ui.window("Browser", 900.0, 600.0)?;
        let web = WebView::new(ui)?;
        web.load_url("https://example.com")?;
        web.on_load({
            let web = web.clone();
            move || println!("loaded {:?}", web.url())
        });
        window.set_child(&web);
        window.show();
        Ok(())
    })
}
```

The API is what an `<iframe>` can do as well, so it behaves the same on all five:

- `load_url` and `load_html` (a whole page as a string)
- `reload`
- `on_load`, called each time a page has finished loading (also after a failure,
  when the engine shows its error page)
- `url`, the URL of the page shown (`None` for a page given as a string)

Going back and forward, running scripts and passing messages to the page are not
part of it yet: an `<iframe>` showing another origin allows none of them.

`WebView` implements naui's `AsWidget`, so it goes into a container as it is
(`stack.append(&web)`), and `set_sizing` and the other common methods reach the
`NativeHost` it is placed in. It has no size of its own and starts filling its
parent.

## Requirements

- **iOS**: App Transport Security applies to pages loaded, so an `http:` page needs
  an exception in the app's `Info.plist` (`NSAppTransportSecurity`).
- **Linux**: WebKitGTK 6.0 to build and run (`libwebkitgtk-6.0-dev` on Debian and
  Ubuntu, `webkitgtk6.0-devel` on Fedora).
- **Windows**: the Microsoft Edge WebView2 Runtime, which Windows 11 has and
  Windows 10 receives with Edge. The control itself comes with the Windows App SDK
  runtime naui uses, but its engine is in WebView2's
  `Microsoft.Web.WebView2.Core.dll`, which the Windows App SDK registers and does
  not include (installed or bundled by naui's `self-contained`). The build script
  fetches it from nuget.org (`Microsoft.Web.WebView2` 1.0.3719.77, with its
  `WebView2-LICENSE.txt` and `WebView2-NOTICE.txt`) and places it next to the exes
  in the target directory; **ship it next to your exe**, or the view stays empty.
  `NAUI_WINAPPSDK_PACKAGES` points the build to a directory holding the `.nupkg`
  instead of downloading, as for naui's `self-contained`. The engine keeps its
  data (cookies, cache, local storage) in `%LOCALAPPDATA%\<exe name>\WebView2`,
  or in the folder `WEBVIEW2_USER_DATA_FOLDER` names when it is set before the
  first view is made.
- **The Web**: a site that forbids being framed (`X-Frame-Options`,
  `frame-ancestors`) is not shown, and the URL of a page from another origin
  cannot be read, so `url` returns the URL last loaded there.

See [`examples/webview`](https://github.com/mokuichi147/naui/tree/main/examples/webview)
for a small browser with an address field.
