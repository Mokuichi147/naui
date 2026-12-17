//! Navigation handles.
//!
//! Tabs, nav bars, docks, menus, breadcrumbs, pagination and links all share the
//! same structure: "a sequence of items + the one currently selected". So their
//! public APIs have the same shape, and on the UIKit side they map as follows:
//!
//! | naui | UIKit |
//! | --- | --- |
//! | `Tabs` | `UISegmentedControl` above the selected tab's content |
//! | `Navbar` | `UILabel` (heading) + `UISegmentedControl` |
//! | `Dock` | `UITabBar` |
//! | `Menu` | A vertical stack of `UIButton`s |
//! | `Breadcrumbs` | A row of `UIButton`s divided by chevrons |
//! | `Pagination` | `UIPageControl` |
//! | `Link` | `UIButton` (plain, link color) |
//!
//! A segmented control or breadcrumbs wider than the room there is can be scrolled
//! sideways.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use naui_core::{Align, NavItem, Orientation, Padding, TextStyle};
use objc2::rc::Retained;
use objc2::runtime::{NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{NSArray, NSObject, NSString};
use objc2_ui_kit::{
    NSDirectionalEdgeInsets, UIAccessibilityTraitButton, UIAccessibilityTraitLink,
    UIAccessibilityTraits, UIButton, UIButtonConfiguration, UIColor,
    UIControlContentHorizontalAlignment, UIControlEvents, UIImage, UIImageView, UIOffset,
    UIPageControl, UIResponder, UIScrollView, UISegmentedControl, UITabBar, UITabBarDelegate,
    UITabBarItem, UITraitEnvironment as _, UIUserInterfaceSizeClass, UIView,
};

use crate::button::{configure, configured_button, set_traits};
use crate::interaction;
use crate::label::Label;
use crate::layout::{self, Arrange, Available, Container, Host, RetainView, Size, Stack};
use crate::radio_group::{release_later, Part, Tappable};
use crate::row::Row;
use crate::trampoline::{ActionTarget, EventHandler, ValueHandler};
use crate::widgets::{impl_widget, Widget};

// ----------------------------------------------------------------- Strip

/// The content's width, the strip's width, and the part kept in sight.
type Shown = (f64, f64, (f64, f64));

struct StripState {
    content: Retained<UIView>,
    /// Whether the content is widened to the strip.
    fills: bool,
    /// The part to keep in sight, as fractions of the content's width from its leading
    /// edge.
    focus: Cell<(f64, f64)>,
    /// What the scroll position was last decided for.
    shown: Cell<Option<Shown>>,
}

define_class!(
    /// A row that scrolls sideways when it is wider than the room there is.
    #[unsafe(super(UIScrollView, UIView, UIResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "NauiStrip"]
    #[ivars = StripState]
    struct Strip;

    unsafe impl NSObjectProtocol for Strip {}

    impl Strip {
        #[unsafe(method(layoutSubviews))]
        fn layout_subviews(&self) {
            let _: () = unsafe { msg_send![super(self), layoutSubviews] };
            self.arrange();
        }
    }
);

impl Strip {
    fn new(mtm: MainThreadMarker, content: &UIView, fills: bool) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(StripState {
            content: content.retain_view(),
            fills,
            focus: Cell::new((0.0, 0.0)),
            shown: Cell::new(None),
        });
        // SAFETY: UIView の init を呼ぶだけ。
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        this.addSubview(content);
        this.setShowsHorizontalScrollIndicator(false);
        this.setShowsVerticalScrollIndicator(false);
        this.setScrollsToTop(false);
        layout::set_natural(&this, {
            let content = content.retain_view();
            move |available| {
                let (width, height) = layout::measure(&content, Available::FREE);
                (width.min(available.width), height)
            }
        });
        this
    }

    fn arrange(&self) {
        let state = self.ivars();
        let bounds = self.bounds().size;
        let (natural, height) = layout::measure(&state.content, Available::FREE);
        let width = if state.fills {
            natural.max(bounds.width)
        } else {
            natural
        };
        // 収まるときは先頭に置く。RTL では右端になる。
        let outer = width.max(bounds.width);
        let x = if layout::is_rtl(self) {
            outer - width
        } else {
            0.0
        };
        let y = ((bounds.height - height) / 2.0).max(0.0);
        let frame = CGRect::new(CGPoint::new(x, y), CGSize::new(width, height));
        if state.content.frame() != frame {
            state.content.setFrame(frame);
        }
        let size = CGSize::new(outer, height.min(bounds.height));
        if self.contentSize() != size {
            self.setContentSize(size);
        }
        self.setScrollEnabled(width > bounds.width + 0.5);
        // 指で動かした位置は、幅か見せたい場所が変わるまで触らない。
        let wanted = Some((outer, bounds.width, state.focus.get()));
        if bounds.width > 0.0 && state.shown.replace(wanted) != wanted {
            let (from, to) = state.focus.get();
            let center = (from + to) / 2.0 * width;
            let center = if layout::is_rtl(self) {
                outer - center
            } else {
                center
            };
            let left = (center - bounds.width / 2.0).clamp(0.0, outer - bounds.width);
            self.setContentOffset(CGPoint::new(left, 0.0));
        }
    }

    /// Scrolls so that this part of the content is in sight.
    fn reveal(&self, from: f64, to: f64) {
        self.ivars().focus.set((from, to));
        self.setNeedsLayout();
    }
}

// --------------------------------------------------------------- Segments

struct SegmentsInner {
    strip: Retained<Strip>,
    control: Retained<UISegmentedControl>,
    labels: RefCell<Vec<String>>,
    handler: ValueHandler<usize>,
    target: RefCell<Option<Retained<ActionTarget>>>,
}

/// An internal handle wrapping `UISegmentedControl`, shared by tabs and nav bars.
#[derive(Clone)]
struct Segments(Rc<SegmentsInner>);

impl Segments {
    fn new(mtm: MainThreadMarker, fills: bool) -> Self {
        let control = UISegmentedControl::new(mtm);
        control.setApportionsSegmentWidthsByContent(true);
        let this = Self(Rc::new(SegmentsInner {
            strip: Strip::new(mtm, &control, fills),
            control,
            labels: RefCell::new(Vec::new()),
            handler: ValueHandler::default(),
            target: RefCell::new(None),
        }));
        let weak = Rc::downgrade(&this.0);
        let target =
            ActionTarget::on_control(&this.0.control, UIControlEvents::ValueChanged, move || {
                let Some(this) = weak.upgrade().map(Segments) else {
                    return;
                };
                if let Some(index) = this.selected() {
                    this.reveal(index);
                    this.0.handler.emit(index);
                }
            });
        *this.0.target.borrow_mut() = Some(target);
        this
    }

    fn insert(&self, index: usize, label: &str, enabled: bool) {
        let control = &self.0.control;
        control.insertSegmentWithTitle_atIndex_animated(
            Some(&NSString::from_str(label)),
            index,
            false,
        );
        control.setEnabled_forSegmentAtIndex(enabled, index);
        self.0.labels.borrow_mut().insert(index, label.to_string());
        layout::invalidate(&self.0.strip);
    }

    fn remove(&self, index: usize) {
        self.0.control.removeSegmentAtIndex_animated(index, false);
        self.0.labels.borrow_mut().remove(index);
        layout::invalidate(&self.0.strip);
    }

    fn clear(&self) {
        self.0.control.removeAllSegments();
        self.0.labels.borrow_mut().clear();
        layout::invalidate(&self.0.strip);
    }

    fn set_items(&self, items: &[NavItem]) {
        self.clear();
        for (index, item) in items.iter().enumerate() {
            self.insert(index, &item.label, item.enabled);
        }
        // 項目が変わればインデックスの意味も変わるので、選択は必ず外す。
        self.write_selected(None);
    }

    fn len(&self) -> usize {
        self.0.labels.borrow().len()
    }

    fn selected(&self) -> Option<usize> {
        usize::try_from(self.0.control.selectedSegmentIndex())
            .ok()
            .filter(|index| *index < self.len())
    }

    /// Writes the selection, which UIKit does not notify.
    fn write_selected(&self, index: Option<usize>) {
        let native = index.map_or(-1, |index| index as isize);
        self.0.control.setSelectedSegmentIndex(native);
        self.reveal(index.unwrap_or(0));
    }

    /// Keeps the segment in sight. UIKit does not tell where a segment is, so its place
    /// is worked out from the lengths of the labels.
    fn reveal(&self, index: usize) {
        let labels = self.0.labels.borrow();
        let weight = |label: &String| label.chars().count() as f64 + 3.0;
        let total: f64 = labels.iter().map(weight).sum();
        if total > 0.0 {
            let before: f64 = labels.iter().take(index).map(weight).sum();
            let own = labels.get(index).map_or(0.0, weight);
            self.0.strip.reveal(before / total, (before + own) / total);
        }
    }

    /// Changes the selection without notifying.
    fn set_selected(&self, index: usize) {
        if index < self.len() {
            self.write_selected(Some(index));
        }
    }

    /// Changes the selection through the same path as a user's choice (notifies).
    fn select(&self, index: usize) {
        if index < self.len() {
            self.write_selected(Some(index));
            self.0.handler.emit(index);
        }
    }

    fn on_select(&self, f: impl FnMut(usize) + 'static) {
        self.0.handler.put(Box::new(f));
    }
}

// ------------------------------------------------------------------- Tabs

/// The gap between the segmented control and the content.
const TABS_SPACING: f64 = 12.0;

struct TabsInner {
    native: Retained<Container>,
    segments: Segments,
    /// What holds each tab's content. Those not selected are hidden.
    pages: RefCell<Vec<Host>>,
    handler: ValueHandler<usize>,
}

/// Tabs (a `UISegmentedControl` above the content). Holds each tab's content widget.
///
/// `UITabBarController`, UIKit's own tabs, takes the whole screen and belongs to view
/// controllers, so it cannot be placed as a widget.
#[derive(Clone)]
pub struct Tabs(Rc<TabsInner>);
impl_widget!(Tabs);

impl TabsInner {
    fn page(&self) -> Option<Retained<Container>> {
        let pages = self.pages.borrow();
        Some(pages.get(self.segments.selected()?)?.view().clone())
    }
}

impl Arrange for TabsInner {
    fn measure(&self, available: Available) -> Size {
        let bar = layout::measure(&self.segments.0.strip, Available::at_most(available.width));
        let content = self.page().map_or((0.0, 0.0), |page| {
            layout::measure(
                &page,
                Available {
                    height: (available.height - bar.1 - TABS_SPACING).max(0.0),
                    ..available
                },
            )
        });
        (bar.0.max(content.0), bar.1 + TABS_SPACING + content.1)
    }

    fn arrange(&self, host: &UIView, (width, height): Size) {
        let place = |view: &UIView, y: f64, height: f64| {
            let size = CGSize::new(width, height.max(0.0));
            layout::place(host, view, CGRect::new(CGPoint::new(0.0, y), size));
        };
        let strip = &self.segments.0.strip;
        let bar = layout::measure(strip, Available::exactly(width)).1;
        place(strip, 0.0, bar);
        if let Some(page) = self.page() {
            let top = bar + TABS_SPACING;
            place(&page, top, height - top);
        }
    }
}

impl Tabs {
    pub(crate) fn new(mtm: MainThreadMarker) -> Self {
        let native = Container::new(mtm);
        let segments = Segments::new(mtm, true);
        native.addSubview(&segments.0.strip);
        let this = Self(Rc::new(TabsInner {
            native,
            segments,
            pages: RefCell::new(Vec::new()),
            handler: ValueHandler::default(),
        }));
        this.0
            .native
            .set_arrange(Rc::downgrade(&this.0) as Weak<dyn Arrange>);
        let weak = Rc::downgrade(&this.0);
        this.0.segments.on_select(move |index| {
            if let Some(this) = weak.upgrade().map(Tabs) {
                this.show_selected();
                this.0.handler.emit(index);
            }
        });
        this
    }

    /// Adds one tab. `child` becomes that tab's content. The first tab added becomes the
    /// selected one, without a notification.
    pub fn add_tab(&self, label: &str, child: &dyn Widget) {
        let mtm = MainThreadMarker::from(&*self.0.native);
        let page = Host::new(mtm, Padding::ZERO, true);
        page.set(Some(child));
        self.0.native.addSubview(page.view());
        let index = self.len();
        self.0.pages.borrow_mut().push(page);
        self.0.segments.insert(index, label, true);
        if index == 0 {
            self.0.segments.write_selected(Some(0));
        }
        self.show_selected();
    }

    /// Removes one tab. Does nothing if out of range.
    ///
    /// When the selected tab is removed, a nearby tab is selected instead.
    /// Like [`set_selected`](Tabs::set_selected), this move is not notified.
    pub fn remove_tab(&self, index: usize) {
        if index >= self.len() {
            return;
        }
        let selected = self.selected();
        let page = self.0.pages.borrow_mut().remove(index);
        self.0.segments.remove(index);
        Self::release(&page);
        let left = self.len();
        self.0.segments.write_selected(match selected {
            _ if left == 0 => None,
            Some(current) if current == index => Some(index.min(left - 1)),
            Some(current) if current > index => Some(current - 1),
            other => other,
        });
        self.show_selected();
    }

    /// Removes every tab.
    pub fn clear(&self) {
        let pages = std::mem::take(&mut *self.0.pages.borrow_mut());
        self.0.segments.clear();
        self.0.segments.write_selected(None);
        for page in &pages {
            Self::release(page);
        }
        self.show_selected();
    }

    /// Takes the content out of a removed tab, unless it has moved to another parent.
    fn release(page: &Host) {
        page.view().removeFromSuperview();
        page.set(None);
    }

    /// Shows the selected tab's content only.
    fn show_selected(&self) {
        let selected = self.selected();
        let views: Vec<Retained<Container>> = self
            .0
            .pages
            .borrow()
            .iter()
            .map(|page| page.view().clone())
            .collect();
        for (index, view) in views.iter().enumerate() {
            interaction::set_hidden_by_container(view, Some(index) != selected);
        }
        layout::invalidate(&self.0.native);
    }

    pub fn len(&self) -> usize {
        self.0.pages.borrow().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn selected(&self) -> Option<usize> {
        self.0.segments.selected()
    }

    /// Changes the selection without notifying.
    pub fn set_selected(&self, index: usize) {
        if index < self.len() {
            self.0.segments.write_selected(Some(index));
            self.show_selected();
        }
    }

    /// Changes the selection through the same path as a user's choice (notifies).
    pub fn select(&self, index: usize) {
        if index < self.len() {
            self.set_selected(index);
            self.0.handler.emit(index);
        }
    }

    /// Called with the index when the tab changes.
    pub fn on_select(&self, f: impl FnMut(usize) + 'static) {
        self.0.handler.put(Box::new(f));
    }

    /// The segmented control. Public as a backend-specific escape hatch.
    pub fn native_segmented_control(&self) -> Retained<UISegmentedControl> {
        self.0.segments.0.control.clone()
    }
}

// ----------------------------------------------------------------- Navbar

struct NavbarInner {
    native: Retained<Container>,
    _row: Row,
    title: Label,
    segments: Segments,
}

/// Horizontal navigation placed at the top of the screen.
///
/// A heading (`UILabel`) and items (`UISegmentedControl`) are laid out in a row. UIKit's
/// own `UINavigationBar` shows the window's title and [`Toolbar`](crate::Toolbar).
#[derive(Clone)]
pub struct Navbar(Rc<NavbarInner>);
impl_widget!(Navbar);

impl Navbar {
    pub(crate) fn new(mtm: MainThreadMarker, title: &str) -> Self {
        let label = Label::new(mtm, title);
        label.set_style(TextStyle::Heading);
        let segments = Segments::new(mtm, false);
        let row = Row::new(mtm, 12.0);
        row.push(&label.native_view(), false);
        row.push(&segments.0.strip, true);
        Self(Rc::new(NavbarInner {
            native: row.view(),
            _row: row,
            title: label,
            segments,
        }))
    }

    /// The heading at the leading end.
    pub fn set_title(&self, title: &str) {
        self.0.title.set_text(title);
    }

    pub fn title(&self) -> String {
        self.0.title.text()
    }

    /// Rebuilds the items. Indices change meaning, so the selection is cleared.
    pub fn set_items(&self, items: &[NavItem]) {
        self.0.segments.set_items(items);
    }

    pub fn len(&self) -> usize {
        self.0.segments.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn selected(&self) -> Option<usize> {
        self.0.segments.selected()
    }

    /// Changes the selection without notifying.
    pub fn set_selected(&self, index: usize) {
        self.0.segments.set_selected(index);
    }

    /// Changes the selection through the same path as a user's choice (notifies).
    pub fn select(&self, index: usize) {
        self.0.segments.select(index);
    }

    /// Called with the index when an item is chosen.
    pub fn on_select(&self, f: impl FnMut(usize) + 'static) {
        self.0.segments.on_select(f);
    }

    /// The segmented control. Public as a backend-specific escape hatch.
    pub fn native_segmented_control(&self) -> Retained<UISegmentedControl> {
        self.0.segments.0.control.clone()
    }
}

// ------------------------------------------------------------------- Dock

/// The width asked for per item when the size specification leaves it to the content.
const DOCK_ITEM_WIDTH: f64 = 76.0;

/// Half of the room `UITabBar` leaves for the icon above a label.
const DOCK_LABEL_RAISE: f64 = 12.0;

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "NauiDockDelegate"]
    #[ivars = Weak<DockInner>]
    struct DockDelegate;

    unsafe impl NSObjectProtocol for DockDelegate {}

    unsafe impl UITabBarDelegate for DockDelegate {
        #[unsafe(method(tabBar:didSelectItem:))]
        fn did_select(&self, _bar: &UITabBar, item: &UITabBarItem) {
            if let Some(inner) = self.ivars().upgrade() {
                // 何番目かはタグに入れてある。
                inner.handler.emit(item.tag() as usize);
            }
        }
    }
);

struct DockInner {
    native: Retained<UITabBar>,
    items: RefCell<Vec<Retained<UITabBarItem>>>,
    handler: ValueHandler<usize>,
    _delegate: Retained<DockDelegate>,
}

impl DockInner {
    /// Raises the labels to the middle of the bar where UIKit leaves room for an icon
    /// above them, which [`NavItem`] does not have: in a window of a phone's width that is
    /// not short. Elsewhere the label is beside the icon and already in the middle.
    fn center_labels(&self) {
        let traits = self.native.traitCollection();
        // SAFETY: どちらも読み取るだけ。
        let (across, down) = unsafe { (traits.horizontalSizeClass(), traits.verticalSizeClass()) };
        let compact = UIUserInterfaceSizeClass::Compact;
        let stacked = across == compact && down != compact;
        let offset = UIOffset {
            horizontal: 0.0,
            vertical: if stacked { -DOCK_LABEL_RAISE } else { 0.0 },
        };
        for item in self.items.borrow().iter() {
            if item.titlePositionAdjustment() != offset {
                item.setTitlePositionAdjustment(offset);
            }
        }
    }
}

/// Horizontal navigation placed at the bottom of the screen (`UITabBar`).
///
/// **Placement is the app's job.** Put it last in a vertical stack and give the
/// element before it [`naui_core::Length::Fill`] or a `Spacer` to push it to the
/// bottom.
#[derive(Clone)]
pub struct Dock(Rc<DockInner>);
impl_widget!(Dock);

impl Dock {
    pub(crate) fn new(mtm: MainThreadMarker) -> Self {
        let native = UITabBar::new(mtm);
        let this = Self(Rc::new_cyclic(|weak: &Weak<DockInner>| {
            let delegate = DockDelegate::alloc(mtm).set_ivars(weak.clone());
            // SAFETY: NSObject の init を呼ぶだけ。
            let delegate: Retained<DockDelegate> = unsafe { msg_send![super(delegate), init] };
            native.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
            DockInner {
                native,
                items: RefCell::new(Vec::new()),
                handler: ValueHandler::default(),
                _delegate: delegate,
            }
        }));
        let weak = Rc::downgrade(&this.0);
        layout::set_natural(&this.0.native, move |available| {
            weak.upgrade().map_or((0.0, 0.0), |inner| {
                inner.center_labels();
                let wanted = DOCK_ITEM_WIDTH * inner.items.borrow().len().max(1) as f64;
                let width = wanted.min(available.width);
                let height = inner
                    .native
                    .sizeThatFits(CGSize::new(width, f64::from(f32::MAX)))
                    .height;
                (width, height)
            })
        });
        this
    }

    /// Rebuilds the items. Indices change meaning, so the selection is cleared.
    pub fn set_items(&self, items: &[NavItem]) {
        let mtm = MainThreadMarker::from(&*self.0.native);
        let items: Vec<Retained<UITabBarItem>> = items
            .iter()
            .enumerate()
            .map(|(index, item)| {
                let native = UITabBarItem::initWithTitle_image_tag(
                    UITabBarItem::alloc(mtm),
                    Some(&NSString::from_str(&item.label)),
                    None,
                    index as isize,
                );
                native.setEnabled(item.enabled);
                native
            })
            .collect();
        self.0.native.setSelectedItem(None);
        self.0
            .native
            .setItems(Some(&NSArray::from_retained_slice(&items)));
        *self.0.items.borrow_mut() = items;
        self.0.center_labels();
        layout::invalidate(&self.0.native);
    }

    pub fn len(&self) -> usize {
        self.0.items.borrow().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn selected(&self) -> Option<usize> {
        let index = self.0.native.selectedItem()?.tag() as usize;
        (index < self.len()).then_some(index)
    }

    /// Changes the selection without notifying.
    pub fn set_selected(&self, index: usize) {
        let item = self.0.items.borrow().get(index).cloned();
        if let Some(item) = item {
            self.0.native.setSelectedItem(Some(&item));
        }
    }

    /// Changes the selection through the same path as a user's choice (notifies).
    pub fn select(&self, index: usize) {
        if index < self.len() {
            self.set_selected(index);
            self.0.handler.emit(index);
        }
    }

    /// Called with the index when an item is chosen.
    pub fn on_select(&self, f: impl FnMut(usize) + 'static) {
        self.0.handler.put(Box::new(f));
    }
}

// ------------------------------------------------------------------- Menu

struct MenuInner {
    native: Retained<UIView>,
    stack: Stack,
    buttons: RefCell<Vec<Tappable>>,
    handler: ValueHandler<usize>,
    selected: Cell<Option<usize>>,
}

/// A vertical list of navigation items.
///
/// Borderless buttons, the selected one tinted, are stacked vertically. Note that it is
/// not a popup menu.
#[derive(Clone)]
pub struct Menu(Rc<MenuInner>);
impl_widget!(Menu);

impl Menu {
    pub(crate) fn new(mtm: MainThreadMarker) -> Self {
        let stack = Stack::new(mtm, Orientation::Vertical);
        stack.set_spacing(2.0);
        // どの項目も、いちばん長い項目の幅にそろえる。
        stack.set_align(Align::Fill);
        Self(Rc::new(MenuInner {
            native: stack.native_view(),
            stack,
            buttons: RefCell::new(Vec::new()),
            handler: ValueHandler::default(),
            selected: Cell::new(None),
        }))
    }

    /// Rebuilds the items. The previous items are removed and the selection is cleared.
    pub fn set_items(&self, items: &[NavItem]) {
        let mtm = MainThreadMarker::from(&*self.0.native);
        self.0.stack.clear();
        self.0.selected.set(None);
        let buttons: Vec<Tappable> = items
            .iter()
            .enumerate()
            .map(|(index, item)| {
                let button = configured_button(mtm, &menu_configuration(mtm, &item.label, false));
                button.setContentHorizontalAlignment(UIControlContentHorizontalAlignment::Leading);
                button.setEnabled(item.enabled);
                set_traits(&button, button_role(), false);
                let weak = Rc::downgrade(&self.0);
                let target =
                    ActionTarget::on_control(&button, UIControlEvents::TouchUpInside, move || {
                        if let Some(inner) = weak.upgrade() {
                            Menu(inner).select(index);
                        }
                    });
                self.0.stack.append(&Part::of(&button));
                (button, target)
            })
            .collect();
        release_later(mtm, self.0.buttons.replace(buttons));
    }

    /// Matches the buttons' look to the selection.
    fn mark_selected(&self, index: usize) {
        let previous = self.0.selected.replace(Some(index));
        if previous == Some(index) {
            return;
        }
        let buttons = self.0.buttons.borrow();
        for (position, selected) in [(previous, false), (Some(index), true)] {
            let Some((button, _)) = position.and_then(|position| buttons.get(position)) else {
                continue;
            };
            let label = button
                .configuration()
                .and_then(|configuration| configuration.title())
                .map_or_else(String::new, |title| title.to_string());
            let mtm = MainThreadMarker::from(&**button);
            button.setConfiguration(Some(&menu_configuration(mtm, &label, selected)));
            set_traits(button, button_role(), selected);
        }
    }

    pub fn len(&self) -> usize {
        self.0.buttons.borrow().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn selected(&self) -> Option<usize> {
        self.0.selected.get()
    }

    /// Changes the selection without notifying.
    pub fn set_selected(&self, index: usize) {
        if index < self.len() {
            self.mark_selected(index);
        }
    }

    /// Changes the selection through the same path as a user's choice (notifies).
    pub fn select(&self, index: usize) {
        if index < self.len() {
            self.mark_selected(index);
            self.0.handler.emit(index);
        }
    }

    /// Called with the index when an item is chosen.
    pub fn on_select(&self, f: impl FnMut(usize) + 'static) {
        self.0.handler.put(Box::new(f));
    }
}

fn button_role() -> UIAccessibilityTraits {
    // SAFETY: UIKit が持つ定数。
    unsafe { UIAccessibilityTraitButton }
}

fn link_role() -> UIAccessibilityTraits {
    // SAFETY: UIKit が持つ定数。
    unsafe { UIAccessibilityTraitLink }
}

fn menu_configuration(
    mtm: MainThreadMarker,
    label: &str,
    selected: bool,
) -> Retained<UIButtonConfiguration> {
    let configuration = if selected {
        UIButtonConfiguration::tintedButtonConfiguration(mtm)
    } else {
        let plain = UIButtonConfiguration::plainButtonConfiguration(mtm);
        plain.setBaseForegroundColor(Some(&UIColor::labelColor()));
        plain
    };
    configuration.setTitle(Some(&NSString::from_str(label)));
    configuration.setContentInsets(NSDirectionalEdgeInsets {
        top: 10.0,
        leading: 14.0,
        bottom: 10.0,
        trailing: 14.0,
    });
    configuration
}

// ------------------------------------------------------------ Breadcrumbs

struct BreadcrumbsInner {
    native: Retained<Strip>,
    row: Row,
    buttons: RefCell<Vec<Tappable>>,
    handler: ValueHandler<usize>,
    selected: Cell<Option<usize>>,
}

/// Breadcrumbs (`UIButton`s divided by chevrons).
///
/// Lays out the current position in a hierarchy from the leading edge. Tapping an
/// item calls [`Breadcrumbs::on_select`] with its index.
#[derive(Clone)]
pub struct Breadcrumbs(Rc<BreadcrumbsInner>);
impl_widget!(Breadcrumbs);

impl Breadcrumbs {
    pub(crate) fn new(mtm: MainThreadMarker) -> Self {
        let row = Row::new(mtm, 6.0);
        Self(Rc::new(BreadcrumbsInner {
            native: Strip::new(mtm, &row.view(), false),
            row,
            buttons: RefCell::new(Vec::new()),
            handler: ValueHandler::default(),
            selected: Cell::new(None),
        }))
    }

    /// Rebuilds the hierarchy. The last item becomes the current position.
    pub fn set_items(&self, items: &[NavItem]) {
        let mtm = MainThreadMarker::from(&*self.0.native);
        self.0.row.clear();
        let buttons: Vec<Tappable> = items
            .iter()
            .enumerate()
            .map(|(index, item)| {
                if index > 0 {
                    self.0.row.push(&chevron(mtm), false);
                }
                let button = configured_button(mtm, &text_configuration(mtm, &item.label));
                button.setEnabled(item.enabled);
                set_traits(&button, button_role(), false);
                let weak = Rc::downgrade(&self.0);
                let target =
                    ActionTarget::on_control(&button, UIControlEvents::TouchUpInside, move || {
                        if let Some(inner) = weak.upgrade() {
                            Breadcrumbs(inner).select(index);
                        }
                    });
                self.0.row.push(&button, false);
                (button, target)
            })
            .collect();
        release_later(mtm, self.0.buttons.replace(buttons));
        // 末尾がいまいる場所。
        self.0.selected.set(items.len().checked_sub(1));
        self.mark_selected();
        layout::invalidate(&self.0.native);
    }

    /// Colors the items: the current position as text, the others as links.
    fn mark_selected(&self) {
        let selected = self.0.selected.get();
        let buttons = self.0.buttons.borrow();
        for (index, (button, _)) in buttons.iter().enumerate() {
            let current = Some(index) == selected;
            configure(button, |configuration| {
                let color = if current {
                    UIColor::labelColor()
                } else {
                    UIColor::tintColor()
                };
                configuration.setBaseForegroundColor(Some(&color));
            });
            set_traits(button, button_role(), current);
        }
        if let Some(index) = selected {
            let count = buttons.len() as f64;
            let part = |index: usize| index as f64 / count;
            self.0.native.reveal(part(index), part(index + 1));
        }
    }

    pub fn len(&self) -> usize {
        self.0.buttons.borrow().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The current position. The last item by default.
    pub fn selected(&self) -> Option<usize> {
        self.0.selected.get()
    }

    /// Changes the current position without notifying.
    pub fn set_selected(&self, index: usize) {
        if index < self.len() && self.0.selected.replace(Some(index)) != Some(index) {
            self.mark_selected();
        }
    }

    /// Changes the selection through the same path as a user's choice (notifies).
    pub fn select(&self, index: usize) {
        if index < self.len() {
            self.set_selected(index);
            self.0.handler.emit(index);
        }
    }

    /// Called with the index when an item is chosen.
    pub fn on_select(&self, f: impl FnMut(usize) + 'static) {
        self.0.handler.put(Box::new(f));
    }
}

/// The divider between breadcrumbs. Turns around in a right-to-left layout.
fn chevron(mtm: MainThreadMarker) -> Retained<UIImageView> {
    let image = UIImage::systemImageNamed(&NSString::from_str("chevron.compact.forward"));
    let view = UIImageView::initWithImage(UIImageView::alloc(mtm), image.as_deref());
    // SAFETY: 空を渡していない。
    unsafe { view.setTintColor(Some(&UIColor::tertiaryLabelColor())) };
    view
}

/// A configuration that is only text, with room for a finger above and below.
fn text_configuration(mtm: MainThreadMarker, text: &str) -> Retained<UIButtonConfiguration> {
    let configuration = UIButtonConfiguration::plainButtonConfiguration(mtm);
    configuration.setTitle(Some(&NSString::from_str(text)));
    configuration.setContentInsets(NSDirectionalEdgeInsets {
        top: 8.0,
        leading: 0.0,
        bottom: 8.0,
        trailing: 0.0,
    });
    configuration
}

// ------------------------------------------------------------- Pagination

struct PaginationInner {
    native: Retained<UIPageControl>,
    count: Cell<usize>,
    handler: ValueHandler<usize>,
    target: RefCell<Option<Retained<ActionTarget>>>,
}

/// Pagination (`UIPageControl`).
///
/// It shows a dot per page rather than numbers. A tap beside the current dot moves one
/// page, and dragging along the dots goes through the pages.
#[derive(Clone)]
pub struct Pagination(Rc<PaginationInner>);
impl_widget!(Pagination);

impl Pagination {
    pub(crate) fn new(mtm: MainThreadMarker, page_count: usize) -> Self {
        let native = UIPageControl::new(mtm);
        // 既定の点は白く、明るい背景の上で見えない。
        native.setPageIndicatorTintColor(Some(&UIColor::tertiaryLabelColor()));
        native.setCurrentPageIndicatorTintColor(Some(&UIColor::labelColor()));
        let this = Self(Rc::new(PaginationInner {
            native,
            count: Cell::new(0),
            handler: ValueHandler::default(),
            target: RefCell::new(None),
        }));
        let weak = Rc::downgrade(&this.0);
        let target =
            ActionTarget::on_control(&this.0.native, UIControlEvents::ValueChanged, move || {
                if let Some(this) = weak.upgrade().map(Pagination) {
                    this.0.handler.emit(this.page());
                }
            });
        *this.0.target.borrow_mut() = Some(target);
        this.set_page_count(page_count);
        this
    }

    /// Changes the number of pages, and goes to the first one without notifying.
    pub fn set_page_count(&self, count: usize) {
        self.0.count.set(count);
        self.0.native.setNumberOfPages(count as isize);
        self.0.native.setCurrentPage(0);
        layout::invalidate(&self.0.native);
    }

    pub fn page_count(&self) -> usize {
        self.0.count.get()
    }

    /// The current page (starting at 0).
    pub fn page(&self) -> usize {
        usize::try_from(self.0.native.currentPage()).unwrap_or(0)
    }

    /// Changes the page without notifying.
    pub fn set_page(&self, page: usize) {
        if page < self.page_count() {
            self.0.native.setCurrentPage(page as isize);
        }
    }

    /// Changes the page through the same path as a user's choice (notifies).
    pub fn select(&self, page: usize) {
        if page < self.page_count() {
            self.set_page(page);
            self.0.handler.emit(page);
        }
    }

    /// Goes to the previous page. Does nothing on the first page.
    pub fn go_previous(&self) {
        if let Some(page) = self.page().checked_sub(1) {
            self.select(page);
        }
    }

    /// Goes to the next page. Does nothing on the last page.
    pub fn go_next(&self) {
        self.select(self.page() + 1);
    }

    /// Called with the page number (starting at 0) when the page changes.
    pub fn on_change(&self, f: impl FnMut(usize) + 'static) {
        self.0.handler.put(Box::new(f));
    }
}

// ------------------------------------------------------------------- Link

struct LinkInner {
    native: Retained<UIButton>,
    text: RefCell<String>,
    /// Shared with the target, so that the result of `set_href` takes effect on a tap.
    href: Rc<RefCell<String>>,
    /// `on_click`. Held apart from the target so that [`Link::click`] can notify
    /// without opening `href`.
    handler: Rc<EventHandler>,
    _target: Retained<ActionTarget>,
}

/// A link.
///
/// UIKit has no dedicated link control, so it is a plain `UIButton` in the link color
/// (`UIColor.link`). Tapping it opens `href` with the default app, and then
/// [`Link::on_click`] is called.
#[derive(Clone)]
pub struct Link(Rc<LinkInner>);
impl_widget!(Link);

impl Link {
    pub(crate) fn new(mtm: MainThreadMarker, text: &str, href: &str) -> Self {
        let configuration = text_configuration(mtm, text);
        configuration.setBaseForegroundColor(Some(&UIColor::linkColor()));
        let native = configured_button(mtm, &configuration);
        set_traits(&native, link_role(), false);

        let href = Rc::new(RefCell::new(href.to_string()));
        let handler: Rc<EventHandler> = Rc::default();
        // href を開いてから利用者の通知先を呼ぶ。通知先が無くても href は開く。
        let target = ActionTarget::on_control(&native, UIControlEvents::TouchUpInside, {
            let href = href.clone();
            let handler = handler.clone();
            move || {
                let href = href.borrow().clone();
                if !href.is_empty() {
                    if let Err(error) = crate::open_url(&href) {
                        eprintln!("naui-ios: could not open the link: {error}");
                    }
                }
                handler.fire();
            }
        });
        Self(Rc::new(LinkInner {
            native,
            text: RefCell::new(text.to_string()),
            href,
            handler,
            _target: target,
        }))
    }

    pub fn text(&self) -> String {
        self.0.text.borrow().clone()
    }

    pub fn set_text(&self, text: &str) {
        if self.0.text.replace(text.to_string()) != text {
            configure(&self.0.native, |configuration| {
                configuration.setTitle(Some(&NSString::from_str(text)));
            });
        }
    }

    pub fn href(&self) -> String {
        self.0.href.borrow().clone()
    }

    pub fn set_href(&self, href: &str) {
        *self.0.href.borrow_mut() = href.to_string();
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.0.native.setEnabled(enabled);
        set_traits(&self.0.native, link_role(), false);
    }

    /// Called on tap. Setting it again removes the previous one.
    ///
    /// If `href` is not empty, it is opened before the callback.
    pub fn on_click(&self, f: impl FnMut() + 'static) {
        self.0.handler.put(Box::new(f));
    }

    /// Notifies [`on_click`](Self::on_click) as a user's tap does, **without
    /// opening `href`** (for tests and automation). Does nothing while disabled.
    pub fn click(&self) {
        if self.0.native.isEnabled() {
            self.0.handler.fire();
        }
    }
}
