//! naui-webview の例。上の行のアドレス欄と「再読み込み」「HTML を表示」で、
//! 下の WebView を操作する小さなブラウザ。
//!
//! WebView は各環境のブラウザエンジン (macOS は WKWebView、Linux は WebKitGTK、
//! Windows は WebView2、Web は `<iframe>`) で、naui の `NativeHost` の上に置かれる。
//! 読み込みが終わるたびに、今の URL を下の行へ出す。Web では、枠の中に入れるのを
//! 断るサイト (X-Frame-Options) は表示されない。

use naui::{AsWidget, Orientation, Padding, Result, Settings, Sizing, TextColor, Ui};
use naui_webview::WebView;

const START: &str = "https://example.com/";

const PAGE: &str = r#"<!doctype html>
<html>
<head>
<meta charset="utf-8">
<meta name="color-scheme" content="light dark">
<title>naui webview</title>
<style>
  body { font-family: system-ui, sans-serif; margin: 2em; line-height: 1.5; }
</style>
</head>
<body>
<h1>A page given as a string</h1>
<p>This page was passed to <code>WebView::load_html</code>. Its links still work:
<a href="https://example.com/">example.com</a>.</p>
</body>
</html>
"#;

fn build(ui: &Ui) -> Result<()> {
    let window = ui.window("naui webview", 960.0, 680.0)?;

    let address = ui.text_input(START)?;
    address.set_sizing(Sizing::fill_width());
    let go = ui.button("Go")?;
    let reload = ui.button("Reload")?;
    let html = ui.button("Show HTML")?;
    let bar = ui.stack(Orientation::Horizontal)?;
    bar.set_spacing(8.0);
    bar.set_padding(Padding::all(10.0));
    bar.set_sizing(Sizing::fill_width());
    bar.append(&address);
    bar.append(&go);
    bar.append(&reload);
    bar.append(&html);

    let web = WebView::new(ui)?;
    web.set_sizing(Sizing::fill());

    let status = ui.label("")?;
    status.set_color(TextColor::Secondary);
    status.set_sizing(Sizing::fill_width());
    let footer = ui.stack(Orientation::Horizontal)?;
    footer.set_padding(Padding::symmetric(6.0, 10.0));
    footer.set_sizing(Sizing::fill_width());
    footer.append(&status);

    // 読み込みが終わるたびに、今の URL を出し、アドレス欄も合わせる。
    web.on_load({
        let web = web.clone();
        let status = status.clone();
        let address = address.clone();
        move || match web.url() {
            Some(url) => {
                status.set_text(&format!("Loaded {url}"));
                address.set_text(&url);
            }
            None => status.set_text("Loaded the page given as a string"),
        }
    });

    let open = {
        let web = web.clone();
        let status = status.clone();
        move |text: &str| {
            let text = text.trim();
            if text.is_empty() {
                return;
            }
            // スキームが無ければ https を補う。
            let url = if text.contains("://") || text.starts_with("data:") {
                text.to_string()
            } else {
                format!("https://{text}")
            };
            match web.load_url(&url) {
                Ok(()) => status.set_text(&format!("Loading {url}…")),
                Err(error) => status.set_text(&error.to_string()),
            }
        }
    };
    address.on_submit({
        let open = open.clone();
        move |text| open(text)
    });
    go.on_click({
        let address = address.clone();
        move || open(&address.text())
    });
    reload.on_click({
        let web = web.clone();
        move || web.reload()
    });
    html.on_click({
        let web = web.clone();
        move || web.load_html(PAGE)
    });

    let root = ui.stack(Orientation::Vertical)?;
    root.set_sizing(Sizing::fill());
    root.append(&bar);
    root.append(&web);
    root.append(&footer);
    window.set_child(&root);
    window.show();
    web.load_url(START)?;
    Ok(())
}

naui::entry!(Settings::new("naui webview"), build);
