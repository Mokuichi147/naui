//! naui-wgpu の例。wgpu で描く 2D と 3D の面を、naui の窓に並べる。
//!
//! ```sh
//! cargo run -p wgpu-demo
//! ```

// Windows のリリースビルドでは、起動時にコンソール画面を出さない。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() -> naui::Result<()> {
    wgpu_demo::start()
}
