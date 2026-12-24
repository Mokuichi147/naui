# The app icon and how an app is distributed

`Settings::icon` gives an app its icon on every platform from one PNG file:

```rust
let settings = naui::Settings::new("viewer")
    .app_id("com.example.Viewer")
    .icon(naui::AppIcon::from_png(include_bytes!("../assets/icon.png"))?);
naui::run(settings, build)?;
```

The PNG must be square. 1024 × 1024 pixels suits every platform; naui scales it
down where a platform wants smaller sizes. `from_png` returns `Err` for other
files. An app that uses `naui::entry!` can write the same expression in it.

This is the icon of the *running* app. Where the app is only installed (the
Finder, Explorer, the Start menu, an app launcher, an iPhone's home screen), the OS
shows an icon without starting the app, so it reads the one in the package. An app
that is distributed needs its icon in both places, made from the same picture.

## At a glance

| Distribution method | `Settings::icon` shows in | What the package needs for the rest |
| --- | --- | --- |
| macOS, `cargo run` (a bare executable) | The Dock, dialogs. Activity Monitor and Mission Control show the icon of the file instead, a generic "exec" | An `.app`: see [below](#cargo-run-in-an-app) |
| macOS, `.app` | The same, when the bundle has no icon. When it has one, that one is kept | `CFBundleIconFile` and an `.icns` file (the Finder, Activity Monitor, Mission Control, the Dock before launch, notifications) |
| iOS | Nowhere: iOS has no icon set at run time | An asset catalog with an app icon, or `CFBundleIcons` |
| Linux, `cargo run` | The window's icon on X11, and on Wayland where the compositor has `xdg-toplevel-icon` (GTK 4.20 or later). Nowhere in GNOME | — |
| Linux, a package or Flatpak | The same, when no icon named after the app ID is installed. When one is, that one is used | `Icon=` in the `.desktop` file and the icon in the icon theme (the launcher, the dock, everywhere in GNOME) |
| Windows, `cargo run`, a plain exe, an MSI or setup installer | The taskbar, Alt+Tab, the window's row in Task Manager | An icon resource in the exe (Explorer, Task Manager, shortcuts, a pinned taskbar button) |
| Windows, MSIX | Alt+Tab | The logos in the package's manifest (the Start menu, the taskbar) |
| Web | The browser's tab, when the page has no icon. When it has one, that one is kept | `<link rel="icon">` in the page, to show it before the app has loaded; `apple-touch-icon` or a web app manifest for home screens |

naui prefers the package's icon where the platform tells it that there is one,
because it can be made for that platform (macOS gives a bundle's icon its shape and
its dark and tinted appearances; the icon theme holds one drawing per size).

Desktop notifications show the package's icon, never this one (see
[Desktop notifications](notifications.md)).

## macOS

naui sets `NSApplication.applicationIconImage` before the UI is built, and gives the
picture to the `NSAlert` of its dialogs, unless
`Info.plist` has `CFBundleIconFile` or `CFBundleIconName`. The picture is handed over
as it is, so draw the rounded square and the margin of a macOS icon into it (Apple's
template places an 824-pixel square in 1024).

AppKit's standard About panel reads the bundle instead. An app without a bundle that
opens it passes the icon with `NSAboutPanelOptionApplicationIcon`.

Other apps and the system ask macOS for an app's icon, not the app, so Activity Monitor
and Mission Control show the one of the `.app` and never the one set while running. There
is no public API to change that from inside the app.

[`tools/macos-icns.sh`](../../tools/macos-icns.sh) makes an `.icns` file from the same PNG,
with the `sips` and `iconutil` that macOS comes with:

```sh
tools/macos-icns.sh icon.png icon.icns
```

Put it in `Contents/Resources` and name it in `Info.plist`:

```xml
<key>CFBundleIconFile</key>
<string>icon</string>
```

[`examples/gallery/packaging/macos/build-dmg.sh`](../../examples/gallery/packaging/macos/build-dmg.sh)
does this for the Gallery.

### `cargo run` in an `.app`

In this repository, `cargo app -p gallery` starts the Gallery as `cargo run` does, but from
an `.app` in the target directory, so the icon shows everywhere during development too.
Arguments, output, the working directory and the exit code are those of a plain
`cargo run`. Behind it is a Cargo runner,
[`tools/macos-app-runner.sh`](../../tools/macos-app-runner.sh). To use it in a project, copy
it and `macos-icns.sh` and add the alias to `.cargo/config.toml` (run it from the
project's root):

```toml
[alias]
app = [
    "run",
    "--config",
    "target.'cfg(target_os = \"macos\")'.runner = 'tools/macos-app-runner.sh'",
]
```

It takes `packaging/icon.png`, `assets/icon.png` or `icon.png` of the package, or the PNG
that `NAUI_MACOS_ICON` names. Without one it runs the executable as it is, and on other
platforms `cargo app` is `cargo run`. Started this way the app has a bundle, so macOS also
accepts its [desktop notifications](notifications.md#macos).

It is not set as the runner of the target, because `cargo test` would go through it too.

## iOS

The icon belongs to the bundle, and `Settings::icon` does nothing. Add an app icon
to the asset catalog of the Xcode project that signs the app, from a 1024 × 1024 PNG
without transparency (iOS cuts the corners itself, so fill the whole square).

## Linux

GTK 4 names a window's icon after an entry of the icon theme only, so naui hands the
picture to GDK (`gdk_toplevel_set_icon_list`) in sizes from 16 to 256 pixels.

- **X11:** the window carries it (`_NET_WM_ICON`), and the window manager and taskbar
  show it. GNOME Shell does not, for any app (seen in version 50).
- **Wayland:** it goes through the `xdg-toplevel-icon` protocol from GTK 4.20 on, to
  compositors that have it. Others, GNOME among them, take the icon only from
  the `.desktop` file whose name is the app ID.

So a package installs two files, and both work on every desktop:

```text
/usr/share/applications/com.example.Viewer.desktop       (Icon=com.example.Viewer)
/usr/share/icons/hicolor/512x512/apps/com.example.Viewer.png   (512 × 512 pixels)
```

With an icon of that name in the theme, GTK uses it for the windows too, and
`Settings::icon` is not used. To try it from `cargo run` on GNOME, copy the two files
under `~/.local/share` instead of `/usr/share`, and write the full path of the built
executable in `Exec=`: a `.desktop` file whose command is not found is ignored, icon and
all.

The Gallery's `.deb` installs both
([`examples/gallery/Cargo.toml`](../../examples/gallery/Cargo.toml)).

## Windows

naui makes the icon in the sizes of the window's display scale and gives it to each
window (`WM_SETICON`), again when the scale changes. `AppWindow.SetIcon` would need an
`.ico` file on disk. The title bar shows no icon: naui extends the window's content
into it and places only the title there.

Explorer and Task Manager read the icon from the exe, and show a generic one when it has
none. Cargo has no setting for it, so embed it as a
resource from the app's build script, with a crate such as `winresource`:

```toml
[target.'cfg(windows)'.build-dependencies]
winresource = "0.1"
```

```rust
// build.rs
fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    // Not when building for another platform, such as the Web, on Windows.
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon("assets/icon.ico")
            .set("FileDescription", "Viewer")
            .compile()
            .unwrap();
    }
}
```

Task Manager shows `FileDescription` as the app's name. Without it, `winresource` writes
the package's name. The Gallery does this in
[`examples/gallery/build.rs`](../../examples/gallery/build.rs).

An `.ico` file holds the icon in several sizes (16, 32, 48 and 256 pixels are the usual
ones); an image editor or ImageMagick makes one from the PNG:

```sh
magick icon.png -define icon:auto-resize=256,48,32,16 icon.ico
```

## Web

naui adds `<link rel="icon">` with the PNG to the page's `<head>`, unless the page has
one already. The app's wasm has to load first, so a page that should have its icon from
the start names the file itself:

```html
<link rel="icon" type="image/png" href="icon.png" />
```

## What has been checked

On macOS 27, the Dock and a dialog of an app started as a bare executable show the icon,
and Activity Monitor and Mission Control show the icon of one started with `cargo app`.
On the Web, the Gallery's page gets the `<link>` and its image decodes (WebKit). On Linux
(Ubuntu 26.04, GTK 4.22), an X11 window carries the seven sizes, and a task list made with
libwnck, the library behind the Xfce and MATE panels, shows them. In GNOME Shell 50 the
files of the Gallery's `.deb` give the icon to the search, the dock and Alt+Tab, on Wayland
and X11, and so do copies under `~/.local/share`. On Windows 11 at 200% display scale, the taskbar
and Alt+Tab show the icon of the Gallery started as a plain exe, and Explorer and Task
Manager show the one embedded in it.

Not checked: how the icon looks in the Finder, Windows after the display scale changes, and
other desktops on Linux, among them KDE and Wayland compositors with `xdg-toplevel-icon`.
