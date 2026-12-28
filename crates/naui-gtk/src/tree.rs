//! A tree (a `GtkListBox` in a `GtkScrolledWindow`).
//!
//! GTK4's `GtkTreeExpander` can only be used together with `GtkListView` +
//! `GtkTreeListModel`, and `GtkTreeView` was deprecated in 4.10. So naui builds it
//! on the same `GtkListBox` as `List`, which is also the widget apps reach through
//! [`Widget::native_widget`].
//!
//! | Part | Built from |
//! | --- | --- |
//! | Frame and rows | The same as `List` (`GtkScrolledWindow` + `GtkListBox`) |
//! | Indentation | Left margin of the row's content |
//! | Expand/collapse | A `GtkButton` at the left end of the row (`pan-end` / `pan-down` icons) |
//!
//! **Only the rows on screen are built.** Items inside collapsed branches have no row,
//! and with more than [`ROW_WINDOW_THRESHOLD`](naui_core::ROW_WINDOW_THRESHOLD) visible
//! items neither do those scrolled away: two spacers around the `GtkListBox` carry their
//! height, as in `List`. Expanding, collapsing and scrolling add and remove rows and leave
//! the others as they are, so the clicked expander button itself is never destroyed in
//! the middle of its signal.
//!
//! Selection, keyboard navigation and scrolling are done by `GtkListBox` and
//! `GtkScrolledWindow` among the rows that are built. The selection itself is remembered
//! here by path, and the keys that go beyond the built rows (Page Up / Down, Home, End,
//! Ctrl + A) are handled as in `List`.
//!
//! Items made from widgets ([`TreeRow`]) follow the same rules as `List` rows
//! ([`crate::handover`]): the tree takes each widget when it is handed over, and a new
//! row puts it in itself only if it has no parent and no other owner took it since.
//! The widget goes in a cell right of the expander button, marked so that the tree
//! knows its own cells when the widget is handed over again.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gdk, glib};
use naui_core::{
    finish_active_drag, keeps_row_window, merge_hidden_paths, row_window, tree_drop_spots,
    DragData, Result, RowWindow, SelectionGesture, SelectionMode, Sizing, TreeDragging,
    TreeDropAction, TreeDropMark, TreeDropSpot, TreeItem, TreeMove, TreePosition, TreeRowSource,
    VisibleItems, DRAG_EXPAND_DELAY, ROW_WINDOW_OVERSCAN,
};

use crate::bin::{Placement, SizeBin};
use crate::callback::{ExpandNotifier, SelectionNotifier};
use crate::drag::EdgeScroll;
use crate::handover::Owner;
use crate::widgets::{impl_widget, without_signal, Widget};

/// The indentation per level (logical pixels).
const INDENT: i32 = 16;

/// The same width as the expander button. Left empty in leaf rows to align the left
/// edge of the text.
const TWISTY_WIDTH: i32 = 24;

/// The space between the expander button and the content.
const LINE_SPACING: i32 = 4;

/// Where the row of an item `level` deep (1 for a root item) starts.
fn line_start(level: usize) -> i32 {
    6 + INDENT * level.saturating_sub(1) as i32
}

/// Where the text of an item `level` deep starts.
pub(crate) fn text_start(level: usize) -> i32 {
    line_start(level) + TWISTY_WIDTH + LINE_SPACING
}

/// The icon when collapsed (a standard Adwaita icon).
const ICON_COLLAPSED: &str = "pan-end-symbolic";
/// The icon when expanded.
const ICON_EXPANDED: &str = "pan-down-symbolic";

/// The style class marking the cell that holds an item's widget.
const CELL_CLASS: &str = "naui-tree-cell";

/// Marks the expander buttons for [`install_twisty_style`].
const TWISTY_CLASS: &str = "naui-tree-twisty";

/// The widgets of items made from [`TreeRow`]s, by path.
type Contents = HashMap<Vec<usize>, Rc<dyn Widget>>;

/// One item to put in a tree, with a widget as its content.
///
/// [`TreeItem`] is a convenience API for trees that need only strings. To combine
/// icons, several labels, check boxes, buttons and so on, build the content with
/// `Grid` / `Stack` and wrap it in this type.
///
/// ```no_run
/// # use naui_gtk::{TreeRow, Widget};
/// # fn row(folder: &dyn Widget, file: &dyn Widget) {
/// let row = TreeRow::new(folder)
///     .expanded(true)
///     .child(TreeRow::new(file).selectable(false));
/// # let _ = row;
/// # }
/// ```
pub struct TreeRow {
    content: Box<dyn Widget>,
    selectable: bool,
    expanded: bool,
    children: Vec<TreeRow>,
}

impl Clone for TreeRow {
    fn clone(&self) -> Self {
        Self {
            content: self.content.boxed_clone(),
            selectable: self.selectable,
            expanded: self.expanded,
            children: self.children.clone(),
        }
    }
}

impl TreeRow {
    /// Uses a widget as the content of one item. By default the item can be selected,
    /// starts collapsed and has no children.
    pub fn new(content: &dyn Widget) -> Self {
        Self {
            content: content.boxed_clone(),
            selectable: true,
            expanded: false,
            children: Vec::new(),
        }
    }

    /// Set to `false` for items where only the controls inside are operated.
    ///
    /// Its descendants cannot be selected either, as with [`TreeItem::enabled`]. The row
    /// is not dimmed, and the controls inside keep working.
    pub fn selectable(mut self, selectable: bool) -> Self {
        self.selectable = selectable;
        self
    }

    pub fn is_selectable(&self) -> bool {
        self.selectable
    }

    /// Sets whether it is shown expanded from the start (collapsed by default).
    pub fn expanded(mut self, expanded: bool) -> Self {
        self.expanded = expanded;
        self
    }

    pub fn is_expanded(&self) -> bool {
        self.expanded
    }

    /// Replaces the child items.
    pub fn children(mut self, children: impl IntoIterator<Item = TreeRow>) -> Self {
        self.children = children.into_iter().collect();
        self
    }

    /// Adds one child item.
    pub fn child(mut self, child: TreeRow) -> Self {
        self.children.push(child);
        self
    }

    /// Whether the item has no children (cannot be expanded).
    pub fn is_leaf(&self) -> bool {
        self.children.is_empty()
    }

    /// The shape of the rows as items without text: selection and expansion are
    /// handled by the same code as for [`TreeItem`]s.
    fn skeleton(rows: &[TreeRow]) -> Vec<TreeItem> {
        rows.iter()
            .map(|row| {
                TreeItem::new("")
                    .enabled(row.selectable)
                    .expanded(row.expanded)
                    .children(TreeRow::skeleton(&row.children))
            })
            .collect()
    }

    /// Collects the widgets by path.
    fn collect(rows: &[TreeRow], path: &mut Vec<usize>, out: &mut Contents) {
        for (index, row) in rows.iter().enumerate() {
            path.push(index);
            out.insert(path.clone(), Rc::from(row.content.boxed_clone()));
            TreeRow::collect(&row.children, path, out);
            path.pop();
        }
    }
}

/// A row in the `GtkListBox`.
struct BuiltRow {
    path: Vec<usize>,
    row: gtk::ListBoxRow,
    /// The expander button. Leaf rows have none. Used to swap icons.
    twisty: Option<gtk::Button>,
    /// The widget shown in the row. A built one lives as long as its row.
    _content: Option<Rc<dyn Widget>>,
}

struct TreeInner {
    native: gtk::ListBox,
    /// `GtkListBox` does not scroll by itself, so it is placed in a scroll area.
    scroller: gtk::ScrolledWindow,
    /// Fill in for the rows before and after the built ones.
    top_spacer: gtk::Box,
    bottom_spacer: gtk::Box,
    bin: SizeBin,
    items: RefCell<Vec<TreeItem>>,
    /// Where the content of the rows comes from: the items' text or widgets.
    rows: TreeRowSource<Rc<dyn Widget>>,
    /// The mark this tree leaves on the widgets it takes ([`crate::handover`]).
    owner: Owner,
    /// The items whose ancestors are all expanded, that is, those that have a row.
    shown: RefCell<Rc<VisibleItems>>,
    /// The range of `shown` that is built. With many rows, only those around the screen.
    window: Cell<RowWindow>,
    /// The rows in the `GtkListBox`, in the same order.
    built: RefCell<Vec<BuiltRow>>,
    /// Whether rows are being built right now. Prevents nested rebuilds.
    rebuilding: Cell<bool>,
    /// Whether moving the window waits for the next frame ([`Tree::queue_window_update`]).
    window_update_queued: Cell<bool>,
    /// How the selection was changed (modifier keys), as inferred from the last input.
    gesture: Cell<SelectionGesture>,
    /// The anchor of a Shift range selection. `GtkListBox` remembers it as a row, so it
    /// forgets it when the row is removed.
    anchor: RefCell<Option<Vec<usize>>>,
    /// The height of one row (logical pixels), measured from the built rows.
    row_height: Cell<f64>,
    /// Whether `row_height` is from rows that are gone, so the next measurement replaces
    /// it instead of only growing it.
    row_height_stale: Cell<bool>,
    /// The items remembered as expanded. Those inside collapsed branches remain too.
    expanded: RefCell<HashSet<Vec<usize>>>,
    /// The selected items, normalized ([`SelectionMode::normalize_paths`]). Those
    /// inside collapsed branches and off screen remain too, so this is the source of
    /// truth, not the `GtkListBox`.
    selected: RefCell<Vec<Vec<usize>>>,
    mode: Cell<SelectionMode>,
    on_select: SelectionNotifier,
    on_expand: ExpandNotifier,
    handler: RefCell<Option<glib::SignalHandlerId>>,
    drag: TreeDragging,
    /// The row showing where a drop would land, and the class drawing it.
    drop_marker: RefCell<Option<(gtk::ListBoxRow, String)>>,
    /// The collapsed branch the drag rests on, and the timer that expands it.
    hover: RefCell<Option<(Vec<usize>, glib::SourceId)>>,
    /// Scrolls while a drag is held near an edge.
    edge_scroll: Rc<EdgeScroll>,
}

/// Adds the style that fits the expander buttons in [`TWISTY_WIDTH`], once per display.
///
/// The theme pads an icon button to 34 x 34, which would push the text of a branch right
/// of that of a leaf and make its row taller. The negative margins let the button reach
/// into the space above and below the row's content, so that it stays 24 tall while the
/// text decides the height of the row.
fn install_twisty_style(widget: &impl IsA<gtk::Widget>) {
    thread_local! {
        static INSTALLED: RefCell<Vec<gtk::gdk::Display>> = const { RefCell::new(Vec::new()) };
    }
    let display = widget.as_ref().display();
    INSTALLED.with(|installed| {
        let mut installed = installed.borrow_mut();
        if installed.contains(&display) {
            return;
        }
        let provider = gtk::CssProvider::new();
        provider.load_from_data(&format!(
            "button.{TWISTY_CLASS} {{ min-width: {TWISTY_WIDTH}px; min-height: 24px; \
             padding: 0; margin: -4px 0; }}"
        ));
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        installed.push(display);
    });
}

/// A list whose nested items can be expanded and collapsed. It scrolls by itself.
///
/// Items are referred to by the sequence of child indices from the root (a path).
/// `[0, 2]` is "the third child of the first root", and an empty path means "no
/// selection".
///
/// Its height is not determined by its contents, so set it with
/// [`Tree::set_sizing`].
#[derive(Clone)]
pub struct Tree(Rc<TreeInner>);
impl_widget!(Tree);

impl Tree {
    pub(crate) fn new() -> Self {
        let native = gtk::ListBox::new();
        native.set_selection_mode(gtk::SelectionMode::Single);
        install_twisty_style(&native);
        let scroller = gtk::ScrolledWindow::new();
        scroller.set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::Automatic);
        scroller.set_has_frame(true);
        // 詰め物は一覧の外に置く (`List` と同じ)。行として入れると、キーボード操作や
        // 行の番号に混ざってしまう。
        let top_spacer = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let bottom_spacer = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        content.append(&top_spacer);
        // 行が少ないときも、一覧の背景を枠いっぱいに出す。広がりは枠の外へ伝えない。
        native.set_vexpand(true);
        content.set_vexpand(false);
        content.append(&native);
        content.append(&bottom_spacer);
        scroller.set_child(Some(&content));

        let bin = SizeBin::wrap(&scroller);
        let inner = Rc::new(TreeInner {
            native,
            scroller,
            top_spacer,
            bottom_spacer,
            bin,
            items: RefCell::new(Vec::new()),
            rows: TreeRowSource::default(),
            owner: Owner::new(),
            shown: RefCell::default(),
            window: Cell::new(RowWindow::default()),
            built: RefCell::new(Vec::new()),
            rebuilding: Cell::new(false),
            window_update_queued: Cell::new(false),
            gesture: Cell::new(SelectionGesture::Unknown),
            anchor: RefCell::new(None),
            row_height: Cell::new(0.0),
            row_height_stale: Cell::new(false),
            expanded: RefCell::new(HashSet::new()),
            selected: RefCell::new(Vec::new()),
            mode: Cell::new(SelectionMode::Single),
            on_select: SelectionNotifier::default(),
            on_expand: ExpandNotifier::default(),
            handler: RefCell::new(None),
            drag: TreeDragging::default(),
            drop_marker: RefCell::new(None),
            hover: RefCell::new(None),
            edge_scroll: Rc::default(),
        });
        // 選択の通知は常時つないでおき、プログラムから変えるときだけ止める。
        let id = {
            let weak = Rc::downgrade(&inner);
            inner.native.connect_selected_rows_changed(move |_| {
                if let Some(inner) = weak.upgrade() {
                    Tree(inner).on_native_selection();
                }
            })
        };
        *inner.handler.borrow_mut() = Some(id);
        let this = Self(inner);
        this.watch_input();
        this.watch_scrolling();
        this.watch_drags();
        this
    }

    /// Reads the modifier keys before the `GtkListBox` changes the selection, and takes
    /// over the keys that go beyond the built rows. The same as `List`.
    fn watch_input(&self) {
        let controller = gtk::EventControllerLegacy::new();
        controller.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&self.0);
        controller.connect_event(move |_, event| {
            if let Some(inner) = weak.upgrade() {
                inner
                    .gesture
                    .set(crate::table::gesture_of(event.modifier_state()));
            }
            glib::Propagation::Proceed
        });
        self.0.native.add_controller(controller);

        // キーでの移動は、クラスのハンドラより先にここへ来る。
        let weak = Rc::downgrade(&self.0);
        self.0
            .native
            .connect_move_cursor(move |native, step, count, extend, modify| {
                let Some(tree) = weak.upgrade().map(Tree) else {
                    return;
                };
                tree.0.gesture.set(match extend {
                    true => SelectionGesture::Extend,
                    false => SelectionGesture::Plain,
                });
                let moved = match step {
                    gtk::MovementStep::Pages => tree.move_by_pages(count, extend, modify),
                    gtk::MovementStep::BufferEnds => tree.move_to_the_end(count, extend, modify),
                    _ => false,
                };
                if moved {
                    native.stop_signal_emission_by_name("move-cursor");
                }
            });
        // Ctrl + A と Ctrl + Shift + A。`GtkListBox` は持っている行しか扱えない。
        let weak = Rc::downgrade(&self.0);
        self.0.native.connect_select_all(move |native| {
            if let Some(inner) = weak.upgrade() {
                Tree(inner).select_every_row();
            }
            native.stop_signal_emission_by_name("select-all");
        });
        let weak = Rc::downgrade(&self.0);
        self.0.native.connect_unselect_all(move |native| {
            let Some(tree) = weak.upgrade().map(Tree) else {
                return;
            };
            if tree.selection_mode().is_multiple() {
                tree.change_selection(Vec::new());
                native.stop_signal_emission_by_name("unselect-all");
            }
        });
    }

    /// Moves the built range along with scrolling and resizing.
    fn watch_scrolling(&self) {
        let weak = Rc::downgrade(&self.0);
        let update = move |_: &gtk::Adjustment| {
            if let Some(inner) = weak.upgrade() {
                Tree(inner).queue_window_update();
            }
        };
        let adjustment = self.0.scroller.vadjustment();
        adjustment.connect_value_changed(update.clone());
        adjustment.connect_page_size_notify(update);
    }

    /// Rebuilds the items. Paths change meaning, so the selection is cleared.
    ///
    /// Expansion returns to what [`TreeItem::expanded`] says.
    pub fn set_items(&self, items: &[TreeItem]) {
        self.0.rows.set_text();
        self.load(items);
    }

    /// Rebuilds the items with widgets as their content. Paths change meaning, so the
    /// selection is cleared.
    ///
    /// Expansion returns to what [`TreeRow::expanded`] says. Each widget is taken if it
    /// has no parent or is in one of this tree's rows; a widget still in another
    /// container is refused and its row stays empty, as for `List` rows.
    pub fn set_rows(&self, rows: &[TreeRow]) {
        let mut contents = Contents::new();
        TreeRow::collect(rows, &mut Vec::new(), &mut contents);
        // 古い行がまだあるうちに引き取る (自分の行の中にあれば引き取れる)。
        for content in contents.values() {
            self.claim(&**content);
        }
        self.0.rows.set_rows(contents);
        self.load(&TreeRow::skeleton(rows));
    }

    /// Rebuilds the items with widgets **built when their row becomes visible**.
    ///
    /// `items` is the shape of the tree (nesting, [`TreeItem::expanded`],
    /// [`TreeItem::enabled`]); its text is not shown. `build` receives the path of an item
    /// and returns the row, of which only the widget is used. It is called for the rows on
    /// screen (and a few before and after), never for items inside collapsed branches, so
    /// the widgets may be recreated every time: keep per-item state in the app's data.
    /// Paths change meaning, so the selection is cleared.
    ///
    /// ```no_run
    /// # use naui_core::TreeItem;
    /// # use naui_gtk::{Tree, TreeRow, Ui};
    /// # fn fill(ui: &Ui, tree: &Tree, folders: Vec<(String, Vec<String>)>) {
    /// let shape: Vec<TreeItem> = folders
    ///     .iter()
    ///     .map(|(_, files)| TreeItem::new("").children(files.iter().map(|_| TreeItem::new(""))))
    ///     .collect();
    /// let ui = ui.clone();
    /// tree.set_row_builder(&shape, move |path| {
    ///     let (name, files) = &folders[path[0]];
    ///     let text = path.get(1).map_or(name, |&file| &files[file]);
    ///     Ok(TreeRow::new(&ui.label(text)?))
    /// });
    /// # }
    /// ```
    pub fn set_row_builder(
        &self,
        items: &[TreeItem],
        mut build: impl FnMut(&[usize]) -> Result<TreeRow> + 'static,
    ) {
        self.0
            .rows
            .set_builder(move |path| build(path).map(|row| Rc::from(row.content)));
        self.load(items);
    }

    /// Builds the visible rows again. The items, their expansion and the selection stay.
    ///
    /// Use it when what the function passed to [`Tree::set_row_builder`] returns has
    /// changed.
    pub fn refresh(&self) {
        self.0.rows.hand_over_again();
        self.0.row_height_stale.set(true);
        self.show_rows(false);
    }

    /// Takes the widget the app handed over, or refuses it ([`crate::handover`]).
    fn claim(&self, content: &dyn Widget) {
        let bin = content.size_bin();
        let in_own_cell = bin.parent().is_some_and(|cell| self.is_own_cell(&cell));
        self.0.owner.claim(&bin, in_own_cell, "Tree");
    }

    /// Replaces the items and builds the rows anew. Where their content comes from has
    /// been set already.
    fn load(&self, items: &[TreeItem]) {
        {
            let mut stored = self.0.items.borrow_mut();
            stored.clear();
            stored.extend_from_slice(items);
        }
        self.0.selected.borrow_mut().clear();
        *self.0.anchor.borrow_mut() = None;
        let mut expanded = HashSet::new();
        TreeItem::walk(items, |path, item| {
            if item.expanded && !item.is_leaf() {
                expanded.insert(path.to_vec());
            }
        });
        *self.0.expanded.borrow_mut() = expanded;
        self.0.row_height_stale.set(true);
        self.show_rows(false);
    }

    /// The total number of items, descendants included.
    pub fn len(&self) -> usize {
        TreeItem::count(&self.0.items.borrow())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Switches between single and multiple selection. The selection is cleared
    /// without notifying.
    pub fn set_selection_mode(&self, mode: SelectionMode) {
        self.0.mode.set(mode);
        let multiple = mode.is_multiple();
        // 複数から単一へ切り替えると GTK が選択を落として通知するので、止めておく。
        without_signal(&self.0.native, &self.0.handler, || {
            self.0.native.set_selection_mode(match multiple {
                // `Multiple` は「⌘ / Ctrl や Shift を押しながら選ぶ」形。
                true => gtk::SelectionMode::Multiple,
                false => gtk::SelectionMode::Single,
            });
        });
        // `GtkListBox` は「1 クリックで確定」(既定) の間、クリックに付いている
        // Ctrl / Shift を読まず、必ず「その行だけを選ぶ」に倒す (`List` と同じ)。
        self.0.native.set_activate_on_single_click(!multiple);
        *self.0.anchor.borrow_mut() = None;
        self.write_selection(&[]);
    }

    pub fn selection_mode(&self) -> SelectionMode {
        self.0.mode.get()
    }

    /// The path of the first selected item. `None` if nothing is selected.
    pub fn selected(&self) -> Option<Vec<usize>> {
        self.0.selected.borrow().first().cloned()
    }

    /// The paths of the selected items in the order the tree shows them, including
    /// items hidden inside collapsed branches.
    pub fn selection(&self) -> Vec<Vec<usize>> {
        self.0.selected.borrow().clone()
    }

    /// Scrolls until the item at `path` is visible. The selection does not change.
    ///
    /// If it is inside a collapsed branch, its ancestors are expanded first (as with
    /// [`set_selected`](Self::set_selected), expansion is not notified). If it is
    /// already visible nothing moves. Does nothing for a path that does not exist.
    pub fn scroll_to_item(&self, path: &[usize]) {
        if TreeItem::at(&self.0.items.borrow(), path).is_none() {
            return;
        }
        self.write_expanded(&path[..path.len().saturating_sub(1)], true);
        self.reveal(path);
    }

    /// Scrolls to the row of a visible item.
    fn reveal(&self, path: &[usize]) {
        let Some(index) = self.shown().index_of(path) else {
            return;
        };
        if self.0.window.get().is_complete() {
            let row = self
                .0
                .built
                .borrow()
                .get(index)
                .map(|built| built.row.clone());
            if let Some(row) = row {
                crate::list::reveal_widget(&self.0.scroller, &row, true);
            }
            return;
        }
        // まだ無い行へは、行の高さから求めた位置へ送る。
        if self.reveal_computed(index) {
            self.update_window();
            return;
        }
        // 開いた直後や表示の前は、スクロールの範囲がまだ伸びていない。レイアウトを
        // 待って送る。
        let weak = Rc::downgrade(&self.0);
        let path = path.to_vec();
        let frames = Cell::new(0u8);
        self.0.scroller.add_tick_callback(move |_, _| {
            let Some(tree) = weak.upgrade().map(Tree) else {
                return glib::ControlFlow::Break;
            };
            frames.set(frames.get() + 1);
            let index = tree.shown().index_of(&path);
            match index.is_none_or(|index| tree.reveal_computed(index)) || frames.get() >= 5 {
                true => {
                    tree.update_window();
                    glib::ControlFlow::Break
                }
                false => glib::ControlFlow::Continue,
            }
        });
    }

    /// Selects one item without notifying.
    ///
    /// Passing an unselectable item or a path that does not exist clears the
    /// selection. Items inside a collapsed branch are selected after their ancestors
    /// are expanded so they become visible.
    pub fn set_selected(&self, path: &[usize]) {
        self.write_selection(&[path.to_vec()]);
    }

    /// Replaces the selection without notifying. Paths that cannot be selected are
    /// left out, and the branches holding the rest are expanded.
    pub fn set_selection(&self, paths: &[Vec<usize>]) {
        self.write_selection(paths);
    }

    /// Clears the selection without notifying.
    pub fn clear_selection(&self) {
        self.write_selection(&[]);
    }

    /// Selects one item through the same path as a user's selection (notifies).
    pub fn select(&self, path: &[usize]) {
        self.select_many(&[path.to_vec()]);
    }

    /// Replaces the selection through the same path as a user's selection
    /// (notifies).
    pub fn select_many(&self, paths: &[Vec<usize>]) {
        self.write_selection(paths);
        let actual = self.selected().unwrap_or_default();
        self.0.on_select.emit(&actual);
    }

    /// Called with the path of the first selected item when the selection changes.
    ///
    /// When the selection is cleared, it is called with an empty path.
    pub fn on_select(&self, f: impl FnMut(&[usize]) + 'static) {
        self.0.on_select.set(f);
    }

    /// Whether the item is expanded.
    ///
    /// Even an item hidden inside a collapsed branch returns `true` if it is
    /// remembered as expanded (reopening the parent shows it expanded as before).
    pub fn is_expanded(&self, path: &[usize]) -> bool {
        self.0.expanded.borrow().contains(path)
    }

    /// Changes expansion without notifying. Expanding also expands the ancestors.
    pub fn set_expanded(&self, path: &[usize], expanded: bool) {
        self.write_expanded(path, expanded);
    }

    /// Expands through the same path as a user's action (notifies).
    pub fn expand(&self, path: &[usize]) {
        self.toggle(path, true);
    }

    /// Collapses through the same path as a user's action (notifies).
    pub fn collapse(&self, path: &[usize]) {
        self.toggle(path, false);
    }

    /// Expands every branch without notifying.
    pub fn expand_all(&self) {
        self.set_all(true);
    }

    /// Collapses every branch without notifying.
    pub fn collapse_all(&self) {
        self.set_all(false);
    }

    /// Called with the item's path and its new state when its expansion changes.
    pub fn on_expand(&self, f: impl FnMut(&[usize], bool) + 'static) {
        self.0.on_expand.set(f);
    }

    /// Lets the user move the items by dragging them within this tree: to another place
    /// among their siblings, or into another branch. Off by default.
    ///
    /// Each row is a `GtkDragSource` and the `GtkListBox` a `GtkDropTarget`. The user
    /// drags an item, or the selection when the item pressed is selected. Near the edge
    /// of a row the items land beside it, where a line in the accent color is drawn, and
    /// in the middle **into** it, after its last child, where the row is framed. The tree
    /// scrolls while the pointer is held near its top or bottom edge, and a
    /// collapsed branch expands while the drag rests on it ([`Tree::on_expand`] is
    /// called). Items cannot be dropped into themselves, and those that cannot be
    /// selected cannot be dragged. naui moves the items when they are dropped
    /// ([`Tree::on_reorder`]).
    ///
    /// A leaf takes items too and becomes a branch, since an empty folder is a leaf as
    /// well. Say which items take others with [`Tree::set_reorder_filter`].
    pub fn set_reorderable(&self, reorderable: bool) {
        self.0.drag.set_reorderable(reorderable);
    }

    pub fn is_reorderable(&self) -> bool {
        self.0.drag.is_reorderable()
    }

    /// Decides which moves the user can make. It is asked while the drag is over the
    /// tree, and a place it returns `false` for is not offered. Every move is allowed by
    /// default. [`Tree::move_items`] does not ask it.
    pub fn set_reorder_filter(&self, f: impl Fn(&TreeMove) -> bool + 'static) {
        self.0.drag.set_filter(f);
    }

    /// Called after the user moved items by dragging them ([`Tree::set_reorderable`]).
    ///
    /// The selection and the expansion have followed the items ([`Tree::on_select`] is
    /// not called). Move the app's data the same way with [`TreeMove::apply`]; the rows
    /// on screen are built again once this returns, and for rows from
    /// [`Tree::set_row_builder`] they read it.
    pub fn on_reorder(&self, f: impl FnMut(&TreeMove) + 'static) {
        self.0.drag.set_on_reorder(f);
    }

    /// Moves the items at `paths` to `to` through the same path as the user's drop
    /// (notifies). Does nothing unless the tree is reorderable and the move is possible
    /// and allowed ([`Tree::set_reorder_filter`]); items that cannot be selected stay
    /// where they are.
    pub fn drag_items(&self, paths: &[Vec<usize>], to: &TreePosition) {
        if !self.is_reorderable() {
            return;
        }
        let moved = TreeMove::new(self.draggable_items(paths), to.clone());
        let moved = moved.within(&self.0.items.borrow());
        if let Some(moved) = moved.filter(|moved| self.0.drag.allows(moved)) {
            self.apply_move(&moved, true);
        }
    }

    /// Moves items without notifying. The selection and the expansion stay on the items
    /// they were on. Does nothing if the move is impossible ([`TreeMove::within`]).
    pub fn move_items(&self, moved: &TreeMove) {
        let moved = moved.within(&self.0.items.borrow());
        if let Some(moved) = moved {
            self.apply_move(&moved, false);
        }
    }

    /// Lets the user drag items to other widgets and applications, carrying the data `f`
    /// returns.
    ///
    /// `f` receives the paths of the dragged items when a drag starts: the item pressed,
    /// or the selection when that item is selected, without those inside another one of
    /// them. Return `None` for items that cannot leave the tree. Items that cannot be
    /// selected cannot be dragged. Widgets of this app receive the data with
    /// `List::on_row_drop`, [`Tree::on_item_drop`] and `on_drop`; other applications get
    /// a copy of [`DragData::text`] and [`DragData::files`]. A tree that is also
    /// reorderable moves the items by itself when they are dropped on it.
    pub fn set_item_drag(&self, f: impl FnMut(&[Vec<usize>]) -> Option<DragData> + 'static) {
        self.0.drag.rows.set_source(f);
    }

    /// Lets data dragged from a `List` or `Tree` of this app be dropped on the items.
    ///
    /// `accepts` is asked while the drag is over the tree, with the place it would land,
    /// and `f` runs when it is dropped. naui changes no items: put the data into the
    /// app's own and set the items again. Items dragged from this tree itself arrive here
    /// only while it is not [reorderable](Tree::set_reorderable). What is refused here
    /// goes to `on_drop` of the tree and of the widgets around it.
    pub fn on_item_drop(
        &self,
        accepts: impl Fn(&DragData, &TreePosition) -> bool + 'static,
        f: impl FnMut(&DragData, &TreePosition) + 'static,
    ) {
        self.0.drag.rows.target.set(accepts, f);
    }

    /// The data dragging the items at `paths` would carry ([`Tree::set_item_drag`]), for
    /// tests and automation. Items that cannot be selected are left out.
    pub fn item_drag_data(&self, paths: &[Vec<usize>]) -> Option<DragData> {
        let moved = TreeMove::new(self.draggable_items(paths), TreePosition::default());
        (!moved.items.is_empty())
            .then(|| self.0.drag.rows.data_of(&moved.items))
            .flatten()
    }

    /// Drops `data` at `to` through the same path as the user's drop
    /// ([`Tree::on_item_drop`]). `false` if it is refused or `to` does not exist.
    pub fn drop_data_at(&self, data: &DragData, to: &TreePosition) -> bool {
        let to = to.within(&self.0.items.borrow());
        to.is_some_and(|to| self.0.drag.rows.target.deliver(data, &to))
    }

    // ------------------------------------------------------------ 組み立て

    /// Works out which items have a row now, and builds those on screen. With `keep`, the
    /// rows already built stay as they are: a control inside one keeps the focus, and an
    /// expander button is not destroyed by its own click.
    fn show_rows(&self, keep: bool) {
        // 行を組み立てる関数の中から呼ばれたら、組み立てている側が最初からやり直す。
        if self.0.rebuilding.get() {
            self.0.rows.invalidate();
            return;
        }
        self.collect_shown();
        self.build_window(keep);
        self.settle_row_height();
        self.update_window();
    }

    /// Lists the visible items again, and chooses the window over them.
    fn collect_shown(&self) {
        let shown = {
            let expanded = self.0.expanded.borrow();
            VisibleItems::new(&self.0.items.borrow(), |path| expanded.contains(path))
        };
        *self.0.shown.borrow_mut() = Rc::new(shown);
        self.0.window.set(self.compute_window(ROW_WINDOW_OVERSCAN));
    }

    /// The items that have a row now.
    fn shown(&self) -> Rc<VisibleItems> {
        self.0.shown.borrow().clone()
    }

    /// Builds the current window, and shows the expansion, the selection and the focus on
    /// it.
    fn build_window(&self, keep: bool) {
        // 組み立ての途中でアプリのコードが動くので、そこから呼ばれても
        // 二重に作り直さない。
        if self.0.rebuilding.replace(true) {
            return;
        }
        let focused = self.focused_path();
        self.0.rows.build_until_settled(|again| {
            if again {
                self.collect_shown();
            }
            without_signal(&self.0.native, &self.0.handler, || {
                self.build_window_once(keep && !again);
            });
        });
        self.0.rebuilding.set(false);

        // `GtkListBox` の Page Up / Down は自分の座標をそのままスクロール位置として
        // 使う。上に詰め物があるとずれるので、そのときは渡さない (`List` と同じ)。
        let window = self.0.window.get();
        let adjustment = self.0.scroller.vadjustment();
        self.0
            .native
            .set_adjustment((window.start == 0).then_some(&adjustment));
        self.write_spacers();
        for (offset, built) in self.0.built.borrow().iter().enumerate() {
            crate::list::report_row_position(&built.row, window.start + offset, window.count);
        }
        self.paint();
        self.show_selection();
        if let Some(path) = focused {
            self.restore_focus(&path);
        }
    }

    fn build_window_once(&self, keep: bool) {
        let generation = self.0.rows.generation();
        let shown = self.shown();
        let wanted = shown.slice(self.0.window.get().indices());
        let mut kept = Vec::new();
        for built in self.0.built.take() {
            if keep && wanted.binary_search(&built.path).is_ok() {
                kept.push(built);
                continue;
            }
            // 中身を先に放す。続けて組み立てる行へ同じ中身を入れるため、古い行に
            // 親として残っていると入れられない。行が書いた広げ方も消す
            // (`Placement::Loose` は作ったときと同じ)。たどるのは自分のセルだけで、
            // アプリがよそへ移した中身には触れない。
            if let Some(cell) = cell_of(built.row.upcast_ref()) {
                while let Some(content) = cell.first_child() {
                    cell.remove(&content);
                    if let Ok(content) = content.downcast::<SizeBin>() {
                        content.set_placement(Placement::Loose);
                    }
                }
            }
            self.0.native.remove(&built.row);
        }
        // 残した行も並べる行も木の順なので、順に突き合わせて間へ入れていく。
        let mut rows = Vec::with_capacity(wanted.len());
        let mut kept = kept.into_iter().peekable();
        for path in wanted {
            if let Some(built) = kept.next_if(|built| &built.path == path) {
                rows.push(built);
                continue;
            }
            // アプリの関数が動くので、何も借りずに呼ぶ。
            let content = self.0.rows.row(path);
            // 差し替えられたら、この行も残りの窓ももう古い。
            if self.0.rows.generation() != generation {
                break;
            }
            // 組み立てに失敗した行は、空の行にする。
            let content = content.and_then(Result::ok);
            if let Some(content) = content.as_ref().filter(|_| self.0.rows.is_built()) {
                // 見えるところへ戻ってきたための組み立てでは引き取らない。
                if self.0.rows.is_first(path) {
                    self.claim(&**content);
                }
            }
            let built = self.build_row(path, content);
            self.0.native.insert(&built.row, rows.len() as i32);
            rows.push(built);
        }
        rows.extend(kept);
        *self.0.built.borrow_mut() = rows;
    }

    /// Puts the focus back in the rows if the row of `path`, which had it, was removed.
    /// Left on a removed row, keys would reach nothing.
    fn restore_focus(&self, path: &[usize]) {
        if self.focused_path().is_some() {
            return;
        }
        let shown = self.shown();
        let window = self.0.window.get();
        // 枝を閉じて隠れたときは、見えているいちばん近い祖先から続ける。
        let index = (1..=path.len())
            .rev()
            .find_map(|depth| shown.index_of(&path[..depth]))
            .filter(|&index| window.contains(index))
            // スクロールバーで遠くへ送ったときは、見えている先頭の行から続ける。窓の
            // 先頭は画面より上にあり、次のキーでそこまで戻ってしまう。
            .unwrap_or_else(|| self.first_visible_row());
        let row = self.native_row(index);
        if let Some(row) = row {
            crate::list::grab_focus_in_place(&row);
        }
    }

    /// The row of the visible item `index`, if it is built.
    fn native_row(&self, index: usize) -> Option<gtk::ListBoxRow> {
        let offset = index.checked_sub(self.0.window.get().start)?;
        let built = self.0.built.borrow();
        built.get(offset).map(|built| built.row.clone())
    }

    /// Writes the height of the rows outside the window into the spacers.
    fn write_spacers(&self) {
        let window = self.0.window.get();
        let height = self.0.row_height.get();
        crate::list::set_spacer_height(&self.0.top_spacer, window.leading(height));
        crate::list::set_spacer_height(&self.0.bottom_spacer, window.trailing(height));
    }

    /// Computes the range of rows to build from the current scroll position.
    ///
    /// The tree never follows the height of its rows, so there is always a height to
    /// limit them by.
    fn compute_window(&self, overscan: usize) -> RowWindow {
        let adjustment = self.0.scroller.vadjustment();
        row_window(
            self.0.shown.borrow().len(),
            adjustment.value(),
            adjustment.page_size(),
            self.0.row_height.get(),
            overscan,
        )
    }

    /// Moves the window at the start of the next frame.
    ///
    /// **The scroll position can change from inside `GtkListBox`'s own handling.** Moving
    /// the cursor focuses the next row, `GtkViewport` scrolls to it, and only then does
    /// `GtkListBox` select that row. Rebuilding the rows in the middle removes the row it
    /// is about to select, so the selection lands on the wrong row.
    ///
    /// It waits for a frame rather than just for the handling to finish, because the
    /// frame lays the new rows out right after this, before any more input. A key
    /// arriving while a new row has no position yet would make `GtkViewport` scroll to
    /// the top of the list.
    fn queue_window_update(&self) {
        // 表示されていなければフレームが来ない。キーの処理の途中でもない。
        if !self.0.scroller.is_mapped() {
            self.update_window();
            return;
        }
        if self.0.window_update_queued.replace(true) {
            return;
        }
        let weak = Rc::downgrade(&self.0);
        self.0.scroller.add_tick_callback(move |_, _| {
            if let Some(inner) = weak.upgrade() {
                inner.window_update_queued.set(false);
                Tree(inner).update_window();
            }
            glib::ControlFlow::Break
        });
    }

    /// Moves the built range along with scrolling, building only the rows that were not
    /// there. The window is reused until half of the extra rows
    /// ([`ROW_WINDOW_OVERSCAN`]) have been scrolled through.
    fn update_window(&self) {
        if self.0.rebuilding.get() {
            return;
        }
        let current = self.0.window.get();
        let needed = self.compute_window(ROW_WINDOW_OVERSCAN / 2);
        let next = self.compute_window(ROW_WINDOW_OVERSCAN);
        if next == current || keeps_row_window(current, needed, next) {
            return;
        }
        self.0.window.set(next);
        self.build_window(true);
        if self.settle_row_height() {
            self.update_window();
        }
    }

    /// Finds the height of one row from the built rows. `true` if it changed.
    ///
    /// As in `List`, the tallest built row is used, and while rows are left out every
    /// built row is given that height: the spacers are "row count × this height", so rows
    /// of differing height would make the scroll bar drift.
    fn settle_row_height(&self) -> bool {
        let rows: Vec<gtk::ListBoxRow> = self
            .0
            .built
            .borrow()
            .iter()
            .map(|built| built.row.clone())
            .collect();
        let tallest = rows
            .iter()
            .map(|row| f64::from(row.measure(gtk::Orientation::Vertical, -1).1))
            .fold(0.0, f64::max);
        if tallest <= 0.0 {
            return false;
        }
        let previous = self.0.row_height.get();
        let measured = match self.0.row_height_stale.replace(false) {
            true => tallest,
            false => tallest.max(previous),
        };
        // 行が少なければ行ごとの高さのまま (窓の外の行が無いので、ずれない)。
        let height = match self.0.window.get().is_complete() {
            true => -1,
            false => measured as i32,
        };
        for row in &rows {
            row.set_size_request(-1, height);
        }
        self.0.row_height.set(measured);
        self.write_spacers();
        (previous - measured).abs() >= 0.5
    }

    /// Scrolls to the position computed from the row height. `false` if the height is
    /// not known or the scroll range does not reach the row yet.
    fn reveal_computed(&self, index: usize) -> bool {
        let height = self.0.row_height.get();
        if height <= 0.0 {
            return false;
        }
        let top = index as f64 * height;
        if top + height > self.0.scroller.vadjustment().upper() + 0.5 {
            return false;
        }
        crate::list::reveal_range(&self.0.scroller, top, top + height);
        true
    }

    /// Builds the row of one item, showing `content` if the items are widgets.
    fn build_row(&self, path: &[usize], content: Option<Rc<dyn Widget>>) -> BuiltRow {
        let items = self.0.items.borrow();
        let blank = TreeItem::default();
        let item = TreeItem::at(&items, path).unwrap_or(&blank);
        let selectable = TreeItem::selectable(&items, path);

        let line = gtk::Box::new(gtk::Orientation::Horizontal, LINE_SPACING);
        line.set_margin_top(4);
        line.set_margin_bottom(4);
        line.set_margin_start(line_start(path.len()));
        line.set_margin_end(10);

        // 左端は開閉のボタン。葉のときは同じ幅を空けて、文字の左端をそろえる。
        let twisty = if item.is_leaf() {
            let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            spacer.set_size_request(TWISTY_WIDTH, -1);
            line.append(&spacer);
            None
        } else {
            let twisty = gtk::Button::from_icon_name(ICON_COLLAPSED);
            twisty.set_has_frame(false);
            twisty.add_css_class("flat");
            twisty.add_css_class(TWISTY_CLASS);
            twisty.set_valign(gtk::Align::Center);
            twisty.set_size_request(TWISTY_WIDTH, -1);
            let weak = Rc::downgrade(&self.0);
            let path = path.to_vec();
            twisty.connect_clicked(move |_| {
                if let Some(inner) = weak.upgrade() {
                    let tree = Tree(inner);
                    let expanded = tree.is_expanded(&path);
                    tree.toggle(&path, !expanded);
                }
            });
            line.append(&twisty);
            Some(twisty)
        };

        match self.0.rows.holds_widgets() {
            // ウィジェットの項目は、開閉ボタンの右のセルに置く。置いてよいのは、
            // どこにも無く、ほかの持ち主が後から引き取っていないときだけ。
            // そうでなければセルは空のままにし、中身には何も書かない。
            // 淡くもしない (中のコントロールは選べない項目でも動く)。
            true => {
                let cell = gtk::Box::new(gtk::Orientation::Vertical, 0);
                cell.add_css_class(CELL_CLASS);
                // 開閉ボタンの右の残り幅をぜんぶ使い、縦は中身の高さで中央にそろえる。
                cell.set_hexpand(true);
                cell.set_valign(gtk::Align::Center);
                if let Some(content) = content.as_ref().map(|content| content.size_bin()) {
                    if self.0.owner.may_place(&content) {
                        content.set_placement(Placement::FillParent);
                        cell.append(&content);
                    }
                }
                line.append(&cell);
            }
            false => {
                // 文字は `List` と同じ組み方 (補助があれば 2 行目に小さく出す)。
                let content = crate::list::item_content(&item.label, item.detail.as_deref());
                let content = content.size_bin();
                // 開閉ボタンの右はぜんぶ文字の領域。`SizeBin` の既定は中身の大きさに
                // 合わせるので、そのままでは行の残り幅を使わず、長い文字が切られない。
                content.apply_sizing(Sizing::fill_width());
                // 開閉ボタンと縦中央でそろえる。`apply_sizing` は縦の寄せ方も書くので、
                // そのあとに指定する。
                content.set_valign(gtk::Align::Center);
                // 選べない項目は文字だけを淡くする。行ごと無効にすると、
                // 中の開閉ボタンまで押せなくなるため。
                content.set_sensitive(selectable);
                line.append(&content);
            }
        }

        let row = crate::row::new();
        row.set_child(Some(&line));
        row.set_selectable(selectable);
        row.set_activatable(selectable);
        row.add_controller(self.drag_source(path));
        BuiltRow {
            path: path.to_vec(),
            row,
            twisty,
            _content: content,
        }
    }

    /// Whether `widget` is the cell of one of this tree's rows.
    fn is_own_cell(&self, widget: &gtk::Widget) -> bool {
        widget.has_css_class(CELL_CLASS)
            && widget
                .parent()
                .and_then(|line| line.parent())
                .and_then(|row| row.parent())
                .is_some_and(|list| list == *self.0.native.upcast_ref::<gtk::Widget>())
    }

    // --------------------------------------------------------- 状態の反映

    /// Shows the expansion on the expander buttons of the built rows.
    fn paint(&self) {
        let expanded = self.0.expanded.borrow();
        for built in self.0.built.borrow().iter() {
            if let Some(twisty) = &built.twisty {
                twisty.set_icon_name(match expanded.contains(&built.path) {
                    true => ICON_EXPANDED,
                    false => ICON_COLLAPSED,
                });
            }
        }
    }

    /// Applies the selection to the built rows. Rows built later get it the same way.
    fn show_selection(&self) {
        let selected = self.0.selected.borrow().clone();
        let rows: Vec<gtk::ListBoxRow> = self
            .0
            .built
            .borrow()
            .iter()
            // 選択は木の順に並んでいる。
            .filter(|built| selected.binary_search(&built.path).is_ok())
            .map(|built| built.row.clone())
            .collect();
        without_signal(&self.0.native, &self.0.handler, || {
            self.0.native.unselect_all();
            for row in &rows {
                self.0.native.select_row(Some(row));
            }
        });
    }

    /// Remembers and writes the selection (no notification). A Shift range then starts
    /// from its last item.
    fn write_selection(&self, paths: &[Vec<usize>]) {
        let picked = self.normalize(paths);
        let mut opened = false;
        for path in &picked {
            // 見えていないと選んだことが分からないので、祖先を開く。
            // 葉には開閉が無いので、開くのは親から上だけ。
            opened |= self.mark_expanded(&path[..path.len().saturating_sub(1)], true);
        }
        *self.0.anchor.borrow_mut() = picked.last().cloned();
        *self.0.selected.borrow_mut() = picked;
        match opened {
            true => self.show_rows(true),
            false => self.show_selection(),
        }
    }

    /// Normalizes the requested selection into a form meaningful for this tree.
    fn normalize(&self, paths: &[Vec<usize>]) -> Vec<Vec<usize>> {
        let mode = self.0.mode.get();
        mode.normalize_paths(&self.0.items.borrow(), paths)
    }

    /// Remembers the expansion state and shows the rows for it (no notification).
    /// Expanding also expands the ancestors.
    fn write_expanded(&self, path: &[usize], expanded: bool) {
        if self.mark_expanded(path, expanded) {
            self.show_rows(true);
        }
    }

    /// Remembers the expansion state. Returns whether anything changed.
    fn mark_expanded(&self, path: &[usize], expanded: bool) -> bool {
        if TreeItem::at(&self.0.items.borrow(), path).is_none_or(|item| item.is_leaf()) {
            return false;
        }
        let mut set = self.0.expanded.borrow_mut();
        match expanded {
            true => {
                let before = set.len();
                set.extend((1..=path.len()).map(|depth| path[..depth].to_vec()));
                set.len() != before
            }
            false => set.remove(path),
        }
    }

    /// Changes the expansion state and notifies once.
    fn toggle(&self, path: &[usize], expanded: bool) {
        let before = self.is_expanded(path);
        self.write_expanded(path, expanded);
        if self.is_expanded(path) != before {
            self.0.on_expand.emit(path, expanded);
        }
    }

    /// Expands or collapses every branch at once (no notification).
    fn set_all(&self, expanded: bool) {
        {
            let mut set = self.0.expanded.borrow_mut();
            set.clear();
            if expanded {
                TreeItem::walk(&self.0.items.borrow(), |path, item| {
                    if !item.is_leaf() {
                        set.insert(path.to_vec());
                    }
                });
            }
        }
        self.show_rows(true);
    }

    // --------------------------------------------------------- ドラッグ

    /// The items at `paths` that can be dragged.
    fn draggable_items(&self, paths: &[Vec<usize>]) -> Vec<Vec<usize>> {
        let items = self.0.items.borrow();
        paths
            .iter()
            .filter(|path| TreeItem::selectable(&items, path))
            .cloned()
            .collect()
    }

    /// Moves the items and, with them, the selection and the expansion, notifies if
    /// asked, and builds the rows on screen again.
    ///
    /// The app moves its data in the notification, and rows from a builder read it, so
    /// the rows are built only after it. If the app replaced the items in it, they are
    /// built already.
    fn apply_move(&self, moved: &TreeMove, notify: bool) {
        let inner = &self.0;
        let focused = self.focused_path().map(|path| moved.new_path(&path));
        moved.apply(&mut inner.items.borrow_mut(), |item| &mut item.children);
        inner.rows.move_items(moved);
        let expanded = moved.new_expanded(&inner.expanded.borrow(), &inner.items.borrow());
        inner.expanded.replace(expanded);
        let selected = moved.new_paths(&inner.selected.borrow());
        inner.selected.replace(selected);
        let anchor = inner
            .anchor
            .borrow()
            .as_ref()
            .map(|path| moved.new_path(path));
        inner.anchor.replace(anchor);
        let generation = inner.rows.generation();
        if notify {
            inner.drag.notify(moved);
        }
        if inner.rows.generation() != generation {
            return;
        }
        self.show_rows(false);
        // 組み立て直しは元の場所へフォーカスを戻すので、動いた項目へ移す。
        let row = focused
            .and_then(|path| self.shown().index_of(&path))
            .and_then(|index| self.native_row(index));
        if let Some(row) = row {
            crate::list::grab_focus_in_place(&row);
        }
    }

    /// The drag source of the row of the item at `path`.
    fn drag_source(&self, path: &[usize]) -> gtk::DragSource {
        let (tree, ended) = (Rc::downgrade(&self.0), Rc::downgrade(&self.0));
        let path = path.to_vec();
        crate::drag::row_source(
            move |_| {
                let inner = tree.upgrade().filter(|inner| inner.drag.can_drag())?;
                let items =
                    TreeDragging::grabbed(&inner.items.borrow(), &inner.selected.borrow(), &path);
                inner.drag.begin(items)
            },
            move || {
                if let Some(inner) = ended.upgrade() {
                    inner.drag.end();
                }
            },
        )
    }

    /// Takes drags over the `GtkListBox`: this tree's own items while it is reorderable,
    /// and the data of other widgets' rows.
    fn watch_drags(&self) {
        let target = crate::drag::row_target();
        let tree = Rc::downgrade(&self.0);
        target.connect_accept(move |_, drop| {
            crate::drag::carries_rows(drop)
                && tree.upgrade().is_some_and(|inner| inner.drag.takes_part())
        });
        let tree = Rc::downgrade(&self.0);
        target.connect_motion(move |target, x, y| match tree.upgrade().map(Tree) {
            Some(tree) if tree.drag_moved(x, y) => crate::drag::action_for(target),
            _ => gdk::DragAction::empty(),
        });
        let tree = Rc::downgrade(&self.0);
        target.connect_leave(move |_| {
            if let Some(inner) = tree.upgrade() {
                Tree(inner).leave_drag();
            }
        });
        let tree = Rc::downgrade(&self.0);
        target.connect_drop(move |_, _, x, y| {
            tree.upgrade()
                .is_some_and(|inner| Tree(inner).drag_dropped(x, y))
        });
        self.0.native.add_controller(target);
    }

    /// The row at `y` of the `GtkListBox`, how far down it that is (0 to 1), and how deep
    /// `x` is indented.
    fn place_at(&self, x: f64, y: f64) -> (Option<usize>, f64, usize) {
        let native = &self.0.native;
        let start = match native.direction() {
            gtk::TextDirection::Rtl => f64::from(native.width()) - x,
            _ => x,
        };
        let level = (start - f64::from(text_start(1) - INDENT)) / f64::from(INDENT);
        let level = level.max(1.0) as usize;
        let window = self.0.window.get();
        let Some(row) = native.row_at_y(y as i32) else {
            // 一覧の上へはみ出たら先頭の行の上端、下の余白なら最後の行より後ろ。
            let above = (y < 0.0 && !window.is_empty()).then_some(window.start);
            return (above, 0.0, level);
        };
        let index = window.start + usize::try_from(row.index()).unwrap_or(0);
        let fraction = row.compute_bounds(native).map_or(0.0, |bounds| {
            (y - f64::from(bounds.y())) / f64::from(bounds.height()).max(1.0)
        });
        (Some(index), fraction, level)
    }

    /// Where a drop at `x`, `y` would land and what it would do.
    fn drop_at(&self, x: f64, y: f64) -> Option<(TreeDropSpot, TreeDropAction)> {
        let (row, fraction, level) = self.place_at(x, y);
        let spots = tree_drop_spots(&self.0.items.borrow(), &self.shown(), row, fraction, level);
        let proposals = self.0.drag.proposals(&self.0.items.borrow(), spots);
        self.0.drag.choose(proposals)
    }

    /// The drag is at `x`, `y` of the `GtkListBox`. Whether it can be dropped there.
    fn drag_moved(&self, x: f64, y: f64) -> bool {
        if !self.0.drag.takes_part() {
            self.leave_drag();
            return false;
        }
        let weak = Rc::downgrade(&self.0);
        self.0
            .edge_scroll
            .update(&self.0.scroller, &self.0.native, (x, y), move |x, y| {
                if let Some(inner) = weak.upgrade() {
                    Tree(inner).drag_moved(x, y);
                }
            });
        self.rest_on(self.branch_at(x, y));
        let drop = self.drop_at(x, y);
        self.show_drop_marker(drop.as_ref().map(|(spot, _)| spot.mark));
        drop.is_some()
    }

    /// The drag is not over the tree any more.
    fn leave_drag(&self) {
        self.0.edge_scroll.stop();
        self.rest_on(None);
        self.show_drop_marker(None);
    }

    /// Drops the drag under way at `x`, `y`. Whether something took it.
    fn drag_dropped(&self, x: f64, y: f64) -> bool {
        self.leave_drag();
        let Some((spot, action)) = self.drop_at(x, y) else {
            // ここでは受けられない場所なら、外側の受け取り手へ回す。
            return crate::drag::drop_above(&self.0.native);
        };
        finish_active_drag();
        match action {
            TreeDropAction::Move(moved) => {
                self.apply_move(&moved, true);
                true
            }
            TreeDropAction::Data(data) => self.0.drag.rows.target.deliver(&data, &spot.position),
        }
    }

    /// The collapsed branch at `x`, `y`.
    fn branch_at(&self, x: f64, y: f64) -> Option<Vec<usize>> {
        let path = self.shown().path(self.place_at(x, y).0?)?.to_vec();
        let branch =
            TreeItem::at(&self.0.items.borrow(), &path).is_some_and(|item| !item.is_leaf());
        (branch && !self.is_expanded(&path)).then_some(path)
    }

    /// Expands `path` once the drag has rested on it long enough.
    fn rest_on(&self, path: Option<Vec<usize>>) {
        if self.0.hover.borrow().as_ref().map(|(path, _)| path) == path.as_ref() {
            return;
        }
        if let Some((_, timer)) = self.0.hover.take() {
            timer.remove();
        }
        let Some(path) = path else {
            return;
        };
        let weak = Rc::downgrade(&self.0);
        let branch = path.clone();
        let timer = glib::timeout_add_local_once(DRAG_EXPAND_DELAY, move || {
            if let Some(inner) = weak.upgrade() {
                // 鳴り終えたタイマーは、もう消せない。
                inner.hover.take();
                Tree(inner).toggle(&branch, true);
            }
        });
        self.0.hover.replace(Some((path, timer)));
    }

    /// Draws where a drop lands: a line between rows, indented as deep as the items will
    /// be, or a frame around the row that receives them.
    fn show_drop_marker(&self, mark: Option<TreeDropMark>) {
        let marker = mark.and_then(|mark| {
            Some(match mark {
                TreeDropMark::Row(row) => {
                    (self.native_row(row)?, crate::drag::DROP_INTO.to_owned())
                }
                TreeDropMark::Line { gap, level } => match self.native_row(gap) {
                    Some(row) => (row, crate::drag::line_class(level, false)),
                    None => (
                        self.native_row(gap.checked_sub(1)?)?,
                        crate::drag::line_class(level, true),
                    ),
                },
            })
        });
        if marker.is_some() {
            crate::drag::install_drop_style(&self.0.native);
        }
        let previous = self.0.drop_marker.replace(marker.clone());
        if previous == marker {
            return;
        }
        if let Some((row, class)) = previous {
            row.remove_css_class(&class);
        }
        if let Some((row, class)) = marker {
            row.add_css_class(&class);
        }
    }

    // --------------------------------------------------------- 操作の受け口

    /// The item whose row holds the keyboard focus (itself, or a control inside it).
    fn focused_path(&self) -> Option<Vec<usize>> {
        let focus = self.0.native.root()?.focus()?;
        self.0
            .built
            .borrow()
            .iter()
            .find(|built| {
                let row: &gtk::Widget = built.row.upcast_ref();
                focus == *row || focus.is_ancestor(row)
            })
            .map(|built| built.path.clone())
    }

    /// The row of [`Tree::focused_path`] among the visible items.
    fn focused_index(&self) -> Option<usize> {
        self.shown().index_of(&self.focused_path()?)
    }

    /// The first row wholly on screen, as far as the window has it.
    fn first_visible_row(&self) -> usize {
        let window = self.0.window.get();
        let height = self.0.row_height.get();
        if height <= 0.0 || window.is_empty() {
            return window.start;
        }
        let top = self.0.scroller.vadjustment().value();
        ((top / height).ceil() as usize).clamp(window.start, window.end - 1)
    }

    /// Runs `f`, which moves the focus to a row that may have just been built.
    ///
    /// Such a row has no position yet, and `GtkViewport` would scroll to where it believes
    /// the focused widget is (`scroll-to-focus`), jumping to the top of the list.
    fn without_scroll_to_focus(&self, f: impl FnOnce()) {
        let viewport = self.0.scroller.child().and_downcast::<gtk::Viewport>();
        if let Some(viewport) = &viewport {
            viewport.set_scroll_to_focus(false);
        }
        f();
        if let Some(viewport) = &viewport {
            viewport.set_scroll_to_focus(true);
        }
    }

    /// Moves the cursor by whole pages, scrolling with it. `false` if `GtkListBox` should
    /// do it, which is when every row is built or no row has the focus.
    ///
    /// `GtkListBox` stops at the last row it has, and with no adjustment to read a page
    /// from, it moves by a fixed 100 px. It is stopped before it starts, so the rows can be
    /// rebuilt here, and then it moves the rest of the way to select as usual.
    fn move_by_pages(&self, pages: i32, extend: bool, modify: bool) -> bool {
        let height = self.0.row_height.get();
        if self.0.window.get().is_complete() || height <= 0.0 {
            return false;
        }
        let Some(from) = self.focused_index() else {
            return false;
        };
        let adjustment = self.0.scroller.vadjustment();
        let page = adjustment.page_size();
        let distance = (page / height).floor().max(1.0) as usize * pages.unsigned_abs() as usize;
        let target = match pages < 0 {
            true => from.saturating_sub(distance),
            false => from.saturating_add(distance).min(self.shown().len() - 1),
        };
        adjustment.set_value(adjustment.value() + page * f64::from(pages));
        self.land_cursor(from, target, extend, modify);
        true
    }

    /// Moves the cursor to the first or last of all the rows for Home and End. `false` if
    /// `GtkListBox` should do it, which is when every row is built or no row has the focus.
    fn move_to_the_end(&self, count: i32, extend: bool, modify: bool) -> bool {
        if self.0.window.get().is_complete() || self.0.row_height.get() <= 0.0 {
            return false;
        }
        let Some(from) = self.focused_index() else {
            return false;
        };
        let target = match count < 0 {
            true => 0,
            false => self.shown().len() - 1,
        };
        self.land_cursor(from, target, extend, modify);
        true
    }

    /// Scrolls to `target`, builds the rows there, and lets `GtkListBox` move the rest of
    /// the way to select as usual.
    fn land_cursor(&self, from: usize, target: usize, extend: bool, modify: bool) {
        // 範囲の起点は、選択を変える前の行。
        if extend && self.0.anchor.borrow().is_none() {
            *self.0.anchor.borrow_mut() = self.shown().path(from).map(<[usize]>::to_vec);
        }
        self.reveal_computed(target);
        self.update_window();

        // 作り直しで元の行が窓から外れると、フォーカスも移っている。
        let Some(from) = self.focused_index() else {
            return;
        };
        let window = self.0.window.get();
        let target = target.clamp(window.start, window.end - 1);
        let count = i32::try_from(target as i64 - from as i64).unwrap_or(0);
        // すでにその行にいると、`GtkListBox` は動いた先が無いとみなして何も選ばない。
        if count == 0 {
            if !extend && !modify {
                let path = self.shown().path(target).map(<[usize]>::to_vec);
                self.change_selection(self.normalize(&Vec::from_iter(path)));
            }
            return;
        }
        self.without_scroll_to_focus(|| {
            self.0
                .native
                .emit_move_cursor(gtk::MovementStep::DisplayLines, count, extend, modify);
        });
    }

    /// Selects every visible item for Ctrl + A, including those not built. Items selected
    /// inside collapsed branches stay selected.
    fn select_every_row(&self) {
        if self.selection_mode().is_multiple() {
            let mut every = self.selection();
            every.extend_from_slice(self.shown().paths());
            self.change_selection(self.normalize(&every));
        }
    }

    /// Changes the selection for an operation of the user's, notifying if it changed.
    /// Expands nothing: the user can only pick visible items.
    fn change_selection(&self, picked: Vec<Vec<usize>>) {
        if picked == self.selection() {
            return;
        }
        *self.0.anchor.borrow_mut() = picked.last().cloned();
        *self.0.selected.borrow_mut() = picked;
        self.show_selection();
        self.notify();
    }

    /// Notifies the first selected item (an empty path for none).
    fn notify(&self) {
        let actual = self.selected().unwrap_or_default();
        self.0.on_select.emit(&actual);
    }

    /// When the selection changes on the GTK side.
    ///
    /// The `GtkListBox` knows only the built rows, so what happens to the items without
    /// one is decided here ([`merge_hidden_paths`]), and a Shift range is made from the
    /// anchor remembered here.
    fn on_native_selection(&self) {
        let multiple = self.selection_mode().is_multiple();
        // `GtkListBox` はカーソルを動かしてから選択を変えるので、フォーカスの行が
        // いま操作された行になる。
        let cursor = self.focused_path();
        let shown = self.shown();
        let range = self
            .0
            .anchor
            .borrow()
            .as_deref()
            .and_then(|anchor| shown.index_of(anchor))
            .zip(cursor.as_deref().and_then(|cursor| shown.index_of(cursor)))
            .filter(|_| multiple && self.0.gesture.get() == SelectionGesture::Extend);
        if let Some((anchor, cursor)) = range {
            let range = shown.slice(anchor.min(cursor)..anchor.max(cursor) + 1);
            *self.0.selected.borrow_mut() = self.normalize(range);
            // `GtkListBox` が広げた範囲は、覚えている行が起点なので合っているとは限らない。
            self.show_selection();
            self.notify();
            return;
        }
        *self.0.anchor.borrow_mut() = cursor;
        let picked: Vec<Vec<usize>> = {
            let built = self.0.built.borrow();
            built
                .iter()
                .filter(|built| built.row.is_selected())
                .map(|built| built.path.clone())
                .collect()
        };
        // 単一選択では、行の無い項目を残すと 2 つ選ばれてしまう。
        let gesture = match multiple {
            true => self.0.gesture.get(),
            false => SelectionGesture::Plain,
        };
        let window = self.0.window.get();
        let previous = self.selection();
        let picked = merge_hidden_paths(
            |path| shown.index_of(path).is_some_and(|i| window.contains(i)),
            &previous,
            picked,
            gesture,
        );
        *self.0.selected.borrow_mut() = self.normalize(&picked);
        self.notify();
    }
}

/// The cell holding an item's widget in a row of a tree, if the row has one.
fn cell_of(row: &gtk::Widget) -> Option<gtk::Box> {
    let row = row.downcast_ref::<gtk::ListBoxRow>()?;
    let cell = row.child()?.last_child()?;
    cell.has_css_class(CELL_CLASS)
        .then_some(cell)?
        .downcast()
        .ok()
}
