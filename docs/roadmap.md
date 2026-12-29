# Roadmap

This lists features commonly expected of a GUI toolkit that naui (as of v0.22.0)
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

What remains is the display shape (v0.25.0), now that there is a mobile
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
  | `naui-extras` | Tags and badges (released in v0.22.0); other widgets no platform has can follow | Nothing new (`NativeHost` and `AsWidget`) |
  | `naui-wgpu` | Fast 2D and 3D drawing with wgpu (released in v0.21.0) | Nothing new (`NativeHost`) |
  | A scene crate | 3D models, cameras, lights | Nothing beyond `naui-wgpu` |
  | Game crates | ECS, physics, audio, game loop | Nothing beyond `naui-wgpu` |

  The last two are left to whoever needs them and are not on this roadmap.

### Order

`NativeHost`, which the other crates build on, was released in v0.20.0, along
with `AsWidget` for passing their types to containers. `naui-charts` (v0.19.0),
`naui-wgpu` (v0.21.0) and `naui-extras` (v0.22.0) are released. What remains is
telling a `Canvas` that the pointer left it, which the tooltips of `naui-charts`
need, and more widgets in `naui-extras`, both in v0.24.0.

## v0.23.0

Small pieces of OS integration. Several are missing on one or two platforms, so
each says what is checked before it is built. They were first looked at before
naui had an iOS backend, so what iOS offers is checked again with each.

- [ ] **Keeping the system awake** while a task runs (playback, a long export).
      `NSProcessInfo`'s `beginActivityWithOptions:`, `gtk_application_inhibit`,
      Win32's `SetThreadExecutionState` (WinUI has none of its own), iOS's
      `idleTimerDisabled`, and the Web's Screen Wake Lock, which holds only
      while the page is visible. The last two keep the screen on rather than
      the system. Whether one request with a reason covers both "keep the
      display on" and "do not sleep" is decided first.
- [ ] **Showing a file in the file manager, and opening one with its default
      app.** `Ui::open_url` is documented for `https:` and `mailto:`; whether
      a `file:` URL already opens through it on every platform is checked
      first, which would leave only the file manager to add. `NSWorkspace`
      (`activateFileViewerSelectingURLs:`, `openURL:`), `GtkFileLauncher`
      (`open_containing_folder`, GTK 4.10) and Windows's
      `SHOpenFolderAndSelectItems` and `Launcher` exist. The Web has neither
      (a page cannot reach the file manager), and iOS has no call that shows
      a file in the Files app, so they would return an error there and be
      listed in [Known limitations](known-limitations.md).
- [ ] **Reading the "reduce motion" setting.** naui animates nothing itself,
      but an app that animates a `Canvas` with a `Timer` should stop when the
      user asks for less motion. `NSWorkspace`'s
      `accessibilityDisplayShouldReduceMotion`, GTK's `gtk-enable-animations`,
      Windows's `UISettings.AnimationsEnabled`, `UIAccessibility`'s
      `isReduceMotionEnabled` on iOS and the `prefers-reduced-motion` media
      query. Whether it is read once or also told when it changes, and
      whether it sits with the appearance from v0.19.0, is decided first.
- [ ] **Asking for the user's attention** when a background window finishes
      something. `NSApplication`'s `requestUserAttention:` (the Dock icon
      bounces) and Win32's `FlashWindowEx` exist. GTK 4 dropped the urgency
      hint, iOS has only notifications and the Web nothing but the tab's title,
      so whether desktop notifications (v0.21.0) cover the need is checked
      first; if they do, this moves to [Not planned](#not-planned).
- [ ] **Telling when the system sleeps and wakes, and its power state** (for
      dropping connections before sleep and refreshing after, or doing less
      work on battery). `NSWorkspace`'s `willSleep` and `didWake`
      notifications and `NSProcessInfo`'s low power mode and thermal state,
      and Windows's `PowerManager` and suspend and resume notifications. iOS
      has the same low power mode and thermal state, but does not tell an app
      that the device sleeps. Linux has it only over DBus (logind's
      `PrepareForSleep`, UPower), not in GTK, and the Web tells only page
      visibility. Which of the three (sleep and wake, low power, thermal
      state) enough platforms share is checked first.
- [ ] **Recent documents.** Looked at with opening files in v0.21.0, and hung on
      the same registration: `NSDocumentController`'s
      `noteNewRecentDocumentURL:` (listed in the Dock menu and an Open Recent
      menu for the types a `.app` declares), `GtkRecentManager`, and
      `SHAddToRecentDocs` on Windows (in the jump list only for file types
      registered to the app). iOS and the Web have none. Decided first: whether
      `MenuBar` carries an Open Recent menu the platform fills, which macOS
      does by itself and the others would have to build.
- [ ] **The Dock menu and the taskbar's jump list.** macOS builds the Dock menu
      while the app runs (`applicationDockMenu:`), Windows's `JumpList` needs a
      package identity (an unpackaged app uses `ICustomDestinationList`), and
      Linux has only the static `Actions=` of a `.desktop` file, which GTK cannot
      change. iOS has the Home Screen quick actions
      (`UIApplicationShortcutItem`), fixed in `Info.plist` or set while the app
      runs. Whether naui offers a fixed list of actions declared in the
      package, the one form they all share, is decided first; if it is not
      worth it, this moves to [Not planned](#not-planned).

## v0.24.0

What was left out of the crates released in v0.21.0 and v0.22.0, starting with
the two items they need from naui itself.

- [ ] **Italic, monospaced and struck-through text in `TextRun`.** A run has only
      bold, a color role and a link, so `naui-markdown` shows emphasis, inline
      code and strikethrough as plain text, and its code blocks are not
      monospaced. Attributed strings on macOS and iOS, Pango attributes, WinUI's
      `Run` (`FontStyle`, `FontFamily`, `TextDecorations`) and `<em>`, `<code>`
      and `<s>` on the Web have all three. Decided first: which monospaced font
      each platform gets where the system does not name one, and what italic does
      in fonts without it (the Japanese system fonts).
- [ ] *(drawing)* **Telling a `Canvas` that the pointer left it.** `PointerPhase`
      has only pressing, moving, releasing and the wheel, so a quick move
      straight off the edge can leave a tooltip of `naui-charts` shown.
      `mouseExited:`, `GtkEventControllerMotion`'s `leave`, `PointerExited`,
      `UIHoverGestureRecognizer` and `pointerleave` exist. Decided first: whether
      it is a new `PointerPhase` (which is `#[non_exhaustive]`, so adding one
      breaks nothing) or a callback of its own, and what is told when the pointer
      leaves during a drag.
- [ ] **Going back and forward, scripts and messages in `naui-webview`.** It
      offers only what an `<iframe>` allows. `WKWebView`, WebKitGTK and WebView2
      have all three, while an `<iframe>` runs no scripts from outside for a page
      of another origin and exchanges messages only with a page that listens for
      them. Decided first: which of them return an error on the Web.
- [ ] **Line numbers and the tab width in `naui-code-editor`.** GtkSourceView has
      both. `NSTextView` takes the tab width from its paragraph style and needs a
      ruler view for the numbers, and `UITextView`, WinUI's `TextBox` and the
      Web's `<textarea>` have no line numbers of their own. Decided first:
      whether numbers beside the text can follow its lines and scrolling on
      those, or only the tab width is offered.
- [ ] *(drawing)* **More in `naui-extras`:** tags that are clicked or removed, and
      an avatar. An avatar has a control on two platforms (`AdwAvatar`,
      `PersonPicture`) and would be built from pieces on the others. Badges on
      the corner of another widget need a container that overlays, which naui
      does not have, so whether they are worth one is decided first.

## v0.25.0

Backends beyond the desktop, the Web and iOS.

- [ ] **Android, or an embedded device.** Each would need a new backend, and a way
      to check it in CI is decided first.
- [ ] *(adaptive)* **Display shape: safe areas, folds and hinges**, through
      the common API. The iOS backend keeps the content inside the safe area
      without telling the app. Folds and hinges are exposed on the Web through
      the Viewport Segments API, available only in Chrome and Edge from version
      138, marked experimental by MDN, and not checkable in CI.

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
  left to `naui-extras`, which has tags and badges.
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
