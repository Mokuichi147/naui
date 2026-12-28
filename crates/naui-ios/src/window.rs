//! Windows, and presenting view controllers.
//!
//! iOS gives an app one `UIWindow` per scene, filling the screen (or the size the
//! user gave it on iPad). So a naui [`Window`] is a view controller: **the first one
//! shown fills the scene, and those shown after it are presented on top** as sheets.
//! Its title, toolbar and menu bar go into a navigation bar.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

use naui_core::{
    ActiveHandler, CloseHandler, CloseResponse, EventResponse, KeyEvent, KeyHandler, KeyTarget,
    Padding, PrintJob, Result, ShortcutHandlers, StateHandler, Theme, WindowPlacement, WindowState,
};
use objc2::rc::Retained;
use objc2::runtime::{NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_core_foundation::CGSize;
use objc2_foundation::{NSArray, NSObject, NSString};
use objc2_ui_kit::{
    NSLayoutConstraint, UIAdaptivePresentationControllerDelegate, UIBarButtonItem,
    UIBarButtonSystemItem, UIColor, UIEvent, UIModalPresentationStyle, UIMutableTraits as _,
    UINavigationController, UIPresentationController, UIResponder, UIUserInterfaceSizeClass,
    UIUserInterfaceStyle, UIView, UIViewController, UIWindow, UIWindowScene,
};

use crate::file_drop::{DropDelegate, FileDropHandler};
use crate::layout::Host;
use crate::menu_bar::MenuBar;
use crate::sidebar::Sidebar;
use crate::toolbar::Toolbar;
use crate::trampoline::{ActionTarget, ValueHandler};
use crate::widgets::Widget;

thread_local! {
    /// The controller at the bottom of the scene, for the life of the scene. It holds
    /// the first window shown.
    static BASE: RefCell<Option<Retained<RootController>>> = const { RefCell::new(None) };
    /// The scene's window. `None` before the scene connects.
    static SCENE_WINDOW: RefCell<Option<Retained<SceneWindow>>> = const { RefCell::new(None) };
    /// The windows being shown, in the order they were shown. The first is the
    /// scene's root.
    static SHOWN: RefCell<Vec<Window>> = const { RefCell::new(Vec::new()) };
    /// The scene is in the foreground and receives events.
    static SCENE_ACTIVE: Cell<bool> = const { Cell::new(false) };
    /// Running under `naui::testing`: windows honor the size asked for, and closing the
    /// last one does not end the app.
    static TESTING: Cell<bool> = const { Cell::new(false) };
}

pub(crate) fn set_testing() {
    TESTING.with(|testing| testing.set(true));
}

pub(crate) fn is_testing() -> bool {
    TESTING.with(Cell::get)
}

/// Under `naui::testing`, the width below which a window has the narrow size class.
const COMPACT_WIDTH: f64 = 500.0;

/// The scene became active, or is about to stop being so.
pub(crate) fn set_scene_active(active: bool) {
    SCENE_ACTIVE.with(|slot| slot.set(active));
    report_shown_active();
}

/// Has every shown window look at whether it is active: another one may have come to
/// the front.
fn report_shown_active() {
    let shown = SHOWN.with(|shown| shown.borrow().clone());
    shown.iter().for_each(Window::report_active_soon);
}

// ------------------------------------------------------------- シーンのウィンドウ

define_class!(
    /// The scene's `UIWindow`. Hardware keys pass through here first.
    #[unsafe(super(UIWindow, UIView, UIResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "NauiSceneWindow"]
    #[ivars = ()]
    struct SceneWindow;

    unsafe impl NSObjectProtocol for SceneWindow {}

    impl SceneWindow {
        #[unsafe(method(sendEvent:))]
        fn send_event(&self, event: &UIEvent) {
            crate::keys::note_presses(event);
            let keys = crate::keys::pressed_keys(event);
            if let Some(window) = active().filter(|_| !keys.is_empty()) {
                let handled = keys
                    .iter()
                    .any(|key| window.send_key(key) == EventResponse::Handled);
                if handled {
                    return;
                }
            }
            let _: () = unsafe { msg_send![super(self), sendEvent: event] };
        }
    }
);

/// Makes the window of a scene that connected, and puts the shown window into it.
pub(crate) fn connect(mtm: MainThreadMarker, scene: &UIWindowScene, theme: Theme) {
    let window = SceneWindow::alloc(mtm).set_ivars(());
    let window: Retained<SceneWindow> =
        unsafe { msg_send![super(window), initWithWindowScene: scene] };
    window.setBackgroundColor(Some(&UIColor::systemBackgroundColor()));
    window.setOverrideUserInterfaceStyle(style_for(theme));
    // 土台は入れ替えない。UIKit は、表示の切り替えの途中で rootViewController が
    // 替わると、出入りの通知の数が合わなくなる。
    let base = RootController::new(mtm);
    window.setRootViewController(Some(&base));
    BASE.with(|slot| *slot.borrow_mut() = Some(base));
    SCENE_WINDOW.with(|slot| *slot.borrow_mut() = Some(window));
    reconcile(mtm);
}

/// Puts the scene's window on screen, once there is something to show.
pub(crate) fn reveal() {
    if let Some(window) = scene_window() {
        window.makeKeyAndVisible();
    }
}

pub(crate) fn scene_window() -> Option<Retained<UIWindow>> {
    SCENE_WINDOW
        .with(|slot| slot.borrow().clone())
        .map(Retained::into_super)
}

pub(crate) fn style_for(theme: Theme) -> UIUserInterfaceStyle {
    match theme {
        Theme::System => UIUserInterfaceStyle::Unspecified,
        Theme::Light => UIUserInterfaceStyle::Light,
        Theme::Dark => UIUserInterfaceStyle::Dark,
    }
}

/// Lays everything out again after something every view depends on changed.
pub(crate) fn relayout_everything() {
    fn mark(view: &UIView) {
        view.invalidateIntrinsicContentSize();
        view.setNeedsLayout();
        view.subviews().iter().for_each(|child| mark(&child));
    }
    crate::layout::forget_measurements();
    if let Some(window) = scene_window() {
        mark(&window);
    }
}

// --------------------------------------------------- ビューコントローラを重ねる

/// The view controller on top of everything presented so far.
fn top_controller() -> Option<Retained<UIViewController>> {
    let mut top = scene_window()?.rootViewController()?;
    while let Some(next) = top.presentedViewController() {
        top = next;
    }
    Some(top)
}

/// The view that floats above everything shown (toasts go there).
pub(crate) fn overlay_view() -> Option<Retained<UIView>> {
    scene_window().map(Retained::into_super)
}

/// The view under everything shown, for the life of the scene.
///
/// Its `keyboardLayoutGuide` follows the keyboard. That of the `UIWindow` itself stays
/// at the origin.
pub(crate) fn base_view() -> Option<Retained<UIView>> {
    BASE.with(|base| base.borrow().as_ref().and_then(|base| base.view()))
}

/// How often a presentation waiting for another one to finish is tried again.
const RETRY: Duration = Duration::from_millis(30);

/// Presents `controller` on top of everything, waiting for a presentation or
/// dismissal that is under way: UIKit refuses to start one during another.
///
/// `wanted` is asked each time before presenting, so that a dialog closed while it
/// waited does not appear.
pub(crate) fn present(
    mtm: MainThreadMarker,
    controller: Retained<UIViewController>,
    wanted: impl Fn() -> bool + 'static,
) {
    present_boxed(mtm, controller, Rc::new(wanted));
}

fn present_boxed(
    mtm: MainThreadMarker,
    controller: Retained<UIViewController>,
    wanted: Rc<dyn Fn() -> bool>,
) {
    if !wanted() {
        return;
    }
    let busy = |controller: &UIViewController| {
        controller.isBeingPresented() || controller.isBeingDismissed()
    };
    let top = top_controller().filter(|top| !busy(top) && !busy(&controller));
    match top {
        Some(top) if controller.presentingViewController().is_none() => {
            top.presentViewController_animated_completion(&controller, !is_testing(), None);
        }
        // もう出ている。
        Some(_) => {}
        None => crate::main_thread::defer_after(mtm, RETRY, move || {
            present_boxed(mtm, controller, wanted);
        }),
    }
}

/// Takes down a controller put up with [`present`], and calls `done` once it is gone.
/// What was presented on top of it goes too.
pub(crate) fn dismiss(
    mtm: MainThreadMarker,
    controller: Retained<UIViewController>,
    done: impl FnOnce() + 'static,
) {
    if controller.isBeingPresented() || controller.isBeingDismissed() {
        crate::main_thread::defer_after(mtm, RETRY, move || dismiss(mtm, controller, done));
        return;
    }
    let Some(presenter) = controller.presentingViewController() else {
        crate::main_thread::defer(mtm, done);
        return;
    };
    let done = Cell::new(Some(done));
    let block = block2::RcBlock::new(move || {
        if let Some(done) = done.take() {
            done();
        }
    });
    presenter.dismissViewControllerAnimated_completion(!is_testing(), Some(&block));
}

// ------------------------------------------------------------------ コントローラ

#[derive(Default)]
struct RootState {
    /// What it shows: the navigation controller, or the sidebar's split view.
    child: RefCell<Option<Retained<UIViewController>>>,
    /// Full screen: the status bar and the home indicator get out of the way.
    immersive: Cell<bool>,
    /// The width what is inside is laid out at under `naui::testing`.
    test_width: Cell<Option<f64>>,
}

define_class!(
    /// The outermost controller of a window. What is inside it can be exchanged (when a
    /// sidebar is attached) while the window is being shown.
    #[unsafe(super(UIViewController, UIResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "NauiWindowController"]
    #[ivars = RootState]
    struct RootController;

    unsafe impl NSObjectProtocol for RootController {}

    impl RootController {
        #[unsafe(method(viewDidLayoutSubviews))]
        fn view_did_layout_subviews(&self) {
            let _: () = unsafe { msg_send![super(self), viewDidLayoutSubviews] };
            let child = self.ivars().child.borrow().clone();
            if let (Some(child), Some(view)) = (child.and_then(|c| c.view()), self.view()) {
                let mut bounds = view.bounds();
                if let Some(width) = self.ivars().test_width.get() {
                    bounds.size.width = width;
                }
                if child.frame() != bounds {
                    child.setFrame(bounds);
                }
            }
        }

        #[unsafe(method_id(childViewControllerForStatusBarHidden))]
        fn child_for_status_bar(&self) -> Option<Retained<UIViewController>> {
            self.child_window()
        }

        #[unsafe(method_id(childViewControllerForHomeIndicatorAutoHidden))]
        fn child_for_home_indicator(&self) -> Option<Retained<UIViewController>> {
            self.child_window()
        }

        #[unsafe(method(prefersStatusBarHidden))]
        fn prefers_status_bar_hidden(&self) -> bool {
            self.ivars().immersive.get()
        }

        #[unsafe(method(prefersHomeIndicatorAutoHidden))]
        fn prefers_home_indicator_auto_hidden(&self) -> bool {
            self.ivars().immersive.get()
        }
    }
);

impl RootController {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(RootState::default());
        unsafe { msg_send![super(this), init] }
    }

    /// The window it holds, when it is the scene's base.
    fn child_window(&self) -> Option<Retained<UIViewController>> {
        let child = self.ivars().child.borrow().clone();
        child.filter(|child| child.downcast_ref::<RootController>().is_some())
    }

    fn clear_content(&self) {
        let previous = self.ivars().child.borrow_mut().take();
        if let Some(previous) = previous {
            remove_child_controller(&previous);
        }
    }

    fn set_content(&self, child: &UIViewController) {
        let same = self
            .ivars()
            .child
            .borrow()
            .as_ref()
            .is_some_and(|current| std::ptr::eq(&**current, child));
        if same {
            return;
        }
        self.clear_content();
        *self.ivars().child.borrow_mut() = Some(objc2::Message::retain(child));
        self.addChildViewController(child);
        if let (Some(view), Some(inner)) = (self.view(), child.view()) {
            inner.setFrame(view.bounds());
            view.addSubview(&inner);
            view.setNeedsLayout();
        }
        child.didMoveToParentViewController(Some(self));
    }
}

fn remove_child_controller(child: &UIViewController) {
    // 別の親へ移ったあとなら、もうこちらのものではない。
    if child.parentViewController().is_none() {
        return;
    }
    child.willMoveToParentViewController(None);
    if let Some(view) = child.viewIfLoaded() {
        view.removeFromSuperview();
    }
    child.removeFromParentViewController();
}

define_class!(
    /// The controller holding the window's content.
    #[unsafe(super(UIViewController, UIResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "NauiContentController"]
    #[ivars = RefCell<Weak<WindowInner>>]
    struct ContentController;

    unsafe impl NSObjectProtocol for ContentController {}

    impl ContentController {
        #[unsafe(method(viewDidLayoutSubviews))]
        fn view_did_layout_subviews(&self) {
            let _: () = unsafe { msg_send![super(self), viewDidLayoutSubviews] };
            if let Some(inner) = self.ivars().borrow().upgrade() {
                Window(inner).laid_out();
            }
        }
    }

    // 下へ引いて閉じられたとき (2 つめ以降の窓)。
    unsafe impl UIAdaptivePresentationControllerDelegate for ContentController {
        #[unsafe(method(presentationControllerShouldDismiss:))]
        fn should_dismiss(&self, _presentation: &UIPresentationController) -> bool {
            self.ivars()
                .borrow()
                .upgrade()
                .is_none_or(|inner| inner.on_close_request.ask() == CloseResponse::Close)
        }

        #[unsafe(method(presentationControllerDidDismiss:))]
        fn did_dismiss(&self, _presentation: &UIPresentationController) {
            if let Some(inner) = self.ivars().borrow().upgrade() {
                Window(inner).forget();
            }
        }
    }
);

// ------------------------------------------------------------------- Window

struct WindowInner {
    mtm: MainThreadMarker,
    root: Retained<RootController>,
    navigation: Retained<UINavigationController>,
    content: Retained<ContentController>,
    host: Host,
    /// The width and height constraints used under `naui::testing`.
    test_size: RefCell<Vec<Retained<NSLayoutConstraint>>>,
    _drop: Retained<DropDelegate>,
    close_target: RefCell<Option<Retained<ActionTarget>>>,
    title: RefCell<String>,
    toolbar: RefCell<Option<Toolbar>>,
    menu_bar: RefCell<Option<MenuBar>>,
    sidebar: RefCell<Option<Sidebar>>,
    key_down: Rc<KeyHandler>,
    shortcuts: Rc<ShortcutHandlers>,
    on_close_request: CloseHandler,
    on_resize: ValueHandler<(f64, f64)>,
    on_file_drop: Rc<FileDropHandler>,
    on_active_change: ActiveHandler,
    on_state_change: StateHandler,
    state: Cell<WindowState>,
    resizable: Cell<bool>,
    min_size: Cell<Option<(f64, f64)>>,
    /// The size asked for. What `size` returns until the window is laid out.
    wanted: Cell<(f64, f64)>,
    /// The size last reported through `on_resize`.
    size: Cell<Option<(f64, f64)>>,
}

/// An app window: the first one shown fills the scene, later ones are presented on
/// top of it.
#[derive(Clone)]
pub struct Window(Rc<WindowInner>);

/// A weak reference to a [`Window`].
#[derive(Clone)]
pub struct WeakWindow(Weak<WindowInner>);

impl WeakWindow {
    /// The window, or `None` once every handle is gone.
    pub fn upgrade(&self) -> Option<Window> {
        self.0.upgrade().map(Window)
    }
}

impl Window {
    /// Creates a weak reference. Capture it when touching the window from its own
    /// notification closures.
    pub fn downgrade(&self) -> WeakWindow {
        WeakWindow(Rc::downgrade(&self.0))
    }

    pub(crate) fn new(mtm: MainThreadMarker, title: &str, width: f64, height: f64) -> Self {
        let content = ContentController::alloc(mtm).set_ivars(RefCell::new(Weak::new()));
        let content: Retained<ContentController> = unsafe { msg_send![super(content), init] };
        let host = Host::new(mtm, Padding::ZERO, true);
        let view = content.view().expect("a view controller makes its view");
        view.setBackgroundColor(Some(&UIColor::systemBackgroundColor()));
        let host_view = host.view().clone();
        host_view.setTranslatesAutoresizingMaskIntoConstraints(false);
        view.addSubview(&host_view);
        let safe = view.safeAreaLayoutGuide();
        // キーボードが出ている間は、その上までを中身の場所にする。
        let keyboard = view.keyboardLayoutGuide();
        let edges = [
            host_view
                .leadingAnchor()
                .constraintEqualToAnchor(&safe.leadingAnchor()),
            host_view
                .topAnchor()
                .constraintEqualToAnchor(&safe.topAnchor()),
        ];
        let far_edges = [
            host_view
                .trailingAnchor()
                .constraintEqualToAnchor(&safe.trailingAnchor()),
            host_view
                .bottomAnchor()
                .constraintEqualToAnchor(&keyboard.topAnchor()),
        ];
        NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&edges), mtm);
        let test_size = if is_testing() {
            // 画面からはみ出すと安全領域は当てにならないので、幅はビューの端までとする。
            let sizes = vec![
                host_view
                    .trailingAnchor()
                    .constraintEqualToAnchor(&view.trailingAnchor()),
                host_view.heightAnchor().constraintEqualToConstant(height),
            ];
            NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&sizes), mtm);
            sizes
        } else {
            NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&far_edges), mtm);
            Vec::new()
        };

        let navigation = UINavigationController::initWithRootViewController(
            UINavigationController::alloc(mtm),
            &content,
        );
        let root = RootController::new(mtm);
        root.set_content(&navigation);
        let on_file_drop: Rc<FileDropHandler> = Rc::default();
        let drop = DropDelegate::attach(&view, on_file_drop.clone());

        let this = Self(Rc::new(WindowInner {
            mtm,
            root,
            navigation,
            content: content.clone(),
            host,
            test_size: RefCell::new(test_size),
            _drop: drop,
            close_target: RefCell::new(None),
            title: RefCell::new(String::new()),
            toolbar: RefCell::new(None),
            menu_bar: RefCell::new(None),
            sidebar: RefCell::new(None),
            key_down: Rc::default(),
            shortcuts: Rc::default(),
            on_close_request: CloseHandler::default(),
            on_resize: ValueHandler::default(),
            on_file_drop,
            on_active_change: ActiveHandler::default(),
            on_state_change: StateHandler::default(),
            state: Cell::new(WindowState::Normal),
            resizable: Cell::new(true),
            min_size: Cell::new(None),
            wanted: Cell::new((width, height)),
            size: Cell::new(None),
        }));
        *content.ivars().borrow_mut() = Rc::downgrade(&this.0);
        this.set_title(title);
        this.apply_test_size();
        this.0
            .root
            .setModalPresentationStyle(UIModalPresentationStyle::FormSheet);
        this.0
            .root
            .setPreferredContentSize(CGSize::new(width, height));
        this
    }

    /// Asked when the user tries to close the window: by swiping it down or with the
    /// close button of its navigation bar. The first window, which fills the scene,
    /// cannot be closed by the user.
    pub fn on_close_request(&self, f: impl FnMut() -> CloseResponse + 'static) {
        self.0.on_close_request.set(f);
    }

    /// Closes the window as the user would, asking
    /// [`on_close_request`](Self::on_close_request) first.
    pub fn request_close(&self) {
        if self.is_shown() && self.0.on_close_request.ask() == CloseResponse::Close {
            self.close();
        }
    }

    /// The size of the content area: what is left beside the bars, the safe area and
    /// the keyboard. Before the window is shown, the size asked for.
    pub fn size(&self) -> (f64, f64) {
        self.0.size.get().unwrap_or(self.0.wanted.get())
    }

    /// Called with the new size of the content area each time it changes.
    pub fn on_resize(&self, f: impl FnMut((f64, f64)) + 'static) {
        self.0.on_resize.put(Box::new(f));
    }

    /// UIKit laid out the content.
    fn laid_out(&self) {
        if !self.is_shown() {
            return;
        }
        let host = self.0.host.view().bounds().size;
        // 横に並んだサイドバーの幅も、窓の大きさに数える (ほかの環境と同じ)。
        let sidebar = self.0.sidebar.borrow().clone();
        let beside = sidebar.map_or(0.0, |sidebar| sidebar.width_beside(self.0.host.view()));
        let size = (host.width + beside, host.height);
        if size.0 <= 0.0 || self.0.size.replace(Some(size)) == Some(size) {
            return;
        }
        // 並べ直しの最中にアプリを呼ばない。
        let weak = self.downgrade();
        crate::main_thread::defer(self.0.mtm, move || {
            if let Some(window) = weak.upgrade() {
                window.0.on_resize.emit(window.size());
            }
        });
    }

    /// Called with files dropped onto the window where no widget takes them.
    pub fn on_file_drop(&self, f: impl FnMut(&[naui_core::FileEntry]) + 'static) {
        self.0.on_file_drop.put(Box::new(f));
    }

    /// Drops `files` onto the window. For tests and automation.
    pub fn drop_files(&self, files: &[naui_core::FileEntry]) {
        crate::file_drop::drop_onto_window(&self.0.on_file_drop, files);
    }

    /// Notified of the keys that no widget took.
    pub fn on_key_down(&self, f: impl FnMut(&KeyEvent) -> EventResponse + 'static) {
        self.0.key_down.set(f);
    }

    /// Runs `f` when `shortcut` is pressed while this window is in front.
    pub fn on_shortcut(&self, shortcut: naui_core::Shortcut, f: impl FnMut() + 'static) {
        self.0.shortcuts.set(shortcut, f);
    }

    /// Removes a shortcut given with [`on_shortcut`](Self::on_shortcut).
    pub fn remove_shortcut(&self, shortcut: naui_core::Shortcut) {
        self.0.shortcuts.remove(shortcut);
    }

    /// Delivers a key as one typed on a hardware keyboard: to the widgets around the
    /// focus, then the window, then the menu bar.
    pub fn send_key(&self, event: &KeyEvent) -> EventResponse {
        self.deliver_key(event, false)
    }

    /// [`send_key`](Self::send_key), and with `composing` also while the IME composes.
    pub(crate) fn deliver_key(&self, event: &KeyEvent, composing: bool) -> EventResponse {
        let target = KeyTarget {
            key_down: Some(self.0.key_down.clone()).filter(|handler| handler.is_set()),
            shortcuts: Some(self.0.shortcuts.clone()).filter(|s| !s.is_empty()),
        };
        let root = scene_window();
        if crate::keys::deliver(root.as_deref().map(|w| &**w), &target, event, composing)
            == EventResponse::Handled
        {
            return EventResponse::Handled;
        }
        let menu_bar = self.0.menu_bar.borrow().clone();
        if menu_bar.is_some_and(|menu_bar| menu_bar.press_shortcut(event)) {
            EventResponse::Handled
        } else {
            EventResponse::Continue
        }
    }

    /// Moves the focus to the next control in the Tab order, the way Tab does.
    /// `true` if it moved to another control.
    ///
    /// UIKit has no call for this, so naui goes through the views that can take the focus,
    /// in the order of each container's children.
    pub fn focus_next(&self) -> bool {
        self.move_focus(true)
    }

    fn move_focus(&self, forward: bool) -> bool {
        if !self.is_shown() {
            return false;
        }
        // 上に出ているシートやポップオーバーは、別のビューコントローラ。その上の
        // 別の窓までは行かない。
        let mut top: Retained<UIViewController> = Retained::into_super(self.0.root.clone());
        while let Some(next) = top.presentedViewController() {
            if next.isBeingDismissed() || next.downcast_ref::<RootController>().is_some() {
                break;
            }
            top = next;
        }
        top.viewIfLoaded()
            .is_some_and(|view| crate::interaction::move_focus(&view, forward))
    }

    /// Moves the focus to the previous control in the Tab order, the way Shift + Tab
    /// does. `true` if it moved to another control.
    pub fn focus_previous(&self) -> bool {
        self.move_focus(false)
    }

    /// The title shown in the navigation bar.
    pub fn set_title(&self, title: &str) {
        *self.0.title.borrow_mut() = title.to_string();
        let title = NSString::from_str(title);
        self.0.content.navigationItem().setTitle(Some(&title));
        // アプリの切り替え画面に出る名前。
        if self.is_first() {
            if let Some(scene) = scene_window().and_then(|window| window.windowScene()) {
                scene.setTitle(Some(&title));
            }
        }
    }

    pub fn title(&self) -> String {
        self.0.title.borrow().clone()
    }

    /// The smallest size the user can give the window. Applies on iPad, where the first
    /// window can be resized; elsewhere the screen decides.
    pub fn set_min_size(&self, width: f64, height: f64) {
        self.0.min_size.set(Some((width, height)));
        self.apply_min_size();
    }

    fn apply_min_size(&self) {
        let Some((width, height)) = self.0.min_size.get().filter(|_| self.is_first()) else {
            return;
        };
        let limits = scene_window()
            .and_then(|window| window.windowScene())
            .and_then(|scene| scene.sizeRestrictions());
        if let Some(limits) = limits {
            limits.setMinimumSize(CGSize::new(width, height));
        }
    }

    /// Asks for a size of the content area.
    ///
    /// The system decides the size of the first window, so nothing changes for it. A
    /// window presented on top follows on iPad; on iPhone it takes the whole width.
    pub fn set_size(&self, width: f64, height: f64) {
        let (width, height) = (width.max(0.0), height.max(0.0));
        self.0.wanted.set((width, height));
        self.0
            .root
            .setPreferredContentSize(CGSize::new(width, height));
        self.apply_test_size();
    }

    /// Under `naui::testing`, lays the window out as if the scene had the size asked
    /// for, size class included.
    fn apply_test_size(&self) {
        let test_size = self.0.test_size.borrow();
        let [_, height] = test_size.as_slice() else {
            return;
        };
        let (width, wanted) = self.0.wanted.get();
        height.setConstant(wanted);
        let root = &self.0.root;
        root.ivars().test_width.set(Some(width));
        root.traitOverrides()
            .setHorizontalSizeClass(if width < COMPACT_WIDTH {
                UIUserInterfaceSizeClass::Compact
            } else {
                UIUserInterfaceSizeClass::Regular
            });
        if let Some(view) = root.viewIfLoaded() {
            view.setNeedsLayout();
        }
    }

    /// Always `None`: iOS does not tell where a window is.
    pub fn position(&self) -> Option<(f64, f64)> {
        None
    }

    /// Does nothing: iOS does not let an app move its window.
    pub fn set_position(&self, x: f64, y: f64) {
        let _ = (x, y);
    }

    /// The size asked for and the state, to be saved.
    pub fn placement(&self) -> WindowPlacement {
        WindowPlacement {
            size: self.size(),
            position: None,
            state: self.state(),
        }
    }

    /// Restores what [`placement`](Self::placement) returned.
    pub fn set_placement(&self, placement: &WindowPlacement) {
        let (width, height) = placement.size;
        self.set_size(width, height);
        self.set_state(placement.state);
    }

    pub fn state(&self) -> WindowState {
        self.0.state.get()
    }

    /// `Fullscreen` hides the navigation bar, the status bar and the home indicator.
    ///
    /// iOS has nothing that corresponds to `Maximized` and `Minimized`, so both are
    /// taken as `Normal`.
    pub fn set_state(&self, state: WindowState) {
        let state = match state {
            WindowState::Fullscreen => WindowState::Fullscreen,
            _ => WindowState::Normal,
        };
        if self.0.state.replace(state) == state {
            return;
        }
        let immersive = state == WindowState::Fullscreen;
        let root = &self.0.root;
        root.ivars().immersive.set(immersive);
        root.setNeedsStatusBarAppearanceUpdate();
        root.setNeedsUpdateOfHomeIndicatorAutoHidden();
        self.0
            .navigation
            .setNavigationBarHidden_animated(immersive, false);
        self.refresh_bars();
        if self.is_shown() {
            self.0.on_state_change.update(state);
        }
    }

    /// Called with the new state when it changes.
    pub fn on_state_change(&self, f: impl FnMut(WindowState) + 'static) {
        self.0.on_state_change.set(f);
    }

    /// Whether this is the window the user is working in: shown, and in front of the
    /// app's other windows and of other apps.
    ///
    /// The scene is active (`sceneDidBecomeActive:`) and this window is the one shown
    /// last, on top of the others. A dialog, a sheet or a popover of the app leaves it
    /// active.
    pub fn is_active(&self) -> bool {
        self.is_visible()
            && self.0.on_active_change.resolve(|| {
                SCENE_ACTIVE.with(Cell::get) && active().is_some_and(|front| front.is_same(self))
            })
    }

    /// Notified when the window becomes active (`true`) or inactive (`false`). Receives
    /// the new [`is_active`](Self::is_active).
    ///
    /// It arrives on the event loop's next turn, so the window may be closed from inside
    /// it. Closing an active window notifies `false` too.
    ///
    /// `sceneWillResignActive:` also comes for what covers the app for a moment, such as
    /// a system alert.
    pub fn on_active_change(&self, f: impl FnMut(bool) + 'static) {
        self.0.on_active_change.set(f);
    }

    /// Makes the window active or inactive whatever the platform says, from now on.
    /// For tests and automation.
    pub fn simulate_active(&self, active: bool) {
        self.0.on_active_change.simulate(active);
        self.report_active_soon();
    }

    /// Reports the activity on the main queue's next turn.
    fn report_active_soon(&self) {
        if !self.0.on_active_change.schedule() {
            return;
        }
        let weak = self.downgrade();
        crate::main_thread::defer(self.0.mtm, move || {
            if let Some(window) = weak.upgrade() {
                window.0.on_active_change.report(window.is_active());
            }
        });
    }

    pub fn is_resizable(&self) -> bool {
        self.0.resizable.get()
    }

    /// Only remembered: the system decides whether the user can resize the window.
    pub fn set_resizable(&self, resizable: bool) {
        self.0.resizable.set(resizable);
    }

    /// Replaces the content. It fills the area between the bars.
    pub fn set_child(&self, child: &dyn Widget) {
        self.0.host.set(Some(child));
    }

    /// Attaches a sidebar. The content is placed beside it, or on top of it where the
    /// screen is narrow.
    pub fn set_sidebar(&self, sidebar: &Sidebar) {
        let previous = self.0.sidebar.borrow_mut().replace(sidebar.clone());
        if let Some(previous) = previous.filter(|previous| !previous.is_same(sidebar)) {
            previous.detach();
        }
        sidebar.attach(&self.0.navigation);
        self.0.root.set_content(&sidebar.controller());
        self.refresh_bars();
    }

    /// Takes the sidebar off.
    pub fn clear_sidebar(&self) {
        let Some(sidebar) = self.0.sidebar.borrow_mut().take() else {
            return;
        };
        sidebar.detach();
        self.0.root.set_content(&self.0.navigation);
        self.refresh_bars();
    }

    /// Attaches a toolbar: to the navigation bar, or along the bottom edge when it has
    /// more items than fit there.
    pub fn set_toolbar(&self, toolbar: &Toolbar) {
        toolbar.attach(Some(self.downgrade()));
        let previous = self.0.toolbar.borrow_mut().replace(toolbar.clone());
        if let Some(previous) = previous.filter(|previous| !previous.is_same(toolbar)) {
            previous.attach(None);
        }
        self.refresh_bars();
    }

    /// Takes the toolbar off.
    pub fn clear_toolbar(&self) {
        let previous = self.0.toolbar.borrow_mut().take();
        if let Some(previous) = previous {
            previous.attach(None);
        }
        self.refresh_bars();
    }

    /// Attaches a menu bar: a menu button in the navigation bar, and the menu bar of
    /// the system where there is one (iPad).
    pub fn set_menu_bar(&self, menu_bar: &MenuBar) {
        menu_bar.attach(Some(self.downgrade()));
        let previous = self.0.menu_bar.borrow_mut().replace(menu_bar.clone());
        if let Some(previous) = previous.filter(|previous| !previous.is_same(menu_bar)) {
            previous.attach(None);
        }
        self.refresh_bars();
        crate::menu_bar::rebuild_system_menu(self.0.mtm);
    }

    /// Takes the menu bar off.
    pub fn clear_menu_bar(&self) {
        let previous = self.0.menu_bar.borrow_mut().take();
        if let Some(previous) = previous {
            previous.attach(None);
        }
        self.refresh_bars();
        crate::menu_bar::rebuild_system_menu(self.0.mtm);
    }

    /// The menu bar attached to it.
    pub(crate) fn menu_bar(&self) -> Option<MenuBar> {
        self.0.menu_bar.borrow().clone()
    }

    /// Puts the close button, the menu button and the toolbar's items into the bars
    /// again.
    pub(crate) fn refresh_bars(&self) {
        let mtm = self.0.mtm;
        let item = self.0.content.navigationItem();
        let leading: Vec<Retained<UIBarButtonItem>> = if self.is_shown() && !self.is_first() {
            vec![self.close_button(mtm)]
        } else {
            Vec::new()
        };
        item.setLeftItemsSupplementBackButton(true);
        item.setLeftBarButtonItems(Some(&NSArray::from_retained_slice(&leading)));

        // 右端から並べる。
        let mut trailing = Vec::new();
        if let Some(menu) = self.0.menu_bar.borrow().as_ref() {
            trailing.push(menu.bar_button());
        }
        let toolbar = self.0.toolbar.borrow().clone();
        let mut bottom = Vec::new();
        if let Some(toolbar) = toolbar {
            if toolbar.fits_navigation_bar(&self.0.root) {
                let mut items = toolbar.bar_items();
                items.reverse();
                trailing.extend(items);
            } else {
                bottom = toolbar.bottom_items(mtm);
            }
        }
        item.setRightBarButtonItems(Some(&NSArray::from_retained_slice(&trailing)));
        let immersive = self.0.state.get() == WindowState::Fullscreen;
        self.0
            .navigation
            .setToolbarHidden_animated(bottom.is_empty() || immersive, false);
        let bottom = NSArray::from_retained_slice(&bottom);
        self.0
            .content
            .setToolbarItems_animated(Some(&bottom), false);
    }

    fn close_button(&self, mtm: MainThreadMarker) -> Retained<UIBarButtonItem> {
        let weak = self.downgrade();
        let target = ActionTarget::new(mtm, move || {
            if let Some(window) = weak.upgrade() {
                window.request_close();
            }
        });
        // SAFETY: `invoke:` は送り手を 1 つ受け取るアクションで、的は窓が持ち続ける。
        let button = unsafe {
            UIBarButtonItem::initWithBarButtonSystemItem_target_action(
                UIBarButtonItem::alloc(mtm),
                UIBarButtonSystemItem::Close,
                Some(&target),
                Some(objc2::sel!(invoke:)),
            )
        };
        *self.0.close_target.borrow_mut() = Some(target);
        button
    }

    fn is_same(&self, other: &Window) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }

    fn is_shown(&self) -> bool {
        SHOWN.with(|shown| shown.borrow().iter().any(|window| window.is_same(self)))
    }

    fn is_first(&self) -> bool {
        SHOWN.with(|shown| {
            shown
                .borrow()
                .first()
                .is_some_and(|window| window.is_same(self))
        })
    }

    /// Shows the window.
    pub fn show(&self) {
        if !self.is_shown() {
            SHOWN.with(|shown| shown.borrow_mut().push(self.clone()));
            self.0.on_state_change.reset(self.state());
            report_shown_active();
            reconcile(self.0.mtm);
        }
    }

    /// Closes the window without asking. Closing the last one ends the app, as on the
    /// other platforms.
    pub fn close(&self) {
        if !self.is_shown() {
            return;
        }
        let mtm = self.0.mtm;
        if let Some(view) = self.0.root.viewIfLoaded() {
            view.endEditing(true);
        }
        let first = self.is_first();
        SHOWN.with(|shown| shown.borrow_mut().retain(|window| !window.is_same(self)));
        self.report_active_soon();
        report_shown_active();
        self.0.size.set(None);
        if first {
            // 上に重なっている窓は、ひとつが土台へ降りてから載せ直す。
            let above = scene_window()
                .and_then(|window| window.rootViewController())
                .and_then(|root| root.presentedViewController());
            match above {
                Some(above) => dismiss(mtm, above, move || reconcile(mtm)),
                None => reconcile(mtm),
            }
        } else {
            let root: Retained<UIViewController> = Retained::into_super(self.0.root.clone());
            dismiss(mtm, root, move || reconcile(mtm));
        }
        quit_if_empty(mtm);
    }

    /// The user closed it; UIKit has already taken it down.
    fn forget(&self) {
        SHOWN.with(|shown| shown.borrow_mut().retain(|window| !window.is_same(self)));
        self.report_active_soon();
        report_shown_active();
        self.0.size.set(None);
        crate::menu_bar::rebuild_system_menu(self.0.mtm);
        quit_if_empty(self.0.mtm);
    }

    /// Whether the window is being shown.
    pub fn is_visible(&self) -> bool {
        self.is_shown()
    }

    /// Changes the color theme of this window only.
    pub fn set_theme(&self, theme: Theme) -> Result<()> {
        self.0.root.setOverrideUserInterfaceStyle(style_for(theme));
        Ok(())
    }

    /// Shows the print options for `job` (`UIPrintInteractionController`). Returns
    /// at once; the job's `on_finish` is called when the print is over.
    ///
    /// `Err` where the device cannot print, or while another print is in progress.
    pub fn print(&self, job: &PrintJob) -> Result<()> {
        crate::print::print(self.0.mtm, job)
    }

    /// The window's outermost view controller. Public as a backend-specific escape
    /// hatch.
    pub fn native_view_controller(&self) -> Retained<UIViewController> {
        Retained::into_super(self.0.root.clone())
    }

    /// The `UIWindow` it is shown in. `None` while it is not shown.
    pub fn native_window(&self) -> Option<Retained<UIWindow>> {
        scene_window().filter(|_| self.is_shown())
    }
}

/// Ends the app when the last window is gone.
fn quit_if_empty(mtm: MainThreadMarker) {
    if is_testing() {
        return;
    }
    // 閉じた直後に次の窓を出すアプリのために、一拍おいて見直す。
    crate::main_thread::defer(mtm, || {
        if SHOWN.with(|shown| shown.borrow().is_empty()) {
            crate::exit_app(0);
        }
    });
}

/// Makes what is on screen match the windows being shown.
fn reconcile(mtm: MainThreadMarker) {
    let Some(scene) = scene_window() else {
        return;
    };
    let shown = SHOWN.with(|shown| shown.borrow().clone());
    let Some(base) = BASE.with(|base| base.borrow().clone()) else {
        return;
    };
    match shown.first() {
        Some(window) => {
            let root = &window.0.root;
            if root.presentingViewController().is_some() {
                return; // 下ろし終わったら、もう一度呼ばれる。
            }
            base.set_content(root);
        }
        None => base.clear_content(),
    }
    for (index, window) in shown.iter().enumerate() {
        if index == 0 {
            window.set_title(&window.title());
            window.apply_min_size();
        } else {
            let controller: Retained<UIViewController> =
                Retained::into_super(window.0.root.clone());
            if let Some(presentation) = controller.presentationController() {
                // SAFETY: デリゲートは窓が持ち続ける。
                unsafe {
                    presentation.setDelegate(Some(ProtocolObject::from_ref(&*window.0.content)));
                }
            }
            let weak = window.downgrade();
            present(mtm, controller, move || {
                weak.upgrade().is_some_and(|window| window.is_shown())
            });
        }
        window.refresh_bars();
    }
    crate::menu_bar::rebuild_system_menu(mtm);
    if is_testing() {
        scene.layoutIfNeeded();
    }
}

/// The window in front.
pub(crate) fn active() -> Option<Window> {
    SHOWN.with(|shown| shown.borrow().last().cloned())
}

/// The file drop closure of the window `view` is in.
pub(crate) fn file_drop_handler_of(view: &UIView) -> Option<Rc<FileDropHandler>> {
    SHOWN.with(|shown| {
        shown
            .borrow()
            .iter()
            .find(|window| {
                // 画面へ出る前でも、中身はこのビューの下にある。
                window
                    .0
                    .content
                    .viewIfLoaded()
                    .is_some_and(|content| view.isDescendantOfView(&content))
            })
            .map(|window| window.0.on_file_drop.clone())
    })
}
