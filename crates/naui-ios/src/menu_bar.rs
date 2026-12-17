//! The application menu.
//!
//! It is shown as a menu button in the window's navigation bar (`UIMenu`), and where
//! the system has a menu bar (iPad) it is added to it as well, through
//! `buildMenuWithBuilder:`.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use naui_core::{Key, KeyEvent, MenuHandler, MenuItem, MenuSpec, Shortcut};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{sel, MainThreadMarker, MainThreadOnly};
use objc2_foundation::{NSArray, NSNumber, NSString};
use objc2_ui_kit::{
    UIAction, UIBarButtonItem, UICommand, UIImage, UIKeyCommand, UIKeyModifierFlags, UIMenu,
    UIMenuBuilder, UIMenuElement, UIMenuElementAttributes, UIMenuElementState, UIMenuOptions,
    UIMenuSystem,
};

use crate::trampoline::EventHandler;
use crate::window::WeakWindow;

struct MenuBarInner {
    this: Weak<MenuBarInner>,
    mtm: MainThreadMarker,
    menus: RefCell<Vec<MenuSpec>>,
    handler: MenuHandler,
    enabled: Cell<bool>,
    window: RefCell<Option<WeakWindow>>,
    button: RefCell<Option<Retained<UIBarButtonItem>>>,
}

/// Receives the path of the item chosen.
pub(crate) type Choose = Rc<dyn Fn(&[usize])>;

/// The application menu attached to a window.
#[derive(Clone)]
pub struct MenuBar(Rc<MenuBarInner>);

impl MenuBarInner {
    /// Flips the check mark if there is one, and notifies.
    fn choose(&self, path: &[usize]) {
        let flipped = {
            let mut menus = self.menus.borrow_mut();
            match MenuSpec::item_at_mut(&mut menus, path) {
                Some(entry) if entry.is_checkable() => {
                    entry.checked = Some(entry.checked != Some(true));
                    true
                }
                _ => false,
            }
        };
        if flipped {
            self.changed();
        }
        self.handler.emit(path);
    }

    /// Rebuilds the menus from what is remembered. `UIMenu` cannot be changed.
    fn changed(&self) {
        let button = self.button.borrow().clone();
        if let Some(button) = button {
            button.setMenu(Some(&self.build()));
            button.setEnabled(self.enabled.get());
        }
        if self.window.borrow().is_some() {
            rebuild_system_menu(self.mtm);
        }
    }

    fn build(&self) -> Retained<UIMenu> {
        let weak = self.this.clone();
        let menus = self.menus.borrow();
        let children: Vec<Retained<UIMenuElement>> = menus
            .iter()
            .enumerate()
            .map(|(index, spec)| {
                let choose = {
                    let weak = weak.clone();
                    Rc::new(move |path: &[usize]| {
                        if let Some(inner) = weak.upgrade() {
                            inner.choose(path);
                        }
                    })
                };
                let items = menu_elements(self.mtm, &spec.items, &[index], true, choose);
                into_element(menu(self.mtm, &spec.title, &items, UIMenuOptions::empty()))
            })
            .collect();
        menu(self.mtm, "", &children, UIMenuOptions::empty())
    }
}

fn into_element(menu: Retained<UIMenu>) -> Retained<UIMenuElement> {
    Retained::into_super(menu)
}

/// A `UIMenu` with a title.
pub(crate) fn menu(
    mtm: MainThreadMarker,
    title: &str,
    children: &[Retained<UIMenuElement>],
    options: UIMenuOptions,
) -> Retained<UIMenu> {
    UIMenu::menuWithTitle_image_identifier_options_children(
        &NSString::from_str(title),
        None,
        None,
        options,
        &NSArray::from_retained_slice(children),
        mtm,
    )
}

/// A menu item that runs `f`.
pub(crate) fn action(
    mtm: MainThreadMarker,
    title: &str,
    symbol: Option<&str>,
    enabled: bool,
    checked: Option<bool>,
    f: impl FnMut() + 'static,
) -> Retained<UIMenuElement> {
    let handler = EventHandler::default();
    handler.put(Box::new(f));
    let block = block2::RcBlock::new(move |_: std::ptr::NonNull<UIAction>| handler.fire());
    let image = symbol.and_then(|name| UIImage::systemImageNamed(&NSString::from_str(name)));
    // SAFETY: ブロックは UIAction が複製して持ち、メインスレッドで呼ぶ。
    let action = unsafe {
        UIAction::actionWithTitle_image_identifier_handler(
            &NSString::from_str(title),
            image.as_deref(),
            None,
            block2::RcBlock::as_ptr(&block),
            mtm,
        )
    };
    if !enabled {
        action.setAttributes(UIMenuElementAttributes::Disabled);
    }
    if checked == Some(true) {
        action.setState(UIMenuElementState::On);
    }
    Retained::into_super(action)
}

/// Builds menu elements from `items`. Runs of items between separators become inline
/// groups, which UIKit divides with a line.
pub(crate) fn menu_elements(
    mtm: MainThreadMarker,
    items: &[MenuItem],
    path: &[usize],
    enabled: bool,
    choose: Choose,
) -> Vec<Retained<UIMenuElement>> {
    let mut groups: Vec<Vec<Retained<UIMenuElement>>> = vec![Vec::new()];
    for (index, item) in items.iter().enumerate() {
        if item.is_separator() {
            groups.push(Vec::new());
            continue;
        }
        let path: Vec<usize> = path.iter().copied().chain([index]).collect();
        let enabled = enabled && item.enabled;
        let element = match &item.submenu {
            // 押せないサブメニューは開けないよう、ただの押せない項目にする。
            Some(_) if !enabled => action(mtm, &item.label, None, false, None, || {}),
            Some(children) => {
                let children = menu_elements(mtm, children, &path, enabled, choose.clone());
                into_element(menu(mtm, &item.label, &children, UIMenuOptions::empty()))
            }
            None => {
                let choose = choose.clone();
                action(mtm, &item.label, None, enabled, item.checked, move || {
                    choose(&path);
                })
            }
        };
        if let Some(group) = groups.last_mut() {
            group.push(element);
        }
    }
    groups.retain(|group| !group.is_empty());
    if groups.len() <= 1 {
        return groups.pop().unwrap_or_default();
    }
    groups
        .iter()
        .map(|group| into_element(menu(mtm, "", group, UIMenuOptions::DisplayInline)))
        .collect()
}

/// A bar button that opens a menu.
pub(crate) fn menu_button(
    mtm: MainThreadMarker,
    symbol: &str,
    menu: &UIMenu,
) -> Retained<UIBarButtonItem> {
    let image = UIImage::systemImageNamed(&NSString::from_str(symbol));
    UIBarButtonItem::initWithImage_menu(UIBarButtonItem::alloc(mtm), image.as_deref(), Some(menu))
}

impl MenuBar {
    pub(crate) fn new(mtm: MainThreadMarker) -> Self {
        Self(Rc::new_cyclic(|this| MenuBarInner {
            this: this.clone(),
            mtm,
            menus: RefCell::new(Vec::new()),
            handler: MenuHandler::default(),
            enabled: Cell::new(true),
            window: RefCell::new(None),
            button: RefCell::new(None),
        }))
    }

    pub(crate) fn is_same(&self, other: &MenuBar) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }

    pub(crate) fn attach(&self, window: Option<WeakWindow>) {
        *self.0.window.borrow_mut() = window;
    }

    /// The button in the navigation bar that opens the menus.
    pub(crate) fn bar_button(&self) -> Retained<UIBarButtonItem> {
        let existing = self.0.button.borrow().clone();
        if let Some(button) = existing {
            return button;
        }
        let button = menu_button(self.0.mtm, "line.3.horizontal", &self.0.build());
        button.setEnabled(self.0.enabled.get());
        *self.0.button.borrow_mut() = Some(button.clone());
        button
    }

    /// Rebuilds the menus. The previous menus are removed.
    pub fn set_menus(&self, menus: &[MenuSpec]) {
        *self.0.menus.borrow_mut() = menus.to_vec();
        self.0.changed();
    }

    /// The number of headings.
    pub fn len(&self) -> usize {
        self.0.menus.borrow().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The number of items under one heading, separators included. `0` if out of
    /// range.
    pub fn menu_len(&self, menu: usize) -> usize {
        self.0
            .menus
            .borrow()
            .get(menu)
            .map_or(0, |spec| spec.items.len())
    }

    /// Changes one item, and rebuilds the menus if `change` says it did.
    fn change_item(&self, path: &[usize], change: impl FnOnce(&mut MenuItem) -> bool) {
        let changed = {
            let mut menus = self.0.menus.borrow_mut();
            MenuSpec::item_at_mut(&mut menus, path).is_some_and(change)
        };
        if changed {
            self.0.changed();
        }
    }

    /// Enables or disables the item at `path`. Does nothing for separators or out of
    /// range.
    pub fn set_item_enabled(&self, path: &[usize], enabled: bool) {
        self.change_item(path, |entry| {
            let changes = !entry.is_separator() && entry.enabled != enabled;
            if changes {
                entry.enabled = enabled;
            }
            changes
        });
    }

    /// Whether the item at `path` can be pressed now. `false` for separators, submenu
    /// headings and out of range.
    pub fn is_item_enabled(&self, path: &[usize]) -> bool {
        self.0.enabled.get() && MenuSpec::can_choose(&self.0.menus.borrow(), path)
    }

    /// Turns the check mark of the item at `path` on or off, without notifying. Does
    /// nothing for items without a check mark.
    pub fn set_item_checked(&self, path: &[usize], checked: bool) {
        self.change_item(path, |entry| {
            let changes = entry.is_checkable() && entry.checked != Some(checked);
            if changes {
                entry.checked = Some(checked);
            }
            changes
        });
    }

    /// Whether the check mark of the item at `path` is on.
    pub fn is_item_checked(&self, path: &[usize]) -> bool {
        MenuSpec::item_at(&self.0.menus.borrow(), path)
            .is_some_and(|entry| entry.is_checkable() && entry.checked == Some(true))
    }

    /// Enables or disables the whole menu bar. Per-item settings are kept.
    pub fn set_enabled(&self, enabled: bool) {
        if self.0.enabled.replace(enabled) != enabled {
            self.0.changed();
        }
    }

    /// Runs the item at `path` as if the user had chosen it.
    ///
    /// Does nothing for separators, submenu headings, disabled items or out of range.
    pub fn activate(&self, path: &[usize]) {
        if self.is_item_enabled(path) {
            self.0.choose(path);
        }
    }

    /// If `event` is the shortcut of an item that can be chosen now, runs it and
    /// returns `true`.
    pub(crate) fn press_shortcut(&self, event: &KeyEvent) -> bool {
        if !self.0.enabled.get() {
            return false;
        }
        let hit = MenuSpec::find_shortcut(&self.0.menus.borrow(), |s| s.matches_event(event));
        let Some(path) = hit else {
            return false;
        };
        self.0.choose(&path);
        true
    }

    /// Called with the item's path when an item is chosen. Setting it again removes
    /// the previous callback.
    pub fn on_activate(&self, f: impl FnMut(&[usize]) + 'static) {
        self.0.handler.set(f);
    }

    /// The `UIMenu` as it is now. `UIMenu` cannot be changed, so a new one is made each
    /// time something in the menus changes.
    pub fn native_menu(&self) -> Retained<UIMenu> {
        self.0.build()
    }
}

// ---------------------------------------------------------- システムのメニューバー

/// Has the system ask for the menus again.
pub(crate) fn rebuild_system_menu(mtm: MainThreadMarker) {
    UIMenuSystem::mainSystem(mtm).setNeedsRebuild();
}

/// The body of `buildMenuWithBuilder:`: adds the menus of the window in front after the
/// system's own.
pub(crate) fn build_system_menu(
    mtm: MainThreadMarker,
    builder: &ProtocolObject<dyn UIMenuBuilder>,
) {
    let Some(menu_bar) = crate::window::active().and_then(|window| window.menu_bar()) else {
        return;
    };
    let menus = menu_bar.0.menus.borrow();
    // 後から入れたものほど前へ来るので、逆順に「表示」の手前へ入れる。
    for (index, spec) in menus.iter().enumerate() {
        let children = command_elements(mtm, &spec.items, &[index]);
        let native = menu(mtm, &spec.title, &children, UIMenuOptions::empty());
        // SAFETY: 識別子は UIKit の定数。
        unsafe {
            builder.insertSiblingMenu_beforeMenuForIdentifier(&native, objc2_ui_kit::UIMenuWindow);
        }
    }
}

/// `UICommand`s for the system's menu bar, which takes no closures. Each carries its
/// path, and the app delegate hands it to [`perform_command`].
fn command_elements(
    mtm: MainThreadMarker,
    items: &[MenuItem],
    path: &[usize],
) -> Vec<Retained<UIMenuElement>> {
    let mut groups: Vec<Vec<Retained<UIMenuElement>>> = vec![Vec::new()];
    for (index, item) in items.iter().enumerate() {
        if item.is_separator() {
            groups.push(Vec::new());
            continue;
        }
        let path: Vec<usize> = path.iter().copied().chain([index]).collect();
        let element = match &item.submenu {
            Some(children) => {
                let children = command_elements(mtm, children, &path);
                into_element(menu(mtm, &item.label, &children, UIMenuOptions::empty()))
            }
            None => command(mtm, item, &path),
        };
        if let Some(group) = groups.last_mut() {
            group.push(element);
        }
    }
    groups
        .iter()
        .filter(|group| !group.is_empty())
        .map(|group| into_element(menu(mtm, "", group, UIMenuOptions::DisplayInline)))
        .collect()
}

fn command(mtm: MainThreadMarker, item: &MenuItem, path: &[usize]) -> Retained<UIMenuElement> {
    let title = NSString::from_str(&item.label);
    let numbers: Vec<Retained<NSNumber>> = path
        .iter()
        .map(|index| NSNumber::new_usize(*index))
        .collect();
    let path = NSArray::from_retained_slice(&numbers);
    let path: &AnyObject = path.as_ref();
    let key = item
        .shortcut
        .filter(|s| s.is_valid_for_menu())
        .and_then(key_input);
    // SAFETY: `nauiMenuCommand:` はアプリのデリゲートが受け取り、付けた値は配列。
    let command: Retained<UICommand> = unsafe {
        match key {
            Some((input, modifiers)) => Retained::into_super(
                UIKeyCommand::commandWithTitle_image_action_input_modifierFlags_propertyList(
                    &title,
                    None,
                    sel!(nauiMenuCommand:),
                    &NSString::from_str(&input),
                    modifiers,
                    Some(path),
                    mtm,
                ),
            ),
            None => UICommand::commandWithTitle_image_action_propertyList(
                &title,
                None,
                sel!(nauiMenuCommand:),
                Some(path),
                mtm,
            ),
        }
    };
    Retained::into_super(command)
}

/// What `UIKeyCommand` wants for a shortcut.
fn key_input(shortcut: Shortcut) -> Option<(String, UIKeyModifierFlags)> {
    let input = match shortcut.key {
        Key::Character(c) => c.to_lowercase().to_string(),
        // `UIKeyInputF1` などの中身。
        Key::F(number @ 1..=12) => format!("UIKeyInputF{number}"),
        _ => return None,
    };
    let mut modifiers = UIKeyModifierFlags::empty();
    if shortcut.primary {
        modifiers |= UIKeyModifierFlags::Command;
    }
    if shortcut.shift {
        modifiers |= UIKeyModifierFlags::Shift;
    }
    if shortcut.alt {
        modifiers |= UIKeyModifierFlags::Alternate;
    }
    Some((input, modifiers))
}

fn path_of(command: &UICommand) -> Option<Vec<usize>> {
    let numbers = command.propertyList()?.downcast::<NSArray>().ok()?;
    numbers
        .iter()
        .map(|number| {
            number
                .downcast::<NSNumber>()
                .ok()
                .map(|number| number.as_usize())
        })
        .collect()
}

/// An item of the system's menu bar was chosen.
pub(crate) fn perform_command(command: &UICommand) {
    let menu_bar = crate::window::active().and_then(|window| window.menu_bar());
    if let (Some(menu_bar), Some(path)) = (menu_bar, path_of(command)) {
        menu_bar.activate(&path);
    }
}

/// The body of `validateCommand:`: whether the item can be chosen, and its check mark.
pub(crate) fn validate_command(command: &UICommand) {
    let menu_bar = crate::window::active().and_then(|window| window.menu_bar());
    if let (Some(menu_bar), Some(path)) = (menu_bar, path_of(command)) {
        command.setAttributes(if menu_bar.is_item_enabled(&path) {
            UIMenuElementAttributes::empty()
        } else {
            UIMenuElementAttributes::Disabled
        });
        command.setState(if menu_bar.is_item_checked(&path) {
            UIMenuElementState::On
        } else {
            UIMenuElementState::Off
        });
    }
}
