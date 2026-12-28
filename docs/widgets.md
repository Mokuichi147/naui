# Widget implementations

This page summarizes which control each widget becomes on each platform.

## Implementations per platform

Legend:

| Symbol | Meaning |
| --- | --- |
| ✅ | Uses the platform's standard control as is |
| 🟡 | Implemented by combining standard controls |
| 🔴 | Reproduced with other elements, because there is no corresponding concept |

### Windows and layout

| naui | Windows (WinUI 3) | macOS (AppKit) | iOS (UIKit) | Linux (GTK4) | Web (DOM) |
| --- | --- | --- | --- | --- | --- |
| `Window` | ✅ `Microsoft.UI.Xaml.Window` | ✅ `NSWindow` | ✅ A view controller in the scene's `UIWindow`; later windows are presented as sheets | ✅ `AdwApplicationWindow` | 🔴 `<div>` + `document.title` |
| `Stack` | 🟡 `Grid` (a track per child) | ✅ `NSStackView` | 🔴 naui's own `UIView` (`layoutSubviews`) | ✅ `GtkBox` | 🟡 `<div>` + CSS Flexbox |
| `Grid` | ✅ `Grid` | ✅ `NSGridView` | 🔴 naui's own `UIView` (`layoutSubviews`) | 🔴 naui's own container, laid out like `GtkGrid` | 🟡 `<div>` + CSS Grid |
| `Flow` | 🔴 A `Panel` derived by naui (`MeasureOverride` / `ArrangeOverride`) | 🔴 naui's own `NSView` (`NauiFlowView`) | 🔴 naui's own `UIView` (`layoutSubviews`) | 🔴 naui's own container (`NauiFlow`) | ✅ `<div>` + CSS Flexbox (`flex-wrap`) |
| `Scroll` | ✅ `ScrollViewer` | ✅ `NSScrollView` | ✅ `UIScrollView` | ✅ `GtkScrolledWindow` | 🟡 `<div>` + `overflow` |
| `Spacer` | 🟡 An empty `Grid` | 🟡 An empty `NSView` | 🟡 An empty `UIView` | 🟡 An empty `GtkBox` | 🟡 `<div>` + `flex-grow` |
| `Separator` | 🔴 `Border` (one edge, `DividerStrokeColorDefaultBrush`) | ✅ `NSBox` (`NSBoxSeparator`) | 🔴 A `UIView` in `separatorColor` | ✅ `GtkSeparator` | ✅ `<hr>` |
| `Group` | 🔴 `TextBlock` (heading) + `Border` (card) in a `Grid` | ✅ `NSBox` (`NSBoxPrimary`) | 🔴 `UILabel` (heading) + a rounded `UIView` | ✅ `GtkFrame` | ✅ `<fieldset>` + `<legend>` |
| `Expander` | ✅ `Expander` | 🟡 `NSButton` (disclosure) + `NSStackView` | 🟡 `UIButton` (chevron) + `UIView` | ✅ `GtkExpander` | ✅ `<details>` + `<summary>` |
| `SplitView` | 🔴 `Grid` + a divider `Grid` | ✅ `NSSplitView` | 🔴 `UIView` + a divider with a `UIPanGestureRecognizer` | ✅ `GtkPaned` | 🔴 `<div>` + `<div role="separator">` |
| `AdaptivePanes` | ✅ `TwoPaneView` + a back `Button` | 🔴 `NSView` + `NSBox` (separator) + a back `NSButton` | 🔴 `UIView` + a back `UIButton` | ✅ `AdwNavigationSplitView` + a back `GtkButton` | 🔴 `<div>` + a back `<button>` |
| `Toolbar` | ✅ `CommandBar` + `AppBarButton` | ✅ `NSToolbar` + `NSToolbarItem` | ✅ `UIBarButtonItem`s in the navigation bar or the toolbar along the bottom | 🟡 `AdwHeaderBar` + `GtkButton` | 🟡 `<div role="toolbar">` + `<button>` |
| `MenuBar` | 🟡 A row of `Button` + `MenuFlyout` | ✅ `NSMenu` (`NSApplication.mainMenu`) | ✅ A menu button in the navigation bar (`UIMenu`), and the system's menu bar on iPad | ✅ `GtkPopoverMenuBar` + `GMenu` | 🟡 `<div role="menubar">` + `<div role="menu">` |
| `Sidebar` | 🟡 `NavigationView` (Auto) + a divider `Grid` | ✅ `NSSplitViewController` (sidebar item) + `NSTableView` (source list) | ✅ `UISplitViewController` + `UICollectionView` (sidebar list) | 🟡 `GtkPaned` + `GtkListBox` (`.navigation-sidebar`) | 🔴 `<aside>` + `<nav>` + `<div role="separator">` |

### Basics and input

| naui | Windows (WinUI 3) | macOS (AppKit) | iOS (UIKit) | Linux (GTK4) | Web (DOM) |
| --- | --- | --- | --- | --- | --- |
| `Label` | ✅ `TextBlock` (`Inlines` for rich text) | ✅ `NSTextField` (`NSAttributedString` for rich text) | ✅ `UILabel` (`UITextView` when selectable or with links) | ✅ `GtkLabel` (Pango markup for rich text) | ✅ `<span>` (`<b>`, `<span>`, `<a>` for rich text) |
| `Button` | ✅ `Button` | ✅ `NSButton` | ✅ `UIButton` | ✅ `GtkButton` | ✅ `<button>` |
| `Checkbox` | ✅ `CheckBox` | ✅ `NSButton` | 🔴 `UIButton` with the check box symbols | ✅ `GtkCheckButton` | 🟡 `<input type="checkbox">` + `<label>` |
| `Toggle` | ✅ `ToggleSwitch` | 🟡 `NSSwitch` + `NSTextField` | 🟡 `UISwitch` + `UILabel` | 🟡 `GtkSwitch` + `GtkLabel` | 🟡 `<input type="checkbox" switch>` + `<label>` |
| `TextInput` | ✅ `TextBox` | ✅ `NSTextField` | ✅ `UITextField` | ✅ `GtkEntry` | ✅ `<input type="text">` |
| `TextArea` | ✅ `TextBox` | 🟡 `NSTextView` + `NSScrollView` | ✅ `UITextView` | 🟡 `GtkTextView` + `GtkScrolledWindow` | ✅ `<textarea>` |
| `PasswordInput` | ✅ `PasswordBox` | ✅ `NSSecureTextField` | ✅ `UITextField` (`secureTextEntry`) | ✅ `GtkPasswordEntry` | ✅ `<input type="password">` |
| `SearchInput` | ✅ `AutoSuggestBox` | ✅ `NSSearchField` | ✅ `UISearchTextField` | ✅ `GtkSearchEntry` | ✅ `<input type="search">` |
| `NumberInput` | ✅ `NumberBox` | 🟡 `NSTextField` + `NSStepper` | 🟡 `UITextField` + `UIStepper` | ✅ `GtkSpinButton` | ✅ `<input type="number">` |
| `Slider` | ✅ `Slider` | ✅ `NSSlider` | ✅ `UISlider` | ✅ `GtkScale` | ✅ `<input type="range">` |
| `ProgressBar` | 🟡 `Grid` + `Border` | ✅ `NSProgressIndicator` | ✅ `UIProgressView` (indeterminate: `UIActivityIndicatorView`) | ✅ `GtkProgressBar` | ✅ `<progress>` |
| `Spinner` | ✅ `ProgressRing` | ✅ `NSProgressIndicator` (spinning) | ✅ `UIActivityIndicatorView` | ✅ `AdwSpinner` (`GtkSpinner` before libadwaita 1.6) | 🔴 `<progress>` (indeterminate) |

### Choosing data

| naui | Windows (WinUI 3) | macOS (AppKit) | iOS (UIKit) | Linux (GTK4) | Web (DOM) |
| --- | --- | --- | --- | --- | --- |
| `ComboBox` | ✅ `ComboBox` | ✅ `NSPopUpButton` | ✅ `UIButton` + `UIMenu` (pop-up button) | ✅ `GtkDropDown` | ✅ `<select>` |
| `EditableComboBox` | ✅ `ComboBox` (`IsEditable`) | ✅ `NSComboBox` | 🟡 `UITextField` + `UIButton` with a `UIMenu` | 🟡 `GtkEntry` + `GtkMenuButton` + `GtkListBox` | ✅ `<input list>` + `<datalist>` |
| `RadioGroup` | 🟡 `StackPanel` + `RadioButton` | 🟡 `NSStackView` + `NSButton` (radio type) | 🔴 `UIButton`s with the circle symbols | 🟡 `GtkBox` + grouped `GtkCheckButton`s | 🟡 `<div role="radiogroup">` + `<input type="radio">` |
| `DatePicker` | ✅ `DatePicker` / `TimePicker` | ✅ `NSDatePicker` | ✅ `UIDatePicker` (compact) | 🟡 `GtkMenuButton` + `GtkCalendar` + `GtkSpinButton` | ✅ `<input type="date">` / `"time"` / `"datetime-local"` |
| `TimePicker` | ✅ `TimePicker` | ✅ `NSDatePicker` (hours and minutes only) | ✅ `UIDatePicker` (hours and minutes only) | 🟡 `GtkSpinButton`s for hours and minutes | ✅ `<input type="time">` |
| `Calendar` | ✅ `CalendarView` | ✅ `NSDatePicker` (calendar style) | ✅ `UIDatePicker` (inline) | ✅ `GtkCalendar` | 🟡 `<button>`s in a `<table>` |
| `ColorPicker` | 🟡 `Button` + `Flyout` + `ColorPicker` | ✅ `NSColorWell` | ✅ `UIColorWell` | ✅ `GtkColorDialogButton` | ✅ `<input type="color">` |
| `List` | ✅ `ListView` | ✅ `NSTableView` + `NSScrollView` | ✅ `UITableView` | 🟡 `GtkListBox` + `GtkScrolledWindow` | ✅ `<select size>` / 🟡 `<ul role="listbox">` |
| `Table` | 🟡 `Grid` + `ListView` (rows are `Grid`s) | ✅ `NSTableView` + `NSTableHeaderView` | 🟡 `UITableView` + a row of heading `UIButton`s in a `UIScrollView` | 🟡 `GtkListBox` + `GtkSizeGroup` | 🟡 `<table role="grid">` |
| `Tree` | ✅ `TreeView` (🟡 `ListView` for multiple selection) | ✅ `NSOutlineView` + `NSScrollView` | 🟡 `UITableView` + disclosure buttons | 🟡 `GtkListBox` + disclosure buttons | 🟡 `<ul role="tree">` |

### Files and media

| naui | Windows (WinUI 3) | macOS (AppKit) | iOS (UIKit) | Linux (GTK4) | Web (DOM) |
| --- | --- | --- | --- | --- | --- |
| `FilePicker` | 🟡 `Button` + `IFileOpenDialog` | 🟡 `NSButton` + `NSOpenPanel` | 🟡 `UIButton` + `UIDocumentPickerViewController` | 🟡 `GtkButton` + `GtkFileDialog` | 🟡 `<button>` + `<input type="file">` |
| `FileSaver` | 🟡 `Button` + `IFileSaveDialog` | 🟡 `NSButton` + `NSSavePanel` | 🟡 `UIButton` + `UIDocumentPickerViewController` (exporting) | 🟡 `GtkButton` + `GtkFileDialog` (save) | 🔴 `<button>` + `showSaveFilePicker` / `<a download>` |
| `Image` | ✅ `Image` | ✅ `NSImageView` | ✅ `UIImageView` | ✅ `GtkPicture` | ✅ `<div>` + `<img>` |
| `Video` | ✅ `MediaPlayerElement` | ✅ `AVPlayerView` | ✅ `AVPlayerViewController` | 🟡 `GtkPicture` + `GtkMediaControls` | ✅ `<div>` + `<video>` |
| `Audio` | ✅ `MediaPlayerElement` | 🟡 `AVPlayerView` | 🟡 `AVPlayerViewController` | 🟡 `GtkMediaControls` + `GtkMediaFile` | ✅ `<audio>` |

### Overlays

| naui | Windows (WinUI 3) | macOS (AppKit) | iOS (UIKit) | Linux (GTK4) | Web (DOM) |
| --- | --- | --- | --- | --- | --- |
| `PopupMenu` | ✅ `MenuFlyout` | ✅ `NSMenu` | ✅ `UIContextMenuInteraction` + `UIMenu` | ✅ `GtkPopoverMenu` + `GMenu` | 🟡 `<div role="menu">` |
| `Popover` | ✅ `Flyout` | ✅ `NSPopover` | ✅ `UIPopoverPresentationController` | ✅ `GtkPopover` | ✅ `popover` attribute + CSS anchor positioning |
| `Dialog` | ✅ `ContentDialog` | 🟡 `NSAlert` + `accessoryView` | ✅ `UIAlertController` (🟡 a sheet when it has a child) | ✅ `AdwAlertDialog` | 🟡 `<dialog>` + `showModal()` |
| `Sheet` | ✅ `ContentDialog` | 🟡 An `NSWindow` shown as a sheet + `NSButton`s | ✅ A view controller presented as a sheet | 🟡 `AdwDialog` + `AdwHeaderBar` | 🟡 `<dialog>` + `showModal()` |
| `Toast` | 🟡 An overlaid `InfoBar` | 🔴 An overlaid `NSVisualEffectView` | 🔴 An overlaid `UIVisualEffectView` | ✅ `AdwToast` + `AdwToastOverlay` | 🔴 `<div role="status">` |

### Drawing

| naui | Windows (WinUI 3) | macOS (AppKit) | iOS (UIKit) | Linux (GTK4) | Web (DOM) |
| --- | --- | --- | --- | --- | --- |
| `Canvas` | 🔴 `Grid` + `CompositionDrawingSurface` (Direct2D) | ✅ `NSView` + `drawRect:` | ✅ `UIView` + `drawRect:` | ✅ `GtkDrawingArea` | ✅ `<canvas>` |
| `NativeHost` | 🟡 A one-cell `Grid` holding the hosted `UIElement` | 🟡 naui's `NSView` holding the hosted `NSView` | 🟡 naui's `UIView` holding the hosted `UIView` | 🟡 naui's widget (`NauiNativeHost`) holding the hosted `GtkWidget` | 🟡 A one-cell grid `<div>` holding the hosted element |
| `Window::print` | ✅ `PrintManager` (Direct2D) | ✅ `NSPrintOperation` | ✅ `UIPrintInteractionController` | ✅ `GtkPrintOperation` | ✅ `window.print()` (`<svg>` pages) |

### Navigation

| naui | Windows (WinUI 3) | macOS (AppKit) | iOS (UIKit) | Linux (GTK4) | Web (DOM) |
| --- | --- | --- | --- | --- | --- |
| `Tabs` | 🟡 `Grid` + `ToggleButton` | ✅ `NSTabView` | 🟡 `UISegmentedControl` + the selected content | ✅ `GtkNotebook` | 🟡 `role="tablist"` + `<button>` |
| `Navbar` | 🟡 `TextBlock` + `ToggleButton` | 🟡 `NSTextField` + `NSSegmentedControl` | 🟡 `UILabel` + `UISegmentedControl` | 🟡 `GtkLabel` + `GtkToggleButton` | 🟡 `<nav>` + `<strong>` + `<button>` |
| `Dock` | 🟡 A row of `ToggleButton`s | ✅ `NSSegmentedControl` | ✅ `UITabBar` | 🟡 A row of `GtkToggleButton`s | 🟡 `<nav>` + `<button>` |
| `Menu` | 🟡 A column of `NavigationViewItem`s | 🟡 A column of `NSButton`s | 🟡 A column of `UIButton`s | 🟡 A column of `GtkToggleButton`s | 🟡 `<nav><ul><li><button>` |
| `Breadcrumbs` | 🟡 `HyperlinkButton` + separators | ✅ `NSPathControl` | 🟡 `UIButton`s + chevrons | 🟡 `GtkLabel` links + separators | 🟡 `<nav><ol><li><a>` |
| `Pagination` | 🟡 `Button` + `ToggleButton` | 🟡 `NSButton` + `NSSegmentedControl` | ✅ `UIPageControl` | 🟡 `GtkButton` + `GtkToggleButton` | 🟡 `<nav>` + `<button>` |
| `Link` | ✅ `HyperlinkButton` | 🟡 `NSButton` + `NSWorkspace` | ✅ `UIButton` (plain, link color) | ✅ `GtkLinkButton` | ✅ `<a>` |
| `PageStack` | ✅ `Frame` + a back `Button` | 🟡 `Stack` + a back `Button` | ✅ `UINavigationController` | ✅ `AdwNavigationView` + a back `GtkButton` | 🟡 `Stack` + a back `Button` |

## Construction per platform

How the 🟡 / 🔴 entries in the tables above, and the standard controls naui
modifies, are assembled, and why. Differences seen from the user's side are
collected in [Known limitations](known-limitations.md).

### Windows construction

- **`Image` from bytes and pixels**: The bytes are written into an
  `InMemoryRandomAccessStream` and read by a `BitmapImage` (`SetSource`), or by an
  `SvgImageSource` (`SetSourceAsync`) for SVG, which `BitmapImage` cannot read.
  `SvgImageSource` reports no natural size, so naui reads the document's `width`,
  `height` and `viewBox` for bytes and local files. Pixels are packed into an
  uncompressed PNG first.
- **`Stack`**: A `Grid` with one row (column) per child, not a `StackPanel`.
  `StackPanel` never hands out leftover space, so `Fill` and `Spacer` along the
  main axis would do nothing. A child with `Fill` on the main axis gets a `Star`
  track, the others `Auto`, and the spacing is `RowSpacing` / `ColumnSpacing`. A
  hidden child is given no track of its own and shares the one before it:
  `RowSpacing` falls between tracks, so an empty track would still leave a gap on
  each side. The tracks are redone when a child is added, removed, shown or hidden,
  or given a new `Sizing`.
- **`Flow`**: WinUI 3 has no panel that wraps children of different widths
  (`VariableSizedWrapGrid` gives every child the same cell, and `WrapPanel` is in
  the Windows Community Toolkit), so naui derives one: a `Panel` composed (COM
  aggregation, as the `Application` is) with a Rust object implementing
  `IFrameworkElementOverrides`. `MeasureOverride` measures each child with no limit
  on the width, breaks the lines with naui-core's `FlowLayout` and measures again,
  at its width, a child that `Fill` widened; `ArrangeOverride` places them. WinUI
  mirrors the arrangement itself in a right-to-left layout. `Panel` has no
  `Padding`, so the padding is kept by the panel's own measuring.
- **`Separator` / `Group`**: WinUI 3 has neither a standalone separator nor a
  group box (`MenuFlyoutSeparator` and `AppBarSeparator` work only inside menus and
  command bars). A separator is a `Border` that draws only one 1 px edge in
  `DividerStrokeColorDefaultBrush`; the edge is part of the `Border`'s desired
  size, so the line keeps its thickness whatever size is given along it. A group is
  what the Settings app uses to group controls: a heading
  (`BodyStrongTextBlockStyle`) above a card (a `Border` with
  `CardBackgroundFillColorDefaultBrush`, `CardStrokeColorDefaultBrush` and
  `OverlayCornerRadius`). The brushes are `{ThemeResource}`s, so they follow the
  window's theme.
- **`MenuBar`**: Rather than WinUI 3's `MenuBar`, it is a row of `Button`s with
  their background removed, each holding a `MenuFlyout`. This is because
  `MenuBar` / `MenuBarItem` / `KeyboardAccelerator` are not in `naui-winui3`'s
  projection (the projection is a committed generated file, and adding types means
  regenerating all of it). In exchange, naui watches `KeyDown` events that bubble up
  to the window root and invokes shortcuts itself (function keys and items inside
  submenus too). Submenus are `MenuFlyoutSubItem`s and check items
  `ToggleMenuFlyoutItem`s, the same as in `PopupMenu`.
- **`Toolbar`**: A `CommandBar`, with `AppBarButton` items and `AppBarSeparator`
  separators. It is placed **to the right of the title** (the same position as
  macOS's `NSToolbar` and Linux's `AdwHeaderBar`). Passing an element to
  `SetTitleBar` would make window dragging start even over the interactive controls
  inside it, so the drag region is split with `AppWindowTitleBar::SetDragRectangles`
  into **two parts: the title text side and the free space to the right of the
  toolbar**. Dragging does not start over buttons, and the rest of the title bar
  can be grabbed anywhere. The rectangles are in physical pixels, so they are
  recalculated whenever the window width, the number of items or the display scale
  changes. Icons are Segoe Fluent Icons shown with `FontIcon`, and each glyph is 40
  wide (`AppBarButton`'s default of 68 is the width for a layout with the label
  below the glyph). Labels are hidden by setting `DefaultLabelPosition` to
  `Collapsed`, so only glyphs are lined up as on the other platforms. The
  hidden labels are routed to `AutomationProperties.Name` and
  `ToolTipService.ToolTip`, so they appear in screen reader announcements and
  tooltips. When width runs out, `CommandBar` itself moves items to the overflow
  menu, so items are never truncated into being unpressable. XAML does not
  mirror a glyph in a right-to-left layout, so the icons that point along the
  reading direction (`ToolbarIcon::mirrors_in_rtl`) set `MirroredWhenRightToLeft`,
  here, in the sidebar and on `Button::set_icon`, as does the breadcrumbs' chevron.
- **`SplitView`**: The Windows App SDK has no control with a movable divider
  (`Microsoft.UI.Xaml.Controls.SplitView` is a navigation pane that opens and
  closes, and `GridSplitter` belongs to the Community Toolkit), so a divider is
  placed in the middle of a `Grid` with three columns (rows). The divider color is
  taken from `ControlStrokeColorDefaultBrush`, so it follows the theme. Only the
  1 px boundary is painted (`BorderThickness`), and the rest is a grab area with
  `Background="Transparent"` (unlike `null`, `Transparent` keeps hit testing). A
  divider-specific cursor (⇔) cannot be shown because
  `UIElement.ProtectedCursor`, which changes the cursor shape, is accessible only
  from derived classes. Changes in pane size are picked up with `LayoutUpdated`.
- **`AdaptivePanes`**: `TwoPaneView` itself, which decides by its own width:
  `MinWideModeWidth` is the breakpoint, `Pane1Length` the list's width, and
  `PanePriority` the pane shown alone. `TallModeConfiguration` is `SinglePane`, so
  a narrow, tall view never stacks the panes. It draws no back button, so a
  `Button` with the back arrow sits above the detail while only the detail is
  shown (a `FontIcon` with `MirroredWhenRightToLeft`, as in `NavigationView`, so
  it points right in a right-to-left layout), following `ModeChanged` (and `SizeChanged`, since a view first laid out
  narrow raises no `ModeChanged`). It has no slack at the breakpoint, unlike the
  other platforms. When the width hides a pane, WinUI has already moved focus to
  the next tab stop by `ModeChanged`, so naui remembers the pane that last raised
  `GotFocus` and moves focus into the pane shown.
- **`PageStack`**: A `Frame`. A `Frame` goes to a page type and makes the page, so
  naui goes to `Page` itself and puts the content into the `Page` made. Going back,
  the `Frame` makes the page under it again, and naui moves that page's content into
  it. Going deeper plays `DrillInNavigationTransitionInfo`, and going back plays it
  backward. Pages taken off from code leave the back stack, and nothing is kept
  to go forward to. The `Frame` draws no back button, so a `Button` with the back
  arrow (Alt+← presses it) and the title sit above each page. The arrow is a
  `FontIcon` with `MirroredWhenRightToLeft`, as in `NavigationView`, so it points
  right in a right-to-left layout. The content of a page taken off is taken out
  once the page leaves the visual tree (`Unloaded`).
- **`Label`**: The `TextBlock` is created from XAML with
  `TextTrimming="CharacterEllipsis"` (wrapping is switched with `TextWrapping`).
  `set_rich_text` fills `TextBlock.Inlines` with a `Run` per run, inside a
  `Hyperlink` for a link. The `Run`s with bold or a color are created from XAML,
  because only there can a color be a `{ThemeResource}` that follows the theme.
  `NavigateUri` is left empty, so that `on_link` can decide whether the link opens.
- **`Toggle`**: The label is put into both `OnContent` and `OffContent`, so the
  text read does not change between on and off (WinUI's default is text that
  switches between "On" and "Off").
- **`NumberInput`**: A `NumberBox`. Step buttons are not shown by default, so
  `SpinButtonPlacementMode` is set to `Inline` to place them to the right of the
  field, and the range, step and decimal places are also written to `Minimum` /
  `Maximum` / `SmallChange` / `NumberFormatter`, so that the up/down keys, the
  wheel and the display agree. At the ends the step buttons disable themselves, and
  PageUp / PageDown move by 10 times the step.
  - Per-keystroke notifications are picked up from `TextChanged` of the input field
    in the template (`InputBox`), because `NumberBox` decides its value only on
    confirmation (Enter, leaving the field, the step buttons, the up/down keys, the
    wheel).
  - So **only naui holds the value while typing**, and `NumberBox`'s value stays
    stale until confirmation. Both the value unreadable text reverts to and the base
    for stepping are the value `NumberBox` holds, so **naui passes it the value
    received so far as soon as the display becomes unreadable**. Otherwise, after
    typing `12` and then `12x`, both the revert and stepping would start from the
    old value (pressing the up arrow on `12x` would give 2 instead of 13). Passing
    the value makes `NumberBox` rebuild its display, so the in-progress display
    (just `-`, or `12x`) and the selection are written back. When the display is
    readable, `NumberBox` reads the display first for both confirmation and
    stepping, so there is no need to pass it.
  - The in-progress display is read with the same `NumberFormatter` (which is also
    an `INumberParser`) that `NumberBox` uses for confirmation. Decimal points and
    digit grouping change with regional settings, so if the reader differed between
    typing and confirmation, notifications would drift.
  - The limit of 10 significant digits exists because `NumberBox` internally holds
    a `SignificantDigits(10)` rounder that cannot be removed even by replacing the
    `NumberFormatter`. On confirmation `NumberBox` reads that display back, so the
    value is also aligned to 10 digits, and value and display never stay out of
    sync.
  - Numbers are right-aligned because macOS's `NSTextField` and Windows up to 0.3.0
    right-aligned them (`NumberBox`'s default is left-aligned). `NumberBox`'s own
    `TextAlignment` is not yet in the Windows App SDK the projection comes from, so
    it is written directly to the template's input field.
- **`SearchInput`**: An `AutoSuggestBox`. The magnifying glass is created by passing
  `QueryIcon="Find"` in XAML (because `SymbolIcon` is not in the projection), and
  confirmation (`on_search`) is `QuerySubmitted`. No suggestion list
  (`ItemsSource`) is passed. `TextChanged` also fires when `Text` is rewritten, so
  it stays silent when `Reason` is a programmatic change (`set_text` does not
  notify).
- **`EditableComboBox`**: A `ComboBox` (`IsEditable`). Per-keystroke notifications
  are picked up from `TextChanged` of the input field in the template
  (`EditableText`), because `ComboBox` itself does not expose text changes.
  `IsTextSearchEnabled` only moves the selection to a matching option and does not
  narrow the list. `AutoSuggestBox`, which shows suggestions from typed text, is
  used by `SearchInput`, but it cannot "open and see all" options. `EditableComboBox`
  is centered on being able to open the list and choose, so it stays a `ComboBox`,
  following Fluent conventions.
- **`DatePicker`**: With `DatePickerMode::DateTime`, a `DatePicker` and a
  `TimePicker` are placed side by side in a `StackPanel`. `set_range` is passed to
  WinUI as a range of years (`MinYear` / `MaxYear`), and boundaries of month, day
  and time are clamped by naui. The standard template makes only the month column
  wide and left-aligned to fit long English month names, so the three columns are
  changed to equal widths and centered, and the minimum width is tightened.
- **`TimePicker`**: The same WinUI `TimePicker` as in `DatePicker`. It has no lower
  or upper bound, so `set_range` is clamped by naui.
- **`Calendar`**: A `CalendarView` in its `Single` selection mode with the
  Gregorian calendar. `set_range` becomes `MinDate` / `MaxDate` (from 00:00 on the
  first day to 23:59 on the last); without a range they are widened from WinUI's
  default of 100 years around today to everything the Gregorian calendar of
  `Windows.Globalization` covers. `FirstDayOfWeek` is set from the user's locale
  (`LOCALE_IFIRSTDAYOFWEEK`), since it is otherwise always Sunday. Clicking the
  selected day again deselects it in `CalendarView`, which naui undoes without
  notifying, since a `Calendar` always has a day. `pick` puts the day in `SelectedDates` and naui notifies, so it works
  before the window is drawn.
- **`ColorPicker`**: WinUI 3's `ColorPicker` is a large surface with a spectrum and
  sliders stacked vertically, so it is put in a `Button`'s `Flyout`, and the button
  shows a swatch of the chosen color (`Border` + `SolidColorBrush`). Only the
  assembly is written in XAML and passed to `XamlReader` (because `Flyout` is not in
  the projection).
- **`List`**: A `ListView`. The row appearance (rounded corners, a subtle fill, the
  accent-colored indicator at the left edge) comes from the standard template, so
  naui adds only a frame `Border` (the same color and corner radius as `Table` and
  `Tree`). As in `Table`, an outer `ScrollViewer` holds the `ListView` between two
  spacers, because `ListView` creates a `ListViewItem` for every row it is given: with
  many rows, only the rows on screen are built, and the spacers carry the height of
  the rest. naui holds the selection, since the `ListView` knows only the rows it has.
  With `set_reorderable`, `CanReorderItems` and `CanDragItems` are on, and `AllowDrop`
  is on only from `DragItemsStarting` to `DragItemsCompleted`: with it on, `ListView`
  opens a gap for anything dragged over it, files from Explorer too, though those go
  to `on_file_drop` (taken at the window's root either way) and never into the list.
  `ListView` moves its own `ListViewItem`s on the drop. naui reads which rows were
  dragged from `DragItemsStarting` (cancelling a drag that holds a row that cannot be
  selected) and where they went from the order of `Items` at `DragItemsCompleted`,
  then moves its rows the same way and builds them again. `ListView` scrolls by itself
  near its edge only through its own `ScrollViewer`, which naui turns off for the
  outer one, so it does not scroll while dragging. `ListView` also reorders with
  Alt + Shift + the arrow keys, moving only its `Items`, so naui takes Alt + Shift +
  Up / Down in the row's `PreviewKeyDown` and moves the focused row (with the
  selection when it is in it) one place itself, and stops Alt + Shift + Left / Right.
  Rows that carry data (`set_row_drag`) are offered as a copy only, since Explorer
  would take the file itself away if moving were allowed on the same drive. `ListView`
  reorders only by moving, so `AllowDrop` stays off for them and naui moves the rows
  itself. Those drops, and drops onto other widgets, arrive at the window's root like
  dropped files; a private format in the `DataPackage` tells them apart, and the line
  between the rows is an element of the window's root. `StorageItems` are made only
  when asked for (`SetDataProvider`), off the UI thread.
- **`Table`**: WinUI 3 has no `DataGrid` (it belongs to the Community Toolkit), so
  the table is built with `ListView` rows made of `Grid`s, and the header is put in
  a separate `Grid` with the same column definitions to align widths. Only the row
  padding is written with the same value as the header instead of `ListView`'s
  default, to align column positions. Sortable headers are `Button`s with background
  and border removed (because WinUI has no control for column headers). Each header
  has a transparent grab area over its trailing edge, built like `SplitView`'s divider
  (`GridSplitter` is in the Community Toolkit too); dragging it rewrites that column's
  `ColumnDefinition` as `Pixel` in the header and the rows built.
- **`Tree`**: A `TreeView`. Items are mapped to `TreeViewNode`s and passed as a
  tree, so indentation, the disclosure chevrons, keyboard operation and the
  selection appearance all come from WinUI. Only the frame is a `Border` with the
  same color and corner radius as `List`. WinUI has nothing equivalent to
  `TreeItem::enabled` (disabling a `TreeViewItem` also prevents a branch from
  expanding), so the text is dimmed and the row content is covered with an overlay
  that absorbs presses. The overlay covers only the area right of the disclosure
  chevron, so unselectable branches can still be expanded and collapsed.
  `TreeView` handles scrolling itself (its inner list lays out only as much as the
  given height, so delegating to an outer `ScrollViewer` would cut it off instead of
  growing). `TreeView`'s multiple selection is check boxes that also select a
  branch's descendants (and its parent once all children are), which cannot be
  turned off, so with `SelectionMode::Multiple` the same frame holds a `ListView`
  with `Extended` selection instead. Its rows are
  indented 16 px per level, with a borderless `Button` carrying `TreeViewItem`'s
  chevron glyphs (`\u{E76C}` / `\u{E70D}`); collapsing a branch takes its rows out
  of the `ListView` and expanding puts them back, and naui keeps the selection of
  the hidden ones. In both, the inside of a branch is made when it is first expanded
  (`TreeViewNode.HasUnrealizedChildren` shows the chevron until then). With more than
  200 items, or with `set_row_builder`, a row's content goes into a slot; with more than
  200 the slot is filled on its `Loading`, when WinUI puts the row on screen, and emptied
  on `Unloaded`. `ContainerContentChanging`, WinUI's own event for this, is not in the
  projection.
  `TreeView` reorders by itself unless told not to, moving nodes without asking which
  item may go where, so `CanReorderItems` and `AllowDrop` are turned off, and
  `CanDragItems` is on only with `set_reorderable` or `set_item_drag`. naui takes
  `DragItemsStarting` from the list inside the `TreeView` (`TreeView`'s own drag events
  are not in the projection), and drops at the window's root as for `List` rows that
  carry data. `TreeViewItem` still moves the dragged node when a drop is accepted as a
  move, so moves are accepted as copies too. The line, the frame around the row that
  takes the items, scrolling near the edges and expanding a branch after 0.7 s are
  naui's.
- **`PopupMenu`**: A `MenuFlyout`. Positioning, shadow, rounded corners, light
  dismiss, keyboard operation (arrows and Esc) and wrapping at screen edges all come
  from WinUI. Right-click is delegated to `UIElement.ContextFlyout`, so long press
  and the context key open the same menu. Submenus are `MenuFlyoutSubItem`s and
  check items `ToggleMenuFlyoutItem`s, which flip their own check mark.
- **`Popover`**: A `Flyout` with the content widget as its `Content`, shown with
  `ShowAt` against the widget's element. The presenter, light dismiss and moving to
  another side when there is no room come from WinUI; naui sets only `Placement`.
  `Placement` takes effect the next time it is shown, so changing the side while open
  shows it again at the same widget.
- **`Sheet`**: The same `ContentDialog` as `Dialog`, with the body text left empty
  and the content widget as the only thing in its content area. The roles map onto
  its three buttons as in `Dialog`, and `set_button_enabled` onto
  `IsPrimaryButtonEnabled` / `IsSecondaryButtonEnabled`. An empty title sets
  `Title` to null, which leaves the title area out (for `Dialog` too).
- **`Toast`**: It looks like an `InfoBar`. However, `InfoBar` is meant to be a band
  laid out inside a page, so it is overlaid on the content layer, and the position
  becomes its `HorizontalAlignment` (`Left` / `Center` / `Right`, mirrored by a
  right-to-left `FlowDirection`) and `VerticalAlignment` (`Top` / `Bottom`), 24 px
  from the edges. One action button goes in `ActionButton`, so WinUI decides
  whether it is placed to the right of or below the text; `InfoBar` has room for
  only one there, so two or more go in a row in `Content`, on their own line below
  the text (where WinUI's guidance puts additional buttons). No close button (×) is
  shown (`IsClosable` is turned off). It disappears in three ways — timeout, an
  action button and `dismiss` — because the other platforms have no × either.
  The queue is naui's (`ToastQueue`, shared by the backends).
  When it disappears with focus on one of its action buttons (reached with Tab),
  WinUI would move focus to the first element of the window, so naui puts it back
  on the element it came from (the one that last lost focus outside the toast,
  watched with `LostFocus` on the window root while the toast is shown). This also
  happens when a `High` toast puts it back in the queue.
- **`Canvas`**: a `SpriteVisual` showing a `CompositionDrawingSurface` is placed
  over a `Grid` with `ElementCompositionPreview::SetElementChildVisual`, and the
  `on_draw` commands are replayed onto it with Direct2D (text with DirectWrite).
  The surface is sized in physical pixels (the logical size times
  `RasterizationScale`), so one surface pixel is one screen pixel; a change of
  scale alone is caught with `XamlRoot.Changed`. Dashes are converted to **units
  where the stroke width is 1**, as Direct2D requires. Centered and right-aligned
  text is moved by the width DirectWrite measures. Direct2D has neither a stack of
  states nor relative transforms, so naui keeps the transform and the clips of
  each `save` itself: a rectangle along the axes becomes `PushAxisAlignedClip`,
  any other shape (or a turned rectangle) a `PushLayer` with the shape as its
  mask, and every push is popped before `EndDraw`. Images are decoded by WIC into
  premultiplied pixels and made into a Direct2D bitmap per device. When the GPU is
  reset, the devices are made again and every surface is redrawn.
- **`NativeHost`**: the hosted element is the only child of a `Grid`, which
  measures as its child does and stretches it. Any `UIElement` can go in, a
  `SwapChainPanel` included: naui's projection does not name that type, and needs
  not to, since an element made by another projection (or by `XamlReader`) is the
  same COM object and is passed as a `UIElement`. Connecting a swap chain to it is
  the drawing crate's part. The size comes from `SizeChanged`, the scale from
  `XamlRoot.RasterizationScale` (watching `XamlRoot.Changed`, as `Canvas` does),
  and joining and leaving a window from `Loaded` / `Unloaded`.
- **`Window` position and state**: `position` is `AppWindow.Position` in physical
  pixels divided by this window's `RasterizationScale`. While maximized or
  minimized, `rcNormalPosition` (the frame when restored) of
  `GetWindowPlacement` / `SetWindowPlacement` is read and written. Full screen is
  made by swapping `AppWindow`'s presenter for `FullScreenPresenter`; the position
  before entering is remembered and returned, and a requested position is applied
  on leaving full screen. On leaving, the original `OverlappedPresenter` is
  reattached (to keep the minimum size and `set_resizable` settings). For
  `placement`, the content size last seen in the normal state is remembered, and
  `set_size` while not normal is applied once `AppWindow.Changed` reports the normal
  state again. A minimized window's saved state comes from `WPF_RESTORETOMAXIMIZED`,
  and `set_placement` checks the saved position against the monitors' work areas
  (`EnumDisplayMonitors`).
- **`Window::print`**: `IPrintManagerInterop` shows the dialog for the `HWND`. naui is
  the document source itself (`IPrintDocumentPageSource`,
  `IPrintPreviewPageCollection`) rather than WinUI's `PrintDocument`, which prints
  XAML elements: the preview gets Direct3D surfaces drawn with the `Canvas`'s
  Direct2D code, and the printer gets Direct2D command lists through
  `ID2D1PrintControl`. Windows calls the source from its own threads, so each call
  hands the part that touches the job to the UI thread's `DispatcherQueue` and waits.

### macOS construction

- **`Flow`**: AppKit has no view that wraps arbitrary views (`NSCollectionView`'s
  flow layout lays out items it creates itself), so naui uses its own flipped
  `NSView` (`NauiFlowView`) and breaks the lines with naui-core's `FlowLayout` in
  its `layout`, the way `NSTextField` wraps text: its intrinsic height is the
  height of the lines at its current width, and when a layout pass changes that
  height the view invalidates its intrinsic size and AppKit solves again in the
  same pass. Its intrinsic width is all children on one line, held by a
  compression resistance of 250 (below a window's 500), so it wraps instead of
  widening the window, and a constraint at 750 keeps it at least as wide as its
  widest child. The children keep their own `Sizing` constraints and are measured
  with `fittingSize`; the flow sets their frames
  (`translatesAutoresizingMaskIntoConstraints`), so their positions are not
  constraints.
- **`Grid`**: The height of `Auto` rows and the share received by `Fill` children
  are calculated by naui. `NSGridView` decides row and column sizes from content,
  but **where leftover space goes is not defined**, and with hugging priorities
  alone the space ends up on the `Auto` side. So `Auto` rows are given the
  `fittingSize` of their cell content as the row height, and `Fill` children get a
  weak preference to grow up to "the grid size − the width the other columns need"
  (fixed-width columns are estimated by their specified width, the rest by their
  cell content's `fittingSize`). `NSGridView` has no weights either, so when two or
  more `Fill` tracks share the room, that preference is replaced: naui decides
  which tracks take a share and which stay at what they need (naui-core's
  `distribute_fill`, the rule of CSS's `fr`), and each `Fill` child wishes for its
  cell's share written as a proportion of the grid (`width = k × grid + c`). Two
  children each wishing for "everything the others do not need" cannot both be
  satisfied, and the solver would settle it by shrinking the grid and the window;
  proportions hold together at any size, so resizing keeps the weights by itself.
  They stay below a window keeping its size (priority 490), so they never resize a
  window. **Auto Layout decides the positions and sizes themselves**; naui does not
  set frames. Rows and columns that cross a merge cannot
  be removed because AppKit throws an exception when you try.
- **`SplitView`**: `NSSplitView` itself. However, **naui replaces only how the
  panes are sized** (`splitView:resizeSubviewsWithOldSize:`). `NSSplitView`'s
  default distributes by **proportion** when its size changes, so as is, widening
  the window would widen the sidebar too. Because naui sets the panes' frames
  directly, only the pane views keep `translatesAutoresizingMaskIntoConstraints` on
  (Auto Layout arranges the content within that frame).
- **`AdaptivePanes`**: AppKit has no container that shows one pane in place of
  two (`NSSplitViewController` only collapses a sidebar), so naui lays out two
  views with Auto Layout and decides from the frame
  (`NSViewFrameDidChangeNotification`), switching on the next turn of the main
  queue. Side by side, an `NSBox` separator (the line of a thin `NSSplitView`
  divider) sits between them. One at a time, both panes span the whole width and
  the other one is hidden, so the minimum width and the content of the hidden pane
  stay as they were. The back button is an `NSButton` with the
  `chevron.backward` symbol.
- **`PageStack`**: AppKit has no navigation stack. `NSPageController`'s history
  style goes back and forth with a swipe, showing pictures of the pages while it
  moves, and has no back button; Apple's own apps with pages deeper in (System
  Settings, the App Store) swap the content in place under a back button. naui does
  the same: the page takes the root's place, under a row with an `NSButton` (the
  `chevron.backward` symbol) and the title.
- **`Expander`**: AppKit has no collapsible control, so it is built from a
  disclosure `NSButton` (the chevron is an SF Symbol) and an `NSStackView`.
- **`Separator` / `Group`**: Both are `NSBox`. A separator box takes its direction
  from its frame, so its thickness is held at 1 pt by a constraint below required
  (a size the app specifies wins). A group's padding insets a layout guide in the
  box's `contentView` by its physical left and right, because
  `contentViewMargins` can only be the same on both sides; the content is tied to
  the guide's leading and trailing edges. An empty heading sets
  `NSNoTitle`, since `NSBox` keeps the title's height even for an empty title.
- **`Toolbar`**: Since items are identified by index, "Customize Toolbar"
  (rearranging by the user) is turned off. Separators follow macOS conventions with
  `NSToolbarSpaceItem` (a fixed-width gap). The title text is hidden because, if
  shown, the title would occupy the start and push the items to the right edge.
- **`Label`**: With `set_wrap(true)`, naui watches
  `NSViewFrameDidChangeNotification` and makes `preferredMaxLayoutWidth` follow the
  frame width, because `NSTextField` can report its height only once the wrapping
  width is known. `set_rich_text` writes an `NSAttributedString`, with
  `NSLinkAttributeName` for a link. AppKit reacts to links only in a field that is
  selectable and has `allowsEditingTextAttributes`, so a label holding links has
  both, whatever `set_selectable` says. The click reaches `textView:clickedOnLink:atIndex:`
  on a subclass of `NSTextField`, the delegate of the field editor.
- **`Toggle`**: `NSSwitch` has no text, so the label is an `NSTextField` placed
  beside it.
- **`NumberInput`**: AppKit has no numeric control, so it is built from an
  `NSTextField` and an `NSStepper` side by side (the same shape as numeric fields in
  System Settings).
- **`EditableComboBox`**: An `NSComboBox`. `completes`, which completes partially
  typed text from the options, is turned on (typing through leaves text not among
  the options as is). The list is not narrowed because AppKit has no mechanism for
  narrowing it.
- **`DatePicker`**: `NSDatePicker` itself. Clicking the field opens an overlaid
  calendar (`presentsCalendarOverlay`), and it can also be edited with the keyboard
  and the stepper. Both look and operation are the same as AppKit's default
  (`textFieldAndStepper`, the same as SwiftUI's `DatePicker`).
- **`TimePicker`**: AppKit has no time-only control, so it is an `NSDatePicker`
  showing only hours and minutes (the AppKit convention for time input). The date
  part is not shown and is fixed to 1970-01-01, and the lower and upper bounds of
  `set_range` are also passed to the `NSDatePicker` itself.
- **`Calendar`**: An `NSDatePicker` in the `clockAndCalendar` style showing only
  `yearMonthDay`, which is the month grid without the clock (the calendar of the
  Date & Time settings), without a border or background. The calendar is fixed to
  Gregorian like `DatePicker`'s, with the first day of the week copied from the
  user's current calendar. `set_range` becomes `minDate` / `maxDate`, and `pick`
  sets the date and sends the picker's action as a click does. Moving the
  selection with the arrow keys changes the date **without sending the action**
  (even with `continuous` set), so naui also listens to the cell delegate's
  `datePickerCell:validateProposedDateValue:timeInterval:`, which is asked for
  every change. It is called before the new date is in, so naui reads the date on
  the run loop's next pass (in the common modes, so inside a modal loop too); a
  click has already been handled through the action by then and is not notified
  twice.
- **`ColorPicker`**: `NSColorWell` itself. Pressing it opens the system color panel.
  The panel also returns catalog colors (such as `systemBlue`), so they are
  converted to sRGB before the components are read. `set_enabled(false)` also cuts
  the connection to the panel.
- **`Table`**: The row height is fixed because letting AppKit compute it
  (`usesAutomaticRowHeights`) makes the constraints AppKit sets on rows stay active
  while pointing at cells removed with a previous column when columns are added or
  removed, which breaks the table. naui calculates the allocation for columns
  without a specified width because AppKit's automatic column resizing cannot
  distribute all leftover space when there are fixed-width columns, leaving the
  right side of the table empty. Every column has `NSTableColumnUserResizingMask`, so
  AppKit handles dragging the header edges; a width change made while
  `NSTableHeaderView.resizedColumn` names a column is the user's, and naui then keeps
  that column at the dragged width and distributes the rest again. Each column's
  `maxWidth` leaves the others their width (or 40 px), so a drag cannot push the
  columns past the table.
- **`Tree`**: An `NSOutlineView` with one column. Multiple selection is
  `allowsMultipleSelection`. AppKit deselects the rows inside a branch when it is
  collapsed, so naui holds the selection itself, ignores the change that collapsing
  causes, and writes it back when the branch is expanded again. Whether a change by
  the user keeps the hidden ones is read from the modifier keys of the event AppKit
  is handling (`NSApp.currentEvent`): ⌘ keeps them, ⇧ and plain clicks or keys drop
  them. The outline view asks for children, heights and cells only as it needs them, so
  a row's content is built when it asks for the cell and dropped with it. A row not built
  yet reports an estimated height, corrected with
  `noteHeightOfRowsWithIndexesChanged:` once its content is known. AppKit would then
  push down the rows the user sees when one above them grows, so naui moves the scroll
  position by the same amount. Items are dragged with the data source's
  `outlineView:pasteboardWriterForItem:`, `validateDrop` and `acceptDrop`:
  `NSOutlineView` draws where they land, chooses the level from the pointer's
  indentation, scrolls, and expands the branch under a resting drag.
- **`Popover`**: `NSPopover` with `NSPopoverBehaviorTransient` (closes on a click
  outside or Esc). The content is placed with a 12 pt margin in the view of its
  `contentViewController`, and the popover's size follows that view's constraints,
  so content that grows while shown (an opened `Expander`) grows the popover.
  Content that cannot decide its own width (a lone text field) gets 260 pt, the same
  as `Dialog`. `preferredEdge` is read in the anchor view's coordinates, so top and
  bottom are swapped for views that are not flipped.
- **`Sheet`**: A titled `NSWindow` shown with `beginSheet:completionHandler:` on the
  key window (or the main window, or the first window on screen), so a sheet opened
  from a sheet stacks on it. A sheet shows no title bar, so the title is a bold
  label at the top, the same look as `NSAlert`'s heading. Below it are the content
  (in the same container as `Popover`'s, which gives content without a width
  260 pt) and a row of `NSButton`s in an `NSStackView`: the secondary action in
  the leading gravity area, cancel and the primary action in the trailing one. The
  default button (primary, or cancel when there is none) gets the Return key
  equivalent, which makes AppKit draw it as the window's default button, and
  cancel otherwise gets Esc. Esc that no button takes reaches the window as
  `cancelOperation:`, which the sheet's window class turns into a cancel. That
  class also tracks focus like naui's other windows, so `on_focus_change` works in
  the content. The window's size follows the content's constraints through its
  `contentViewController`, with a minimum width of 320 pt (`SHEET_MIN_WIDTH`).
- **`Toast`**: AppKit has no toast control, so it is built by overlaying an
  `NSVisualEffectView` (the same material as `NSPopover`) on the window content,
  with the text and the action buttons in a row. The position is constrained to the
  content's safe area (so a toolbar does not cover a toast at the top), 24 pt in,
  using leading and trailing anchors for the start and end sides. The queue is
  naui's (`ToastQueue`).
- **`Window` position and state**: While minimized, `frame` stays the original
  frame, so it is read and written as is. For maximizing, the frame before zooming
  is remembered in `windowShouldZoom:toFrame:`, and the window is moved to the
  requested position after AppKit has finished restoring the original frame. For
  full screen, the position before entering is remembered and returned, and after
  leaving, the window is moved to the requested position or the position before
  entering (because macOS 15's AppKit sometimes forgets moves made with
  `set_position` and returns to the frame from when the window was shown). The
  content size for `placement` comes from the same frames, and `set_size` while
  maximized or in full screen is applied together with the position.
  `set_placement` checks the saved position against `NSScreen`'s `visibleFrame`.
- **`Window::print`**: an `NSPrintOperation` run as a sheet, on an `NSView` that holds
  the pages below one another and replays their commands in `drawRect:`. AppKit asks
  for the page count again when the paper changes, which lays the job out again.
  The roles are resolved in the Aqua appearance.

### iOS construction

- **`Stack` / `Grid` / `Flow`**: naui's own `UIView`s that place their children in
  `layoutSubviews`. UIKit has no grid, and `UIStackView` has neither weights, nor a
  maximum that doubles as the preferred size, nor leftover space that stays empty.
  Each control is asked for its size with `sizeThatFits:`, so how big it wants to be
  is UIKit's answer; the tracks and the lines of `Flow` come from naui-core, shared
  with the other backends.
- **`Window`**: iOS gives an app one `UIWindow` per scene. Its root view controller
  stays for the life of the scene, and the first naui window fills it. Later windows
  are view controllers presented on top.
- **`Sidebar`**: `UISplitViewController` with a `UICollectionView` in the sidebar list
  appearance (`UICollectionLayoutListAppearance.sidebar`), the one the Files app uses.
  Margins, selection, icon colors and headings are UIKit's.
- **`Toolbar` / `MenuBar`**: `UIBarButtonItem`s in the window's navigation bar. A
  toolbar with more items than fit there goes along the bottom edge. The menu bar is a
  button that opens a `UIMenu`, and is also added to the system's menu bar on iPad
  through `buildMenuWithBuilder:`.
- **`List` / `Table` / `Tree`**: `UITableView`, with each row a self-sizing cell that
  measures its content with naui's layout. `UITableView` has one column, so the cells
  of a `Table` lay out naui's columns and the headings are a row of buttons above. The
  content of a `Tree` row is built when `UITableView` asks for its cell.
  Rows are dragged with the table's `dragDelegate` and `dropDelegate`. A table offers
  only gaps, without a depth, so for a `Tree` naui draws the indented line itself; the
  row that takes the items is marked by UIKit. Drops onto other widgets come to a
  `UIDropInteraction` on the window. With several rows selected, only the one under the
  finger is lifted and stands for all of them: a table does not reorder more than one
  lifted row.
- **`Checkbox` / `RadioGroup`**: `UIButton`s with the symbols `checkmark.square.fill`,
  `circle` and so on, reported to VoiceOver with their state.
- **`PopupMenu`**: attached to a widget it is a `UIContextMenuInteraction`. Opened from
  code it is the menu of an invisible `UIButton` at that point (a
  `UIEditMenuInteraction` before iOS 17.4), and opened while a `List` asks for a row's
  menu it becomes that row's own menu.
- **`Dialog`**: `UIAlertController`. With a child it is shown as a `Sheet`.
- **`Sheet`**: a view controller in a `UINavigationController`, as tall as its content
  (a custom detent on iPhone, `preferredContentSize` on iPad). Swiping it down cancels.
- **`Toast`**: a `UIVisualEffectView` added to the `UIWindow`, inside the safe area and
  above the keyboard. UIKit has no such control.
- **`PageStack`**: each page is a view controller of its own, pushed on the
  `UINavigationController` the stack is in, so the title and the back button are in
  the navigation bar and swiping from the leading edge goes back. On an iPhone the
  `Sidebar`'s content is in that navigation controller, so going back from a page
  shows the content.
  Elsewhere, and on iOS before the stack is in a window, the page takes the root's
  place under a row with a back button and the title.
- **`Window::print`**: a `UIPrintPageRenderer` that lays the job out for the paper UIKit
  chose. UIKit may draw pages away from the main thread, so they are drawn once on it,
  into a PDF in memory, and copied from there.

### Linux construction

- **`Flow`**: Not a `GtkFlowBox` but naui's own container (`NauiFlow`).
  `GtkFlowBox` lines its children up in columns (the widest child of a column sets
  its width, at most seven per line by default) and puts each child in a
  focusable, selectable `GtkFlowBoxChild`; `AdwWrapBox`, which wraps like CSS
  `flex-wrap`, needs libadwaita 1.7. The container asks for height-for-width,
  breaks the lines with naui-core's `FlowLayout` while measuring and allocating,
  measures each child's height at the width it gets, and mirrors the lines in
  right-to-left text. GTK4 places each child inside its rectangle (`halign` /
  `valign` on its `SizeBin`).
- **`Grid`**: Not a `GtkGrid` but naui's own container (`NauiGrid`). `GtkGrid`
  gives each column its natural width and splits what is left **evenly** among the
  growing columns, so `Track::Fill` weights could not work, and two `Fill` columns
  differed by their content. The container measures the children as `GtkGrid` does
  (lines without a shown child take no room or spacing, a spanning child spreads
  what it lacks over the lines it crosses, over `Fill` lines by their weights,
  heights are measured for the widths the columns get, columns mirror in
  right-to-left text) and splits the room with
  naui-core's `allocate_tracks`: `Fill` tracks share the leftover by weight, never
  below what their content needs, and without a `Fill` track the leftover goes to
  the lines whose children grow, as before. A `Fill` child reports a minimum of 0
  so that it never pushes the window wider, so the grid asks `SizeBin` separately
  for the size below which the content is cut off (`content_minimum`). While the
  room allows, a `Fill` track is held at that size and the others share the rest;
  when it does not, every track shrinks towards its minimum the way a GTK box
  does. The grid's own minimum leaves that size out. GTK4 still places each child inside its
  cell (margins, `halign` / `valign`).
- **`Group`**: A `GtkFrame`, whose child is an `AdwBin` holding the padding as its
  margins, so that moving the content elsewhere does not carry the padding with
  it. The padding's `start` and `end` are the start and end margins.
- **`SplitView`**: A `GtkPaned`. The panes' minimum sizes are held by a container
  wrapped around each pane, so they do not conflict with the `size_request` the app
  specifies with `Sizing`.
- **`AdaptivePanes`**: An `AdwNavigationSplitView`, whose sidebar page holds the
  list and whose content page holds the detail. libadwaita leaves collapsing to an
  `AdwBreakpoint`, which takes away the minimum size of the window (or
  `AdwBreakpointBin`) holding it, so naui compares the width after each paint and
  sets `collapsed` on the next main loop iteration. The sidebar's smallest and
  largest widths are both the list's width, in pixels (`sidebar-width-unit` is set
  where libadwaita 1.7 or later has it). The back button is a flat `GtkButton` with
  `go-previous-symbolic`, since `AdwNavigationSplitView` shows one only in an
  `AdwHeaderBar` inside the page. Going back by libadwaita's own means turns
  `show-content` off, which naui follows.
- **`PageStack`**: An `AdwNavigationView` whose first page holds the root and can
  never be popped. Each page slides in as an `AdwNavigationPage`, and Escape,
  Alt+←, the mouse's back button and a swipe go back, which naui follows through
  `popped`. For the same reason as `AdaptivePanes`, a row with a flat `GtkButton`
  (`go-previous-symbolic`, the view's `navigation.pop` action) and the title in the
  `heading` style sits above each page.
- **Wrapping content**: Since "the height is decided after the width", the
  containers naui wraps content in inherit `GtkSizeRequestMode` from the content.
  `GtkWidget`'s default is `GTK_SIZE_REQUEST_CONSTANT_SIZE`, and with that the
  parent asks for the height without giving a width, allocating only one unwrapped
  line's worth of space.
- **`Toolbar`**: Items are placed on the left side of the header bar, following
  GNOME conventions.
- **`MenuBar`**: A `GtkPopoverMenuBar`, placed below the header bar. GNOME
  recommends hamburger menus over menu bars, but naui offers the same API on every
  platform, so it uses the menu bar GTK4 provides as is. Items are represented
  by a `GMenu` model paired with `GSimpleAction`s (a check item is an action with a
  boolean state, and a submenu has a `submenu-action` that decides whether it
  opens), and shortcuts are registered as
  `GtkApplication` accelerators. There is one accelerator table for the whole app,
  so they are registered only while attached to a window and unregistered when
  removed with `clear_menu_bar`. Action namespaces are separate per menu bar, so
  several windows using the same shortcut do not overwrite each other.
- **`Label`**: `set_style` only applies libadwaita style classes (such as
  `.title-1`); the theme decides size and weight. By default (no wrapping),
  `PangoEllipsizeMode::End` is set. **Adding an ellipsis also lowers `GtkLabel`'s
  minimum width**, so putting it in a narrow container no longer pushes the whole
  container wider. `set_rich_text` writes Pango markup (`<b>`, `<span>`, `<a>`), with
  everything from the app escaped. Markup cannot name a theme color, so a run's role
  is resolved through a throwaway widget with the role's style class, and the markup
  is written again when `AdwStyleManager` reports a change.
- **`Toggle`**: `GtkSwitch` has no text, so the label is a `GtkLabel` placed beside
  it in a `GtkBox`.
- **`EditableComboBox`**: GTK4 has no editable combo box, so it is built from a
  `GtkEntry` and a `GtkMenuButton` that shows the options, placed in a `.linked`
  `GtkBox`. `GtkComboBoxText` with an entry and `GtkEntryCompletion` were deprecated
  in GTK 4.10 without a replacement.
- **`DatePicker`**: GTK4 has no single date-picking control, so it is built from a
  `GtkCalendar` in a `GtkMenuButton`'s popover and `GtkSpinButton`s for hours and
  minutes.
- **`TimePicker`**: GTK4 has no single time-picking control either, so
  `GtkSpinButton`s for hours and minutes are placed on either side of `:` (the same
  shape as the GNOME Clocks app). Spin buttons have no notion of a time range, so
  `set_range` is clamped by naui, and the clamped result is written back to the
  display.
- **`Calendar`**: A `GtkCalendar` itself, the same control `DatePicker` shows in its
  popover. It has no range, so `set_range` is enforced by naui: a day clicked
  outside it is moved back to the nearest end. The arrows in its header move the
  selection to the next month or year as well; GTK 4.24 reports that only with
  `next-month` / `prev-month` / `next-year` / `prev-year` (no `day-selected`), so
  naui listens to those too. `pick` selects the day with `gtk_calendar_select_day`.
- **`ColorPicker`**: A `GtkColorDialogButton`. Opacity is not handled, so
  `with-alpha` of the `GtkColorDialog` it opens is turned off.
- **`Popover`**: A `GtkPopover`. A GTK4 popover is a child of the widget it points
  at, so it is attached to the widget passed to `open` and detached again after it
  closes (one main loop iteration later, because detaching during `closed` collides
  with GTK's own cleanup). While attached, the widget is held by naui: a widget
  finalized first, for example when its window closes, would leave the popover
  pointing at freed memory. It is attached to the `SizeBin` wrapping the widget
  rather than to the native widget: a popover is laid out only when its parent
  calls `gtk_popover_present` from its `size_allocate`, which `GtkScrolledWindow`
  does not do (a popover on a `Scroll` collapsed to 0×0 once its content grew).
- **`Sheet`**: An `AdwDialog` holding an `AdwToolbarView`, laid out the way the
  GNOME guidelines describe: an `AdwHeaderBar` showing the title, with cancel at its
  start and the primary action (`.suggested-action`, the dialog's default widget)
  at its end, the secondary action beside it, and the content below with an 18 px
  margin. The header bar's close button is shown only when there is no cancel
  button. `follows-content-size` is on, so the dialog grows with its content, and
  the toolbar view asks for at least 320 px (`SHEET_MIN_WIDTH`). As with `Dialog`,
  the `AdwDialog` is built on each `open`; the content moves into the new one, and
  is let go once the old one has finished closing.
- **`List`**: A `GtkListBox` in a `GtkScrolledWindow`. Row clicks
  (`ListRow::on_activate`) are received through `GtkListBox`'s `row-activated`
  (`GtkListBoxRow`'s `activate` is the path for keyboard Enter / Space only). With
  `SelectionMode::Multiple`, single-click activation is turned off so that GTK4 reads
  the Ctrl / Shift attached to clicks. `GtkListBox` creates a row for everything it is
  given, so with many rows only the rows on screen go in, two `GtkBox`es outside it
  carry the height of the rest, and naui holds the selection.
  With `set_reorderable`, each row gets a `GtkDragSource` and the `GtkListBox` a
  `GtkDropTarget`, for a boxed type that exists only in the process (it names the
  list; the rows stay in it). `GtkListBox` has only `drag_highlight_row`, which frames
  a whole row and reads as dropping onto it, so the line between rows is an inset
  `box-shadow` in libadwaita's `@accent_bg_color`, added with a `GtkCssProvider`.
  `GtkListBox` does not scroll during a drag either, so naui moves the
  `GtkAdjustment` while the pointer is near an edge. The text and files of
  `set_row_drag` join the boxed type in a `GdkContentProvider` union.
- **`Table`**: Instead of `GtkColumnView` (which requires a `GtkListItemFactory` and
  a `GListModel`), it is built from `GtkListBox` rows laid out horizontally, with
  column widths aligned by a `GtkSizeGroup` per column. Sortable headers are `flat`
  `GtkButton`s, and the direction is shown by an arrow added to the header text.
  Columns are resized the way `GtkColumnView` does it, with a `GtkGestureDrag` on the
  header row (in the capture phase, so pressing an edge does not press a sortable
  header) and the `col-resize` cursor over the edges; the cells already built get the
  new width on the spot. The cells of a dragged column do not let their natural width
  decide it (as in a windowed table), so the column can be made narrower than its text.
- **`Tree`**: Instead of `GtkTreeExpander` (only for `GtkListView`), it is built
  from `GtkListBox` rows and disclosure buttons. Rows inside collapsed branches are
  not built, and naui keeps their selection; with `SelectionMode::Multiple`
  the `GtkListBox` selects with Ctrl / Shift as for `List` (its Shift ranges and
  Ctrl + A pick only visible rows, and a plain click or a Shift range unselects the
  invisible ones too). With many visible rows, only those on screen are in the
  `GtkListBox`, between two spacers as in `List`; naui then handles Page Up / Down,
  Home / End, Ctrl + A and Shift ranges itself, so they reach rows not built.
  Dragging works as for `List`; the indented line, the frame around the row that takes
  the items and expanding a branch after 0.7 s are naui's.
- **`Window` state**: On X11, the window manager sometimes does not restore a window
  with `unminimize` alone, so restoring from minimized also asks for it to be brought
  to the front with `present`. Minimizing requested before showing is applied after
  the first state arrives from the compositor. GTK4 keeps the size from before
  maximizing, full screen or tiling as the window's default size, so `placement`
  converts it back to the content size (subtracting the window's CSS frame measured
  in the normal state, which can differ while maximized).

- **`Toast`**: `AdwToast` on the window's `AdwToastOverlay`. The overlay keeps a
  queue per window but has no signal for "a waiting toast came up", so the order is
  kept by naui's `ToastQueue` (modelled on the overlay's: `High` comes up at once
  and puts the current one back at the front, but showing a waiting toast again
  does not move it forward), and only the toast whose
  turn it is is added. One action is `AdwToast`'s own button; it has room for only
  one, so two or more are laid out after the text in a custom title
  (`adw_toast_set_custom_title`) instead. The overlay always places toasts at the
  bottom center, so the position is ignored.
- **`Window::print`**: a `GtkPrintOperation` that lays the job out in `begin-print` and
  replays a page's commands onto its cairo context in `draw-page`. GTK goes through the
  print portal by itself: in a sandbox, and from GTK 4.18 wherever there is one. After a
  preview from its own dialog GTK 4.20 and later release the surface twice, which aborts
  the process, so naui adds the missing reference.

### Web construction

- **`Flow`**: A Flexbox row with `flex-wrap: wrap`, so the browser breaks the
  lines. The children are set up as in a horizontal `Stack` (`flex-grow` for
  `Fill` on the width, `align-self: stretch` for `Fill` on the height, which
  stretches to the line), `gap` holds both spacings and `justify-content` the
  alignment.
- **`Separator` / `Group`**: `<hr>` and `<fieldset>` + `<legend>`, so they are
  reported as a separator and as a group named by its heading. Only the browser's
  dated defaults (an inset double line, a grooved border, margins, and
  `min-inline-size: min-content`, which would keep a group from shrinking) are
  replaced, with a 1 px `GrayText` line like `SplitView`'s divider. A vertical
  `<hr>` gets `aria-orientation="vertical"`. The `<fieldset>` lays out its content
  as a one-cell CSS Grid, so the content fills the inside, and the `<legend>` is
  removed while the heading is empty so the border has no gap.

- **`Label`**: **`<span>` wraps by default**, so naui sets `white-space: nowrap` and
  `text-overflow: ellipsis` to match the other platforms' default (one line +
  ellipsis). To wrap, use `set_wrap(true)`. Browsers have no heading levels (type
  ramp), so only the sizes of `set_style` are matched to the other platforms
  by naui with relative CSS values (`em`). Because they are relative, they follow
  the base font size decided by the browser and the user. `set_rich_text` builds
  `<b>`, `<span style="color">` and `<a target="_blank">` inside the `<span>`, and a
  run without formatting is a bare text node.
- **`SplitView`**: HTML has no element that splits panes with a movable divider
  (`resize` only shows a grip in the element's corner), so naui assembles one. The
  divider is a `<div role="separator">`, and the cursor is left to `col-resize` /
  `row-resize` (naui's CSS does not draw a grip). Only a 1 px line at the boundary is
  visible, and the rest is a transparent grab area. The line color uses the system
  color `GrayText`. `ButtonBorder` and `CanvasText` become **the exact opposite of
  the background** in some browsers (white in dark mode, black in light mode), too
  strong for a separator, while `GrayText` falls between the background and text
  colors in either scheme. It has `tabindex="0"`, so it can also be moved with the
  keyboard (10 px per arrow key press).
- **`AdaptivePanes`**: HTML has no such element, and a CSS container query cannot
  tell the page which pane it shows, so naui watches the width with the same
  `ResizeObserver` as `Stack::set_breakpoint` and switches before the page is
  painted. The pane not shown gets `hidden` and `display: none`. Side by side, a
  1 px line in `GrayText` separates the panes (the same line as `SplitView`), and
  the back button is a `<button>` with an arrow (naui's `ToolbarIcon::Back`
  drawing) in front of its text, mirrored in a right-to-left layout.
- **`PageStack`**: HTML has no such element. The page takes the root's place, under
  a row with a back `<button>` and the title. The page's history (`pushState`)
  belongs to the app, which may route with it, so the browser's back button does
  not go back from a page.
- **`MenuBar`**: Browsers have no OS application menu, so it is assembled from
  elements with WAI-ARIA roles (`role="menubar"` / `"menu"` / `"menuitem"`). naui
  watches `keydown` on `document` to match shortcuts, and also adds the `Ctrl+S`
  label at the right edge of items. The subscription on `document` is held only
  while attached to a window. Check items are `role="menuitemcheckbox"` with a `✓`
  in front, and submenus are nested `role="menu"` boxes beside their heading,
  opening on click or hover; `PopupMenu` builds its items the same way.
- **`EditableComboBox`**: `<input list>` and `<datalist>`. naui builds neither the
  visuals nor the narrowing.
- **`DatePicker`**: Uses `datetime-local` so as not to bring in time zones.
- **`Calendar`**: Browsers have no always-visible calendar, so it is composed of
  DOM parts like `Pagination`: previous / next month `<button>`s around the month's
  name, and a `<table>` of day `<button>`s under the weekday names (six weeks, so
  the height does not change). naui draws nothing: the selected day's number is in
  `<mark>` and today's in `<b>`, shown in the browser's default styles, with
  `aria-pressed` and `aria-current="date"`; days outside the range are `disabled`.
  The names come from `Intl.DateTimeFormat` (Gregorian, in the app's language if it
  named one) and the first day of the week from `Intl.Locale`'s week information
  (Sunday where the browser has none). Only the selected day is a Tab stop; the
  arrow keys move the selection (swapped left and right in right-to-left text),
  Page Up / Page Down by a month. The month buttons only show another month.
- **`List`**: Using `ListItem::detail` or `ListRow` (rows of arbitrary content), having
  more than 200 rows, `set_row_builder`, `set_row_height` or `set_reorderable` (an
  `<option>` cannot be dragged) switches from `<select>` to
  an implementation using `<ul role="listbox">`, and `native_select` then returns
  `None`. With a few text-only rows it stays `<select size>`. The
  content model of `<option>` is text only and can hold neither elements nor line
  breaks, and a `<select>` creates every `<option>` it is given and has no place for
  spacers, so only the composed form can build just the rows on screen. **Having left
  `<select>`, naui adds selection, focus and keyboard operation (arrows, Home / End,
  Page Up / Down, Ctrl / ⌘ + A, Space, and typing to jump to a row) as it does for
  `Table`. With multiple selection, Ctrl / ⌘ with an arrow, Home or End moves only the
  current row, without changing the selection.** The current row is indicated with
  `aria-activedescendant` and the browser's focus ring, and pressing a row itself moves focus to the list
  (`<ul tabindex="0">`) so keyboard use can continue. Buttons and input fields
  placed inside rows own their events, so clicks and keys that reach them are not
  turned into list operations (so that Space on a check box does not turn into row
  selection). Frame and selection colors remain the browser's system colors
  (`Field` / `SelectedItem` / `Highlight` / `GrayText`). This form is the only way to
  show rows of arbitrary content, so both operating the row itself
  (`ListRow::on_activate`) and the controls inside it are kept, and either path
  works. With `set_reorderable`, selectable rows are `draggable`, the drag carries
  the list's id under a private `DataTransfer` type, and the line where the rows will
  land is an inset `box-shadow` in `Highlight`, since no DOM element marks a gap
  between rows. `set_row_drag` adds the text as `text/plain`.
- **`Table`**: `<table role="grid">`. `<table>` has no mechanism for selecting rows,
  so naui adds clicks (⌘ / Ctrl / Shift) and keyboard operation (arrows, Home / End,
  Space). Column widths are decided by `<col>` in a `<colgroup>` and
  `table-layout: fixed`. Sortable headers are `<button>`s inside `<th>`, and the
  direction is shown with `aria-sort` and an arrow.
- **`Tree`**: `<ul role="tree">` with `<li role="treeitem">` items, following
  WAI-ARIA's tree view pattern (↑ / ↓ move, → expands or moves to the first child,
  ← collapses or moves to the parent). Multiple selection sets
  `aria-multiselectable` and takes clicks with ⌘ / Ctrl / Shift, Shift + arrows,
  Ctrl + arrows with Space, and Ctrl + A, as the composed `List` does. The visible
  items are laid out flat, with their place told by `aria-level`, `aria-posinset` and
  `aria-setsize` rather than nested `role="group"`s, so that with many of them only the
  rows on screen are in the document, between two spacers as in `List`. Dragging uses
  `draggable` rows as in `List`; naui places the indented line, frames the row that
  takes the items, and expands a branch after 0.7 s.
- **`Dialog` and `Sheet`**: The same `<dialog>`; a sheet leaves the body text
  empty and has a minimum width of 320 px (`SHEET_MIN_WIDTH`, but no wider than the
  viewport allows). Enter in a text field (an `<input>` other than check boxes,
  radio buttons, sliders and the like) presses the default button, the primary one
  or else cancel, unless the button is disabled or a widget already handled the
  key. Enter and Esc that belong to an IME conversion are passed to the IME: those
  with `isComposing`, and those with `keyCode` 229, which is how Safari sends the
  Enter that confirms a conversion (the same check as `TextInput::on_submit`). A
  `<form>` would give the browser's implicit submission instead, but that
  presses the first submit button in the form, which would be a `<button>` in the
  content. The primary button carries `data-naui-role="primary"`, the same mark as
  `Button::set_role`.
- **`Dialog` and `PopupMenu`**: For Esc, **naui prevents the default action of
  `keydown` and closes them itself**, rather than relying on `<dialog>`'s `cancel`
  event. When the window is full screen, Safari first uses Esc to exit full screen
  unless the page prevents the default action, so closing a dialog would take two
  presses. Esc during composition (`isComposing`) is for cancelling input, so it is
  passed to the IME as is.
- **`Popover`**: A `<div popover="auto">` under `<body>`, shown with
  `showPopover()`; the top layer, light dismiss and the look (`Canvas` /
  `CanvasText` and a border) are the browser's. When the widget is inside a
  `<dialog>` or another popover, the popover moves into that element on opening: a
  modal dialog makes everything outside it inert, and the top layer does not
  change that, and the browser treats popovers as nested only when one is inside
  the other in the DOM (otherwise opening the inner one closes the outer). It goes
  back to `<body>` once closed (a closing popover moves the closed ones inside it
  out on `beforetoggle`), since WebKit stops rendering when a modal dialog or a
  popover holding an element with `position-try-fallbacks` closes. Hiding a window or
  dialog does not hide a popover in the top layer, so `Window::close` and the
  dialog's closing close the popovers opened from widgets inside them (notifying
  `on_close`, as a click outside does), and Esc in a dialog closes the topmost
  such popover before the dialog. It is placed with CSS anchor
  positioning: the widget gets an `anchor-name` unique to the popover (added to a
  comma-separated list, since several popovers can point at the same widget), and
  the popover gets `position-anchor`, `position-area` for the side and
  `position-try-fallbacks` (`flip-block` / `flip-inline`) for the opposite side.
  `inset: auto` replaces the user agent's `inset: 0; margin: auto`, so it lines up
  with the middle of the widget. These are set only when `CSS.supports` reports
  `position-area`; otherwise they would undo the centering and push the popover
  off screen. Newer parts such as `position-visibility` still
  differ between engines and are not used.
- **`Toast`**: Pages have no standard element for transient notifications, so a
  `<div role="status">` with `<button>`s is shown with `position: fixed` (the
  `Notification` API goes outside the page and is a different thing). The position
  is written with logical properties (`inset-block-*`, `inset-inline-*`), so the
  start and end sides swap in a right-to-left page; the center uses both inline
  insets and automatic margins. The queue is naui's (`ToastQueue`).
- **`Window::print`**: one `<svg>` per page is put in the document, with a style sheet
  that hides the pages on the screen and everything else on paper (`@media print`),
  and sets the paper with `@page`. A `<canvas>` would be printed as pixels. The
  document's title is the job's while it prints, since browsers print it and offer it
  as the file name. The print is over once `afterprint` was fired and `window.print()`
  returned, since Firefox fires the event as the dialog opens. The pages are removed when
  the user next presses something, since some browsers fire `afterprint` while still
  reading them.

## Main data types

- `WindowState` / `CloseResponse`: window state (normal, maximized, minimized, full screen) and the response to a close request
- `WindowPlacement`: a window's normal size, position and state, for saving and restoring it (with a one-line text form)
- `Sizing` / `Length` / `Track` / `GridCell`: layout and size
- `Key` / `KeyEvent` / `Modifiers` / `EventResponse`: key input notifications, and whether to pass the key on
- `NavItem`: navigation items
- `ListItem` / `ListRow` / `SelectionMode`: simple list items, rows of arbitrary content, single and multiple selection
- `TableColumn` / `TableRow` / `SortOrder`: table columns, rows and sort direction
- `TreeItem` / `TreeRow`: tree items of text and of arbitrary content (nesting, expansion, whether they can be chosen)
- `DateTime` / `DatePickerMode`: values of date and time (also the value of a calendar), and what a date picker lets the user pick
- `Time`: values of hours and minutes only (the values exchanged by time pickers)
- `NumberSpec`: lower bound, upper bound, step and decimal places of number input
- `Color`: colors as 8-bit sRGB (the values exchanged by color pickers)
- `FileFilter` / `FilePickerMode` / `FileEntry`: choosing and saving files
- `Fit` / `PlaybackState`: media display and playback state
- `Painter` / `Path` / `Point` / `Rect` / `PointerEvent` / `PointerButton`: drawing commands for drawing surfaces, their coordinates, and pointer and wheel notifications
- `PrintJob` / `PrintDocument` / `PaperSize` / `PageOrientation` / `PrintOutcome`: pages to print, the paper to start from, and how the print ended
- `PopupItem`: pop-up menu items
- `ToolbarItem` / `ToolbarIcon`: toolbar items and icons
- `MenuSpec` / `MenuItem` / `Shortcut`: menu bar headings, items and shortcuts (a `Shortcut` also goes to any widget and window with `on_shortcut`)
- `SidebarSection` / `SidebarItem`: sidebar groups (headings) and items (text, icons, a dimmer second line, and a context menu)
- `DialogButtons` / `DialogResponse`: dialog and sheet buttons and responses
- `ToastSpec` / `ToastPriority` / `ToastPosition`: toast text, action buttons, time until it disappears, how it takes its turn in the queue, and where it appears

`WeakWidget`, the weak reference used to touch a widget itself from inside its
notifications, is created with each widget's `downgrade()` (see
[the guide](../crates/naui/src/guide.md#removing-widgets-later)).

Detailed API documentation can be viewed by running the following command in the
repository.

```sh
cargo doc --open -p naui
```

## Access to native objects

When the common API is not enough, backend-specific objects can be obtained.
`backend()` on a naui type returns the backend type it wraps, so call its
`native_*` methods. The backend crates are exposed as `naui::macos` / `naui::ios` /
`naui::windows` / `naui::gtk` / `naui::web`.

```rust,ignore
// macOS
use naui::macos::Widget as _;
let view = button.backend().native_view();

// Web
use naui::web::Widget as _;
let element = button.backend().native_element();
```

This code depends on the target platform, so split it with `cfg` as needed.

The other way round, a native object made outside naui is placed among naui's
widgets with [`NativeHost`](https://docs.rs/naui/latest/naui/struct.NativeHost.html):
make one with `ui.native_host()` and put the object in through its backend
(`set_hosted_view` with an `NSView` on macOS or a `UIView` on iOS, `set_hosted_widget` with a
`GtkWidget` on Linux, `set_hosted_element` with a `UIElement` on Windows and an
`Element` on the Web). naui places and sizes it and reports its size, the display
scale and when it joins or leaves a window; drawing into it is left to the crate
that made it.

```rust,ignore
let host = ui.native_host()?;
#[cfg(target_os = "macos")]
host.backend().set_hosted_view(Some(&my_view));
host.on_resize(|size| {
    let (width, height) = size.physical_size();
    // resize what draws into the view
});
```
