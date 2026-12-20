//! The sidebar (`GtkPaned` + `GtkListBox`).
//!
//! As in GNOME's Settings and Files, the window is split into left and right panes,
//! with the sidebar list in the left pane.
//!
//! | naui | GTK4 / libadwaita |
//! | --- | --- |
//! | The whole sidebar | `GtkPaned` (the window's content, the same as naui's `SplitView`) |
//! | Left pane | `AdwToolbarView` + `AdwHeaderBar` + `GtkScrolledWindow` |
//! | Item list | `GtkListBox` (`.navigation-sidebar`) |
//! | Item | `GtkListBoxRow` (`GtkImage` + `GtkLabel`, the detail under it in `.caption` / `.dim-label`) |
//! | Item's menu | naui's `PopupMenu` (`GtkPopoverMenu`) on the row, opened by a right-click (`GtkGestureClick`) or a long press on a touch screen (`GtkGestureLongPress`) |
//! | Group heading | A `GtkLabel` in an unselectable row (`.heading` / `.dim-label`) |
//! | Between groups | A `GtkSeparator` in an unselectable row |
//! | Right pane | The window's `AdwToolbarView` (header bar + child) |
//!
//! libadwaita's `AdwOverlaySplitView` does not let the user change the width, so it
//! is not used. To let the width be changed with a divider as on the other platforms, the window is split with `GtkPaned`, GTK's standard movable divider.
//! Each pane having its own header bar follows GNOME conventions; inside a
//! `GtkPaned`, libadwaita does not decide which window buttons to show, so naui
//! switches them so they appear only on the side touching the window edge.
//!
//! It is collapsed and expanded with the sidebar button (a `GtkToggleButton` with
//! `sidebar-show-symbolic`). As on the other platforms, it sits at the left
//! end of the sidebar's header bar while expanded, and at the left end of the
//! content's header bar while collapsed.
//!
//! libadwaita collapses sidebars by size with `AdwBreakpoint`, but a breakpoint
//! needs an `AdwBreakpointBin` (or the window itself) around what it changes, and
//! adding one takes away that container's minimum size: the app would have to give
//! the window a fixed minimum, and content wider than it overflows with a warning.
//! That would break [`Window::set_min_size`](crate::Window::set_min_size) and the
//! window never shrinking below the minimum its content reports (which leaves out
//! `Fill` children and tracks, see `SizeBin`). So naui decides itself: after each
//! paint it compares the `GtkPaned`'s width ([`SidebarAutoCollapse`]), and
//! collapses or expands in the next main loop iteration (not while GTK is laying
//! out).
//!
//! libadwaita 1.9 has `AdwSidebar`, which handles the list too, but 1.5 (Ubuntu
//! 24.04), which naui targets, does not. As recommended up to 1.5, it is built from
//! a `GtkListBox` with `.navigation-sidebar`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;
use naui_core::{
    sidebar_item, sidebar_len, sidebar_menu_can_choose, sidebar_rows, ui_strings,
    SidebarAutoChange, SidebarAutoCollapse, SidebarItem, SidebarRow, SidebarSection,
    DEFAULT_SIDEBAR_WIDTH, SIDEBAR_MIN_WIDTH,
};

use crate::callback::Notifier;
use crate::popup::PopupMenu;
use crate::widgets::without_signal;

struct SidebarInner {
    paned: gtk::Paned,
    /// The left pane (header bar and list). Hidden when collapsed.
    pane: adw::ToolbarView,
    /// The left pane's header bar. The sidebar button comes here while expanded.
    header: adw::HeaderBar,
    /// The container placed at the left end of the content's header bar. The sidebar
    /// button comes here while collapsed. Hidden while empty.
    content_slot: gtk::Box,
    /// The header bar of the window it is attached to (the content side).
    content_header: RefCell<Option<adw::HeaderBar>>,
    list: gtk::ListBox,
    sections: RefCell<Vec<SidebarSection>>,
    /// The rows, in the same order as the items' running numbers.
    rows: RefCell<Vec<gtk::ListBoxRow>>,
    selected: Cell<Option<usize>>,
    on_select: Notifier<usize>,
    /// The items' context menu, filled with the menu of the row it opens on.
    menu: PopupMenu,
    /// The running number of the item whose menu is open (or was last opened).
    menu_row: Cell<Option<usize>>,
    on_menu_select: Notifier<(usize, Vec<usize>)>,
    /// The `row-selected` subscription. Blocked only while selecting from code.
    handler: RefCell<Option<glib::SignalHandlerId>>,
    width: Cell<f64>,
    on_resize: Notifier<f64>,
    /// True while naui is positioning the divider. Position changes during this are not
    /// notified.
    applying: Cell<bool>,
    /// The sidebar button.
    toggle: gtk::ToggleButton,
    /// The last known collapsed state. Compared so that only the user's toggles are
    /// notified.
    collapsed: Cell<bool>,
    on_collapse: Notifier<bool>,
    /// Whether the sidebar collapses automatically when the window narrows.
    auto_collapse: Cell<bool>,
    /// What decides the automatic collapsing.
    auto: Cell<SidebarAutoCollapse>,
    /// True while naui collapses or expands it automatically. Other changes are the
    /// user's (or the app's) choice.
    auto_applying: Cell<bool>,
    /// The automatic change scheduled for the next main loop iteration. Cleared when the
    /// user or the app collapses or expands it before then.
    auto_pending: Cell<Option<SidebarAutoChange>>,
    /// The frame clock's `after-paint`, which compares the `GtkPaned`'s width after each
    /// paint.
    after_paint: RefCell<Option<(gtk::gdk::FrameClock, glib::SignalHandlerId)>>,
}

/// A sidebar attached to the left of the window.
///
/// Attach it with [`Window::set_sidebar`](crate::Window::set_sidebar). It is not
/// placed in a layout, so it is not a [`Widget`](crate::Widget).
#[derive(Clone)]
pub struct Sidebar(Rc<SidebarInner>);

impl Sidebar {
    pub(crate) fn new() -> Self {
        let list = gtk::ListBox::new();
        list.add_css_class("navigation-sidebar");
        list.set_selection_mode(gtk::SelectionMode::Single);

        let scroll = gtk::ScrolledWindow::new();
        scroll.set_hscrollbar_policy(gtk::PolicyType::Never);
        scroll.set_vexpand(true);
        scroll.set_child(Some(&list));

        // 左の区画にもヘッダーバーを置く。タイトルは右の区画が出すので
        // こちらは出さない (「設定」と同じ並び)。
        let header = adw::HeaderBar::new();
        header.set_show_title(false);
        let pane = adw::ToolbarView::new();
        pane.add_top_bar(&header);
        pane.set_content(Some(&scroll));
        // 仕切りで狭められる下限。
        pane.set_size_request(SIDEBAR_MIN_WIDTH.round() as i32, -1);

        let paned = gtk::Paned::new(gtk::Orientation::Horizontal);
        paned.set_start_child(Some(&pane));
        // ウィンドウを広げた分は中身が受け取り、サイドバーは幅を保つ。
        paned.set_resize_start_child(false);
        paned.set_shrink_start_child(false);
        paned.set_resize_end_child(true);
        paned.set_shrink_end_child(false);

        let toggle = gtk::ToggleButton::new();
        toggle.set_icon_name("sidebar-show-symbolic");
        toggle.set_tooltip_text(Some(ui_strings().sidebar));
        // 押し込まれている = 開いている。区画の表示と双方向につなぐ。
        pane.bind_property("visible", &toggle, "active")
            .bidirectional()
            .sync_create()
            .build();
        header.pack_start(&toggle);
        let content_slot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        content_slot.set_visible(false);

        let this = Self(Rc::new(SidebarInner {
            paned,
            pane,
            header,
            content_slot,
            content_header: RefCell::new(None),
            list,
            sections: RefCell::new(Vec::new()),
            rows: RefCell::new(Vec::new()),
            selected: Cell::new(None),
            on_select: Notifier::default(),
            menu: PopupMenu::new(),
            menu_row: Cell::new(None),
            on_menu_select: Notifier::default(),
            handler: RefCell::new(None),
            width: Cell::new(DEFAULT_SIDEBAR_WIDTH),
            on_resize: Notifier::default(),
            applying: Cell::new(false),
            toggle,
            collapsed: Cell::new(false),
            on_collapse: Notifier::default(),
            auto_collapse: Cell::new(true),
            auto: Cell::new(SidebarAutoCollapse::default()),
            auto_applying: Cell::new(false),
            auto_pending: Cell::new(None),
            after_paint: RefCell::new(None),
        }));
        this.apply_width();

        // メニューで選ばれたら、開いた行の番号と合わせて知らせる。
        let weak = Rc::downgrade(&this.0);
        this.0.menu.on_select(move |path| {
            let Some(inner) = weak.upgrade() else {
                return;
            };
            if let Some(index) = inner.menu_row.get() {
                inner.on_menu_select.emit((index, path.to_vec()));
            }
        });

        // 利用者がボタンで開閉したら通知する。`set_collapsed` は先に覚えて
        // おくので、ここでは食い違ったときだけが利用者の操作になる。
        let weak = Rc::downgrade(&this.0);
        this.0
            .pane
            .connect_notify_local(Some("visible"), move |_, _| {
                let Some(inner) = weak.upgrade() else {
                    return;
                };
                let sidebar = Sidebar(inner);
                sidebar.arrange_for_collapse();
                if !sidebar.0.auto_applying.get() {
                    sidebar.override_auto();
                }
                let collapsed = sidebar.is_collapsed();
                if sidebar.0.collapsed.replace(collapsed) != collapsed {
                    sidebar.0.on_collapse.emit(collapsed);
                }
            });

        // 窓の幅が変わったかは、描き終えた後に比べる (割り当ての途中では
        // 区画を出し入れできない)。付け直すと時計も変わるので、そのたびにつなぐ。
        let weak = Rc::downgrade(&this.0);
        this.0.paned.connect_realize(move |paned| {
            let Some(clock) = paned.frame_clock() else {
                return;
            };
            let Some(inner) = weak.upgrade() else {
                return;
            };
            let handler = clock.connect_after_paint({
                let weak = weak.clone();
                move |_| {
                    if let Some(inner) = weak.upgrade() {
                        let sidebar = Sidebar(inner);
                        sidebar.restore_width();
                        sidebar.check_width();
                    }
                }
            });
            if let Some((old, id)) = inner.after_paint.replace(Some((clock, handler))) {
                old.disconnect(id);
            }
        });
        let weak = Rc::downgrade(&this.0);
        this.0.paned.connect_unrealize(move |_| {
            if let Some((clock, id)) = weak.upgrade().and_then(|inner| inner.after_paint.take()) {
                clock.disconnect(id);
            }
        });

        // 利用者が仕切りを動かしたら通知する。
        let weak = Rc::downgrade(&this.0);
        this.0
            .paned
            .connect_notify_local(Some("position"), move |paned, _| {
                let Some(inner) = weak.upgrade() else {
                    return;
                };
                if inner.applying.get() || !inner.pane.get_visible() {
                    return;
                }
                let position = paned.position();
                // 窓が中身の最小幅と並べられないほど狭まると、GtkPaned はサイドバーを
                // 上限 (`max-position`) まで詰める。利用者が決めた幅ではないので覚えず、
                // 畳むかもこれまでの幅で決める。場所ができたら `restore_width` で戻す。
                if position >= paned.max_position() && f64::from(position) < inner.width.get() {
                    return;
                }
                let width = f64::from(position);
                if width > 0.0 && (width - inner.width.replace(width)).abs() >= 0.5 {
                    inner.on_resize.emit(width);
                }
            });

        // ハンドルを強く持つと循環するので弱参照にする。
        let weak = Rc::downgrade(&this.0);
        let id = this.0.list.connect_row_selected(move |_, row| {
            let Some(inner) = weak.upgrade() else {
                return;
            };
            let index = row.and_then(|row| {
                inner
                    .rows
                    .borrow()
                    .iter()
                    .position(|candidate| candidate == row)
            });
            inner.selected.set(index);
            if let Some(index) = index {
                inner.on_select.emit(index);
            }
        });
        *this.0.handler.borrow_mut() = Some(id);
        this
    }

    /// Lays out items by group. Each call replaces them.
    ///
    /// The selected item stays selected (without notifying) if the same running number
    /// can still be selected.
    pub fn set_sections(&self, sections: &[SidebarSection]) {
        let keep = self
            .0
            .selected
            .get()
            .filter(|&index| sidebar_item(sections, index).is_some_and(|item| item.enabled));
        *self.0.sections.borrow_mut() = sections.to_vec();
        // 行を作り直す前に、古い行に付いたメニューを外す。
        self.0.menu.detach();
        self.0.menu_row.set(None);
        without_signal(&self.0.list, &self.0.handler, || {
            // `remove_all` は GTK 4.12 から。対象の 4.10 でも動くよう 1 つずつ外す。
            while let Some(child) = self.0.list.first_child() {
                self.0.list.remove(&child);
            }
            let mut rows = Vec::new();
            for row in sidebar_rows(sections) {
                match row {
                    SidebarRow::Gap => {
                        // 既定の `valign` (Fill) のままだと、線が行の高さ
                        // いっぱいに塗られて灰色の帯になる。
                        let line = gtk::Separator::new(gtk::Orientation::Horizontal);
                        line.set_valign(gtk::Align::Center);
                        self.0.list.append(&inert_row(&line));
                    }
                    SidebarRow::Header(title) => {
                        let label = gtk::Label::new(Some(title));
                        label.set_xalign(0.0);
                        label.add_css_class("heading");
                        label.add_css_class("dim-label");
                        self.0.list.append(&inert_row(&label));
                    }
                    SidebarRow::Item(index, item) => {
                        let row = item_row(item);
                        if item.enabled && !item.menu.is_empty() {
                            self.attach_menu(&row, index);
                        }
                        self.0.list.append(&row);
                        rows.push(row);
                    }
                }
            }
            *self.0.rows.borrow_mut() = rows;
        });
        self.0.selected.set(None);
        if let Some(index) = keep {
            self.set_selected(index);
        }
    }

    /// Lays out items as a single group without a heading.
    pub fn set_items(&self, items: &[SidebarItem]) {
        self.set_sections(&[SidebarSection::untitled(items.iter().cloned())]);
    }

    /// The number of items across groups.
    pub fn len(&self) -> usize {
        sidebar_len(&self.0.sections.borrow())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The running number of the selected item.
    pub fn selected(&self) -> Option<usize> {
        self.0.selected.get()
    }

    /// Changes the selection without notifying. Out-of-range and unselectable items are
    /// ignored.
    pub fn set_selected(&self, index: usize) {
        let Some(row) = self.selectable_row(index) else {
            return;
        };
        without_signal(&self.0.list, &self.0.handler, || {
            self.0.list.select_row(Some(&row));
        });
        self.0.selected.set(Some(index));
    }

    /// Clears the selection (without notifying).
    pub fn clear_selection(&self) {
        without_signal(&self.0.list, &self.0.handler, || {
            self.0.list.unselect_all();
        });
        self.0.selected.set(None);
    }

    /// Selects as if the user had chosen it, and notifies.
    ///
    /// Out-of-range and unselectable items are ignored. Notifies even if the item is
    /// already selected.
    pub fn select(&self, index: usize) {
        if self.selectable_row(index).is_none() {
            return;
        }
        self.set_selected(index);
        self.0.on_select.emit(index);
    }

    /// The handler called when an item is chosen. The argument is the running number.
    pub fn on_select(&self, f: impl FnMut(usize) + 'static) {
        self.0.on_select.set(f);
    }

    /// Called with the item's running number and the chosen entry's path when an
    /// entry of an item's menu is chosen. The selection does not change.
    pub fn on_menu_select(&self, mut f: impl FnMut(usize, &[usize]) + 'static) {
        self.0
            .on_menu_select
            .set(move |(index, path): (usize, Vec<usize>)| f(index, &path));
    }

    /// Chooses the entry at `path` of item `index`'s menu as the user does (for
    /// tests and automation). Entries and items that cannot be chosen are ignored.
    pub fn select_menu_item(&self, index: usize, path: &[usize]) {
        let menu = {
            let sections = self.0.sections.borrow();
            if !sidebar_menu_can_choose(&sections, index, path) {
                return;
            }
            sidebar_item(&sections, index).map(|item| item.menu.clone())
        };
        let Some(menu) = menu else {
            return;
        };
        self.0.menu_row.set(Some(index));
        self.0.menu.set_items(&menu);
        self.0.menu.select(path);
    }

    /// Opens the menu of a row on a right-click, and on a long press on a touch
    /// screen. The position is in the row's coordinates.
    fn attach_menu(&self, row: &gtk::ListBoxRow, index: usize) {
        // 行がジェスチャーを持ち、ジェスチャーが行を強く持つと循環するので、
        // 行はジェスチャーから取り出し、サイドバーは弱参照で持つ。
        let open = {
            let weak = Rc::downgrade(&self.0);
            move |gesture: &gtk::Gesture, x: f64, y: f64| {
                let (Some(inner), Some(row)) = (weak.upgrade(), gesture.widget()) else {
                    return;
                };
                // 一覧の選択に進ませない。
                gesture.set_state(gtk::EventSequenceState::Claimed);
                Sidebar(inner).open_menu(index, &row, x, y);
            }
        };

        let click = gtk::GestureClick::new();
        click.set_button(gtk::gdk::BUTTON_SECONDARY);
        {
            let open = open.clone();
            click.connect_pressed(move |gesture, _, x, y| open(gesture.upcast_ref(), x, y));
        }
        row.add_controller(click);

        let press = gtk::GestureLongPress::new();
        // マウスは右クリックで開くので、長押しは指だけにする。
        press.set_touch_only(true);
        press.connect_pressed(move |gesture, x, y| open(gesture.upcast_ref(), x, y));
        row.add_controller(press);
    }

    fn open_menu(&self, index: usize, row: &gtk::Widget, x: f64, y: f64) {
        let menu = {
            let sections = self.0.sections.borrow();
            match sidebar_item(&sections, index) {
                Some(item) if item.enabled && !item.menu.is_empty() => item.menu.clone(),
                _ => return,
            }
        };
        self.0.menu_row.set(Some(index));
        self.0.menu.set_items(&menu);
        self.0.menu.show_at(row, x, y);
    }

    /// The popup menu used for the items' menus. Public as a backend-specific escape
    /// hatch.
    pub fn native_item_menu(&self) -> gtk::PopoverMenu {
        self.0.menu.native_popover()
    }

    /// The sidebar width (logical pixels). The default is [`DEFAULT_SIDEBAR_WIDTH`].
    ///
    /// The user can change the width by dragging the divider (the minimum is
    /// [`SIDEBAR_MIN_WIDTH`]). The width after a change is returned by
    /// [`width`](Self::width) and delivered through [`on_resize`](Self::on_resize).
    /// This call does not call `on_resize`.
    pub fn set_width(&self, width: f64) {
        if !width.is_finite() || width <= 0.0 {
            return;
        }
        self.0.width.set(width.max(SIDEBAR_MIN_WIDTH));
        self.apply_width();
    }

    /// The sidebar width. Even while collapsed, returns the width it has when expanded.
    pub fn width(&self) -> f64 {
        self.0.width.get()
    }

    /// Called with the new width every time the user changes it with the divider.
    pub fn on_resize(&self, f: impl FnMut(f64) + 'static) {
        self.0.on_resize.set(f);
    }

    fn apply_width(&self) {
        self.0.applying.set(true);
        self.0.paned.set_position(self.0.width.get().round() as i32);
        self.0.applying.set(false);
    }

    /// Puts a sidebar the content pushed narrower back at its width once there is room
    /// again. `GtkPaned` keeps the narrowed position when the window widens.
    fn restore_width(&self) {
        if !self.0.pane.get_visible() {
            return;
        }
        let paned = &self.0.paned;
        let position = paned.position();
        if position < self.0.width.get().round() as i32 && position < paned.max_position() {
            self.apply_width();
        }
    }

    /// Collapses (`true`) or expands (`false`) the sidebar.
    ///
    /// Items, selection and width are kept while collapsed.
    /// [`on_collapse`](Self::on_collapse) is not called.
    pub fn set_collapsed(&self, collapsed: bool) {
        // 自動で畳んだあとに畳み直したときのように、見た目が変わらず `visible`
        // の通知が来ない場合もあるので、ここで自動の開閉を取り消す。
        self.override_auto();
        self.0.collapsed.set(collapsed);
        self.0.pane.set_visible(!collapsed);
        if !collapsed {
            // 隠している間に `GtkPaned` が位置を動かしていることがあるので戻す。
            self.apply_width();
        }
    }

    /// The handler called when the sidebar collapses or expands other than by
    /// [`set_collapsed`](Self::set_collapsed). The argument is whether it is now
    /// collapsed.
    ///
    /// Called when the sidebar button is used, and when the window narrows or widens
    /// with [`set_auto_collapse`](Self::set_auto_collapse) on.
    pub fn on_collapse(&self, f: impl FnMut(bool) + 'static) {
        self.0.on_collapse.set(f);
    }

    /// Whether the sidebar collapses by itself when the window narrows, and expands
    /// again when it widens. On by default.
    ///
    /// It collapses when the content beside it would get narrower than
    /// [`SIDEBAR_COLLAPSE_CONTENT_WIDTH`](naui_core::SIDEBAR_COLLAPSE_CONTENT_WIDTH),
    /// in the main loop iteration after the window is painted at that width. A sidebar
    /// the user collapsed stays collapsed, and one opened while narrow stays open.
    /// Turning it off leaves the sidebar collapsed or expanded as it is.
    pub fn set_auto_collapse(&self, auto: bool) {
        if self.0.auto_collapse.replace(auto) == auto {
            return;
        }
        // 入れ直したら、いまの幅から決め直す。前の判断で予約した開閉も捨てる。
        self.0.auto.set(SidebarAutoCollapse::default());
        self.0.auto_pending.set(None);
        if auto {
            self.check_width();
        }
    }

    /// Whether the sidebar collapses by itself when the window narrows.
    pub fn auto_collapse(&self) -> bool {
        self.0.auto_collapse.get()
    }

    /// Compares the `GtkPaned`'s width and, if it crossed the width for collapsing,
    /// collapses or expands in the next main loop iteration.
    fn check_width(&self) {
        if !self.0.auto_collapse.get() {
            return;
        }
        // 予約した開閉は済んだものとして比べる。予約の後に幅が戻ったら、
        // 逆向きの開閉で予約を打ち消せる。
        let collapsed = match self.0.auto_pending.get() {
            Some(change) => change == SidebarAutoChange::Collapse,
            None => self.is_collapsed(),
        };
        let mut auto = self.0.auto.get();
        let change = auto.resized(
            f64::from(self.0.paned.width()),
            self.0.width.get(),
            collapsed,
        );
        self.0.auto.set(auto);
        let Some(change) = change else {
            return;
        };
        // 予約が残っていれば、それを新しい向きに差し替えるだけにする。
        if self.0.auto_pending.replace(Some(change)).is_some() {
            return;
        }
        let weak = Rc::downgrade(&self.0);
        glib::idle_add_local_once(move || {
            if let Some(inner) = weak.upgrade() {
                Sidebar(inner).apply_auto();
            }
        });
    }

    /// The user or the app collapsed or expanded the sidebar: it is not expanded again
    /// automatically, and a scheduled automatic change is dropped.
    fn override_auto(&self) {
        let mut auto = self.0.auto.get();
        auto.overridden();
        self.0.auto.set(auto);
        self.0.auto_pending.set(None);
    }

    /// Collapses or expands as scheduled by [`check_width`](Self::check_width). Notifies
    /// through `on_collapse` (the `visible` handler compares it with the remembered
    /// state).
    fn apply_auto(&self) {
        let Some(change) = self.0.auto_pending.take() else {
            return;
        };
        let collapsed = change == SidebarAutoChange::Collapse;
        if !self.0.auto_collapse.get() || self.is_collapsed() == collapsed {
            return;
        }
        self.0.auto_applying.set(true);
        self.0.pane.set_visible(!collapsed);
        self.0.auto_applying.set(false);
        if !collapsed {
            self.apply_width();
        }
    }

    /// The sidebar button. A backend-specific escape hatch.
    pub fn native_toggle_button(&self) -> gtk::ToggleButton {
        self.0.toggle.clone()
    }

    /// Whether the sidebar is collapsed.
    ///
    /// This looks at the pane's own visibility setting (`get_visible`). `is_visible`
    /// reports whether it is visible including its parents, so it would be false before
    /// the window is shown.
    pub fn is_collapsed(&self) -> bool {
        !self.0.pane.get_visible()
    }

    /// The corresponding `GtkPaned`. A backend-specific escape hatch.
    pub fn native_paned(&self) -> gtk::Paned {
        self.0.paned.clone()
    }

    /// The left pane's header bar. A backend-specific escape hatch.
    pub fn native_header_bar(&self) -> adw::HeaderBar {
        self.0.header.clone()
    }

    /// The container placed at the left end of the content's header bar. Where the
    /// sidebar button goes while collapsed.
    pub(crate) fn content_slot(&self) -> gtk::Box {
        self.0.content_slot.clone()
    }

    /// Called when attached to or detached from a window.
    ///
    /// Remembers the content's header bar and adjusts which window buttons are shown.
    pub(crate) fn set_content_header(&self, header: Option<&adw::HeaderBar>) {
        if header.is_none() {
            // 外すときは、中身のヘッダーバーを元の姿 (両端にボタン) へ戻す。
            if let Some(old) = self.0.content_header.borrow_mut().take() {
                old.set_show_start_title_buttons(true);
            }
            return;
        }
        *self.0.content_header.borrow_mut() = header.cloned();
        self.arrange_for_collapse();
    }

    /// Adjusts where the sidebar button is and which window buttons are shown to match
    /// the collapsed state.
    ///
    /// While expanded, the sidebar pane touches the window's left edge, so the
    /// sidebar's header bar shows the left-side window buttons and the content's header
    /// bar shows the right-side ones. When collapsed, the content's header bar shows
    /// both.
    ///
    /// Moving the button is deferred to the next iteration. Reattaching the clicked
    /// button itself in the middle of its `toggled` would leave the press cleanup lost.
    fn arrange_for_collapse(&self) {
        let collapsed = self.is_collapsed();
        self.0.header.set_show_end_title_buttons(false);
        if let Some(content) = self.0.content_header.borrow().as_ref() {
            content.set_show_start_title_buttons(collapsed);
        }
        let weak = Rc::downgrade(&self.0);
        glib::idle_add_local_once(move || {
            if let Some(inner) = weak.upgrade() {
                Sidebar(inner).place_toggle();
            }
        });
    }

    /// Places the sidebar button at the top left of the sidebar when expanded, or at
    /// the top left of the content when collapsed.
    fn place_toggle(&self) {
        let toggle = &self.0.toggle;
        let collapsed = self.is_collapsed();
        let in_slot = toggle.parent().as_ref() == Some(self.0.content_slot.upcast_ref());
        if collapsed && !in_slot {
            if toggle.parent().is_some() {
                self.0.header.remove(toggle);
            }
            self.0.content_slot.append(toggle);
        } else if !collapsed && in_slot {
            self.0.content_slot.remove(toggle);
            self.0.header.pack_start(toggle);
        }
        self.0.content_slot.set_visible(collapsed);
    }

    /// The item list (`GtkListBox`). A backend-specific escape hatch.
    pub fn native_list_box(&self) -> gtk::ListBox {
        self.0.list.clone()
    }

    fn selectable_row(&self, index: usize) -> Option<gtk::ListBoxRow> {
        let enabled =
            sidebar_item(&self.0.sections.borrow(), index).is_some_and(|item| item.enabled);
        if !enabled {
            return None;
        }
        self.0.rows.borrow().get(index).cloned()
    }
}

/// A row that can be neither selected nor clicked (headings and separators).
fn inert_row(child: &impl IsA<gtk::Widget>) -> gtk::ListBoxRow {
    let row = gtk::ListBoxRow::new();
    row.set_selectable(false);
    row.set_activatable(false);
    row.set_can_focus(false);
    row.set_child(Some(child));
    row
}

/// One item row. The icon, if any, goes before the text.
fn item_row(item: &SidebarItem) -> gtk::ListBoxRow {
    let content = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    if let Some(icon) = item.icon {
        content.append(&gtk::Image::from_icon_name(icon.icon_name()));
    }
    let label = gtk::Label::new(Some(&item.label));
    label.set_xalign(0.0);
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    match &item.detail {
        None => content.append(&label),
        Some(detail) => {
            // 2 行目は小さく淡く (GNOME の一覧の副題と同じクラス)。
            let detail = gtk::Label::new(Some(detail));
            detail.set_xalign(0.0);
            detail.set_ellipsize(gtk::pango::EllipsizeMode::End);
            detail.add_css_class("caption");
            detail.add_css_class("dim-label");
            let lines = gtk::Box::new(gtk::Orientation::Vertical, 2);
            lines.set_valign(gtk::Align::Center);
            lines.append(&label);
            lines.append(&detail);
            content.append(&lines);
        }
    }

    let row = gtk::ListBoxRow::new();
    row.set_child(Some(&content));
    row.set_selectable(item.enabled);
    row.set_activatable(item.enabled);
    row.set_sensitive(item.enabled);
    row
}
