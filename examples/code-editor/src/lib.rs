//! naui-code-editor の例。上の行で言語を選び、読み取り専用を切り替え、下の
//! CodeEditor でコードを書く小さなエディタ。
//!
//! CodeEditor は各環境のテキストビュー (macOS は NSTextView、Linux は GtkSourceView、
//! Windows は TextBox に色を描く RichEditBox を重ねたもの、Web は `<textarea>`) で、
//! naui の `NativeHost` の上に置かれる。
//! 言語を選ぶと、その言語の見本を入れて色分けする (Web は色を出せない)。打つたびに
//! 行数と文字数を下の行へ出す。

use naui::{AsWidget, Orientation, Padding, Result, Settings, Sizing, TextColor, Ui};
use naui_code_editor::CodeEditor;

/// 選べる言語: 表示名、CodeEditor::set_language に渡す拡張子、見本。
const LANGUAGES: &[(&str, &str, &str)] = &[
    (
        "Rust",
        "rs",
        r#"use std::collections::HashMap;

/// Counts the words of a text.
#[derive(Debug, Default)]
struct Counter {
    words: HashMap<String, usize>,
}

impl Counter {
    fn add(&mut self, text: &str) {
        for word in text.split_whitespace() {
            *self.words.entry(word.to_lowercase()).or_insert(0) += 1;
        }
    }
}

fn main() {
    let mut counter = Counter::default();
    counter.add("the quick brown fox jumps over the lazy dog");
    println!("{} words, 'the' {} times", counter.words.len(), counter.words["the"]);
}
"#,
    ),
    (
        "Python",
        "py",
        r#"from dataclasses import dataclass


@dataclass
class Point:
    """A point on a plane."""
    x: float
    y: float

    def length(self) -> float:
        return (self.x ** 2 + self.y ** 2) ** 0.5


if __name__ == "__main__":
    print(Point(3, 4).length())  # 5.0
"#,
    ),
    (
        "JavaScript",
        "js",
        r#"// Fetches a page and counts its links.
async function countLinks(url) {
  const response = await fetch(url);
  const html = await response.text();
  return (html.match(/<a\s/g) || []).length;
}

countLinks("https://example.com/").then((n) => console.log(`${n} links`));
"#,
    ),
    (
        "JSON",
        "json",
        r#"{
  "name": "naui",
  "platforms": ["macOS", "Linux", "Windows", "Web"],
  "native": true,
  "version": 0.20
}
"#,
    ),
    (
        "Plain text",
        "",
        "Text without a language is not colored.\n",
    ),
];

fn summary(text: &str) -> String {
    let lines = text.lines().count().max(1);
    let chars = text.chars().count();
    format!("{lines} lines, {chars} characters")
}

fn build(ui: &Ui) -> Result<()> {
    let window = ui.window("naui code editor", 900.0, 640.0)?;

    let language = ui.combo_box()?;
    let names: Vec<&str> = LANGUAGES.iter().map(|(name, _, _)| *name).collect();
    language.set_items(&names);
    language.set_selected(0);
    let read_only = ui.toggle("Read-only")?;
    let bar = ui.stack(Orientation::Horizontal)?;
    bar.set_spacing(12.0);
    bar.set_padding(Padding::all(10.0));
    bar.set_sizing(Sizing::fill_width());
    bar.append(&language);
    bar.append(&read_only);

    let editor = CodeEditor::new(ui)?;
    editor.set_sizing(Sizing::fill());

    let status = ui.label("")?;
    status.set_color(TextColor::Secondary);
    status.set_sizing(Sizing::fill_width());
    let footer = ui.stack(Orientation::Horizontal)?;
    footer.set_padding(Padding::symmetric(6.0, 10.0));
    footer.set_sizing(Sizing::fill_width());
    footer.append(&status);

    let show = {
        let editor = editor.clone();
        let status = status.clone();
        move |index: usize| {
            let (_, extension, sample) = LANGUAGES[index];
            editor.set_language((!extension.is_empty()).then_some(extension));
            editor.set_text(sample);
            status.set_text(&summary(sample));
        }
    };
    show(0);
    language.on_select(show);
    read_only.on_toggle({
        let editor = editor.clone();
        move |on| editor.set_read_only(on)
    });
    editor.on_change({
        let status = status.clone();
        move |text| status.set_text(&summary(text))
    });

    let root = ui.stack(Orientation::Vertical)?;
    root.set_sizing(Sizing::fill());
    root.append(&bar);
    root.append(&editor);
    root.append(&footer);
    window.set_child(&root);
    window.show();
    Ok(())
}

naui::entry!(Settings::new("naui code editor"), build);
