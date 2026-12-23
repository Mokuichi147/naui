//! # naui-gtk
//!
//! naui's Linux backend. It creates **real GTK4 / libadwaita controls**
//! (`GtkApplicationWindow` / `GtkButton` / `GtkEntry` / `GtkScale` /
//! `GtkListBox` …) and relays GTK4 signals to Rust closures.
//!
//! Drawing, layout, IME, accessibility and following the OS theme are all done by
//! GTK4.
//!
//! ## Mapping
//!
//! | naui | GTK4 / libadwaita |
//! | --- | --- |
//! | `run` | `AdwApplication` + `connect_activate` (the UI is built in the callback) |
//! | `Window` | `AdwApplicationWindow` + `AdwToolbarView` + `AdwHeaderBar` |
//! | `Stack` | `GtkBox` |
//! | `Grid` | naui's own container (`NauiGrid`), laid out like `GtkGrid` but with weights |
//! | `Scroll` | `GtkScrolledWindow` |
//! | `Expander` | `GtkExpander` |
//! | `SplitView` | `GtkPaned` |
//! | `Spacer` | An empty `GtkBox` (`hexpand` / `vexpand`) |
//! | `Separator` | `GtkSeparator` |
//! | `Group` | `GtkFrame` (the content in an `AdwBin` holding the padding) |
//! | Size specification | `size_request` / `hexpand` / `halign` + the maximum of [`SizeBin`] |
//! | `Label` | `GtkLabel` |
//! | `Button` | `GtkButton` |
//! | `Checkbox` | `GtkCheckButton` |
//! | `Toggle` | A `GtkSwitch` and a `GtkLabel` side by side in a `GtkBox` |
//! | `ComboBox` | `GtkDropDown` + `GtkStringList` |
//! | `EditableComboBox` | `GtkEntry` + `GtkMenuButton` (a popover with a `GtkListBox`) |
//! | `RadioGroup` | Grouped `GtkCheckButton`s laid out in a `GtkBox` |
//! | `DatePicker` | A `GtkMenuButton` + `GtkCalendar` / `GtkSpinButton` combination |
//! | `TimePicker` | `GtkSpinButton`s for hours and minutes separated by `:` |
//! | `Calendar` | `GtkCalendar` |
//! | `ColorPicker` | `GtkColorDialogButton` + `GtkColorDialog` |
//! | `Canvas` | `GtkDrawingArea` (drawn with cairo + Pango) |
//! | `Window::print` | `GtkPrintOperation` (drawn with cairo + Pango) |
//! | `NativeHost` | `NauiNativeHost` (a widget subclass holding the hosted `GtkWidget`) |
//! | `TextInput` | `GtkEntry` |
//! | `TextArea` | A `GtkTextView` in a `GtkScrolledWindow` |
//! | `Slider` | `GtkScale` |
//! | `ProgressBar` | `GtkProgressBar` |
//! | `Spinner` | `AdwSpinner` (`GtkSpinner` with libadwaita older than 1.6) |
//! | `Tabs` | `GtkNotebook` |
//! | `Navbar` / `Dock` / `Menu` / `Pagination` | A row of `GtkToggleButton`s |
//! | `Breadcrumbs` | A `GtkLabel` with links (`<a href>`) + separators |
//! | `PopupMenu` | `GtkPopoverMenu` + `GMenu` + `GSimpleAction` |
//! | `Popover` | `GtkPopover` |
//! | `MenuBar` | `GtkPopoverMenuBar` + `GMenu` + `GSimpleAction` |
//! | `List` | A `GtkListBox` in a `GtkScrolledWindow` |
//! | `Link` | `GtkLinkButton` |
//! | `PageStack` | `AdwNavigationView` + a back `GtkButton` and the title above each page |
//! | `Image` | `GtkPicture` |
//! | `Video` | `GtkPicture` (showing a `GtkMediaFile`) + `GtkMediaControls` |
//! | `Audio` | `GtkMediaControls` + `GtkMediaFile` |
//! | `FilePicker` | `GtkButton` + `GtkFileDialog` |
//! | `Dialog` | `AdwAlertDialog` |
//! | `Sheet` | `AdwDialog` + `AdwHeaderBar` |
//! | `Toast` | `AdwToast` + `AdwToastOverlay` |
//!
//! ## Differences from other backends
//!
//! - **The `Video` playback bar can be shown and hidden**, because it is built from
//!   `GtkPicture` + `GtkMediaControls` rather than `GtkVideo`; fitting
//!   ([`Fit`](naui_core::Fit)) also works only in this form.
//! - GTK4 has no equivalent of [`Fit::None`](naui_core::Fit::None) (actual size),
//!   so it maps to `GTK_CONTENT_FIT_SCALE_DOWN`, which **does not scale up but does
//!   scale down**.
//! - **`Grid` is not a `GtkGrid`.** `GtkGrid` has no weights for
//!   [`Track::Fill`](naui_core::Track::Fill) (it splits leftover space evenly among
//!   the growing columns), so naui measures the children and places them itself
//!   (`crate::grid`). The native widget is a `gtk::Widget` named `NauiGrid` with
//!   the CSS name `grid`.
//! - `AdwStyleManager` holds the color theme for the whole app, so
//!   [`Window::set_theme`] also applies to the whole app.
//! - Unlike `GtkApplicationWindow`, `AdwApplicationWindow` **has no default title
//!   bar**, so an `AdwHeaderBar` is added by hand. It provides the minimize,
//!   maximize and close buttons (which side they are on follows the desktop's
//!   settings).
//! - **When unmuting, naui writes back the volume it holds.** When muted,
//!   `GtkMediaControls` moves the volume slider to 0 and writes that 0 back to the
//!   `GtkMediaStream`, but GTK4 does not restore the volume on unmute. Without this,
//!   there would be no sound even after unmuting.
//! - Which formats can be played depends on the plugins installed for GStreamer
//!   (because `GtkMediaFile` is built on GStreamer).
//! - With multiple selection in a `List`, **`GtkListBox`'s "activate on single
//!   click" is turned off** (`gtk_list_box_set_activate_on_single_click`). While it
//!   is on, `GtkListBox` ignores Ctrl / Shift on clicks and always falls back to
//!   "select only that row", so rows could be neither added nor removed.
//! - **Keyboard focus moving into a `List`, `Table` or `Tree` does not select a
//!   row.** `GtkListBoxRow` selects the row it is focused into (by Tab, or by the
//!   first focus a window gives on showing), so a list whose selection opens a
//!   detail would open its first row as soon as the window is shown. naui's rows
//!   only take focus, as on the other backends; clicks and arrow keys still select
//!   (see the `row` module).
//! - **`Tabs` lets the tab strip scroll** (`gtk_notebook_set_scrollable`). By
//!   default `GtkNotebook` reports "the width to lay out every tab side by side" as
//!   its minimum width, so as tabs are added the window can no longer be shrunk
//!   below it.
//! - **`DatePicker` does not close its calendar when a day is clicked.**
//!   `GtkCalendar` does not distinguish "clicked a day" from "moved to another
//!   month"; both arrive as `day-selected`, so closing on every click would make
//!   changing months impossible.
//! - `Checkbox` and `RadioGroup` **move the indicator to the center of the label's
//!   glyphs**. GTK4 places the indicator at the center of the line box (ascent +
//!   descent), but lines containing Japanese get a larger ascent, pushing the glyphs
//!   down so that only the indicator appears to float (see the `indicator` module
//!   for details).
//!
//! ## How small a window can be shrunk
//!
//! A GTK4 window **cannot be made smaller than the minimum size its content
//! reports**. So axes with [`Length::Fill`](naui_core::Length::Fill) report a
//! minimum of 0 from `measure`. `Fill` means "the parent decides the size", so the
//! content must not decide the window's minimum for its own sake (the same reason
//! the Web backend writes `min-width: 0`).
//!
//! To keep it from shrinking too far, use
//! [`Sizing::min_width`](naui_core::Sizing::min_width) and friends, which GTK4
//! applies again as a minimum through `gtk_widget_set_size_request`.
//!
//! GTK4 does not clip overflowing content by default, so shrinking would draw it
//! beyond the window. So two places are set to `GTK_OVERFLOW_HIDDEN`:
//!
//! - the window's content (`AdwToolbarView`)
//! - widgets with an axis set to `Fill`
//!
//! Having reported a minimum of 0, the proper thing is not to draw beyond the
//! allotted space, the same as pairing CSS's `min-width: 0` with
//! `overflow: hidden`.
//!
//! GTK4 signal handlers take `'static` closures, so the same `Rc<Inner>` +
//! held-closure pattern as macOS / Web works as is (there is no `Send + Sync`
//! constraint as on Windows). The only exception is passing values from other
//! threads, which go back to the main loop through `glib::idle_add_once`
//! (`crate::main_thread`).

#![cfg(all(
    unix,
    not(any(target_os = "macos", target_os = "ios", target_os = "android"))
))]
// glib のサブクラス化マクロだけが `unsafe impl` を必要とする (crate::bin, crate::row)。
#![deny(unsafe_code)]

mod adaptive_panes;
mod app_icon;
mod bin;
mod calendar;
mod callback;
mod canvas;
mod clipboard;
mod color_picker;
mod combo_box;
mod date_picker;
mod desktop_notifications;
mod dialog;
mod drag;
mod editable_combo_box;
mod expander;
mod file_drop;
mod file_picker;
mod file_saver;
mod flow;
mod focus;
mod grid;
mod group;
mod handover;
mod indicator;
mod interaction;
mod keys;
mod layout;
mod list;
mod main_thread;
mod media;
mod menu_bar;
mod native_host;
mod navigation;
mod number_input;
mod open;
mod page;
mod popover;
mod popup;
mod print;
mod radio_group;
mod row;
mod sheet;
mod sidebar;
mod split_view;
mod table;
mod time_picker;
mod toast;
mod toggle;
mod toolbar;
mod tree;
mod widgets;
mod window;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use naui_core::{
    DatePickerMode, Error, LayoutDirection, Orientation, Result, Settings, Tasks, Theme,
};

pub use adaptive_panes::AdaptivePanes;
pub use bin::SizeBin;
pub use calendar::Calendar;
pub use canvas::Canvas;
pub use clipboard::Clipboard;
pub use color_picker::ColorPicker;
pub use combo_box::ComboBox;
pub use date_picker::DatePicker;
pub use desktop_notifications::DesktopNotifications;
pub use dialog::Dialog;
pub use editable_combo_box::EditableComboBox;
pub use expander::Expander;
pub use file_picker::FilePicker;
pub use file_saver::FileSaver;
pub use flow::Flow;
pub use group::{Group, Separator};
pub use layout::{Grid, Scroll, Spacer};
pub use list::{List, ListRow};
pub use media::{Audio, Image, Video};
pub use menu_bar::MenuBar;
pub use native_host::{NativeHost, NativeHostWidget};
pub use navigation::{Breadcrumbs, Dock, Link, Menu, Navbar, Pagination, Tabs};
pub use number_input::NumberInput;
pub use page::{PageView, PushedPage};
pub use popover::Popover;
pub use popup::PopupMenu;
#[doc(hidden)]
pub use print::print_to_pdf_for_test;
pub use radio_group::RadioGroup;
pub use sheet::Sheet;
pub use sidebar::Sidebar;
pub use split_view::SplitView;
pub use table::{Table, TableCells};
pub use time_picker::TimePicker;
pub use toast::Toast;
pub use toggle::Toggle;
pub use toolbar::Toolbar;
pub use tree::{Tree, TreeRow};
pub use widgets::{
    Button, Checkbox, Label, PasswordInput, ProgressBar, SearchInput, Slider, Spinner, Stack,
    TextArea, TextInput, Widget,
};
pub use window::{WeakWindow, Window};

/// Applies a color theme to the whole app.
///
/// libadwaita has only one theme per app, so it cannot be held per window.
pub(crate) fn apply_theme(theme: Theme) {
    adw::StyleManager::default().set_color_scheme(match theme {
        Theme::System => adw::ColorScheme::Default,
        Theme::Light => adw::ColorScheme::ForceLight,
        Theme::Dark => adw::ColorScheme::ForceDark,
    });
}

/// The languages for naui's own strings, most preferred first.
///
/// Chosen the way gettext chooses GTK's own strings, so the two agree: `LANGUAGE`,
/// `LC_ALL`, `LC_MESSAGES` and `LANG` in that order, except that `LANGUAGE` is
/// ignored while the message locale is C.
fn preferred_languages() -> Vec<String> {
    // メッセージのロケールは LC_ALL・LC_MESSAGES・LANG のうち最初の空でないもの。
    let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .filter_map(|name| std::env::var(name).ok())
        .find(|value| !value.is_empty())
        .unwrap_or_default();
    languages_for_locale(&locale, glib::language_names().iter().map(|n| n.as_str()))
}

/// The value of `PANGO_LANGUAGE` with the app's language first: the tag, then the
/// languages already listed (`PANGO_LANGUAGE`, or else `LANGUAGE`), without
/// repeating the tag.
fn pango_languages(tag: &str, existing: Option<&str>) -> String {
    let mut languages = vec![tag.to_owned()];
    for language in existing
        .unwrap_or_default()
        .split([':', ';', ',', ' '])
        .filter(|language| !language.is_empty())
    {
        if !languages
            .iter()
            .any(|known| known.eq_ignore_ascii_case(language))
        {
            languages.push(language.to_owned());
        }
    }
    languages.join(":")
}

/// Whether the calling thread is the only one in the process, so that changing the
/// environment cannot race another thread reading it. False when it cannot be told.
fn is_single_threaded() -> bool {
    // Linux ではスレッドごとに /proc/self/task/<tid> がある。
    std::fs::read_dir("/proc/self/task").is_ok_and(|tasks| tasks.count() == 1)
}

/// `language_names` (glib's "ja_JP.UTF-8", "ja_JP", "ja", "C" and so on) unless
/// the message locale `locale` is C, in which case only "C".
fn languages_for_locale<'a>(
    locale: &str,
    language_names: impl Iterator<Item = &'a str>,
) -> Vec<String> {
    // glib は C ロケールでも LANGUAGE を読むが、gettext は読まずに翻訳しない。
    // "C.UTF-8" も gettext は C として扱う。
    let is_c = locale.is_empty() || locale == "POSIX" || locale.split('.').next() == Some("C");
    if is_c {
        vec!["C".to_string()]
    } else {
        language_names.map(str::to_string).collect()
    }
}

/// The entry point for creating widgets.
///
/// GTK4 can only create windows after the `GtkApplication` has started, so a `Ui`
/// is available only inside the [`run`] callback.
///
/// Like widget handles, **clones share the same contents**, so moving one into a
/// callback lets you create widgets later. It is main-thread only and not `Send`,
/// so it cannot be passed to other threads (use [`Tasks`] for that).
#[derive(Clone)]
pub struct Ui(Rc<UiInner>);

struct UiInner {
    app: adw::Application,
    theme: Cell<Theme>,
    /// Keeps windows alive after the callback finishes.
    windows: RefCell<Vec<Window>>,
    /// Dialogs are never appended anywhere, so they are held here.
    dialogs: RefCell<Vec<Dialog>>,
    /// Sheets are not part of the layout either, so they are held here.
    sheets: RefCell<Vec<Sheet>>,
    /// Popup menus are not part of the layout, so no parent holds them.
    popups: RefCell<Vec<PopupMenu>>,
    /// Popovers are not part of the layout either, so they are held here.
    popovers: RefCell<Vec<Popover>>,
    /// Toolbars are not part of the layout either, so they are held here.
    toolbars: RefCell<Vec<Toolbar>>,
    /// Menu bars are not part of the layout either, so they are held here.
    menu_bars: RefCell<Vec<MenuBar>>,
    /// Sidebars are not part of the layout either, so they are held here.
    sidebars: RefCell<Vec<Sidebar>>,
    /// Toasts are not part of the layout either, so they are held here.
    toasts: RefCell<Vec<Toast>>,
    /// The entry point for other threads and async work.
    tasks: Tasks,
    /// The preferred languages as BCP 47 tags. Decided at startup and never changes.
    languages: naui_core::PreferredLanguages,
    /// Files and URLs to open, and launches while running, on their way to the
    /// app's closures.
    open_requests: Rc<naui_core::OpenRequests>,
}

impl Ui {
    fn new(app: adw::Application, theme: Theme) -> Self {
        let languages = preferred_languages();
        naui_core::set_ui_languages(&languages);
        // 通知のクリックは app のアクションとして届く。
        desktop_notifications::install_action(&app);
        Self(Rc::new(UiInner {
            app,
            theme: Cell::new(theme),
            windows: RefCell::new(Vec::new()),
            dialogs: RefCell::new(Vec::new()),
            sheets: RefCell::new(Vec::new()),
            popups: RefCell::new(Vec::new()),
            popovers: RefCell::new(Vec::new()),
            toolbars: RefCell::new(Vec::new()),
            menu_bars: RefCell::new(Vec::new()),
            sidebars: RefCell::new(Vec::new()),
            toasts: RefCell::new(Vec::new()),
            tasks: Tasks::from_main_thread(std::sync::Arc::new(main_thread::Idle)),
            languages: naui_core::PreferredLanguages::new(
                naui_core::language_tags_from_locale_names(&languages),
            ),
            open_requests: Rc::default(),
        }))
    }

    /// The corresponding `GtkApplication`. Public as a backend-specific escape hatch.
    pub fn native_application(&self) -> adw::Application {
        self.0.app.clone()
    }

    /// Creates a window. The framework keeps a reference to it, so dropping the return
    /// value does not close it.
    ///
    /// `width` / `height` are the size of the content area (the same as
    /// [`Window::set_size`]), excluding the header bar and menu bar.
    pub fn window(&self, title: &str, width: f64, height: f64) -> Result<Window> {
        let window = Window::new(&self.0.app, title, width, height);
        self.0.windows.borrow_mut().push(window.clone());
        Ok(window)
    }

    pub fn stack(&self, orientation: Orientation) -> Result<Stack> {
        Ok(Stack::new(orientation))
    }

    /// A container that positions children by row and column.
    pub fn grid(&self) -> Result<Grid> {
        Ok(Grid::new())
    }

    /// A container that wraps its children onto new lines.
    pub fn flow(&self) -> Result<Flow> {
        Ok(Flow::new())
    }

    /// A container that scrolls when its contents overflow.
    pub fn scroll(&self) -> Result<Scroll> {
        Ok(Scroll::new())
    }

    /// A container whose contents are shown and hidden by clicking its heading. `text`
    /// is the heading text.
    pub fn expander(&self, text: &str) -> Result<Expander> {
        Ok(Expander::new(text))
    }

    /// A container that divides two panes with a movable divider.
    ///
    /// With `Horizontal`, the panes are side by side and the divider is vertical.
    pub fn split_view(&self, orientation: Orientation) -> Result<SplitView> {
        Ok(SplitView::new(orientation))
    }

    /// A list and its detail, side by side when wide and one at a time when narrow.
    pub fn adaptive_panes(&self) -> Result<AdaptivePanes> {
        Ok(AdaptivePanes::new())
    }

    /// Pages shown over a root, each going back to the one under it.
    pub fn page_view(&self) -> Result<PageView> {
        Ok(PageView::new())
    }

    /// A widget that is just empty space. It absorbs a stack's leftover space and
    /// pushes the others away.
    pub fn spacer(&self) -> Result<Spacer> {
        Ok(Spacer::new())
    }

    /// A thin line that divides controls. `Horizontal` is a horizontal line (for
    /// dividing a vertical stack), `Vertical` a vertical one.
    pub fn separator(&self, orientation: Orientation) -> Result<Separator> {
        Ok(Separator::new(orientation))
    }

    /// A frame with a heading around related controls. `text` is the heading; an empty
    /// string leaves only the frame.
    pub fn group(&self, text: &str) -> Result<Group> {
        Ok(Group::new(text))
    }

    pub fn label(&self, text: &str) -> Result<Label> {
        Ok(Label::new(text))
    }

    pub fn button(&self, text: &str) -> Result<Button> {
        Ok(Button::new(text))
    }

    pub fn checkbox(&self, label: &str) -> Result<Checkbox> {
        Ok(Checkbox::new(label))
    }

    /// An on/off switch. `label` is the text placed next to it.
    pub fn toggle(&self, label: &str) -> Result<Toggle> {
        Ok(Toggle::new(label))
    }

    /// A combo box that shows its options collapsed.
    pub fn combo_box(&self) -> Result<ComboBox> {
        Ok(ComboBox::new())
    }

    /// A combo box where the user can either choose from suggestions or type freely.
    pub fn editable_combo_box(&self) -> Result<EditableComboBox> {
        Ok(EditableComboBox::new())
    }

    /// A radio group that lays out options and lets the user choose exactly one.
    pub fn radio_group(&self) -> Result<RadioGroup> {
        Ok(RadioGroup::new())
    }

    /// A control for picking a date or time. `mode` decides what can be picked.
    pub fn date_picker(&self, mode: DatePickerMode) -> Result<DatePicker> {
        Ok(DatePicker::new(mode))
    }

    /// A month calendar that stays on screen and lets the user pick one day. The
    /// initial value is the current date and time.
    pub fn calendar(&self) -> Result<Calendar> {
        Ok(Calendar::new())
    }

    /// A control for picking only a time of day. The initial value is the current time.
    pub fn time_picker(&self) -> Result<TimePicker> {
        Ok(TimePicker::new())
    }

    /// A control for picking a color. The initial value is black.
    pub fn color_picker(&self) -> Result<ColorPicker> {
        Ok(ColorPicker::new())
    }

    /// A surface the app draws on itself. Set its size with `set_sizing`.
    pub fn canvas(&self) -> Result<Canvas> {
        Ok(Canvas::new())
    }

    /// An empty place for a `GtkWidget` made outside naui. Put the widget in with
    /// [`NativeHost::set_hosted_widget`].
    pub fn native_host(&self) -> Result<NativeHost> {
        Ok(NativeHost::new())
    }

    pub fn text_input(&self, text: &str) -> Result<TextInput> {
        Ok(TextInput::new(text))
    }

    /// A field whose input is masked. Backed by `GtkPasswordEntry`.
    pub fn password_input(&self) -> Result<PasswordInput> {
        Ok(PasswordInput::new())
    }

    /// A search field. Backed by `GtkSearchEntry`.
    pub fn search_input(&self) -> Result<SearchInput> {
        Ok(SearchInput::new())
    }

    /// A field for entering a number. `value` is the initial value.
    pub fn number_input(&self, value: f64) -> Result<NumberInput> {
        Ok(NumberInput::new(value))
    }

    /// A field for entering text that includes newlines. Set its height with
    /// `set_sizing`.
    pub fn text_area(&self, text: &str) -> Result<TextArea> {
        Ok(TextArea::new(text))
    }

    pub fn slider(&self, min: f64, max: f64) -> Result<Slider> {
        Ok(Slider::new(min, max))
    }

    pub fn progress_bar(&self) -> Result<ProgressBar> {
        Ok(ProgressBar::new())
    }

    /// A spinning indicator for work in progress. Spins from creation.
    pub fn spinner(&self) -> Result<Spinner> {
        Ok(Spinner::new())
    }

    /// An image. `source` is a file path or a URL.
    pub fn image(&self, source: &str) -> Result<Image> {
        Ok(Image::new(source))
    }

    /// Video. `source` is a file path or a URL.
    pub fn video(&self, source: &str) -> Result<Video> {
        Ok(Video::new(source))
    }

    /// Audio. `source` is a file path or a URL.
    pub fn audio(&self, source: &str) -> Result<Audio> {
        Ok(Audio::new(source))
    }

    /// Tabs. Holds each tab's content widget.
    pub fn tabs(&self) -> Result<Tabs> {
        Ok(Tabs::new())
    }

    /// Horizontal navigation placed at the top of the screen. `title` is the heading
    /// at the left end.
    pub fn navbar(&self, title: &str) -> Result<Navbar> {
        Ok(Navbar::new(title))
    }

    /// Horizontal navigation placed at the bottom of the screen (equal widths).
    pub fn dock(&self) -> Result<Dock> {
        Ok(Dock::new())
    }

    /// A vertical list of navigation items.
    pub fn menu(&self) -> Result<Menu> {
        Ok(Menu::new())
    }

    /// A toolbar attached to the top of the window.
    ///
    /// Attach it with [`Window::set_toolbar`]. The framework keeps a reference to it,
    /// so dropping the return value does not stop notifications.
    pub fn toolbar(&self) -> Result<Toolbar> {
        let toolbar = Toolbar::new();
        self.0.toolbars.borrow_mut().push(toolbar.clone());
        Ok(toolbar)
    }

    /// The OS's application menu, attached to the top of the window.
    ///
    /// Attach it with [`Window::set_menu_bar`]. The framework keeps a reference to it,
    /// so dropping the return value does not stop notifications.
    pub fn menu_bar(&self) -> Result<MenuBar> {
        let menu_bar = MenuBar::new(&self.0.app);
        self.0.menu_bars.borrow_mut().push(menu_bar.clone());
        Ok(menu_bar)
    }

    /// A sidebar attached to the left of the window.
    ///
    /// Attach it with [`Window::set_sidebar`]. The framework keeps a reference to it,
    /// so dropping the return value does not stop notifications.
    pub fn sidebar(&self) -> Result<Sidebar> {
        let sidebar = Sidebar::new();
        self.0.sidebars.borrow_mut().push(sidebar.clone());
        Ok(sidebar)
    }

    /// A list of selectable rows. It scrolls by itself.
    pub fn list(&self) -> Result<List> {
        Ok(List::new())
    }

    /// A table with column headings. It scrolls by itself.
    pub fn table(&self) -> Result<Table> {
        Ok(Table::new())
    }

    /// A list whose nested items can be expanded and collapsed. It scrolls by itself.
    pub fn tree(&self) -> Result<Tree> {
        Ok(Tree::new())
    }

    /// A popup (context) menu shown on right-click.
    ///
    /// The framework keeps a reference to it, so dropping the return value does not
    /// remove it from the widgets it is attached to.
    pub fn popup_menu(&self) -> Result<PopupMenu> {
        let popup = PopupMenu::new();
        self.0.popups.borrow_mut().push(popup.clone());
        Ok(popup)
    }

    /// A panel shown beside a widget. Backed by `GtkPopover`.
    ///
    /// The framework keeps a reference to it, so dropping the return value does not
    /// stop notifications.
    pub fn popover(&self) -> Result<Popover> {
        let popover = Popover::new();
        self.0.popovers.borrow_mut().push(popover.clone());
        Ok(popover)
    }

    /// Breadcrumbs.
    pub fn breadcrumbs(&self) -> Result<Breadcrumbs> {
        Ok(Breadcrumbs::new())
    }

    /// Pagination. `page_count` is the number of pages.
    pub fn pagination(&self, page_count: usize) -> Result<Pagination> {
        Ok(Pagination::new(page_count))
    }

    /// A link. If `href` is not empty, clicking it opens it with the default handler.
    pub fn link(&self, text: &str, href: &str) -> Result<Link> {
        Ok(Link::new(text, href))
    }

    /// A button for picking files or folders. Clicking it shows a `GtkFileDialog`.
    pub fn file_picker(&self, text: &str) -> Result<FilePicker> {
        Ok(FilePicker::new(text))
    }

    /// A button that lets the user save contents to a file. Clicking it shows the save
    /// mode of `GtkFileDialog`.
    pub fn file_saver(&self, text: &str) -> Result<FileSaver> {
        Ok(FileSaver::new(text))
    }

    /// A transient notification (toast). `message` is the string to show.
    ///
    /// The framework keeps a reference to it, so dropping the return value does not
    /// stop notifications.
    pub fn toast(&self, message: &str) -> Result<Toast> {
        let toast = Toast::new(&self.0.app, message);
        self.0.toasts.borrow_mut().push(toast.clone());
        Ok(toast)
    }

    /// A modal dialog. The framework keeps a reference to it.
    pub fn dialog(&self, title: &str) -> Result<Dialog> {
        let dialog = Dialog::new(&self.0.app, title);
        self.0.dialogs.borrow_mut().push(dialog.clone());
        Ok(dialog)
    }

    /// A modal dialog holding any widget as its content. `title` is the heading.
    /// Backed by `AdwDialog`.
    ///
    /// The framework keeps a reference to it, so dropping the return value does not
    /// stop notifications.
    pub fn sheet(&self, title: &str) -> Result<Sheet> {
        let sheet = Sheet::new(&self.0.app, title);
        self.0.sheets.borrow_mut().push(sheet.clone());
        Ok(sheet)
    }

    /// Switches the color theme.
    pub fn set_theme(&self, theme: Theme) -> Result<()> {
        self.0.theme.set(theme);
        apply_theme(theme);
        Ok(())
    }

    pub fn theme(&self) -> Theme {
        self.0.theme.get()
    }

    /// Which way the app's layout runs: GTK's default direction, which follows the
    /// locale (the translation of GTK's own strings) unless the app named one.
    pub fn layout_direction(&self) -> LayoutDirection {
        if gtk::Widget::default_direction() == gtk::TextDirection::Rtl {
            LayoutDirection::Rtl
        } else {
            LayoutDirection::Ltr
        }
    }

    /// The preferred languages as BCP 47 tags, most preferred first (`"ja-JP"`,
    /// `"en-US"` and so on). The basis for choosing which translation to show.
    ///
    /// Read the way gettext chooses GTK's own strings (`g_get_language_names`): the
    /// `LANGUAGE`, `LC_ALL`, `LC_MESSAGES` and `LANG` environment variables, with
    /// `LANGUAGE` ignored under the C locale. `ja_JP.UTF-8` becomes `ja-JP`, a script
    /// modifier becomes the script subtag (`sr_RS.UTF-8@latin` becomes `sr-Latn-RS`),
    /// and the C locale, which names no language, gives an empty list.
    pub fn preferred_languages(&self) -> Vec<String> {
        self.0.languages.get()
    }

    /// Called with the new list when the preferred languages change. Setting it again
    /// replaces the previous closure.
    ///
    /// Linux decides the languages from environment variables when the app starts,
    /// and there is no notification of a change, so it is never called. It exists so
    /// apps can be written the same way on every platform.
    pub fn on_preferred_languages_change(&self, f: impl FnMut(&[String]) + 'static) {
        self.0.languages.on_change(f);
    }

    /// Called with the files and URLs the app is asked to open: those on the
    /// command line (a `.desktop` file's `Exec=app %U` puts them there), and those
    /// of a later launch while the app runs, which naui hands to the running
    /// process over the session bus as they were given (and those of a launcher
    /// using D-Bus activation, which arrive as `GApplication`'s `open` signal).
    /// Setting it again replaces the previous closure.
    ///
    /// Those given at launch wait until this is set, and are passed on the next
    /// turn of the main loop. Before a later launch's files arrive, the most
    /// recently focused window is brought to the front.
    pub fn on_open(&self, f: impl FnMut(&[naui_core::OpenTarget]) + 'static) {
        if self.0.open_requests.on_open(f) {
            let requests = self.0.open_requests.clone();
            self.0
                .tasks
                .spawn(async move { requests.deliver_pending() });
        }
    }

    /// Called when the app is launched again while it runs with nothing to open
    /// (another `activate` of the `GApplication`). Setting it again replaces the
    /// previous closure.
    ///
    /// The most recently focused window has already been brought to the front.
    pub fn on_reopen(&self, f: impl FnMut() + 'static) {
        self.0.open_requests.on_reopen(f);
    }

    /// Hands URIs to the app as the `open` signal of a launcher using D-Bus
    /// activation would (as `GFile`s).
    /// **For tests.**
    #[doc(hidden)]
    pub fn open_uris_for_test(&self, uris: &[&str]) {
        let files: Vec<_> = uris.iter().map(|uri| gio::File::for_uri(uri)).collect();
        open::launched_again(self, open::targets_from_files(&files));
    }

    /// Launches the app again without files, as another `activate` would.
    /// **For tests.**
    #[doc(hidden)]
    pub fn reopen_for_test(&self) {
        open::launched_again(self, Vec::new());
    }

    /// The entry point for updating the screen from other threads or async code.
    ///
    /// The returned [`Tasks`] can be cloned and moved into callbacks.
    pub fn tasks(&self) -> Tasks {
        self.0.tasks.clone()
    }

    /// The clipboard. Text and images can be read and written.
    pub fn clipboard(&self) -> Clipboard {
        Clipboard
    }

    /// Notifications shown by the desktop, in its notification list
    /// (`GNotification`). Not the in-window [`Toast`] (`AdwToast`).
    pub fn desktop_notifications(&self) -> DesktopNotifications {
        DesktopNotifications::new(self.0.app.clone().upcast(), self.0.tasks.clone())
    }

    /// Opens a URL with the default app (the browser for `https:`, mail for
    /// `mailto:`).
    ///
    /// Opening is left to the OS, so this returns right away. Returns `Err` when the
    /// string cannot be read as a URL or there is nothing to open it with. Failures
    /// that happen in whatever opens it are not reported.
    ///
    /// GTK4 opens it asynchronously (`GtkUriLauncher`), so what this returns is only
    /// whether it could be read as a URL.
    pub fn open_url(&self, url: &str) -> Result<()> {
        self.check_url(url)?;
        let parent = self.0.app.active_window();
        gtk::UriLauncher::new(url).launch(parent.as_ref(), None::<&gtk::gio::Cancellable>, |_| {});
        Ok(())
    }

    /// Reads `url` as [`open_url`](Self::open_url) does (`g_uri_parse`), without
    /// opening it. `Err` when it cannot be read as a URL.
    #[doc(hidden)]
    pub fn check_url(&self, url: &str) -> Result<()> {
        if gtk::glib::Uri::parse(url, gtk::glib::UriFlags::NONE).is_err() {
            return Err(Error::new(
                "open the URL",
                format!("not a valid URL: {url}"),
            ));
        }
        Ok(())
    }

    /// Quits the app.
    pub fn quit(&self) {
        self.0.app.quit();
    }
}

thread_local! {
    /// The `GtkApplication` reused by [`run_for_test`].
    static TEST_APP: RefCell<Option<adw::Application>> = const { RefCell::new(None) };
}

thread_local! {
    /// Keeps the `Ui` alive even after the `run` callback finishes.
    ///
    /// Widget closures refer to handles held by the `Ui` (dialogs, popups), so it
    /// cannot be dropped at the end of the callback.
    static KEEP_ALIVE: RefCell<Vec<Ui>> = const { RefCell::new(Vec::new()) };
}

/// Creates only a `Ui` without running the main loop. **For automated tests only.**
///
/// GTK4 widgets cannot be created before `gtk_init`, so only initialization and
/// registration of the `GtkApplication` are done, and `build` is called directly.
#[doc(hidden)]
pub fn run_for_test<F>(build: F) -> Result<()>
where
    F: FnOnce(&Ui) -> Result<()>,
{
    if !gtk::is_initialized() {
        adw::init().map_err(|e| Error::new("start for testing", e.to_string()))?;
        // メインループを回さないのでフレームクロックが進まない。`GtkSwitch` の
        // ような、切り替えをアニメーションで見せるウィジェットは、アニメーション
        // が入ったままだと値が変わらないままになる。デスクトップの設定に
        // 左右されないよう、テストの間だけ切っておく。
        if let Some(settings) = gtk::Settings::default() {
            settings.set_gtk_enable_animations(false);
        }
    }
    // `GtkApplication` は 1 プロセスに 1 つ。登録は同じオブジェクトパスを
    // 使うので、ケースごとに作り直すと 2 回目の登録で失敗する。
    let app = TEST_APP.with(|slot| -> Result<adw::Application> {
        if let Some(app) = slot.borrow().as_ref() {
            return Ok(app.clone());
        }
        let app = adw::Application::builder()
            .application_id("org.naui.test")
            // 既存プロセスへ起動要求が転送されないようにする。
            .flags(gio::ApplicationFlags::NON_UNIQUE)
            .build();
        app.register(gio::Cancellable::NONE)
            .map_err(|e| Error::new("start for testing", e.to_string()))?;
        *slot.borrow_mut() = Some(app.clone());
        Ok(app)
    })?;
    let ui = Ui::new(app, Theme::System);
    build(&ui)
}

/// Creates a `Ui` as [`run_for_test`] does, runs the future `start` returns on the
/// main loop until it finishes, and returns. **For `naui::testing` only.**
///
/// It iterates the default `GMainContext` itself instead of running the
/// `GtkApplication`, which would register the app with the session bus.
#[doc(hidden)]
pub fn run_until_done_for_test<F, Fut>(start: F) -> Result<()>
where
    F: FnOnce(&Ui) -> Fut,
    Fut: std::future::Future<Output = ()> + 'static,
{
    run_for_test(|ui| {
        let task = ui.tasks().spawn(start(ui));
        let context = glib::MainContext::default();
        while !task.is_finished() {
            context.iteration(true);
        }
        Ok(())
    })
}

/// Gives the whole app a layout direction (`gtk_widget_set_default_direction`).
/// `None` leaves GTK's own choice, which follows the locale.
///
/// Every widget whose direction is unset follows the default, and GTK tells them
/// when it changes. Public for tests.
#[doc(hidden)]
pub fn apply_layout_direction(direction: Option<LayoutDirection>) {
    let Some(direction) = direction else {
        return;
    };
    gtk::Widget::set_default_direction(if direction.is_rtl() {
        gtk::TextDirection::Rtl
    } else {
        gtk::TextDirection::Ltr
    });
}

/// Gives `icon` to the windows made from now on, as [`run`] does with
/// `Settings::icon`, and returns the sizes they get. **For automated tests only.**
#[doc(hidden)]
pub fn apply_icon_for_test(icon: Option<&naui_core::AppIcon>) -> Vec<i32> {
    app_icon::set(icon)
}

/// Starts the app and builds the UI inside `build`.
///
/// `build` is called exactly once, inside the `GtkApplication`'s `activate`. This
/// function does not return until every window has closed.
pub fn run<F>(settings: Settings, build: F) -> Result<()>
where
    F: FnOnce(&Ui) -> Result<()> + 'static,
{
    // GTK4 のアプリ ID は書き方が決まっている。不正なまま渡すと GLib が
    // 落ちるので、ここで弾いて naui のエラーとして返す。
    if !gio::Application::id_is_valid(&settings.app_id) {
        return Err(Error::new(
            "start the app on Linux",
            format!(
                "GTK4 does not accept the app ID `{}`. \
                 Give `Settings::app_id` in reverse-domain form (e.g. com.example.myapp)",
                settings.app_id
            ),
        ));
    }

    naui_core::set_app_language(settings.language.as_deref());
    if let Some(tag) = settings.language.as_deref() {
        // Pango は、文字の言語が書体から決まらないとき (漢字など) に、優先言語の
        // 字形を選ぶ。優先言語は PANGO_LANGUAGE (無ければ LANGUAGE) を最初に
        // 使うときに一度だけ読むので、GTK を始める前に入れておく。
        // 環境変数の書き換えは、C の getenv を呼ぶ他のスレッドと競合すると未定義
        // 動作になる (Rust 2024 で set_var が unsafe になった理由)。他のスレッドが
        // 無いと確かめられたときだけ書き換える。ここから set_var までに新しい
        // スレッドを作る者はいないので、確かめた結果は書き換えの時点でも正しい。
        if is_single_threaded() {
            let existing = std::env::var("PANGO_LANGUAGE")
                .or_else(|_| std::env::var("LANGUAGE"))
                .ok();
            std::env::set_var("PANGO_LANGUAGE", pango_languages(tag, existing.as_deref()));
        }
    }

    // 開くファイルはコマンドラインから naui が読み、後の起動からはアクションで、
    // D-Bus の起動からは `open` シグナルで受ける。
    // 単一インスタンスにしないときは、セッションバスの名前を取らない。
    let mut flags = gio::ApplicationFlags::HANDLES_OPEN;
    if !settings.single_instance {
        flags |= gio::ApplicationFlags::NON_UNIQUE;
    }
    let app = adw::Application::builder()
        .application_id(&settings.app_id)
        .flags(flags)
        .build();
    let targets = settings.launch_targets();
    // D-Bus の起動 (`.desktop` の `DBusActivatable=true`) は、この引数を付けて
    // 起動し、開くものは後から D-Bus で渡す。そのときは自分では activate しない。
    let service = std::env::args_os()
        .skip(1)
        .any(|arg| arg == "--gapplication-service");
    // 先に登録して、同じアプリ ID のプロセスがすでに動いているかを確かめる。
    // セッションバスが無ければ GApplication は単一インスタンスでない扱いで続く。
    app.register(gio::Cancellable::NONE).map_err(|e| {
        Error::new(
            "start the app on Linux",
            format!("could not register the app: {e}"),
        )
    })?;
    if app.is_remote() {
        // 動いているほうへ起動を渡して終わる。build は呼ばない。
        open::hand_over(&app, &targets);
        // 後片付けをしない。g_application_run を通らずに登録した GtkApplication
        // は、手放すと「D-Bus から登録を外していない」と警告を出す。このあと
        // プロセスは終わるので、手放さずに置いておく。
        std::mem::forget(app);
        return Ok(());
    }

    let theme = settings.theme;
    let icon = settings.icon.clone();
    let direction = settings.resolved_layout_direction();
    naui_core::set_app_layout_direction(direction);
    let failure: Rc<RefCell<Option<Error>>> = Rc::new(RefCell::new(None));
    // 最初の activate か open で UI を組み立てる。D-Bus の起動では open が
    // activate より先に (activate 無しで) 来ることがあるので、両方から呼ぶ。
    // 2 回目からは組み立て済みの Ui を返す。組み立てたばかりなら true を添える。
    type Start = Rc<dyn Fn(&adw::Application) -> Option<(Ui, bool)>>;
    let start: Start = {
        let failure = failure.clone();
        let build = RefCell::new(Some(build));
        let built: RefCell<Option<Ui>> = RefCell::new(None);
        let targets = RefCell::new(targets);
        Rc::new(move |app: &adw::Application| {
            if let Some(ui) = built.borrow().as_ref() {
                return Some((ui.clone(), false));
            }
            // 組み立てに失敗した後は、何もしない。
            let build = build.borrow_mut().take()?;
            apply_theme(theme);
            apply_layout_direction(direction);
            if let Some(icon) = &icon {
                app_icon::apply(app, icon);
            }
            let ui = Ui::new(app.clone(), theme);
            // コマンドラインのファイルは、アプリが on_open を置くまで待たせる。
            ui.0.open_requests.open(targets.take());
            match build(&ui) {
                Ok(()) => {
                    KEEP_ALIVE.with(|slot| slot.borrow_mut().push(ui.clone()));
                    *built.borrow_mut() = Some(ui.clone());
                    Some((ui, true))
                }
                Err(error) => {
                    *failure.borrow_mut() = Some(error);
                    app.quit();
                    None
                }
            }
        })
    };
    {
        let start = start.clone();
        app.connect_activate(move |app| {
            if let Some((ui, false)) = start(app) {
                // 動いている間にもう一度起動された (開くもの無し)。
                open::launched_again(&ui, Vec::new());
            }
        });
    }
    // 開くものが届いた。最初の起動の分は on_open を置くまで待たせ、
    // 動いている間の起動の分は窓を前へ出してから渡す。
    type Opened = Rc<dyn Fn(&adw::Application, Vec<naui_core::OpenTarget>)>;
    let opened: Opened = Rc::new(move |app, targets| {
        let Some((ui, first)) = start(app) else {
            return;
        };
        if first {
            ui.0.open_requests.open(targets);
        } else {
            open::launched_again(&ui, targets);
        }
    });
    {
        // 後の起動は、渡されたとおりの文字列をこのアクションで送ってくる。
        let opened = opened.clone();
        let weak = app.downgrade();
        let action =
            gio::SimpleAction::new(open::HAND_OVER_ACTION, Some(&open::targets_variant_type()));
        action.connect_activate(move |_, parameter| {
            let (Some(app), Some(targets)) = (
                weak.upgrade(),
                parameter.and_then(open::targets_from_variant),
            ) else {
                return;
            };
            opened(&app, targets);
        });
        app.add_action(&action);
    }
    // D-Bus の起動では、ランチャーが GFile で送ってくる。
    app.connect_open(move |app, files, _hint| opened(app, open::targets_from_files(files)));

    // コマンドラインは naui が読んだので、GTK4 へは渡さない (GApplication の
    // オプションの解釈が `--help` を取り、知らないオプションを拒むため)。
    // D-Bus の起動のときだけ、そのことを伝える。
    let code = if service {
        app.run_with_args(&["naui", "--gapplication-service"])
    } else {
        app.run_with_args::<&str>(&[])
    };
    // メインループが終わった後は、投函しても誰も取り出さない。
    // 送信側へ失敗を返せるようにし、受信クロージャと future を解放する。
    KEEP_ALIVE.with(|slot| {
        let alive = std::mem::take(&mut *slot.borrow_mut());
        for ui in &alive {
            ui.0.tasks.shutdown();
        }
    });

    if let Some(error) = failure.borrow_mut().take() {
        return Err(error);
    }
    if code != glib::ExitCode::SUCCESS {
        return Err(Error::new(
            "start the app on Linux",
            format!("GtkApplication exited with {code:?}"),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pango_languages_put_the_app_language_first() {
        assert_eq!(pango_languages("ja", None), "ja");
        assert_eq!(pango_languages("ja", Some("en_US:de")), "ja:en_US:de");
        // 既にあれば重ねない。
        assert_eq!(pango_languages("ja", Some("en:JA")), "ja:en");
        assert_eq!(pango_languages("zh-Hant", Some("")), "zh-Hant");
    }

    #[test]
    fn other_threads_are_seen() {
        // テストはハーネスが別スレッドで走らせるうえ、ここでも 1 本足す。
        let (done, wait) = std::sync::mpsc::channel::<()>();
        let other = std::thread::spawn(move || wait.recv());
        assert!(!is_single_threaded());
        drop(done);
        let _ = other.join();
    }

    #[test]
    fn c_locale_ignores_language() {
        // LANGUAGE=ja LANG=C のとき glib は ["ja", "C"] を返す。
        for locale in ["C", "C.UTF-8", "C.utf8", "POSIX", ""] {
            assert_eq!(
                languages_for_locale(locale, ["ja", "C"].into_iter()),
                ["C"],
                "{locale:?}"
            );
        }
    }

    #[test]
    fn other_locales_keep_glibs_order() {
        assert_eq!(
            languages_for_locale("en_US.UTF-8", ["fr", "ja", "C"].into_iter()),
            ["fr", "ja", "C"],
            "LANGUAGE があればロケールより先"
        );
        assert_eq!(
            languages_for_locale(
                "ja_JP.UTF-8",
                ["ja_JP.UTF-8", "ja_JP", "ja", "C"].into_iter()
            ),
            ["ja_JP.UTF-8", "ja_JP", "ja", "C"]
        );
    }
}
