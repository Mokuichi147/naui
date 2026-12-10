# naui-markdown

Markdown shown with [naui](https://crates.io/crates/naui)'s own widgets: each
paragraph is a `Label` with `RichText` (bold and links), and blocks are laid out
in `Stack`s and `Grid`s. The text is the platform's, so it follows its fonts,
colors, light and dark, and selection, on macOS, Linux, Windows and the Web.

```rust,no_run
use naui::{ScrollPolicy, Settings};
use naui_markdown::MarkdownView;

fn main() -> naui::Result<()> {
    naui::run(Settings::new("readme"), |ui| {
        let window = ui.window("Read me", 640.0, 480.0)?;
        let view = MarkdownView::new(ui, "# Hello\n\nSome **bold** text and a [link](https://example.com).")?;
        // Scroll only vertically, so that paragraphs wrap to the window's width.
        let scroll = ui.scroll()?;
        scroll.set_policy(ScrollPolicy::Never, ScrollPolicy::Auto);
        scroll.set_child(&view);
        window.set_child(&scroll);
        window.show();
        Ok(())
    })
}
```

- **CommonMark** with GitHub's tables, task lists and strikethrough, read by
  [pulldown-cmark](https://crates.io/crates/pulldown-cmark).
- **Native pieces**: headings take naui's `TextStyle`s, code blocks sit in a
  `Group`, block quotes beside a vertical `Separator` in the secondary text color,
  task list items show a disabled `Checkbox`, tables are a `Grid` with the
  column alignments of the delimiter row, and an image alone in a paragraph is an
  `Image`.
- **Follows an editor**: `set_markdown` builds again only the blocks that
  changed, so the widgets before and after the change keep their selection and
  calling it on every keystroke stays cheap.
- **Links** open with the platform's default handler, unless `on_link` answers
  `Handled` (for links that act inside the app).
- **Testable without a window**: `Document::parse` reads the text into `Block`s
  without making a widget.

`RichText` has bold, colors and links only, so **`*italic*`, `` `code` `` and
`~~strikethrough~~` show as plain text** and code blocks are not in a monospaced
font. Raw HTML is left out (except `<br>`), and footnotes and math are not read.

See [`examples/markdown`](https://github.com/mokuichi147/naui/tree/main/examples/markdown)
for an editor with a live preview.
