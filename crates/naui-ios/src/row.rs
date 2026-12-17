//! A row of views making up one widget (a switch and its label, a field and its
//! button).

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use objc2::rc::Retained;
use objc2::MainThreadMarker;
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_ui_kit::UIView;

use crate::layout::{self, Arrange, Available, Container, RetainView, Size};

struct Part {
    view: Retained<UIView>,
    /// Takes the width the others leave.
    stretches: bool,
}

struct RowInner {
    native: Retained<Container>,
    parts: RefCell<Vec<Part>>,
    spacing: Cell<f64>,
}

/// Lays views out from the leading edge, centered vertically.
pub(crate) struct Row(Rc<RowInner>);

impl Row {
    pub(crate) fn new(mtm: MainThreadMarker, spacing: f64) -> Self {
        let inner = Rc::new(RowInner {
            native: Container::new(mtm),
            parts: RefCell::new(Vec::new()),
            spacing: Cell::new(spacing),
        });
        inner
            .native
            .set_arrange(Rc::downgrade(&inner) as Weak<dyn Arrange>);
        layout::set_shrinks(&inner.native, false);
        Self(inner)
    }

    /// A row holding a single view that covers it.
    pub(crate) fn covering(mtm: MainThreadMarker, view: &UIView) -> Self {
        let row = Self::new(mtm, 0.0);
        row.push(view, true);
        row
    }

    pub(crate) fn view(&self) -> Retained<Container> {
        self.0.native.clone()
    }

    /// Adds a view at the end. One that `stretches` takes the width the others leave.
    pub(crate) fn push(&self, view: &UIView, stretches: bool) {
        self.0.native.addSubview(view);
        self.0.parts.borrow_mut().push(Part {
            view: view.retain_view(),
            stretches,
        });
        layout::invalidate(&self.0.native);
    }

    /// Takes every view out.
    pub(crate) fn clear(&self) {
        let parts = std::mem::take(&mut *self.0.parts.borrow_mut());
        for part in parts {
            layout::detach(&self.0.native, &part.view);
        }
        layout::invalidate(&self.0.native);
    }
}

impl RowInner {
    /// The size of every shown view in `available`, whether it stretches included.
    fn sizes(&self, available: Available) -> Vec<(Retained<UIView>, Size, bool)> {
        let parts = self.parts.borrow();
        let shown: Vec<&Part> = parts
            .iter()
            .filter(|part| layout::takes_space(&part.view))
            .collect();
        let gaps = self.spacing.get() * shown.len().saturating_sub(1) as f64;
        let fixed: f64 = shown
            .iter()
            .filter(|part| !part.stretches)
            .map(|part| layout::measure(&part.view, Available::FREE).0)
            .sum();
        let stretching = shown.iter().filter(|part| part.stretches).count().max(1) as f64;
        let rest = ((available.width - fixed - gaps) / stretching).max(0.0);
        shown
            .iter()
            .map(|part| {
                let offered = if part.stretches {
                    Available {
                        width: rest,
                        ..available
                    }
                } else {
                    Available::FREE
                };
                let size = layout::measure(&part.view, offered);
                (part.view.clone(), size, part.stretches)
            })
            .collect()
    }
}

impl Arrange for RowInner {
    fn measure(&self, available: Available) -> Size {
        let sizes = self.sizes(available);
        let gaps = self.spacing.get() * sizes.len().saturating_sub(1) as f64;
        let width: f64 = sizes.iter().map(|(_, size, _)| size.0).sum();
        let height = sizes.iter().map(|(_, size, _)| size.1).fold(0.0, f64::max);
        (width + gaps, height)
    }

    fn arrange(&self, host: &UIView, (width, height): Size) {
        let sizes = self.sizes(Available::exactly(width));
        let gaps = self.spacing.get() * sizes.len().saturating_sub(1) as f64;
        let fixed: f64 = sizes
            .iter()
            .filter(|(_, _, stretches)| !stretches)
            .map(|(_, size, _)| size.0)
            .sum();
        let stretching = sizes.iter().filter(|(_, _, stretches)| *stretches).count();
        let rest = (width - fixed - gaps).max(0.0) / stretching.max(1) as f64;
        let mut x = 0.0;
        for (view, size, stretches) in sizes {
            let w = if stretches { rest } else { size.0 };
            let h = size.1.min(height);
            let origin = CGPoint::new(x, (height - h) / 2.0);
            layout::place(host, &view, CGRect::new(origin, CGSize::new(w, h)));
            x += w + self.spacing.get();
        }
    }
}
