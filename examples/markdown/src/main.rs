//! naui-markdown の例。左で書いた Markdown を、右に naui のウィジェットで表示する。
//!
//! ```sh
//! cargo run -p markdown
//! ```

// Windows のリリースビルドでは、起動時にコンソール画面を出さない。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() -> naui::Result<()> {
    markdown::start()
}
