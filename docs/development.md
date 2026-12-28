# Development

## Verification

naui has been verified on every platform.

| Platform | Environment and method |
| --- | --- |
| macOS | Integration tests using real AppKit controls and the Gallery, run on macOS Golden Gate 27.0.1 |
| Linux | Integration tests and the Gallery, run on Ubuntu 26.04.1 LTS (Wayland) |
| Web | Each Gallery widget operated in a browser |
| Windows | The Gallery operated on a real x64 machine with Windows App SDK 2.3.1. WinUI 3 integration tests run in CI (also run with `self-contained`, and every Gallery page visited on Windows Server 2022 without the runtime installed) |

For platform-specific caveats, see [Known limitations](known-limitations.md).

### Features verified per platform

| Platform | Features verified |
| --- | --- |
| macOS | Run with automated tests on macOS Golden Gate 27.0.1 (245 tests, including the sidebar, combo box, editable combo box, radio group, date picker, time picker, number input, password input, search input, navigation, list, table, tree, toolbar, menu bar, file chooser, pop-up menu, popover, multi-line input, dialog, sheet, toast, expander, switch, color picker, split view, drawing surface, label wrapping, label typography, button roles, switching a stack's orientation by width, handing values over from other threads, and `spawn`) |
| Web (wasm) | Verified in a browser: navigation; sidebar selection, resizing with the divider, and collapsing; both the `<select>` and `role="listbox"` forms of the list (including row activation and right-click); number input rounding, range and confirmation; password input; editable combo box typing, matching against options, and notifications; file chooser; media display and playback; dialog responses via buttons; toast display, queueing and priority, action buttons, positions (left to right and right to left) and timeout; expander toggling and notifications; color picker value round trips and notifications; time picker value round trips, range and notifications; table column widths, text alignment, selection, keyboard operation, column replacement and sorting from headers; search input typing and confirmation with Enter (Enter during IME composition is not counted); split view divider dragging, keyboard operation and pushing back at the minimum size; drawing surface pixels, pointers and cursor shapes; menu bar opening and closing of headings, shortcuts and attaching to a window; label wrapping and ellipses; label typography; running and cancelling asynchronous work. The switch's toggling and notifications were verified in a browser (it looks like a check box because Chromium 148 does not support the `switch` attribute) |
| Windows | Every widget and navigation operated on a real machine with Windows App SDK 2.3.1 (including the sidebar, toast, expander, switch, color picker, time picker, table, search input, editable combo box, drawing surface, handing values over from other threads, and `spawn`) |
| Linux | Every tab of `gallery` run on Ubuntu 26.04.1 LTS (Wayland) (including the sidebar, toast, expander, switch, color picker, time picker, table, search input, editable combo box, split view, drawing surface, handing values over from other threads, and `spawn`). 228 automated tests against real GTK4 controls (including the switch, color picker, time picker, table, search input, editable combo box, split view, drawing surface, menu bar, label wrapping, popover, sheet, button roles and switching a stack's orientation by width). Media verified with a real file (H.264 + AAC) through playback, seeking and state changes |

## Crate layout

```text
crates/
  naui-core      Shared value types, channels and tasks
  naui-macos     AppKit backend
  naui-ios       UIKit backend
  naui-web       DOM backend
  naui-windows   WinUI 3 backend
  naui-winui3    WinRT projection of WinUI 3 (used only by naui-windows)
  naui-gtk       GTK4 / libadwaita backend
  naui           Facade that picks the backend for the target
  naui-app       Model–View–Update structure on top of naui (optional)
  naui-charts    Line, bar and scatter charts drawn on Canvas (optional)
  naui-markdown  Markdown shown with Label, Stack and Grid (optional)
  naui-webview   A web view on NativeHost: WKWebView, WebKitGTK, WebView2, <iframe> (optional)
  naui-code-editor  A code editor on NativeHost: NSTextView, GtkSourceView, TextBox, <textarea> (optional)
  naui-wgpu      A wgpu drawing surface placed through NativeHost (optional)
  naui-extras    Tags and badges built from each platform's own pieces (optional)
examples/
  counter        Minimal sample
  i18n           Translating an app with Fluent
  todo           An app structured with naui-app
  checklist      An app split into naui-app components
  search         An app running asynchronous work as naui-app effects
  notes          A notes app split into crates: app, core, screens and a service
  signup         An app whose UI is tested on every platform with naui::testing
  gallery        Demo of every widget, by kind
  charts         Line, bar and scatter charts with naui-charts
  markdown       A Markdown editor with a live preview, with naui-markdown
  webview        A small browser with naui-webview
  code-editor    A small code editor with naui-code-editor
  wgpu           2D and 3D drawing with naui-wgpu (package wgpu-demo)
  extras         Tags and badges with naui-extras
  opener         Files and URLs opened with a single-instance app, with a .app and a .desktop file
tools/
  ios-sim-runner.sh  Cargo runner that starts executables in the iOS Simulator
  macos-app-runner.sh  Cargo runner behind `cargo app`, which wraps an app with an icon in an `.app` on macOS
  macos-icns.sh  Makes an `.icns` file from a PNG
  winui3-bindgen Tool that regenerates naui-winui3's projection from .winmd files
```

Backend-specific dependencies are declared per target. For example, a macOS build
never pulls in GTK4 or WinUI 3 dependencies.

WinUI 3 ships in the Windows App SDK and has no projection in the `windows` crate,
so `naui-winui3` carries a projection generated from the `.winmd` files Microsoft
distributes. The generated file (`crates/naui-winui3/src/bindings.rs`) is
committed, so regular builds do not need the `.winmd` files. The steps for adding
types are in `tools/winui3-bindgen/README.md`.

## Tests

Run them with `naui-core`, the backend for the current platform, and `naui`. For
example, on macOS:

```sh
cargo test -p naui-core -p naui-macos -p naui
```

iOS tests run **in the iOS Simulator** on a Mac with Xcode. Boot a device first;
`.cargo/config.toml` points Cargo at `tools/ios-sim-runner.sh`, which wraps the
test executable in an `.app`, installs it and starts it. `NAUI_IOS_DEVICE` picks a
device by its UDID when more than one is booted. An iOS app shows its UI only after
`UIApplicationMain`, which never returns, so the cases run inside one app and the
process ends after the last; `simctl` does not pass the exit code on, and the runner
reads the summary line instead.

```sh
rustup target add aarch64-apple-ios-sim
xcrun simctl boot "iPhone 17"
cargo test --target aarch64-apple-ios-sim -p naui-ios -p naui
```

Linux needs a display (Wayland or X11).

```sh
cargo test -p naui-core -p naui-gtk -p naui
```

`crates/naui-gtk/tests/single_instance.rs` launches copies of itself to check that
a later launch hands its files to the running app, so it also needs a D-Bus
session bus; without one it reports SKIP (CI runs the tests under
`dbus-run-session`).

Windows needs the Windows App SDK runtime and a desktop session
(`crates/naui-windows/tests/winui3.rs`). No WinUI 3 control can be created before
`Application::Start`, and `Application::Start` can be called only once per
process, so the app is started once and every case runs inside it. Operations are
triggered through UI Automation (Invoke / Toggle / SelectionItem), so they go
through the same path as assistive technologies and automation tools.

```sh
cargo test -p naui-core -p naui-winui3 -p naui-windows -p naui
```

With the `self-contained` feature, the same tests run with the runtime bundled
next to the exe. The components are fetched from nuget.org.

```sh
cargo test -p naui-winui3 -p naui-windows --features naui-windows/self-contained
```

The Web backend's tests run **in a real browser** (`crates/naui-web/tests/dom.rs`).
They need the wasm-bindgen CLI at the same version as in `Cargo.lock`, and a
browser driver.

```sh
cargo install wasm-bindgen-cli --version "$(awk '/^name = "wasm-bindgen"$/{getline; gsub(/[",]/,""); print $3; exit}' Cargo.lock)"
CHROMEDRIVER="$(command -v chromedriver)" \
  cargo test --target wasm32-unknown-unknown -p naui-web
```

Passing `GECKODRIVER` runs the same tests in Firefox. Without a driver at hand,
add `NO_HEADLESS=1` and the runner prints the URL it is listening on; open it in
any browser and the results appear on that page. Keep that tab in front: a hidden
tab is not rendered, so tests that wait for layout (`ResizeObserver`) time out.

```sh
NO_HEADLESS=1 cargo test --target wasm32-unknown-unknown -p naui-web
```

Each backend's `tests/print.rs` checks what `Window::print` hands to the print
system **without printing**: no dialog is shown and nothing goes to a printer. macOS,
iOS and Linux write the pages to a PDF, Windows draws them to pixels, and the Web
checks the elements put in the page. With `NAUI_KEEP_PDF=1`, macOS and Linux leave
the PDF in place to look at.

`naui-charts` has unit tests that check the drawing commands without a window
(tick steps, thinning many points, colors in light and dark, finding the point
under the pointer, the ranges a zoom shows), and `tests/ui.rs`, which draws
charts on each platform's real `Canvas` with `naui::testing`, so that the
platform measures the text and resolves the colors, and sends it pointer and
wheel events for the tooltip and zooming.

```sh
cargo test -p naui-charts
cargo test --target wasm32-unknown-unknown -p naui-charts --test ui
```

`naui-markdown` has unit tests that read Markdown into blocks without a window,
and `tests/ui.rs`, which builds the blocks from each platform's real labels and
stacks and checks that new text builds again only the blocks that changed.

```sh
cargo test -p naui-markdown
cargo test --target wasm32-unknown-unknown -p naui-markdown --test ui
```

`naui-webview`'s `tests/ui.rs` loads HTML strings and `data:` URLs (nothing from
the network) in each platform's real web view and waits for them to be reported
as loaded. Linux needs WebKitGTK 6.0 (`libwebkitgtk-6.0-dev`), and Windows the
WebView2 Runtime, which the CI runners have. WebView2's engine also needs
`Microsoft.Web.WebView2.Core.dll` next to the exe: neither the installed Windows
App SDK runtime nor the one bundled by `self-contained` includes it, so
naui-webview's `build.rs` fetches it from nuget.org (the `Microsoft.Web.WebView2`
version WinUI depends on) and places it where exes go, as naui-winui3 does for
the bundled runtime. Without it the view is placed but stays empty. The tests keep
the engine's data next to the test exe (`naui-webview-tests.WebView2`) instead of
in `%LOCALAPPDATA%\<exe name>\WebView2`, since the test exe's name changes with
every build. Where unprivileged user
namespaces are blocked (Ubuntu 24.04's AppArmor default, as on the CI runners),
WebKitGTK's bubblewrap sandbox cannot start, so CI sets
`WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS=1`.

```sh
cargo test -p naui-webview
cargo test --target wasm32-unknown-unknown -p naui-webview --test ui
```

`naui-code-editor` has unit tests for its highlighter, which follow a series of
edits and check that coloring only the lines each change reaches ends as coloring
from scratch, and `tests/ui.rs`, which sets, types, colors and undoes text in each
platform's real text view (the colors are checked everywhere but the Web, whose
`<textarea>` has none). Linux needs GtkSourceView 5 (`libgtksourceview-5-dev`).

```sh
cargo test -p naui-code-editor
cargo test --target wasm32-unknown-unknown -p naui-code-editor --test ui
```

`naui-wgpu`'s `tests/ui.rs` puts a `GpuView` in a real window on each platform
with `naui::testing` and checks that the texture drawn into has the host's size in
physical pixels before and after a resize, that redraw requests are merged and
that two views can share a device. On Linux it also reads back the texture GTK
shows and checks its pixels. Where no GPU adapter can be opened, the cases print
`SKIP` and pass; on macOS the parts that need a drawn frame print `SKIP` when the
test window is covered by another app's window, since wgpu does not draw into a
hidden window. CI's Linux job installs `mesa-vulkan-drivers` so that wgpu finds
Mesa's software Vulkan (lavapipe) on the runner.

```sh
cargo test -p naui-wgpu --test ui
cargo test --target wasm32-unknown-unknown -p naui-wgpu --test ui
```

`naui-extras`'s `tests/ui.rs` puts tags and badges in a real window on each
platform and checks that the host fits the colored part, that more room does not
stretch it, that the text is not cut off unless the room is too narrow, and that
the size and the colors follow a change of text, count, tone and theme.

```sh
cargo test -p naui-extras
cargo test --target wasm32-unknown-unknown -p naui-extras --test ui
```

API compatibility with other targets can be checked with `cargo check`.

```sh
cargo check --target wasm32-unknown-unknown -p naui
cargo check --target aarch64-apple-ios -p naui
cargo check --target x86_64-pc-windows-msvc -p naui
cargo check --target x86_64-unknown-linux-gnu -p naui
```

`naui`'s types (such as `naui::Button`) wrap the backend's types and forward each
method to the inner value. The same wrappers are compiled for every target, so if
a backend is missing a method or has a mismatched signature, `cargo check` for that
target fails.

## CI

`.github/workflows/ci.yml` checks the five platforms in parallel on pushes and
pull requests.

| Job | Runner | What it does |
| --- | --- | --- |
| Format and lint | ubuntu-latest | `cargo fmt --all --check` and clippy for `naui-core` |
| macOS | macos-latest | Build and AppKit integration tests |
| iOS | macos-latest | Type checks for devices (`aarch64-apple-ios`), clippy, documentation, and the tests in the iOS Simulator |
| Windows | windows-latest | Build, clippy, WinUI 3 integration tests with the Windows App SDK runtime installed, and the same tests with the runtime bundled (`self-contained`) |
| Windows (minimum supported Rust) | windows-latest | Builds both the framework-dependent and runtime-bundled variants with `--locked`, using the Rust from `rust-version` in `Cargo.toml` |
| Windows Server 2022 | windows-2022 | Without installing the runtime, launches the bundled Gallery (with and without an embedded manifest) and visits every page (the path for versions before Windows 11 24H2; `.github/scripts/gallery-smoke.ps1`) |
| Linux | ubuntu-latest | Installs GTK4 and runs the integration tests on Xvfb |
| Web | ubuntu-latest | Type checks for the wasm target, DOM tests on Chrome / Firefox, and a wasm build of the Gallery |

On pull requests, the `changes` job first looks at the changed files and skips
the jobs they cannot affect. The rules live in `.github/scripts/ci-changes.sh`:

- A change only under a backend crate runs that platform's jobs (and the format
  job): `naui-macos` → macOS, `naui-ios` → iOS, `naui-windows` / `naui-winui3` → all Windows jobs,
  `naui-gtk` → Linux, `naui-web` → Web. Helpers used by a single job map the
  same way: `.github/actions/apt-install/` → Linux,
  `.github/scripts/gallery-smoke.ps1` → Windows, `examples/gallery/web/` → Web.
- A change only to `docs/`, Markdown files at the root, `LICENSE-*`, `tools/` (except
  `tools/ios-sim-runner.sh`, which runs the iOS job) or `release.yml` runs nothing.
- Anything else (`naui-core`, `naui`, `naui-app`, `naui-charts`, `naui-wgpu`, `naui-extras`, `examples/`,
  `Cargo.toml`, `Cargo.lock`, `ci.yml`, and any path the script does not know)
  runs every job.

Pushes to `main` and manual runs always run every job, which also keeps the
caches that pull requests restore from up to date. The required check is still
only `CI 完了`; it compares each job's result with the decision, so a job that
was meant to run must succeed and a job that was meant to be skipped must be
skipped.

`cargo test --workspace` is not used. `crates/naui-gtk/tests/gtk4.rs` has no cfg,
so it breaks on platforms other than Linux. Each job specifies only the packages
for its own platform.

The tests have a few assumptions about the environment.

- Linux: a font with Japanese glyphs (`fonts-noto-cjk` in CI) and font settings of
  the same size as on a desktop. The position of the check box mark is measured
  from the ascent and line height of a Japanese line, so it does not hold if the
  text falls back to a Latin font, or if lines are short because GTK's built-in
  default (`Sans 10`) is left as is. CI writes `gtk-font-name=Sans 11` to
  `~/.config/gtk-4.0/settings.ini`.
- Windows: the Windows App SDK runtime (CI installs
  `WindowsAppRuntimeInstall-x64.exe` with `--quiet`) and a desktop session that can
  create windows. WinUI 3 controls ship in the Windows App SDK, not the Windows
  SDK, so without the runtime not a single one can be created. Tests with the
  `self-contained` feature use the bundled runtime, so no installation is needed
  (network access is needed to fetch the components from nuget.org). Widgets are
  inspected without being shown on screen, so behavior that only appears once
  WinUI's default templates are applied (`TextBox`'s `TextChanged`, UI
  Automation's Value pattern) cannot be observed here. What cannot be verified is
  listed at the top of `crates/naui-windows/tests/winui3.rs`.
- Web: a real browser and its driver. Behavior such as a check box being checked
  when its label is pressed, radios with the same `name` being mutually exclusive,
  and Flexbox laying out children belongs to the browser; naui has no
  implementation of it. Elements not attached to the document are not laid out,
  and calling `click()` on them does not fire `change`, so tests that check
  notifications or positions attach elements to `<body>` before measuring.

## Releases

Pushing a tag starting with `v` runs `.github/workflows/release.yml`, which builds
the Gallery and counter for the four platforms and attaches them to a GitHub
Release.

```sh
git tag v0.3.0
git push origin v0.3.0
```

The tag name must match `version` in `[workspace.package]` of `Cargo.toml`; if
they differ, the workflow stops. Tags containing a hyphen, such as `v0.3.0-rc1`,
are published as pre-releases.

The release assets are as follows. The archives contain the Gallery and counter,
and the packages contain only the Gallery.

| Platform | Archive | Package |
| --- | --- | --- |
| macOS (Apple Silicon) | `naui-gallery-<tag>-macos-arm64.tar.gz` | `naui-gallery-<tag>-macos-arm64.dmg` (contains the `.app`) |
| Windows (Windows App SDK runtime bundled) | `naui-gallery-<tag>-windows-x86_64.zip` | `naui-gallery-<tag>-windows-x86_64.msi`, `naui-gallery-<tag>-windows-x86_64-setup.exe` |
| Linux (built on Ubuntu 24.04) | `naui-gallery-<tag>-linux-x86_64.tar.gz` | `naui-gallery-<tag>-linux-x86_64.deb` |
| Web (serve over HTTP and open) | `naui-gallery-<tag>-web-wasm.tar.gz` | |

There is no iOS asset: an app can be installed on a device only when it is signed
with the developer's own certificate.

How the packages are built is in `examples/gallery/packaging/`. The `.dmg` is
built by `build-dmg.sh`, the `.msi` (WiX v5) and `-setup.exe` (Inno Setup 6) by
`build-installers.ps1`, and the `.deb` from `[package.metadata.deb]` (cargo-deb) in
`examples/gallery/Cargo.toml`. None of them are code-signed (macOS is only ad-hoc
signed). Windows's `.msi` and `-setup.exe` use the same folder and shortcuts, so
install only one of them. If the other is installed, the installer stops.

To check only the build without tagging, run `Release` from Actions via
`workflow_dispatch`. No Release is created.
