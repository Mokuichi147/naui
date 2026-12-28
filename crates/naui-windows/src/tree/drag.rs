//! Dragging the items of a `Tree` (WinUI 3).
//!
//! The rows are dragged with `ListViewBase`'s item drag: that of the list inside the
//! `TreeView`, or of the `ListView` used for multiple selection. The `TreeView` passes
//! `CanDragItems` on to its list, and naui listens to the list itself.
//!
//! `TreeView` has a reordering of its own, on by default. It stays off: it moves the
//! nodes by itself, and has no say in what may go where. `TreeViewItem` still moves the
//! dragged node on any drop accepted as a move, so drops are always accepted as copies
//! (`crate::drag`), also those that move items.

use std::rc::{Rc, Weak};
use std::time::Duration;

use naui_core::{
    tree_drop_spots, TreeDragging, TreeDropAction, TreeDropMark, TreeDropSpot, TreeItem, TreeMove,
    VisibleItems, DRAG_EXPAND_DELAY,
};
use naui_winui3::Microsoft::UI::Xaml::Controls::{
    DragItemsCompletedEventArgs, DragItemsStartingEventArgs, DragItemsStartingEventHandler,
    ListViewBase, ListViewItem, ScrollViewer, TreeViewNode,
};
use naui_winui3::Microsoft::UI::Xaml::{DependencyObject, FrameworkElement, UIElement};
use windows::Foundation::{Rect, TypedEventHandler};
use windows_core::Interface;

use super::{Tree, TreeInner};
use crate::drag::{At, Landing, Mark, RowTarget};
use crate::to_error;
use crate::ui_thread::UiThreadCell;
use crate::widgets::Widget;
use naui_core::Result;

/// The indentation per level (logical pixels), the same in both surfaces.
const INDENT: f64 = 16.0;

/// Where the text of a root item starts within its row. The rows of the multiple
/// selection surface are laid out to match `TreeViewItem`'s (see `multi`).
const TEXT_START: f64 = 44.0;

/// How far from a row a drop still counts as at its edge: the frame's border and padding
/// above the first row, and more than the space `TreeViewItem` leaves between two rows.
const ROW_REACH: f32 = 5.0;

impl Tree {
    /// Lets the user drag the rows if they can be reordered or carry data.
    pub(super) fn apply_draggable(&self) {
        let draggable = self.0.drag.can_drag();
        let tree_view = &self.0.tree_view;
        // 既定ではどちらも有効で、WinUI が節を勝手に動かせてしまう。
        let _ = tree_view.SetCanReorderItems(false);
        let _ = tree_view.SetAllowDrop(false);
        let _ = tree_view.SetCanDragItems(draggable);
        if let Some(list) = self.native_multi_list_view() {
            let _ = list.SetCanDragItems(draggable);
        }
        if !draggable {
            self.end_drag();
        }
        self.join_drags();
    }

    /// Lets the window's root find this tree under a drag of rows.
    pub(super) fn join_drags(&self) {
        let target = TreeTarget(Rc::downgrade(&self.0));
        crate::drag::register_rows(&self.native_element(), Rc::new(target));
    }

    /// Watches the drags of the list inside the `TreeView`, which is there once the
    /// template has been applied.
    pub(super) fn watch_tree_view_drags(&self) {
        let list = crate::layout::descendant_of_type::<_, ListViewBase>(&self.0.tree_view);
        let Some(list) = list else {
            return;
        };
        let watched = self.0.watched_list.borrow().clone();
        if watched.is_some_and(|watched| crate::keys::same(&watched, &list)) {
            return;
        }
        match self.watch_list_drags(&list) {
            Ok(()) => *self.0.watched_list.borrow_mut() = Some(list),
            Err(error) => eprintln!("naui-windows: {error}"),
        }
    }

    /// Follows the item drags of `list`.
    pub(super) fn watch_list_drags(&self, list: &impl Interface) -> Result<()> {
        let failed = |e| to_error("subscribe to tree drags", e);
        let list = list.cast::<ListViewBase>().map_err(failed)?;
        let state = UiThreadCell::new(Rc::downgrade(&self.0));
        let starting = DragItemsStartingEventHandler::new(move |_, args| {
            // アプリのクロージャが動くので、借りたまま呼ばない。
            let inner = state.try_with_mut(|weak| weak.upgrade()).flatten();
            if let Some((inner, args)) = inner.zip(args.as_ref()) {
                if !Tree(inner).on_drag_starting(args) {
                    let _ = args.SetCancel(true);
                }
            }
            Ok(())
        });
        list.DragItemsStarting(&starting).map_err(failed)?;

        let state = UiThreadCell::new(Rc::downgrade(&self.0));
        let completed = TypedEventHandler::new(
            move |_: windows_core::Ref<'_, ListViewBase>,
                  _: windows_core::Ref<'_, DragItemsCompletedEventArgs>| {
                if let Some(inner) = state.try_with_mut(|weak| weak.upgrade()).flatten() {
                    Tree(inner).end_drag();
                }
                Ok(())
            },
        );
        list.DragItemsCompleted(&completed).map_err(failed)?;
        Ok(())
    }

    /// The user starts dragging the rows named in `args`. Returns whether they can be.
    fn on_drag_starting(&self, args: &DragItemsStartingEventArgs) -> bool {
        // 選択をつかんだときは選択の行が並ぶ。どれも選択に含まれるので、最初の 1 つで
        // 見分けられる。
        let grabbed = args.Items().and_then(|items| items.GetAt(0)).ok();
        let grabbed = grabbed.and_then(|item| match self.is_multi() {
            true => self.multi_path_of(&item),
            false => self.path_of(&item.cast::<TreeViewNode>().ok()?),
        });
        let Some(grabbed) = grabbed else {
            return false;
        };
        let dragged = TreeDragging::grabbed(&self.items(), &self.selection(), &grabbed);
        let Some(data) = self.0.drag.begin(dragged) else {
            return false;
        };
        let filled = args
            .Data()
            .and_then(|package| crate::drag::fill(&package, data.as_ref()));
        if let Err(error) = filled {
            eprintln!("naui-windows: failed to prepare a drag of tree items: {error}");
            self.end_drag();
            return false;
        }
        true
    }

    fn end_drag(&self) {
        if self.0.drag.rows.is_active() {
            crate::drag::leave();
        }
        self.0.drag.end();
    }

    /// The items at `paths` that can be dragged.
    pub(super) fn draggable_items(&self, paths: &[Vec<usize>]) -> Vec<Vec<usize>> {
        let items = self.0.items.borrow();
        paths
            .iter()
            .filter(|path| TreeItem::selectable(&items, path))
            .cloned()
            .collect()
    }

    /// Moves the items and, with them, the selection and the expansion, notifies if
    /// asked, and builds the rows again.
    ///
    /// The app moves its data in the notification, and rows from a builder read it, so
    /// the rows are built only after it. If the app replaced the items in it, they are
    /// built already.
    pub(super) fn apply_move(&self, moved: &TreeMove, notify: bool) {
        let inner = &self.0;
        moved.apply(Rc::make_mut(&mut inner.items.borrow_mut()), |item| {
            &mut item.children
        });
        inner.rows.move_items(moved);
        let expanded = moved.new_expanded(&inner.expanded.borrow(), &inner.items.borrow());
        inner.expanded.replace(expanded);
        let selected = moved.new_paths(&inner.selected.borrow());
        inner.selected.replace(selected);
        let generation = inner.rows.generation();
        if notify {
            inner.drag.notify(moved);
        }
        if inner.rows.generation() != generation {
            return;
        }
        // 行はどれも自分のパスを覚えているので、付け替えずに組み立て直す。
        let offset = self
            .inner_scroll()
            .and_then(|scroll| scroll.VerticalOffset().ok());
        self.show_items();
        if let Some((offset, scroll)) = offset.zip(self.inner_scroll()) {
            // 行を入れ直すと先頭へ戻るので、並べ終えてから元の位置へ送る。
            let _ = scroll.UpdateLayout();
            let _ = crate::drag::scroll_to(&scroll, offset);
        }
    }

    /// The `ScrollViewer` of the surface shown now, once its template has been applied.
    fn inner_scroll(&self) -> Option<ScrollViewer> {
        match self.is_multi() {
            true => crate::layout::scroll_viewer_within(&self.native_multi_list_view()?),
            false => crate::layout::scroll_viewer_within(&self.0.tree_view),
        }
    }

    /// The items the tree shows, collapsed branches left out.
    fn shown_items(&self) -> VisibleItems {
        let expanded = self.0.expanded.borrow();
        VisibleItems::new(&self.0.items.borrow(), |path| expanded.contains(path))
    }

    /// The row element of the item at `path`. `None` while it is off the screen.
    fn row_container(&self, path: &[usize]) -> Option<UIElement> {
        match self.is_multi() {
            true => self.multi_row(path)?.cast().ok(),
            false => {
                let container = self.0.tree_view.ContainerFromNode(&self.node_at(path)?);
                container.ok()?.cast().ok()
            }
        }
    }

    /// The item whose row is at `at`, and that row.
    fn row_under(&self, at: &At) -> Option<(Vec<usize>, UIElement)> {
        let frame = self.native_element();
        let mut current = at.element.cast::<DependencyObject>().ok();
        while let Some(object) = current {
            if crate::keys::same(&object, &frame) {
                return None;
            }
            // 行の中に別の `List` があると、その行に先に当たる。自分の行まで上がる。
            if let Ok(row) = object.cast::<ListViewItem>() {
                let path = match self.is_multi() {
                    true => self.multi_path_of(&row),
                    false => {
                        let node = self.0.tree_view.NodeFromContainer(&row).ok();
                        node.and_then(|node| self.path_of(&node))
                    }
                };
                if let Some(path) = path {
                    return Some((path, row.cast().ok()?));
                }
            }
            current = crate::file_drop::parent(&object);
        }
        None
    }

    /// The item whose row is at `at` or next to it, and that row.
    ///
    /// `TreeViewItem` keeps clear of its neighbors and of the frame's sides, and there is
    /// no row under the pointer in that space.
    fn row_near(&self, at: &At) -> Option<(Vec<usize>, UIElement)> {
        let frame = self.native_element();
        self.row_under(at).or_else(|| {
            [0.0, ROW_REACH, -ROW_REACH]
                .into_iter()
                .find_map(|dy| self.row_under(&at.across(&frame, dy)?))
        })
    }

    /// Where a drop at `at` would land and what it would do.
    fn drop_at(&self, at: &At, rows: &VisibleItems) -> Option<(TreeDropSpot, TreeDropAction)> {
        let near = self.row_near(at);
        let (row, fraction, level) = match &near {
            Some((path, row)) => {
                let point = at.within(row)?;
                let height = f64::from(height_of(row)).max(1.0);
                let level = (f64::from(point.X) - (TEXT_START - INDENT)) / INDENT;
                (
                    rows.index_of(path),
                    f64::from(point.Y) / height,
                    level.max(1.0) as usize,
                )
            }
            None => (None, 0.0, 1),
        };
        // 組み立てる関数やアプリの判断が動く前に、借用を終える。
        let proposals = {
            let items = self.0.items.borrow();
            let spots = tree_drop_spots(&items, rows, row, fraction, level);
            self.0.drag.proposals(&items, spots)
        };
        self.0.drag.choose(proposals)
    }

    /// The mark of a drop place in the root's coordinates. `None` if its row is off the
    /// screen.
    fn mark_of(&self, at: &At, rows: &VisibleItems, mark: TreeDropMark) -> Option<Mark> {
        let bounds = |row: usize, inset: f64, bottom: bool| {
            let row = self.row_container(rows.path(row)?)?;
            let (width, height) = (width_of(&row), height_of(&row));
            let rect = Rect {
                X: inset as f32,
                Y: if bottom { height } else { 0.0 },
                Width: (width - inset as f32).max(0.0),
                Height: height,
            };
            at.in_root(&row, rect)
        };
        match mark {
            TreeDropMark::Row(row) => bounds(row, 0.0, false).map(Mark::Row),
            TreeDropMark::Line { gap, level } => {
                let inset = TEXT_START + INDENT * level.saturating_sub(1) as f64;
                let above = gap.checked_sub(1).and_then(|row| bounds(row, inset, true));
                above.or_else(|| bounds(gap, inset, false)).map(Mark::Line)
            }
        }
    }

    /// The collapsed branch at `at` that a resting drag expands.
    fn branch_at(&self, at: &At) -> Option<Vec<usize>> {
        let (path, _) = self.row_near(at)?;
        let branch =
            TreeItem::at(&self.0.items.borrow(), &path).is_some_and(|item| !item.is_leaf());
        // つかんだ枝は WinUI が閉じた直後で、その上から動かないうちに開き直さない。
        (branch && !self.is_expanded(&path) && !self.0.drag.is_dragged(&path)).then_some(path)
    }

    /// Expands the branch at `at` once the drag has rested on it long enough. Returns
    /// whether it did.
    fn rest_on_branch(&self, at: &At, elapsed: Duration) -> bool {
        let Some(path) = self.branch_at(at) else {
            self.0.resting.take();
            return false;
        };
        let rested = match self.0.resting.take() {
            Some((before, rested)) if before == path => rested + elapsed,
            _ => elapsed,
        };
        if rested < DRAG_EXPAND_DELAY {
            self.0.resting.replace(Some((path, rested)));
            return false;
        }
        self.toggle(&path, true);
        true
    }
}

fn width_of(element: &UIElement) -> f32 {
    let element = element.cast::<FrameworkElement>();
    element.and_then(|e| e.ActualWidth()).unwrap_or(0.0) as f32
}

fn height_of(element: &UIElement) -> f32 {
    let element = element.cast::<FrameworkElement>();
    element.and_then(|e| e.ActualHeight()).unwrap_or(0.0) as f32
}

/// The tree as the window's root finds it under a drag of rows.
struct TreeTarget(Weak<TreeInner>);

impl RowTarget for TreeTarget {
    fn frame(&self) -> Option<UIElement> {
        self.0.upgrade().map(|inner| Tree(inner).native_element())
    }

    fn takes_part(&self) -> bool {
        self.0
            .upgrade()
            .is_some_and(|inner| inner.drag.takes_part())
    }

    fn landing(&self, at: &At) -> Option<Landing> {
        let tree = Tree(self.0.upgrade()?);
        let rows = tree.shown_items();
        let (spot, action) = tree.drop_at(at, &rows)?;
        let generation = tree.0.rows.generation();
        let weak = self.0.clone();
        Some(Landing {
            mark: tree.mark_of(at, &rows, spot.mark),
            drop: Box::new(move || {
                let Some(tree) = weak.upgrade().map(Tree) else {
                    return;
                };
                match action {
                    // 待つ間に項目を差し替えられたら、パスはもう別の項目を指す。
                    TreeDropAction::Move(moved) if tree.0.rows.generation() == generation => {
                        tree.apply_move(&moved, true);
                    }
                    TreeDropAction::Move(_) => {}
                    TreeDropAction::Data(data) => {
                        tree.0.drag.rows.target.deliver(&data, &spot.position);
                    }
                }
            }),
        })
    }

    fn rest(&self, at: &At, elapsed: Duration) -> bool {
        let Some(tree) = self.0.upgrade().map(Tree) else {
            return false;
        };
        let scrolled = tree
            .inner_scroll()
            .is_some_and(|scroll| crate::drag::scroll_near_edges(&scroll, at, elapsed));
        tree.rest_on_branch(at, elapsed) || scrolled
    }

    fn leave(&self) {
        if let Some(inner) = self.0.upgrade() {
            inner.resting.take();
        }
    }
}
