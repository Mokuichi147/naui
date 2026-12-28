# Roadmap

This lists features commonly expected of a GUI toolkit that naui (as of v0.20.1)
does not have yet, with priorities.

The native counterparts written for each item are estimates. When work starts,
they are checked again on every platform (including OS and toolkit versions).

## How versions are decided

Items are placed in versions by these points, the first weighing the most:

1. **Whether all the platforms have a native counterpart.** This decides whether
   it fits naui's approach, so it weighs the most. For something missing on one
   platform, the decision is whether documenting the difference in
   [Known limitations](known-limitations.md) is enough.
2. **Whether ordinary apps run into trouble right away without it.**
3. **How widely other toolkits provide it.**
4. **How heavy the implementation is, and whether it forms the basis for other
   items.** An item that others build on comes in an earlier version.

Within each version, items are listed in the order they are to be done. Items
implemented but not yet released are checked, and they are removed from this page
once a release includes them. A version is released with what is done; an item
not finished in time moves to the next version. [v1.0.0](#v100) lists conditions
rather than features.

Items marked *(adaptive)* belong to the [adaptive layout](#adaptive-layout) track,
and items marked *(drawing)* to
[drawing in separate crates](#drawing-in-separate-crates). Tracks whose items have
all been released are removed, as items are.

## Updating this page

The roadmap is updated after each release, in these steps:

1. **Remove what was released.** Checked items of the released version are
   removed, along with its section. Unchecked ones move to the next version, and
   track sections that refer to them are updated.
2. **Put every item in a version.** None is left waiting without one. An item
   whose shape is still open (what to build, on which platforms) goes into a
   version with the open questions written in it, and they are settled when its
   work starts. An item that does not fit the approach moves to
   [Not planned](#not-planned) with the reason. Ideas that come up between
   updates are placed the same way at the next update.
3. **Rebalance the versions.** Each version keeps around five items, and a new
   version section is added at the end when the later items need room.
4. **Check the rest of the page.** The version in the opening sentence, the
   track sections, and [v1.0.0](#v100) are brought in line with the versions.

## Adaptive layout

Layouts that rearrange themselves when the window or a container changes size:
switching a `Stack` between vertical and horizontal, collapsing a `Sidebar`, showing
one or two panes.

### Approach

- **Let the native toolkit decide.** Where a platform has a mechanism that switches
  layout by size (`NavigationView`'s `PaneDisplayMode::Auto`, `AdwBreakpoint`, CSS
  container queries), naui uses it. Only where none exists does naui decide itself.
- **No public size-change callback for rebuilding the tree.** Rearranging widgets
  from a Rust callback that watches sizes causes back-and-forth relayout, conflicts
  with GTK4's rule against changing widgets during size allocation, and re-enters
  AppKit's layout pass. Where naui has to decide internally, the change is deferred
  to the next run loop iteration, and thresholds get some hysteresis.
  `Window::on_resize` and the `on_resize` of `Sidebar` and `SplitView` stay as they
  are, for saving sizes and similar uses.
- **Mobile-only patterns are on hold.** Bottom navigation bars, folds and hinges
  matter mainly on phones. The iOS backend keeps the content inside the safe area by
  itself, without telling the app.

### Order

What remains is the display shape (v0.24.0), now that there is a mobile
target. `Stack::set_breakpoint`, `AdaptivePanes`, `Sidebar` collapsing and `Flow`
are released, and the narrow navigation rail turned out to need nothing beyond
`Sidebar` collapsing (v0.19.0). The composition swap and the bottom bar were
investigated against those and moved to Not planned.

## Drawing in separate crates

Widening what apps can draw (charts, GPU-rendered 2D and 3D, viewers, CAD, games)
while naui stays a light toolkit of native UI. naui is not to become a rendering or
game engine: it has gained one widget that hosts a native view made elsewhere, and
the drawing is done by separate crates.

### Approach

- **naui adds only `NativeHost`** (released in v0.20.0). It places a native view
  created by another crate among ordinary widgets. naui handles its layout, size
  and scale-factor changes, and its lifecycle (when it is attached and released),
  and has no part in GPU setup, drawing or game loops.
- **`Widget` stays sealed.** Extension goes through `NativeHost`, not through
  widget types implemented outside naui: `Widget` hands out the backend's own
  widget, whose trait has methods for naui's internal use, so opening it would
  put them under the API promise. A type made outside naui is passed to
  containers through `AsWidget` (released in v0.20.0), which only names the
  naui widget inside it.
- **No GPU dependencies in naui.** wgpu and the like are dependencies of the
  separate crates only.
- **`Canvas` stays for simple 2D.** Static shapes and charts keep using `Canvas`,
  which draws with each platform's own 2D API.
- **What the separate crates cover.** These are sketches, not commitments:

  | Crate | Role | Needs from naui |
  | --- | --- | --- |
  | `naui-charts` | Line, bar and scatter charts (released in v0.19.0) | Nothing new (draws on `Canvas`) |
  | `naui-extras` | Tags and badges (v0.22.0); other widgets no platform has can follow | Nothing new (`NativeHost` and `AsWidget`) |
  | `naui-wgpu` | Fast 2D and 3D drawing with wgpu (v0.21.0) | Nothing new (`NativeHost`) |
  | A scene crate | 3D models, cameras, lights | Nothing beyond `naui-wgpu` |
  | Game crates | ECS, physics, audio, game loop | Nothing beyond `naui-wgpu` |

  The last two are left to whoever needs them and are not on this roadmap.

### Order

`NativeHost`, which the other crates build on, was released in v0.20.0, along
with `AsWidget` for passing their types to containers. What remains is in this
order:

1. **`naui-wgpu`** (v0.21.0), connecting a GPU surface through `NativeHost` and
   checking basic 2D and 3D drawing and resizing. Done for v0.21.0.
2. **The extension widget crate, `naui-extras`** (v0.22.0), building its widgets
   from native pieces through `NativeHost`. Done for v0.22.0 with tags and badges.

`naui-charts`, released in v0.19.0, draws on `Canvas`, so it does not wait for
these; its tooltips and zooming (v0.21.0) are built on what `Canvas` already has,
and take up cursor shapes on `Canvas` once those are in.

## v0.21.0

Items that build on `NativeHost`, cursor shapes for `Canvas` and the chart
interactions that use them, and the items that depend on how an app is
distributed.

- [x] *(drawing)* **`naui-wgpu`.** A separate crate that connects a wgpu surface
      through `NativeHost` on all four platforms, and checks basic 2D and 3D
      drawing, resizing and scale-factor changes. `NativeHost` (v0.20.0) takes
      any view as it is and reports the size with the display scale, so the
      surface is the crate's own choice: a `CAMetalLayer`-backed `NSView`, a
      `SwapChainPanel` passed as a `UIElement`, a `<canvas>`, and on Linux,
      where GTK 4 has no native child windows, a `GtkGLArea` with wgpu's GL
      backend or a `GtkPicture` of frames rendered offscreen
      (`GdkDmabufTexture` from GTK 4.14). Which of the two Linux ways it takes
      is decided first. *Done: on Linux it renders offscreen and shows the
      frames as GTK textures, copied back from the GPU for now (the README of
      `naui-wgpu` gives the reasons and what a zero-copy DMA-BUF path needs).*
- [x] **WebView, a code editor, Markdown rendering.** Markdown can use `RichText`
      (added in v0.16.0) for inline parts and `Stack` for blocks, so it fits a
      separate crate. A WebView builds on `NativeHost` (`WKWebView`, WebKitGTK,
      WebView2, `<iframe>`), and a code editor is a separate crate too. None of
      them needs the core.
      Markdown is done as `crates/naui-markdown`: CommonMark with GitHub's
      tables, task lists and strikethrough (read by pulldown-cmark), each
      paragraph a `Label` with `RichText`, headings in `TextStyle`s, code blocks
      in a `Group`, quotes beside a `Separator`, tables in a `Grid` and task
      items with a disabled `Checkbox`. New text builds again only the blocks
      that changed, so it follows an editor. Italic, inline code and
      strikethrough show as plain text and code blocks are not monospaced until
      `TextRun` has those looks.
      The WebView is done as `crates/naui-webview`, on `NativeHost`:
      `WKWebView`, WebKitGTK 6.0, WinUI's `WebView2` (projected by hand in the
      crate, since naui-winui3 does not have it) and an `<iframe>`. What all
      four share is what an `<iframe>` allows: loading a URL or HTML, reloading,
      being told when a page has loaded and reading its URL. Going back and
      forward, running scripts and messages are left for later. On Windows the
      crate's build script places WebView2's `Microsoft.Web.WebView2.Core.dll`
      next to the exe, which neither the installed nor the bundled Windows App
      SDK runtime includes.
      The code editor is done as `crates/naui-code-editor`, on `NativeHost`
      and each platform's own text view, not on an editor running in the
      WebView: GtkSourceView 5 on Linux (`sourceview5` 0.9, which pairs with
      naui's gtk4 0.9), `NSTextView` with colors set on its text storage on
      macOS, a `TextBox` with a `RichEditBox` laid over it on Windows and a
      `<textarea>` on the Web, without colors. Like the WebView, its API is
      what all four share: the text, a change handler, read-only and the language, picked by a file extension, a file
      name or the language's name. The highlighter is syntect with the Sublime
      Text grammars it bundles, read through fancy-regex: pure Rust, so nothing
      in C to build, and it builds for wasm too. It keeps the parser's state at
      the start of each line, so a change colors again only the lines it
      reaches. Its scopes are sorted into seven kinds, painted in AppKit's
      system colors on macOS; GtkSourceView colors with its own grammars and an
      Adwaita style scheme. Windows was first built on `RichEditBox`, colored
      the same way, but a rich edit records each change of format in its undo
      history, and on a real device WinUI 3's document answered neither the
      Text Object Model's `ITextDocument` (whose `Undo(tomSuspend)` stops the
      recording) nor a lower `UndoLimit`: Ctrl+Z took back colors and hardly
      any text. So the user types into a plain `TextBox` (Consolas, no
      wrapping, Tab typed in), whose undo is the typing alone, and a
      `RichEditBox` laid over it, taking no input, draws the text colored in
      Visual Studio Code's palettes. The `TextBox` draws only the caret, the
      selection and the IME's composition. The overlay's text follows each
      change (`TextChanging`), its scroll offsets the `TextBox`'s, and its line
      heights are held to the `TextBox`'s uniform Consolas line, which a rich
      edit leaves for any line drawn partly in a fallback font (Japanese,
      emoji): set exactly, alternating 245 and 246 twips. Line numbers, the tab
      width and the other editor settings are left for later.
- [x] **Pointer cursor shapes on `Canvas`.** A drawing that can be dragged or
      resized cannot show it: the cursor over a `Canvas` stays the arrow.
      `NSCursor` with cursor rects, `gtk_widget_set_cursor` and CSS `cursor`
      take a shape per view. WinUI has only `UIElement.ProtectedCursor`, which
      is protected, so whether naui's `Canvas` element can set it through the
      projection is checked first, along with which shapes all four name
      (WinUI's `InputSystemCursorShape` is the shortest list). Other widgets
      keep the cursors their controls choose.
      Done as `Canvas::set_cursor` with `CursorShape`. The projection reaches
      `ProtectedCursor` through `IUIElementProtected`, which every `UIElement`
      answers to. The shapes are the arrow, I-beam, crosshairs, pointing hand,
      "not allowed", the open and closed hand (the four-way arrow on Windows)
      and the four resize arrows (the diagonals need macOS 15).
- [x] *(drawing)* **Tooltips and zooming in `naui-charts`.** Left out of the
      first release in v0.19.0. Both are built in the crate on what `Canvas`
      already has: pointer and wheel events with modifier keys, and drawing
      again. Showing the value under the pointer needs the series' points to be
      found from a position, and zooming by wheel or by dragging a range needs
      the visible range of the axes to be set from outside the drawing. Decided
      first: whether a tooltip is drawn on the `Canvas` or shown with a native
      widget (`Popover` anchored at a point, if all four can), and how a drag
      is shown, which the cursor shapes above help with.
      Done in the crate: `Chart::hit_test` finds the point at a position, and
      `ChartView` draws its value in a tooltip on the `Canvas`. A `Popover`
      opens beside a widget, not at a point, and closes on a click outside, so
      it does not fit a readout that follows the pointer. `Zoom` and
      `Chart::draw_zoomed` show part of the axes, set from outside with
      `ChartView::set_zoom`; after `ChartView::set_zoomable`, a drag zooms into
      the range of `x` dragged over (with ⇧, the rectangle), shown as a
      translucent band in the accent color while dragging, and the wheel zooms
      only with ⌘ or Ctrl held, so a chart in a `Scroll` leaves plain scrolling
      to it. The tooltip goes away when the pointer moves off the plot, but a
      `Canvas` is not told when the pointer leaves it, so a quick move straight
      off its edge can leave it shown.
- [x] **Single instance, file associations, URL schemes.** `Settings::single_instance`
      (on by default), `Ui::on_open` with `OpenTarget` (files as paths, other URLs
      as they came) and `Ui::on_reopen`, through `application:openURLs:` and
      `applicationShouldHandleReopen:` on macOS, `GApplication`'s uniqueness on
      Linux, `AppInstance` key redirection and activations on
      Windows, and the command line everywhere. What each distribution method
      (`cargo run`, `.app`, a `.desktop` file, Flatpak, a plain exe, MSIX) provides
      is in [Single instance, opening files and URLs](distribution/opening-files-and-urls.md);
      the Web has none of it. Recent documents and the Dock menu and jump list,
      looked at with it, are left for [v0.23.0](#v0230).
- [x] **Desktop notifications.** macOS needs a bundle, Linux a `.desktop` file, and
      Windows registration, so the conditions for each distribution method need to
      be documented.

## v0.22.0

Printing and dragging between widgets, the heaviest of the features, with
building only the `Tree` rows on screen before the dragging, what windows tell
and take about activation and focus, and the extension crate for widgets no
platform has.

- [x] **Pages that go back to the one under them (`PageStack`).** A settings
      page over a document, an item's detail over a list. iOS pushes each page
      on the `UINavigationController` the content is in, Linux uses an
      `AdwNavigationView` and Windows a `Frame`; macOS and the Web, with no
      such control, put the page in the root's place under a back button, as
      System Settings does.
- [x] **One app icon for every platform (`Settings::icon`).** From one PNG, for the
      running app: `applicationIconImage` on macOS, `WM_SETICON` on Windows,
      `gdk_toplevel_set_icon_list` on Linux and `<link rel="icon">` on the Web.
      iOS takes the icon only from the bundle. What the packages need is in
      [The app icon](distribution/app-icon.md).
- [x] **Building only the `Tree` rows on screen.** `Tree` built every item
      when it was passed, including the widgets of every `TreeRow` and items
      inside collapsed branches, while `List` and `Table` build only the rows
      on screen (`List::set_row_builder`); it was left out of `TreeRow` in
      v0.20.0.
      Done with `Tree::set_row_builder` and `Tree::refresh`. The shape of the
      tree (`&[TreeItem]`) is still passed whole, and only the rows' content is
      built per visible row, as in `List`. Building a branch's children when it
      is first expanded was not enough by itself, since the roots are always
      visible and one open branch can hold every item; and `len`, `expand_all`
      and selecting or scrolling to a path need the shape without asking the
      app. So paths and the selection work the same for items not built yet.
      `set_items` and `set_rows` go through the same code. naui-core lists the
      visible items (`VisibleItems`); the Web and Linux then use the same window
      as `List`, and `NSOutlineView`, `UITableView` and WinUI's `TreeView` ask
      for rows by themselves. Linux stays on `GtkListBox` rather than moving to
      `GtkListView` with `GtkTreeListModel`, which would change the widget apps
      reach natively and redo the rules for rows that cannot be selected and for
      selections hidden in a collapsed branch.
- [ ] **Dragging between widgets and out of the app.** A drag today stays
      inside one `List` (reordering, v0.18.0) or comes in as files
      (`on_file_drop`). Rearranging the items of a `Tree`, dragging a row to
      another `List` or a `Tree`, onto any widget, and out to other apps as
      files or text use the same native machinery (`NSDraggingSource`,
      `GtkDragSource` and `GtkDropTarget`, WinUI's `CanDragItems` and
      `DragStarting`, HTML drag and drop), and the mark a drag already carries
      for its list is the shape they grow from.
      Decided first: what a drag carries (rows of a known widget, or data by
      type as a clipboard holds), and which widgets take drops.
- [x] **Printing.** All five have a print pipeline (`NSPrintOperation`,
      `UIPrintInteractionController`, `GtkPrintOperation`, Windows'
      `PrintManager` through window interop, and CSS for `window.print()`).
      None can print a naui widget tree directly, so an app would print what
      `Canvas` draws or a separate document; which of the two naui offers is
      decided first.
      Done as `Window::print` with a `PrintJob`, whose closure draws the pages
      with the `Painter` a `Canvas` uses. A separate document was not chosen:
      the kinds the toolkits print (attributed text, HTML, XAML) share no
      form, so naui would have to define and lay out one of its own, while
      every backend already replays a `Painter`'s commands, and they reach
      the printer as lines and text. The closure runs again when the user
      picks another paper; the printer, copies and page ranges stay in the
      system's dialog.
- [x] **Telling when a window becomes active or inactive.** For pausing work
      while the app is in the background and refreshing on return. It joins
      `on_state_change`, which tells minimizing but not being covered or
      switched away from.
      Done as `Window::on_active_change` and `Window::is_active`, with
      `Window::simulate_active` for tests. The app's own dialogs, sheets,
      popovers and menus leave the window active everywhere, so macOS follows
      the main window (`windowDidBecomeMain:`) rather than the key window,
      which a sheet takes. Windows uses `WM_ACTIVATE` through a subclass, since
      the projection does not include `Window.Activated`; Linux uses
      `is-active`, iOS the scene's state and which window is on top, and the Web
      `focus`, `blur` and `visibilitychange` with `document.hasFocus()`, which
      stays true inside an `<iframe>`. File dialogs are windows of their own on
      the desktops and make the window inactive.
- [x] **Moving focus to the next widget, and the Tab order.** `request_focus`
      names one widget; nothing moves focus forward or back from where it is,
      and the Tab order is the order the widgets were added in. AppKit has
      `selectNextKeyView:` and `nextKeyView`, WinUI `FocusManager.TryMoveFocus`
      and `TabIndex`, GTK `child_focus`, and the Web `tabindex`. GTK 4 dropped
      the focus chain and the Web has no call that moves focus to the next
      element, so what all four can do is checked first: moving may be offered
      without setting the order, or the item moves to
      [Not planned](#not-planned) with "add the widgets in Tab order".
      Done as `Window::focus_next` and `Window::focus_previous`, without a way to set
      the order, which moved to [Not planned](#not-planned). They call what Tab does
      on macOS (`selectKeyViewFollowingView:` from the field being edited, since
      `selectNextKeyView:` starts over from a field editor), Windows
      (`TryMoveFocus`, which in a desktop app needs `XamlRoot.Content` as its search
      root) and Linux (`gtk_widget_child_focus` on the window). The Web and iOS have
      no such call, so naui goes through what can take the focus, in the order
      of each container's children. On macOS, Tab did not reach widgets added after their window
      was shown; its windows, sheets and popovers now keep their key view loop up to
      date.
- [x] *(drawing)* **An extension crate for widgets no platform has.** Tags,
      badges, avatars and the like are common in current UIs but are not
      controls of any of the four toolkits, so naui itself does not carry
      them. A separate crate offers them on top of naui. It builds each from
      the platform's own pieces through `NativeHost` (v0.20.0): an element
      styled with CSS on the Web, a label with a CSS class on GTK, a `Border`
      around a `TextBlock` with theme resources on WinUI, a layer-backed view
      on AppKit. The text is then a real text element, so the platform's
      font, light and dark, and assistive technology come with it, which a
      `Canvas` drawing would have to be given by hand; `Canvas` is the
      fallback where a platform has no piece to build from. The colors and
      corner radii naui does not set per widget are set here with each
      platform's API. Its widgets implement `AsWidget` (v0.20.0), so they are
      passed to containers as naui's own are. Decided first: which widgets
      come first (tags and badges are the candidates), and how the crate
      depends on the native crates: on Windows it needs naui's own WinUI
      projection (`naui-winui3`), so its versions move with naui's.
      Done as `naui-extras`, with `Tag` (text on a tint) and `Badge` (a count or a
      dot on a solid color) in five tones. These two came first because no platform
      offers them for use anywhere in a window except WinUI's `InfoBadge`, which
      shows only a number or an icon and is not in naui's projection; an avatar does
      have a control on two (`AdwAvatar`, `PersonPicture`), so it is looked at on
      its own. The crate depends on `naui` and, per platform, on the same native
      crates as naui's backend, as `naui-wgpu` does; on Windows that is
      `naui-winui3`, so it is released with naui at the same version. The colored
      part sits inside a transparent one that takes the room, since the host
      stretches what it holds. `Canvas` was not needed on any platform. Tags that
      are clicked or removed, and badges on the corner of another widget (naui has
      no container that overlays), are left out.

## v0.23.0

Small pieces of OS integration. Several are missing on one or two platforms, so
each says what is checked before it is built.

- [ ] **Keeping the system awake** while a task runs (playback, a long export).
      `NSProcessInfo`'s `beginActivityWithOptions:`, `gtk_application_inhibit`,
      Win32's `SetThreadExecutionState` (WinUI has none of its own), and the
      Web's Screen Wake Lock, which holds only while the page is visible and
      keeps the screen on rather than the system. Whether one request with a
      reason covers both "keep the display on" and "do not sleep" is decided
      first.
- [ ] **Showing a file in the file manager, and opening one with its default
      app.** `Ui::open_url` is documented for `https:` and `mailto:`; whether
      a `file:` URL already opens through it on every platform is checked
      first, which would leave only the file manager to add. `NSWorkspace`
      (`activateFileViewerSelectingURLs:`, `openURL:`), `GtkFileLauncher`
      (`open_containing_folder`, GTK 4.10) and Windows's
      `SHOpenFolderAndSelectItems` and `Launcher` exist. The Web has neither
      (a page cannot reach the file manager), so it would return an error
      there and be listed in [Known limitations](known-limitations.md).
- [ ] **Reading the "reduce motion" setting.** naui animates nothing itself,
      but an app that animates a `Canvas` with a `Timer` should stop when the
      user asks for less motion. `NSWorkspace`'s
      `accessibilityDisplayShouldReduceMotion`, GTK's `gtk-enable-animations`,
      Windows's `UISettings.AnimationsEnabled` and the `prefers-reduced-motion`
      media query. Whether it is read once or also told when it changes, and
      whether it sits with the appearance from v0.19.0, is decided first.
- [ ] **Asking for the user's attention** when a background window finishes
      something. `NSApplication`'s `requestUserAttention:` (the Dock icon
      bounces) and Win32's `FlashWindowEx` exist. GTK 4 dropped the urgency
      hint and the Web has nothing but the tab's title, so whether desktop
      notifications (v0.21.0) cover the need is checked first; if they do,
      this moves to [Not planned](#not-planned).
- [ ] **Telling when the system sleeps and wakes, and its power state** (for
      dropping connections before sleep and refreshing after, or doing less
      work on battery). `NSWorkspace`'s `willSleep` and `didWake`
      notifications and `NSProcessInfo`'s low power mode and thermal state,
      and Windows's `PowerManager` and suspend and resume notifications. Linux
      has it only over DBus (logind's `PrepareForSleep`, UPower), not in GTK,
      and the Web tells only page visibility. Which of the three (sleep and
      wake, low power, thermal state) enough platforms share is checked
      first.
- [ ] **Recent documents.** Looked at with opening files in v0.21.0, and hung on
      the same registration: `NSDocumentController`'s
      `noteNewRecentDocumentURL:` (listed in the Dock menu and an Open Recent
      menu for the types a `.app` declares), `GtkRecentManager`, and
      `SHAddToRecentDocs` on Windows (in the jump list only for file types
      registered to the app). The Web has none. Decided first: whether
      `MenuBar` carries an Open Recent menu the platform fills, which macOS
      does by itself and the others would have to build.
- [ ] **The Dock menu and the taskbar's jump list.** macOS builds the Dock menu
      while the app runs (`applicationDockMenu:`), Windows's `JumpList` needs a
      package identity (an unpackaged app uses `ICustomDestinationList`), and
      Linux has only the static `Actions=` of a `.desktop` file, which GTK cannot
      change. Whether naui offers a fixed list of actions declared in the
      package, the one form all three share, is decided first; if it is not
      worth it, this moves to [Not planned](#not-planned).

## v0.24.0

Backends beyond the desktop and the Web.

- [x] **iOS and iPadOS.** `naui-ios`, on UIKit, with every widget. CI runs its
      tests in the iOS Simulator. It has been tried on an iPhone 13 Pro.
- [ ] **Android, or an embedded device.** Each would need a new backend, and a way
      to check it in CI is decided first.
- [ ] *(adaptive)* **Display shape: safe areas, folds and hinges**, through
      the common API. Only the Web exposes it today, through the Viewport
      Segments API, available only in Chrome and Edge from version 138, marked
      experimental by MDN, and not checkable in CI.

## v1.0.0

Unlike the versions above, v1.0.0 is not a set of features. From it on, naui
does not break its public API without a major version, so it lists the
conditions for making that promise. They are a draft, settled before v1.0.0 is
planned, and the versions above may change to meet them.

- **Items that change existing API come first.** Items on this page that would
  change what is public rather than add to it are done before v1.0.0. None of
  the items left on this page is known to (more than one action on a toast
  changed `Toast::action` and `on_action` in v0.18.0, colors by role in `Canvas`
  added `Paint::Role` in v0.19.0, since `Paint` is not `#[non_exhaustive]`, and
  in v0.20.0 containers took `AsWidget` in place of `&dyn Widget` and
  `MenuShortcut` was renamed to `Shortcut`; widgets in `Tree` items came as
  `TreeRow` beside `TreeItem`, so its public fields did not change).
- **Deprecated names are removed.** Names kept as deprecated aliases (such as
  `MenuShortcut`, deprecated in v0.20.0) are removed before v1.0.0, so that the
  promise does not cover them.
- **Public types are reviewed for growth.** Each public struct and enum is
  checked for whether it may gain fields or variants later. Those that may get
  `#[non_exhaustive]`, or private fields with constructors, as `PointerEvent`
  and `ToastSpec` have.
- **Decided before v1.0.0: what the promise covers.** `backend()` and the
  `native_*` functions in `naui::macos`, `naui::ios`, `naui::gtk`, `naui::windows` and
  `naui::web` return the native toolkits' types (`gtk::Entry` and the like), so
  they change when naui moves to a new version of those crates. Whether they
  fall under the promise, or are documented as outside it, is decided.
- **Decided before v1.0.0: the MSRV policy.** naui needs Rust 1.88 today, and CI
  builds with it on Windows. When it may be raised, and in which kind of
  version, is decided and written down.
- **Decided before v1.0.0: which crates go to 1.0 together.** `naui` re-exports
  `naui-core`'s types, so the two move together. Whether `naui-app`, in the
  repository since v0.15.0 but first published to crates.io in v0.20.1, goes to
  1.0 at the same time or stays at 0.x for a while is decided.
- **The platforms stay checked.** CI builds and tests all of them, and every
  difference found between them is in [Known limitations](known-limitations.md)
  or fixed.

## Not planned

Things that do not fit naui's approach.

- **Free per-widget colors or corner radii, animations, custom-drawn widgets, GPU
  rendering or game loops in naui itself.** These go against the approach of not
  drawing widgets ourselves. GPU drawing is left to separate crates through
  `NativeHost` (see [drawing in separate crates](#drawing-in-separate-crates)).
- **Declarative UI syntax, a virtual widget tree with diffing, hot reload.** If
  built at all, they would be separate crates on top, not part of the core. The
  application layer, `naui-app` (see [Structuring large apps](large-apps.md)),
  is not one of these: it builds the tree with the existing API and updates it
  with setters. Shared state objects that widgets observe are left to that
  layer too.
- **Swapping whole compositions by size** (a different widget tree per size
  class). It would rebuild the tree from a size callback, which the adaptive
  approach rules out. The cases it would cover are handled by `Stack::set_breakpoint`
  and `AdaptivePanes`.
- **A bottom navigation bar.** It is a phone pattern, and the other platforms have no
  counterpart. `Dock` is a `UITabBar` on iOS, placed where the app puts it.
- **Font choosers.** WinUI has no font picker (only Win32's `ChooseFont`), and the
  Web can list fonts only through Local Font Access, which is available in Chrome
  and Edge from version 103 and not in Firefox or Safari. There is no common
  behavior to build on.
- **Widgets no platform has, in naui itself** (tags, badges, avatars, skeleton
  placeholders, ratings). naui composes a widget only where most platforms
  have the control and one lacks it (as `Toast` on the Web). The others are
  left to `naui-extras`, which has tags and badges (see v0.22.0).
- **Window chrome that only some platforms have:** always on top, transparent
  or blurred backgrounds, custom title bars, native window tabs, the
  document-edited mark. Each exists on one or two platforms, and an app that
  needs one reaches it through the window's native object.
- **Listing displays and placing windows on them.** Linux and the Web do not
  give a window's position (see the window section of
  [Known limitations](known-limitations.md)), so there is nothing common to
  build on beyond `WindowPlacement`.
- **Setting the Tab order.** AppKit (`nextKeyView`) and WinUI (`TabIndex`) can, but
  GTK 4 dropped the focus chain and orders a container's children by position, and a
  positive `tabindex` on the Web counts for the whole page, ahead of everything
  without one. Add the widgets in Tab order: it is what Windows and the Web follow,
  and it matches the position macOS and Linux go by when they are added in reading
  order.
- **Storing credentials** (the keychain, Credential Manager, Secret Service).
  The Web has no counterpart, and it involves no UI: crates such as `keyring`
  work beside naui as they are.
- **Tray icons.** The Web has no counterpart, and Linux needs DBus
  StatusNotifierItem. An app that needs one can add it as native code in its own
  crate.
