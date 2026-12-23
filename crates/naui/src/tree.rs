use crate::sys;
use crate::Widget;
use naui_core::{DragData, Result, SelectionMode, TreeItem, TreeMove, TreePosition};

/// A list whose nested items can be expanded and collapsed. It scrolls by itself.
///
/// Items are referred to by the sequence of child indices from the root (a path).
/// `[0, 2]` is "the third child of the first root", and an empty path means "no
/// selection".
///
/// Its height is not determined by its contents, so set it with
/// [`Tree::set_sizing`].
///
/// With [`SelectionMode::Multiple`], several items can be selected with ⌘ / Ctrl or
/// Shift, as in a [`List`](crate::List). Each item is selected on its own: selecting
/// a branch does not select its children. Selected items inside a branch that is
/// collapsed stay selected while hidden. Adding or removing items with ⌘ / Ctrl keeps
/// them; a plain click or a Shift range selects anew and drops them, as for rows off
/// screen in a long `List`.
///
/// Items hold either strings ([`Tree::set_items`]) or widgets ([`Tree::set_rows`]).
/// However they are passed, the rows inside a branch are made when it is expanded, and
/// with more than [`ROW_WINDOW_THRESHOLD`](crate::ROW_WINDOW_THRESHOLD) items the
/// contents of the rows on screen only. To create the widgets too as their rows come on
/// screen, use [`Tree::set_row_builder`].
#[derive(Clone)]
pub struct Tree(pub(crate) sys::Tree);

impl_widget!(Tree);

impl Tree {
    /// Rebuilds the items. Paths change meaning, so the selection is cleared.
    ///
    /// Expansion returns to what [`TreeItem::expanded`] says.
    #[inline]
    pub fn set_items(&self, items: &[TreeItem]) {
        self.0.set_items(items)
    }

    /// Rebuilds the items with widgets as their content. Paths change meaning, so the
    /// selection is cleared.
    ///
    /// Expansion returns to what [`TreeRow::expanded`] says. Pass widgets that are in
    /// no other container, as for [`List::set_rows`](crate::List::set_rows) (the
    /// guide's section on moving widgets explains why). A widget already in this tree
    /// can be passed again. If the app moves a widget elsewhere afterwards, the tree
    /// leaves it alone and its row stays empty.
    ///
    /// Controls inside a row receive their own clicks: pressing one neither selects
    /// the item nor expands or collapses it. The widgets are created by the app
    /// for every item, including those inside collapsed branches; with many items use
    /// [`Tree::set_row_builder`].
    ///
    /// ```no_run
    /// # use naui::{Tree, TreeRow, Ui};
    /// # fn fill(ui: &Ui, tree: &Tree) -> naui::Result<()> {
    /// let src = TreeRow::new(&ui.label("src")?)
    ///     .expanded(true)
    ///     .child(TreeRow::new(&ui.checkbox("main.rs")?));
    /// tree.set_rows(&[src]);
    /// # Ok(())
    /// # }
    /// ```
    #[inline]
    pub fn set_rows(&self, rows: &[TreeRow]) {
        self.0
            .set_rows(&rows.iter().map(|row| row.0.clone()).collect::<Vec<_>>())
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
    /// # use naui::{Tree, TreeItem, TreeRow, Ui};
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
    #[inline]
    pub fn set_row_builder(
        &self,
        items: &[TreeItem],
        mut build: impl FnMut(&[usize]) -> Result<TreeRow> + 'static,
    ) {
        self.0
            .set_row_builder(items, move |path| build(path).map(|row| row.0))
    }

    /// Builds the visible rows again. The items, their expansion and the selection stay.
    ///
    /// Use it when what the function passed to [`Tree::set_row_builder`] returns has
    /// changed.
    #[inline]
    pub fn refresh(&self) {
        self.0.refresh()
    }

    /// The total number of items, descendants included.
    #[inline]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Switches between single and multiple selection. Single selection by default.
    ///
    /// Switching clears the selection without notifying, as [`List`](crate::List)
    /// does.
    #[inline]
    pub fn set_selection_mode(&self, mode: SelectionMode) {
        self.0.set_selection_mode(mode)
    }

    #[inline]
    pub fn selection_mode(&self) -> SelectionMode {
        self.0.selection_mode()
    }

    /// The path of the first selected item, in the order the tree shows them. `None`
    /// if nothing is selected.
    #[inline]
    pub fn selected(&self) -> Option<Vec<usize>> {
        self.0.selected()
    }

    /// The paths of the selected items in the order the tree shows them (parents
    /// first), including items hidden inside collapsed branches.
    #[inline]
    pub fn selection(&self) -> Vec<Vec<usize>> {
        self.0.selection()
    }

    /// Scrolls until the item at `path` is visible. The selection does not change.
    ///
    /// If it is inside a collapsed branch, its ancestors are expanded first (as with
    /// [`set_selected`](Self::set_selected), expansion is not notified). If it is
    /// already visible nothing moves. Does nothing for a path that does not exist.
    #[inline]
    pub fn scroll_to_item(&self, path: &[usize]) {
        self.0.scroll_to_item(path)
    }

    /// Selects one item without notifying.
    ///
    /// Passing an unselectable item or a path that does not exist clears the
    /// selection. Items inside a collapsed branch are selected after their ancestors
    /// are expanded so they become visible.
    #[inline]
    pub fn set_selected(&self, path: &[usize]) {
        self.0.set_selected(path)
    }

    /// Replaces the selection without notifying.
    ///
    /// Paths that point at no item and items that cannot be selected are left out
    /// (with single selection, only the first remaining item is selected). Branches
    /// holding the selected items are expanded so they become visible.
    #[inline]
    pub fn set_selection(&self, paths: &[Vec<usize>]) {
        self.0.set_selection(paths)
    }

    /// Clears the selection without notifying.
    #[inline]
    pub fn clear_selection(&self) {
        self.0.clear_selection()
    }

    /// Selects one item through the same path as a user's selection (notifies).
    #[inline]
    pub fn select(&self, path: &[usize]) {
        self.0.select(path)
    }

    /// Replaces the selection through the same path as a user's selection
    /// (notifies). Paths are left out as in [`Tree::set_selection`].
    #[inline]
    pub fn select_many(&self, paths: &[Vec<usize>]) {
        self.0.select_many(paths)
    }

    /// Called with the path of the first selected item ([`Tree::selected`]) every
    /// time the selection changes.
    ///
    /// When the selection is cleared, it is called with an empty path. With
    /// multiple selection, read [`Tree::selection`] inside it for every selected
    /// item.
    #[inline]
    pub fn on_select(&self, f: impl FnMut(&[usize]) + 'static) {
        self.0.on_select(f)
    }

    /// Whether the item is expanded.
    ///
    /// Even an item hidden inside a collapsed branch returns `true` if it is
    /// remembered as expanded (reopening the parent shows it expanded as before).
    #[inline]
    pub fn is_expanded(&self, path: &[usize]) -> bool {
        self.0.is_expanded(path)
    }

    /// Changes expansion without notifying. Expanding also expands the ancestors.
    #[inline]
    pub fn set_expanded(&self, path: &[usize], expanded: bool) {
        self.0.set_expanded(path, expanded)
    }

    /// Expands through the same path as a user's action (notifies).
    #[inline]
    pub fn expand(&self, path: &[usize]) {
        self.0.expand(path)
    }

    /// Collapses through the same path as a user's action (notifies).
    #[inline]
    pub fn collapse(&self, path: &[usize]) {
        self.0.collapse(path)
    }

    /// Expands every branch without notifying.
    #[inline]
    pub fn expand_all(&self) {
        self.0.expand_all()
    }

    /// Collapses every branch without notifying.
    #[inline]
    pub fn collapse_all(&self) {
        self.0.collapse_all()
    }

    /// Called with the item's path and its new state when its expansion changes.
    #[inline]
    pub fn on_expand(&self, f: impl FnMut(&[usize], bool) + 'static) {
        self.0.on_expand(f)
    }

    /// Lets the user move the items by dragging them within this tree: to another place
    /// among their siblings, or into another branch. Off by default.
    ///
    /// The user drags an item, or the whole selection when the item pressed is selected.
    /// Near the edge of a row the items land beside it, where a line is drawn, and in
    /// the middle **into** it, after its last child, where the row is marked. How far
    /// the line is indented shows how deep the items land. The tree scrolls near its top
    /// and bottom edges, and a collapsed branch expands while the drag rests on it
    /// ([`Tree::on_expand`] is called). Items cannot be dropped into themselves, and
    /// those that cannot be selected cannot be dragged.
    ///
    /// naui moves the items by itself, with what is inside them; the selection and the
    /// expansion stay on the items they were on, and [`Tree::on_reorder`] tells the app
    /// what moved.
    ///
    /// A leaf takes items too and becomes a branch, since an empty folder is a leaf as
    /// well. Say which items take others with [`Tree::set_reorder_filter`].
    #[inline]
    pub fn set_reorderable(&self, reorderable: bool) {
        self.0.set_reorderable(reorderable)
    }

    #[inline]
    pub fn is_reorderable(&self) -> bool {
        self.0.is_reorderable()
    }

    /// Decides which moves the user can make. It is asked while the drag is over the
    /// tree, and a place it returns `false` for is not offered. Every move is allowed by
    /// default. [`Tree::move_items`] does not ask it.
    ///
    /// ```no_run
    /// # use naui::Tree;
    /// # fn wire(tree: &Tree) {
    /// // Folders are at the top level, files inside them.
    /// tree.set_reorder_filter(|moved| {
    ///     moved.items.iter().all(|path| path.len() == moved.to.parent.len() + 1)
    /// });
    /// # }
    /// ```
    #[inline]
    pub fn set_reorder_filter(&self, f: impl Fn(&TreeMove) -> bool + 'static) {
        self.0.set_reorder_filter(f)
    }

    /// Called after the user moved items by dragging them ([`Tree::set_reorderable`]).
    ///
    /// The items have already moved on screen, so paths the app kept point elsewhere
    /// now; map them with [`TreeMove::new_path`]. [`Tree::on_select`] is not called,
    /// since the same items stay selected.
    ///
    /// Move the app's own data the same way inside it, with [`TreeMove::apply`]. For
    /// items from [`Tree::set_row_builder`] this is required: the rows on screen are
    /// built again from the app's data once this returns.
    ///
    /// ```no_run
    /// # use naui::Tree;
    /// # use std::cell::RefCell;
    /// # use std::rc::Rc;
    /// struct Folder {
    ///     name: String,
    ///     children: Vec<Folder>,
    /// }
    /// # fn wire(tree: &Tree, folders: Rc<RefCell<Vec<Folder>>>) {
    /// tree.set_reorderable(true);
    /// tree.on_reorder(move |moved| {
    ///     moved.apply(&mut folders.borrow_mut(), |folder| &mut folder.children)
    /// });
    /// # }
    /// ```
    #[inline]
    pub fn on_reorder(&self, f: impl FnMut(&TreeMove) + 'static) {
        self.0.on_reorder(f)
    }

    /// Moves the items at `paths` to `to` through the same path as the user's drag and
    /// drop (notifies [`Tree::on_reorder`]).
    ///
    /// As with the user's drag, it does nothing unless the tree is
    /// [reorderable](Tree::set_reorderable) and the move is possible and allowed
    /// ([`Tree::set_reorder_filter`]), and items that cannot be selected are left where
    /// they are.
    #[inline]
    pub fn drag_items(&self, paths: &[Vec<usize>], to: &TreePosition) {
        self.0.drag_items(paths, to)
    }

    /// Moves items without notifying. The selection and the expansion stay on the items
    /// they were on. Does nothing if the move is impossible ([`TreeMove::within`]).
    ///
    /// For items from [`Tree::set_row_builder`], move the app's data first. It works
    /// whether or not the tree is [reorderable](Tree::set_reorderable).
    #[inline]
    pub fn move_items(&self, moved: &TreeMove) {
        self.0.move_items(moved)
    }

    /// Lets the user drag items to other widgets and applications, carrying the data `f`
    /// returns.
    ///
    /// `f` receives the paths of the dragged items when a drag starts: the item pressed,
    /// or the selection when that item is selected, without those inside another one of
    /// them. Return `None` for items that cannot leave the tree. Items that cannot be
    /// selected cannot be dragged. Who receives the data is the same as for
    /// [`List::set_row_drag`](crate::List::set_row_drag). A tree that is also
    /// [reorderable](Tree::set_reorderable) moves the items by itself when they are
    /// dropped on it.
    #[inline]
    pub fn set_item_drag(&self, f: impl FnMut(&[Vec<usize>]) -> Option<DragData> + 'static) {
        self.0.set_item_drag(f)
    }

    /// Lets data dragged from a `List` or `Tree` of this app be dropped on the items.
    ///
    /// `accepts` is asked while the drag is over the tree, with the place it would land,
    /// and `f` runs when it is dropped. naui changes no items: put the data into the
    /// app's own and set the items again. Items dragged from this tree itself arrive here
    /// only while it is not [reorderable](Tree::set_reorderable). What is refused here
    /// goes to `on_drop` of the tree and of the widgets around it.
    #[inline]
    pub fn on_item_drop(
        &self,
        accepts: impl Fn(&DragData, &TreePosition) -> bool + 'static,
        f: impl FnMut(&DragData, &TreePosition) + 'static,
    ) {
        self.0.on_item_drop(accepts, f)
    }

    /// The data dragging the items at `paths` would carry ([`Tree::set_item_drag`]), for
    /// tests and automation. Items that cannot be selected are left out.
    #[inline]
    pub fn item_drag_data(&self, paths: &[Vec<usize>]) -> Option<DragData> {
        self.0.item_drag_data(paths)
    }

    /// Drops `data` at `to` through the same path as the user's drop
    /// ([`Tree::on_item_drop`]). `false` if it is refused or `to` does not exist.
    #[inline]
    pub fn drop_data_at(&self, data: &DragData, to: &TreePosition) -> bool {
        self.0.drop_data_at(data, to)
    }
}

/// One item to put in a tree, with a widget as its content.
///
/// [`TreeItem`] is a convenience API for trees that need only strings. Items that
/// combine icons, several labels, check boxes, buttons and so on are built with
/// `Grid` / `Stack` and wrapped in a `TreeRow`, as rows of a [`List`](crate::List)
/// are wrapped in a [`ListRow`](crate::ListRow).
///
/// ```no_run
/// # use naui::{TreeRow, Widget};
/// # fn row(folder: &dyn Widget, file: &dyn Widget) {
/// let row = TreeRow::new(folder)
///     .expanded(true)
///     .child(TreeRow::new(file).selectable(false));
/// # let _ = row;
/// # }
/// ```
#[derive(Clone)]
pub struct TreeRow(pub(crate) sys::TreeRow);

impl_backend!(TreeRow);

impl TreeRow {
    /// Uses a widget as the content of one item. By default the item can be selected,
    /// starts collapsed and has no children.
    #[inline]
    pub fn new(content: &dyn Widget) -> Self {
        Self(sys::TreeRow::new(content.as_backend()))
    }

    /// Set to `false` for items where only the controls inside are operated.
    ///
    /// As with [`TreeItem::enabled`], its descendants cannot be selected either
    /// ([`TreeItem::selectable`]), and the branch can still be expanded and collapsed.
    /// Unlike `TreeItem::enabled(false)`, the row is not dimmed and the controls inside
    /// keep working.
    #[inline]
    pub fn selectable(self, selectable: bool) -> Self {
        Self(self.0.selectable(selectable))
    }

    #[inline]
    pub fn is_selectable(&self) -> bool {
        self.0.is_selectable()
    }

    /// Sets whether it is shown expanded from the start (collapsed by default).
    ///
    /// This takes effect only when [`Tree::set_rows`] is called (a row returned to
    /// [`Tree::set_row_builder`] follows the items passed with it); after that, the widget
    /// owns the expansion state.
    #[inline]
    pub fn expanded(self, expanded: bool) -> Self {
        Self(self.0.expanded(expanded))
    }

    #[inline]
    pub fn is_expanded(&self) -> bool {
        self.0.is_expanded()
    }

    /// Replaces the child items.
    #[inline]
    pub fn children(self, children: impl IntoIterator<Item = TreeRow>) -> Self {
        Self(self.0.children(children.into_iter().map(|row| row.0)))
    }

    /// Adds one child item.
    #[inline]
    pub fn child(self, child: TreeRow) -> Self {
        Self(self.0.child(child.0))
    }

    /// Whether the item has no children (cannot be expanded).
    #[inline]
    pub fn is_leaf(&self) -> bool {
        self.0.is_leaf()
    }
}
