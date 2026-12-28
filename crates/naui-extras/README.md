# naui-extras

Widgets that no platform has, for [naui](https://crates.io/crates/naui): tags and
badges, on macOS, iOS, Linux, Windows and the Web.

AppKit, UIKit, GTK and HTML have no control for them, and WinUI only one for a badge
with a number (`InfoBadge`), so naui itself does not carry them. This crate builds them from each platform's own pieces and places them
through `NativeHost`.

```rust,no_run
use naui::{Orientation, Settings};
use naui_extras::{Badge, Tag, Tone};

fn main() -> naui::Result<()> {
    naui::run(Settings::new("inbox"), |ui| {
        let window = ui.window("Inbox", 320.0, 120.0)?;
        let row = ui.stack(Orientation::Horizontal)?;
        row.set_spacing(8.0);
        row.append(&ui.label("Release notes")?);

        let tag = Tag::new(ui, "Draft")?;
        tag.set_tone(Tone::Warning);
        row.append(&tag);

        let unread = Badge::new(ui, 3)?;
        unread.set_label(Some("3 unread comments"));
        row.append(&unread);

        window.set_child(&row);
        window.show();
        Ok(())
    })
}
```

- **`Tag`**: a short word or two on a tint, in the platform's ordinary text color.
  One line, cut off with an ellipsis where there is no room for it.
- **`Badge`**: a count on a solid color (`99+` above a maximum you can change), or a
  dot with no number.
- **`Tone`**: `Neutral`, `Accent`, `Success`, `Warning` and `Danger`, in the
  platform's own colors for them, light and dark.
- **Widgets like the others.** Both implement naui's `AsWidget`, so they go into
  containers as they are and take `set_visible`, `set_tooltip` and the other common
  methods. They fit their content, and more room does not stretch the colored part.
- **Read by assistive technology.** The text is a real text element. `set_label`
  gives a description to read in its place, which a dot needs to be read at all.

They only show something: a tag cannot be clicked or removed by itself, and naui has
no container that lays one widget over another, so a badge goes beside what it
counts rather than on its corner.

## How they are built

| Platform | Built from | Colors |
| --- | --- | --- |
| macOS | An `NSTextField` label on a layer-backed `NSView` | `NSColor`'s system colors |
| iOS | A `UILabel` on a `UIView` | `UIColor`'s system colors |
| Linux | A `GtkLabel` in a `GtkBox` with a CSS class | libadwaita's named colors |
| Windows | A `TextBlock` in a `Border` | WinUI's theme resources |
| Web | A `<span>` styled with CSS | CSS system colors, and naui's own for success, warning and danger |

AppKit and UIKit name no text color for use on their system colors, so the text on a
badge there is white where that can be read, and black elsewhere (on green and
orange).

## Versions

On Windows the crate uses naui's own projection of WinUI 3 (`naui-winui3`), so it is
released together with naui: use the version equal to your naui's.

## Example

[`examples/extras`](https://github.com/mokuichi147/naui/tree/main/examples/extras)
shows every tone, and an inbox whose badge and tag follow a count:
`cargo run -p extras`.

## License

MIT OR Apache-2.0
