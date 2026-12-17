//! What only the Windows editor needs: its colors are drawn by a RichEditBox laid
//! over the WinUI 3 TextBox the user types into, and have to stay on its lines.
//!
//! ```sh
//! cargo test -p naui-code-editor --test windows
//! ```

#[cfg(target_os = "windows")]
naui::test_cases!(lines_in_other_fonts_keep_their_place);

/// Elsewhere there is nothing to run. The summary is what the iOS runner
/// (`tools/ios-sim-runner.sh`) tells success by.
#[cfg(not(target_os = "windows"))]
fn main() {
    println!("test result: ok. 0 passed; 0 failed");
}

/// Lines with characters from fonts taller than the editor's (Japanese, emoji)
/// leave the lines below them where they are: the colors drawn over the text box's
/// text stay on its lines.
#[cfg(target_os = "windows")]
async fn lines_in_other_fonts_keep_their_place(ui: naui::Ui) -> naui::Result<()> {
    use naui::testing;
    use naui_code_editor::CodeEditor;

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
    // 日本語を英語に置き換えても揃ったまま (ASCII の行が高くなることがある)。
    editor.enter_text(&text.replace("日本語", "English"));
    testing::wait_until(&ui, || editor.__lines_line_up()).await?;
    window.close();
    Ok(())
}
