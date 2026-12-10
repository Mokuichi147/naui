//! naui-webview の例。アドレス欄と再読み込みのある小さなブラウザ。
//!
//! ```sh
//! cargo run -p webview
//! ```

// Windows のリリースビルドでは、起動時にコンソール画面を出さない。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() -> naui::Result<()> {
    webview::start()
}
