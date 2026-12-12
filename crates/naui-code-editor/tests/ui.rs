//! The editor on each platform's real text view: NSTextView, GtkSourceView,
//! a WinUI 3 TextBox colored by a RichEditBox laid over it, and a `<textarea>`.
//!
//! ```sh
//! cargo test -p naui-code-editor --test ui                                  # macOS, Linux, Windows
//! cargo test -p naui-code-editor --test ui --target wasm32-unknown-unknown  # the Web, in a browser
//! ```

use std::cell::RefCell;
use std::rc::Rc;

use naui::{testing, Result, Ui};
use naui_code_editor::CodeEditor;

naui::test_cases!(
    text_is_set_and_read_back,
    typing_is_reported_and_read_only_stops_it,
    code_is_colored_by_language,
    read_only_text_is_set_and_colored,
    undo_takes_back_the_typing_not_the_colors,
    set_text_starts_a_new_history,
    lines_in_other_fonts_keep_their_place
);

/// Whether this platform shows colors (a `<textarea>` cannot).
const COLORS: bool = !cfg!(target_arch = "wasm32");

/// Records each text `on_change` reports.
fn changes(editor: &CodeEditor) -> Rc<RefCell<Vec<String>>> {
    let seen = Rc::new(RefCell::new(Vec::new()));
    editor.on_change({
        let seen = seen.clone();
        move |text| seen.borrow_mut().push(text.to_string())
    });
    seen
}

/// Lines end in `\n` on every platform, and characters outside the BMP survive.
async fn text_is_set_and_read_back(ui: Ui) -> Result<()> {
    let window = ui.window("code editor", 480.0, 320.0)?;
    let editor = CodeEditor::new(&ui)?;
    let seen = changes(&editor);
    window.set_child(&editor);
    window.show();
    assert_eq!(editor.text(), "");
    let text = "fn main() {\n    // 日本語 🎉\n}\n";
    editor.set_text(text);
    assert_eq!(editor.text(), text);
    // set_text では on_change を呼ばない。
    editor.set_text("a\n\nb");
    assert_eq!(editor.text(), "a\n\nb");
    editor.set_text("");
    assert_eq!(editor.text(), "");
    assert!(seen.borrow().is_empty(), "{:?}", seen.borrow());
    window.close();
    Ok(())
}

async fn typing_is_reported_and_read_only_stops_it(ui: Ui) -> Result<()> {
    let window = ui.window("code editor", 480.0, 320.0)?;
    let editor = CodeEditor::new(&ui)?;
    let seen = changes(&editor);
    window.set_child(&editor);
    window.show();
    editor.enter_text("let a = 1;\nlet b = 2;");
    assert_eq!(editor.text(), "let a = 1;\nlet b = 2;");
    assert_eq!(
        seen.borrow().last().map(String::as_str),
        Some("let a = 1;\nlet b = 2;")
    );
    assert!(!editor.is_read_only());
    editor.set_read_only(true);
    assert!(editor.is_read_only());
    let reported = seen.borrow().len();
    editor.enter_text("ignored");
    assert_eq!(editor.text(), "let a = 1;\nlet b = 2;");
    assert_eq!(seen.borrow().len(), reported);
    // 読み取り専用でも、コードからは書き換えられる。
    editor.set_text("set");
    assert_eq!(editor.text(), "set");
    editor.set_read_only(false);
    editor.enter_text("typed");
    assert_eq!(editor.text(), "typed");
    window.close();
    Ok(())
}

/// `fn main` in Rust: `fn` is a keyword and colored, the space after it is not.
/// Without a language nothing is colored. GtkSourceView colors when it is idle, so
/// the colors are waited for.
async fn code_is_colored_by_language(ui: Ui) -> Result<()> {
    let window = ui.window("code editor", 480.0, 320.0)?;
    let editor = CodeEditor::new(&ui)?;
    window.set_child(&editor);
    window.show();
    editor.set_text("fn main() {}\n");
    assert!(!editor.__is_colored(0));
    editor.set_language(Some("rs"));
    if COLORS {
        testing::wait_until(&ui, || editor.__is_colored(0)).await?;
        assert!(!editor.__is_colored(2), "the space after fn is colored");
        // 打った文字も色が付く。
        editor.enter_text("// note\nfn main() {}\n");
        testing::wait_until(&ui, || editor.__is_colored(0) && editor.__is_colored(8)).await?;
        // set_text で入れ替えた文字も。
        editor.set_text("let x = 1;\n");
        testing::wait_until(&ui, || editor.__is_colored(0)).await?;
    } else {
        assert!(!editor.__is_colored(0));
    }
    editor.set_language(None);
    testing::wait_until(&ui, || !editor.__is_colored(0)).await?;
    editor.set_language(Some("no-such-language"));
    assert!(!editor.__is_colored(0));
    window.close();
    Ok(())
}

/// Read-only stops the user, not code: text set and a language chosen while
/// read-only are shown and colored.
async fn read_only_text_is_set_and_colored(ui: Ui) -> Result<()> {
    let window = ui.window("code editor", 480.0, 320.0)?;
    let editor = CodeEditor::new(&ui)?;
    window.set_child(&editor);
    window.show();
    editor.set_read_only(true);
    editor.set_text("fn main() {}\n");
    assert_eq!(editor.text(), "fn main() {}\n");
    editor.set_language(Some("rs"));
    if COLORS {
        testing::wait_until(&ui, || editor.__is_colored(0)).await?;
    }
    editor.set_text("let x = 1;\n");
    assert_eq!(editor.text(), "let x = 1;\n");
    if COLORS {
        testing::wait_until(&ui, || editor.__is_colored(0)).await?;
    }
    editor.set_language(None);
    testing::wait_until(&ui, || !editor.__is_colored(0)).await?;
    assert!(editor.is_read_only());
    window.close();
    Ok(())
}

/// Coloring what was typed is not a change of its own for undo: undoing takes the
/// typed text back.
///
/// The text does not end in a line break: Chromium's `<textarea>` loses what was
/// typed over a selection reaching a final `\n` when it is undone and redone (redo
/// gives back only the `\n`), a bug of the browser's that the editor cannot reach.
async fn undo_takes_back_the_typing_not_the_colors(ui: Ui) -> Result<()> {
    let window = ui.window("code editor", 480.0, 320.0)?;
    let editor = CodeEditor::new(&ui)?;
    editor.set_language(Some("rs"));
    let seen = changes(&editor);
    window.set_child(&editor);
    window.show();
    editor.set_text("fn a() {}");
    editor.enter_text("fn b() {}");
    if COLORS {
        testing::wait_until(&ui, || editor.__is_colored(0)).await?;
    }
    editor.__undo();
    testing::wait_until(&ui, || editor.text() == "fn a() {}").await?;
    // 取り消しも変更として知らせる。
    testing::wait_until(&ui, || {
        seen.borrow().last().map(String::as_str) == Some("fn a() {}")
    })
    .await?;
    if COLORS {
        testing::wait_until(&ui, || editor.__is_colored(0)).await?;
    }
    // やり直せば、打った文字が戻る (取り消しの後に色を塗っても、やり直しは残る)。
    editor.__redo();
    testing::wait_until(&ui, || editor.text() == "fn b() {}").await?;
    testing::wait_until(&ui, || {
        seen.borrow().last().map(String::as_str) == Some("fn b() {}")
    })
    .await?;
    if COLORS {
        testing::wait_until(&ui, || editor.__is_colored(0)).await?;
    }
    window.close();
    Ok(())
}

/// `set_text` replaces the document, so what was typed before it cannot be undone
/// into the new text.
async fn set_text_starts_a_new_history(ui: Ui) -> Result<()> {
    let window = ui.window("code editor", 480.0, 320.0)?;
    let editor = CodeEditor::new(&ui)?;
    window.set_child(&editor);
    window.show();
    editor.enter_text("typed before");
    editor.set_text("a new document\n");
    editor.__undo();
    // 取り消しが (もしあれば) 済むまで待つ。
    ui.tasks()
        .sleep(std::time::Duration::from_millis(200))
        .await;
    assert_eq!(editor.text(), "a new document\n");
    window.close();
    Ok(())
}

/// Lines with characters from fonts taller than the editor's (Japanese, emoji)
/// leave the lines below them where they are: on Windows the colors are drawn over
/// the text box's text, and stay on its lines.
async fn lines_in_other_fonts_keep_their_place(ui: Ui) -> Result<()> {
    let window = ui.window("code editor", 480.0, 320.0)?;
    let editor = CodeEditor::new(&ui)?;
    editor.set_language(Some("rs"));
    window.set_child(&editor);
    window.show();
    let text: String = (0..60)
        .map(|i| match i % 3 {
            0 => format!("// 日本語のコメント {i}\n"),
            1 => format!("let s{i} = \"🎉\"; // é\n"),
            _ => format!("let x{i} = {i};\n"),
        })
        .collect();
    editor.set_text(&text);
    testing::wait_until(&ui, || editor.__lines_line_up()).await?;
    // 打って行を足しても揃ったまま (下の行の高さの割り振りがずれる)。
    editor.enter_text(&format!("// 先頭の行\n\n{text}"));
    testing::wait_until(&ui, || editor.__lines_line_up()).await?;
    editor.enter_text(&text.replace("日本語", "English"));
    testing::wait_until(&ui, || editor.__lines_line_up()).await?;
    window.close();
    Ok(())
}
