//! A list and its detail, side by side or one at a time.
//!
//! UIKit's `UISplitViewController` does this for a whole screen, deciding by the size
//! class. Here the container can be any part of a window and the app says at which
//! width the two fit, so naui-core's [`PanesArrangement`] decides and the panes are
//! plain views:
//!
//! - Side by side, the list pane has the fixed width, a line follows it, and the detail
//!   pane takes the rest.
//! - One at a time, both panes span the whole width and the one not shown is hidden.
//! - While only the detail is shown, a back button (`chevron.backward`, as in a
//!   navigation bar) sits above it.
//!
//! The panes are views naui owns, so hiding them does not touch the visibility the app
//! gives its widgets with `set_visible`.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use naui_core::{ui_strings, Padding, Pane, PanesArrangement, DEFAULT_LIST_PANE_WIDTH};
use objc2::rc::Retained;
use objc2::MainThreadMarker;
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::NSString;
use objc2_ui_kit::{UIButton, UIButtonConfiguration, UIColor, UIControlEvents, UIImage, UIView};

use crate::button::{configured_button, press};
use crate::layout::{self, Arrange, Available, Container, Host, RetainView as _, Size};
use crate::trampoline::{ActionTarget, EventHandler};
use crate::widgets::{impl_widget, Widget};

/// The back button's symbol (SF Symbols).
const BACK_SYMBOL: &str = "chevron.backward";

/// The thickness of the line between the panes.
const LINE: f64 = 1.0;

struct AdaptivePanesInner {
    this: Weak<AdaptivePanesInner>,
    mtm: MainThreadMarker,
    native: Retained<Container>,
    list: Host,
    detail: Host,
    line: Retained<UIView>,
    back: Retained<UIButton>,
    list_width: Cell<f64>,
    /// The breakpoint, the last width, and the pane shown while only one is.
    arrangement: Cell<PanesArrangement>,
    /// Moving the focus out of a pane that got hidden is queued.
    refocusing: Cell<bool>,
    on_back: EventHandler,
    target: RefCell<Option<Retained<ActionTarget>>>,
}

/// A list and its detail, side by side when wide and one at a time when narrow.
#[derive(Clone)]
pub struct AdaptivePanes(Rc<AdaptivePanesInner>);
impl_widget!(AdaptivePanes);

impl AdaptivePanesInner {
    /// The height of the back button above the detail.
    fn back_height(&self) -> f64 {
        layout::measure(&self.back, Available::FREE).1
    }

    /// Hides what is not shown now.
    fn show_state(&self) {
        let arrangement = self.arrangement.get();
        let hide = |view: &UIView, hidden: bool| {
            if view.isHidden() != hidden {
                view.setHidden(hidden);
            }
        };
        let hiding = [
            (
                self.list.view().retain_view(),
                !arrangement.shows(Pane::List),
            ),
            (
                self.detail.view().retain_view(),
                !arrangement.shows(Pane::Detail),
            ),
            (self.back.retain_view(), !arrangement.shows_back()),
        ];
        let loses_focus = hiding.iter().any(|(view, hidden)| {
            *hidden && !view.isHidden() && crate::keys::first_responder_in(view).is_some()
        });
        for (view, hidden) in &hiding {
            hide(view, *hidden);
        }
        hide(&self.line, arrangement.is_collapsed());
        if loses_focus {
            self.refocus_later();
        }
    }

    /// Moves the focus to what is shown, once the layout pass under way is over: the
    /// app may be notified of it.
    fn refocus_later(&self) {
        if self.refocusing.replace(true) {
            return;
        }
        let weak = self.this.clone();
        crate::main_thread::defer(self.mtm, move || {
            let Some(inner) = weak.upgrade() else {
                return;
            };
            inner.refocusing.set(false);
            let focused = [inner.list.view(), inner.detail.view()]
                .into_iter()
                .filter(|view| view.isHidden())
                .find_map(|view| crate::keys::first_responder_in(view));
            let Some(focused) = focused else {
                return;
            };
            let arrangement = inner.arrangement.get();
            let moved = [Pane::Detail, Pane::List].into_iter().any(|pane| {
                arrangement.shows(pane) && crate::interaction::request_focus(inner.pane(pane))
            });
            if !moved {
                focused.resignFirstResponder();
            }
        });
    }

    fn pane(&self, pane: Pane) -> &UIView {
        match pane {
            Pane::List => self.list.view(),
            Pane::Detail => self.detail.view(),
        }
    }
}

impl Arrange for AdaptivePanesInner {
    fn measure(&self, available: Available) -> Size {
        // 問われた幅に置いたときの姿で答える。
        let mut arrangement = self.arrangement.get();
        arrangement.resized(available.width);
        let detail = self.detail.view();
        let list = self.list.view();
        if arrangement.is_collapsed() {
            if arrangement.visible() == Pane::List {
                return layout::measure(list, available);
            }
            let top = self.back_height();
            let size = layout::measure(
                detail,
                Available {
                    height: (available.height - top).max(0.0),
                    ..available
                },
            );
            return (size.0, size.1 + top);
        }
        let list_width = self.list_width.get();
        let first = layout::measure(
            list,
            Available {
                width: list_width,
                exact_width: true,
                ..available
            },
        );
        let second = layout::measure(
            detail,
            Available {
                width: (available.width - list_width - LINE).max(0.0),
                ..available
            },
        );
        (list_width + LINE + second.0, first.1.max(second.1))
    }

    fn arrange(&self, host: &UIView, (width, height): Size) {
        let mut arrangement = self.arrangement.get();
        arrangement.resized(width);
        self.arrangement.set(arrangement);
        self.show_state();
        let rect = |x: f64, y: f64, w: f64, h: f64| {
            CGRect::new(CGPoint::new(x, y), CGSize::new(w.max(0.0), h.max(0.0)))
        };
        if arrangement.is_collapsed() {
            // 隠れているほうも同じ幅で置き続け、折り返しやスクロールの位置を保つ。
            layout::place(host, self.list.view(), rect(0.0, 0.0, width, height));
            let (back_width, top) = layout::measure(&self.back, Available::at_most(width));
            layout::place(host, &self.back, rect(0.0, 0.0, back_width, top));
            layout::place(
                host,
                self.detail.view(),
                rect(0.0, top, width, height - top),
            );
            return;
        }
        let list_width = self.list_width.get().min(width);
        layout::place(host, self.list.view(), rect(0.0, 0.0, list_width, height));
        layout::place(host, &self.line, rect(list_width, 0.0, LINE, height));
        let start = list_width + LINE;
        layout::place(
            host,
            self.detail.view(),
            rect(start, 0.0, width - start, height),
        );
    }
}

impl AdaptivePanes {
    pub(crate) fn new(mtm: MainThreadMarker) -> Self {
        let pane = || {
            let pane = Host::new(mtm, Padding::ZERO, true);
            pane.view().setClipsToBounds(true);
            pane
        };
        let line = UIView::new(mtm);
        line.setUserInteractionEnabled(false);
        line.setBackgroundColor(Some(&UIColor::separatorColor()));
        let configuration = UIButtonConfiguration::plainButtonConfiguration(mtm);
        configuration.setTitle(Some(&NSString::from_str(ui_strings().back)));
        configuration
            .setImage(UIImage::systemImageNamed(&NSString::from_str(BACK_SYMBOL)).as_deref());
        configuration.setImagePadding(4.0);
        let back = configured_button(mtm, &configuration);
        let inner = Rc::new_cyclic(|this: &Weak<AdaptivePanesInner>| AdaptivePanesInner {
            this: this.clone(),
            mtm,
            native: Container::new(mtm),
            list: pane(),
            detail: pane(),
            line,
            back,
            list_width: Cell::new(DEFAULT_LIST_PANE_WIDTH),
            arrangement: Cell::new(PanesArrangement::default()),
            refocusing: Cell::new(false),
            on_back: EventHandler::default(),
            target: RefCell::new(None),
        });
        inner
            .native
            .set_arrange(Rc::downgrade(&inner) as Weak<dyn Arrange>);
        inner.native.addSubview(inner.list.view());
        inner.native.addSubview(&inner.line);
        inner.native.addSubview(inner.detail.view());
        inner.native.addSubview(&inner.back);
        let weak = Rc::downgrade(&inner);
        let target =
            ActionTarget::on_control(&inner.back, UIControlEvents::TouchUpInside, move || {
                if let Some(inner) = weak.upgrade() {
                    AdaptivePanes(inner.clone()).show(Pane::List);
                    inner.on_back.fire();
                }
            });
        *inner.target.borrow_mut() = Some(target);
        inner.show_state();
        Self(inner)
    }

    /// The list pane. Each call replaces it.
    pub fn set_list(&self, child: &dyn Widget) {
        self.0.list.set(Some(child));
    }

    /// The detail pane. Each call replaces it.
    pub fn set_detail(&self, child: &dyn Widget) {
        self.0.detail.set(Some(child));
    }

    /// The narrowest width at which both panes are shown.
    pub fn set_breakpoint(&self, width: f64) {
        self.change(|arrangement| arrangement.set_breakpoint(width));
    }

    pub fn breakpoint(&self) -> f64 {
        self.0.arrangement.get().breakpoint()
    }

    /// The list pane's width while both panes are shown.
    pub fn set_list_width(&self, width: f64) {
        self.0.list_width.set(width.max(0.0));
        layout::invalidate(&self.0.native);
    }

    pub fn list_width(&self) -> f64 {
        self.0.list_width.get()
    }

    /// Whether only one pane is shown.
    pub fn is_collapsed(&self) -> bool {
        self.0.arrangement.get().is_collapsed()
    }

    /// The pane shown while only one is.
    pub fn visible_pane(&self) -> Pane {
        self.0.arrangement.get().visible()
    }

    /// Chooses the pane shown while only one is. `on_back` is not called.
    pub fn show(&self, pane: Pane) {
        self.change(|arrangement| {
            arrangement.show(pane);
        });
    }

    fn change(&self, change: impl FnOnce(&mut PanesArrangement)) {
        let mut arrangement = self.0.arrangement.get();
        change(&mut arrangement);
        self.0.arrangement.set(arrangement);
        self.0.show_state();
        layout::invalidate(&self.0.native);
    }

    /// Goes back to the list as if the user had pressed the back button. Calls
    /// `on_back`, even when the list is already shown.
    pub fn go_back(&self) {
        press(&self.0.back);
    }

    /// Called when the user goes back from the detail to the list.
    pub fn on_back(&self, f: impl FnMut() + 'static) {
        self.0.on_back.put(Box::new(f));
    }

    /// The back button. Public as a backend-specific escape hatch.
    pub fn native_back_button(&self) -> Retained<UIButton> {
        self.0.back.clone()
    }
}
