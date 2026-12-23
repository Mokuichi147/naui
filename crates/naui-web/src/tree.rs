//! Trees (DOM).
//!
//! Browsers have no standard "tree" control, so it is built following WAI-ARIA's
//! `role="tree"`.
//!
//! | Part | Element |
//! | --- | --- |
//! | The whole | `<ul role="tree" tabindex="0">` |
//! | Item | `<li role="treeitem" aria-expanded aria-selected>` |
//! | Nesting | `aria-level`, `aria-posinset` and `aria-setsize` on the item |
//!
//! The items are siblings rather than nested in `role="group"`s, because **only the rows
//! on screen are in the document**: items inside collapsed branches have no element, and
//! with more than [`ROW_WINDOW_THRESHOLD`](naui_core::ROW_WINDOW_THRESHOLD) visible items
//! neither do those scrolled away. Two spacers carry the height of the latter, as in
//! `List`, and spacers have no place between nested lists. Expansion and selection are
//! remembered here by path, so an item without an element keeps both.
//!
//! The frame and selection colors use the browser's system colors (`Field` /
//! `SelectedItem` / `Highlight` / `GrayText`) as is; naui decides no colors.
//!
//! Items made from widgets ([`TreeRow`]) are put in cells the same way as `List`
//! rows ([`crate::handover`]): the tree takes each widget when it is handed over, and a
//! new cell puts it in itself only if it is in an earlier cell of this tree or in no
//! parent.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use naui_core::{
    finish_active_drag, keeps_row_window, list_row_window, tree_drop_spots, DragData, Result,
    RowWindow, SelectionMode, TreeDragging, TreeDropAction, TreeDropMark, TreeDropSpot, TreeItem,
    TreeMove, TreePosition, TreeRowSource, VisibleItems, DRAG_EXPAND_DELAY, ROW_WINDOW_OVERSCAN,
};
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{
    Document, DragEvent, Element, Event, HtmlElement, KeyboardEvent, MouseEvent, ResizeObserver,
};

use crate::file_drop::{carries_rows, fill_row_drag, take_row_drag};
use crate::handover::Owner;
use crate::list::{
    control_was_targeted, reveal_range, reveal_within, set_spacer_height, spacer_item,
};
use crate::widgets::{create, impl_widget, Listener, Widget};
use crate::SharedSlot;

/// The indentation per level (px).
const INDENT: f64 = 16.0;

/// The attribute on the cell that holds an item's widget.
const CONTENT_CELL: &str = "data-naui-tree-cell";

/// The widgets of items made from [`TreeRow`]s, by path.
type Contents = HashMap<Vec<usize>, Rc<dyn Widget>>;

/// One item to put in a tree, with a widget as its content.
///
/// [`TreeItem`] is a convenience API for trees that need only strings. To combine
/// icons, several labels, check boxes, buttons and so on, build the content with
/// `Grid` / `Stack` and wrap it in this type.
///
/// ```no_run
/// # use naui_web::{TreeRow, Widget};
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

/// Whether a key event comes from inside an item's widget (a control in it has the
/// focus). Such keys belong to the control, not to the tree.
fn from_content(root: &HtmlElement, event: &Event) -> bool {
    let Some(target) = event.target().and_then(|t| t.dyn_into::<Element>().ok()) else {
        return false;
    };
    let Ok(Some(cell)) = target.closest(&format!("[{CONTENT_CELL}]")) else {
        return false;
    };
    root.contains(Some(cell.as_ref()))
}

thread_local! {
    /// A per-tree running number for referring to items from
    /// `aria-activedescendant`.
    static NEXT_ID: Cell<u32> = const { Cell::new(0) };
}

fn next_tree_id() -> u32 {
    NEXT_ID.with(|n| {
        let id = n.get();
        n.set(id + 1);
        id
    })
}

fn style(element: &HtmlElement, property: &str, value: &str) {
    let _ = element.style().set_property(property, value);
}

/// The closure notified with the path of the selected item.
type SelectionFn = dyn FnMut(&[usize]);

/// The handler notified when the selection changes. Called with the path of the
/// selected item (an empty path when the selection is cleared).
#[derive(Clone, Default)]
struct SelectionHandler(SharedSlot<SelectionFn>);

impl SelectionHandler {
    fn set(&self, f: impl FnMut(&[usize]) + 'static) {
        *self.0.borrow_mut() = Some(Box::new(f));
    }

    /// The closure is taken out only for the duration of the call, so operating on the
    /// tree from inside the notification does not double-borrow.
    fn emit(&self, path: &[usize]) {
        let Some(mut f) = self.0.borrow_mut().take() else {
            return;
        };
        f(path);
        let mut slot = self.0.borrow_mut();
        if slot.is_none() {
            *slot = Some(f);
        }
    }
}

/// The closure notified with the path and the new expansion state.
type ExpandFn = dyn FnMut(&[usize], bool);

/// The handler notified when expansion changes.
#[derive(Clone, Default)]
struct ExpandHandler(SharedSlot<ExpandFn>);

impl ExpandHandler {
    fn set(&self, f: impl FnMut(&[usize], bool) + 'static) {
        *self.0.borrow_mut() = Some(Box::new(f));
    }

    fn emit(&self, path: &[usize], expanded: bool) {
        let Some(mut f) = self.0.borrow_mut().take() else {
            return;
        };
        f(path, expanded);
        let mut slot = self.0.borrow_mut();
        if slot.is_none() {
            *slot = Some(f);
        }
    }
}

/// The row of one item, in the document.
struct Node {
    path: Vec<usize>,
    /// The `role="treeitem"`. The expansion and selection states are put on it.
    item: HtmlElement,
    /// One row holding the text and the expander mark. Clicking it selects.
    row: HtmlElement,
    /// The expander mark. `None` for leaves.
    twisty: Option<HtmlElement>,
    /// The widget shown in the row. A built one lives as long as its row.
    _content: Option<Rc<dyn Widget>>,
    _listeners: Vec<Listener>,
}

/// The type of callbacks passed to a `ResizeObserver`.
type JsCallback = Closure<dyn FnMut(JsValue)>;

struct TreeInner {
    /// The `role="tree"` visible from outside. This element stays the same even when
    /// the items are rebuilt.
    root: HtmlElement,
    document: Document,
    id: u32,
    items: RefCell<Vec<TreeItem>>,
    /// Where the content of the rows comes from: the items' text or widgets.
    rows: TreeRowSource<Rc<dyn Widget>>,
    /// Marks the cells and widgets of the items as this tree's (see
    /// [`crate::handover`]).
    owner: Owner,
    /// The items whose ancestors are all expanded, that is, those that have a row.
    shown: RefCell<Rc<VisibleItems>>,
    /// The range of `shown` that is built. With many rows, only those around the screen.
    window: Cell<RowWindow>,
    /// The built rows, in order.
    nodes: RefCell<Vec<Node>>,
    /// Whether rows are being built right now. Prevents nested rebuilds.
    rebuilding: Cell<bool>,
    /// Fill in for the rows before and after the built ones.
    top_spacer: HtmlElement,
    bottom_spacer: HtmlElement,
    /// The height of one row (px), measured from the built rows.
    row_height: Cell<f64>,
    /// Whether `row_height` is from rows that are gone, so the next measurement replaces
    /// it instead of only growing it.
    row_height_stale: Cell<bool>,
    /// The item to scroll to once the tree can (it was hidden, or not measured).
    pending_reveal: RefCell<Option<Vec<usize>>>,
    /// Moves the window when the tree gets its size or it changes.
    resize_observer: RefCell<Option<ResizeObserver>>,
    resize_callback: RefCell<Option<JsCallback>>,
    /// The items remembered as expanded. Those inside collapsed branches remain too.
    expanded: RefCell<HashSet<Vec<usize>>>,
    /// The selected items, normalized ([`SelectionMode::normalize_paths`]). Those
    /// inside collapsed branches remain too.
    selected: RefCell<Vec<Vec<usize>>>,
    mode: Cell<SelectionMode>,
    /// The item the keyboard is pointing at now.
    active: RefCell<Option<Vec<usize>>>,
    /// The anchor of a Shift range selection.
    anchor: RefCell<Option<Vec<usize>>>,
    handler: SelectionHandler,
    expand: ExpandHandler,
    /// The subscriptions to the whole tree (keys and scrolling).
    _listeners: RefCell<Vec<Listener>>,
    /// `on_file_drop`.
    file_drop: crate::file_drop::FileDrop,
    drag: TreeDragging,
    /// The line or frame showing where a drop would land, while it is over the tree.
    drop_marker: RefCell<Option<HtmlElement>>,
    /// The collapsed branch the drag rests on, until it expands.
    hover: RefCell<Option<Hover>>,
}

/// What the tree does with one kind of drag event.
type DragHandler = fn(&Tree, &DragEvent);

/// A collapsed branch that expands when the drag stays on it.
struct Hover {
    path: Vec<usize>,
    timeout: i32,
    _callback: Closure<dyn FnMut()>,
}

impl Drop for Hover {
    fn drop(&mut self) {
        // 時間切れより先に捨てると、解放した `Closure` を呼んでしまう。
        if let Some(window) = web_sys::window() {
            window.clear_timeout_with_handle(self.timeout);
        }
    }
}

impl Drop for TreeInner {
    fn drop(&mut self) {
        // 捨てたあとに通知が届くと、解放した `Closure` を呼んでしまう。
        if let Some(observer) = self.resize_observer.borrow_mut().take() {
            observer.disconnect();
        }
    }
}

/// A list whose nested items can be expanded and collapsed (`role="tree"`).
///
/// Items are referred to by the sequence of child indices from the root (a path).
/// `[0, 2]` is "the third child of the first root", and an empty path means "no
/// selection".
///
/// Its height is not determined by its contents, so set it with `set_sizing`.
#[derive(Clone)]
pub struct Tree(Rc<TreeInner>);
impl_widget!(Tree, root, after_sizing: |tree: &Tree| tree.update_window());

impl Tree {
    pub(crate) fn new(doc: &Document) -> Result<Self> {
        let root: HtmlElement = create(doc, "ul")?.unchecked_into();
        let _ = root.set_attribute("role", "tree");
        // キーボードで入れるようにする。中の項目は `aria-activedescendant` で指す。
        let _ = root.set_attribute("tabindex", "0");
        style(&root, "list-style", "none");
        style(&root, "margin", "0");
        style(&root, "padding", "0");
        style(&root, "overflow", "auto");
        // 項目の `offsetTop` がこの要素を基準になるようにする。
        style(&root, "position", "relative");
        // 窓を動かすと、残る行の上で詰め物と行が入れ替わる。スクロール位置は詰め物の
        // 高さから求めているので、ブラウザに補正させない (`List` と同じ)。
        style(&root, "overflow-anchor", "none");
        // 枠と地の色は、ブラウザが入力欄に使うシステム色に任せる。
        // 線は `GrayText` にする。Safari (WebKit) の `ButtonBorder` は明暗
        // どちらの配色でも白に解決されるため、明るい配色では枠が消え、
        // 暗い配色では白く出すぎる (`SplitView` の仕切りや `Table` と同じ判断)。
        style(&root, "border", "1px solid");
        style(&root, "border-color", "GrayText");
        style(&root, "background-color", "Field");
        style(&root, "color", "FieldText");

        let top_spacer = spacer_item(doc)?;
        let bottom_spacer = spacer_item(doc)?;
        let _ = root.append_child(&top_spacer);
        let _ = root.append_child(&bottom_spacer);

        let this = Self(Rc::new(TreeInner {
            root,
            document: doc.clone(),
            id: next_tree_id(),
            items: RefCell::new(Vec::new()),
            rows: TreeRowSource::default(),
            owner: Owner::new(),
            shown: RefCell::default(),
            window: Cell::new(RowWindow::default()),
            nodes: RefCell::new(Vec::new()),
            rebuilding: Cell::new(false),
            top_spacer,
            bottom_spacer,
            row_height: Cell::new(0.0),
            row_height_stale: Cell::new(false),
            pending_reveal: RefCell::new(None),
            resize_observer: RefCell::new(None),
            resize_callback: RefCell::new(None),
            expanded: RefCell::new(HashSet::new()),
            selected: RefCell::new(Vec::new()),
            mode: Cell::new(SelectionMode::Single),
            active: RefCell::new(None),
            anchor: RefCell::new(None),
            handler: SelectionHandler::default(),
            expand: ExpandHandler::default(),
            _listeners: RefCell::new(Vec::new()),
            file_drop: Default::default(),
            drag: TreeDragging::default(),
            drop_marker: RefCell::new(None),
            hover: RefCell::new(None),
        }));

        let keys = Listener::attach_event(this.0.root.as_ref(), "keydown", {
            let weak = Rc::downgrade(&this.0);
            move |event| {
                let Some(inner) = weak.upgrade() else {
                    return;
                };
                // 項目の中のコントロールが受けたキーは、そのコントロールのもの。
                // ツリーの操作として横取りすると、チェックボックスの Space や
                // 入力欄の矢印キーが動かなくなる (`List` と同じ)。
                if from_content(&inner.root, &event) {
                    return;
                }
                if let Some(key) = event.dyn_ref::<KeyboardEvent>() {
                    if Tree(inner).on_key(key) {
                        event.prevent_default();
                    }
                }
            }
        })?;
        // 行が多いときは、スクロールに合わせて組み立てる範囲を動かす。
        let scroll = Listener::attach(this.0.root.as_ref(), "scroll", {
            let weak = Rc::downgrade(&this.0);
            move || {
                if let Some(inner) = weak.upgrade() {
                    Tree(inner).update_window();
                }
            }
        })?;
        let mut listeners = vec![keys, scroll];
        this.listen_drag_events(&mut listeners)?;
        *this.0._listeners.borrow_mut() = listeners;
        this.observe_size()?;
        Ok(this)
    }

    /// Moves the window when the tree gets its size (it has none until it is placed in
    /// the document) or its size changes.
    fn observe_size(&self) -> Result<()> {
        let weak = Rc::downgrade(&self.0);
        let callback = Closure::<dyn FnMut(JsValue)>::new(move |_entries: JsValue| {
            if let Some(inner) = weak.upgrade() {
                Tree(inner).update_window();
            }
        });
        let observer = ResizeObserver::new(callback.as_ref().unchecked_ref())
            .map_err(|e| crate::to_error("create the ResizeObserver", e))?;
        observer.observe(self.0.root.as_ref());
        *self.0.resize_observer.borrow_mut() = Some(observer);
        *self.0.resize_callback.borrow_mut() = Some(callback);
        Ok(())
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
    /// Expansion returns to what [`TreeRow::expanded`] says. Each widget is taken from
    /// wherever it is now; if the app moves it elsewhere afterwards, its row stays
    /// empty, as for `List` rows.
    pub fn set_rows(&self, rows: &[TreeRow]) {
        let mut contents = Contents::new();
        TreeRow::collect(rows, &mut Vec::new(), &mut contents);
        for content in contents.values() {
            self.0.owner.claim(&content.native_element());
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
    /// # use naui_web::{Tree, TreeRow, Ui};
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

    /// Replaces the items and shows them anew. Where their content comes from has been
    /// set already.
    fn load(&self, items: &[TreeItem]) {
        *self.0.items.borrow_mut() = items.to_vec();
        self.0.selected.borrow_mut().clear();
        *self.0.active.borrow_mut() = None;
        *self.0.anchor.borrow_mut() = None;
        *self.0.pending_reveal.borrow_mut() = None;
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
        match mode.is_multiple() {
            true => {
                let _ = self.0.root.set_attribute("aria-multiselectable", "true");
            }
            false => {
                let _ = self.0.root.remove_attribute("aria-multiselectable");
            }
        }
        self.0.selected.borrow_mut().clear();
        *self.0.anchor.borrow_mut() = None;
        self.paint();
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
        self.reveal_path(path);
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
        // ブラウザはプログラムからの変更でイベントを出さないため、
        // ここで 1 回だけ通知する。
        self.notify();
    }

    /// Called with the path of the first selected item when the selection changes.
    ///
    /// When the selection is cleared, it is called with an empty path.
    pub fn on_select(&self, f: impl FnMut(&[usize]) + 'static) {
        self.0.handler.set(f);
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
        self.0.expand.set(f);
    }

    /// Lets the user move the items by dragging them within this tree: to another place
    /// among their siblings, or into another branch. Off by default.
    ///
    /// This is HTML drag and drop: the rows become `draggable`, and the user drags an
    /// item, or the selection when the item pressed is selected. Near the edge of a row
    /// the items land beside it, where a line in the system's highlight color is drawn,
    /// and in the middle **into** it, after its last child, where the row is framed. A
    /// collapsed branch expands while the drag rests on it ([`Tree::on_expand`] is
    /// called). Items cannot be dropped into themselves, and those that cannot be
    /// selected cannot be dragged. naui moves the items when they are dropped
    /// ([`Tree::on_reorder`]).
    ///
    /// A leaf takes items too and becomes a branch, since an empty folder is a leaf as
    /// well. Say which items take others with [`Tree::set_reorder_filter`].
    pub fn set_reorderable(&self, reorderable: bool) {
        self.0.drag.set_reorderable(reorderable);
        self.mark_draggable();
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
    /// selected cannot be dragged. Widgets of this page receive the data with
    /// `List::on_row_drop`, [`Tree::on_item_drop`] and `on_drop`; other pages and
    /// applications get [`DragData::text`]. **The browser has no way to hand out files
    /// by path, so [`DragData::files`] reaches only this page.** A tree that is also
    /// reorderable moves the items by itself when they are dropped on it.
    pub fn set_item_drag(&self, f: impl FnMut(&[Vec<usize>]) -> Option<DragData> + 'static) {
        self.0.drag.rows.set_source(f);
        self.mark_draggable();
    }

    /// Lets data dragged from a `List` or `Tree` of this page be dropped on the items.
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

    /// The inner `role="tree"` element. Public as a backend-specific escape hatch.
    pub fn native_tree(&self) -> HtmlElement {
        self.0.root.clone()
    }

    // ------------------------------------------------------------ 組み立て

    /// Works out which items have a row now, and builds those on screen. With `keep`, the
    /// rows already built stay as they are, so a control inside one keeps the focus.
    fn show_rows(&self, keep: bool) {
        // 組み立ての途中で (アプリの関数の中から) 呼ばれたら、組み立てている側が
        // はじめからやり直す。
        if self.0.rebuilding.get() {
            self.0.rows.invalidate();
            return;
        }
        let top = self.0.root.scroll_top();
        self.collect_shown();
        self.build_window(keep);
        self.settle_row_height();
        if self.0.root.scroll_top() != top {
            self.0.root.set_scroll_top(top);
        }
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

    /// Builds the current window.
    fn build_window(&self, keep: bool) {
        if self.0.rebuilding.replace(true) {
            return;
        }
        self.0.rows.build_until_settled(|again| {
            if again {
                self.collect_shown();
            }
            let _ = self.build_window_once(keep && !again);
        });
        self.0.rebuilding.set(false);
        self.write_spacers();
        self.paint();
        self.sync_active_descendant();
    }

    fn build_window_once(&self, keep: bool) -> Result<()> {
        let generation = self.0.rows.generation();
        let shown = self.shown();
        let wanted = shown.slice(self.0.window.get().indices());
        let focused = self.0.document.active_element();
        let mut lost_focus = false;
        let mut kept = Vec::new();
        for node in self.0.nodes.take() {
            if keep && wanted.binary_search(&node.path).is_ok() {
                kept.push(node);
            } else {
                lost_focus |= node
                    .item
                    .contains(focused.as_ref().map(|focused| focused.as_ref()));
                node.item.remove();
            }
        }
        // 残した行も並べる行も木の順なので、順に突き合わせて間へ入れていく。
        let mut nodes = Vec::with_capacity(wanted.len());
        let mut kept = kept.into_iter().peekable();
        let mut outcome = Ok(());
        for path in wanted {
            if let Some(node) = kept.next_if(|node| &node.path == path) {
                nodes.push(node);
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
                    self.0.owner.claim(&content.native_element());
                }
            }
            match self.build_item(path, content) {
                Ok(node) => {
                    let next = kept.peek().map_or(&self.0.bottom_spacer, |node| &node.item);
                    let _ = self.0.root.insert_before(&node.item, Some(next.as_ref()));
                    nodes.push(node);
                }
                Err(error) => {
                    outcome = Err(error);
                    break;
                }
            }
        }
        nodes.extend(kept);
        *self.0.nodes.borrow_mut() = nodes;
        // 行といっしょにフォーカスが消えると、キーがどこにも届かなくなる。
        if lost_focus {
            let _ = self.0.root.focus();
        }
        outcome
    }

    /// The items that have a row now.
    fn shown(&self) -> Rc<VisibleItems> {
        self.0.shown.borrow().clone()
    }

    /// Writes the height of the rows outside the window into the spacers.
    fn write_spacers(&self) {
        let window = self.0.window.get();
        let height = self.0.row_height.get();
        set_spacer_height(&self.0.top_spacer, window.leading(height));
        set_spacer_height(&self.0.bottom_spacer, window.trailing(height));
    }

    /// Computes the range of rows to build from the current scroll position.
    fn compute_window(&self, overscan: usize) -> RowWindow {
        let root = &self.0.root;
        let limited = crate::layout::height_is_limited(root);
        // `Auto` の高さで知りたいのは、大きさが決まる場所にあるかどうか。空の木は内側の
        // 高さが 0 なので、線まで含めた高さに聞く (`List` と同じ)。
        let viewport = match limited {
            true => root.client_height(),
            false => root.offset_height(),
        };
        list_row_window(
            limited,
            self.0.shown.borrow().len(),
            f64::from(root.scroll_top()),
            f64::from(viewport),
            self.0.row_height.get(),
            overscan,
        )
    }

    /// Moves the built range along with scrolling and resizing, building only the rows
    /// that were not there. The window is reused until half of the extra rows
    /// ([`ROW_WINDOW_OVERSCAN`]) have been scrolled through.
    fn update_window(&self) {
        // 隠れている間は位置も大きさも読めないので、組み立てた行をそのまま残す。
        if self.0.rebuilding.get() || self.0.root.offset_height() <= 0 {
            return;
        }
        // 文書に載る前に組み立てた行は、ここで初めて測れる。
        if self.0.row_height.get() <= 0.0 || self.0.row_height_stale.get() {
            self.settle_row_height();
        }
        let pending = self.0.pending_reveal.borrow_mut().take();
        if let Some(path) = pending {
            self.reveal_path(&path);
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
        let nodes = self.0.nodes.borrow();
        let tallest = nodes
            .iter()
            .map(|node| node.row.get_bounding_client_rect().height())
            .fold(0.0, f64::max);
        // 文書に載る前は 0 が返る。古い高さを捨てず、測れるようになるのを待つ。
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
            true => String::new(),
            false => format!("{measured}px"),
        };
        for node in nodes.iter() {
            style(&node.row, "min-height", &height);
        }
        drop(nodes);
        self.0.row_height.set(measured);
        self.write_spacers();
        (previous - measured).abs() >= 0.5
    }

    /// Creates the elements for one item.
    fn build_item(&self, path: &[usize], content: Option<Rc<dyn Widget>>) -> Result<Node> {
        let doc = &self.0.document;
        let items = self.0.items.borrow();
        let blank = TreeItem::default();
        let item = TreeItem::at(&items, path).unwrap_or(&blank);
        let (index, parent) = path.split_last().unwrap_or((&0, &[]));
        let siblings = match parent.is_empty() {
            true => items.len(),
            false => TreeItem::at(&items, parent).map_or(0, |parent| parent.children.len()),
        };
        let element: HtmlElement = create(doc, "li")?.unchecked_into();
        let _ = element.set_attribute("role", "treeitem");
        let _ = element.set_attribute("id", &self.item_id(path));
        let _ = element.set_attribute("aria-selected", "false");
        // 項目は入れ子にせず並べるので、深さと兄弟の中の位置は属性で伝える。
        let _ = element.set_attribute("aria-level", &path.len().to_string());
        let _ = element.set_attribute("aria-posinset", &(index + 1).to_string());
        let _ = element.set_attribute("aria-setsize", &siblings.to_string());
        style(&element, "list-style", "none");

        let row: HtmlElement = create(doc, "div")?.unchecked_into();
        style(&row, "display", "flex");
        style(&row, "align-items", "center");
        style(&row, "gap", "4px");
        style(&row, "padding", "2px 4px");
        // 行の高さをそろえるときの指定に、余白も含める。
        style(&row, "box-sizing", "border-box");
        // 深さは字下げで表す。`<ul>` の入れ子ではなく余白で付けるのは、
        // 選択の帯を行いっぱいに出すため。
        style(
            &row,
            "padding-inline-start",
            &format!("{}px", 4.0 + INDENT * (path.len().saturating_sub(1)) as f64),
        );

        let selectable = TreeItem::selectable(&items, path);
        if selectable && self.0.drag.can_drag() {
            row.set_draggable(true);
        }
        let twisty = match item.is_leaf() {
            true => {
                // 葉でも文字の左端をそろえるため、印と同じ幅を空ける。
                let spacer: HtmlElement = create(doc, "span")?.unchecked_into();
                style(&spacer, "width", "12px");
                style(&spacer, "flex", "none");
                let _ = row.append_child(&spacer);
                None
            }
            false => {
                let twisty: HtmlElement = create(doc, "span")?.unchecked_into();
                // 印そのものは飾りで、開閉の状態は `aria-expanded` が伝える。
                let _ = twisty.set_attribute("aria-hidden", "true");
                style(&twisty, "width", "12px");
                style(&twisty, "flex", "none");
                style(&twisty, "cursor", "pointer");
                style(&twisty, "user-select", "none");
                style(&twisty, "text-align", "center");
                let _ = row.append_child(&twisty);
                Some(twisty)
            }
        };

        // 中身はウィジェットか文字のどちらか。ウィジェットは印付きのセルに包み、
        // 並べ方の指定はセルへ書く (移っていった先にツリーの指定を残さない)。
        let cell = match self.0.rows.holds_widgets() {
            true => {
                let cell: HtmlElement = create(doc, "div")?.unchecked_into();
                let _ = cell.set_attribute(CONTENT_CELL, "");
                style(&cell, "flex", "1 1 auto");
                style(&cell, "min-width", "0");
                style(&cell, "padding-block", "2px");
                // 外さずにほかへ移った中身は、移った先に残して空の行にする。
                self.0.owner.mark_cell(&cell);
                if let Some(content) = content.as_ref().map(|content| content.native_element()) {
                    if self.0.owner.may_take(&content) {
                        let _ = cell.append_child(&content);
                    }
                }
                let _ = row.append_child(&cell);
                Some(cell)
            }
            false => {
                let text: HtmlElement = create(doc, "span")?.unchecked_into();
                // `<option>` に合わせて 1 行に収める (2 行にすると行の高さがそろわない)。
                let label = match &item.detail {
                    Some(detail) => format!("{} — {detail}", item.label),
                    None => item.label.clone(),
                };
                text.set_text_content(Some(&label));
                style(&text, "white-space", "nowrap");
                let _ = row.append_child(&text);
                if !selectable {
                    let _ = element.set_attribute("aria-disabled", "true");
                    // 無効な文字にブラウザが使うシステム色。
                    style(&text, "color", "GrayText");
                }
                None
            }
        };
        let _ = element.append_child(&row);

        // 行を押すと選ぶ。印を押すと開閉する (選択は動かさない)。
        // ウィジェットの項目は、選べなくても中のコントロールは動くので淡くしない。
        // そのため行の購読も付け、中のコントロールの操作と行の操作をここで分ける。
        let mut listeners = Vec::new();
        if selectable || cell.is_some() {
            listeners.push(Listener::attach_event(row.as_ref(), "click", {
                let weak = Rc::downgrade(&self.0);
                let path = path.to_vec();
                let cell_for_click = cell.clone();
                move |event| {
                    let Some(inner) = weak.upgrade() else {
                        return;
                    };
                    // Button や input 自身の操作はそのまま通し、選びも開閉もしない。
                    if let Some(cell) = cell_for_click.as_ref() {
                        if control_was_targeted(cell, &event) {
                            return;
                        }
                    }
                    // クリックの続きを矢印キーで行えるように、ツリーへフォーカスを
                    // 移す (行内のコントロールを押したときは、そこから奪わない)。
                    let _ = inner.root.focus();
                    if !selectable {
                        return;
                    }
                    // ⌘ / Ctrl は 1 つずつ足し引きし、Shift は起点からの範囲を選ぶ
                    // (`List` と同じ)。
                    let mouse = event.dyn_ref::<MouseEvent>();
                    let toggle = mouse.is_some_and(|e| e.meta_key() || e.ctrl_key());
                    let extend = mouse.is_some_and(|e| e.shift_key());
                    Tree(inner).on_row_clicked(&path, toggle, extend);
                }
            })?);
        }
        if let Some(twisty) = twisty.as_ref() {
            listeners.push(Listener::attach_event(twisty.as_ref(), "click", {
                let weak = Rc::downgrade(&self.0);
                let path = path.to_vec();
                move |event| {
                    // 行の選択まで届かせない。
                    event.stop_propagation();
                    if let Some(inner) = weak.upgrade() {
                        let tree = Tree(inner);
                        let expanded = tree.is_expanded(&path);
                        tree.toggle(&path, !expanded);
                    }
                }
            })?);
        }

        Ok(Node {
            path: path.to_vec(),
            item: element,
            row,
            twisty,
            _content: content,
            _listeners: listeners,
        })
    }

    fn item_id(&self, path: &[usize]) -> String {
        let path: Vec<String> = path.iter().map(|i| i.to_string()).collect();
        format!("naui-tree-{}-item-{}", self.0.id, path.join("-"))
    }

    // --------------------------------------------------------- 状態の反映

    /// Redraws the expansion and selection of the built rows according to the current
    /// state. Rows built later are drawn the same way.
    fn paint(&self) {
        let expanded = self.0.expanded.borrow();
        let selected: HashSet<Vec<usize>> = self.0.selected.borrow().iter().cloned().collect();
        for node in self.0.nodes.borrow().iter() {
            let open = expanded.contains(&node.path);
            if let Some(twisty) = &node.twisty {
                // 閉じた印は子のある向き (行の終わり側) を指す。
                twisty.set_text_content(Some(match (open, crate::is_rtl()) {
                    (true, _) => "▾",
                    (false, true) => "◂",
                    (false, false) => "▸",
                }));
                let _ = node
                    .item
                    .set_attribute("aria-expanded", if open { "true" } else { "false" });
            }

            let picked = selected.contains(&node.path);
            let _ = node
                .item
                .set_attribute("aria-selected", if picked { "true" } else { "false" });
            if picked {
                // 選択の色はブラウザのシステム色をそのまま使う。
                // 新しい名前に対応していれば、後の指定が勝つ。
                style(&node.row, "background-color", "Highlight");
                style(&node.row, "background-color", "SelectedItem");
                style(&node.row, "color", "HighlightText");
                style(&node.row, "color", "SelectedItemText");
            } else {
                style(&node.row, "background-color", "");
                style(&node.row, "color", "");
            }
        }
    }

    /// Remembers the selection from code and redraws (no notification).
    ///
    /// The branches holding the selected items are expanded, and the keyboard and
    /// Shift ranges carry on from the last of them.
    fn write_selection(&self, paths: &[Vec<usize>]) {
        let picked = self
            .0
            .mode
            .get()
            .normalize_paths(&self.0.items.borrow(), paths);
        let mut opened = false;
        for path in &picked {
            // 見えていないと選んだことが分からないので、祖先を開く。
            // 葉には開閉が無いので、開くのは親から上だけ。
            opened |= self.mark_expanded(&path[..path.len().saturating_sub(1)], true);
        }
        if let Some(last) = picked.last() {
            *self.0.active.borrow_mut() = Some(last.clone());
            *self.0.anchor.borrow_mut() = Some(last.clone());
        }
        *self.0.selected.borrow_mut() = picked;
        match opened {
            true => self.show_rows(true),
            false => self.paint(),
        }
        self.reveal_active();
    }

    /// Settles the selection made by a user's action, redraws and notifies.
    ///
    /// Unlike [`Tree::write_selection`] it expands nothing: the user can only pick
    /// visible items, and hidden ones kept by ⌘ / Ctrl stay hidden.
    fn commit(&self, paths: &[Vec<usize>]) {
        let picked = self
            .0
            .mode
            .get()
            .normalize_paths(&self.0.items.borrow(), paths);
        *self.0.selected.borrow_mut() = picked;
        self.paint();
        self.reveal_active();
        self.notify();
    }

    /// Notifies the first selected item (an empty path for none).
    fn notify(&self) {
        let actual = self.selected().unwrap_or_default();
        self.0.handler.emit(&actual);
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
            self.0.expand.emit(path, expanded);
        }
    }

    /// Expands or collapses every branch at once (no notification).
    fn set_all(&self, expanded: bool) {
        let mut set = self.0.expanded.borrow_mut();
        set.clear();
        if expanded {
            TreeItem::walk(&self.0.items.borrow(), |path, item| {
                if !item.is_leaf() {
                    set.insert(path.to_vec());
                }
            });
        }
        drop(set);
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

    /// Makes the built rows `draggable` or not. Rows built later are made so from the
    /// start.
    fn mark_draggable(&self) {
        let items = self.0.items.borrow();
        let can_drag = self.0.drag.can_drag();
        for node in self.0.nodes.borrow().iter() {
            match can_drag && TreeItem::selectable(&items, &node.path) {
                true => node.row.set_draggable(true),
                false => {
                    let _ = node.row.remove_attribute("draggable");
                }
            }
        }
    }

    /// Moves the items and, with them, the selection and the expansion, notifies if
    /// asked, and builds the rows on screen again.
    ///
    /// The app moves its data in the notification, and rows from a builder read it, so
    /// the rows are built only after it. If the app replaced the items in it, they are
    /// built already.
    fn apply_move(&self, moved: &TreeMove, notify: bool) {
        let inner = &self.0;
        moved.apply(&mut inner.items.borrow_mut(), |item| &mut item.children);
        inner.rows.move_items(moved);
        let expanded = moved.new_expanded(&inner.expanded.borrow(), &inner.items.borrow());
        inner.expanded.replace(expanded);
        let selected = moved.new_paths(&inner.selected.borrow());
        inner.selected.replace(selected);
        for path in [&inner.active, &inner.anchor, &inner.pending_reveal] {
            let new = path.borrow().as_ref().map(|path| moved.new_path(path));
            path.replace(new);
        }
        let generation = inner.rows.generation();
        if notify {
            inner.drag.notify(moved);
        }
        if inner.rows.generation() == generation {
            self.show_rows(false);
        }
    }

    /// Receives drags on the tree: `dragstart` from a row, `dragover` and `drop`
    /// anywhere over it, `dragleave` and `dragend` to clear up.
    fn listen_drag_events(&self, listeners: &mut Vec<Listener>) -> Result<()> {
        let handlers: [(&'static str, DragHandler); 5] = [
            ("dragstart", Tree::on_drag_start),
            ("dragover", Tree::on_drag_over),
            ("drop", Tree::on_dropped),
            ("dragleave", |tree, event| {
                // 中の要素から要素へ移るときにも来るので、外へ出たときだけ消す。
                let inside = event
                    .related_target()
                    .and_then(|node| node.dyn_into::<web_sys::Node>().ok())
                    .is_some_and(|node| tree.0.root.contains(Some(&node)));
                if !inside {
                    tree.leave_drag();
                }
            }),
            ("dragend", |tree, _| {
                tree.leave_drag();
                tree.0.drag.end();
            }),
        ];
        for (name, handler) in handlers {
            let weak = Rc::downgrade(&self.0);
            listeners.push(Listener::attach_event(
                self.0.root.as_ref(),
                name,
                move |event| {
                    if let (Some(inner), Some(event)) =
                        (weak.upgrade(), event.dyn_ref::<DragEvent>())
                    {
                        handler(&Tree(inner), event);
                    }
                },
            )?);
        }
        Ok(())
    }

    fn on_drag_start(&self, event: &DragEvent) {
        let Some(target) = event
            .target()
            .and_then(|target| target.dyn_into::<web_sys::Node>().ok())
        else {
            return;
        };
        let grabbed = self
            .0
            .nodes
            .borrow()
            .iter()
            .find(|node| node.row.contains(Some(&target)))
            .map(|node| (node.path.clone(), node.row.clone()));
        let Some((path, row)) = grabbed.filter(|_| self.0.drag.can_drag()) else {
            return;
        };
        // 行の中のコントロール (入力欄の文字など) から始まったドラッグは、そのもの。
        if control_was_targeted(&row, event) {
            return;
        }
        let Some(transfer) = event.data_transfer() else {
            return;
        };
        let items = TreeDragging::grabbed(&self.0.items.borrow(), &self.0.selected.borrow(), &path);
        match self.0.drag.begin(items) {
            Some(data) => fill_row_drag(&transfer, self.0.id, data.as_ref()),
            // この項目は運べない。
            None => event.prevent_default(),
        }
    }

    /// Where a drop at the event's place would land and what it would do. `None` if it
    /// cannot be dropped there.
    fn drop_at(&self, event: &DragEvent) -> Option<(TreeDropSpot, TreeDropAction)> {
        if event.default_prevented() || !carries_rows(event) {
            return None;
        }
        let spots = {
            let (row, fraction, level) = self.place_of(event);
            tree_drop_spots(
                &self.0.items.borrow(),
                &self.0.shown.borrow(),
                row,
                fraction,
                level,
            )
        };
        let proposals = self.0.drag.proposals(&self.0.items.borrow(), spots);
        self.0.drag.choose(proposals)
    }

    /// The row under the pointer, how far down it the pointer is (0 to 1), and how deep
    /// it is indented.
    fn place_of(&self, event: &DragEvent) -> (Option<usize>, f64, usize) {
        let root = self.0.root.get_bounding_client_rect();
        let x = f64::from(event.client_x());
        let start = match crate::is_rtl() {
            true => root.right() - x,
            false => x - root.left(),
        };
        // 深さ n の文字は、字下げ n - 1 段と開閉の印の後ろから始まる。
        let start = start + f64::from(self.0.root.scroll_left().abs());
        let level = ((start - 4.0) / INDENT).max(1.0) as usize;
        let y = f64::from(event.client_y());
        let first = self.0.window.get().start;
        let nodes = self.0.nodes.borrow();
        for (offset, node) in nodes.iter().enumerate() {
            let rect = node.row.get_bounding_client_rect();
            if y < rect.bottom() {
                let fraction = (y - rect.top()) / rect.height().max(1.0);
                return (Some(first + offset), fraction, level);
            }
        }
        (None, 0.0, level)
    }

    fn on_drag_over(&self, event: &DragEvent) {
        self.rest_on(self.branch_under(event));
        let drop = self.drop_at(event);
        if drop.is_some() {
            take_row_drag(event);
        }
        self.show_drop_marker(drop.map(|(spot, _)| spot.mark));
    }

    fn on_dropped(&self, event: &DragEvent) {
        let drop = self.drop_at(event);
        self.leave_drag();
        let Some((spot, action)) = drop else {
            return;
        };
        take_row_drag(event);
        finish_active_drag();
        match action {
            TreeDropAction::Move(moved) => self.apply_move(&moved, true),
            TreeDropAction::Data(data) => {
                self.0.drag.rows.target.deliver(&data, &spot.position);
            }
        }
    }

    /// The drag is not over the tree any more.
    fn leave_drag(&self) {
        self.show_drop_marker(None);
        self.rest_on(None);
    }

    /// The collapsed branch under the pointer, if the drag is one the tree may take.
    fn branch_under(&self, event: &DragEvent) -> Option<Vec<usize>> {
        if !carries_rows(event) || !self.0.drag.takes_part() {
            return None;
        }
        let row = self.place_of(event).0?;
        let path = self.0.shown.borrow().path(row)?.to_vec();
        let branch =
            TreeItem::at(&self.0.items.borrow(), &path).is_some_and(|item| !item.is_leaf());
        (branch && !self.is_expanded(&path)).then_some(path)
    }

    /// Expands `path` once the drag has rested on it long enough.
    fn rest_on(&self, path: Option<Vec<usize>>) {
        if self.0.hover.borrow().as_ref().map(|hover| &hover.path) == path.as_ref() {
            return;
        }
        let next = path.and_then(|path| {
            let weak = Rc::downgrade(&self.0);
            let branch = path.clone();
            let callback = Closure::<dyn FnMut()>::new(move || {
                let Some(inner) = weak.upgrade() else {
                    return;
                };
                // 呼ばれている `Closure` は捨てずに、次に別の項目へ移るまで持っておく。
                Tree(inner).toggle(&branch, true);
            });
            let timeout = web_sys::window()?
                .set_timeout_with_callback_and_timeout_and_arguments_0(
                    callback.as_ref().unchecked_ref(),
                    i32::try_from(DRAG_EXPAND_DELAY.as_millis()).unwrap_or(i32::MAX),
                )
                .ok()?;
            Some(Hover {
                path,
                timeout,
                _callback: callback,
            })
        });
        let previous = self.0.hover.replace(next);
        drop(previous);
    }

    /// Draws where a drop lands: a line between rows, indented as deep as the items will
    /// be, or a frame around the row that receives them.
    ///
    /// No DOM element marks a place in a tree, so this is drawn here in the system's
    /// highlight color, as in `List`.
    fn show_drop_marker(&self, mark: Option<TreeDropMark>) {
        let place = mark.and_then(|mark| {
            let nodes = self.0.nodes.borrow();
            let first = self.0.window.get().start;
            let row = |row: usize| nodes.get(row.checked_sub(first)?);
            Some(match mark {
                TreeDropMark::Row(index) => {
                    let item = &row(index)?.item;
                    (item.offset_top(), item.offset_height(), 1)
                }
                TreeDropMark::Line { gap, level } => {
                    let top = match row(gap) {
                        Some(node) => node.item.offset_top(),
                        None => nodes.last().map_or(0, |node| {
                            node.item.offset_top() + node.item.offset_height() - 2
                        }),
                    };
                    (top, 0, level)
                }
            })
        });
        let Some((top, height, level)) = place else {
            if let Some(marker) = self.0.drop_marker.take() {
                marker.remove();
            }
            return;
        };
        let existing = self.0.drop_marker.borrow().clone();
        let Some(marker) = existing.or_else(|| {
            let marker: HtmlElement = create(&self.0.document, "li").ok()?.unchecked_into();
            let _ = marker.set_attribute("role", "presentation");
            let _ = marker.set_attribute("aria-hidden", "true");
            style(&marker, "list-style", "none");
            style(&marker, "position", "absolute");
            style(&marker, "box-sizing", "border-box");
            style(&marker, "inset-inline-end", "0");
            // 印の上へ来たポインターも、下の行を指しているものとして扱う。
            style(&marker, "pointer-events", "none");
            let _ = self.0.root.append_child(&marker);
            self.0.drop_marker.replace(Some(marker.clone()));
            Some(marker)
        }) else {
            return;
        };
        // 高さが無ければ、上の線だけが見える。
        style(&marker, "border", "0 solid Highlight");
        let width = if height == 0 { "2px 0 0" } else { "2px" };
        style(&marker, "border-width", width);
        style(&marker, "top", &format!("{top}px"));
        style(&marker, "height", &format!("{}px", height.max(2)));
        let start = 4.0 + INDENT * (level - 1) as f64;
        let start = if height == 0 { start } else { 0.0 };
        style(&marker, "inset-inline-start", &format!("{start}px"));
    }

    // --------------------------------------------------------- 操作の受け口

    /// When a row is clicked (or picked with the keyboard).
    ///
    /// With multiple selection, `toggle` (⌘ / Ctrl) adds or removes the item and
    /// keeps the rest, hidden items included, and `extend` (Shift) selects the
    /// visible items from the anchor to it. Otherwise only the item is selected.
    fn on_row_clicked(&self, path: &[usize], toggle: bool, extend: bool) {
        let multiple = self.0.mode.get().is_multiple();
        let picked = if multiple && extend {
            let anchor = self.0.anchor.borrow().clone();
            self.range(anchor.as_deref().unwrap_or(path), path)
        } else if multiple && toggle {
            let mut picked = self.selection();
            match picked.iter().position(|p| p == path) {
                Some(at) => {
                    picked.remove(at);
                }
                None => picked.push(path.to_vec()),
            }
            *self.0.anchor.borrow_mut() = Some(path.to_vec());
            picked
        } else {
            *self.0.anchor.borrow_mut() = Some(path.to_vec());
            vec![path.to_vec()]
        };
        *self.0.active.borrow_mut() = Some(path.to_vec());
        self.commit(&picked);
    }

    /// The visible items from `a` to `b`, both included. If `a` is hidden now (its
    /// branch was collapsed), only `b`.
    fn range(&self, a: &[usize], b: &[usize]) -> Vec<Vec<usize>> {
        let shown = self.shown();
        let Some(end) = shown.index_of(b) else {
            return vec![b.to_vec()];
        };
        let start = shown.index_of(a).unwrap_or(end);
        shown.slice(start.min(end)..start.max(end) + 1).to_vec()
    }

    /// Key operations. Returns `true` if handled (preventing the browser's default
    /// action).
    ///
    /// Following WAI-ARIA's Tree View pattern, ↑↓ move between rows, → expands / moves
    /// to the child, and ← collapses / moves to the parent.
    fn on_key(&self, event: &KeyboardEvent) -> bool {
        let shown = self.shown();
        let rows = shown.paths();
        if rows.is_empty() {
            return false;
        }
        let current = self
            .0
            .active
            .borrow()
            .clone()
            .or_else(|| self.selected())
            .filter(|path| shown.index_of(path).is_some());
        let at = current.as_ref().and_then(|path| shown.index_of(path));

        // 右から左では、開く・子へ進むのが左、閉じる・親へ戻るのが右になる。
        let key = match (event.key().as_str(), crate::is_rtl()) {
            ("ArrowLeft", true) => "ArrowRight".to_owned(),
            ("ArrowRight", true) => "ArrowLeft".to_owned(),
            (key, _) => key.to_owned(),
        };
        let multiple = self.0.mode.get().is_multiple();
        // 複数選択の Ctrl (⌘) + 矢印は、選択を変えずに指す項目だけを動かす
        // (そのあと Space で足し引きする)。Shift + 矢印は起点からの範囲を選ぶ。
        let only_move = multiple && (event.ctrl_key() || event.meta_key()) && !event.shift_key();
        let extend = multiple && event.shift_key();
        let go = |path: &[usize]| match only_move {
            true => {
                *self.0.active.borrow_mut() = Some(path.to_vec());
                self.reveal_active();
            }
            false => self.focus(path, extend),
        };
        match key.as_str() {
            "ArrowDown" => {
                let next = at.map_or(0, |at| (at + 1).min(rows.len() - 1));
                go(&rows[next]);
            }
            "ArrowUp" => {
                let next = at.map_or(rows.len() - 1, |at| at.saturating_sub(1));
                go(&rows[next]);
            }
            "Home" => go(&rows[0]),
            "End" => go(&rows[rows.len() - 1]),
            // 見えている項目をすべて足す。閉じた枝の中の選択はそのまま残す。
            "a" | "A"
                if multiple
                    && (event.ctrl_key() || event.meta_key())
                    && !event.shift_key()
                    && !event.alt_key() =>
            {
                let mut picked = self.selection();
                picked.extend(rows.iter().cloned());
                let picked = self
                    .0
                    .mode
                    .get()
                    .normalize_paths(&self.0.items.borrow(), &picked);
                if picked != self.selection() {
                    self.commit(&picked);
                }
            }
            "ArrowRight" => {
                let Some(path) = current else {
                    return false;
                };
                let branch =
                    TreeItem::at(&self.0.items.borrow(), &path).is_some_and(|item| !item.is_leaf());
                if !branch {
                    return false;
                }
                if self.is_expanded(&path) {
                    // 開いているなら、最初の子へ移る。
                    let mut child = path.clone();
                    child.push(0);
                    self.focus(&child, false);
                } else {
                    self.toggle(&path, true);
                }
            }
            "ArrowLeft" => {
                let Some(path) = current else {
                    return false;
                };
                if self.is_expanded(&path) {
                    self.toggle(&path, false);
                } else if path.len() > 1 {
                    // 閉じているなら、親へ移る。
                    self.focus(&path[..path.len() - 1], false);
                } else {
                    return false;
                }
            }
            // 複数選択の Space は、指している項目を足したり外したりする。
            " " if multiple => {
                let Some(path) = current else {
                    return false;
                };
                if TreeItem::selectable(&self.0.items.borrow(), &path) {
                    self.on_row_clicked(&path, true, false);
                }
            }
            "Enter" | " " => {
                let Some(path) = current else {
                    return false;
                };
                if TreeItem::selectable(&self.0.items.borrow(), &path) {
                    self.on_row_clicked(&path, false, false);
                }
            }
            _ => return false,
        }
        true
    }

    /// Moves the item the keyboard points at, and selects it if it can be selected
    /// (`extend` selects the range from the anchor instead).
    fn focus(&self, path: &[usize], extend: bool) {
        *self.0.active.borrow_mut() = Some(path.to_vec());
        self.reveal_active();
        // カーソルの移動がそのまま選択になる (`NSOutlineView` の ↑↓ と同じ)。
        // 選べない項目では選択を動かさない。
        if TreeItem::selectable(&self.0.items.borrow(), path) {
            self.on_row_clicked(path, false, extend);
        }
    }

    /// Brings the item the keyboard points at into the scroll area.
    fn reveal_active(&self) {
        let Some(active) = self.0.active.borrow().clone() else {
            return;
        };
        self.reveal_path(&active);
        self.sync_active_descendant();
    }

    /// Points `aria-activedescendant` at the item the keyboard is on, if its row is
    /// built. The attribute must name an element in the document, so it is removed while
    /// there is none; `active` stays, and the attribute returns with the row.
    fn sync_active_descendant(&self) {
        let active = self.0.active.borrow();
        let built = active.as_ref().filter(|path| self.is_built(path));
        let _ = match built {
            Some(path) => self
                .0
                .root
                .set_attribute("aria-activedescendant", &self.item_id(path)),
            None => self.0.root.remove_attribute("aria-activedescendant"),
        };
    }

    /// Whether the item at `path` has a row in the document now.
    fn is_built(&self, path: &[usize]) -> bool {
        self.0
            .nodes
            .borrow()
            .binary_search_by(|node| node.path.as_slice().cmp(path))
            .is_ok()
    }

    /// Brings the item at `path` into the scroll area, building the rows around it.
    /// Hidden items are left alone.
    fn reveal_path(&self, path: &[usize]) {
        let Some(index) = self.0.shown.borrow().index_of(path) else {
            return;
        };
        let root = &self.0.root;
        if root.offset_height() <= 0 {
            // 隠れていると位置を動かせない。大きさが決まったら送る。
            *self.0.pending_reveal.borrow_mut() = Some(path.to_vec());
            return;
        }
        if self.0.window.get().is_complete() {
            // すべての行があるなら、高さのそろわない行でも実際の位置へ送れる。
            if let Some(node) = self.0.nodes.borrow().get(index) {
                reveal_within(root, &node.row);
            }
            return;
        }
        // 絞っている間は、まだ無い行へ送れるように位置を行の高さから求める。
        self.settle_row_height();
        let height = self.0.row_height.get();
        if height <= 0.0 {
            *self.0.pending_reveal.borrow_mut() = Some(path.to_vec());
            return;
        }
        let top = index as f64 * height;
        reveal_range(root, top, top + height);
        // スクロールの通知を待たずに、指した行を組み立てておく。
        self.update_window();
    }
}
