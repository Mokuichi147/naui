//! # naui-ios
//!
//! naui's iOS backend. It creates **real UIKit controls** (UIButton / UILabel /
//! UITextField / UISlider / UITableView …) and relays target/action and delegates to
//! Rust closures.
//!
//! Drawing, IME and accessibility are all done by UIKit. The layout containers are
//! views that place their children in `layoutSubviews` (see `layout`).
//!
//! The crate is empty when built for anything but iOS.

#![cfg(target_os = "ios")]
// Objective-C 呼び出しのため unsafe が必要。
#![allow(unsafe_code)]

mod adaptive_panes;
mod button;
mod calendar;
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
mod focus;
mod group;
mod indicators;
mod interaction;
mod keys;
mod label;
mod languages;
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
mod svg;
mod table;
mod text_input;
mod time_picker;
mod toast;
mod toolbar;
mod trampoline;
mod tree;
mod view_data;
mod widgets;
mod window;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use naui_core::{
    DatePickerMode, Error, LayoutDirection, Orientation, Result, Settings, Tasks, Theme,
};
use objc2::rc::Retained;
use objc2::runtime::{NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, ClassType, MainThreadMarker, MainThreadOnly};
use objc2_foundation::{
    NSDictionary, NSNotification, NSNotificationCenter, NSObject, NSSet, NSString, NSURL,
};
use objc2_ui_kit::{
    UIApplication, UIApplicationDelegate, UICommand, UIContentSizeCategoryDidChangeNotification,
    UIMenuBuilder, UIMenuSystem, UIOpenURLContext, UIResponder, UIScene, UISceneConfiguration,
    UISceneConnectionOptions, UISceneDelegate, UISceneSession, UIUserInterfaceLayoutDirection,
    UIWindowScene,
};

pub use adaptive_panes::AdaptivePanes;
pub use button::{Button, Checkbox, Toggle};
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
pub use group::{Group, Separator};
pub use indicators::{ProgressBar, Slider, Spinner};
pub use label::Label;
pub use languages::apply_app_language;
#[doc(hidden)]
pub use languages::apply_layout_direction;
#[doc(hidden)]
pub use languages::override_preferred_languages_for_test;
pub use layout::{Flow, Grid, Scroll, Spacer, Stack};
pub use list::{List, ListRow};
pub use media::{Audio, Image, Video};
pub use menu_bar::MenuBar;
pub use native_host::NativeHost;
pub use navigation::{Breadcrumbs, Dock, Link, Menu, Navbar, Pagination, Tabs};
pub use number_input::NumberInput;
pub use page::{push_page, PushedPage};
pub use popover::Popover;
pub use popup::PopupMenu;
#[doc(hidden)]
pub use print::print_to_pdf_for_test;
pub use radio_group::RadioGroup;
pub use sheet::Sheet;
pub use sidebar::Sidebar;
pub use split_view::SplitView;
pub use table::{Table, TableCells};
pub use text_input::{PasswordInput, SearchInput, TextArea, TextInput};
pub use time_picker::TimePicker;
pub use toast::Toast;
pub use toolbar::Toolbar;
pub use tree::{Tree, TreeRow};
pub use widgets::Widget;
pub use window::{WeakWindow, Window};

/// The entry point for creating widgets.
///
/// UIKit can only touch the UI on the main thread, so `Ui` holds a
/// [`MainThreadMarker`] and is available only inside the `run` callback.
///
/// Like widget handles, **clones share the same contents**, so moving one into a
/// callback lets you create widgets later. It is main-thread only and not `Send`,
/// so it cannot be passed to other threads (use [`Tasks`] for that).
#[derive(Clone)]
pub struct Ui(Rc<UiInner>);

struct UiInner {
    mtm: MainThreadMarker,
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
    /// The OS's preferred languages, followed through `languages::watch`.
    languages: naui_core::PreferredLanguages,
    /// Files and URLs to open, and reopens, on their way to the app's closures.
    open_requests: Rc<naui_core::OpenRequests>,
}

impl Ui {
    fn new(mtm: MainThreadMarker, theme: Theme) -> Self {
        let languages = languages::preferred_languages();
        naui_core::set_ui_languages(&languages);
        let this = Self(Rc::new(UiInner {
            mtm,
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
            tasks: Tasks::from_main_thread(std::sync::Arc::new(main_thread::MainQueue)),
            languages: naui_core::PreferredLanguages::new(languages),
            open_requests: Rc::default(),
        }));
        languages::watch(&this.0);
        this
    }

    /// Creates a window. The framework keeps a reference to it, so dropping the return
    /// value does not close it.
    ///
    /// `width` / `height` are the size of the content area (the same as
    /// [`Window::set_size`]), excluding the bars. The first window shown fills the scene whatever is
    /// asked for; the size counts for those presented on top of it.
    pub fn window(&self, title: &str, width: f64, height: f64) -> Result<Window> {
        let w = Window::new(self.0.mtm, title, width, height);
        self.0.windows.borrow_mut().push(w.clone());
        Ok(w)
    }

    pub fn stack(&self, orientation: Orientation) -> Result<Stack> {
        Ok(Stack::new(self.0.mtm, orientation))
    }

    /// A container that positions children by row and column.
    pub fn grid(&self) -> Result<Grid> {
        Ok(Grid::new(self.0.mtm))
    }

    /// A container that wraps its children onto new lines.
    pub fn flow(&self) -> Result<Flow> {
        Ok(Flow::new(self.0.mtm))
    }

    /// A container that scrolls when its contents overflow.
    pub fn scroll(&self) -> Result<Scroll> {
        Ok(Scroll::new(self.0.mtm))
    }

    /// A container whose contents are shown and hidden by clicking its heading. `text`
    /// is the heading text.
    pub fn expander(&self, text: &str) -> Result<Expander> {
        Ok(Expander::new(self.0.mtm, text))
    }

    /// A container that divides two panes with a movable divider.
    ///
    /// With `Horizontal`, the panes are side by side and the divider is vertical.
    pub fn split_view(&self, orientation: Orientation) -> Result<SplitView> {
        Ok(SplitView::new(self.0.mtm, orientation))
    }

    /// A list and its detail, side by side when wide and one at a time when narrow.
    pub fn adaptive_panes(&self) -> Result<AdaptivePanes> {
        Ok(AdaptivePanes::new(self.0.mtm))
    }

    /// A widget that is just empty space. It absorbs a stack's leftover space and
    /// pushes the others away.
    pub fn spacer(&self) -> Result<Spacer> {
        Ok(Spacer::new(self.0.mtm))
    }

    /// A thin line that divides controls. `Horizontal` is a horizontal line (for
    /// dividing a vertical stack), `Vertical` a vertical one.
    pub fn separator(&self, orientation: Orientation) -> Result<Separator> {
        Ok(Separator::new(self.0.mtm, orientation))
    }

    /// A frame with a heading around related controls. `text` is the heading; an empty
    /// string leaves only the frame.
    pub fn group(&self, text: &str) -> Result<Group> {
        Ok(Group::new(self.0.mtm, text))
    }

    pub fn label(&self, text: &str) -> Result<Label> {
        Ok(Label::new(self.0.mtm, text))
    }

    pub fn button(&self, text: &str) -> Result<Button> {
        Ok(Button::new(self.0.mtm, text))
    }

    pub fn checkbox(&self, label: &str) -> Result<Checkbox> {
        Ok(Checkbox::new(self.0.mtm, label))
    }

    /// An on/off switch. `label` is the text placed next to it.
    pub fn toggle(&self, label: &str) -> Result<Toggle> {
        Ok(Toggle::new(self.0.mtm, label))
    }

    /// A combo box that shows its options collapsed.
    pub fn combo_box(&self) -> Result<ComboBox> {
        Ok(ComboBox::new(self.0.mtm))
    }

    /// A combo box where the user can either choose from suggestions or type freely.
    pub fn editable_combo_box(&self) -> Result<EditableComboBox> {
        Ok(EditableComboBox::new(self.0.mtm))
    }

    /// A radio group that lays out options and lets the user choose exactly one.
    pub fn radio_group(&self) -> Result<RadioGroup> {
        Ok(RadioGroup::new(self.0.mtm))
    }

    /// A control for picking a date or time. `mode` decides what can be picked.
    pub fn date_picker(&self, mode: DatePickerMode) -> Result<DatePicker> {
        Ok(DatePicker::new(self.0.mtm, mode))
    }

    /// A month calendar that stays on screen and lets the user pick one day. The
    /// initial value is the current date and time.
    pub fn calendar(&self) -> Result<Calendar> {
        Ok(Calendar::new(self.0.mtm))
    }

    /// A control for picking only a time of day. The initial value is the current time.
    pub fn time_picker(&self) -> Result<TimePicker> {
        Ok(TimePicker::new(self.0.mtm))
    }

    /// A control for picking a color. The initial value is black.
    pub fn color_picker(&self) -> Result<ColorPicker> {
        Ok(ColorPicker::new(self.0.mtm))
    }

    /// A surface the app draws on itself. Set its size with `set_sizing`.
    pub fn canvas(&self) -> Result<Canvas> {
        Ok(Canvas::new(self.0.mtm))
    }

    /// An empty place for a `UIView` made outside naui. Put the view in with
    /// [`NativeHost::set_hosted_view`].
    pub fn native_host(&self) -> Result<NativeHost> {
        Ok(NativeHost::new(self.0.mtm))
    }

    pub fn text_input(&self, text: &str) -> Result<TextInput> {
        Ok(TextInput::new(self.0.mtm, text))
    }

    /// A field whose input is masked. Backed by a secure `UITextField`.
    pub fn password_input(&self) -> Result<PasswordInput> {
        Ok(PasswordInput::new(self.0.mtm))
    }

    /// A search field. Backed by `UISearchTextField`.
    pub fn search_input(&self) -> Result<SearchInput> {
        Ok(SearchInput::new(self.0.mtm))
    }

    /// A field for entering a number. `value` is the initial value.
    pub fn number_input(&self, value: f64) -> Result<NumberInput> {
        Ok(NumberInput::new(self.0.mtm, value))
    }

    /// A field for entering text that includes newlines. Set its height with
    /// `set_sizing`.
    pub fn text_area(&self, text: &str) -> Result<TextArea> {
        Ok(TextArea::new(self.0.mtm, text))
    }

    pub fn slider(&self, min: f64, max: f64) -> Result<Slider> {
        Ok(Slider::new(self.0.mtm, min, max))
    }

    pub fn progress_bar(&self) -> Result<ProgressBar> {
        Ok(ProgressBar::new(self.0.mtm))
    }

    /// A spinning indicator for work in progress. Spins from creation.
    pub fn spinner(&self) -> Result<Spinner> {
        Ok(Spinner::new(self.0.mtm))
    }

    /// Tabs. Holds each tab's content widget.
    pub fn tabs(&self) -> Result<Tabs> {
        Ok(Tabs::new(self.0.mtm))
    }

    /// Horizontal navigation placed at the top of the screen. `title` is the heading
    /// at the left end.
    pub fn navbar(&self, title: &str) -> Result<Navbar> {
        Ok(Navbar::new(self.0.mtm, title))
    }

    /// Horizontal navigation placed at the bottom of the screen (equal widths).
    pub fn dock(&self) -> Result<Dock> {
        Ok(Dock::new(self.0.mtm))
    }

    /// A vertical list of navigation items.
    pub fn menu(&self) -> Result<Menu> {
        Ok(Menu::new(self.0.mtm))
    }

    /// A toolbar attached to the top of the window.
    ///
    /// Attach it with [`Window::set_toolbar`]. The framework keeps a reference to it,
    /// so dropping the return value does not stop notifications.
    pub fn toolbar(&self) -> Result<Toolbar> {
        let toolbar = Toolbar::new(self.0.mtm);
        self.0.toolbars.borrow_mut().push(toolbar.clone());
        Ok(toolbar)
    }

    /// The application menu, opened from the navigation bar, and shown in the system's menu
    /// bar on iPad.
    ///
    /// Attach it with [`Window::set_menu_bar`]. The framework keeps a reference to it,
    /// so dropping the return value does not stop notifications.
    pub fn menu_bar(&self) -> Result<MenuBar> {
        let menu_bar = MenuBar::new(self.0.mtm);
        self.0.menu_bars.borrow_mut().push(menu_bar.clone());
        Ok(menu_bar)
    }

    /// A sidebar attached to the leading side of the window.
    ///
    /// Attach it with [`Window::set_sidebar`]. The framework keeps a reference to it,
    /// so dropping the return value does not stop notifications.
    pub fn sidebar(&self) -> Result<Sidebar> {
        let sidebar = Sidebar::new(self.0.mtm);
        self.0.sidebars.borrow_mut().push(sidebar.clone());
        Ok(sidebar)
    }

    /// A list of selectable rows. It scrolls by itself.
    pub fn list(&self) -> Result<List> {
        Ok(List::new(self.0.mtm))
    }

    /// A table with column headings. It scrolls by itself.
    pub fn table(&self) -> Result<Table> {
        Ok(Table::new(self.0.mtm))
    }

    /// A list whose nested items can be expanded and collapsed. It scrolls by itself.
    pub fn tree(&self) -> Result<Tree> {
        Ok(Tree::new(self.0.mtm))
    }

    /// A popup (context) menu shown on a long press (or a right click
    /// with a pointer).
    ///
    /// The framework keeps a reference to it, so dropping the return value does not
    /// remove it from the widgets it is attached to.
    pub fn popup_menu(&self) -> Result<PopupMenu> {
        let popup = PopupMenu::new(self.0.mtm);
        self.0.popups.borrow_mut().push(popup.clone());
        Ok(popup)
    }

    /// A panel shown beside a widget. Backed by
    /// `UIPopoverPresentationController`.
    ///
    /// The framework keeps a reference to it, so dropping the return value does not
    /// stop notifications.
    pub fn popover(&self) -> Result<Popover> {
        let popover = Popover::new(self.0.mtm);
        self.0.popovers.borrow_mut().push(popover.clone());
        Ok(popover)
    }

    /// Breadcrumbs.
    pub fn breadcrumbs(&self) -> Result<Breadcrumbs> {
        Ok(Breadcrumbs::new(self.0.mtm))
    }

    /// Pagination. `page_count` is the number of pages.
    pub fn pagination(&self, page_count: usize) -> Result<Pagination> {
        Ok(Pagination::new(self.0.mtm, page_count))
    }

    /// A link. If `href` is not empty, clicking it opens it in the browser.
    pub fn link(&self, text: &str, href: &str) -> Result<Link> {
        Ok(Link::new(self.0.mtm, text, href))
    }

    /// An image. `source` is a file path or a URL.
    pub fn image(&self, source: &str) -> Result<Image> {
        Ok(Image::new(self.0.mtm, source))
    }

    /// Video. `source` is a file path or a URL.
    pub fn video(&self, source: &str) -> Result<Video> {
        Ok(Video::new(self.0.mtm, source))
    }

    /// Audio. `source` is a file path or a URL.
    pub fn audio(&self, source: &str) -> Result<Audio> {
        Ok(Audio::new(self.0.mtm, source))
    }

    /// A button for picking files or folders. Tapping it shows a
    /// `UIDocumentPickerViewController`.
    pub fn file_picker(&self, text: &str) -> Result<FilePicker> {
        Ok(FilePicker::new(self.0.mtm, text))
    }

    /// A button that lets the user save contents to a file. Tapping it shows a
    /// `UIDocumentPickerViewController`.
    pub fn file_saver(&self, text: &str) -> Result<FileSaver> {
        Ok(FileSaver::new(self.0.mtm, text))
    }

    /// A transient notification (toast). `message` is the string to show.
    ///
    /// The framework keeps a reference to it, so dropping the return value does not
    /// stop notifications.
    pub fn toast(&self, message: &str) -> Result<Toast> {
        let toast = Toast::new(self.0.mtm, message);
        self.0.toasts.borrow_mut().push(toast.clone());
        Ok(toast)
    }

    /// A modal dialog. `title` is the heading. Backed by
    /// `UIAlertController`.
    ///
    /// The framework keeps a reference to it, so dropping the return value does not
    /// stop notifications.
    pub fn dialog(&self, title: &str) -> Result<Dialog> {
        let d = Dialog::new(self.0.mtm, title);
        self.0.dialogs.borrow_mut().push(d.clone());
        Ok(d)
    }

    /// A modal dialog holding any widget as its content. `title` is the heading.
    /// Backed by a view controller presented as a sheet.
    ///
    /// The framework keeps a reference to it, so dropping the return value does not
    /// stop notifications.
    pub fn sheet(&self, title: &str) -> Result<Sheet> {
        let sheet = Sheet::new(self.0.mtm, title);
        self.0.sheets.borrow_mut().push(sheet.clone());
        Ok(sheet)
    }

    /// Switches the color theme at runtime.
    pub fn set_theme(&self, theme: Theme) -> Result<()> {
        self.0.theme.set(theme);
        if let Some(window) = window::scene_window() {
            window.setOverrideUserInterfaceStyle(window::style_for(theme));
        }
        Ok(())
    }

    /// Returns the currently selected color theme.
    pub fn theme(&self) -> Theme {
        self.0.theme.get()
    }

    /// Which way the app's layout runs (`UIApplication.userInterfaceLayoutDirection`).
    pub fn layout_direction(&self) -> LayoutDirection {
        if UIApplication::sharedApplication(self.0.mtm).userInterfaceLayoutDirection()
            == UIUserInterfaceLayoutDirection::RightToLeft
        {
            LayoutDirection::Rtl
        } else {
            LayoutDirection::Ltr
        }
    }

    /// The OS's preferred languages as BCP 47 tags, most preferred first (`"ja-JP"`,
    /// `"en-US"` and so on). The basis for choosing which translation to show.
    ///
    /// Read from `NSLocale.preferredLanguages`, which follows the per-app language in
    /// the Settings app too. Empty if the OS names none.
    pub fn preferred_languages(&self) -> Vec<String> {
        self.0.languages.get()
    }

    /// Called with the new list when the OS's preferred languages change. Setting it
    /// again replaces the previous closure.
    ///
    /// iOS usually ends the app when the user changes the language, so it is launched
    /// again with the new one instead.
    pub fn on_preferred_languages_change(&self, f: impl FnMut(&[String]) + 'static) {
        self.0.languages.on_change(f);
    }

    /// Called with the files and URLs the app is asked to open: documents opened with
    /// the app from Files or a share sheet, and links with a URL scheme the app's
    /// `Info.plist` claims. Setting it again replaces the previous closure.
    ///
    /// Those given at launch arrive before the UI is built, so they wait and are passed
    /// on the next turn of the run loop after this is set.
    pub fn on_open(&self, f: impl FnMut(&[naui_core::OpenTarget]) + 'static) {
        if self.0.open_requests.on_open(f) {
            let requests = self.0.open_requests.clone();
            self.0
                .tasks
                .spawn(async move { requests.deliver_pending() });
        }
    }

    /// Called when the app comes back to the front from the background
    /// (`sceneWillEnterForeground:`), which is what opening it again amounts to on iOS.
    /// Setting it again replaces the previous closure.
    pub fn on_reopen(&self, f: impl FnMut() + 'static) {
        self.0.open_requests.on_reopen(f);
    }

    /// Hands URLs to the app as the system would. **For tests.**
    #[doc(hidden)]
    pub fn open_urls_for_test(&self, urls: &[&str]) {
        open::open_urls(self, urls);
    }

    /// Reopens the app as coming back from the background would. **For tests.**
    #[doc(hidden)]
    pub fn reopen_for_test(&self) {
        self.0.open_requests.reopen();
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

    /// Notifications shown by the OS, in Notification Center
    /// (`UNUserNotificationCenter`). Not the in-window [`Toast`].
    pub fn desktop_notifications(&self) -> DesktopNotifications {
        DesktopNotifications::new(self.0.tasks.clone())
    }

    /// Opens a URL with the default app (the browser for `https:`, mail for
    /// `mailto:`).
    ///
    /// Opening is left to the OS, so this returns right away. Returns `Err` when the
    /// string cannot be read as a URL (including when it has no scheme). UIKit tells
    /// only later whether anything could open it, so that failure is not reported.
    pub fn open_url(&self, url: &str) -> Result<()> {
        open_url(url)
    }

    /// Reads `url` as [`open_url`](Self::open_url) does, without opening it. For
    /// `naui::testing`, where `open_url` records the URL instead.
    #[doc(hidden)]
    pub fn check_url(&self, url: &str) -> Result<()> {
        parse_url(url).map(drop)
    }

    /// Ends the app.
    ///
    /// iOS has no way to quit an app politely, and Apple asks apps not to offer one:
    /// the process just ends, and to the user it looks as if the app had crashed.
    pub fn quit(&self) {
        exit_app(0);
    }
}

/// Ends the process once the code running now is done.
pub(crate) fn exit_app(code: i32) {
    if let Some(mtm) = MainThreadMarker::new() {
        main_thread::defer(mtm, move || std::process::exit(code));
    }
}

/// [`Ui::open_url`]. A link inside a `Label` opens through the same path.
pub(crate) fn open_url(url: &str) -> Result<()> {
    let parsed = parse_url(url)?;
    let mtm = MainThreadMarker::new()
        .ok_or_else(|| Error::new("open the URL", "call it from the main thread"))?;
    // SAFETY: 選択肢は空で、完了は受け取らない。
    unsafe {
        UIApplication::sharedApplication(mtm).openURL_options_completionHandler(
            &parsed,
            &NSDictionary::new(),
            None,
        );
    }
    Ok(())
}

/// Reads `url` for [`open_url`]. Fails for a string without a scheme.
fn parse_url(url: &str) -> Result<Retained<NSURL>> {
    NSURL::URLWithString(&NSString::from_str(url))
        .filter(|parsed| parsed.scheme().is_some_and(|scheme| scheme.length() > 0))
        .ok_or_else(|| Error::new("open the URL", format!("not a valid URL: {url}")))
}

type BuildFn = Box<dyn FnOnce(&Ui) -> Result<()>>;

/// What the delegates need. UIKit makes them itself from their class, so it cannot be
/// handed to them.
struct App {
    ui: Ui,
    build: Option<BuildFn>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

fn current_ui() -> Option<Ui> {
    APP.with(|app| app.borrow().as_ref().map(|app| app.ui.clone()))
}

define_class!(
    #[unsafe(super(UIResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "NauiAppDelegate"]
    struct AppDelegate;

    unsafe impl NSObjectProtocol for AppDelegate {}

    unsafe impl UIApplicationDelegate for AppDelegate {
        #[unsafe(method(application:didFinishLaunchingWithOptions:))]
        fn did_finish_launching(
            &self,
            _application: &UIApplication,
            _options: Option<&NSDictionary>,
        ) -> bool {
            // 文字の大きさの設定が変わると、どの部品の大きさも変わる。
            // SAFETY: セレクタは通知を 1 つ受け取り、デリゲートはプロセスの終わりまで生きる。
            unsafe {
                NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
                    self,
                    objc2::sel!(contentSizeChanged:),
                    Some(UIContentSizeCategoryDidChangeNotification),
                    None,
                );
            }
            true
        }

        // シーンのデリゲートをここで渡すので、Info.plist に
        // UIApplicationSceneManifest を書かなくてよい。
        #[unsafe(method_id(application:configurationForConnectingSceneSession:options:))]
        fn configuration(
            &self,
            _application: &UIApplication,
            session: &UISceneSession,
            _options: &UISceneConnectionOptions,
        ) -> Retained<UISceneConfiguration> {
            let configuration = UISceneConfiguration::configurationWithName_sessionRole(
                None,
                &session.role(),
                self.mtm(),
            );
            // SAFETY: `UISceneDelegate` を実装したクラス。
            unsafe { configuration.setDelegateClass(Some(SceneDelegate::class())) };
            configuration
        }
    }

    impl AppDelegate {
        #[unsafe(method(buildMenuWithBuilder:))]
        fn build_menu(&self, builder: &ProtocolObject<dyn UIMenuBuilder>) {
            let _: () = unsafe { msg_send![super(self), buildMenuWithBuilder: builder] };
            let main = UIMenuSystem::mainSystem(self.mtm());
            if std::ptr::eq(&*builder.system(), &*main) {
                menu_bar::build_system_menu(self.mtm(), builder);
            }
        }

        #[unsafe(method(nauiMenuCommand:))]
        fn menu_command(&self, command: &UICommand) {
            menu_bar::perform_command(command);
        }

        #[unsafe(method(validateCommand:))]
        fn validate_command(&self, command: &UICommand) {
            // SAFETY: UIKit が渡した、生きているコマンド。
            if unsafe { command.action() } == objc2::sel!(nauiMenuCommand:) {
                menu_bar::validate_command(command);
            } else {
                let _: () = unsafe { msg_send![super(self), validateCommand: command] };
            }
        }

        #[unsafe(method(contentSizeChanged:))]
        fn content_size_changed(&self, _notification: &NSNotification) {
            window::relayout_everything();
        }
    }
);

define_class!(
    #[unsafe(super(UIResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "NauiSceneDelegate"]
    struct SceneDelegate;

    unsafe impl NSObjectProtocol for SceneDelegate {}

    unsafe impl UISceneDelegate for SceneDelegate {
        #[unsafe(method(scene:willConnectToSession:options:))]
        fn will_connect(
            &self,
            scene: &UIScene,
            _session: &UISceneSession,
            options: &UISceneConnectionOptions,
        ) {
            let (Some(scene), Some(ui)) = (scene.downcast_ref::<UIWindowScene>(), current_ui())
            else {
                return;
            };
            window::connect(self.mtm(), scene, ui.theme());
            // 無いときは空の集合という約束だが、実際には nil が返る。
            let contexts: Option<Retained<NSSet<UIOpenURLContext>>> =
                unsafe { msg_send![options, URLContexts] };
            if let Some(contexts) = contexts {
                open::open_contexts(&ui, &contexts);
            }
            // 画面を作るのは最初につながったときだけ。つなぎ直しでは前の窓が戻る。
            let build = APP.with(|app| app.borrow_mut().as_mut().and_then(|app| app.build.take()));
            if let Some(build) = build {
                if let Err(error) = build(&ui) {
                    // `run` から戻れないので、main が Err を返したときと同じように終える。
                    eprintln!("Error: {error:?}");
                    std::process::exit(1);
                }
            }
            window::reveal();
        }

        #[unsafe(method(scene:openURLContexts:))]
        fn open_url_contexts(&self, _scene: &UIScene, contexts: &NSSet<UIOpenURLContext>) {
            if let Some(ui) = current_ui() {
                open::open_contexts(&ui, contexts);
            }
        }

        #[unsafe(method(sceneWillEnterForeground:))]
        fn will_enter_foreground(&self, _scene: &UIScene) {
            // 起動のときにも呼ばれるので、裏へ回ったことがあるときだけ数える。
            if WAS_BACKGROUND.with(|was| was.replace(false)) {
                if let Some(ui) = current_ui() {
                    ui.0.open_requests.reopen();
                }
            }
        }

        #[unsafe(method(sceneDidBecomeActive:))]
        fn scene_did_become_active(&self, _scene: &UIScene) {
            window::set_scene_active(true);
        }

        #[unsafe(method(sceneWillResignActive:))]
        fn scene_will_resign_active(&self, _scene: &UIScene) {
            crate::keys::forget_presses();
            window::set_scene_active(false);
        }

        #[unsafe(method(sceneDidEnterBackground:))]
        fn did_enter_background(&self, _scene: &UIScene) {
            WAS_BACKGROUND.with(|was| was.set(true));
        }
    }
);

thread_local! {
    static WAS_BACKGROUND: Cell<bool> = const { Cell::new(false) };
}

/// Starts the app and builds the UI inside `build`.
///
/// `build` is called once the app's scene has connected. **This function does not
/// return**: `UIApplicationMain` ends only with the process. When `build` fails, the
/// error is written to stderr and the process exits with code 1.
pub fn run<F>(settings: Settings, build: F) -> Result<()>
where
    F: FnOnce(&Ui) -> Result<()> + 'static,
{
    start(settings, build)
}

fn start<F>(settings: Settings, build: F) -> Result<()>
where
    F: FnOnce(&Ui) -> Result<()> + 'static,
{
    let mtm = MainThreadMarker::new()
        .ok_or_else(|| Error::new("start naui", "call it from the main thread"))?;
    // アプリの言語と書字方向は、UIApplication とロケールが最初に使われる前に置く。
    naui_core::set_app_language(settings.language.as_deref());
    if let Some(tag) = settings.language.as_deref() {
        languages::apply_app_language(Some(tag));
    }
    let direction = settings.resolved_layout_direction();
    naui_core::set_app_layout_direction(direction);
    languages::apply_layout_direction(direction);
    let ui = Ui::new(mtm, settings.theme);
    if let Some(targets) = settings.open_targets {
        ui.0.open_requests.open(targets);
    }
    APP.with(|app| {
        *app.borrow_mut() = Some(App {
            ui,
            build: Some(Box::new(build)),
        });
    });
    // 通知のタップで起動したときの応答は、起動を終える前に付けたデリゲートへ届く。
    desktop_notifications::install_delegate();
    UIApplication::main(None, Some(&NSString::from_class(AppDelegate::class())), mtm)
}

/// Starts a `Ui` in test mode and runs the future `start` returns on the app's event
/// loop. **For `naui::testing` only.**
///
/// The other platforms return once the future has finished. `UIApplicationMain` does
/// not, so here the process ends with code 0 unless the future ended it itself.
///
/// In test mode, windows are laid out at the size asked for, even one larger than the
/// screen, and presentations are not animated.
#[doc(hidden)]
pub fn run_until_done_for_test<F, Fut>(start_case: F) -> Result<()>
where
    F: FnOnce(&Ui) -> Fut + 'static,
    Fut: std::future::Future<Output = ()> + 'static,
{
    window::set_testing();
    start(Settings::new("naui").open_targets([]), move |ui| {
        let future = start_case(ui);
        ui.tasks().spawn(async move {
            future.await;
            std::process::exit(0);
        });
        Ok(())
    })
}
