//! naui-extras の例。タグとバッジを色の役割ごとに並べ、件数を増減する。
//!
//! ```sh
//! cargo run -p extras
//! ```

// Windows のリリースビルドでは、起動時にコンソール画面を出さない。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() -> naui::Result<()> {
    extras::start()
}
