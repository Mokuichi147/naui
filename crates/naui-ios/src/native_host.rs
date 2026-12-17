//! A place for a `UIView` made outside naui (a `UIView` subclass of naui's own).
//!
//! The widget's view is a plain `UIView` of naui's, and the hosted view goes inside
//! it, pinned to its four edges with Auto Layout. naui's size settings and visibility
//! apply to naui's view, and the hosted view only follows it. A view that knows its
//! size (a control, or one with constraints inside) makes the host that size, and one
//! that does not (a view a GPU surface draws into) gets the size naui's layout gives.
//!
//! The size and the scale are reported from `layoutSubviews`, and joining or leaving a
//! window from `didMoveToWindow`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use naui_core::{HostEvents, HostSize, Length, Sizing};
use objc2::rc::Retained;
use objc2::runtime::NSObjectProtocol;
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_core_foundation::CGSize;
use objc2_foundation::{NSArray, NSObject};
use objc2_ui_kit::{
    NSLayoutConstraint, UIResponder, UITraitEnvironment as _, UIView, UIViewNoIntrinsicMetric,
};

use crate::layout::{self, Available, RetainView};
use crate::widgets::Widget;

#[derive(Default)]
struct HostState {
    events: HostEvents,
    /// The size the hosted view asked for when it was last laid out.
    wanted: Cell<Option<(f64, f64)>>,
}

define_class!(
    /// naui's view that the hosted view goes into. Reports its size, scale and
    /// window.
    #[unsafe(super(UIView, UIResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "NauiNativeHostView"]
    #[ivars = HostState]
    struct HostView;

    unsafe impl NSObjectProtocol for HostView {}

    impl HostView {
        #[unsafe(method(layoutSubviews))]
        fn layout_subviews(&self) {
            let _: () = unsafe { msg_send![super(self), layoutSubviews] };
            self.report_size();
            self.follow_hosted_size();
        }

        #[unsafe(method(didMoveToWindow))]
        fn did_move_to_window(&self) {
            let _: () = unsafe { msg_send![super(self), didMoveToWindow] };
            self.ivars().events.report_attached(self.window().is_some());
            self.report_size();
        }
    }
);

impl HostView {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(HostState::default());
        unsafe { msg_send![super(this), init] }
    }

    fn scale(&self) -> f64 {
        // SAFETY: 生きているビューの特性を、メインスレッドで読むだけ。
        let scale = unsafe { self.traitCollection().displayScale() };
        if scale > 0.0 {
            scale
        } else {
            1.0
        }
    }

    fn report_size(&self) {
        let size = self.bounds().size;
        self.ivars()
            .events
            .report_size(HostSize::new(size.width, size.height, self.scale()));
    }

    /// A hosted control that changed what it asks for (a longer title) has UIKit lay
    /// this view out again. Passes that on to naui's layout.
    fn follow_hosted_size(&self) {
        let subviews = self.subviews();
        let wanted = subviews.iter().next().map(|view| {
            let size = view.intrinsicContentSize();
            (size.width, size.height)
        });
        let previous = self.ivars().wanted.replace(wanted);
        if previous.is_some() && previous != wanted {
            // 並べている最中なので、次の番で測り直させる。
            let this = objc2::rc::Weak::new(self);
            crate::main_thread::defer(self.mtm(), move || {
                if let Some(this) = this.load() {
                    layout::invalidate(&this);
                }
            });
        }
    }
}

/// The hosted view and the constraints pinning it to naui's view.
type Hosted = (Retained<UIView>, Vec<Retained<NSLayoutConstraint>>);

struct NativeHostInner {
    native: Retained<HostView>,
    /// The hosted view, with the constraints pinning it.
    hosted: RefCell<Option<Hosted>>,
    /// Whether the app has set a size. Until it has, each axis follows the hosted
    /// view: `Auto`-like where the view has a size of its own, `Fill`-like where it
    /// has none (the same as `Canvas`).
    sized: Cell<bool>,
}

impl Drop for NativeHostInner {
    /// Lets go of the hosted view, taking it out of naui's view if it is still there.
    fn drop(&mut self) {
        if let Some((view, _)) = self.hosted.get_mut().take() {
            layout::detach(&self.native, &view);
        }
    }
}

/// A place for a `UIView` made outside naui.
///
/// Put the view in with [`set_hosted_view`](Self::set_hosted_view). naui places,
/// sizes and shows naui's own view around it, and reports its size and scale
/// ([`on_resize`](Self::on_resize)) and when it joins or leaves a window
/// ([`on_attach`](Self::on_attach)); what the view draws is up to whoever made it.
#[derive(Clone)]
pub struct NativeHost(Rc<NativeHostInner>);

impl Widget for NativeHost {
    fn native_view(&self) -> Retained<UIView> {
        self.0.native.retain_view()
    }
    fn boxed_clone(&self) -> Box<dyn Widget> {
        Box::new(self.clone())
    }
}

crate::widgets::impl_interaction!(NativeHost);

impl NativeHost {
    pub(crate) fn new(mtm: MainThreadMarker) -> Self {
        let this = Self(Rc::new(NativeHostInner {
            native: HostView::new(mtm),
            hosted: RefCell::new(None),
            sized: Cell::new(false),
        }));
        layout::set_shrinks(&this.0.native, true);
        let weak = Rc::downgrade(&this.0);
        layout::set_natural(&this.0.native, move |available| {
            let view = weak.upgrade().and_then(|inner| {
                let hosted = inner.hosted.borrow();
                hosted.as_ref().map(|(view, _)| view.clone())
            });
            view.map_or((0.0, 0.0), |view| {
                let (width, height) = hosted_size(&view, available);
                (width.unwrap_or(0.0), height.unwrap_or(0.0))
            })
        });
        this.follow_hosted();
        this
    }

    /// Sets the size. Each call discards the previous setting.
    ///
    /// It can be called before or after putting the widget into a container. Until it
    /// is called, the host takes the hosted view's own size where it has one, and the
    /// space given where it has none.
    pub fn set_sizing(&self, sizing: Sizing) {
        self.0.sized.set(true);
        layout::apply_sizing(&self.0.native, sizing);
    }

    /// Puts `view` in the host, replacing the view there before (which is taken out
    /// of the host and let go). `None` empties the host. Returns `true`.
    ///
    /// naui pins `view` to the host's four edges with Auto Layout, so it turns off
    /// the view's `translatesAutoresizingMaskIntoConstraints`. A view that is in
    /// another view is moved out of it, as `addSubview:` does. naui keeps a reference
    /// to `view` until it is replaced or the host is dropped; when either happens,
    /// the view is taken out of the host if it is still there.
    ///
    /// For the view of a view controller, adding the controller as a child of the one
    /// around the host is up to the caller.
    pub fn set_hosted_view(&self, view: Option<&UIView>) -> bool {
        let host = &self.0.native;
        let previous = self.0.hosted.borrow_mut().take();
        if let Some((previous, constraints)) = previous {
            if view.is_some_and(|view| std::ptr::eq(view, &*previous)) {
                *self.0.hosted.borrow_mut() = Some((previous, constraints));
                return true;
            }
            layout::detach(host, &previous);
        }
        if let Some(view) = view {
            view.setTranslatesAutoresizingMaskIntoConstraints(false);
            host.addSubview(view);
            let constraints = vec![
                view.leadingAnchor()
                    .constraintEqualToAnchor(&host.leadingAnchor()),
                view.trailingAnchor()
                    .constraintEqualToAnchor(&host.trailingAnchor()),
                view.topAnchor().constraintEqualToAnchor(&host.topAnchor()),
                view.bottomAnchor()
                    .constraintEqualToAnchor(&host.bottomAnchor()),
            ];
            NSLayoutConstraint::activateConstraints(
                &NSArray::from_retained_slice(&constraints),
                host.mtm(),
            );
            *self.0.hosted.borrow_mut() = Some((view.retain_view(), constraints));
        }
        self.0.native.ivars().wanted.set(None);
        self.follow_hosted();
        layout::invalidate(host);
        true
    }

    /// The view put in with [`set_hosted_view`](Self::set_hosted_view), if any.
    pub fn hosted_view(&self) -> Option<Retained<UIView>> {
        self.0
            .hosted
            .borrow()
            .as_ref()
            .map(|(view, _)| view.clone())
    }

    /// Until the app sets a size, fits each axis where the hosted view has a size of
    /// its own, and takes the space given where it has none.
    fn follow_hosted(&self) {
        if self.0.sized.get() {
            return;
        }
        let (width, height) = self
            .hosted_view()
            .map_or((None, None), |view| hosted_size(&view, Available::FREE));
        let length = |size: Option<f64>| size.map_or(Length::Fill, |_| Length::Auto);
        let sizing = Sizing::new().width(length(width)).height(length(height));
        layout::apply_sizing(&self.0.native, sizing);
    }

    /// The current size (width, height) in points. 0 if not laid out yet.
    pub fn size(&self) -> (f64, f64) {
        let size = self.0.native.bounds().size;
        (size.width, size.height)
    }

    /// The display's scale (`UITraitCollection.displayScale`).
    pub fn scale_factor(&self) -> f64 {
        self.0.native.scale()
    }

    /// Called with the new size and scale when either changes. It runs inside UIKit's
    /// layout pass (`layoutSubviews`), when the hosted view already has its new frame.
    pub fn on_resize(&self, f: impl FnMut(HostSize) + 'static) {
        self.0.native.ivars().events.on_resize(f);
    }

    /// Called with `true` when the host joins a window's view tree and `false` when it
    /// leaves it (`didMoveToWindow`).
    pub fn on_attach(&self, f: impl FnMut(bool) + 'static) {
        self.0.native.ivars().events.on_attach(f);
    }

    /// Whether the host is in a window's view tree now.
    pub fn is_attached(&self) -> bool {
        self.0.native.window().is_some()
    }
}

/// How big the hosted view wants to be on each axis. `None` where it has no size of
/// its own.
fn hosted_size(view: &UIView, available: Available) -> (Option<f64>, Option<f64>) {
    let intrinsic = view.intrinsicContentSize();
    // SAFETY: UIKit が持つ定数。
    let none = unsafe { UIViewNoIntrinsicMetric };
    let own = |value: f64| (value != none).then_some(value);
    let (width, height) = (own(intrinsic.width), own(intrinsic.height));
    if width.is_some() && height.is_some() && intrinsic.width <= available.width {
        return (width, height);
    }
    // 幅に入りきらない (折り返す) か、中の制約だけで大きさを決めているビュー。
    let (target, priority) = if available.width.is_finite() && intrinsic.width > available.width {
        (available.width, 999.0)
    } else {
        (0.0, 50.0)
    };
    let fitted = view
        .systemLayoutSizeFittingSize_withHorizontalFittingPriority_verticalFittingPriority(
            CGSize::new(target, 0.0),
            priority,
            50.0,
        );
    let or_own = |fitted: f64, own: Option<f64>| if fitted > 0.0 { Some(fitted) } else { own };
    (or_own(fitted.width, width), or_own(fitted.height, height))
}
