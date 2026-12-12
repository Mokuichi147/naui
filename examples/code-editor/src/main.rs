//! naui-code-editor の例。言語を選んでコードを書ける小さなエディタ。
//!
//! ```sh
//! cargo run -p code-editor
//! ```

// Windows のリリースビルドでは、起動時にコンソール画面を出さない。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() -> naui::Result<()> {
    code_editor::start()
}
