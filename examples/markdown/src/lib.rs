//! naui-markdown の例。左の複数行の入力欄に書いた Markdown を、右に naui の
//! ウィジェット (段落は RichText のラベル、ブロックは Stack や Grid) で表示する。
//!
//! 入力のたびに `set_markdown` を呼ぶが、変わったブロックだけが作り直されるので、
//! 長い文書でも打つ速さに追いつく。リンクを押すと既定のブラウザで開く。`#` で
//! 始まるリンクは文書の中の見出しを指すので、開かずに下の行へ知らせる。

use naui::{
    AsWidget, EventResponse, Orientation, Padding, Result, ScrollPolicy, Settings, Sizing,
    TextColor, Ui,
};
use naui_markdown::MarkdownView;

const SAMPLE: &str = r##"# naui-markdown

Markdown shown with **the platform's own widgets**: each paragraph is a label
with rich text, and blocks are laid out in stacks. Edit the text on the left and
the preview follows.

## Text

Paragraphs wrap to the width of the window. **Bold** and
[links](https://github.com/mokuichi147/naui) have a look of their own;
*italic*, `code` and ~~strikethrough~~ show as plain text for now.
A link inside the document, such as [the table](#table), is handled by the app.

> A block quote is drawn beside a line,
> in the secondary text color.

## Lists

- Bulleted items
  - and nested ones
- [x] Task items show a check box
- [ ] that cannot be changed

1. Numbered items
2. keep their numbers

## Code

```rust
let view = MarkdownView::new(ui, "# Hello")?;
stack.append(&view);
```

## Table

| Platform | Text | Layout |
|:---------|:----:|-------:|
| macOS | NSTextField | NSStackView |
| Linux | GtkLabel | GtkBox |
| Windows | TextBlock | StackPanel |
| Web | span | div |

---

The end.
"##;

fn build(ui: &Ui) -> Result<()> {
    let window = ui.window("naui markdown", 1000.0, 700.0)?;

    let editor = ui.text_area(SAMPLE)?;
    editor.set_sizing(Sizing::fill());

    let view = MarkdownView::new(ui, SAMPLE)?;
    view.root().set_padding(Padding::all(20.0));
    view.set_sizing(Sizing::fill_width());
    // 縦にだけスクロールする。横にも広がれると、GTK では段落が折り返さない。
    let scroll = ui.scroll()?;
    scroll.set_policy(ScrollPolicy::Never, ScrollPolicy::Auto);
    scroll.set_child(&view);
    scroll.set_sizing(Sizing::fill());

    // 文書の中のリンク (#...) は開かずに、ここへ知らせる。
    let status = ui.label("")?;
    status.set_color(TextColor::Secondary);
    status.set_sizing(Sizing::fill_width());
    view.on_link({
        let status = status.clone();
        move |href| {
            if let Some(anchor) = href.strip_prefix('#') {
                status.set_text(&format!("Link inside the document: {anchor}"));
                EventResponse::Handled
            } else {
                EventResponse::Continue
            }
        }
    });

    editor.on_change({
        let view = view.clone();
        let status = status.clone();
        move |text| {
            if let Err(error) = view.set_markdown(text) {
                status.set_text(&format!("Could not show it: {error}"));
            }
        }
    });

    let preview = ui.stack(Orientation::Vertical)?;
    preview.set_sizing(Sizing::fill());
    preview.append(&scroll);
    status.set_sizing(Sizing::fill_width());
    let footer = ui.stack(Orientation::Horizontal)?;
    footer.set_padding(Padding::symmetric(6.0, 20.0));
    footer.set_sizing(Sizing::fill_width());
    footer.append(&status);
    preview.append(&footer);

    let split = ui.split_view(Orientation::Horizontal)?;
    split.set_start(&editor);
    split.set_end(&preview);
    split.set_position(420.0);
    window.set_child(&split);
    window.show();
    Ok(())
}

naui::entry!(Settings::new("naui markdown"), build);
