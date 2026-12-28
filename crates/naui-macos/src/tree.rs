//! Trees (AppKit).
//!
//! A single-column `NSOutlineView` placed in an `NSScrollView`. It is the same
//! control as Finder's sidebar and Xcode's navigators; disclosure triangles,
//! indentation, keyboard navigation (←→ to expand and collapse) and scrolling are
//! all done by AppKit.
//!
//! naui adds only three things: "answer the number of children and their
//! contents", "report items that cannot be selected" and "pass selection and
//! expansion to Rust closures".
//!
//! `NSOutlineView` identifies items by **object identity**, so one `NSObject` is
//! created per path (a sequence of child indices like `[0, 2]`) when it is first asked
//! for, and [`Nodes`] allows lookups in both directions.
//!
//! AppKit asks for the view of a row only when the row comes on screen, so nothing else
//! limits the rows here. The widgets [`Tree::set_row_builder`] builds live as long as the
//! cell they are in.
//!
//! Items made from widgets ([`TreeRow`]) are put in cells the same way as `List`
//! rows ([`crate::row_cell`]): the tree takes each widget when it is handed over, and a
//! new cell puts it in itself only if it is in an earlier cell of this tree or in no
//! parent.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use dispatch2::{DispatchQueue, MainThreadBound};
use naui_core::{
    finish_active_drag, keeps_hidden_selection, tree_drop_spots, DragData, Result,
    SelectionGesture, SelectionMode, TreeDragging, TreeDropAction, TreeDropMark, TreeDropSpot,
    TreeItem, TreeMove, TreePosition, TreeRowSource, VisibleItems,
};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly, Message};
use objc2_app_kit::{
    NSAnimationContext, NSApplication, NSControlTextEditingDelegate, NSDragOperation,
    NSDraggingInfo, NSDraggingSession, NSEventModifierFlags, NSEventType, NSOutlineView,
    NSOutlineViewDataSource, NSOutlineViewDelegate, NSOutlineViewDropOnItemIndex,
    NSPasteboardWriting, NSScrollView, NSTableColumn, NSTableColumnResizingOptions,
    NSTableViewColumnAutoresizingStyle, NSTableViewDataSource, NSTableViewDelegate,
    NSTableViewStyle, NSView,
};
use objc2_foundation::{
    NSArray, NSIndexSet, NSInteger, NSMutableIndexSet, NSNotification, NSPoint, NSString,
};

use crate::drag::{is_local, Prepared};
use crate::list::{cell_view, custom_cell_view, empty_cell_view, SelectionHandler, ROW_PADDING};
use crate::row_cell::CellOwner;
use crate::trampoline::SharedSlot;
use crate::widgets::Widget;

/// Only one column is used, so the identifier can be fixed.
const COLUMN_ID: &str = "naui.tree.column";

/// The `userInfo` key that expansion notifications use to carry which item they are
/// about (per the spec of `NSOutlineViewItemDidExpandNotification`).
const ITEM_KEY: &str = "NSObject";

/// Row heights. A tree row is either one line or two lines with secondary text.
///
/// **It is not automatic (`usesAutomaticRowHeights`).** When a branch that was
/// collapsed is expanded again, AppKit **also restores the expansion of the
/// branches inside it**. That restoration happens inside the delegate call for the
/// parent's expansion, so if building row views for automatic heights ran there
/// too, AppKit would warn about "re-entering inside the delegate" (it will become an
/// assertion in the future). There are only two kinds of rows, so the heights are
/// measured here.
///
/// Rows of widgets built when they come on screen ([`Tree::set_row_builder`]) are not
/// built to answer a height either: AppKit asks for the heights of many more rows than it
/// shows. The first item's height is the estimate for all of them, and a row found to
/// differ once built is corrected right after ([`TreeSource::queue_height`]).
#[derive(Clone, Copy)]
struct RowHeights {
    single: f64,
    double: f64,
}

impl RowHeights {
    /// Builds and measures one real cell of each kind. The content is just text and
    /// does not wrap ([`crate::list::cell_view`]), so the height does not depend on the
    /// string.
    fn measure(mtm: MainThreadMarker) -> Self {
        let probe = |detail| cell_view(mtm, "Ag", detail, true).fittingSize().height;
        Self {
            single: probe(None),
            double: probe(Some("Ag")),
        }
    }

    fn of(&self, has_detail: bool) -> f64 {
        match has_detail {
            true => self.double,
            false => self.single,
        }
    }
}

/// The widgets of items made from [`TreeRow`]s, by path.
type Contents = HashMap<Vec<usize>, Rc<dyn Widget>>;

/// One item to put in a tree, with a widget as its content.
///
/// [`TreeItem`] is a convenience API for trees that need only strings. To combine
/// icons, several labels, check boxes, buttons and so on, build the content with
/// `Grid` / `Stack` and wrap it in this type.
///
/// ```no_run
/// # use naui_macos::{TreeRow, Widget};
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

/// The closure notified with the path and the new expansion state.
type ExpandFn = dyn FnMut(&[usize], bool);

/// The handler notified when expansion changes. Called with the path and the new
/// state.
#[derive(Clone, Default)]
struct ExpandHandler(SharedSlot<ExpandFn>);

impl ExpandHandler {
    fn set(&self, f: impl FnMut(&[usize], bool) + 'static) {
        *self.0.borrow_mut() = Some(Box::new(f));
    }

    /// Takes out the closure only for the duration of the call (the same shape as
    /// `SelectionHandler`). Operating on the tree from inside the notification does not
    /// double-borrow.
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

/// How long AppKit may take to scroll to a row selected with a key (about 0.2 s).
const KEY_SCROLL: Duration = Duration::from_millis(500);

/// The mapping between paths and the objects passed to `NSOutlineView`.
///
/// `NSOutlineView` remembers expansion state and selection assuming "the same item
/// returns the same object", so the per-path objects are reused rather than
/// recreated.
#[derive(Default)]
struct Nodes {
    by_path: RefCell<HashMap<Vec<usize>, Retained<NSObject>>>,
    /// Paths looked up by object address. Maps items received by the delegate back.
    by_address: RefCell<HashMap<usize, Vec<usize>>>,
    /// The objects of the previous items, kept until AppKit has read the new ones.
    retired: RefCell<Vec<Retained<NSObject>>>,
}

impl Nodes {
    /// Forgets the objects of the previous items. AppKit may still ask about them until
    /// it reloads; they no longer map to a path.
    fn reset(&self) {
        self.by_address.borrow_mut().clear();
        let previous = std::mem::take(&mut *self.by_path.borrow_mut());
        self.retired.borrow_mut().extend(previous.into_values());
    }

    /// Gives every object the path its item has after `moved`. The objects stay, so AppKit
    /// keeps what it knows about their items (such as the branches it expanded under the
    /// drag).
    fn move_items(&self, moved: &TreeMove) {
        let mut by_path = self.by_path.borrow_mut();
        *by_path = by_path
            .drain()
            .map(|(path, object)| (moved.new_path(&path), object))
            .collect();
        *self.by_address.borrow_mut() = by_path
            .iter()
            .map(|(path, object)| (Retained::as_ptr(object) as usize, path.clone()))
            .collect();
    }

    /// AppKit has read the new items ([`Nodes::reset`]).
    fn settle(&self) {
        self.retired.borrow_mut().clear();
    }

    /// The object for the path, created if absent.
    fn object(&self, path: &[usize]) -> Retained<NSObject> {
        if let Some(object) = self.by_path.borrow().get(path) {
            return object.clone();
        }
        let object = NSObject::new();
        self.by_address
            .borrow_mut()
            .insert(Retained::as_ptr(&object) as usize, path.to_vec());
        self.by_path
            .borrow_mut()
            .insert(path.to_vec(), object.clone());
        object
    }

    /// Maps an item passed by AppKit back to a path.
    ///
    /// The root (`nil`) becomes the empty path.
    fn path(&self, item: Option<&AnyObject>) -> Option<Vec<usize>> {
        let Some(item) = item else {
            return Some(Vec::new());
        };
        self.by_address
            .borrow()
            .get(&(item as *const AnyObject as usize))
            .cloned()
    }
}

/// The state seen by the data source and delegate. Shared with the handle.
struct SourceState {
    items: Rc<RefCell<Vec<TreeItem>>>,
    nodes: Rc<Nodes>,
    handler: SelectionHandler,
    expand: ExpandHandler,
    /// The item being expanded or collapsed right now. Used to drop chained
    /// notifications.
    target: RefCell<Option<Vec<usize>>>,
    /// Whether AppKit is inside one expanding or collapsing operation
    /// ([`TreeSource::track`]).
    operating: Cell<bool>,
    /// Whether that operation covers every branch inside the item too (⌥).
    whole: Cell<bool>,
    /// The items remembered as expanded.
    ///
    /// AppKit **also remembers the expansion inside collapsed branches and restores it
    /// when expanded again** (the same as Finder). While collapsed, `isItemExpanded`
    /// returns `false`, so the expansion naui answers with is held here.
    expanded: Rc<RefCell<HashSet<Vec<usize>>>>,
    /// Stops notifications only while selection or expansion is being changed from
    /// code, since AppKit sends notifications even for `expandItem:` and
    /// `selectRowIndexes:`.
    silent: Rc<Cell<bool>>,
    /// The selected items as seen by naui (normalized, in tree order).
    ///
    /// AppKit **deselects the rows inside a branch when it is collapsed**, while naui
    /// keeps them selected but hidden (as GTK, Windows and the Web do). So the
    /// selection is held here, and written back to AppKit when the branch is
    /// expanded again ([`TreeSource::restore_selection`]).
    selection: Rc<RefCell<Vec<Vec<usize>>>>,
    mode: Rc<Cell<SelectionMode>>,
    /// Row heights. Measured once at creation.
    heights: RowHeights,
    /// Where the content of the rows comes from: the items' text or widgets.
    rows: Rc<TreeRowSource<Rc<dyn Widget>>>,
    /// Whether the app's function is building a row right now. AppKit is then in the
    /// middle of asking for that row, so it must not be reloaded.
    building: Rc<Cell<bool>>,
    /// The first item's widget, built to estimate the row height, until its row shows it.
    ready: RefCell<Option<Rc<dyn Widget>>>,
    /// The height assumed for rows not built yet. Only for built rows.
    estimate: Cell<f64>,
    /// The heights of the built rows that turned out to differ from the estimate.
    measured: RefCell<HashMap<Vec<usize>, f64>>,
    /// The rows whose new height AppKit has yet to be told.
    unsettled: RefCell<Vec<Vec<usize>>>,
    /// The item the user last selected with a key, and when. AppKit is still scrolling to
    /// it while the heights of the rows on the way are corrected.
    followed: RefCell<Option<(Vec<usize>, Instant)>>,
    /// The mark on the cells this tree makes for widgets ([`crate::row_cell`]).
    owner: CellOwner,
    drag: TreeDragging,
    prepared: Prepared<Vec<Vec<usize>>>,
    /// The tree, for moving the items when they are dropped. Set right after it is made.
    tree: RefCell<Weak<TreeInner>>,
}

impl SourceState {
    /// Updates the record of expansion.
    fn mark(&self, path: &[usize], expanded: bool) {
        let mut set = self.expanded.borrow_mut();
        match expanded {
            true => set.insert(path.to_vec()),
            false => set.remove(path),
        };
    }

    /// The object of the item at the path. `None` if there is no such item.
    fn node(&self, path: &[usize]) -> Option<Retained<NSObject>> {
        TreeItem::at(&self.items.borrow(), path)?;
        Some(self.nodes.object(path))
    }

    /// The row of the item at the path. `None` if it has none (an ancestor is collapsed).
    fn row_of(&self, outline: &NSOutlineView, path: &[usize]) -> Option<usize> {
        let node = self.node(path)?;
        usize::try_from(unsafe { outline.rowForItem(Some(&node)) }).ok()
    }

    /// Whether the item at the path has a row now (all its ancestors are expanded).
    fn is_shown(&self, outline: &NSOutlineView, path: &[usize]) -> bool {
        self.row_of(outline, path).is_some()
    }

    /// The widget of the item at the path, building it if the app passed a function.
    ///
    /// `None` if the items were replaced while building it. A widget that could not be
    /// built is `Some(None)`: its row stays empty.
    fn build(&self, path: &[usize]) -> Option<Option<Rc<dyn Widget>>> {
        let generation = self.rows.generation();
        let was_building = self.building.replace(true);
        let content = self.rows.row(path);
        self.building.set(was_building);
        if self.rows.generation() != generation {
            return None;
        }
        let content = content.and_then(Result::ok);
        // アプリが行を渡し直してから初めて組み立てた行は、中身をいまの親から
        // 引き取る。AppKit が出し直すための組み立てでは引き取らない。
        if let Some(content) = content.as_ref().filter(|_| self.rows.is_built()) {
            if self.rows.is_first(path) {
                crate::row_cell::claim(&content.native_view(), self.owner);
            }
        }
        Some(content)
    }

    /// The height of a row showing `content`. A widget the app has moved elsewhere
    /// leaves an empty row of one line.
    ///
    /// `fittingSize` reads only the constraints inside the widget, so it does not depend
    /// on the cell it is in.
    fn height_of(&self, content: &dyn Widget) -> f64 {
        let view = content.native_view();
        let single = self.heights.single;
        match self.owner.may_take(&view) {
            true => (view.fittingSize().height + ROW_PADDING * 2.0).max(single),
            false => single,
        }
    }

    /// Forgets the heights of the built rows and builds the first item to estimate them
    /// anew. Its widget is kept for when its row is shown.
    fn estimate_height(&self) {
        self.measured.borrow_mut().clear();
        self.unsettled.borrow_mut().clear();
        self.ready.take();
        self.estimate.set(self.heights.single);
        if !self.rows.is_built() || self.items.borrow().is_empty() {
            return;
        }
        if let Some(Some(content)) = self.build(&[0]) {
            self.estimate.set(self.height_of(&*content));
            self.ready.replace(Some(content));
        }
    }

    /// The height a built row is taken to have.
    fn built_height(&self, path: &[usize]) -> f64 {
        let measured = self.measured.borrow().get(path).copied();
        measured.unwrap_or(self.estimate.get())
    }

    /// The number of children of the item the path points at. The empty path points at
    /// the root.
    fn child_count(&self, path: &[usize]) -> usize {
        let items = self.items.borrow();
        match path.is_empty() {
            true => items.len(),
            false => TreeItem::at(&items, path).map_or(0, |item| item.children.len()),
        }
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "NauiTreeSource"]
    #[ivars = SourceState]
    struct TreeSource;

    unsafe impl NSObjectProtocol for TreeSource {}

    impl TreeSource {
        /// Hides the method that starts a drag while the items cannot be dragged. With
        /// it, a press on a text field inside a row also selects the row, whatever the
        /// method answers.
        #[unsafe(method(respondsToSelector:))]
        fn responds_to_selector(&self, selector: Sel) -> bool {
            let hidden = selector == sel!(outlineView:pasteboardWriterForItem:)
                && !self.ivars().drag.can_drag();
            !hidden && unsafe { msg_send![super(self), respondsToSelector: selector] }
        }
    }

    // NSOutlineViewDataSource / Delegate は NSTableView 側を継承している。
    unsafe impl NSTableViewDataSource for TreeSource {}
    unsafe impl NSControlTextEditingDelegate for TreeSource {}
    unsafe impl NSTableViewDelegate for TreeSource {}

    unsafe impl NSOutlineViewDataSource for TreeSource {
        #[unsafe(method(outlineView:numberOfChildrenOfItem:))]
        fn number_of_children(
            &self,
            _outline_view: &NSOutlineView,
            item: Option<&AnyObject>,
        ) -> NSInteger {
            let state = self.ivars();
            state
                .nodes
                .path(item)
                .map_or(0, |path| state.child_count(&path)) as NSInteger
        }

        // Retained を返すので `method_id`。所有権の扱いは objc2 が面倒を見る。
        #[unsafe(method_id(outlineView:child:ofItem:))]
        fn child_of_item(
            &self,
            _outline_view: &NSOutlineView,
            index: NSInteger,
            item: Option<&AnyObject>,
        ) -> Retained<AnyObject> {
            let state = self.ivars();
            let mut path = state.nodes.path(item).unwrap_or_default();
            path.push(usize::try_from(index).unwrap_or(0));
            let node = state.nodes.object(&path);
            // NSObject から AnyObject への付け替え。実体は同じオブジェクト。
            Retained::into_super(node)
        }

        #[unsafe(method(outlineView:isItemExpandable:))]
        fn is_item_expandable(&self, _outline_view: &NSOutlineView, item: &AnyObject) -> bool {
            let state = self.ivars();
            state
                .nodes
                .path(Some(item))
                .is_some_and(|path| state.child_count(&path) > 0)
        }

        /// What a row puts on the pasteboard when dragged. Rows that cannot be selected
        /// answer `nil`, so they cannot be dragged.
        #[unsafe(method_id(outlineView:pasteboardWriterForItem:))]
        fn pasteboard_writer_for_item(
            &self,
            _outline_view: &NSOutlineView,
            item: &AnyObject,
        ) -> Option<Retained<ProtocolObject<dyn NSPasteboardWriting>>> {
            self.writer_for_item(item)
        }

        #[unsafe(method(outlineView:draggingSession:willBeginAtPoint:forItems:))]
        fn dragging_will_begin(
            &self,
            _outline_view: &NSOutlineView,
            session: Option<&NSDraggingSession>,
            _screen_point: NSPoint,
            dragged_items: &NSArray,
        ) {
            self.begin_drag(session, dragged_items);
        }

        #[unsafe(method(outlineView:draggingSession:endedAtPoint:operation:))]
        fn dragging_ended(
            &self,
            _outline_view: &NSOutlineView,
            _session: Option<&NSDraggingSession>,
            _screen_point: NSPoint,
            _operation: NSDragOperation,
        ) {
            self.ivars().prepared.clear();
            self.ivars().drag.end();
        }

        // 浮いている枝を開くことと、端でのスクロールは AppKit がする。
        #[unsafe(method(outlineView:validateDrop:proposedItem:proposedChildIndex:))]
        fn validate_drop(
            &self,
            outline_view: &NSOutlineView,
            info: &ProtocolObject<dyn NSDraggingInfo>,
            item: Option<&AnyObject>,
            index: NSInteger,
        ) -> NSDragOperation {
            let spot = self.drop_at(outline_view, info, item, index);
            if spot.is_none() && !(is_local(info) && crate::drag::accepted_above(outline_view)) {
                return NSDragOperation::None;
            }
            crate::drag::show_feedback(outline_view, spot.is_some());
            if let Some((spot, _)) = spot {
                self.show_drop(outline_view, &spot);
            }
            NSDragOperation::Move
        }

        #[unsafe(method(outlineView:acceptDrop:item:childIndex:))]
        fn accept_drop(
            &self,
            outline_view: &NSOutlineView,
            info: &ProtocolObject<dyn NSDraggingInfo>,
            item: Option<&AnyObject>,
            index: NSInteger,
        ) -> bool {
            self.accept_items(outline_view, info, item, index)
        }
    }

    unsafe impl NSOutlineViewDelegate for TreeSource {
        #[unsafe(method_id(outlineView:viewForTableColumn:item:))]
        fn view_for_item(
            &self,
            outline_view: &NSOutlineView,
            _column: Option<&NSTableColumn>,
            item: &AnyObject,
        ) -> Option<Retained<NSView>> {
            // `?` は method_id の本体では使えないので、中身は関数へ分ける。
            self.build_cell(MainThreadMarker::from(self), outline_view, item)
        }

        // 高さは AppKit に測らせず、こちらが答える ([`RowHeights`])。
        #[unsafe(method(outlineView:heightOfRowByItem:))]
        fn height_of_row(&self, _outline_view: &NSOutlineView, item: &AnyObject) -> f64 {
            let state = self.ivars();
            match self.content_height(item) {
                Some(height) => height,
                None => state.heights.of(self.has_detail(item)),
            }
        }

        #[unsafe(method(outlineView:shouldSelectItem:))]
        fn should_select_item(&self, _outline_view: &NSOutlineView, item: &AnyObject) -> bool {
            let state = self.ivars();
            state
                .nodes
                .path(Some(item))
                .is_some_and(|path| TreeItem::selectable(&state.items.borrow(), &path))
        }

        #[unsafe(method(outlineViewSelectionDidChange:))]
        fn selection_did_change(&self, notification: &NSNotification) {
            let state = self.ivars();
            if state.silent.get() {
                return;
            }
            let Some(object) = notification.object() else {
                return;
            };
            let Ok(outline) = object.downcast::<NSOutlineView>() else {
                return;
            };
            self.follow_key(&outline);
            if self.take_native_selection(&outline) {
                let first = state
                    .selection
                    .borrow()
                    .first()
                    .cloned()
                    .unwrap_or_default();
                state.handler.emit(&first);
            }
        }

        // AppKit は枝を開閉すると、その中の枝の開閉も連鎖して通知してくる
        // (閉じるときは中から、開き直すときは元どおりに)。naui が通知するのは
        // **操作された枝 1 つ**だけなので、最初に来る Will で見分ける。開くときは
        // 親の Did が済んでから中の枝の Will が来るので、Did では終わりとせず、
        // 操作の終わりまで待つ ([`TreeSource::track`])。
        #[unsafe(method(outlineViewItemWillExpand:))]
        fn item_will_expand(&self, notification: &NSNotification) {
            self.remember_target(notification);
        }

        #[unsafe(method(outlineViewItemWillCollapse:))]
        fn item_will_collapse(&self, notification: &NSNotification) {
            self.remember_target(notification);
        }

        #[unsafe(method(outlineViewItemDidExpand:))]
        fn item_did_expand(&self, notification: &NSNotification) {
            // 開いて見えるようになった行へ、覚えている選択を書き戻す。連鎖して
            // 開き直された中の枝の分も含めて、来るたびに合わせる。
            if let Some(outline) = notification
                .object()
                .and_then(|object| object.downcast::<NSOutlineView>().ok())
            {
                self.restore_selection(&outline);
            }
            self.notify_expansion(notification, true);
        }

        #[unsafe(method(outlineViewItemDidCollapse:))]
        fn item_did_collapse(&self, notification: &NSNotification) {
            self.notify_expansion(notification, false);
        }
    }
);

impl TreeSource {
    fn new(mtm: MainThreadMarker, state: SourceState) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(state);
        unsafe { msg_send![super(this), init] }
    }

    fn writer_for_item(
        &self,
        item: &AnyObject,
    ) -> Option<Retained<ProtocolObject<dyn NSPasteboardWriting>>> {
        let state = self.ivars();
        if !state.drag.can_drag() {
            return None;
        }
        let path = state.nodes.path(Some(item))?;
        let items = self.grabbed(&path);
        // 選ばれた枝の中の項目は、枝といっしょに動く。
        let nth = items.iter().position(|other| *other == path)?;
        let data = self.data_of(&items);
        if data.is_none() && !state.drag.is_reorderable() {
            return None;
        }
        Some(crate::drag::writer(data.as_ref(), nth))
    }

    /// The items that go along when the user grabs the one at `path`.
    fn grabbed(&self, path: &[usize]) -> Vec<Vec<usize>> {
        let state = self.ivars();
        TreeDragging::grabbed(&state.items.borrow(), &state.selection.borrow(), path)
    }

    /// The data the app attaches to `items`, asked once for each drag.
    fn data_of(&self, items: &Vec<Vec<usize>>) -> Option<DragData> {
        let state = self.ivars();
        state
            .prepared
            .data(MainThreadMarker::from(self), items, || {
                state.drag.rows.data_of(items)
            })
    }

    fn begin_drag(&self, session: Option<&NSDraggingSession>, dragged: &NSArray) {
        let state = self.ivars();
        let Some(path) = dragged
            .iter()
            .find_map(|item| state.nodes.path(Some(&item)))
        else {
            return;
        };
        let items = self.grabbed(&path);
        let data = self.data_of(&items);
        crate::drag::match_files(session, data.as_ref(), items.len());
        state.drag.begin_with(items, data);
    }

    /// Where a drop AppKit proposes would land and what it would do. When the item in
    /// the middle of whose row the pointer is does not take it, the nearer edge is tried.
    fn drop_at(
        &self,
        outline: &NSOutlineView,
        info: &ProtocolObject<dyn NSDraggingInfo>,
        item: Option<&AnyObject>,
        index: NSInteger,
    ) -> Option<(TreeDropSpot, TreeDropAction)> {
        let state = self.ivars();
        if !is_local(info) || !state.drag.takes_part() {
            return None;
        }
        let path = state.nodes.path(item)?;
        let row = item.and_then(|_| state.row_of(outline, &path));
        let spots = match (usize::try_from(index), row) {
            (Err(_), Some(row)) => {
                let shown = VisibleItems::new(&state.items.borrow(), |path| {
                    state.expanded.borrow().contains(path)
                });
                let rect = outline.rectOfRow(row as NSInteger);
                let point = outline.convertPoint_fromView(info.draggingLocation(), None);
                let fraction = (point.y - rect.origin.y) / rect.size.height.max(1.0);
                // 中へ落とすと AppKit が決めた場所なので、端とは読ませない。
                let fraction = fraction.clamp(0.26, 0.74);
                tree_drop_spots(
                    &state.items.borrow(),
                    &shown,
                    Some(row),
                    fraction,
                    path.len(),
                )
            }
            (index, _) => {
                let count = state.child_count(&path);
                // 行の下の余白は、いちばん上の段の末尾。
                let index = index.map_or(count, |index| index.min(count));
                let level = path.len() + 1;
                vec![TreeDropSpot {
                    position: TreePosition::new(path, index),
                    // 線は AppKit が引くので、行の番号は使わない。
                    mark: TreeDropMark::Line { gap: 0, level },
                }]
            }
        };
        let proposals = state.drag.proposals(&state.items.borrow(), spots);
        state.drag.choose(proposals)
    }

    /// Has AppKit draw the place `spot` stands for.
    fn show_drop(&self, outline: &NSOutlineView, spot: &TreeDropSpot) {
        let parent = self.ivars().node(&spot.position.parent);
        let index = match spot.mark {
            TreeDropMark::Row(_) => NSOutlineViewDropOnItemIndex as NSInteger,
            TreeDropMark::Line { .. } => spot.position.index as NSInteger,
        };
        let parent = parent.as_deref().map(|node| node as &AnyObject);
        unsafe { outline.setDropItem_dropChildIndex(parent, index) };
    }

    /// Takes the drop, or passes it on to the widgets around the tree.
    fn accept_items(
        &self,
        outline: &NSOutlineView,
        info: &ProtocolObject<dyn NSDraggingInfo>,
        item: Option<&AnyObject>,
        index: NSInteger,
    ) -> bool {
        let Some((spot, action)) = self.drop_at(outline, info, item, index) else {
            return is_local(info) && crate::drag::drop_above(outline);
        };
        finish_active_drag();
        match action {
            TreeDropAction::Move(moved) => {
                let tree = self.ivars().tree.borrow().upgrade();
                tree.is_some_and(|inner| {
                    Tree(inner).apply_move(&moved, true);
                    true
                })
            }
            TreeDropAction::Data(data) => {
                self.ivars().drag.rows.target.deliver(&data, &spot.position)
            }
        }
    }

    /// Builds the view for one item.
    fn build_cell(
        &self,
        mtm: MainThreadMarker,
        outline: &NSOutlineView,
        item: &AnyObject,
    ) -> Option<Retained<NSView>> {
        let state = self.ivars();
        let path = state.nodes.path(Some(item))?;
        if state.rows.holds_widgets() {
            let ready = match path.as_slice() {
                [0] => state.ready.take(),
                _ => None,
            };
            let content = match ready {
                Some(content) => Some(content),
                None => state.build(&path)?,
            };
            let Some(content) = content else {
                return Some(empty_cell_view(mtm, state.owner));
            };
            let height = state.height_of(&*content);
            if state.rows.is_built() && (height - state.built_height(&path)).abs() >= 0.5 {
                state.measured.borrow_mut().insert(path.clone(), height);
                self.queue_height(outline, path);
            }
            let cell = custom_cell_view(mtm, &*content, Some(height), state.owner);
            // 組み立てた中身は、ほかに持つ者がいない。セルが画面にあるあいだ生かす。
            if state.rows.is_built() {
                crate::row_cell::keep_in_cell(&cell, content);
            }
            return Some(cell);
        }
        let items = state.items.borrow();
        let node = TreeItem::at(&items, &path)?;
        // 選べるかどうかは祖先まで見て決まる。淡い見た目もそれにそろえる。
        let enabled = TreeItem::selectable(&items, &path);
        Some(cell_view(mtm, &node.label, node.detail.as_deref(), enabled))
    }

    /// Tells AppKit the new height of a row once it has finished asking for the row.
    /// Changing heights from inside the delegate is a re-entrancy.
    fn queue_height(&self, outline: &NSOutlineView, path: Vec<usize>) {
        let mut unsettled = self.ivars().unsettled.borrow_mut();
        unsettled.push(path);
        if unsettled.len() > 1 {
            return;
        }
        drop(unsettled);
        let mtm = MainThreadMarker::from(self);
        let bound = MainThreadBound::new((self.retain(), outline.retain()), mtm);
        DispatchQueue::main().exec_async(move || {
            // メインキューの仕事はメインスレッドで走る。
            let mtm = MainThreadMarker::new().expect("called outside the main queue");
            let (source, outline) = bound.into_inner(mtm);
            source.settle_heights(&outline);
        });
    }

    /// Remembers the item selected with a key, to finish the scroll that correcting
    /// heights interrupts.
    fn follow_key(&self, outline: &NSOutlineView) {
        let state = self.ivars();
        let event = NSApplication::sharedApplication(MainThreadMarker::from(self)).currentEvent();
        let by_key = event.is_some_and(|event| event.r#type() == NSEventType::KeyDown);
        let item = by_key
            .then(|| outline.itemAtRow(outline.selectedRow()))
            .flatten();
        let path = item.and_then(|item| state.nodes.path(Some(&item)));
        *state.followed.borrow_mut() = path.map(|path| (path, Instant::now()));
    }

    /// Tells AppKit the heights waiting in [`SourceState::unsettled`].
    ///
    /// The rows the user sees stay where they are on screen: when a row scrolled in at
    /// the top turns out taller, it grows upwards.
    fn settle_heights(&self, outline: &NSOutlineView) {
        let state = self.ivars();
        let rows = NSMutableIndexSet::new();
        for path in state.unsettled.take() {
            if let Some(row) = state.row_of(outline, &path) {
                rows.addIndex(row);
            }
        }
        if rows.count() == 0 {
            return;
        }
        // 高さの変わらない行のうち一番上のものを基準にする。全部変わるなら先頭の行。
        let visible = outline.rowsInRect(outline.visibleRect());
        let anchor = (visible.location..visible.end())
            .find(|row| !rows.containsIndex(*row))
            .or((visible.length > 0).then_some(visible.location));
        let top = |row: usize| outline.rectOfRow(row as NSInteger).origin.y;
        let before = anchor.map(top);
        // 見積もりとの差を直すだけなので、動かして見せない。
        NSAnimationContext::beginGrouping();
        NSAnimationContext::currentContext().setDuration(0.0);
        outline.noteHeightOfRowsWithIndexesChanged(&rows);
        NSAnimationContext::endGrouping();
        let shift = anchor
            .map(top)
            .zip(before)
            .map_or(0.0, |(now, was)| now - was);
        if let Some(scroll) = outline.enclosingScrollView().filter(|_| shift != 0.0) {
            let clip = scroll.contentView();
            let origin = clip.bounds().origin;
            clip.scrollToPoint(objc2_foundation::NSPoint::new(origin.x, origin.y + shift));
            scroll.reflectScrolledClipView(&clip);
        }
        // 矢印キーのスクロールは AppKit が動かして見せていて、上で止めてしまう。行き先も
        // 見積もりの高さで決めている。後からホイールで離れたときは引き戻さない。
        let followed = state.followed.borrow().clone();
        if let Some((path, _)) = followed.filter(|(_, at)| at.elapsed() < KEY_SCROLL) {
            if let Some(row) = state.row_of(outline, &path) {
                outline.scrollRowToVisible(row as NSInteger);
            }
        }
    }

    /// Scrolls until the whole row is visible. The rows around it may be built only
    /// now, and their heights move it.
    fn reveal(&self, outline: &NSOutlineView, path: &[usize]) {
        let state = self.ivars();
        // 並べるたびに新しい行が見えることがある。ふつうは 2 回で落ち着く。
        for _ in 0..8 {
            let Some(row) = state.row_of(outline, path) else {
                return;
            };
            outline.scrollRowToVisible(row as NSInteger);
            outline.layoutSubtreeIfNeeded();
            if state.unsettled.borrow().is_empty() {
                return;
            }
            self.settle_heights(outline);
        }
    }

    /// The height of the row of an item made from a widget. `None` for text items.
    ///
    /// For widgets that already exist it is measured each time AppKit asks, rather than by
    /// AppKit from the cell ([`RowHeights`] explains why).
    fn content_height(&self, item: &AnyObject) -> Option<f64> {
        let state = self.ivars();
        if !state.rows.holds_widgets() {
            return None;
        }
        let path = state.nodes.path(Some(item))?;
        if state.rows.is_built() {
            return Some(state.built_height(&path));
        }
        let content = state.rows.row(&path)?.ok()?;
        Some(state.height_of(&*content))
    }

    /// Whether the item has secondary text (= becomes two lines).
    fn has_detail(&self, item: &AnyObject) -> bool {
        let state = self.ivars();
        let Some(path) = state.nodes.path(Some(item)) else {
            return false;
        };
        let items = state.items.borrow();
        TreeItem::at(&items, &path).is_some_and(|item| item.detail.is_some())
    }

    /// Takes in a selection the user changed on the AppKit side. Returns whether naui's
    /// selection changed (whether to notify).
    ///
    /// - When rows disappear only because their branch was collapsed, nothing has
    ///   changed for naui: they stay selected while hidden.
    /// - With ⌘ held (adding or removing), hidden selected items are kept along with
    ///   what AppKit selected.
    /// - Otherwise (a plain click, an arrow key or a ⇧ range) the selection is made
    ///   anew, hidden items dropped, as GTK's `GtkListBox` does. This is the same rule
    ///   as for rows outside the window of a long `List` ([`keeps_hidden_selection`]).
    fn take_native_selection(&self, outline: &NSOutlineView) -> bool {
        let state = self.ivars();
        let native = selected_paths(outline, &state.nodes);
        let before = state.selection.borrow().clone();
        let removed_only_hidden = native.iter().all(|path| before.contains(path))
            && before
                .iter()
                .filter(|path| !native.contains(path))
                .all(|path| !state.is_shown(outline, path));
        if removed_only_hidden && native.len() < before.len() {
            return false;
        }
        let (shown, hidden): (Vec<_>, Vec<_>) = before
            .into_iter()
            .partition(|path| state.is_shown(outline, path));
        let gesture = current_gesture(MainThreadMarker::from(self));
        let mut picked = native;
        if state.mode.get().is_multiple() && keeps_hidden_selection(&shown, &picked, gesture) {
            picked.extend(hidden);
        }
        let picked = state
            .mode
            .get()
            .normalize_paths(&state.items.borrow(), &picked);
        *state.selection.borrow_mut() = picked;
        true
    }

    /// Writes the remembered selection back to the rows AppKit shows now (without
    /// notifying). Only when they differ, since AppKit notifies even for the same
    /// selection.
    fn restore_selection(&self, outline: &NSOutlineView) {
        let state = self.ivars();
        let wanted = selection_rows(outline, state, &state.selection.borrow());
        let current = outline.selectedRowIndexes();
        if current.isEqualToIndexSet(&wanted) {
            return;
        }
        let previous = state.silent.replace(true);
        outline.selectRowIndexes_byExtendingSelection(&wanted, false);
        state.silent.set(previous);
    }

    /// Remembers the item about to be expanded or collapsed. Only the first in a chain
    /// is the item that was operated on.
    fn remember_target(&self, notification: &NSNotification) {
        let state = self.ivars();
        if state.target.borrow().is_some() {
            return;
        }
        *state.target.borrow_mut() = notified_path(state, notification);
    }

    /// Takes in an expansion notification.
    ///
    /// Which item was expanded (collapsed) comes in `userInfo`. Inner branches that
    /// expand as part of a chain are only recorded: they reopen as they were, or open for
    /// the first time with ⌥. Inner branches that collapse with their parent stay
    /// remembered as expanded, except with ⌥, where AppKit forgets them too.
    fn notify_expansion(&self, notification: &NSNotification, expanded: bool) {
        let state = self.ivars();
        let Some(path) = notified_path(state, notification) else {
            return;
        };
        let is_target = state.target.borrow().as_deref() == Some(path.as_slice());
        if expanded || is_target || state.whole.get() {
            state.mark(&path, expanded);
        }
        // 操作の区切りが分からない経路で届いたときは、ここで終わりとみなす。
        if is_target && !state.operating.get() {
            self.finish_operation(expanded);
        }
    }

    /// Runs one operation of AppKit that expands or collapses an item, and notifies once
    /// when all of its chain is done.
    fn track(&self, expanded: bool, whole: bool, operate: impl FnOnce()) {
        let state = self.ivars();
        if state.operating.replace(true) {
            return operate();
        }
        state.whole.set(whole);
        operate();
        state.whole.set(false);
        state.operating.set(false);
        self.finish_operation(expanded);
    }

    /// Passes the item that was operated on, if any, to the Rust closure.
    fn finish_operation(&self, expanded: bool) {
        let state = self.ivars();
        let target = state.target.take();
        if let Some(path) = target.filter(|_| !state.silent.get()) {
            state.expand.emit(&path, expanded);
        }
    }
}

define_class!(
    /// The outline view of a [`Tree`]. AppKit expands and collapses items through these
    /// two methods for the triangles and the arrow keys as well, so they tell where one
    /// operation of the user begins and ends.
    #[unsafe(super(NSOutlineView))]
    #[thread_kind = MainThreadOnly]
    #[name = "NauiOutlineView"]
    struct OutlineView;

    impl OutlineView {
        #[unsafe(method(expandItem:expandChildren:))]
        fn expand_item(&self, item: Option<&AnyObject>, whole: bool) {
            self.track(true, whole, || unsafe {
                msg_send![super(self), expandItem: item, expandChildren: whole]
            });
        }

        #[unsafe(method(collapseItem:collapseChildren:))]
        fn collapse_item(&self, item: Option<&AnyObject>, whole: bool) {
            self.track(false, whole, || unsafe {
                msg_send![super(self), collapseItem: item, collapseChildren: whole]
            });
        }
    }
);

impl OutlineView {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        unsafe { msg_send![Self::alloc(mtm), init] }
    }

    /// [`TreeSource::track`] of the tree's delegate.
    fn track(&self, expanded: bool, whole: bool, operate: impl FnOnce()) {
        let delegate = unsafe { self.delegate() };
        let source = delegate
            .as_deref()
            .and_then(|delegate| AsRef::<AnyObject>::as_ref(delegate).downcast_ref::<TreeSource>());
        match source {
            Some(source) => source.track(expanded, whole, operate),
            None => operate(),
        }
    }
}

/// The path of the item carried by the expansion notification.
fn notified_path(state: &SourceState, notification: &NSNotification) -> Option<Vec<usize>> {
    let info = notification.userInfo()?;
    let key = NSString::from_str(ITEM_KEY);
    let item = info.objectForKey(key.as_ref())?;
    state.nodes.path(Some(&item))
}

/// The paths of the rows AppKit has selected, from the top (only visible rows).
fn selected_paths(outline: &NSOutlineView, nodes: &Nodes) -> Vec<Vec<usize>> {
    let rows = outline.selectedRowIndexes();
    let mut paths = Vec::new();
    let mut row = rows.firstIndex();
    while row != objc2_foundation::NSNotFound as usize {
        if let Some(path) = outline
            .itemAtRow(row as NSInteger)
            .and_then(|item| nodes.path(Some(&item)))
        {
            paths.push(path);
        }
        row = rows.indexGreaterThanIndex(row);
    }
    paths
}

/// The rows of the selected items that are visible now. Hidden ones have no row.
fn selection_rows(
    outline: &NSOutlineView,
    state: &SourceState,
    selection: &[Vec<usize>],
) -> Retained<NSIndexSet> {
    let set = NSMutableIndexSet::new();
    for path in selection {
        if let Some(row) = state.row_of(outline, path) {
            set.addIndex(row);
        }
    }
    Retained::into_super(set)
}

/// How the event AppKit is handling now changes the selection, read from its
/// modifier keys as `NSTableView` reads them (⇧ takes precedence, as on Windows).
/// `Unknown` when no click or key is being handled.
fn current_gesture(mtm: MainThreadMarker) -> SelectionGesture {
    let Some(event) = NSApplication::sharedApplication(mtm).currentEvent() else {
        return SelectionGesture::Unknown;
    };
    let pointer_or_key = matches!(
        event.r#type(),
        NSEventType::LeftMouseDown
            | NSEventType::LeftMouseUp
            | NSEventType::LeftMouseDragged
            | NSEventType::KeyDown
    );
    if !pointer_or_key {
        return SelectionGesture::Unknown;
    }
    let flags = event.modifierFlags();
    if flags.contains(NSEventModifierFlags::Shift) {
        SelectionGesture::Extend
    } else if flags.contains(NSEventModifierFlags::Command) {
        SelectionGesture::Toggle
    } else {
        SelectionGesture::Plain
    }
}

struct TreeInner {
    /// The view visible from outside. The tree is one widget together with this scroll
    /// view.
    scroll: Retained<NSScrollView>,
    outline: Retained<NSOutlineView>,
    items: Rc<RefCell<Vec<TreeItem>>>,
    nodes: Rc<Nodes>,
    handler: SelectionHandler,
    expand: ExpandHandler,
    /// The expansion state as seen by naui (the same as [`SourceState::expanded`]).
    expanded: Rc<RefCell<HashSet<Vec<usize>>>>,
    silent: Rc<Cell<bool>>,
    /// The selection as seen by naui (the same as [`SourceState::selection`]).
    selection: Rc<RefCell<Vec<Vec<usize>>>>,
    mode: Rc<Cell<SelectionMode>>,
    /// Where the content of the rows comes from (the same as [`SourceState::rows`]).
    rows: Rc<TreeRowSource<Rc<dyn Widget>>>,
    owner: CellOwner,
    /// Delegates and data sources are weak references, so they are held.
    source: Retained<TreeSource>,
}

/// A list whose nested items can be expanded and collapsed (NSOutlineView).
///
/// Items are referred to by the sequence of child indices from the root (a path).
/// `[0, 2]` is "the third child of the first root", and an empty path means "no
/// selection".
///
/// Inside is a single-column `NSOutlineView` in an `NSScrollView`, and
/// [`Widget::native_view`] returns that scroll view. **A scroll view has no height
/// that fits its contents**, so set the height with `set_sizing`.
#[derive(Clone)]
pub struct Tree(Rc<TreeInner>);

impl Widget for Tree {
    fn native_view(&self) -> Retained<NSView> {
        let view: &NSView = self.0.scroll.as_ref();
        view.retain()
    }
    fn boxed_clone(&self) -> Box<dyn Widget> {
        Box::new(self.clone())
    }
}

crate::widgets::impl_sizing!(Tree);

impl Tree {
    pub(crate) fn new(mtm: MainThreadMarker) -> Self {
        let outline = OutlineView::new(mtm).into_super();
        outline.setStyle(NSTableViewStyle::Inset);
        outline.setHeaderView(None);
        outline.setAllowsMultipleSelection(false);
        // 単一選択でも「何も選ばれていない」状態を持てるようにする。
        outline.setAllowsEmptySelection(true);
        outline.setColumnAutoresizingStyle(
            NSTableViewColumnAutoresizingStyle::UniformColumnAutoresizingStyle,
        );
        // 行の高さは `outlineView:heightOfRowByItem:` で答える ([`RowHeights`])。
        outline.setUsesAutomaticRowHeights(false);

        let column = NSTableColumn::initWithIdentifier(
            NSTableColumn::alloc(mtm),
            &NSString::from_str(COLUMN_ID),
        );
        column.setResizingMask(NSTableColumnResizingOptions::AutoresizingMask);
        outline.addTableColumn(&column);
        // 開閉の三角と段付けを出す列。指定しないとどこにも三角が出ない。
        unsafe { outline.setOutlineTableColumn(Some(&column)) };

        let items: Rc<RefCell<Vec<TreeItem>>> = Rc::new(RefCell::new(Vec::new()));
        let nodes = Rc::new(Nodes::default());
        let handler = SelectionHandler::default();
        let expand = ExpandHandler::default();
        let expanded: Rc<RefCell<HashSet<Vec<usize>>>> = Rc::new(RefCell::new(HashSet::new()));
        let silent = Rc::new(Cell::new(false));
        let selection: Rc<RefCell<Vec<Vec<usize>>>> = Rc::new(RefCell::new(Vec::new()));
        let mode = Rc::new(Cell::new(SelectionMode::Single));
        let rows: Rc<TreeRowSource<Rc<dyn Widget>>> = Rc::default();
        let heights = RowHeights::measure(mtm);
        let owner = CellOwner::new();
        let source = TreeSource::new(
            mtm,
            SourceState {
                items: items.clone(),
                nodes: nodes.clone(),
                handler: handler.clone(),
                expand: expand.clone(),
                target: RefCell::new(None),
                operating: Cell::new(false),
                whole: Cell::new(false),
                expanded: expanded.clone(),
                silent: silent.clone(),
                selection: selection.clone(),
                mode: mode.clone(),
                heights,
                rows: rows.clone(),
                building: Rc::default(),
                ready: RefCell::new(None),
                estimate: Cell::new(heights.single),
                measured: RefCell::default(),
                unsettled: RefCell::default(),
                followed: RefCell::default(),
                owner,
                drag: TreeDragging::default(),
                prepared: Prepared::default(),
                tree: RefCell::default(),
            },
        );
        unsafe {
            outline.setDataSource(Some(ProtocolObject::from_ref(&*source)));
            outline.setDelegate(Some(ProtocolObject::from_ref(&*source)));
        }

        let scroll = NSScrollView::new(mtm);
        scroll.setHasVerticalScroller(true);
        scroll.setDocumentView(Some(&outline));

        // データを付けるまでは、ほかのアプリへ出さない (同じアプリの中の並べ替えだけ)。
        outline.setDraggingSourceOperationMask_forLocal(NSDragOperation::None, false);
        outline.setDraggingSourceOperationMask_forLocal(NSDragOperation::Move, true);

        let inner = Rc::new(TreeInner {
            scroll,
            outline,
            items,
            nodes,
            handler,
            expand,
            expanded,
            silent,
            selection,
            mode,
            rows,
            owner,
            source,
        });
        inner.source.ivars().tree.replace(Rc::downgrade(&inner));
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
            crate::row_cell::claim(&content.native_view(), self.0.owner);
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
    /// # use naui_macos::{Tree, TreeRow, Ui};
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
        self.0.source.ivars().estimate_height();
        self.show_items();
    }

    /// Replaces the items and shows them anew. Where their content comes from has been
    /// set already.
    fn load(&self, items: &[TreeItem]) {
        *self.0.items.borrow_mut() = items.to_vec();
        self.0.nodes.reset();
        self.0.selection.borrow_mut().clear();
        let mut expanded = HashSet::new();
        TreeItem::walk(items, |path, item| {
            if item.expanded && !item.is_leaf() {
                // 開くと祖先も開く ([`Tree::set_expanded`] と同じ)。
                expanded.extend((1..=path.len()).map(|depth| path[..depth].to_vec()));
            }
        });
        *self.0.expanded.borrow_mut() = expanded;
        let generation = self.0.rows.generation();
        self.0.source.ivars().estimate_height();
        // 見積もりのための組み立ての中で差し替えられたら、そちらがもう見せている。
        if self.0.rows.generation() == generation {
            self.show_items();
        }
    }

    /// Makes AppKit read the items again, and applies the expansion and the selection
    /// naui remembers.
    fn show_items(&self) {
        // AppKit が行を聞いている最中には読み直せない (再入の警告になる)。
        if self.is_building() {
            self.after_building(Tree::show_items);
            return;
        }
        self.without_notifying(|this| {
            this.0.outline.reloadData();
            this.0.nodes.settle();
            // 閉じた枝の中の開閉は AppKit が覚えるが、閉じた枝の中へ移ってきた項目の
            // 分は忘れている。その枝もいったん開き、中を開いてから閉じ直す。
            let expanded = this.0.expanded.borrow().clone();
            let closed: BTreeSet<Vec<usize>> = expanded
                .iter()
                .flat_map(|path| (1..path.len()).map(|depth| path[..depth].to_vec()))
                .filter(|path| !expanded.contains(path))
                .collect();
            // 親が先に来る順に開く。
            let opening: BTreeSet<_> = expanded.iter().chain(&closed).collect();
            for path in opening {
                this.expand_native(path);
            }
            for path in closed.iter().rev() {
                if let Some(node) = this.0.source.ivars().node(path) {
                    unsafe { this.0.outline.collapseItem(Some(&node)) };
                }
            }
            this.0.source.restore_selection(&this.0.outline);
        });
    }

    /// Whether the app's function that builds a row is running.
    fn is_building(&self) -> bool {
        self.0.source.ivars().building.get()
    }

    /// Runs `f` once the row being built is finished, unless the items have been replaced
    /// by then.
    fn after_building(&self, f: impl FnOnce(&Tree) + 'static) {
        let mtm = MainThreadMarker::from(&*self.0.outline);
        let generation = self.0.rows.generation();
        let bound = MainThreadBound::new((Rc::downgrade(&self.0), f), mtm);
        DispatchQueue::main().exec_async(move || {
            // メインキューの仕事はメインスレッドで走る。
            let mtm = MainThreadMarker::new().expect("called outside the main queue");
            let (inner, f) = bound.into_inner(mtm);
            if let Some(inner) = inner.upgrade() {
                if inner.rows.generation() == generation {
                    f(&Tree(inner));
                }
            }
        });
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
        self.0
            .outline
            .setAllowsMultipleSelection(mode.is_multiple());
        self.clear_selection();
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
        if self.is_building() {
            let path = path.to_vec();
            self.after_building(move |tree| tree.scroll_to_item(&path));
            return;
        }
        // 開くと AppKit が開閉を知らせてくるので、ここでは通知を止める。
        self.without_notifying(|this| {
            this.apply_expanded(&path[..path.len().saturating_sub(1)], true)
        });
        self.0.source.reveal(&self.0.outline, path);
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
        self.without_notifying(|this| this.apply_selection(paths));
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
        // AppKit は同じ項目を選び直すとデリゲートを呼ばない。
        // 通知の回数をそろえるため、ここで 1 回だけ出す。
        self.set_selection(paths);
        let first = self.selected().unwrap_or_default();
        self.0.handler.emit(&first);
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
        self.without_notifying(|this| this.apply_expanded(path, expanded));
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
        self.without_notifying(|this| {
            let items = this.0.items.borrow().clone();
            TreeItem::walk(&items, |path, item| {
                if !item.is_leaf() {
                    this.apply_expanded(path, true);
                }
            });
        });
    }

    /// Collapses every branch without notifying.
    pub fn collapse_all(&self) {
        self.without_notifying(|this| {
            let mut branches: Vec<_> = this.0.expanded.borrow().iter().cloned().collect();
            branches.sort_unstable();
            // 子から先に閉じる。親を先に閉じると、その中の枝は
            // AppKit から見えないままになり、開き直したときに戻ってしまう。
            for path in branches.iter().rev() {
                this.apply_expanded(path, false);
            }
        });
    }

    /// Called with the item's path and its new state when its expansion changes.
    pub fn on_expand(&self, f: impl FnMut(&[usize], bool) + 'static) {
        self.0.expand.set(f);
    }

    /// The inner `NSOutlineView`. Public as a backend-specific escape hatch.
    pub fn native_outline_view(&self) -> Retained<NSOutlineView> {
        self.0.outline.clone()
    }

    /// Lets the user move the items by dragging them within this tree: to another place
    /// among their siblings, or into another branch. Off by default.
    ///
    /// This is `NSOutlineView`'s own drag and drop. The user drags an item, or the
    /// selection when the item pressed is selected. Between two rows the items land
    /// there, where AppKit draws a line, and in the middle of a row **into** it, after
    /// its last child, where the row is highlighted. AppKit scrolls while the pointer is
    /// near an edge, and a
    /// collapsed branch expands while the drag rests on it ([`Tree::on_expand`] is
    /// called). Items cannot be dropped into themselves, and those that cannot be
    /// selected cannot be dragged. naui moves the items when they are dropped
    /// ([`Tree::on_reorder`]).
    ///
    /// A leaf takes items too and becomes a branch, since an empty folder is a leaf as
    /// well. Say which items take others with [`Tree::set_reorder_filter`].
    pub fn set_reorderable(&self, reorderable: bool) {
        self.changing_drag(|drag| drag.set_reorderable(reorderable));
        self.register_for_drops();
    }

    pub fn is_reorderable(&self) -> bool {
        self.0.source.ivars().drag.is_reorderable()
    }

    /// Decides which moves the user can make. It is asked while the drag is over the
    /// tree, and a place it returns `false` for is not offered. Every move is allowed by
    /// default. [`Tree::move_items`] does not ask it.
    pub fn set_reorder_filter(&self, f: impl Fn(&TreeMove) -> bool + 'static) {
        self.0.source.ivars().drag.set_filter(f);
    }

    /// Called after the user moved items by dragging them ([`Tree::set_reorderable`]).
    ///
    /// The selection and the expansion have followed the items ([`Tree::on_select`] is
    /// not called). Move the app's data the same way with [`TreeMove::apply`]; the rows
    /// on screen are built again once this returns, and for rows from
    /// [`Tree::set_row_builder`] they read it.
    pub fn on_reorder(&self, f: impl FnMut(&TreeMove) + 'static) {
        self.0.source.ivars().drag.set_on_reorder(f);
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
        if let Some(moved) = moved.filter(|moved| self.0.source.ivars().drag.allows(moved)) {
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
        self.0.source.ivars().prepared.clear();
        self.changing_drag(|drag| drag.rows.set_source(f));
        crate::drag::allow_leaving(&self.0.outline);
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
        self.0.source.ivars().drag.rows.target.set(accepts, f);
        self.register_for_drops();
    }

    /// The data dragging the items at `paths` would carry ([`Tree::set_item_drag`]), for
    /// tests and automation. Items that cannot be selected are left out.
    pub fn item_drag_data(&self, paths: &[Vec<usize>]) -> Option<DragData> {
        let moved = TreeMove::new(self.draggable_items(paths), TreePosition::default());
        (!moved.items.is_empty())
            .then(|| self.0.source.ivars().drag.rows.data_of(&moved.items))
            .flatten()
    }

    /// Drops `data` at `to` through the same path as the user's drop
    /// ([`Tree::on_item_drop`]). `false` if it is refused or `to` does not exist.
    pub fn drop_data_at(&self, data: &DragData, to: &TreePosition) -> bool {
        let to = to.within(&self.0.items.borrow());
        to.is_some_and(|to| self.0.source.ivars().drag.rows.target.deliver(data, &to))
    }

    /// Changes how the items are dragged. `NSOutlineView` asks what the data source
    /// answers only when it is set, so it is set again when dragging starts or stops
    /// being possible.
    fn changing_drag(&self, change: impl FnOnce(&TreeDragging)) {
        let drag = &self.0.source.ivars().drag;
        let before = drag.can_drag();
        change(drag);
        if drag.can_drag() != before {
            let source = ProtocolObject::from_ref(&*self.0.source);
            unsafe {
                self.0.outline.setDataSource(None);
                self.0.outline.setDataSource(Some(source));
            }
        }
    }

    /// Makes the tree a destination while it can take something. While it is not, the
    /// window looks for the widget that takes the drag.
    fn register_for_drops(&self) {
        let drag = &self.0.source.ivars().drag;
        let takes_rows = drag.is_reorderable() || drag.rows.target.is_set();
        crate::drag::register(&self.0.outline, takes_rows);
    }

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
    /// asked, and shows the items anew.
    ///
    /// The app moves its data in the notification, and rows from a builder read it, so
    /// AppKit is told only after it. If the app replaced the items in it, they are shown
    /// already.
    fn apply_move(&self, moved: &TreeMove, notify: bool) {
        let state = self.0.source.ivars();
        let mut after = self.0.items.borrow().clone();
        moved.apply(&mut after, |item| &mut item.children);
        let before = self.0.expanded.borrow().clone();
        let expanded = moved.new_expanded(&before, &after);
        // 子がいなくなる枝は、AppKit の側でも閉じておく。覚えたままだと、また子が
        // できたときに開いて見える。
        if !self.is_building() {
            self.without_notifying(|this| {
                for path in before
                    .iter()
                    .filter(|path| !expanded.contains(&moved.new_path(path)))
                {
                    if let Some(node) = state.node(path) {
                        unsafe { this.0.outline.collapseItem(Some(&node)) };
                    }
                }
            });
        }
        *self.0.items.borrow_mut() = after;
        self.0.nodes.move_items(moved);
        self.0.rows.move_items(moved);
        *self.0.expanded.borrow_mut() = expanded;
        let selection = moved.new_paths(&self.0.selection.borrow());
        *self.0.selection.borrow_mut() = selection;
        let measured = state.measured.take();
        state.measured.replace(
            measured
                .into_iter()
                .map(|(path, height)| (moved.new_path(&path), height))
                .collect(),
        );
        let unsettled = state.unsettled.take();
        state
            .unsettled
            .replace(unsettled.iter().map(|path| moved.new_path(path)).collect());
        let followed = state.followed.take();
        state
            .followed
            .replace(followed.map(|(path, at)| (moved.new_path(&path), at)));
        state.ready.take();
        let generation = self.0.rows.generation();
        if notify {
            state.drag.notify(moved);
        }
        if self.0.rows.generation() == generation {
            self.show_items();
        }
    }

    /// Changes the expansion state and notifies once.
    fn toggle(&self, path: &[usize], expanded: bool) {
        self.without_notifying(|this| this.apply_expanded(path, expanded));
        if TreeItem::at(&self.0.items.borrow(), path).is_some_and(|item| !item.is_leaf()) {
            self.0.expand.emit(path, expanded);
        }
    }

    /// Applies expansion to the native side. When expanding, collapsed ancestors are
    /// also expanded, from the top down.
    fn apply_expanded(&self, path: &[usize], expanded: bool) {
        if TreeItem::at(&self.0.items.borrow(), path).is_none() {
            return;
        }
        {
            let mut set = self.0.expanded.borrow_mut();
            match expanded {
                true => set.extend((1..=path.len()).map(|depth| path[..depth].to_vec())),
                false => {
                    set.remove(path);
                }
            }
        }
        if self.is_building() {
            let path = path.to_vec();
            self.after_building(move |tree| {
                tree.without_notifying(|this| this.apply_expanded(&path, expanded));
            });
            return;
        }
        if expanded {
            for depth in 1..=path.len() {
                self.expand_native(&path[..depth]);
            }
        } else if let Some(node) = self.0.source.ivars().node(path) {
            unsafe { self.0.outline.collapseItem(Some(&node)) };
        }
    }

    /// Expands one item on the native side.
    fn expand_native(&self, path: &[usize]) {
        if let Some(node) = self.0.source.ivars().node(path) {
            unsafe { self.0.outline.expandItem(Some(&node)) };
        }
    }

    /// Remembers the selection and applies it to the native side.
    fn apply_selection(&self, paths: &[Vec<usize>]) {
        let picked = self
            .0
            .mode
            .get()
            .normalize_paths(&self.0.items.borrow(), paths);
        // 見えていない行は選べないので、先にすべての祖先を開いてから行を引く
        // (開くたびに行の番号がずれる)。
        for path in &picked {
            self.apply_expanded(&path[..path.len() - 1], true);
        }
        *self.0.selection.borrow_mut() = picked;
        if self.is_building() {
            self.after_building(|tree| tree.0.source.restore_selection(&tree.0.outline));
            return;
        }
        self.0.source.restore_selection(&self.0.outline);
    }

    /// Operates with notifications from AppKit stopped.
    fn without_notifying(&self, f: impl FnOnce(&Self)) {
        let previous = self.0.silent.replace(true);
        f(self);
        self.0.silent.set(previous);
    }
}
