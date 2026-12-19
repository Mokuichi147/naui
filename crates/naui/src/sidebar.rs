use crate::sys;
use naui_core::{SidebarItem, SidebarSection};

/// A sidebar attached to the left of the window.
///
/// Attach it with [`Window::set_sidebar`](crate::Window::set_sidebar). It is not
/// placed in a layout, so it is not a [`Widget`](crate::Widget).
#[derive(Clone)]
pub struct Sidebar(pub(crate) sys::Sidebar);

impl_backend!(Sidebar);

impl Sidebar {
    /// Lays out items by group. Each call replaces them.
    ///
    /// The selected item stays selected (without notifying) if the same running number
    /// can still be selected.
    #[inline]
    pub fn set_sections(&self, sections: &[SidebarSection]) {
        self.0.set_sections(sections)
    }

    /// Lays out items as a single group without a heading.
    #[inline]
    pub fn set_items(&self, items: &[SidebarItem]) {
        self.0.set_items(items)
    }

    /// The number of items across groups.
    #[inline]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The running number of the selected item.
    #[inline]
    pub fn selected(&self) -> Option<usize> {
        self.0.selected()
    }

    /// Changes the selection without notifying. Out-of-range and unselectable items are
    /// ignored.
    #[inline]
    pub fn set_selected(&self, index: usize) {
        self.0.set_selected(index)
    }

    /// Clears the selection (without notifying).
    #[inline]
    pub fn clear_selection(&self) {
        self.0.clear_selection()
    }

    /// Selects as if the user had chosen it, and notifies.
    ///
    /// Out-of-range and unselectable items are ignored. Notifies even if the item is
    /// already selected.
    #[inline]
    pub fn select(&self, index: usize) {
        self.0.select(index)
    }

    /// The handler called when an item is chosen. The argument is the running number.
    #[inline]
    pub fn on_select(&self, f: impl FnMut(usize) + 'static) {
        self.0.on_select(f)
    }

    /// Called with the item's running number and the chosen entry's path when an
    /// entry of an item's [`menu`](SidebarItem::menu) is chosen.
    ///
    /// The menu opens on a long press on a touch screen and on a right-click (or
    /// Control-click) with a mouse, through each platform's own context menu. The
    /// selection does not change. Paths count separators, as in a
    /// [`PopupMenu`](crate::PopupMenu). Calling it again removes the previous one.
    ///
    /// Unlike [`List::on_context_menu`](crate::List::on_context_menu), where the app
    /// opens a `PopupMenu` itself, the entries are given with the item: a sidebar is
    /// not a widget a `PopupMenu` can open at, and the platform opens the menu as the
    /// row's own (the ring around the clicked row on macOS, the menu key on Windows).
    ///
    /// [`set_sections`](Self::set_sections) and [`set_items`](Self::set_items)
    /// close a menu that is open, so a choice never arrives with the number of an
    /// item that has moved. The menu is built from the item each time it opens, so
    /// check marks show as the item has them.
    ///
    /// Browsers on phones (Safari on iOS) do not report a long press, so on the Web
    /// a touch screen cannot open the menu: offer what is in it somewhere else too.
    #[inline]
    pub fn on_menu_select(&self, f: impl FnMut(usize, &[usize]) + 'static) {
        self.0.on_menu_select(f)
    }

    /// Chooses the entry at `path` of item `index`'s menu as the user does, so
    /// [`on_menu_select`](Self::on_menu_select) is called.
    ///
    /// For tests and automation. Separators, submenu headings, disabled entries,
    /// out-of-range paths and disabled items are ignored.
    #[inline]
    pub fn select_menu_item(&self, index: usize, path: &[usize]) {
        self.0.select_menu_item(index, path)
    }

    /// The sidebar width (logical pixels). The default is
    /// [`DEFAULT_SIDEBAR_WIDTH`](crate::DEFAULT_SIDEBAR_WIDTH).
    ///
    /// The user can change the width by dragging the divider (the minimum is
    /// [`SIDEBAR_MIN_WIDTH`](crate::SIDEBAR_MIN_WIDTH)). The width after a change is
    /// returned by [`width`](Self::width) and delivered through
    /// [`on_resize`](Self::on_resize). This call does not call `on_resize`.
    #[inline]
    pub fn set_width(&self, width: f64) {
        self.0.set_width(width)
    }

    /// The sidebar width. Even while collapsed, returns the width it has when expanded.
    #[inline]
    pub fn width(&self) -> f64 {
        self.0.width()
    }

    /// Called with the new width every time the user changes it with the divider.
    #[inline]
    pub fn on_resize(&self, f: impl FnMut(f64) + 'static) {
        self.0.on_resize(f)
    }

    /// Collapses (`true`) or expands (`false`) the sidebar.
    ///
    /// Items, selection and width are kept while collapsed.
    /// [`on_collapse`](Self::on_collapse) is not called.
    #[inline]
    pub fn set_collapsed(&self, collapsed: bool) {
        self.0.set_collapsed(collapsed)
    }

    /// The handler called when the sidebar collapses or expands other than by
    /// [`set_collapsed`](Self::set_collapsed). The argument is whether it is now
    /// collapsed.
    ///
    /// Called when the sidebar button is used, and when the window narrows or widens
    /// with [`set_auto_collapse`](Self::set_auto_collapse) on.
    #[inline]
    pub fn on_collapse(&self, f: impl FnMut(bool) + 'static) {
        self.0.on_collapse(f)
    }

    /// Whether the sidebar collapses by itself when the window narrows, and expands
    /// again when it widens. On by default.
    ///
    /// It collapses when the content beside it would get narrower than
    /// [`SIDEBAR_COLLAPSE_CONTENT_WIDTH`](crate::SIDEBAR_COLLAPSE_CONTENT_WIDTH), and
    /// notifies through [`on_collapse`](Self::on_collapse). A sidebar the user
    /// collapsed stays collapsed when the window widens, and one opened while narrow
    /// stays open. Turning it off leaves the sidebar collapsed or expanded as it is.
    ///
    /// Each platform's own mechanism decides where it can:
    ///
    /// - **macOS**: `NSSplitViewItem`'s `canCollapseFromWindowResize`. The content pane
    ///   gets that minimum width; as the user narrows the window, the sidebar first
    ///   narrows to [`SIDEBAR_MIN_WIDTH`](crate::SIDEBAR_MIN_WIDTH), then collapses.
    ///   AppKit does this only while the user drags the window's edge, so for a size
    ///   set from code ([`Window::set_size`](crate::Window::set_size), or attaching to
    ///   a narrow window) naui collapses it below the same width, and expands it again
    ///   when the window gets wide enough.
    ///   Opening it while narrow widens the window to fit both panes (in full
    ///   screen, AppKit lays it over the content instead).
    /// - **Windows**: `NavigationView`'s `PaneDisplayMode::Auto`. It collapses into the
    ///   strip of icons, and opening it while narrow lays the pane over the content.
    /// - **Linux** and **Web**: naui decides from the window's width (`AdwBreakpoint`
    ///   would take away the window's minimum size, and a CSS container query cannot
    ///   tell the page when it applies). Opening it while narrow keeps it beside the
    ///   content.
    ///
    /// Only Windows collapses into a strip of icons (a navigation rail). AppKit's
    /// sidebar and libadwaita's split views have no icon-only state, so on macOS,
    /// Linux and the Web the whole pane is hidden, leaving the sidebar button. In the
    /// Windows strip, an item without an icon shows only the first letters of its
    /// label, cut off with an ellipsis.
    #[inline]
    pub fn set_auto_collapse(&self, auto: bool) {
        self.0.set_auto_collapse(auto)
    }

    /// Whether the sidebar collapses by itself when the window narrows.
    #[inline]
    pub fn auto_collapse(&self) -> bool {
        self.0.auto_collapse()
    }

    /// Whether the sidebar is collapsed.
    ///
    /// This looks at the pane's own visibility setting (`get_visible`). `is_visible`
    /// reports whether it is visible including its parents, so it would be false before
    /// the window is shown.
    #[inline]
    pub fn is_collapsed(&self) -> bool {
        self.0.is_collapsed()
    }
}
