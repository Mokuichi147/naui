//! Dialogs with arbitrary content (a presented view controller).
//!
//! UIKit's modal for arbitrary content is a view controller presented as a **sheet**.
//! The title and the buttons go into a navigation bar, as in Apple's own apps: cancel
//! at the leading edge, the primary action at the trailing edge, and the secondary
//! action in a toolbar along the bottom.
//!
//! The sheet is as tall as its content (a custom detent of
//! `UISheetPresentationController` on iPhone, `preferredContentSize` on iPad), and up
//! to as tall as the screen allows. Swiping it down closes it as a cancel.

use std::cell::{Cell, RefCell};
use std::ptr::NonNull;
use std::rc::{Rc, Weak};
use std::time::Duration;

use naui_core::{
    default_response, DialogButtons, DialogResponse, EnabledButtons, Padding, SHEET_MIN_WIDTH,
};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_core_foundation::{CGFloat, CGSize};
use objc2_foundation::{NSArray, NSObject, NSString};
use objc2_ui_kit::{
    NSLayoutConstraint, UIAdaptivePresentationControllerDelegate, UIBarButtonItem,
    UIBarButtonItemStyle, UIColor, UIKeyCommand, UIKeyInputEscape, UIKeyModifierFlags,
    UIModalPresentationStyle, UINavigationController, UIPresentationController, UIResponder,
    UISheetPresentationController, UISheetPresentationControllerDetent,
    UISheetPresentationControllerDetentResolutionContext, UIViewController,
};

use crate::layout::Host;
use crate::trampoline::{ActionTarget, ValueHandler};
use crate::widgets::Widget;

/// The least room the toolbar with the secondary action takes.
const TOOLBAR_HEIGHT: f64 = 54.0;

/// The margin between the sheet's edge and its contents.
const MARGIN: f64 = 20.0;
/// How often a closing that has to wait for a transition is tried again.
const RETRY: Duration = Duration::from_millis(30);

define_class!(
    /// The controller holding a sheet's content.
    #[unsafe(super(UIViewController, UIResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "NauiSheetController"]
    #[ivars = RefCell<Weak<SheetInner>>]
    struct SheetController;

    unsafe impl NSObjectProtocol for SheetController {}

    impl SheetController {
        #[unsafe(method(viewDidLayoutSubviews))]
        fn view_did_layout_subviews(&self) {
            let _: () = unsafe { msg_send![super(self), viewDidLayoutSubviews] };
            if let Some(sheet) = self.sheet() {
                sheet.follow_content();
            }
        }

        #[unsafe(method(nauiCancel:))]
        fn cancel(&self, _sender: Option<&AnyObject>) {
            if let Some(sheet) = self.sheet() {
                sheet.finish(DialogResponse::Cancel);
            }
        }

        #[unsafe(method(nauiDefault:))]
        fn default(&self, _sender: Option<&AnyObject>) {
            if let Some(sheet) = self.sheet() {
                if let Some(role) = default_response(&sheet.buttons().resolved()) {
                    sheet.press(role);
                }
            }
        }
    }

    unsafe impl UIAdaptivePresentationControllerDelegate for SheetController {
        // 下へ引いて閉じられた。UIKit がもう下ろしている。
        #[unsafe(method(presentationControllerDidDismiss:))]
        fn did_dismiss(&self, _presentation: &UIPresentationController) {
            if let Some(sheet) = self.sheet() {
                if sheet.0.open.replace(false) {
                    sheet.0.on_response.emit(DialogResponse::Cancel);
                }
            }
        }
    }
);

impl SheetController {
    fn sheet(&self) -> Option<Sheet> {
        self.ivars().borrow().upgrade().map(Sheet)
    }
}

/// A button in one of the bars, with the target relaying its taps.
struct SheetButton {
    role: DialogResponse,
    native: Retained<UIBarButtonItem>,
    /// `UIBarButtonItem`'s target is weak, so it is held here.
    _target: Retained<ActionTarget>,
}

struct SheetInner {
    mtm: MainThreadMarker,
    navigation: Retained<UINavigationController>,
    controller: Retained<SheetController>,
    host: Host,
    title: RefCell<String>,
    button_views: RefCell<Vec<SheetButton>>,
    buttons: RefCell<DialogButtons>,
    enabled: Cell<EnabledButtons>,
    open: Cell<bool>,
    /// The size last asked for the content.
    wanted: Rc<Cell<(f64, f64)>>,
    on_response: ValueHandler<DialogResponse>,
    /// The answer [`Sheet::respond`] keeps for the next time it opens.
    pending: Cell<Option<DialogResponse>>,
}

/// A modal dialog with arbitrary content (a sheet).
///
/// It is not a widget, so it does not go into containers (the same as `Window`).
/// [`crate::Ui`] holds the sheets it creates, so dropping the return value does not
/// stop notifications.
#[derive(Clone)]
pub struct Sheet(Rc<SheetInner>);

impl Sheet {
    pub(crate) fn new(mtm: MainThreadMarker, title: &str) -> Self {
        let controller = SheetController::alloc(mtm).set_ivars(RefCell::new(Weak::new()));
        let controller: Retained<SheetController> = unsafe { msg_send![super(controller), init] };
        let host = Host::new(mtm, Padding::all(MARGIN), true);
        if let Some(view) = controller.view() {
            view.setBackgroundColor(Some(&UIColor::systemBackgroundColor()));
            let inner = host.view();
            inner.setTranslatesAutoresizingMaskIntoConstraints(false);
            view.addSubview(inner);
            let safe = view.safeAreaLayoutGuide();
            NSLayoutConstraint::activateConstraints(
                &NSArray::from_retained_slice(&[
                    inner
                        .leadingAnchor()
                        .constraintEqualToAnchor(&safe.leadingAnchor()),
                    inner
                        .trailingAnchor()
                        .constraintEqualToAnchor(&safe.trailingAnchor()),
                    inner.topAnchor().constraintEqualToAnchor(&safe.topAnchor()),
                    // キーボードが出ている間は、その上までを中身の場所にする。
                    inner
                        .bottomAnchor()
                        .constraintEqualToAnchor(&view.keyboardLayoutGuide().topAnchor()),
                ]),
                mtm,
            );
        }
        for (input, action) in [
            // SAFETY: UIKit が持つ定数の文字列。
            (unsafe { UIKeyInputEscape }, sel!(nauiCancel:)),
            (&*NSString::from_str("\r"), sel!(nauiDefault:)),
        ] {
            // SAFETY: どちらのセレクタも送り手を 1 つ受け取り、コントローラが持つ。
            let command = unsafe {
                UIKeyCommand::keyCommandWithInput_modifierFlags_action(
                    input,
                    UIKeyModifierFlags::empty(),
                    action,
                    mtm,
                )
            };
            controller.addKeyCommand(&command);
        }
        let navigation = UINavigationController::initWithRootViewController(
            UINavigationController::alloc(mtm),
            &controller,
        );
        navigation.setModalPresentationStyle(UIModalPresentationStyle::FormSheet);
        let this = Self(Rc::new(SheetInner {
            mtm,
            navigation,
            controller: controller.clone(),
            host,
            title: RefCell::new(String::new()),
            button_views: RefCell::new(Vec::new()),
            buttons: RefCell::new(DialogButtons::new()),
            enabled: Cell::new(EnabledButtons::default()),
            open: Cell::new(false),
            wanted: Rc::new(Cell::new((0.0, 0.0))),
            on_response: ValueHandler::default(),
            pending: Cell::new(None),
        }));
        *controller.ivars().borrow_mut() = Rc::downgrade(&this.0);
        this.set_title(title);
        this.rebuild_buttons();
        this
    }

    /// The heading, shown in the navigation bar. An empty string shows none.
    pub fn set_title(&self, title: &str) {
        *self.0.title.borrow_mut() = title.to_string();
        self.0
            .controller
            .navigationItem()
            .setTitle(Some(&NSString::from_str(title)));
    }

    pub fn title(&self) -> String {
        self.0.title.borrow().clone()
    }

    /// The content. Each call replaces it.
    pub fn set_child(&self, child: &dyn Widget) {
        self.0.host.set(Some(child));
    }

    /// The buttons to show. With none specified, only "OK" is shown.
    pub fn set_buttons(&self, buttons: DialogButtons) {
        *self.0.buttons.borrow_mut() = buttons;
        self.rebuild_buttons();
    }

    pub fn buttons(&self) -> DialogButtons {
        self.0.buttons.borrow().clone()
    }

    /// Enables or disables the button for `response`. The cancel button cannot be
    /// disabled.
    pub fn set_button_enabled(&self, response: DialogResponse, enabled: bool) {
        let mut state = self.0.enabled.get();
        state.set(response, enabled);
        self.0.enabled.set(state);
        for button in self.0.button_views.borrow().iter() {
            button.native.setEnabled(state.get(button.role));
        }
    }

    pub fn is_button_enabled(&self, response: DialogResponse) -> bool {
        self.0.enabled.get().get(response)
    }

    /// Puts the buttons into the bars: the default one at the trailing edge, cancel at
    /// the leading edge, and the secondary one at the bottom.
    fn rebuild_buttons(&self) {
        let mtm = self.0.mtm;
        let buttons = self.0.buttons.borrow().resolved();
        let default = default_response(&buttons);
        let enabled = self.0.enabled.get();
        let (mut leading, mut trailing, mut bottom) = (Vec::new(), Vec::new(), Vec::new());
        let mut views = Vec::new();
        for (role, label) in buttons.in_order(&[
            DialogResponse::Cancel,
            DialogResponse::Secondary,
            DialogResponse::Primary,
        ]) {
            let weak = Rc::downgrade(&self.0);
            let target = ActionTarget::new(mtm, move || {
                if let Some(inner) = weak.upgrade() {
                    Sheet(inner).finish(role);
                }
            });
            let style = if Some(role) == default {
                UIBarButtonItemStyle::Prominent
            } else {
                UIBarButtonItemStyle::Plain
            };
            // SAFETY: `invoke:` は送り手を 1 つ受け取るアクションで、的は持ち続ける。
            let native = unsafe {
                UIBarButtonItem::initWithTitle_style_target_action(
                    UIBarButtonItem::alloc(mtm),
                    Some(&NSString::from_str(&label)),
                    style,
                    Some(&target),
                    Some(sel!(invoke:)),
                )
            };
            native.setEnabled(enabled.get(role));
            if Some(role) == default {
                trailing.push(native.clone());
            } else if role == DialogResponse::Cancel {
                leading.push(native.clone());
            } else {
                bottom.push(native.clone());
            }
            views.push(SheetButton {
                role,
                native,
                _target: target,
            });
        }
        let item = self.0.controller.navigationItem();
        item.setLeftBarButtonItems(Some(&NSArray::from_retained_slice(&leading)));
        item.setRightBarButtonItems(Some(&NSArray::from_retained_slice(&trailing)));
        self.0
            .navigation
            .setToolbarHidden_animated(bottom.is_empty(), false);
        self.0
            .controller
            .setToolbarItems_animated(Some(&NSArray::from_retained_slice(&bottom)), false);
        *self.0.button_views.borrow_mut() = views;
    }

    /// Called with the reason when the user closes it. Setting it again replaces the
    /// previous closure. Swiping the sheet down counts as [`DialogResponse::Cancel`].
    ///
    /// Not called when it is closed with [`Sheet::close`].
    pub fn on_response(&self, f: impl FnMut(DialogResponse) + 'static) {
        self.0.on_response.put(Box::new(f));
    }

    /// Presents it on top of everything shown. It returns right away.
    ///
    /// Does nothing if it is already open, or while no window is shown.
    pub fn open(&self) {
        if self.0.open.get() || crate::window::active().is_none() {
            return;
        }
        self.0.open.set(true);
        self.measure();
        let weak = Rc::downgrade(&self.0);
        let controller: Retained<UIViewController> =
            Retained::into_super(self.0.navigation.clone());
        crate::window::present(self.0.mtm, controller, move || {
            let Some(inner) = weak.upgrade().filter(|inner| inner.open.get()) else {
                return false;
            };
            Sheet(inner).prepare();
            true
        });
        if let Some(response) = self.0.pending.take() {
            // 利用者と同じく、`open` が戻ってから押す。
            let weak = Rc::downgrade(&self.0);
            crate::main_thread::defer(self.0.mtm, move || {
                if let Some(inner) = weak.upgrade() {
                    Sheet(inner).press(response);
                }
            });
        }
    }

    /// Sets up the presentation. UIKit makes a new presentation controller each time, so
    /// this runs right before each presentation.
    fn prepare(&self) {
        let navigation = &self.0.navigation;
        if navigation.presentingViewController().is_some() {
            return; // まだ前の分を下ろしている。
        }
        let Some(presentation) = navigation.presentationController() else {
            return;
        };
        // SAFETY: デリゲートはこのシートが持ち続ける。
        unsafe {
            presentation.setDelegate(Some(ProtocolObject::from_ref(&*self.0.controller)));
        }
        if let Some(sheet) = presentation.downcast_ref::<UISheetPresentationController>() {
            let wanted = self.0.wanted.clone();
            let resolver = block2::RcBlock::new(
                move |_: NonNull<
                    ProtocolObject<dyn UISheetPresentationControllerDetentResolutionContext>,
                >|
                      -> CGFloat {
                    // 入る高さを超えた分は UIKit が切り詰める。
                    wanted.get().1
                },
            );
            let detent = UISheetPresentationControllerDetent::customDetentWithIdentifier_resolver(
                None, &resolver, self.0.mtm,
            );
            sheet.setDetents(&NSArray::from_retained_slice(&[detent]));
        }
    }

    /// Asks the content for its size. `true` if it changed.
    fn measure(&self) -> bool {
        let width = match self.0.host.view().bounds().size.width {
            laid_out if laid_out > 0.0 => laid_out,
            _ => crate::window::scene_window()
                .map_or(SHEET_MIN_WIDTH, |window| window.bounds().size.width),
        };
        let (content_width, content_height) = self.0.host.wanted(width);
        let navigation = &self.0.navigation;
        let mut height = content_height + navigation.navigationBar().frame().size.height.max(44.0);
        if !navigation.isToolbarHidden() {
            // iOS 26 からはツールバーの frame が画面全体なので、欲しい高さを訊く。
            let room = CGSize::new(width, f64::MAX);
            height += navigation.toolbar().map_or(TOOLBAR_HEIGHT, |bar| {
                bar.sizeThatFits(room).height.clamp(TOOLBAR_HEIGHT, 100.0)
            });
        }
        let wanted = (content_width.max(SHEET_MIN_WIDTH), height.ceil());
        self.0.wanted.replace(wanted) != wanted
    }

    /// Makes the sheet follow a content that grew or shrank.
    fn follow_content(&self) {
        if !self.0.open.get() || !self.measure() {
            return;
        }
        let (width, height) = self.0.wanted.get();
        self.0
            .controller
            .setPreferredContentSize(CGSize::new(width, height));
        let presentation = self.0.navigation.presentationController();
        if let Some(sheet) = presentation
            .as_deref()
            .and_then(|it| it.downcast_ref::<UISheetPresentationController>())
        {
            sheet.invalidateDetents();
        }
    }

    /// Closes it. `on_response` is not called. Does nothing if it is not open.
    pub fn close(&self) {
        if self.0.open.replace(false) {
            take_down(&self.0);
        }
    }

    /// Answers it the way the user does, by pressing the button for `response`, so
    /// `on_response` is called with it (for tests and automation). Nothing happens if
    /// it has no such button or the button is disabled.
    ///
    /// If it is not open, the answer is kept and given right after it next opens.
    pub fn respond(&self, response: DialogResponse) {
        if self.0.open.get() {
            self.press(response);
        } else {
            self.0.pending.set(Some(response));
        }
    }

    fn press(&self, response: DialogResponse) {
        let can_press = self
            .0
            .button_views
            .borrow()
            .iter()
            .any(|button| button.role == response && button.native.isEnabled());
        if can_press {
            self.finish(response);
        }
    }

    /// Closes it and notifies `response`, as a tap on that button does. Does nothing if
    /// it is not open.
    fn finish(&self, response: DialogResponse) {
        if self.0.open.replace(false) {
            take_down(&self.0);
            self.0.on_response.emit(response);
        }
    }

    /// Whether it is open.
    pub fn is_open(&self) -> bool {
        self.0.open.get()
    }

    /// The presented navigation controller. Public as a backend-specific escape hatch.
    pub fn native_navigation_controller(&self) -> Retained<UINavigationController> {
        self.0.navigation.clone()
    }
}

/// Dismisses the sheet, once the transition under way (if any) is over. Opened again in
/// the meantime, it stays.
fn take_down(inner: &Rc<SheetInner>) {
    if inner.open.get() {
        return;
    }
    let navigation = &inner.navigation;
    if navigation.isBeingPresented() {
        let weak = Rc::downgrade(inner);
        crate::main_thread::defer_after(inner.mtm, RETRY, move || {
            if let Some(inner) = weak.upgrade() {
                take_down(&inner);
            }
        });
    } else if !navigation.isBeingDismissed() {
        crate::window::dismiss(inner.mtm, Retained::into_super(navigation.clone()), || {});
    }
}
