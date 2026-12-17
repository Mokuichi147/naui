//! The toolbar of a window (`UIBarButtonItem`s).
//!
//! A few items go into the navigation bar. More than fit there go into the bar along
//! the bottom edge, which is where iPhone apps put them, and those beyond its width
//! into a menu at its end.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use naui_core::ToolbarItem;
use objc2::rc::Retained;
use objc2::{msg_send, sel, MainThreadMarker, MainThreadOnly};
use objc2_foundation::{NSArray, NSString};
use objc2_ui_kit::{
    UIBarButtonItem, UIBarButtonItemStyle, UIImage, UIMenu, UIMenuElement, UITraitEnvironment as _,
    UIUserInterfaceSizeClass, UIViewController,
};

use crate::trampoline::{ActionTarget, ValueHandler};
use crate::window::WeakWindow;

/// How many items the navigation bar takes on a narrow screen. Four still
/// leave the title room on an iPhone; more go into the bar at the bottom.
const NAVIGATION_BAR_ITEMS: usize = 4;
/// How many buttons the bar at the bottom takes before the rest go into a menu.
const BOTTOM_BAR_ITEMS: usize = 6;

struct ToolbarInner {
    mtm: MainThreadMarker,
    items: RefCell<Vec<ToolbarItem>>,
    natives: RefCell<Vec<Option<Retained<UIBarButtonItem>>>>,
    targets: RefCell<Vec<Retained<ActionTarget>>>,
    handler: ValueHandler<usize>,
    enabled: Cell<bool>,
    window: RefCell<Option<WeakWindow>>,
}

/// A toolbar attached to a window.
#[derive(Clone)]
pub struct Toolbar(Rc<ToolbarInner>);

impl Toolbar {
    pub(crate) fn new(mtm: MainThreadMarker) -> Self {
        Self(Rc::new(ToolbarInner {
            mtm,
            items: RefCell::new(Vec::new()),
            natives: RefCell::new(Vec::new()),
            targets: RefCell::new(Vec::new()),
            handler: ValueHandler::default(),
            enabled: Cell::new(true),
            window: RefCell::new(None),
        }))
    }

    pub(crate) fn is_same(&self, other: &Toolbar) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }

    /// Remembers the window whose bars have to follow the items.
    pub(crate) fn attach(&self, window: Option<WeakWindow>) {
        *self.0.window.borrow_mut() = window;
    }

    fn refresh_window(&self) {
        let window = self
            .0
            .window
            .borrow()
            .as_ref()
            .and_then(WeakWindow::upgrade);
        if let Some(window) = window {
            window.refresh_bars();
        }
    }

    /// Rebuilds the items. The previous items are removed.
    ///
    /// The index is the position in the sequence including separators.
    pub fn set_items(&self, items: &[ToolbarItem]) {
        let mtm = self.0.mtm;
        *self.0.items.borrow_mut() = items.to_vec();
        let mut targets = Vec::new();
        let natives = items
            .iter()
            .enumerate()
            .map(|(index, item)| {
                if item.is_separator() {
                    return None;
                }
                let weak = Rc::downgrade(&self.0);
                let target = ActionTarget::new(mtm, move || {
                    if let Some(inner) = weak.upgrade() {
                        Toolbar(inner).activate(index);
                    }
                });
                let label = NSString::from_str(&item.label);
                let image = UIImage::systemImageNamed(&NSString::from_str(item.icon.sf_symbol()));
                // SAFETY: `invoke:` は送り手を 1 つ受け取るアクションで、的は持ち続ける。
                let native = unsafe {
                    UIBarButtonItem::initWithImage_style_target_action(
                        UIBarButtonItem::alloc(mtm),
                        image.as_deref(),
                        UIBarButtonItemStyle::Plain,
                        Some(&target),
                        Some(sel!(invoke:)),
                    )
                };
                // 名前は読み上げと、入り切らないときのメニューに使われる。
                native.setTitle(Some(&label));
                // SAFETY: `accessibilityLabel` は NSObject が持つ、写して持つ文字列。
                let _: () = unsafe { msg_send![&*native, setAccessibilityLabel: &*label] };
                targets.push(target);
                Some(native)
            })
            .collect();
        *self.0.natives.borrow_mut() = natives;
        *self.0.targets.borrow_mut() = targets;
        self.apply_enabled();
        self.refresh_window();
    }

    /// Whether the items go into the navigation bar rather than the bottom edge.
    pub(crate) fn fits_navigation_bar(&self, controller: &UIViewController) -> bool {
        let count = self.0.natives.borrow().iter().flatten().count();
        // SAFETY: 生きているコントローラの特性を、メインスレッドで読むだけ。
        let width = unsafe { controller.traitCollection().horizontalSizeClass() };
        count <= NAVIGATION_BAR_ITEMS || width == UIUserInterfaceSizeClass::Regular
    }

    /// The items in order, with a gap where a separator is.
    pub(crate) fn bar_items(&self) -> Vec<Retained<UIBarButtonItem>> {
        self.0
            .natives
            .borrow()
            .iter()
            .map(|native| {
                native
                    .clone()
                    .unwrap_or_else(|| UIBarButtonItem::fixedSpaceItemOfWidth(12.0, self.0.mtm))
            })
            .collect()
    }

    /// The items for the bar at the bottom, spread over its width.
    pub(crate) fn bottom_items(&self, mtm: MainThreadMarker) -> Vec<Retained<UIBarButtonItem>> {
        let natives = self.0.natives.borrow();
        let mut buttons: Vec<Retained<UIBarButtonItem>> =
            natives.iter().flatten().cloned().collect();
        if buttons.len() > BOTTOM_BAR_ITEMS {
            buttons.truncate(BOTTOM_BAR_ITEMS - 1);
            buttons.push(self.more_button(mtm, BOTTOM_BAR_ITEMS - 1));
        }
        let mut items = Vec::new();
        for button in buttons {
            if !items.is_empty() {
                items.push(UIBarButtonItem::flexibleSpaceItem(mtm));
            }
            items.push(button);
        }
        items
    }

    /// A button with a menu of the items after the first `shown`.
    fn more_button(&self, mtm: MainThreadMarker, shown: usize) -> Retained<UIBarButtonItem> {
        let items = self.0.items.borrow();
        let elements: Vec<Retained<UIMenuElement>> = items
            .iter()
            .enumerate()
            .filter(|(_, item)| !item.is_separator())
            .skip(shown)
            .map(|(index, item)| {
                let weak = Rc::downgrade(&self.0);
                crate::menu_bar::action(
                    mtm,
                    &item.label,
                    Some(item.icon.sf_symbol()),
                    item.enabled && self.0.enabled.get(),
                    None,
                    move || {
                        if let Some(inner) = weak.upgrade() {
                            Toolbar(inner).activate(index);
                        }
                    },
                )
            })
            .collect();
        let menu = UIMenu::menuWithChildren(&NSArray::from_retained_slice(&elements), mtm);
        crate::menu_bar::menu_button(mtm, "ellipsis", &menu)
    }

    /// The number of items, separators included.
    pub fn len(&self) -> usize {
        self.0.items.borrow().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Enables or disables one item. Does nothing for separators or out of range.
    pub fn set_item_enabled(&self, index: usize, enabled: bool) {
        {
            let mut items = self.0.items.borrow_mut();
            let Some(item) = items.get_mut(index).filter(|item| !item.is_separator()) else {
                return;
            };
            item.enabled = enabled;
        }
        self.enabled_changed();
    }

    /// Whether the item can be pressed now. `false` for separators and out of range.
    pub fn is_item_enabled(&self, index: usize) -> bool {
        self.0.enabled.get()
            && self
                .0
                .items
                .borrow()
                .get(index)
                .is_some_and(|item| !item.is_separator() && item.enabled)
    }

    /// Enables or disables the whole toolbar. Per-item settings are kept.
    pub fn set_enabled(&self, enabled: bool) {
        self.0.enabled.set(enabled);
        self.enabled_changed();
    }

    fn enabled_changed(&self) {
        self.apply_enabled();
        // メニューへ入った項目は、組み直さないと変わらない。
        if self.0.natives.borrow().iter().flatten().count() > BOTTOM_BAR_ITEMS {
            self.refresh_window();
        }
    }

    fn apply_enabled(&self) {
        let natives = self.0.natives.borrow();
        for (index, native) in natives.iter().enumerate() {
            if let Some(native) = native {
                native.setEnabled(self.is_item_enabled(index));
            }
        }
    }

    /// Runs the item as if the user had pressed it.
    ///
    /// Does nothing for separators, disabled items or out of range.
    pub fn activate(&self, index: usize) {
        if self.is_item_enabled(index) {
            self.0.handler.emit(index);
        }
    }

    /// Called with the index when an item is pressed. Setting it again removes the
    /// previous callback.
    pub fn on_activate(&self, f: impl FnMut(usize) + 'static) {
        self.0.handler.put(Box::new(f));
    }

    /// The `UIBarButtonItem` for the item. `None` for separators and out of range.
    pub fn native_item(&self, index: usize) -> Option<Retained<UIBarButtonItem>> {
        self.0.natives.borrow().get(index)?.clone()
    }
}
