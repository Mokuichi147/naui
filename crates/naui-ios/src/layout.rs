//! Size specifications and layout containers (Stack / Grid / Flow / Scroll / Spacer).
//!
//! UIKit has no grid, and `UIStackView` has neither weights, nor a maximum that
//! doubles as the preferred size, nor leftover space that stays empty. So the
//! containers are `UIView`s that place their children in `layoutSubviews`, the way
//! UIKit expects of a custom container, and ask each control for its size with
//! `sizeThatFits:`. How big a control wants to be is always UIKit's answer.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use naui_core::{
    allocate_tracks, flow_line_tops, flow_minimum_width, flow_natural_width, Align, Breakpoint,
    FlowItem, FlowLayout, GridCell, Length, Orientation, Padding, ScrollMetrics, ScrollNotifier,
    ScrollPolicy, ScrollTarget, Sizing, StackArrangement, Track, TrackRequest,
};
use objc2::rc::{Retained, Weak as ObjcWeak};
use objc2::runtime::NSObjectProtocol;
use objc2::{define_class, msg_send, ClassType, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::NSObject;
use objc2_ui_kit::{
    UIResponder, UIScrollView, UIScrollViewContentInsetAdjustmentBehavior,
    UIScrollViewKeyboardDismissMode, UITraitEnvironment as _, UIUserInterfaceLayoutDirection,
    UIView,
};

use crate::view_data;
use crate::widgets::{impl_widget, Widget};

/// A width and a height.
pub(crate) type Size = (f64, f64);

/// The room a view is offered while it is asked for its size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Available {
    /// `f64::INFINITY` when the width is free.
    pub(crate) width: f64,
    /// `f64::INFINITY` when the height is free.
    pub(crate) height: f64,
    /// Whether the view will be exactly `width` wide, rather than at most.
    pub(crate) exact_width: bool,
}

impl Available {
    pub(crate) const FREE: Self = Self::at_most(f64::INFINITY);

    /// At most `width` wide, with a free height.
    pub(crate) const fn at_most(width: f64) -> Self {
        Self {
            width,
            height: f64::INFINITY,
            exact_width: false,
        }
    }

    /// Exactly `width` wide, with a free height.
    pub(crate) const fn exactly(width: f64) -> Self {
        Self {
            width,
            height: f64::INFINITY,
            exact_width: true,
        }
    }

    /// The room left inside `padding`.
    fn inside(self, padding: Padding) -> Self {
        Self {
            width: (self.width - padding.start - padding.end).max(0.0),
            height: (self.height - padding.top - padding.bottom).max(0.0),
            ..self
        }
    }
}

thread_local! {
    /// Counted up when everything has to be measured again (the user changed the
    /// text size).
    static EPOCH: Cell<u64> = const { Cell::new(0) };
}

/// Forgets every answer given so far. The caller lays the windows out again.
pub(crate) fn forget_measurements() {
    EPOCH.with(|epoch| epoch.set(epoch.get() + 1));
}

// ------------------------------------------------------------------ 大きさの指定

/// The body of `set_sizing`.
pub(crate) fn apply_sizing(view: &UIView, sizing: Sizing) {
    let data = view_data::of(view);
    if data.sizing.replace(sizing) != sizing {
        invalidate(view);
    }
}

/// The size specification given with `set_sizing`.
pub(crate) fn sizing_of(view: &UIView) -> Sizing {
    view_data::existing(view).map_or(Sizing::AUTO, |data| data.sizing.get())
}

/// Answers for a view whose `sizeThatFits:` does not say how big it wants to be.
pub(crate) fn set_natural(view: &UIView, f: impl Fn(Available) -> Size + 'static) {
    *view_data::of(view).natural.borrow_mut() = Some(Rc::new(f));
}

/// Keeps the view at least this wide when a container runs out of room, unless the app
/// gave it a width.
pub(crate) fn set_min_content_width(view: &UIView, f: impl Fn() -> f64 + 'static) {
    *view_data::of(view).min_width.borrow_mut() = Some(Rc::new(f));
}

/// How narrow a container may make the view.
fn minimum_width(view: &UIView) -> f64 {
    let sizing = sizing_of(view);
    if let Some(width) = sizing.width.fixed_value().or(sizing.min_width) {
        return width;
    }
    let content = view_data::existing(view).and_then(|data| data.min_width.borrow().clone());
    content.map_or(0.0, |content| content())
}

/// Lets the view be shorter than its content asks for when there is no room.
pub(crate) fn set_shrinks(view: &UIView, shrinks: bool) {
    view_data::of(view).shrinks.set(shrinks);
}

fn shrinks(view: &UIView) -> bool {
    view_data::existing(view).is_some_and(|data| data.shrinks.get())
}

/// Whether the view takes part in its parent's layout.
pub(crate) fn takes_space(view: &UIView) -> bool {
    !view.isHidden()
}

/// Whether `view` is still inside `host`. A child moved to another container
/// without removing it first belongs to the new one, and the old one leaves it be.
pub(crate) fn is_placed_in(view: &UIView, host: &UIView) -> bool {
    view.superview()
        .is_some_and(|parent| std::ptr::eq(&*parent, host))
}

/// Says that what `view` wants has changed: it and everything around it is laid out
/// again on the next pass.
pub(crate) fn invalidate(view: &UIView) {
    let mut current = Some(view.retain_view());
    while let Some(view) = current {
        if let Some(data) = view_data::existing(&view) {
            data.measured.borrow_mut().clear();
        }
        view.invalidateIntrinsicContentSize();
        view.setNeedsLayout();
        current = view.superview();
    }
}

/// `retain` under a name that does not depend on which trait is in scope.
pub(crate) trait RetainView {
    fn retain_view(&self) -> Retained<UIView>;
}

impl RetainView for UIView {
    fn retain_view(&self) -> Retained<UIView> {
        objc2::Message::retain(self)
    }
}

// ---------------------------------------------------------------------- 測る

fn clamp(value: f64, minimum: Option<f64>, maximum: Option<f64>) -> f64 {
    let value = maximum.map_or(value, |maximum| value.min(maximum));
    minimum.map_or(value, |minimum| value.max(minimum)).max(0.0)
}

/// What the view's content asks for, before its size specification.
fn content_size(view: &UIView, available: Available) -> Size {
    let data = view_data::existing(view);
    let natural = data.as_ref().and_then(|data| data.natural.borrow().clone());
    let Some(natural) = natural else {
        let limit = |v: f64| {
            if v.is_finite() {
                v
            } else {
                f64::from(f32::MAX)
            }
        };
        let size = view.sizeThatFits(CGSize::new(limit(available.width), limit(available.height)));
        return (size.width.ceil(), size.height.ceil());
    };
    let cache = data.filter(|_| view.isKindOfClass(Container::class()));
    let Some(cache) = cache else {
        return natural(available);
    };
    let epoch = EPOCH.with(Cell::get);
    let known = cache
        .measured
        .borrow()
        .iter()
        .find(|(at, asked, _)| *at == epoch && *asked == available)
        .map(|(_, _, size)| *size);
    known.unwrap_or_else(|| {
        let size = natural(available);
        let mut measured = cache.measured.borrow_mut();
        measured.retain(|(at, _, _)| *at == epoch);
        if measured.len() >= 8 {
            measured.remove(0);
        }
        measured.push((epoch, available, size));
        size
    })
}

/// How big `view` wants to be in `available`, its size specification included.
pub(crate) fn measure(view: &UIView, available: Available) -> Size {
    let sizing = sizing_of(view);
    let room = |length: Length, minimum, maximum, offered: f64| match length {
        Length::Fixed(v) => v.max(0.0),
        _ => clamp(offered, minimum, maximum),
    };
    let offered = Available {
        width: room(
            sizing.width,
            sizing.min_width,
            sizing.max_width,
            available.width,
        ),
        height: room(
            sizing.height,
            sizing.min_height,
            sizing.max_height,
            available.height,
        ),
        exact_width: available.exact_width || sizing.width.fixed_value().is_some(),
    };
    // 両方とも決まっているなら、中身に聞くまでもない。
    if let (Length::Fixed(width), Length::Fixed(height)) = (sizing.width, sizing.height) {
        return (width.max(0.0), height.max(0.0));
    }
    let content = content_size(view, offered);
    let wanted = |length: Length, content: f64, minimum, maximum: Option<f64>, offered: f64| {
        match (length, maximum) {
            (Length::Fixed(v), _) => v.max(0.0),
            // 上限は「普段ほしい大きさ」を兼ねる。
            (Length::Fill, Some(maximum)) => clamp(maximum.min(offered), minimum, None),
            _ => clamp(content.min(offered), minimum, maximum),
        }
    };
    (
        wanted(
            sizing.width,
            content.0,
            sizing.min_width,
            sizing.max_width,
            available.width,
        ),
        wanted(
            sizing.height,
            content.1,
            sizing.min_height,
            sizing.max_height,
            available.height,
        ),
    )
}

/// The height `view` wants when it is exactly `width` wide.
fn height_at(view: &UIView, width: f64) -> f64 {
    measure(view, Available::exactly(width)).1
}

/// Shares `room` evenly, never giving a part less than its minimum or more than its
/// maximum.
fn share(room: f64, parts: &[(f64, f64)]) -> Vec<f64> {
    let total = |level: f64| -> f64 {
        parts
            .iter()
            .map(|(minimum, maximum)| level.min(*maximum).max(*minimum))
            .sum()
    };
    // 全員に同じ高さまで水を注ぐ。水位は二分で求める。
    let (mut low, mut high) = (0.0, room.max(0.0));
    if total(high) > room {
        for _ in 0..40 {
            let middle = (low + high) / 2.0;
            if total(middle) > room {
                high = middle;
            } else {
                low = middle;
            }
        }
    } else {
        low = high;
    }
    parts
        .iter()
        .map(|(minimum, maximum)| low.min(*maximum).max(*minimum))
        .collect()
}

/// Takes `excess` away from the parts that may shrink, the largest first.
fn shrink(sizes: &mut [f64], minimums: &[Option<f64>], excess: f64) {
    let shrinking: Vec<usize> = (0..sizes.len())
        .filter(|index| minimums[*index].is_some())
        .collect();
    let room: f64 = shrinking.iter().map(|i| sizes[*i]).sum::<f64>() - excess;
    let parts: Vec<(f64, f64)> = shrinking
        .iter()
        .map(|i| (minimums[*i].unwrap_or(0.0).min(sizes[*i]), sizes[*i]))
        .collect();
    for (index, size) in shrinking.into_iter().zip(share(room, &parts)) {
        sizes[index] = size;
    }
}

// ---------------------------------------------------------------------- 置く

/// Pixels per point.
fn display_scale(view: &UIView) -> f64 {
    // SAFETY: 生きているビューの特性を、メインスレッドで読むだけ。
    unsafe { view.traitCollection().displayScale() }.max(1.0)
}

/// Puts `view` at `rect` (measured from the leading edge) inside `host`.
pub(crate) fn place(host: &UIView, view: &UIView, rect: CGRect) {
    let scale = display_scale(host);
    let snap = |v: f64| (v * scale).round() / scale;
    let x = if is_rtl(host) {
        host.bounds().size.width - rect.origin.x - rect.size.width
    } else {
        rect.origin.x
    };
    let (left, top) = (snap(x), snap(rect.origin.y));
    let frame = CGRect::new(
        CGPoint::new(left, top),
        CGSize::new(
            (snap(x + rect.size.width) - left).max(0.0),
            (snap(rect.origin.y + rect.size.height) - top).max(0.0),
        ),
    );
    // 回転などの変形が付いていると frame は当てにならないので、bounds と中心で置く。
    let bounds = view.bounds();
    if bounds.size != frame.size {
        view.setBounds(CGRect::new(bounds.origin, frame.size));
    }
    let anchor = view.layer().anchorPoint();
    let center = CGPoint::new(
        frame.origin.x + frame.size.width * anchor.x,
        frame.origin.y + frame.size.height * anchor.y,
    );
    if view.center() != center {
        view.setCenter(center);
    }
}

pub(crate) fn is_rtl(view: &UIView) -> bool {
    view.effectiveUserInterfaceLayoutDirection() == UIUserInterfaceLayoutDirection::RightToLeft
}

fn rect(x: f64, y: f64, width: f64, height: f64) -> CGRect {
    CGRect::new(CGPoint::new(x, y), CGSize::new(width, height))
}

/// Where a part of `size` goes in `room`.
fn aligned(align: Align, room: f64, size: f64) -> f64 {
    match align {
        Align::Start | Align::Fill => 0.0,
        Align::Center => (room - size) / 2.0,
        Align::End => room - size,
    }
}

// ------------------------------------------------------------------ コンテナ

/// What a container does with its children.
pub(crate) trait Arrange {
    /// How big the container wants to be.
    fn measure(&self, available: Available) -> Size;
    /// Places the children in a container of this size.
    fn arrange(&self, host: &UIView, size: Size);
}

define_class!(
    /// A view that places its children in `layoutSubviews`.
    #[unsafe(super(UIView, UIResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "NauiContainer"]
    #[ivars = RefCell<Option<Weak<dyn Arrange>>>]
    pub(crate) struct Container;

    unsafe impl NSObjectProtocol for Container {}

    impl Container {
        #[unsafe(method(layoutSubviews))]
        fn layout_subviews(&self) {
            let _: () = unsafe { msg_send![super(self), layoutSubviews] };
            if let Some(arrange) = self.arrange() {
                let size = self.bounds().size;
                arrange.arrange(self, (size.width, size.height));
            }
        }

        #[unsafe(method(sizeThatFits:))]
        fn size_that_fits(&self, size: CGSize) -> CGSize {
            let offered = |v: f64| if v > 0.0 { v } else { f64::INFINITY };
            let (width, height) = content_size(
                self,
                Available {
                    width: offered(size.width),
                    height: offered(size.height),
                    exact_width: false,
                },
            );
            CGSize::new(width, height)
        }

        #[unsafe(method(intrinsicContentSize))]
        fn intrinsic_content_size(&self) -> CGSize {
            let (width, height) = content_size(self, Available::FREE);
            CGSize::new(width, height)
        }
    }
);

impl Container {
    fn arrange(&self) -> Option<Rc<dyn Arrange>> {
        self.ivars().borrow().as_ref().and_then(Weak::upgrade)
    }

    /// An empty container. Give it what to do with [`set_arrange`](Self::set_arrange).
    pub(crate) fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(RefCell::new(None));
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        set_shrinks(&this, true);
        this
    }

    /// Hands the container what places its children. Held weakly: the widget's handle
    /// (or whatever made the container) owns it.
    pub(crate) fn set_arrange(&self, arrange: Weak<dyn Arrange>) {
        set_natural(self, {
            let arrange = arrange.clone();
            move |available| {
                arrange
                    .upgrade()
                    .map_or((0.0, 0.0), |arrange| arrange.measure(available))
            }
        });
        *self.ivars().borrow_mut() = Some(arrange);
    }
}

/// The children of a container: their handles, kept alive in order.
#[derive(Default)]
pub(crate) struct Children(RefCell<Vec<Box<dyn Widget>>>);

impl Children {
    fn insert(&self, host: &UIView, index: usize, child: &dyn Widget) {
        let view = child.native_view();
        let index = index.min(self.0.borrow().len());
        // ビューの並びも子の順に合わせる。`Window::focus_next` と VoiceOver がこの順に
        // たどる。
        let after = index
            .checked_sub(1)
            .and_then(|previous| Some(self.0.borrow().get(previous)?.native_view()));
        let before = self.0.borrow().get(index).map(|next| next.native_view());
        match (after, before) {
            (Some(previous), _)
                if previous
                    .superview()
                    .is_some_and(|at| std::ptr::eq(&*at, host)) =>
            {
                host.insertSubview_aboveSubview(&view, &previous)
            }
            (_, Some(next)) if next.superview().is_some_and(|at| std::ptr::eq(&*at, host)) => {
                host.insertSubview_belowSubview(&view, &next)
            }
            _ => host.addSubview(&view),
        }
        self.0.borrow_mut().insert(index, child.boxed_clone());
        invalidate(host);
    }

    fn remove(&self, host: &UIView, index: usize) {
        if index >= self.0.borrow().len() {
            return;
        }
        // 借用を離してから外す。外すとフォーカスが動き、通知の中でここへ戻りうる。
        let child = self.0.borrow_mut().remove(index);
        detach(host, &child.native_view());
        invalidate(host);
    }

    fn clear(&self, host: &UIView) {
        let children = std::mem::take(&mut *self.0.borrow_mut());
        for child in &children {
            detach(host, &child.native_view());
        }
        invalidate(host);
    }

    fn len(&self) -> usize {
        self.0.borrow().len()
    }

    /// The views that take part in the layout.
    fn views(&self, host: &UIView) -> Vec<Retained<UIView>> {
        self.0
            .borrow()
            .iter()
            .map(|child| child.native_view())
            .filter(|view| is_placed_in(view, host) && takes_space(view))
            .collect()
    }
}

/// Takes `view` out of `host`, unless it already moved to another parent.
pub(crate) fn detach(host: &UIView, view: &UIView) {
    if is_placed_in(view, host) {
        view.removeFromSuperview();
    }
}

// --------------------------------------------------------------------- Stack

struct StackInner {
    native: Retained<Container>,
    children: Children,
    arrangement: RefCell<StackArrangement>,
    spacing: Cell<f64>,
    padding: Cell<Padding>,
    align: Cell<Align>,
}

/// A container that lays out its children vertically or horizontally.
#[derive(Clone)]
pub struct Stack(Rc<StackInner>);
impl_widget!(Stack);

/// The smallest width a `Fill` child keeps beside children that fit their content.
const FILL_KEEPS: f64 = 60.0;

impl StackInner {
    fn vertical(&self) -> bool {
        self.arrangement.borrow().orientation().is_vertical()
    }

    /// The size of every child in a room of this size. An infinite height asks for
    /// what they want.
    fn sizes(&self, views: &[Retained<UIView>], available: Available) -> Vec<Size> {
        if self.vertical() {
            self.vertical_sizes(views, available)
        } else {
            self.horizontal_sizes(views, available)
        }
    }

    fn vertical_sizes(&self, views: &[Retained<UIView>], room: Available) -> Vec<Size> {
        let align = self.align.get();
        let widths: Vec<f64> = views
            .iter()
            .map(|view| {
                let sizing = sizing_of(view);
                let stretches = sizing.width.is_fill()
                    || (align == Align::Fill && sizing.width == Length::Auto);
                if stretches && room.exact_width {
                    clamp(room.width, sizing.min_width, sizing.max_width)
                } else {
                    measure(view, Available::at_most(room.width)).0
                }
            })
            .collect();
        let mut heights: Vec<f64> = views
            .iter()
            .zip(&widths)
            .map(|(view, width)| height_at(view, *width))
            .collect();
        if room.height.is_finite() {
            let gaps = self.gaps(views.len());
            let fills: Vec<usize> = (0..views.len())
                .filter(|i| sizing_of(&views[*i]).height.is_fill())
                .collect();
            let others: f64 = (0..views.len())
                .filter(|i| !fills.contains(i))
                .map(|i| heights[i])
                .sum();
            let parts: Vec<(f64, f64)> = fills
                .iter()
                .map(|i| fill_range(&sizing_of(&views[*i]), false))
                .collect();
            let rest = (room.height - gaps - others).max(0.0);
            for (index, size) in fills.iter().zip(share(rest, &parts)) {
                heights[*index] = size;
            }
            let excess = heights.iter().sum::<f64>() + gaps - room.height;
            if excess > 0.0 {
                let minimums: Vec<Option<f64>> = views
                    .iter()
                    .map(|view| {
                        let sizing = sizing_of(view);
                        (shrinks(view) && sizing.height == Length::Auto)
                            .then(|| sizing.min_height.unwrap_or(0.0))
                    })
                    .collect();
                shrink(&mut heights, &minimums, excess);
            }
        }
        widths.into_iter().zip(heights).collect()
    }

    fn horizontal_sizes(&self, views: &[Retained<UIView>], room: Available) -> Vec<Size> {
        let align = self.align.get();
        let mut widths: Vec<f64> = views
            .iter()
            .map(|view| measure(view, Available::at_most(room.width)).0)
            .collect();
        if room.width.is_finite() {
            let gaps = self.gaps(views.len());
            let fills: Vec<usize> = (0..views.len())
                .filter(|i| sizing_of(&views[*i]).width.is_fill())
                .collect();
            let natural: f64 = widths.iter().sum::<f64>() + gaps;
            // 場所が余るか、幅がちょうど決まっているなら、Fill が残りを受け取る。
            if room.exact_width || natural > room.width {
                let parts: Vec<(f64, f64)> = fills
                    .iter()
                    .map(|i| {
                        let (minimum, maximum) = fill_range(&sizing_of(&views[*i]), true);
                        // 隣に押されて消えないだけの幅は残す。
                        (
                            minimum.max(widths[*i].min(FILL_KEEPS)).min(maximum),
                            maximum,
                        )
                    })
                    .collect();
                let kept: f64 = parts.iter().map(|(minimum, _)| minimum).sum();
                let others: f64 = (0..views.len())
                    .filter(|i| !fills.contains(i))
                    .map(|i| widths[i])
                    .sum();
                let excess = others + gaps + kept - room.width;
                if excess > 0.0 {
                    let minimums: Vec<Option<f64>> = views
                        .iter()
                        .map(|view| {
                            let sizing = sizing_of(view);
                            (sizing.width == Length::Auto).then(|| minimum_width(view))
                        })
                        .collect();
                    shrink(&mut widths, &minimums, excess);
                }
                let others: f64 = (0..views.len())
                    .filter(|i| !fills.contains(i))
                    .map(|i| widths[i])
                    .sum();
                let rest = (room.width - gaps - others).max(0.0);
                for (index, size) in fills.iter().zip(share(rest, &parts)) {
                    widths[*index] = size;
                }
            }
        }
        views
            .iter()
            .zip(widths)
            .map(|(view, width)| {
                let sizing = sizing_of(view);
                let stretches = sizing.height.is_fill()
                    || (align == Align::Fill && sizing.height == Length::Auto);
                let height = if stretches && room.height.is_finite() {
                    clamp(room.height, sizing.min_height, sizing.max_height)
                } else {
                    let height = height_at(view, width);
                    // 置くときは、はみ出すより中身を縮める。
                    if room.height.is_finite() && shrinks(view) {
                        height.min(room.height.max(sizing.min_height.unwrap_or(0.0)))
                    } else {
                        height
                    }
                };
                (width, height)
            })
            .collect()
    }

    fn gaps(&self, count: usize) -> f64 {
        self.spacing.get() * count.saturating_sub(1) as f64
    }
}

/// The smallest and largest size of a `Fill` child on one axis.
fn fill_range(sizing: &Sizing, horizontal: bool) -> (f64, f64) {
    let (minimum, maximum) = if horizontal {
        (sizing.min_width, sizing.max_width)
    } else {
        (sizing.min_height, sizing.max_height)
    };
    let minimum = minimum.unwrap_or(0.0);
    (minimum, maximum.unwrap_or(f64::INFINITY).max(minimum))
}

impl Arrange for StackInner {
    fn measure(&self, available: Available) -> Size {
        let padding = self.padding.get();
        let views = self.children.views(&self.native);
        let inside = Available {
            height: f64::INFINITY,
            ..available.inside(padding)
        };
        let sizes = self.sizes(&views, inside);
        let widths = sizes.iter().map(|size| size.0);
        let heights = sizes.iter().map(|size| size.1);
        let gaps = self.gaps(views.len());
        let (width, height) = if self.vertical() {
            (widths.fold(0.0, f64::max), heights.sum::<f64>() + gaps)
        } else {
            (widths.sum::<f64>() + gaps, heights.fold(0.0, f64::max))
        };
        (
            width + padding.start + padding.end,
            height + padding.top + padding.bottom,
        )
    }

    fn arrange(&self, host: &UIView, (width, height): Size) {
        let padding = self.padding.get();
        let inside = Available {
            width,
            height,
            exact_width: true,
        }
        .inside(padding);
        let views = self.children.views(host);
        let sizes = self.sizes(&views, inside);
        let align = self.align.get();
        let (mut x, mut y) = (padding.start, padding.top);
        for (view, (w, h)) in views.iter().zip(sizes) {
            if self.vertical() {
                let offset = aligned(align, inside.width, w);
                place(host, view, rect(x + offset, y, w, h));
                y += h + self.spacing.get();
            } else {
                let offset = aligned(align, inside.height, h);
                place(host, view, rect(x, y + offset, w, h));
                x += w + self.spacing.get();
            }
        }
        self.follow_width(width);
    }
}

impl StackInner {
    /// Switches the orientation when the width crossed the breakpoint, on the next
    /// turn: changing the layout from inside the layout would repeat it.
    fn follow_width(&self, width: f64) {
        if !self.arrangement.borrow_mut().resized(width) {
            return;
        }
        let native = ObjcWeak::from_retained(&self.native);
        crate::main_thread::defer(MainThreadMarker::from(&*self.native), move || {
            if let Some(native) = native.load() {
                invalidate(&native);
            }
        });
    }
}

impl Stack {
    pub(crate) fn new(mtm: MainThreadMarker, orientation: Orientation) -> Self {
        let inner = Rc::new(StackInner {
            native: Container::new(mtm),
            children: Children::default(),
            arrangement: RefCell::new(StackArrangement::new(orientation)),
            spacing: Cell::new(0.0),
            padding: Cell::new(Padding::ZERO),
            align: Cell::new(Align::default()),
        });
        let arrange: Weak<dyn Arrange> = Rc::downgrade(&inner) as Weak<dyn Arrange>;
        inner.native.set_arrange(arrange);
        Self(inner)
    }

    fn changed(&self) {
        invalidate(&self.0.native);
    }

    /// Switches between vertical and horizontal. The children stay where they are.
    pub fn set_orientation(&self, orientation: Orientation) {
        self.0.arrangement.borrow_mut().set_base(orientation);
        self.changed();
    }

    /// The stack's own orientation.
    pub fn orientation(&self) -> Orientation {
        self.0.arrangement.borrow().base()
    }

    /// The width from which the children follow another orientation. `None` removes it.
    pub fn set_breakpoint(&self, breakpoint: Option<Breakpoint>) {
        self.0.arrangement.borrow_mut().set_breakpoint(breakpoint);
        self.changed();
    }

    pub fn breakpoint(&self) -> Option<Breakpoint> {
        self.0.arrangement.borrow().breakpoint()
    }

    /// The orientation in use now, the breakpoint included.
    pub fn current_orientation(&self) -> Orientation {
        self.0.arrangement.borrow().orientation()
    }

    /// The space between children.
    pub fn set_spacing(&self, spacing: f64) {
        self.0.spacing.set(spacing);
        self.changed();
    }

    /// The space around the children.
    pub fn set_padding(&self, padding: Padding) {
        self.0.padding.set(padding);
        self.changed();
    }

    /// How children sit on the cross axis.
    pub fn set_align(&self, align: Align) {
        self.0.align.set(align);
        self.changed();
    }

    /// Adds a child at the end.
    pub fn append(&self, child: &dyn Widget) {
        self.insert(usize::MAX, child);
    }

    /// Puts a child before the one at `index` (at the end when there is none).
    pub fn insert(&self, index: usize, child: &dyn Widget) {
        self.0.children.insert(&self.0.native, index, child);
    }

    /// Removes the child at `index`. Nothing happens when there is none.
    pub fn remove(&self, index: usize) {
        self.0.children.remove(&self.0.native, index);
    }

    /// Removes every child.
    pub fn clear(&self) {
        self.0.children.clear(&self.0.native);
    }

    pub fn len(&self) -> usize {
        self.0.children.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

// --------------------------------------------------------------------- Grid

struct GridInner {
    native: Retained<Container>,
    children: RefCell<Vec<(GridCell, Box<dyn Widget>)>>,
    columns: RefCell<Vec<Track>>,
    rows: RefCell<Vec<Track>>,
    spacing: Cell<(f64, f64)>,
    padding: Cell<Padding>,
}

/// A container that positions children by row and column.
#[derive(Clone)]
pub struct Grid(Rc<GridInner>);
impl_widget!(Grid);

/// What one child asks of the tracks it covers.
struct Demand {
    start: usize,
    span: usize,
    minimum: f64,
    natural: f64,
    expand: bool,
}

/// Puts together what the children ask of every track.
fn track_requests(tracks: &[Track], demands: &[Demand], spacing: f64) -> Vec<TrackRequest> {
    let mut requests: Vec<TrackRequest> = tracks
        .iter()
        .map(|track| match track {
            Track::Fixed(v) => TrackRequest {
                minimum: v.max(0.0),
                natural: v.max(0.0),
                ..Default::default()
            },
            _ => TrackRequest {
                weight: track.weight(),
                ..Default::default()
            },
        })
        .collect();
    let mut sorted: Vec<&Demand> = demands.iter().collect();
    sorted.sort_by_key(|demand| demand.span);
    for demand in sorted {
        let covered = demand.start..demand.start + demand.span;
        let gaps = spacing * (demand.span - 1) as f64;
        // 足りない分は、広げられるトラックで等しく持つ。
        let growing: Vec<usize> = covered
            .clone()
            .filter(|i| !matches!(tracks[*i], Track::Fixed(_)))
            .collect();
        if growing.is_empty() {
            continue;
        }
        let total = |requests: &[TrackRequest], of: fn(&TrackRequest) -> f64| -> f64 {
            covered.clone().map(|i| of(&requests[i])).sum::<f64>() + gaps
        };
        let count = growing.len() as f64;
        let natural = (demand.natural - total(&requests, |r| r.natural)).max(0.0) / count;
        let minimum = (demand.minimum - total(&requests, |r| r.minimum)).max(0.0) / count;
        for index in growing {
            let request = &mut requests[index];
            request.natural += natural;
            request.minimum += minimum;
            request.content_minimum = request.minimum;
            request.expand |= demand.expand && demand.span == 1;
        }
    }
    requests
}

/// The wanted total: what `Fill` tracks' content asks for counts too.
fn natural_total(requests: &[TrackRequest], spacing: f64) -> f64 {
    requests.iter().map(|r| r.natural).sum::<f64>()
        + spacing * requests.len().saturating_sub(1) as f64
}

/// The start of every track.
fn starts(sizes: &[f64], spacing: f64, first: f64) -> Vec<f64> {
    let mut at = first;
    sizes
        .iter()
        .map(|size| {
            let start = at;
            at += size + spacing;
            start
        })
        .collect()
}

fn span_size(sizes: &[f64], start: usize, span: usize, spacing: f64) -> f64 {
    sizes[start..start + span].iter().sum::<f64>() + spacing * (span - 1) as f64
}

impl GridInner {
    fn cells(&self) -> Vec<(GridCell, Retained<UIView>)> {
        self.children
            .borrow()
            .iter()
            .map(|(cell, child)| (*cell, child.native_view()))
            .filter(|(_, view)| is_placed_in(view, &self.native) && takes_space(view))
            .collect()
    }

    fn tracks(&self, horizontal: bool) -> Vec<Track> {
        let given = if horizontal {
            &self.columns
        } else {
            &self.rows
        };
        let mut tracks = given.borrow().clone();
        let needed = self
            .children
            .borrow()
            .iter()
            .map(|(cell, _)| {
                if horizontal {
                    cell.columns_needed()
                } else {
                    cell.rows_needed()
                }
            })
            .max()
            .unwrap_or(0);
        if tracks.len() < needed {
            tracks.resize(needed, Track::Auto);
        }
        tracks
    }

    /// The column widths, and the size the columns ask for in total.
    fn column_widths(
        &self,
        cells: &[(GridCell, Retained<UIView>)],
        room: Available,
    ) -> (Vec<f64>, f64) {
        let spacing = self.spacing.get().0;
        let tracks = self.tracks(true);
        let demands: Vec<Demand> = cells
            .iter()
            .map(|(cell, view)| {
                let sizing = sizing_of(view);
                // 固定幅の列の中身は、その幅で折り返した大きさを答えさせる。
                let fixed: Option<f64> = tracks[cell.column..cell.column + cell.column_span]
                    .iter()
                    .map(|track| match track {
                        Track::Fixed(v) => Some(*v),
                        _ => None,
                    })
                    .sum();
                let offered = fixed.unwrap_or(room.width).min(room.width);
                Demand {
                    start: cell.column,
                    span: cell.column_span,
                    minimum: minimum_width(view),
                    natural: measure(view, Available::at_most(offered)).0,
                    expand: sizing.width.is_fill(),
                }
            })
            .collect();
        let requests = track_requests(&tracks, &demands, spacing);
        let natural = natural_total(&requests, spacing);
        let gaps = spacing * tracks.len().saturating_sub(1) as f64;
        let width = if room.exact_width {
            room.width
        } else {
            natural.min(room.width)
        };
        (allocate_tracks((width - gaps).max(0.0), &requests), natural)
    }

    /// What the rows ask for, with the columns already decided.
    fn row_requests(
        &self,
        cells: &[(GridCell, Retained<UIView>)],
        columns: &[f64],
    ) -> Vec<TrackRequest> {
        let (column_spacing, row_spacing) = self.spacing.get();
        let demands: Vec<Demand> = cells
            .iter()
            .map(|(cell, view)| {
                let sizing = sizing_of(view);
                let width = span_size(columns, cell.column, cell.column_span, column_spacing);
                let natural = height_at(view, cell_size(&sizing, view, width, true));
                Demand {
                    start: cell.row,
                    span: cell.row_span,
                    // 縮められない中身の高さは守る。はみ出すより、行が切れないほうを選ぶ。
                    minimum: if shrinks(view) || sizing.height.is_fill() {
                        sizing
                            .height
                            .fixed_value()
                            .or(sizing.min_height)
                            .unwrap_or(0.0)
                    } else {
                        natural
                    },
                    natural,
                    expand: sizing.height.is_fill(),
                }
            })
            .collect();
        track_requests(&self.tracks(false), &demands, row_spacing)
    }
}

/// The size of a child in a cell of `room` on one axis: the whole cell for `Fill`,
/// what it wants otherwise.
fn cell_size(sizing: &Sizing, view: &UIView, room: f64, horizontal: bool) -> f64 {
    let (length, minimum, maximum) = if horizontal {
        (sizing.width, sizing.min_width, sizing.max_width)
    } else {
        (sizing.height, sizing.min_height, sizing.max_height)
    };
    match length {
        Length::Fill => clamp(room, minimum, maximum),
        _ if horizontal => measure(view, Available::at_most(room)).0,
        _ => room,
    }
}

impl Arrange for GridInner {
    fn measure(&self, available: Available) -> Size {
        let padding = self.padding.get();
        let cells = self.cells();
        let inside = available.inside(padding);
        let (columns, natural) = self.column_widths(&cells, inside);
        let rows = self.row_requests(&cells, &columns);
        (
            natural.min(inside.width) + padding.start + padding.end,
            natural_total(&rows, self.spacing.get().1) + padding.top + padding.bottom,
        )
    }

    fn arrange(&self, host: &UIView, (width, height): Size) {
        let padding = self.padding.get();
        let (column_spacing, row_spacing) = self.spacing.get();
        let cells = self.cells();
        let inside = Available {
            width,
            height,
            exact_width: true,
        }
        .inside(padding);
        let (columns, _) = self.column_widths(&cells, inside);
        let requests = self.row_requests(&cells, &columns);
        let gaps = row_spacing * requests.len().saturating_sub(1) as f64;
        let rows = allocate_tracks((inside.height - gaps).max(0.0), &requests);
        let lefts = starts(&columns, column_spacing, padding.start);
        let tops = starts(&rows, row_spacing, padding.top);
        for (cell, view) in &cells {
            let sizing = sizing_of(view);
            let room_width = span_size(&columns, cell.column, cell.column_span, column_spacing);
            let room_height = span_size(&rows, cell.row, cell.row_span, row_spacing);
            let w = cell_size(&sizing, view, room_width, true);
            let h = if sizing.height.is_fill() {
                clamp(room_height, sizing.min_height, sizing.max_height)
            } else {
                let wanted = height_at(view, w);
                if shrinks(view) {
                    wanted.min(room_height)
                } else {
                    wanted
                }
            };
            // 横は始め、縦は中央。
            let y = tops[cell.row] + (room_height - h) / 2.0;
            place(host, view, rect(lefts[cell.column], y, w, h));
        }
    }
}

impl Grid {
    pub(crate) fn new(mtm: MainThreadMarker) -> Self {
        let inner = Rc::new(GridInner {
            native: Container::new(mtm),
            children: RefCell::new(Vec::new()),
            columns: RefCell::new(Vec::new()),
            rows: RefCell::new(Vec::new()),
            spacing: Cell::new((0.0, 0.0)),
            padding: Cell::new(Padding::ZERO),
        });
        let arrange: Weak<dyn Arrange> = Rc::downgrade(&inner) as Weak<dyn Arrange>;
        inner.native.set_arrange(arrange);
        Self(inner)
    }

    fn changed(&self) {
        invalidate(&self.0.native);
    }

    /// The space between columns and between rows.
    pub fn set_spacing(&self, column: f64, row: f64) {
        self.0.spacing.set((column, row));
        self.changed();
    }

    /// The space around the children.
    pub fn set_padding(&self, padding: Padding) {
        self.0.padding.set(padding);
        self.changed();
    }

    /// Puts a child into a cell. Children already there stay.
    pub fn attach(&self, child: &dyn Widget, cell: GridCell) {
        self.0.native.addSubview(&child.native_view());
        self.0
            .children
            .borrow_mut()
            .push((cell, child.boxed_clone()));
        self.changed();
    }

    /// Puts a child into a cell in place of what starts there.
    pub fn replace(&self, child: &dyn Widget, cell: GridCell) {
        self.remove(cell);
        self.attach(child, cell);
    }

    /// Removes the children that start at the cell's row and column.
    pub fn remove(&self, cell: GridCell) {
        let removed: Vec<Box<dyn Widget>> = {
            let mut children = self.0.children.borrow_mut();
            let (gone, kept) = std::mem::take(&mut *children)
                .into_iter()
                .partition(|(at, _)| (at.column, at.row) == (cell.column, cell.row));
            *children = kept;
            let gone: Vec<(GridCell, Box<dyn Widget>)> = gone;
            gone.into_iter().map(|(_, child)| child).collect()
        };
        for child in &removed {
            detach(&self.0.native, &child.native_view());
        }
        self.changed();
    }

    /// Removes every child. The tracks keep their settings.
    pub fn clear(&self) {
        let children = std::mem::take(&mut *self.0.children.borrow_mut());
        for (_, child) in &children {
            detach(&self.0.native, &child.native_view());
        }
        self.changed();
    }

    /// How the column's width is decided. `Auto` by default.
    pub fn set_column_track(&self, index: usize, track: Track) {
        set_track(&self.0.columns, index, track);
        self.changed();
    }

    /// How the row's height is decided. `Auto` by default.
    pub fn set_row_track(&self, index: usize, track: Track) {
        set_track(&self.0.rows, index, track);
        self.changed();
    }

    pub fn columns(&self) -> usize {
        self.0.tracks(true).len()
    }

    pub fn rows(&self) -> usize {
        self.0.tracks(false).len()
    }

    /// The number of children.
    pub fn len(&self) -> usize {
        self.0.children.borrow().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

fn set_track(tracks: &RefCell<Vec<Track>>, index: usize, track: Track) {
    let mut tracks = tracks.borrow_mut();
    if tracks.len() <= index {
        tracks.resize(index + 1, Track::Auto);
    }
    tracks[index] = track;
}

// --------------------------------------------------------------------- Flow

struct FlowInner {
    native: Retained<Container>,
    children: Children,
    spacing: Cell<(f64, f64)>,
    padding: Cell<Padding>,
    align: Cell<Align>,
}

/// A container that wraps its children onto new lines.
#[derive(Clone)]
pub struct Flow(Rc<FlowInner>);
impl_widget!(Flow);

impl FlowInner {
    fn items(&self, views: &[Retained<UIView>], width: f64) -> Vec<FlowItem> {
        views
            .iter()
            .map(|view| {
                let sizing = sizing_of(view);
                FlowItem {
                    minimum: minimum_width(view),
                    natural: measure(view, Available::at_most(width)).0,
                    grow: sizing.width.is_fill(),
                }
            })
            .collect()
    }
}

impl Arrange for FlowInner {
    fn measure(&self, available: Available) -> Size {
        let padding = self.padding.get();
        let (column, row) = self.spacing.get();
        let inside = available.inside(padding);
        let views = self.children.views(&self.native);
        let items = self.items(&views, inside.width);
        let natural = flow_natural_width(&items, column);
        let width = if inside.exact_width {
            inside.width
        } else {
            natural.min(inside.width).max(flow_minimum_width(&items))
        };
        let layout = FlowLayout::new(&items, width, column, self.align.get());
        let heights: Vec<f64> = views
            .iter()
            .zip(&layout.slots)
            .map(|(view, slot)| height_at(view, slot.width))
            .collect();
        let (_, height) = flow_line_tops(&layout.line_heights(&heights), row);
        (
            natural.min(width) + padding.start + padding.end,
            height + padding.top + padding.bottom,
        )
    }

    fn arrange(&self, host: &UIView, (width, _): Size) {
        let padding = self.padding.get();
        let (column, row) = self.spacing.get();
        let inner = (width - padding.start - padding.end).max(0.0);
        let views = self.children.views(host);
        let items = self.items(&views, inner);
        let layout = FlowLayout::new(&items, inner, column, self.align.get());
        let heights: Vec<f64> = views
            .iter()
            .zip(&layout.slots)
            .map(|(view, slot)| height_at(view, slot.width))
            .collect();
        let lines = layout.line_heights(&heights);
        let (tops, _) = flow_line_tops(&lines, row);
        for ((view, slot), height) in views.iter().zip(&layout.slots).zip(heights) {
            let line = lines[slot.line];
            let height = if sizing_of(view).height.is_fill() {
                line
            } else {
                height
            };
            let y = padding.top + tops[slot.line] + (line - height) / 2.0;
            place(
                host,
                view,
                rect(padding.start + slot.x, y, slot.width, height),
            );
        }
    }
}

impl Flow {
    pub(crate) fn new(mtm: MainThreadMarker) -> Self {
        let inner = Rc::new(FlowInner {
            native: Container::new(mtm),
            children: Children::default(),
            spacing: Cell::new((0.0, 0.0)),
            padding: Cell::new(Padding::ZERO),
            align: Cell::new(Align::Start),
        });
        let arrange: Weak<dyn Arrange> = Rc::downgrade(&inner) as Weak<dyn Arrange>;
        inner.native.set_arrange(arrange);
        Self(inner)
    }

    fn changed(&self) {
        invalidate(&self.0.native);
    }

    /// The space between children on a line, and between lines.
    pub fn set_spacing(&self, column: f64, row: f64) {
        self.0.spacing.set((column, row));
        self.changed();
    }

    /// The space around the children.
    pub fn set_padding(&self, padding: Padding) {
        self.0.padding.set(padding);
        self.changed();
    }

    /// How each line sits in the width.
    pub fn set_align(&self, align: Align) {
        self.0.align.set(align);
        self.changed();
    }

    /// Adds a child at the end.
    pub fn append(&self, child: &dyn Widget) {
        self.insert(usize::MAX, child);
    }

    /// Puts a child before the one at `index` (at the end when there is none).
    pub fn insert(&self, index: usize, child: &dyn Widget) {
        self.0.children.insert(&self.0.native, index, child);
    }

    /// Removes the child at `index`. Nothing happens when there is none.
    pub fn remove(&self, index: usize) {
        self.0.children.remove(&self.0.native, index);
    }

    /// Removes every child.
    pub fn clear(&self) {
        self.0.children.clear(&self.0.native);
    }

    pub fn len(&self) -> usize {
        self.0.children.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

// ------------------------------------------------------------------- Spacer

struct SpacerInner {
    native: Retained<UIView>,
}

/// A widget that is just empty space. `Fill` in both directions.
#[derive(Clone)]
pub struct Spacer(Rc<SpacerInner>);
impl_widget!(Spacer);

impl Spacer {
    pub(crate) fn new(mtm: MainThreadMarker) -> Self {
        let native = UIView::new(mtm);
        native.setUserInteractionEnabled(false);
        set_natural(&native, |_| (0.0, 0.0));
        apply_sizing(&native, Sizing::fill());
        Self(Rc::new(SpacerInner { native }))
    }
}

// --------------------------------------------------------------- 中身を 1 つ持つビュー

/// A view holding one widget with a margin around it: the content of a window,
/// sheet, popover, group and so on.
#[derive(Clone)]
pub(crate) struct Host(Rc<HostInner>);

struct HostInner {
    native: Retained<Container>,
    child: RefCell<Option<Box<dyn Widget>>>,
    padding: Cell<Padding>,
    /// Whether a child that fits its content is stretched anyway.
    stretches: bool,
}

impl Arrange for HostInner {
    fn measure(&self, available: Available) -> Size {
        let padding = self.padding.get();
        let (width, height) = self
            .view()
            .map_or((0.0, 0.0), |view| measure(&view, available.inside(padding)));
        (
            width + padding.start + padding.end,
            height + padding.top + padding.bottom,
        )
    }

    fn arrange(&self, host: &UIView, (width, height): Size) {
        let Some(view) = self.view() else {
            return;
        };
        let padding = self.padding.get();
        let inside = Available {
            width,
            height,
            exact_width: true,
        }
        .inside(padding);
        let sizing = sizing_of(&view);
        let w = match sizing.width {
            Length::Fixed(v) => v,
            Length::Auto if !self.stretches => measure(&view, Available::at_most(inside.width)).0,
            _ => clamp(inside.width, sizing.min_width, sizing.max_width),
        };
        let h = match sizing.height {
            Length::Fixed(v) => v,
            Length::Auto if !self.stretches => height_at(&view, w).min(inside.height),
            _ => clamp(inside.height, sizing.min_height, sizing.max_height),
        };
        place(host, &view, rect(padding.start, padding.top, w, h));
    }
}

impl HostInner {
    fn view(&self) -> Option<Retained<UIView>> {
        self.child
            .borrow()
            .as_ref()
            .map(|child| child.native_view())
            .filter(|view| is_placed_in(view, &self.native) && takes_space(view))
    }
}

impl Host {
    /// `stretches` says whether the child covers the whole host even when it fits its
    /// content (a window's content does).
    pub(crate) fn new(mtm: MainThreadMarker, padding: Padding, stretches: bool) -> Self {
        let inner = Rc::new(HostInner {
            native: Container::new(mtm),
            child: RefCell::new(None),
            padding: Cell::new(padding),
            stretches,
        });
        let arrange: Weak<dyn Arrange> = Rc::downgrade(&inner) as Weak<dyn Arrange>;
        inner.native.set_arrange(arrange);
        Self(inner)
    }

    pub(crate) fn view(&self) -> &Retained<Container> {
        &self.0.native
    }

    pub(crate) fn set_padding(&self, padding: Padding) {
        self.0.padding.set(padding);
        invalidate(&self.0.native);
    }

    /// Replaces the content.
    pub(crate) fn set(&self, child: Option<&dyn Widget>) {
        // 借用を離してから外す。外すとフォーカスが動き、通知の中でここへ戻りうる。
        let previous = self.0.child.borrow_mut().take();
        if let Some(previous) = previous {
            let view = previous.native_view();
            let same = child.is_some_and(|child| std::ptr::eq(&*child.native_view(), &*view));
            if !same {
                detach(&self.0.native, &view);
            }
        }
        if let Some(child) = child {
            let view = child.native_view();
            if !is_placed_in(&view, &self.0.native) {
                self.0.native.addSubview(&view);
            }
            *self.0.child.borrow_mut() = Some(child.boxed_clone());
        }
        invalidate(&self.0.native);
    }

    /// The size the content asks for at `width` at most, the margin included.
    pub(crate) fn wanted(&self, width: f64) -> Size {
        measure(&self.0.native, Available::at_most(width))
    }
}

// ------------------------------------------------------------------- Scroll

struct ScrollState {
    child: RefCell<Option<Box<dyn Widget>>>,
    policy: Cell<(ScrollPolicy, ScrollPolicy)>,
    notifier: ScrollNotifier,
    /// Where to go once the content has been laid out. Asked for before that.
    pending: Cell<Option<ScrollTarget>>,
    /// The viewport of the last layout, to keep the field being edited in view when
    /// the keyboard shrinks it.
    viewport: Cell<Size>,
}

define_class!(
    #[unsafe(super(UIScrollView, UIView, UIResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "NauiScrollView"]
    #[ivars = ScrollState]
    struct ScrollView;

    unsafe impl NSObjectProtocol for ScrollView {}

    impl ScrollView {
        // スクロールのたびに (bounds が動くので) 呼ばれる。通知もここから出す。
        #[unsafe(method(layoutSubviews))]
        fn layout_subviews(&self) {
            let _: () = unsafe { msg_send![super(self), layoutSubviews] };
            self.lay_out();
        }
    }
);

impl ScrollView {
    fn child_view(&self) -> Option<Retained<UIView>> {
        self.ivars()
            .child
            .borrow()
            .as_ref()
            .map(|child| child.native_view())
            .filter(|view| is_placed_in(view, self) && takes_space(view))
    }

    /// The content's size for a viewport of this size: never smaller than the
    /// viewport, and larger only in a direction that scrolls.
    fn content_for(&self, viewport: Size) -> Size {
        let Some(child) = self.child_view() else {
            return viewport;
        };
        let (horizontal, vertical) = self.ivars().policy.get();
        let width = if horizontal.is_enabled() {
            measure(&child, Available::FREE).0.max(viewport.0)
        } else {
            viewport.0
        };
        let height = if vertical.is_enabled() {
            height_at(&child, width).max(viewport.1)
        } else {
            viewport.1
        };
        (width, height)
    }

    fn lay_out(&self) {
        let viewport = self.bounds().size;
        let viewport = (viewport.width, viewport.height);
        let content = self.content_for(viewport);
        if let Some(child) = self.child_view() {
            let frame = rect(0.0, 0.0, content.0, content.1);
            if child.frame() != frame {
                child.setFrame(frame);
                child.layoutIfNeeded();
            }
        }
        let size = CGSize::new(content.0, content.1);
        if self.contentSize() != size {
            self.setContentSize(size);
        }
        let state = self.ivars();
        if viewport.0 <= 0.0 || viewport.1 <= 0.0 {
            return;
        }
        if let Some(target) = state.pending.take() {
            self.go(target);
        } else {
            // 中身が縮んだときに、下の空白を見せたままにしない。
            let metrics = self.metrics();
            if !self.isTracking()
                && !self.isDecelerating()
                && (metrics.x > metrics.max_x() || metrics.y > metrics.max_y())
            {
                self.go(ScrollTarget::To {
                    x: metrics.x,
                    y: metrics.y,
                });
            }
        }
        let before = state.viewport.replace(viewport);
        if before != viewport && viewport.1 < before.1 {
            self.show_focused();
        }
        state.notifier.notify_if_moved(|| self.metrics());
    }

    /// Scrolls to the field being edited.
    fn show_focused(&self) {
        let Some(focused) = crate::keys::first_responder_in(self) else {
            return;
        };
        let frame = self.convertRect_fromView(focused.bounds(), Some(&focused));
        self.scrollRectToVisible_animated(frame, true);
    }

    fn metrics(&self) -> ScrollMetrics {
        let offset = self.contentOffset();
        let viewport = self.bounds().size;
        let content = self.contentSize();
        ScrollMetrics {
            x: offset.x,
            y: offset.y,
            viewport_width: viewport.width,
            viewport_height: viewport.height,
            content_width: content.width,
            content_height: content.height,
        }
    }

    fn go(&self, target: ScrollTarget) {
        let (x, y) = target.resolve(&self.metrics());
        self.setContentOffset_animated(CGPoint::new(x, y), false);
    }
}

struct ScrollInner {
    native: Retained<ScrollView>,
}

/// A container that scrolls when its contents overflow.
#[derive(Clone)]
pub struct Scroll(Rc<ScrollInner>);
impl_widget!(Scroll);

impl Scroll {
    pub(crate) fn new(mtm: MainThreadMarker) -> Self {
        let native = ScrollView::alloc(mtm).set_ivars(ScrollState {
            child: RefCell::new(None),
            policy: Cell::new((ScrollPolicy::Never, ScrollPolicy::Auto)),
            notifier: ScrollNotifier::default(),
            pending: Cell::new(None),
            viewport: Cell::new((0.0, 0.0)),
        });
        let native: Retained<ScrollView> = unsafe { msg_send![super(native), init] };
        // 余白は naui が配るので、安全領域の分を足させない。
        native.setContentInsetAdjustmentBehavior(UIScrollViewContentInsetAdjustmentBehavior::Never);
        native.setKeyboardDismissMode(UIScrollViewKeyboardDismissMode::Interactive);
        set_shrinks(&native, true);
        let weak = ObjcWeak::from_retained(&native);
        set_natural(&native, move |available| {
            let Some(child) = weak.load().and_then(|native| native.child_view()) else {
                return (0.0, 0.0);
            };
            measure(&child, available)
        });
        let this = Self(Rc::new(ScrollInner { native }));
        this.set_policy(ScrollPolicy::Never, ScrollPolicy::Auto);
        this
    }

    /// The position, and the sizes of the visible area and the content.
    pub fn metrics(&self) -> ScrollMetrics {
        self.0.native.layoutIfNeeded();
        self.0.native.metrics()
    }

    /// Scrolls to a position, clamped to the content.
    pub fn scroll_to(&self, x: f64, y: f64) {
        self.go(ScrollTarget::To { x, y });
    }

    /// Scrolls to the bottom.
    pub fn scroll_to_end(&self) {
        self.go(ScrollTarget::End);
    }

    fn go(&self, target: ScrollTarget) {
        let native = &self.0.native;
        // 足したばかりの中身の大きさは、次のレイアウトで決まる。
        native.ivars().pending.set(Some(target));
        native.setNeedsLayout();
        if native.window().is_some() {
            native.layoutIfNeeded();
        }
    }

    /// Called when the position or the sizes change.
    pub fn on_scroll(&self, f: impl FnMut(ScrollMetrics) + 'static) {
        let current = self.0.native.metrics();
        self.0.native.ivars().notifier.set(&current, f);
    }

    /// Which directions scroll, and whether the bars show.
    ///
    /// iOS shows its scroll indicators only while scrolling, for `Always` too.
    pub fn set_policy(&self, horizontal: ScrollPolicy, vertical: ScrollPolicy) {
        let native = &self.0.native;
        native.ivars().policy.set((horizontal, vertical));
        native.setShowsHorizontalScrollIndicator(horizontal.is_enabled());
        native.setShowsVerticalScrollIndicator(vertical.is_enabled());
        native.setAlwaysBounceHorizontal(false);
        native.setAlwaysBounceVertical(vertical.is_enabled());
        invalidate(native);
    }

    /// Replaces the content.
    pub fn set_child(&self, child: &dyn Widget) {
        let native = &self.0.native;
        let previous = native.ivars().child.borrow_mut().take();
        let view = child.native_view();
        if let Some(previous) = previous {
            let previous = previous.native_view();
            if !std::ptr::eq(&*previous, &*view) {
                detach(native, &previous);
            }
        }
        native.addSubview(&view);
        *native.ivars().child.borrow_mut() = Some(child.boxed_clone());
        invalidate(native);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn share_respects_limits() {
        assert_eq!(share(90.0, &[(0.0, 1e9), (0.0, 20.0)])[1], 20.0);
        let sizes = share(100.0, &[(60.0, 1e9), (0.0, 1e9)]);
        assert!((sizes[0] - 60.0).abs() < 1e-6 && (sizes[1] - 40.0).abs() < 1e-6);
    }
}
