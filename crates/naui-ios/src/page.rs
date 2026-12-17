//! Pages pushed over the content (`PageStack` on iOS).
//!
//! A page goes onto the navigation controller the content is in, as a view
//! controller of its own: UIKit puts the back button in the navigation bar, and
//! swiping from the leading edge goes back, as in Apple's own apps. Where the
//! window has a sidebar that is the content's column, so on an iPhone going back
//! from the page shows the content again, not the sidebar.

use std::cell::{Cell, RefCell};

use objc2::rc::Retained;
use objc2::runtime::NSObjectProtocol;
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_foundation::{NSArray, NSObject, NSString};
use objc2_ui_kit::{
    NSLayoutConstraint, UIColor, UINavigationController, UIResponder, UIView, UIViewController,
};

use naui_core::Padding;

use crate::layout::Host;
use crate::widgets::Widget;

/// Called once when the user leaves a page by going back.
type BackHandler = Box<dyn FnMut()>;

pub struct PageIvars {
    host: Host,
    /// Set once the page leaves the navigation controller, or is about to be taken off
    /// from code: then going back is not the user's.
    gone: Cell<bool>,
    on_back: RefCell<Option<BackHandler>>,
}

define_class!(
    /// The controller of a pushed page.
    #[unsafe(super(UIViewController, UIResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "NauiPageController"]
    #[ivars = PageIvars]
    struct PageController;

    unsafe impl NSObjectProtocol for PageController {}

    impl PageController {
        // 戻るボタン、端からのスワイプ、戻るボタンの長押しの一覧で外れたとき。
        #[unsafe(method(didMoveToParentViewController:))]
        fn did_move(&self, parent: Option<&UIViewController>) {
            let _: () = unsafe { msg_send![super(self), didMoveToParentViewController: parent] };
            if parent.is_some() || self.ivars().gone.replace(true) {
                return;
            }
            // 知らせの中でページを積み直せるよう、借りたまま呼ばない。
            let handler = self.ivars().on_back.borrow_mut().take();
            if let Some(mut handler) = handler {
                handler();
            }
        }
    }
);

/// A page pushed with [`push_page`].
pub struct PushedPage {
    controller: Retained<PageController>,
}

impl PushedPage {
    /// Takes the page off, with any pushed after it, without calling the handler given
    /// to [`push_page`] for any of them.
    pub fn pop(&self) {
        let Some(navigation) = self.controller.navigationController() else {
            self.controller.ivars().gone.set(true);
            return;
        };
        let controllers = navigation.viewControllers();
        let Some(at) = controllers
            .iter()
            .position(|controller| std::ptr::eq(&*controller, as_controller(&self.controller)))
        else {
            self.controller.ivars().gone.set(true);
            return;
        };
        for above in controllers.iter().skip(at) {
            if let Some(page) = above.downcast_ref::<PageController>() {
                page.ivars().gone.set(true);
            }
        }
        if at > 0 {
            let below = controllers.objectAtIndex(at - 1);
            navigation.popToViewController_animated(&below, true);
        }
    }

    /// Whether the page is still in its navigation controller.
    pub fn is_shown(&self) -> bool {
        !self.controller.ivars().gone.get()
    }
}

fn as_controller(controller: &PageController) -> &UIViewController {
    controller
}

/// The navigation controller that `view` is shown in, if any.
fn navigation_of(view: &UIView) -> Option<Retained<UINavigationController>> {
    let mut responder: Option<Retained<UIResponder>> = view.nextResponder();
    while let Some(current) = responder {
        if let Some(controller) = current.downcast_ref::<UIViewController>() {
            if let Some(navigation) = controller.navigationController() {
                return Some(navigation);
            }
        }
        responder = current.nextResponder();
    }
    None
}

/// Pushes `page`, titled `title`, onto the navigation controller `anchor` is shown in.
/// `on_back` is called once if the user goes back from it. `None` when `anchor` is in
/// no navigation controller (not yet in a window, for one).
pub fn push_page(
    anchor: &dyn Widget,
    title: &str,
    page: &dyn Widget,
    on_back: BackHandler,
) -> Option<PushedPage> {
    let mtm = MainThreadMarker::new().expect("pages are pushed on the main thread");
    let navigation = navigation_of(&anchor.native_view())?;
    let host = Host::new(mtm, Padding::default(), true);
    host.set(Some(page));
    let controller = PageController::alloc(mtm).set_ivars(PageIvars {
        host,
        gone: Cell::new(false),
        on_back: RefCell::new(Some(on_back)),
    });
    let controller: Retained<PageController> = unsafe { msg_send![super(controller), init] };
    controller
        .navigationItem()
        .setTitle(Some(&NSString::from_str(title)));
    let view = controller.view().expect("a view controller makes its view");
    view.setBackgroundColor(Some(&UIColor::systemBackgroundColor()));
    let host_view = controller.ivars().host.view().clone();
    host_view.setTranslatesAutoresizingMaskIntoConstraints(false);
    view.addSubview(&host_view);
    let safe = view.safeAreaLayoutGuide();
    // キーボードが出ている間は、その上までをページの場所にする。
    let keyboard = view.keyboardLayoutGuide();
    let edges = [
        host_view
            .leadingAnchor()
            .constraintEqualToAnchor(&safe.leadingAnchor()),
        host_view
            .topAnchor()
            .constraintEqualToAnchor(&safe.topAnchor()),
        host_view
            .trailingAnchor()
            .constraintEqualToAnchor(&safe.trailingAnchor()),
        host_view
            .bottomAnchor()
            .constraintEqualToAnchor(&keyboard.topAnchor()),
    ];
    NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&edges), mtm);
    navigation.pushViewController_animated(&controller, true);
    Some(PushedPage { controller })
}
