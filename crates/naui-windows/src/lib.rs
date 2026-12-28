//! # naui-windows
//!
//! naui's Windows backend. It creates **real WinUI 3 (Fluent 2) controls**
//! (`Microsoft.UI.Xaml.Controls.Button` and so on).
//!
//! WinUI 3 is part of the **Windows App SDK**, not the Windows SDK, so there are
//! these constraints:
//! - the Windows App SDK runtime is required at run time
//! - controls can only be created after `Application::Start`
//!
//! Because of the latter, naui's public API takes the form "build the UI inside a
//! callback".
//!
//! ## Requirements
//!
//! The Windows App SDK runtime 1.3 or later is required. At startup it adds the
//! dependency on the framework package, but instead of pinning a version it tries
//! from 2.x down to 1.3, newest first, and uses **the first one it can attach**. The
//! line shipped with the OS (`Microsoft.WindowsAppRuntime.CBS*`) is also a
//! candidate.
//!
//! The minimum is 1.3 because `MicaBackdrop` and `Window.SystemBackdrop`, used for
//! the window background, were introduced there.
//!
//! Enabling the `self-contained` feature lets the runtime be bundled next to the
//! exe. In that case only the bundled files are used, and no framework package is
//! looked for. It is an error if the bundled files are not next to the exe.
//!
//! ## Display scale (DPI)
//!
//! Before creating the first window, [`run`] makes the process **Per-Monitor V2**
//! DPI aware. If the app's manifest chooses a `dpiAwareness`, that one wins (the OS
//! turns naui's request down and nothing changes).

#![cfg(target_os = "windows")]

mod activation;
mod activity;
mod adaptive_panes;
mod app;
mod app_icon;
#[doc(hidden)]
pub mod automation;
mod calendar;
mod canvas;
mod clipboard;
mod color_picker;
mod combo_box;
mod date_picker;
mod desktop_notifications;
mod dialog;
mod direction;
mod drag;
mod editable_combo_box;
mod expander;
mod file_drop;
mod file_picker;
mod file_saver;
mod flow;
mod focus;
mod focus_return;
mod focus_reveal;
mod group;
mod interaction;
mod keys;
mod languages;
mod layout;
mod list;
mod main_thread;
mod media;
mod menu_bar;
mod native_host;
mod navigation;
mod number_input;
mod page;
mod popover;
mod popup;
mod print;
mod radio_group;
mod sdk;
mod search_input;
mod sheet;
mod sidebar;
mod split_view;
mod table;
mod time_picker;
mod toast;
mod toggle;
mod toolbar;
mod tree;
mod ui_thread;
mod widgets;
mod window;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use naui_core::{
    DatePickerMode, Error, LayoutDirection, Orientation, Result, Settings, Tasks, Theme,
};

pub use adaptive_panes::AdaptivePanes;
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
#[doc(hidden)]
pub use languages::override_preferred_languages_for_test;
pub use layout::{Grid, Scroll, Spacer};
pub use list::{List, ListRow};
pub use media::{Audio, Image, Video};
pub use menu_bar::{MenuBar, MenuEntry};
pub use native_host::NativeHost;
pub use navigation::{Breadcrumbs, Dock, Link, Menu, Navbar, Pagination, Tabs};
pub use number_input::NumberInput;
pub use page::{PageView, PushedPage};
pub use popover::Popover;
pub use popup::PopupMenu;
#[doc(hidden)]
pub use print::{draw_print_for_test, DrawnPage};
pub use radio_group::RadioGroup;
pub use search_input::SearchInput;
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
    Button, Checkbox, Label, PasswordInput, ProgressBar, Slider, Spinner, Stack, TextArea,
    TextInput, Widget,
};
pub use window::{WeakWindow, Window};

pub(crate) fn to_error(context: &'static str, e: windows_core::Error) -> Error {
    Error::new(context, e.message())
}

/// A container that remembers a single callback. The same role as the alias of the
/// same name in `naui_core`, making the nesting of `Option<Box<dyn FnMut(..)>>` one
/// level shallower.
pub(crate) type Slot<F> = Option<Box<F>>;

/// The entry point for creating widgets.
///
/// Like widget handles, **clones share the same contents**, so moving one into a
/// callback lets you create widgets later. It is UI-thread only and not `Send`, so
/// it cannot be passed to other threads (use [`Tasks`] for that).
#[derive(Clone)]
pub struct Ui(Rc<UiInner>);

struct UiInner {
    theme: Cell<Theme>,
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
    shutdown: &'static ui_thread::UiThreadCell<Option<Ui>>,
    /// The user's preferred UI languages, followed through `languages::watch`.
    languages: naui_core::PreferredLanguages,
    /// Files and URLs to open, and launches while running, on their way to the
    /// app's closures.
    open_requests: Rc<naui_core::OpenRequests>,
}

impl Ui {
    fn new(theme: Theme, shutdown: &'static ui_thread::UiThreadCell<Option<Ui>>) -> Self {
        naui_core::set_ui_languages(languages::display_languages());
        let this = Self(Rc::new(UiInner {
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
            // `Ui::new` は OnLaunched (UI スレッド) から呼ばれる。
            tasks: Tasks::from_main_thread(std::sync::Arc::new(
                main_thread::Dispatcher::for_current_thread(),
            )),
            shutdown,
            languages: naui_core::PreferredLanguages::new(languages::preferred_languages()),
            open_requests: Rc::default(),
        }));
        languages::watch(&this.0);
        this
    }

    /// Creates a window.
    ///
    /// `width` / `height` are the size of the content area (the same as
    /// [`Window::set_size`]), excluding the title bar, menu bar and window frame.
    pub fn window(&self, title: &str, width: f64, height: f64) -> Result<Window> {
        let w = Window::new(
            title,
            width,
            height,
            self.0.theme.get(),
            self.0.tasks.clone(),
        )?;
        w.install_closing_handler(self.0.shutdown);
        if let Some(hwnd) = w.hwnd() {
            languages::watch_window(hwnd);
            w.watch_activity(hwnd);
        }
        self.0.windows.borrow_mut().push(w.clone());
        Ok(w)
    }

    fn clear_windows_for_shutdown(&self) {
        for window in self.0.windows.borrow().iter() {
            window.clear_content_for_shutdown();
        }
        release_widget_handlers();
        canvas::release_devices();
    }

    pub fn stack(&self, orientation: Orientation) -> Result<Stack> {
        Stack::new(orientation)
    }

    /// A container that positions children by row and column.
    pub fn grid(&self) -> Result<Grid> {
        Grid::new()
    }

    /// A container that wraps its children onto new lines.
    pub fn flow(&self) -> Result<Flow> {
        Flow::new()
    }

    /// A container that scrolls when its contents overflow.
    pub fn scroll(&self) -> Result<Scroll> {
        Scroll::new()
    }

    /// A container whose contents are shown and hidden by clicking its heading. `text`
    /// is the heading text.
    pub fn expander(&self, text: &str) -> Result<Expander> {
        Expander::new(text)
    }

    /// A container that divides two panes with a movable divider.
    ///
    /// With `Horizontal`, the panes are side by side and the divider is vertical.
    pub fn split_view(&self, orientation: Orientation) -> Result<SplitView> {
        SplitView::new(orientation)
    }

    /// A list and its detail, side by side when wide and one at a time when narrow.
    pub fn adaptive_panes(&self) -> Result<AdaptivePanes> {
        AdaptivePanes::new()
    }

    /// Pages shown over a root, each going back to the one under it.
    pub fn page_view(&self) -> Result<PageView> {
        PageView::new()
    }

    /// A widget that is just empty space. Use it together with a `Grid`'s
    /// `Track::Fill`.
    pub fn spacer(&self) -> Result<Spacer> {
        Spacer::new()
    }

    /// A thin line that divides controls. `Horizontal` is a horizontal line (for
    /// dividing a vertical stack), `Vertical` a vertical one.
    pub fn separator(&self, orientation: Orientation) -> Result<Separator> {
        Separator::new(orientation)
    }

    /// A frame with a heading around related controls. `text` is the heading; an empty
    /// string leaves only the frame.
    pub fn group(&self, text: &str) -> Result<Group> {
        Group::new(text)
    }

    pub fn label(&self, text: &str) -> Result<Label> {
        Label::new(text)
    }

    pub fn button(&self, text: &str) -> Result<Button> {
        Button::new(text)
    }

    pub fn checkbox(&self, label: &str) -> Result<Checkbox> {
        Checkbox::new(label)
    }

    /// An on/off switch. `label` is the text placed next to it.
    pub fn toggle(&self, label: &str) -> Result<Toggle> {
        Toggle::new(label)
    }

    /// A combo box that shows its options collapsed.
    pub fn combo_box(&self) -> Result<ComboBox> {
        ComboBox::new()
    }

    /// A combo box where the user can either choose from suggestions or type freely.
    pub fn editable_combo_box(&self) -> Result<EditableComboBox> {
        EditableComboBox::new()
    }

    /// A radio group that lays out options and lets the user choose exactly one.
    pub fn radio_group(&self) -> Result<RadioGroup> {
        RadioGroup::new()
    }

    /// A control for picking a date or time. `mode` decides what can be picked.
    pub fn date_picker(&self, mode: DatePickerMode) -> Result<DatePicker> {
        DatePicker::new(mode)
    }

    /// A month calendar that stays on screen and lets the user pick one day. The
    /// initial value is the current date and time.
    pub fn calendar(&self) -> Result<Calendar> {
        Calendar::new()
    }

    /// A control for picking only a time of day. The initial value is the current time.
    pub fn time_picker(&self) -> Result<TimePicker> {
        TimePicker::new()
    }

    /// A control for picking a color. The initial value is black.
    pub fn color_picker(&self) -> Result<ColorPicker> {
        ColorPicker::new()
    }

    /// A surface the app draws on itself. Set its size with `set_sizing`.
    pub fn canvas(&self) -> Result<Canvas> {
        Canvas::new()
    }

    /// An empty place for a XAML element made outside naui. Put the element in with
    /// [`NativeHost::set_hosted_element`].
    pub fn native_host(&self) -> Result<NativeHost> {
        NativeHost::new()
    }

    pub fn text_input(&self, text: &str) -> Result<TextInput> {
        TextInput::new(text)
    }

    /// A field whose input is masked. Backed by `PasswordBox`.
    pub fn password_input(&self) -> Result<PasswordInput> {
        PasswordInput::new()
    }

    /// A search field. Backed by `AutoSuggestBox`.
    pub fn search_input(&self) -> Result<SearchInput> {
        SearchInput::new()
    }

    /// A field for entering a number. `value` is the initial value.
    pub fn number_input(&self, value: f64) -> Result<NumberInput> {
        NumberInput::new(value)
    }

    /// A field for entering text that includes newlines. Set its height with
    /// `set_sizing`.
    pub fn text_area(&self, text: &str) -> Result<TextArea> {
        TextArea::new(text)
    }

    pub fn slider(&self, min: f64, max: f64) -> Result<Slider> {
        Slider::new(min, max)
    }

    pub fn progress_bar(&self) -> Result<ProgressBar> {
        ProgressBar::new()
    }

    /// A spinning indicator for work in progress. Spins from creation.
    pub fn spinner(&self) -> Result<Spinner> {
        Spinner::new()
    }

    /// Tabs. Holds each tab's content widget.
    pub fn tabs(&self) -> Result<Tabs> {
        Tabs::new()
    }

    /// Horizontal navigation placed at the top of the screen. `title` is the heading
    /// at the left end.
    pub fn navbar(&self, title: &str) -> Result<Navbar> {
        Navbar::new(title)
    }

    /// Horizontal navigation placed at the bottom of the screen.
    pub fn dock(&self) -> Result<Dock> {
        Dock::new()
    }

    /// A toolbar attached to the top of the window.
    ///
    /// Attach it with [`Window::set_toolbar`]. The framework keeps a reference to it,
    /// so dropping the return value does not stop notifications.
    pub fn toolbar(&self) -> Result<Toolbar> {
        let toolbar = Toolbar::new()?;
        self.0.toolbars.borrow_mut().push(toolbar.clone());
        Ok(toolbar)
    }

    /// The OS's application menu, attached to the top of the window.
    ///
    /// Attach it with [`Window::set_menu_bar`]. The framework keeps a reference to it,
    /// so dropping the return value does not stop notifications.
    pub fn menu_bar(&self) -> Result<MenuBar> {
        let menu_bar = MenuBar::new()?;
        self.0.menu_bars.borrow_mut().push(menu_bar.clone());
        Ok(menu_bar)
    }

    /// A sidebar attached to the left of the window.
    ///
    /// Attach it with [`Window::set_sidebar`]. The framework keeps a reference to it,
    /// so dropping the return value does not stop notifications.
    pub fn sidebar(&self) -> Result<Sidebar> {
        let sidebar = Sidebar::new()?;
        self.0.sidebars.borrow_mut().push(sidebar.clone());
        Ok(sidebar)
    }

    /// A vertical list of navigation items.
    pub fn menu(&self) -> Result<Menu> {
        Menu::new()
    }

    /// A list of selectable rows. It scrolls by itself.
    pub fn list(&self) -> Result<List> {
        List::new()
    }

    /// A table with column headings. It scrolls by itself.
    pub fn table(&self) -> Result<Table> {
        Table::new()
    }

    /// A list whose nested items can be expanded and collapsed. It scrolls by itself.
    pub fn tree(&self) -> Result<Tree> {
        Tree::new()
    }

    /// A popup (context) menu shown on right-click.
    ///
    /// The framework keeps a reference to it, so dropping the return value does not
    /// remove it from the widgets it is attached to.
    pub fn popup_menu(&self) -> Result<PopupMenu> {
        let popup = PopupMenu::new()?;
        self.0.popups.borrow_mut().push(popup.clone());
        Ok(popup)
    }

    /// A panel shown beside a widget. Backed by `Flyout`.
    ///
    /// The framework keeps a reference to it, so dropping the return value does not
    /// stop notifications.
    pub fn popover(&self) -> Result<Popover> {
        let popover = Popover::new()?;
        self.0.popovers.borrow_mut().push(popover.clone());
        Ok(popover)
    }

    /// Breadcrumbs.
    pub fn breadcrumbs(&self) -> Result<Breadcrumbs> {
        Breadcrumbs::new()
    }

    /// Pagination. `page_count` is the number of pages.
    pub fn pagination(&self, page_count: usize) -> Result<Pagination> {
        Pagination::new(page_count)
    }

    /// A link. If `href` is not empty, clicking it opens it in the browser.
    pub fn link(&self, text: &str, href: &str) -> Result<Link> {
        Link::new(text, href)
    }

    /// An image. `source` is a file path or a URL.
    pub fn image(&self, source: &str) -> Result<Image> {
        Image::new(source)
    }

    /// Video. `source` is a file path or a URL.
    pub fn video(&self, source: &str) -> Result<Video> {
        Video::new(source)
    }

    /// Audio. `source` is a file path or a URL.
    pub fn audio(&self, source: &str) -> Result<Audio> {
        Audio::new(source)
    }

    /// A button for picking files or folders. Clicking it shows the common dialog.
    pub fn file_picker(&self, text: &str) -> Result<FilePicker> {
        FilePicker::new(text)
    }

    /// A button that lets the user save contents to a file. Clicking it shows the save
    /// mode of the common dialog.
    pub fn file_saver(&self, text: &str) -> Result<FileSaver> {
        FileSaver::new(text)
    }

    /// A transient notification (toast). `message` is the string to show.
    ///
    /// The framework keeps a reference to it, so dropping the return value does not
    /// stop notifications.
    pub fn toast(&self, message: &str) -> Result<Toast> {
        let toast = Toast::new(message)?;
        self.0.toasts.borrow_mut().push(toast.clone());
        Ok(toast)
    }

    /// A modal dialog. `title` is the heading. Backed by `ContentDialog`.
    ///
    /// The framework keeps a reference to it, so dropping the return value does not
    /// stop notifications.
    pub fn dialog(&self, title: &str) -> Result<Dialog> {
        let d = Dialog::new(title, self.0.theme.get())?;
        self.0.dialogs.borrow_mut().push(d.clone());
        Ok(d)
    }

    /// A modal dialog holding any widget as its content. `title` is the heading.
    /// Backed by `ContentDialog`.
    ///
    /// The framework keeps a reference to it, so dropping the return value does not
    /// stop notifications.
    pub fn sheet(&self, title: &str) -> Result<Sheet> {
        let sheet = Sheet::new(title, self.0.theme.get())?;
        self.0.sheets.borrow_mut().push(sheet.clone());
        Ok(sheet)
    }

    /// Switches the color theme at runtime.
    pub fn set_theme(&self, theme: Theme) -> Result<()> {
        for window in self.0.windows.borrow().iter() {
            window.set_theme(theme)?;
        }
        // ダイアログはウィンドウとは別の層に出るので、個別に伝える。
        for dialog in self.0.dialogs.borrow().iter() {
            dialog.set_theme(theme);
        }
        for sheet in self.0.sheets.borrow().iter() {
            sheet.set_theme(theme);
        }
        self.0.theme.set(theme);
        Ok(())
    }

    /// Returns the currently selected color theme.
    pub fn theme(&self) -> Theme {
        self.0.theme.get()
    }

    /// Which way the app's layout runs: the `FlowDirection` naui gave each window's
    /// content, or left to right (WinUI's default) when the app named none.
    pub fn layout_direction(&self) -> LayoutDirection {
        direction::layout_direction()
    }

    /// The user's preferred languages as BCP 47 tags, most preferred first (`"ja"`,
    /// `"en-US"` and so on), in the order of the list in Settings. The basis for
    /// choosing which translation to show.
    ///
    /// Read with `GlobalizationPreferences.Languages`, falling back to
    /// `GetUserPreferredUILanguages` if that fails. Empty if both fail.
    pub fn preferred_languages(&self) -> Vec<String> {
        self.0.languages.get()
    }

    /// Called with the new list when the user's preferred languages change.
    /// Setting it again replaces the previous closure.
    ///
    /// Read again when a window receives `WM_SETTINGCHANGE` with `"intl"`, and
    /// called only when the list actually changed (a change of region alone does not
    /// call it). naui's own strings, like WinUI's own strings, keep the display
    /// language chosen at startup.
    pub fn on_preferred_languages_change(&self, f: impl FnMut(&[String]) + 'static) {
        self.0.languages.on_change(f);
    }

    /// The entry point for updating the screen from other threads or async code.
    ///
    /// The returned [`Tasks`] can be cloned and moved into callbacks.
    pub fn tasks(&self) -> Tasks {
        self.0.tasks.clone()
    }

    /// The clipboard. Text and images can be read and written.
    pub fn clipboard(&self) -> Clipboard {
        Clipboard::new(self.0.tasks.clone())
    }

    /// Notifications Windows shows outside the app's windows, in Notification
    /// Center (Windows App SDK's `AppNotificationManager`). Not the in-window
    /// [`Toast`].
    pub fn desktop_notifications(&self) -> DesktopNotifications {
        DesktopNotifications::new(self.0.tasks.clone())
    }

    /// Called with the files and URLs the app is asked to open: those of its
    /// activation (the command line of a plain launch, the files of an MSIX file
    /// type association, the URI of an MSIX protocol), and those of later launches
    /// that `AppInstance` redirected here. Setting it again replaces the previous
    /// closure.
    ///
    /// Those given at launch wait until this is set, and are passed on the next
    /// turn of the event loop. Before a later launch's files arrive, the last
    /// shown window is brought to the front.
    pub fn on_open(&self, f: impl FnMut(&[naui_core::OpenTarget]) + 'static) {
        if self.0.open_requests.on_open(f) {
            let requests = self.0.open_requests.clone();
            self.0
                .tasks
                .spawn(async move { requests.deliver_pending() });
        }
    }

    /// Called when a later launch with nothing to open was redirected here
    /// (`Settings::single_instance`). Setting it again replaces the previous
    /// closure. The last shown window has already been brought to the front.
    pub fn on_reopen(&self, f: impl FnMut() + 'static) {
        self.0.open_requests.on_reopen(f);
    }

    /// Hands an activation to the app from another thread, as `AppInstance`'s
    /// `Activated` does for a later launch: files and URLs, or a reopen when
    /// `targets` is empty. **For tests.**
    #[doc(hidden)]
    pub fn redirect_activation_for_test(&self, targets: Vec<naui_core::OpenTarget>) {
        activation::attach(self);
        let activation = if targets.is_empty() {
            activation::Activation::Reopen
        } else {
            activation::Activation::Open(targets)
        };
        let _ = std::thread::spawn(move || activation::receive(activation)).join();
    }

    /// Opens a URL with the default app (the browser for `https:`, mail for
    /// `mailto:`).
    ///
    /// Opening is left to the OS, so this returns right away. Returns `Err` when the
    /// string cannot be read as a URL or there is nothing to open it with. Failures
    /// that happen in whatever opens it are not reported.
    pub fn open_url(&self, url: &str) -> Result<()> {
        open_url(url)
    }

    /// Reads `url` as [`open_url`](Self::open_url) does, without opening it. `Err`
    /// when it cannot be read as a URL. Whether something can open it is not
    /// checked (that is known only by opening). **For naui's testing support.**
    #[doc(hidden)]
    pub fn check_url(&self, url: &str) -> Result<()> {
        check_url(url)
    }

    /// Quits the app.
    pub fn quit(&self) {
        // `Application::Exit` でもウィンドウは通知を上げずに畳まれるので、
        // 取り付けた Mica のコントローラーはここで閉じる。
        for window in self.0.windows.borrow().iter() {
            window.release_backdrop();
        }
        release_widget_handlers();
        canvas::release_devices();
        if let Ok(app) = naui_winui3::Microsoft::UI::Xaml::Application::Current() {
            let _ = app.Exit();
        }
    }
}

/// Whether `url` can be read as a URL ([`Ui::check_url`]). [`open_url`] checks
/// with this before opening.
pub(crate) fn check_url(url: &str) -> Result<()> {
    if url.trim().is_empty() || !url.contains(':') {
        return Err(Error::new(
            "open the URL",
            format!("not a valid URL: {url}"),
        ));
    }
    Ok(())
}

/// [`Ui::open_url`]. A link inside a `Label` opens through the same path.
pub(crate) fn open_url(url: &str) -> Result<()> {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows_core::{w, HSTRING};

    check_url(url)?;
    let target = HSTRING::from(url);
    // 32 以下はエラーの番号 (`ShellExecute` の古い約束)。
    let result = unsafe { ShellExecuteW(None, w!("open"), &target, None, None, SW_SHOWNORMAL) };
    if result.0 as isize > 32 {
        Ok(())
    } else {
        Err(Error::new("open the URL", format!("could not open: {url}")))
    }
}

/// Releases the `on_key_down`, `on_file_drop` and `on_focus_change` handlers.
///
/// The `on_key_down` and `on_file_drop` handlers are held by a `thread_local!` table rather than by the
/// elements, so they remain even after the XAML tree is removed. Unless the shutdown
/// path goes through here, the widgets captured by the closures are not released
/// until the process ends (see [`ui_thread::Registry`]). The `on_focus_change`
/// handlers are held by the widgets, but the focus watcher holds on to the last
/// owner.
fn release_widget_handlers() {
    keys::release_handlers();
    file_drop::release_handlers();
    drag::release_handlers();
    focus::release_handlers();
}

/// Starts the app and builds the UI inside `build`.
///
/// After attaching the Windows App SDK runtime (the bundled files with
/// `self-contained`, otherwise trying versions newest first as described in the
/// crate docs), it enters `Application::Start` and calls `build` once XAML
/// initialization has finished. This function does not return until the app exits.
///
/// If the process's DPI awareness is not decided yet, it becomes Per-Monitor V2
/// (so that text is not blurred on screens scaled other than 100%). A
/// `dpiAwareness` in the app's manifest takes precedence.
pub fn run<F>(settings: Settings, build: F) -> Result<()>
where
    F: FnOnce(&Ui) -> Result<()> + 'static,
{
    use naui_winui3::Microsoft::UI::Xaml::{Application, ApplicationInitializationCallback};
    use naui_winui3::{init_apartment, ApartmentType};

    enable_per_monitor_dpi_awareness();
    naui_core::set_app_language(settings.language.as_deref());
    naui_core::set_app_layout_direction(settings.resolved_layout_direction());
    desktop_notifications::set_identity(&settings.app_id, &settings.name);
    app_icon::set(settings.icon.clone());
    let _runtime = sdk::initialize()?;
    // XAML を始める前に、起動のされ方を読み、単一インスタンスなら動いている
    // プロセスへ渡す。渡したらここで終わる。
    let targets = match activation::begin(&settings) {
        activation::Launch::Run(targets) => targets,
        activation::Launch::HandedOver => return Ok(()),
    };
    let single_instance = settings.single_instance;
    let build = move |ui: &Ui| {
        // 起動時のファイルは、アプリが on_open を置くまで待たせる。
        ui.0.open_requests.open(targets);
        if single_instance {
            activation::attach(ui);
        }
        build(ui)
    };
    init_apartment(ApartmentType::SingleThreaded)
        .map_err(|e| to_error("initialize the COM apartment", e))?;

    let failure: &'static ui_thread::UiThreadCell<Option<Error>> =
        Box::leak(Box::new(ui_thread::UiThreadCell::new(None)));
    let state: &'static ui_thread::UiThreadCell<Option<_>> =
        Box::leak(Box::new(ui_thread::UiThreadCell::new(Some(build))));
    let ui_state: &'static ui_thread::UiThreadCell<Option<Ui>> =
        Box::leak(Box::new(ui_thread::UiThreadCell::new(None)));

    Application::Start(&ApplicationInitializationCallback::new(move |_| {
        let app = app::compose(state, failure, ui_state, settings.theme)?;
        std::mem::forget(app);
        Ok(())
    }))
    .map_err(|e| to_error("Application::Start", e))?;
    desktop_notifications::unregister();

    match failure.with_mut_cross_thread(|slot| slot.take()) {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

/// Makes the process Per-Monitor V2 DPI aware.
///
/// WinUI 3 project templates choose this in the manifest (`app.manifest`'s
/// `<dpiAwareness>PerMonitorV2</dpiAwareness>`), but naui is a library and cannot
/// add a manifest to the user's executable. Without a choice the process stays DPI
/// unaware: the OS stretches a screen drawn at 96 DPI, so text is blurred on screens
/// at 125% or 150%, and XAML's own wheel scrolling (and its animated `ChangeView`)
/// does not run while the window has focus. So it is chosen through the API before
/// the first window (HWND) is created.
///
/// If a manifest or an earlier call has already decided it, the OS refuses with
/// `ERROR_ACCESS_DENIED` and the earlier choice stays. That is the right behavior,
/// not overwriting what the user chose, so failure is ignored. Sizes are computed
/// with `RasterizationScale`, so they come out right under any awareness.
fn enable_per_monitor_dpi_awareness() {
    use windows::Win32::UI::HiDpi::{
        SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };

    // SAFETY: 定数のハンドルを渡してプロセスの既定を選ぶだけ。
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}

/// Starts the app, runs the future `start` returns on the event loop until it
/// finishes, and then ends the app. **For `naui::testing` only.**
///
/// Like [`run_for_test`], it can be called only once per process
/// (`Application::Start`). Unlike it, the future runs on the real event loop after
/// `OnLaunched` has returned, so windows are shown, laid out and resized as in an
/// app.
#[doc(hidden)]
pub fn run_until_done_for_test<F, Fut>(start: F) -> Result<()>
where
    F: FnOnce(&Ui) -> Fut + 'static,
    Fut: std::future::Future<Output = ()> + 'static,
{
    run(test_settings(), move |ui| {
        // テストのケースは窓を閉じては次の窓を作る。既定の OnLastWindowClose の
        // ままだと、最後の窓を閉じた時点で XAML が Dispatcher を畳み始め、次の
        // ケースの窓を動かすとアクセス違反で落ちる。畳むのは `quit` からだけにする。
        keep_running_after_the_last_window();
        let future = start(ui);
        let done = ui.clone();
        ui.tasks().spawn(async move {
            future.await;
            // 実際のアプリでは AppWindow の `Closing` がする後片づけを、畳む前に
            // 済ませておく (`run_for_test` と同じ理由)。
            done.clear_windows_for_shutdown();
            done.quit();
        });
        Ok(())
    })
}

/// Gives `icon` to the windows made from now on, as [`run`] does with
/// `Settings::icon`. The first icon given stays for the whole process. **For
/// automated tests only.**
#[doc(hidden)]
pub fn apply_icon_for_test(icon: Option<naui_core::AppIcon>) {
    app_icon::set(icon);
}

/// The settings tests start with: never a single instance (a test left running
/// would otherwise swallow the next run), and nothing read from the test runner's
/// command line.
fn test_settings() -> Settings {
    Settings::new("naui tests")
        .single_instance(false)
        .open_targets([])
}

/// Sets `Application.DispatcherShutdownMode` to `OnExplicitShutdown`, so closing the
/// last window does not wind the app down; only `Application::Exit` does.
///
/// The property (`IApplication3`, Windows App SDK 1.5 and later) is left out of the
/// [`naui_winui3`] projection, so its vtable is written here, the same way as
/// [`automation`]. On an older runtime the interface is missing and nothing changes.
fn keep_running_after_the_last_window() {
    use windows_core::Interface;

    /// `Microsoft.UI.Xaml.DispatcherShutdownMode.OnExplicitShutdown`.
    const ON_EXPLICIT_SHUTDOWN: i32 = 1;

    let Ok(app) = naui_winui3::Microsoft::UI::Xaml::Application::Current() else {
        return;
    };
    let Ok(app) = app.cast::<shutdown_mode::IApplication3>() else {
        return;
    };
    // SAFETY: `IApplication3` の vtable は .winmd から作った投影と同じ並び
    // (`DispatcherShutdownMode` の取得、設定の順) で、UI スレッドから呼んでいる。
    let _ = unsafe {
        (Interface::vtable(&app).SetDispatcherShutdownMode)(
            Interface::as_raw(&app),
            ON_EXPLICIT_SHUTDOWN,
        )
    };
}

/// The hand-written `IApplication3` for [`keep_running_after_the_last_window`].
#[allow(non_snake_case)]
mod shutdown_mode {
    windows_core::imp::define_interface!(
        IApplication3,
        IApplication3_Vtbl,
        0xbe941595_61fe_5b36_a3d3_962a647d7c6f
    );
    windows_core::imp::interface_hierarchy!(
        IApplication3,
        windows_core::IUnknown,
        windows_core::IInspectable
    );

    #[repr(C)]
    pub struct IApplication3_Vtbl {
        pub base__: windows_core::IInspectable_Vtbl,
        DispatcherShutdownMode: usize,
        pub SetDispatcherShutdownMode:
            unsafe extern "system" fn(*mut core::ffi::c_void, i32) -> windows_core::HRESULT,
    }
}

/// Calls `build` exactly once when WinUI 3 initialization has finished, and ends
/// the app when it returns. **For automated tests only.**
///
/// Real apps should use [`run`]. Unlike AppKit or the DOM, WinUI 3 cannot create a
/// single control before `Application::Start`. Moreover, `Application::Start` can be
/// called only once per process, so tests take the form "start the app, run every
/// case inside it, then wind it down". This is where it differs from the macOS
/// version (`naui_macos::run_for_test`), which can start over per case.
#[doc(hidden)]
pub fn run_for_test<F>(build: F) -> Result<()>
where
    F: FnOnce(&Ui) -> Result<()> + 'static,
{
    run(test_settings(), move |ui| {
        let result = build(ui);
        // 失敗したときは `run` の側が畳むので、二重に呼ばない。
        if result.is_ok() {
            // 実際のアプリでは AppWindow の `Closing` がこの後片づけをする。
            // テストは `OnLaunched` の中で畳むので、その時点ではまだ `Ui` が
            // 置き場へ入っておらず `Closing` から届かない。XAML のツリーが
            // 壊される前に中身を外さないと、終了時にアクセス違反になる。
            ui.clear_windows_for_shutdown();
            // 畳むのはイベントループへ入ってから。`OnLaunched` の中で
            // `Application::Exit` を呼ぶと、ループが始まる前に XAML の
            // 後片づけが走り、終了時にアクセス違反になる。
            //
            // `build` が積んだ仕事のほうが先に入っているので、そちらが
            // 終わってからここへ来る。
            let deferred = ui.clone();
            let quit = ui.tasks().channel(move |()| deferred.quit());
            if quit.send(()).is_err() {
                // 積めなかったときは、その場で畳むしかない。
                ui.quit();
            }
        }
        result
    })
}
