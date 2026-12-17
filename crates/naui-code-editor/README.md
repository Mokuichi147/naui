# naui-code-editor

A code editor for [naui](https://crates.io/crates/naui): each platform's own text
view, placed among naui's widgets through `NativeHost`, with syntax highlighting
where the view can show colors.

| macOS | iOS | Linux | Windows | Web |
| --- | --- | --- | --- | --- |
| `NSTextView` | `UITextView` | `GtkSourceView` (GtkSourceView 5) | `TextBox` (WinUI 3) | `<textarea>` |
| colored by this crate | colored by this crate | colored by GtkSourceView | colored by this crate, on a `RichEditBox` laid over it | no colors |

```rust,no_run
use naui::Settings;
use naui_code_editor::CodeEditor;

fn main() -> naui::Result<()> {
    naui::run(Settings::new("editor"), |ui| {
        let window = ui.window("Editor", 800.0, 600.0)?;
        let editor = CodeEditor::new(ui)?;
        editor.set_language(Some("rs"));
        editor.set_text("fn main() {\n    println!(\"hello\");\n}\n");
        editor.on_change(|text| println!("{} bytes", text.len()));
        window.set_child(&editor);
        window.show();
        Ok(())
    })
}
```

The API is what a `<textarea>` can do as well, so it behaves the same on all five:

- `text` and `set_text` (lines end in `\n` everywhere; `set_text` does not call
  `on_change` and starts a new undo history)
- `on_change`, called with the text each time the user changes it, undo included
- `set_read_only`
- `set_language`, by a file extension (`"rs"`), a file name (`"main.rs"`) or the
  language's name (`"Python"`)

The text is shown in a monospaced font, is not wrapped, and is left as typed: no
spelling correction or smart quotes. Undo, find and the IME are the platform's
own. Line numbers, the tab width and other editor settings are not part of it yet.

## Highlighting

On macOS, iOS and Windows the colors are worked out in this crate by
[syntect](https://crates.io/crates/syntect), with the Sublime Text grammars it
bundles (about 75 languages) read through fancy-regex (pure Rust: no C to build,
and it builds for wasm too). Its scopes are sorted into comments, strings,
keywords, constants, types, functions and attributes and painted for the light or
dark appearance: in the system colors on macOS and iOS, in Visual Studio Code's
default palettes on Windows. The parser's state is kept for the start of every
line, so a change colors again only the lines it reaches. On macOS and
iOS nothing is colored while the IME composes.

On Linux GtkSourceView colors the text with its own grammars and its `Adwaita` or
`Adwaita-dark` style scheme, following libadwaita's light or dark style. A
`<textarea>` cannot show colors, so the Web shows plain text.

On Windows the user types into a `TextBox`, where Tab types a tab, and the colors
are drawn by a `RichEditBox` laid over it. WinUI 3's `RichEditBox` can show
colors, but it records each change of color in the undo history as it does
typing, with no way to stop that, so undo would take back the colors before the
text. The `TextBox` keeps an undo history of the typing alone; it draws the
caret, the selection and the IME's composition, and the `RichEditBox` above it,
which takes no input, draws the text in its colors. Its text, line heights and
scrolling follow the `TextBox`'s, so each character is drawn where the `TextBox`
lays it out.

The two sets of grammars differ a little (GtkSourceView knows TOML and
TypeScript, for example, and syntect does not): a language one of them does not
know is shown as plain text there.

`CodeEditor` implements naui's `AsWidget`, so it goes into a container as it is
(`stack.append(&editor)`), and `set_sizing` and the other common methods reach the
`NativeHost` it is placed in. Like a scroll view it has no size of its own and
starts filling its parent.

## Requirements

- **Linux**: GtkSourceView 5 to build and run (`libgtksourceview-5-dev` on Debian
  and Ubuntu, `gtksourceview5-devel` on Fedora).

See [`examples/code-editor`](https://github.com/mokuichi147/naui/tree/main/examples/code-editor)
for a small editor with a language picker.
