//! 開くよう頼まれたファイルと URL を並べるサンプル。単一インスタンスで動き、
//! 動いている間にもう一度起動すると、その起動の分がこの窓へ届く。
//!
//! ```sh
//! cargo run -p opener -- README.md opener-example://hello
//! ```
//!
//! ファイルの関連付けと URL スキームを試すには、配布の形にする必要がある
//! (`README.md` と `docs/distribution/opening-files-and-urls.md`)。

// Windows のリリースビルドでは、起動時にコンソール画面を出さない。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::cell::Cell;
use std::rc::Rc;

use naui::{OpenTarget, Orientation, Padding, ScrollPolicy, Settings, Sizing};

fn main() -> naui::Result<()> {
    // アプリ ID は単一インスタンスの鍵にもなる。Info.plist・.desktop・MSIX の
    // 登録と同じものにそろえる。
    let settings = Settings::new("opener").app_id("org.naui.Opener");
    naui::run(settings, |ui| {
        let window = ui.window("opener", 520.0, 360.0)?;

        let stack = ui.stack(Orientation::Vertical)?;
        stack.set_spacing(8.0);
        stack.set_padding(Padding::all(16.0));

        let reopened = ui.label("再オープン: 0 回")?;
        let hint =
            ui.label("ファイルや opener-example:// の URL をこのアプリで開くと、ここに並びます。")?;
        hint.set_wrap(true);
        let entries = ui.stack(Orientation::Vertical)?;
        entries.set_spacing(4.0);
        // 一覧は残りの高さいっぱいに置き、縦にだけスクロールする。
        let scroll = ui.scroll()?;
        scroll.set_policy(ScrollPolicy::Never, ScrollPolicy::Auto);
        scroll.set_sizing(Sizing::fill());
        scroll.set_child(&entries);

        stack.append(&hint);
        stack.append(&reopened);
        stack.append(&scroll);
        window.set_child(&stack);
        window.show();

        let add = {
            let ui = ui.clone();
            let entries = entries.clone();
            move |text: String| {
                if let Ok(label) = ui.label(&text) {
                    entries.append(&label);
                }
            }
        };
        ui.on_open(move |targets| {
            for target in targets {
                match target {
                    OpenTarget::File(path) => add(format!("ファイル: {}", path.display())),
                    OpenTarget::Url(url) => add(format!("URL: {url}")),
                }
            }
        });

        let count = Rc::new(Cell::new(0));
        ui.on_reopen(move || {
            count.set(count.get() + 1);
            reopened.set_text(&format!("再オープン: {} 回", count.get()));
        });
        Ok(())
    })
}
