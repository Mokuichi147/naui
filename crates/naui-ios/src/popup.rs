//! Popup (context) menus.
//!
//! A menu attached to a widget is a `UIContextMenuInteraction`: UIKit opens it on a
//! long press, or on a secondary click with a trackpad or mouse. A menu opened while a
//! list asks for the menu of a row is handed to the list's table, and UIKit shows it as
//! the row's own. Any other menu opened from
//! code is the one a `UIButton` shows as its primary action, put where it was asked
//! for; before iOS 17.4, which cannot open that one from code, it is a
//! `UIEditMenuInteraction`.

use std::cell::{Cell, RefCell};
use std::ptr::NonNull;
use std::rc::{Rc, Weak};

use naui_core::{MenuHandler, PopupItem};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{NSArray, NSObject};
use objc2_ui_kit::{
    UIButton, UIContextMenuConfiguration, UIContextMenuInteraction,
    UIContextMenuInteractionAnimating, UIContextMenuInteractionDelegate, UIControl,
    UIEditMenuConfiguration, UIEditMenuInteraction, UIEditMenuInteractionAnimating,
    UIEditMenuInteractionDelegate, UIInteraction, UIMenu, UIMenuElement, UIMenuOptions,
    UIResponder, UIView,
};

use crate::menu_bar::{action, menu, Choose};
use crate::widgets::Widget;

/// What shows the menu opened from code.
enum Shown {
    Button(Retained<MenuButton>),
    EditMenu(Retained<UIEditMenuInteraction>),
    /// The menu of a row, shown by its table.
    Row(Retained<UIContextMenuInteraction>),
}

thread_local! {
    /// While a table asks the app for the menu of a row: `Some`, holding the menu the app
    /// opened in answer.
    static ASKED: RefCell<Option<Option<PopupMenu>>> = const { RefCell::new(None) };
}

/// Calls `ask` and returns the menu it opened with [`PopupMenu::open_at`], for the table
/// behind `interaction` to show. UIKit opens a menu under a finger only this way.
pub(crate) fn menu_opened_by(
    interaction: Option<Retained<UIContextMenuInteraction>>,
    ask: impl FnOnce(),
) -> Option<Retained<UIContextMenuConfiguration>> {
    ASKED.with(|asked| *asked.borrow_mut() = Some(None));
    ask();
    let popup = ASKED.with(|asked| asked.borrow_mut().take())??;
    popup.row_configuration(interaction)
}

struct PopupInner {
    this: Weak<PopupInner>,
    mtm: MainThreadMarker,
    items: RefCell<Vec<PopupItem>>,
    handler: MenuHandler,
    delegate: RefCell<Option<Retained<MenuDelegate>>>,
    /// The widgets it is attached to, kept alive along with their closures.
    attached: RefCell<Vec<Box<dyn Widget>>>,
    /// The attached interaction whose menu is open.
    open: RefCell<Option<Retained<UIContextMenuInteraction>>>,
    /// What [`PopupMenu::open_at`] put on screen.
    shown: RefCell<Option<Shown>>,
    /// Counted up by each [`PopupMenu::open_at`] and [`PopupMenu::close`].
    turn: Cell<u64>,
}

define_class!(
    /// Hands the menu to the interactions, which do not keep their delegate alive.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "NauiPopupMenuDelegate"]
    #[ivars = Weak<PopupInner>]
    struct MenuDelegate;

    unsafe impl NSObjectProtocol for MenuDelegate {}

    unsafe impl UIContextMenuInteractionDelegate for MenuDelegate {
        #[unsafe(method_id(contextMenuInteraction:configurationForMenuAtLocation:))]
        fn configuration(
            &self,
            _interaction: &UIContextMenuInteraction,
            _location: CGPoint,
        ) -> Option<Retained<UIContextMenuConfiguration>> {
            self.make_configuration()
        }

        #[unsafe(method(contextMenuInteraction:willDisplayMenuForConfiguration:animator:))]
        fn will_display(
            &self,
            interaction: &UIContextMenuInteraction,
            _configuration: &UIContextMenuConfiguration,
            _animator: Option<&ProtocolObject<dyn UIContextMenuInteractionAnimating>>,
        ) {
            if let Some(inner) = self.ivars().upgrade() {
                *inner.open.borrow_mut() = Some(objc2::Message::retain(interaction));
            }
        }

        #[unsafe(method(contextMenuInteraction:willEndForConfiguration:animator:))]
        fn will_end(
            &self,
            _interaction: &UIContextMenuInteraction,
            _configuration: &UIContextMenuConfiguration,
            _animator: Option<&ProtocolObject<dyn UIContextMenuInteractionAnimating>>,
        ) {
            if let Some(inner) = self.ivars().upgrade() {
                inner.open.borrow_mut().take();
            }
        }
    }

    unsafe impl UIEditMenuInteractionDelegate for MenuDelegate {
        #[unsafe(method_id(editMenuInteraction:menuForConfiguration:suggestedActions:))]
        fn edit_menu(
            &self,
            _interaction: &UIEditMenuInteraction,
            _configuration: &UIEditMenuConfiguration,
            _suggested: &NSArray<UIMenuElement>,
        ) -> Option<Retained<UIMenu>> {
            self.ivars().upgrade().map(|inner| inner.build())
        }

        #[unsafe(method(editMenuInteraction:willDismissMenuForConfiguration:animator:))]
        fn edit_menu_will_dismiss(
            &self,
            interaction: &UIEditMenuInteraction,
            _configuration: &UIEditMenuConfiguration,
            _animator: &ProtocolObject<dyn UIEditMenuInteractionAnimating>,
        ) {
            if let Some(inner) = self.ivars().upgrade() {
                let interaction: Retained<UIEditMenuInteraction> =
                    objc2::Message::retain(interaction);
                inner.forget_later(move |shown| {
                    matches!(shown, Shown::EditMenu(shown) if *shown == interaction)
                });
            }
        }
    }
);

impl MenuDelegate {
    fn make_configuration(&self) -> Option<Retained<UIContextMenuConfiguration>> {
        let weak = self.ivars().clone();
        let inner = weak.upgrade()?;
        if inner.items.borrow().is_empty() {
            return None;
        }
        let provider = block2::RcBlock::new(move |_: NonNull<NSArray<UIMenuElement>>| {
            weak.upgrade().map_or(std::ptr::null_mut(), |inner| {
                Retained::autorelease_return(inner.build())
            })
        });
        // SAFETY: ブロックは設定が複製して持ち、自動解放される UIMenu か nil を返す。
        Some(unsafe {
            UIContextMenuConfiguration::configurationWithIdentifier_previewProvider_actionProvider(
                None,
                std::ptr::null_mut(),
                block2::RcBlock::as_ptr(&provider),
                self.mtm(),
            )
        })
    }
}

define_class!(
    /// An invisible button that stands where [`PopupMenu::open_at`] was asked to open.
    #[unsafe(super(UIButton, UIControl, UIView, UIResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "NauiPopupMenuButton"]
    #[ivars = Weak<PopupInner>]
    struct MenuButton;

    unsafe impl NSObjectProtocol for MenuButton {}

    impl MenuButton {
        #[unsafe(method(contextMenuInteraction:willEndForConfiguration:animator:))]
        fn menu_will_end(
            &self,
            interaction: &UIContextMenuInteraction,
            configuration: &UIContextMenuConfiguration,
            animator: Option<&AnyObject>,
        ) {
            // SAFETY: 受け取った引数をそのまま親へ渡す。
            let _: () = unsafe {
                msg_send![
                    super(self),
                    contextMenuInteraction: interaction,
                    willEndForConfiguration: configuration,
                    animator: animator
                ]
            };
            if let Some(inner) = self.ivars().upgrade() {
                let this: Retained<MenuButton> = objc2::Message::retain(self);
                inner.forget_later(
                    move |shown| matches!(shown, Shown::Button(shown) if std::ptr::eq(&**shown, &*this)),
                );
            }
        }
    }
);

/// Builds the menu elements of `items`. Runs of items between separators become inline
/// groups, which UIKit divides with a line.
fn elements(
    mtm: MainThreadMarker,
    items: &[PopupItem],
    path: &[usize],
    choose: &Choose,
) -> Vec<Retained<UIMenuElement>> {
    let mut groups: Vec<Vec<Retained<UIMenuElement>>> = vec![Vec::new()];
    for (index, item) in items.iter().enumerate() {
        if item.is_separator() {
            groups.push(Vec::new());
            continue;
        }
        let path: Vec<usize> = path.iter().copied().chain([index]).collect();
        let element = match &item.submenu {
            // 押せないサブメニューは開けないよう、ただの押せない項目にする。
            Some(_) if !item.enabled => action(mtm, &item.label, None, false, None, || {}),
            Some(children) => {
                let children = elements(mtm, children, &path, choose);
                Retained::into_super(menu(mtm, &item.label, &children, UIMenuOptions::empty()))
            }
            None => {
                let choose = choose.clone();
                action(
                    mtm,
                    &item.label,
                    None,
                    item.enabled,
                    item.checked,
                    move || choose(&path),
                )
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
        .map(|group| Retained::into_super(menu(mtm, "", group, UIMenuOptions::DisplayInline)))
        .collect()
}

impl PopupInner {
    /// `UIMenu` cannot be changed, so it is built each time it opens.
    fn build(&self) -> Retained<UIMenu> {
        let weak = self.this.clone();
        let choose: Choose = Rc::new(move |path| {
            if let Some(inner) = weak.upgrade() {
                inner.choose(path);
            }
        });
        let children = elements(self.mtm, &self.items.borrow(), &[], &choose);
        menu(self.mtm, "", &children, UIMenuOptions::empty())
    }

    /// Flips a check item, then notifies.
    fn choose(&self, path: &[usize]) {
        if let Some(item) = PopupItem::at_mut(&mut self.items.borrow_mut(), path) {
            if item.is_checkable() {
                item.checked = Some(item.checked != Some(true));
            }
        }
        self.handler.emit(path);
    }

    /// Takes what showed the menu off the screen after UIKit is done closing it, if it
    /// is still the one `is_it` says.
    fn forget_later(&self, is_it: impl Fn(&Shown) -> bool + 'static) {
        let weak = self.this.clone();
        crate::main_thread::defer(self.mtm, move || {
            let Some(inner) = weak.upgrade() else {
                return;
            };
            let mut slot = inner.shown.borrow_mut();
            if slot.as_ref().is_some_and(is_it) {
                let shown = slot.take();
                drop(slot);
                take_down(shown);
            }
        });
    }
}

/// Removes what [`PopupMenu::open_at`] added.
fn take_down(shown: Option<Shown>) {
    match shown {
        Some(Shown::Button(button)) => button.removeFromSuperview(),
        Some(Shown::EditMenu(interaction)) => {
            if let Some(view) = interaction.view() {
                view.removeInteraction(ProtocolObject::from_ref(&*interaction));
            }
        }
        Some(Shown::Row(_)) | None => {}
    }
}

/// Whether `delegate` is one of naui's menus.
fn is_naui_menu(interaction: &ProtocolObject<dyn UIInteraction>) -> bool {
    let interaction: &AnyObject = interaction.as_ref();
    interaction
        .downcast_ref::<UIContextMenuInteraction>()
        .and_then(|interaction| interaction.delegate())
        .is_some_and(|delegate| {
            let delegate: &ProtocolObject<dyn UIContextMenuInteractionDelegate> = &delegate;
            AsRef::<AnyObject>::as_ref(delegate)
                .downcast_ref::<MenuDelegate>()
                .is_some()
        })
}

/// A popup (context) menu (`UIMenu`).
///
/// It is not a widget laid out on screen, so it is not a [`Widget`]. [`crate::Ui`]
/// holds the menus it creates, so dropping the return value does not remove the
/// menu from the widgets it is attached to.
#[derive(Clone)]
pub struct PopupMenu(Rc<PopupInner>);

impl PopupMenu {
    pub(crate) fn new(mtm: MainThreadMarker) -> Self {
        let inner = Rc::new_cyclic(|this: &Weak<PopupInner>| PopupInner {
            this: this.clone(),
            mtm,
            items: RefCell::new(Vec::new()),
            handler: MenuHandler::default(),
            delegate: RefCell::new(None),
            attached: RefCell::new(Vec::new()),
            open: RefCell::new(None),
            shown: RefCell::new(None),
            turn: Cell::new(0),
        });
        let delegate = MenuDelegate::alloc(mtm).set_ivars(Rc::downgrade(&inner));
        let delegate: Retained<MenuDelegate> = unsafe { msg_send![super(delegate), init] };
        *inner.delegate.borrow_mut() = Some(delegate);
        Self(inner)
    }

    /// The configuration for the table or collection view behind `interaction` to show
    /// this menu as a row's own. Keep the menu alive while it is open.
    pub(crate) fn row_configuration(
        &self,
        interaction: Option<Retained<UIContextMenuInteraction>>,
    ) -> Option<Retained<UIContextMenuConfiguration>> {
        *self.0.shown.borrow_mut() = interaction.map(Shown::Row);
        self.delegate().make_configuration()
    }

    fn delegate(&self) -> Retained<MenuDelegate> {
        self.0
            .delegate
            .borrow()
            .clone()
            .expect("the delegate is made together with the menu")
    }

    /// Rebuilds the items. The previous items are removed.
    ///
    /// A menu that is open keeps its items until it is opened again.
    pub fn set_items(&self, items: &[PopupItem]) {
        *self.0.items.borrow_mut() = items.to_vec();
    }

    /// The number of top-level items, separators included.
    pub fn len(&self) -> usize {
        self.0.items.borrow().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Makes this menu appear on a long press on the widget, or on a right-click with a
    /// trackpad or mouse.
    ///
    /// The same menu can be attached to several widgets. A widget has one menu: the
    /// last one attached.
    pub fn attach(&self, widget: &dyn Widget) {
        let view = widget.native_view();
        for interaction in view.interactions().iter() {
            if is_naui_menu(&interaction) {
                view.removeInteraction(&interaction);
            }
        }
        let interaction = UIContextMenuInteraction::initWithDelegate(
            UIContextMenuInteraction::alloc(self.0.mtm),
            ProtocolObject::from_ref(&*self.delegate()),
        );
        view.addInteraction(ProtocolObject::from_ref(&*interaction));
        // ラベルや画像は、そのままでは指に反応しない。
        view.setUserInteractionEnabled(true);
        self.0.attached.borrow_mut().push(widget.boxed_clone());
    }

    /// Shows the menu from code. The position is in logical pixels **from the top
    /// left** of `widget` (y pointing down).
    ///
    /// The call returns at once; the choice arrives in [`on_select`](Self::on_select).
    /// Nothing happens when `widget` is not in a window that is on screen, or when
    /// there are no items.
    pub fn open_at(&self, widget: &dyn Widget, x: f64, y: f64) {
        self.close();
        let view = widget.native_view();
        let Some(window) = view.window() else {
            return;
        };
        if self.is_empty() {
            return;
        }
        // 行を長押しした通知の中なら、その行のメニューとして UIKit が開く。
        let answered = ASKED.with(|asked| match &mut *asked.borrow_mut() {
            Some(answer) => {
                *answer = Some(self.clone());
                true
            }
            None => false,
        });
        if answered {
            return;
        }
        // スクロールするビューの座標は中身の左上から測る。
        let origin = view.bounds().origin;
        let point = CGPoint::new(origin.x + x, origin.y + y);
        let at_window = window.convertPoint_fromView(point, Some(&view));

        let button = MenuButton::alloc(self.0.mtm).set_ivars(Rc::downgrade(&self.0));
        let button: Retained<MenuButton> = unsafe {
            msg_send![super(button), initWithFrame: CGRect::new(at_window, CGSize::new(1.0, 1.0))]
        };
        if button.respondsToSelector(sel!(performPrimaryAction)) {
            button.setMenu(Some(&self.0.build()));
            button.setShowsMenuAsPrimaryAction(true);
            window.addSubview(&button);
            *self.0.shown.borrow_mut() = Some(Shown::Button(button));
            // 触れている最中の指の通知 (長押しなど) が終わってから開く。
            let turn = self.0.turn.get();
            let weak = Rc::downgrade(&self.0);
            crate::main_thread::defer(self.0.mtm, move || {
                let Some(inner) = weak.upgrade().filter(|inner| inner.turn.get() == turn) else {
                    return;
                };
                let button = match &*inner.shown.borrow() {
                    Some(Shown::Button(button)) => button.clone(),
                    _ => return,
                };
                button.performPrimaryAction();
            });
            return;
        }
        let interaction = UIEditMenuInteraction::initWithDelegate(
            UIEditMenuInteraction::alloc(self.0.mtm),
            Some(ProtocolObject::from_ref(&*self.delegate())),
        );
        window.addInteraction(ProtocolObject::from_ref(&*interaction));
        // SAFETY: 識別子は要らないので nil。
        let configuration = unsafe {
            UIEditMenuConfiguration::configurationWithIdentifier_sourcePoint(
                None, at_window, self.0.mtm,
            )
        };
        *self.0.shown.borrow_mut() = Some(Shown::EditMenu(interaction.clone()));
        interaction.presentEditMenuWithConfiguration(&configuration);
    }

    /// Closes the menu being shown. Does nothing if none is shown.
    pub fn close(&self) {
        self.0.turn.set(self.0.turn.get().wrapping_add(1));
        let open = self.0.open.borrow_mut().take();
        if let Some(interaction) = open {
            interaction.dismissMenu();
        }
        let shown = self.0.shown.borrow_mut().take();
        match &shown {
            Some(Shown::Button(button)) => {
                if let Some(interaction) = button.contextMenuInteraction() {
                    interaction.dismissMenu();
                }
            }
            Some(Shown::EditMenu(interaction)) => interaction.dismissMenu(),
            Some(Shown::Row(interaction)) => interaction.dismissMenu(),
            None => {}
        }
        take_down(shown);
    }

    /// Turns the check mark of the item at `path` on or off, without notifying. Does
    /// nothing for items without a check mark.
    pub fn set_item_checked(&self, path: &[usize], checked: bool) {
        if let Some(item) = PopupItem::at_mut(&mut self.0.items.borrow_mut(), path) {
            if item.is_checkable() {
                item.checked = Some(checked);
            }
        }
    }

    /// Whether the check mark of the item at `path` is on.
    pub fn is_item_checked(&self, path: &[usize]) -> bool {
        PopupItem::at(&self.0.items.borrow(), path).is_some_and(|item| item.checked == Some(true))
    }

    /// Chooses an item through the same path as a user's choice (for tests and
    /// automation).
    ///
    /// Separators, submenu headings and items that cannot be chosen are ignored.
    pub fn select(&self, path: &[usize]) {
        let can_choose = PopupItem::can_choose(&self.0.items.borrow(), path);
        if can_choose {
            self.0.choose(path);
        }
    }

    /// Called with the item's path when an item is chosen.
    pub fn on_select(&self, f: impl FnMut(&[usize]) + 'static) {
        self.0.handler.set(f);
    }

    /// A UIKit menu of the current items. Public as a backend-specific escape hatch.
    ///
    /// `UIMenu` cannot be changed after it is made, so each call makes a new one.
    /// Choosing one of its items reaches [`on_select`](Self::on_select).
    pub fn native_menu(&self) -> Retained<UIMenu> {
        self.0.build()
    }
}
