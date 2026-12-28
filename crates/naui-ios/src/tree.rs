//! Trees whose nested items can be expanded and collapsed (`UITableView`).
//!
//! UIKit has no outline view of views; its outlines are list cells with an indentation
//! and a disclosure button, which is what is built here. The table shows one row per
//! visible item, and expanding or collapsing a branch inserts or deletes the rows of
//! what is inside it.
//!
//! The table asks only for the cells on screen, so the widgets of a tree whose rows are
//! built by the app ([`Tree::set_row_builder`]) are built then, and dropped when their cell
//! leaves the screen.
//!
//! Items hidden inside a collapsed branch keep their own expansion, and stay selected,
//! as on the other platforms.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};

use naui_core::{Align, Result, SelectionMode, TreeItem, TreeRowSource, VisibleItems};
use objc2::rc::Retained;
use objc2::runtime::NSObjectProtocol as _;
use objc2::MainThreadMarker;
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{NSArray, NSString};
use objc2_ui_kit::{
    NSObjectUIAccessibility as _, UIAccessibilityExpandedStatus, UIButton, UIButtonConfiguration,
    UIColor, UIControlEvents, UIImage, UITableView, UITableViewCell, UITableViewRowAnimation,
    UIView,
};

use crate::button::configured_button;
use crate::layout::{self, Available, RetainView as _};
use crate::list::{
    claim, path_of, text_height, CellContent, CellOwner, RowCell, RowModel, RowsView,
    SelectionHandler, Slot, TextLines, MIN_ROW_HEIGHT, ROW_MARGIN, ROW_PADDING,
};
use crate::trampoline::{ActionTarget, Handler};
use crate::widgets::{impl_widget, Widget};

/// How much further in each level starts.
const INDENT: f64 = 20.0;

/// The width of the disclosure button, and of the space left for it before leaves.
const DISCLOSURE: f64 = 28.0;

/// The space before the disclosure button. With it, its chevron lines up with the
/// content of other lists.
const LEADING: f64 = 8.0;

/// The widgets of items made from [`TreeRow`]s, by path.
type Contents = HashMap<Vec<usize>, Rc<dyn Widget>>;

/// What was built for a row, and the number of its building ([`RowCell::stamp_of`]). The
/// widget is `None` if it could not be built.
type Built = (u64, Option<Rc<dyn Widget>>);

/// One item to put in a tree, with a widget as its content.
///
/// [`TreeItem`] is a convenience API for trees that need only strings. To combine
/// icons, several labels, check boxes, buttons and so on, build the content with
/// `Grid` / `Stack` and wrap it in this type.
///
/// ```no_run
/// # use naui_ios::{TreeRow, Widget};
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

type ExpandHandler = Handler<dyn FnMut(&[usize], bool)>;

struct TreeInner {
    this: Weak<TreeInner>,
    /// The tree itself: the table is the widget's view.
    native: Retained<UITableView>,
    view: RowsView,
    owner: CellOwner,
    items: RefCell<Vec<TreeItem>>,
    /// Where the content of the rows comes from: the items' text or widgets.
    rows: TreeRowSource<Rc<dyn Widget>>,
    /// The widgets the app's function built, until their cells leave the screen.
    built: RefCell<HashMap<Vec<usize>, Built>>,
    stamp: Cell<u64>,
    /// Whether the app's function is building a row right now.
    building: Cell<bool>,
    /// The items that have a row now, from the top.
    shown: RefCell<Rc<VisibleItems>>,
    /// The branches that are expanded, those hidden inside collapsed ones included.
    expanded: RefCell<HashSet<Vec<usize>>>,
    /// The selected items (normalized, in tree order), hidden ones included.
    selection: RefCell<Vec<Vec<usize>>>,
    mode: Cell<SelectionMode>,
    on_select: SelectionHandler,
    on_expand: ExpandHandler,
}

/// A list whose nested items can be expanded and collapsed (`UITableView`).
///
/// Items are referred to by the sequence of child indices from the root (a path).
/// `[0, 2]` is "the third child of the first root", and an empty path means "no
/// selection".
///
/// With its height left to the content it is as tall as all visible rows together;
/// with a height that does not fit them, it scrolls. A tap selects an item, and the
/// chevron before a branch expands and collapses it. With multiple selection each tap
/// adds the item to the selection or takes it out.
#[derive(Clone)]
pub struct Tree(Rc<TreeInner>);
impl_widget!(Tree);

/// Shows on a disclosure button whether its branch is expanded.
fn show_disclosure(button: &UIButton, expanded: bool) {
    let symbol = if expanded {
        "chevron.down"
    } else {
        "chevron.forward"
    };
    if let Some(configuration) = button.configuration() {
        let image = UIImage::systemImageNamed(&NSString::from_str(symbol));
        configuration.setImage(image.as_deref());
        button.setConfiguration(Some(&configuration));
    }
    // 開閉の状態を読み上げに伝える口は iOS 18 から。
    if button.respondsToSelector(objc2::sel!(setAccessibilityExpandedStatus:)) {
        let status = if expanded {
            UIAccessibilityExpandedStatus::Expanded
        } else {
            UIAccessibilityExpandedStatus::Collapsed
        };
        button.setAccessibilityExpandedStatus(status, MainThreadMarker::from(button));
    }
}

/// Where the content of an item this deep starts.
fn content_start(depth: usize) -> f64 {
    LEADING + INDENT * depth.saturating_sub(1) as f64 + DISCLOSURE
}

impl TreeInner {
    fn path_at(&self, row: usize) -> Option<Vec<usize>> {
        self.shown.borrow().path(row).map(<[usize]>::to_vec)
    }

    fn row_of(&self, path: &[usize]) -> Option<usize> {
        self.shown.borrow().index_of(path)
    }

    fn is_branch(&self, path: &[usize]) -> bool {
        TreeItem::at(&self.items.borrow(), path).is_some_and(|item| !item.is_leaf())
    }

    fn visible(&self) -> VisibleItems {
        let expanded = self.expanded.borrow();
        VisibleItems::new(&self.items.borrow(), |path| expanded.contains(path))
    }

    /// The widget of an item and the number of its building, building it if it is not
    /// built yet.
    ///
    /// `None` if the items were replaced while building it: the table reloads afterwards.
    fn content(&self, path: &[usize]) -> Option<Built> {
        if !self.rows.is_built() {
            return Some((0, self.rows.row(path).and_then(Result::ok)));
        }
        if let Some(built) = self.built.borrow().get(path) {
            return Some(built.clone());
        }
        let generation = self.rows.generation();
        let was_building = self.building.replace(true);
        let content = self.rows.row(path);
        self.building.set(was_building);
        if self.rows.generation() != generation {
            return None;
        }
        // 組み立てに失敗した行は、空の行にする。
        let content = content?.ok();
        if let Some(content) = &content {
            // 見えるところへ戻ってきたための組み立てでは引き取らない。
            if self.rows.is_first(path) {
                claim(&content.native_view(), self.owner);
            }
        }
        let built = (self.stamp.get() + 1, content);
        self.stamp.set(built.0);
        self.built.borrow_mut().insert(path.to_vec(), built.clone());
        Some(built)
    }

    fn forget_built(&self) {
        // 行のウィジェットの後始末が行へ戻ってきてもよいよう、借りたまま捨てない。
        drop(self.built.take());
    }

    /// The height of the content of a row, its padding included.
    fn height_of(&self, path: &[usize], width: f64) -> f64 {
        let content = self.content(path).and_then(|(_, content)| content);
        let height = match content {
            Some(content) => {
                let view = content.native_view();
                let height = if self.owner.may_take(&view) && layout::takes_space(&view) {
                    let room = (width - content_start(path.len()) - ROW_MARGIN).max(0.0);
                    layout::measure(&view, Available::exactly(room)).1
                } else {
                    0.0
                };
                height + ROW_PADDING * 2.0
            }
            None if self.rows.holds_widgets() => MIN_ROW_HEIGHT,
            None => text_height(
                TreeItem::at(&self.items.borrow(), path).is_some_and(|item| item.detail.is_some()),
            ),
        };
        height.ceil().max(MIN_ROW_HEIGHT)
    }

    /// The rows of the selected items that are visible now.
    fn selected_rows(&self) -> Vec<usize> {
        let shown = self.shown.borrow();
        let selection = self.selection.borrow();
        selection
            .iter()
            .filter_map(|path| shown.index_of(path))
            .collect()
    }

    /// Reads all rows again. While a row is being built the table is in the middle of
    /// asking, so it reads them once that is over.
    fn reload(&self) {
        *self.shown.borrow_mut() = Rc::new(self.visible());
        let weak = self.this.clone();
        self.view
            .reload(&self.selected_rows(), self.building.get(), move || {
                if let Some(inner) = weak.upgrade() {
                    if inner.view.is_stale() {
                        inner.reload();
                    }
                }
            });
    }

    /// Makes the rows match the expansion, inserting and deleting only those that
    /// change.
    fn update_rows(&self) {
        let after = self.visible();
        if **self.shown.borrow() == after {
            return;
        }
        let table = &self.native;
        // 行を組み立てている間と読み直しを待っている間、表は前の行のまま。
        if table.window().is_none() || self.building.get() || self.view.is_stale() {
            self.reload();
            return;
        }
        let after = Rc::new(after);
        let before = self.shown.replace(after.clone());
        // 残る行の順番は変わらないので、無くなった行と増えた行だけで足りる。
        let missing = |from: &[Vec<usize>], there: &[Vec<usize>]| {
            let there: HashSet<&Vec<usize>> = there.iter().collect();
            let paths: Vec<_> = from
                .iter()
                .enumerate()
                .filter(|(_, path)| !there.contains(path))
                .map(|(row, _)| path_of(row))
                .collect();
            NSArray::from_retained_slice(&paths)
        };
        let (gone, new) = (
            missing(before.paths(), after.paths()),
            missing(after.paths(), before.paths()),
        );
        let updates = block2::RcBlock::new({
            let table = table.clone();
            move || {
                table.deleteRowsAtIndexPaths_withRowAnimation(&gone, UITableViewRowAnimation::Fade);
                table.insertRowsAtIndexPaths_withRowAnimation(&new, UITableViewRowAnimation::Fade);
            }
        });
        table.performBatchUpdates_completion(Some(&updates), None);
        // 三角の向きはセルを並べるときに合わせる。
        for cell in table.visibleCells().iter() {
            cell.setNeedsLayout();
        }
        self.view.show_selection(&self.selected_rows());
        layout::invalidate(table);
    }

    /// Records the expansion of a branch. When expanding, collapsed ancestors are also
    /// expanded.
    fn mark(&self, path: &[usize], expanded: bool) {
        if !expanded {
            self.expanded.borrow_mut().remove(path);
            return;
        }
        for depth in 1..=path.len() {
            if self.is_branch(&path[..depth]) {
                self.expanded.borrow_mut().insert(path[..depth].to_vec());
            }
        }
    }

    /// Changes the expansion of a branch and notifies once.
    fn toggle(&self, path: &[usize], expanded: bool) {
        if !self.is_branch(path) {
            return;
        }
        self.mark(path, expanded);
        self.update_rows();
        self.on_expand.with(|f| f(path, expanded));
    }

    /// The button that expands and collapses the branch at `path`.
    fn disclosure(&self, path: &[usize]) -> (Retained<UIButton>, Retained<ActionTarget>) {
        let mtm = self.view.mtm;
        let configuration = UIButtonConfiguration::plainButtonConfiguration(mtm);
        configuration.setBaseForegroundColor(Some(&UIColor::secondaryLabelColor()));
        configuration.setButtonSize(objc2_ui_kit::UIButtonConfigurationSize::Small);
        configuration.setContentInsets(objc2_ui_kit::NSDirectionalEdgeInsets {
            top: 0.0,
            leading: 0.0,
            bottom: 0.0,
            trailing: 0.0,
        });
        let button = configured_button(mtm, &configuration);
        let weak = self.this.clone();
        let path = path.to_vec();
        let target = ActionTarget::on_control(&button, UIControlEvents::TouchUpInside, move || {
            if let Some(inner) = weak.upgrade() {
                let expanded = inner.expanded.borrow().contains(&path);
                inner.toggle(&path, !expanded);
            }
        });
        (button, target)
    }
}

/// The content of an item's row.
enum Content {
    Text(TextLines),
    Widget(Slot),
    /// The widget could not be built.
    Empty,
}

impl RowModel for TreeInner {
    fn count(&self) -> usize {
        self.shown.borrow().len()
    }

    fn cell(&self, index: usize) -> Option<Retained<UITableViewCell>> {
        let path = self.path_at(index)?;
        let mtm = self.view.mtm;
        // アプリの関数が動くので、何も借りずに呼ぶ。
        let (stamp, widget) = self.content(&path)?;
        let items = self.items.borrow();
        let item = TreeItem::at(&items, &path)?;
        // 選べるかどうかは祖先まで見て決まる。淡い見た目もそれにそろえる。
        let enabled = TreeItem::selectable(&items, &path);
        let content = match &widget {
            Some(content) => Content::Widget(Slot::new(mtm, &**content, Align::Fill, self.owner)),
            None if self.rows.holds_widgets() => Content::Empty,
            None => Content::Text(TextLines::new(
                mtm,
                &item.label,
                item.detail.as_deref(),
                enabled,
            )),
        };
        let mut views: Vec<Retained<UIView>> = match &content {
            Content::Text(lines) => lines.views().map(|view| view.retain_view()).collect(),
            Content::Widget(slot) => vec![slot.view()],
            Content::Empty => Vec::new(),
        };
        let disclosure = (!item.is_leaf()).then(|| self.disclosure(&path));
        if let Some((button, _)) = &disclosure {
            views.push(button.retain_view());
        }
        let start = content_start(path.len());
        let weak = self.this.clone();
        let height = {
            let (weak, path) = (weak.clone(), path.clone());
            move |width: f64| {
                weak.upgrade()
                    .map_or(MIN_ROW_HEIGHT, |inner| inner.height_of(&path, width))
            }
        };
        // いま見せている向き。変わったときだけ記号を差し替える。
        let pointing: Cell<Option<bool>> = Cell::new(None);
        let content = CellContent {
            views,
            place: Box::new(move |host, (width, height)| {
                if let Some((button, _)) = &disclosure {
                    let expanded = weak
                        .upgrade()
                        .is_some_and(|inner| inner.expanded.borrow().contains(&path));
                    if pointing.replace(Some(expanded)) != Some(expanded) {
                        show_disclosure(button, expanded);
                    }
                    let origin = CGPoint::new(start - DISCLOSURE, 0.0);
                    let size = CGSize::new(DISCLOSURE, height);
                    layout::place(host, button, CGRect::new(origin, size));
                }
                let room = (width - start - ROW_MARGIN).max(0.0);
                match &content {
                    Content::Text(lines) => {
                        let origin = CGPoint::new(start, 0.0);
                        lines.place(host, CGRect::new(origin, CGSize::new(room, height)));
                    }
                    Content::Widget(slot) => {
                        let origin = CGPoint::new(start, ROW_PADDING);
                        let size = CGSize::new(room, (height - ROW_PADDING * 2.0).max(0.0));
                        layout::place(host, &slot.view(), CGRect::new(origin, size));
                    }
                    Content::Empty => {}
                }
            }),
            height: Some(Box::new(height)),
        };
        Some(RowCell::create(mtm, self.owner, stamp, enabled, content))
    }

    fn ended(&self, cell: &UITableViewCell) {
        let Some(stamp) = RowCell::stamp_of(cell) else {
            return;
        };
        let mut built = self.built.borrow_mut();
        let path = built
            .iter()
            .find(|(_, (at, _))| *at == stamp)
            .map(|(path, _)| path.clone());
        let content = path.and_then(|path| built.remove(&path));
        drop(built);
        drop(content);
    }

    fn can_select(&self, index: usize) -> bool {
        self.path_at(index)
            .is_some_and(|path| TreeItem::selectable(&self.items.borrow(), &path))
    }

    fn tapped(&self, _index: usize) {}

    fn selected(&self, _index: usize) {
        let mut picked: Vec<Vec<usize>> = self
            .view
            .selection()
            .into_iter()
            .filter_map(|row| self.path_at(row))
            .collect();
        let before = self.selection.borrow().clone();
        // 足し引きのときは、閉じた枝の中の選択を残す。
        if self.mode.get().is_multiple() {
            let hidden = before.iter().filter(|path| self.row_of(path).is_none());
            picked.extend(hidden.cloned());
        }
        let picked = self
            .mode
            .get()
            .normalize_paths(&self.items.borrow(), &picked);
        if picked != before {
            let first = picked.first().cloned().unwrap_or_default();
            *self.selection.borrow_mut() = picked;
            self.on_select.with(|f| f(&first));
        }
    }
}

impl Tree {
    pub(crate) fn new(mtm: MainThreadMarker) -> Self {
        let view = RowsView::new(mtm);
        let inner = Rc::new_cyclic(|this: &Weak<TreeInner>| TreeInner {
            this: this.clone(),
            native: view.table.clone(),
            view,
            owner: CellOwner::default(),
            items: RefCell::new(Vec::new()),
            rows: TreeRowSource::default(),
            built: RefCell::default(),
            stamp: Cell::new(0),
            building: Cell::new(false),
            shown: RefCell::default(),
            expanded: RefCell::default(),
            selection: RefCell::new(Vec::new()),
            mode: Cell::new(SelectionMode::Single),
            on_select: SelectionHandler::default(),
            on_expand: Handler::default(),
        });
        inner
            .view
            .set_model(Rc::downgrade(&inner) as Weak<dyn RowModel>);
        layout::set_shrinks(&inner.native, true);
        let weak = Rc::downgrade(&inner);
        layout::set_natural(&inner.native, move |available| {
            let Some(inner) = weak.upgrade() else {
                return (0.0, 0.0);
            };
            let width = if available.width.is_finite() {
                available.width
            } else {
                inner.view.width()
            };
            let shown = inner.shown.borrow().clone();
            // 行を組み立てている最中に別の行を組み立てない。
            if inner.building.get() {
                return (width, MIN_ROW_HEIGHT * shown.len() as f64);
            }
            let height = inner
                .view
                .natural_height(shown.len(), available.height, |row| {
                    shown
                        .path(row)
                        .map_or(0.0, |path| inner.height_of(path, width))
                });
            (width, height)
        });
        Self(inner)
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
            claim(&content.native_view(), self.0.owner);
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
    /// With its height left to the content, rows are built from the top to measure it,
    /// for a few screens at most.
    ///
    /// ```no_run
    /// # use naui_core::TreeItem;
    /// # use naui_ios::{Tree, TreeRow, Ui};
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
        self.0.forget_built();
        self.0.reload();
    }

    /// Replaces the items and shows them anew. Where their content comes from has been
    /// set already.
    fn load(&self, items: &[TreeItem]) {
        self.0.forget_built();
        *self.0.items.borrow_mut() = items.to_vec();
        self.0.selection.borrow_mut().clear();
        let mut expanded = HashSet::new();
        TreeItem::walk(items, |path, item| {
            if item.expanded && !item.is_leaf() {
                // 開いて始まる枝は、祖先も開いて見えるようにする。
                for depth in 1..=path.len() {
                    expanded.insert(path[..depth].to_vec());
                }
            }
        });
        *self.0.expanded.borrow_mut() = expanded;
        self.0.reload();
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
        self.clear_selection();
        self.0.mode.set(mode);
        self.0.native.setAllowsMultipleSelection(mode.is_multiple());
    }

    pub fn selection_mode(&self) -> SelectionMode {
        self.0.mode.get()
    }

    /// The path of the first selected item. `None` if nothing is selected.
    pub fn selected(&self) -> Option<Vec<usize>> {
        self.0.selection.borrow().first().cloned()
    }

    /// The paths of the selected items in the order the tree shows them, including
    /// items hidden inside collapsed branches.
    pub fn selection(&self) -> Vec<Vec<usize>> {
        self.0.selection.borrow().clone()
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
        self.0.mark(&path[..path.len().saturating_sub(1)], true);
        self.0.update_rows();
        // 行を組み立てている間は、表が並べている途中なので送れない。
        if self.0.building.get() {
            let (weak, path) = (self.0.this.clone(), path.to_vec());
            let generation = self.0.rows.generation();
            crate::main_thread::defer(self.0.view.mtm, move || {
                let tree = weak.upgrade().map(Tree);
                if let Some(tree) = tree.filter(|tree| tree.0.rows.generation() == generation) {
                    tree.scroll_to_item(&path);
                }
            });
            return;
        }
        if let Some(row) = self.0.row_of(path) {
            self.0.view.scroll_to(row);
        }
    }

    /// Selects one item without notifying.
    ///
    /// Passing an unselectable item ([`TreeItem::selectable`]) or a path that does not
    /// exist clears the selection. Items inside a collapsed branch are selected after
    /// their ancestors are expanded so they become visible.
    pub fn set_selected(&self, path: &[usize]) {
        self.set_selection(&[path.to_vec()]);
    }

    /// Replaces the selection without notifying. Paths that cannot be selected are
    /// left out, and the branches holding the rest are expanded.
    pub fn set_selection(&self, paths: &[Vec<usize>]) {
        let picked = self
            .0
            .mode
            .get()
            .normalize_paths(&self.0.items.borrow(), paths);
        for path in &picked {
            self.0.mark(&path[..path.len() - 1], true);
        }
        *self.0.selection.borrow_mut() = picked;
        self.0.update_rows();
        self.0.view.show_selection(&self.0.selected_rows());
    }

    /// Clears the selection without notifying.
    pub fn clear_selection(&self) {
        self.set_selection(&[]);
    }

    /// Selects one item through the same path as a user's selection (notifies).
    pub fn select(&self, path: &[usize]) {
        self.select_many(&[path.to_vec()]);
    }

    /// Replaces the selection through the same path as a user's selection
    /// (notifies).
    pub fn select_many(&self, paths: &[Vec<usize>]) {
        self.set_selection(paths);
        let first = self.selected().unwrap_or_default();
        self.0.on_select.with(|f| f(&first));
    }

    /// Called with the path of the first selected item when the selection changes.
    ///
    /// When the selection is cleared, it is called with an empty path.
    pub fn on_select(&self, f: impl FnMut(&[usize]) + 'static) {
        self.0.on_select.put(Box::new(f));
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
        self.0.mark(path, expanded);
        self.0.update_rows();
    }

    /// Expands through the same path as a user's action (notifies).
    pub fn expand(&self, path: &[usize]) {
        self.0.toggle(path, true);
    }

    /// Collapses through the same path as a user's action (notifies).
    pub fn collapse(&self, path: &[usize]) {
        self.0.toggle(path, false);
    }

    /// Expands every branch without notifying.
    pub fn expand_all(&self) {
        let mut branches = HashSet::new();
        TreeItem::walk(&self.0.items.borrow(), |path, item| {
            if !item.is_leaf() {
                branches.insert(path.to_vec());
            }
        });
        *self.0.expanded.borrow_mut() = branches;
        self.0.update_rows();
    }

    /// Collapses every branch without notifying.
    pub fn collapse_all(&self) {
        self.0.expanded.borrow_mut().clear();
        self.0.update_rows();
    }

    /// Called with the item's path and its new state when its expansion changes.
    pub fn on_expand(&self, f: impl FnMut(&[usize], bool) + 'static) {
        self.0.on_expand.put(Box::new(f));
    }

    /// The table. Public as a backend-specific escape hatch.
    pub fn native_table(&self) -> Retained<UITableView> {
        self.0.native.clone()
    }
}
