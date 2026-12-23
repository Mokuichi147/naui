//! Dragging the items of a tree.
//!
//! Items that are dragged, and the place they are dropped at, are paths, so neither
//! needs a row that has been built.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::time::Duration;

use crate::drag::{active_drag_data, RowDragging};
use crate::{DragData, Slot, TreeItem, VisibleItems};

/// A place between the items of a tree: before the child number `index` of the item at
/// `parent`, or after its last child when `index` is the number of children.
///
/// An empty `parent` means the root items. Dropping **onto** an item puts what is dropped
/// after its last child.
///
/// ```
/// # use naui_core::TreePosition;
/// // Between the second and the third child of the first root item.
/// let position = TreePosition::new([0], 2);
/// assert_eq!((position.parent, position.index), (vec![0], 2));
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct TreePosition {
    /// The path of the item that receives the drop. Empty for the root.
    pub parent: Vec<usize>,
    /// The gap among its children.
    pub index: usize,
}

impl TreePosition {
    pub fn new(parent: impl Into<Vec<usize>>, index: usize) -> Self {
        Self {
            parent: parent.into(),
            index,
        }
    }

    /// The place limited to the tree `items`: `index` is kept within the children. `None`
    /// if there is no item at `parent`.
    pub fn within(&self, items: &[TreeItem]) -> Option<Self> {
        let children = children_len(items, &self.parent)?;
        Some(Self::new(&self.parent[..], self.index.min(children)))
    }
}

/// Items moved to another place in the same tree, as when the user drags them.
///
/// `items` are the paths of the items that move, with everything below them, in the
/// order of the tree, and `to` is where they are put. Both count the items **before**
/// the move, as [`RowMove`](crate::RowMove) does. The moved items keep their order and
/// end up next to each other.
///
/// Apply it to the app's own data with [`TreeMove::apply`], and map a path the app
/// keeps with [`TreeMove::new_path`].
///
/// ```
/// # use naui_core::{TreeItem, TreeMove, TreePosition};
/// let mut items = vec![
///     TreeItem::new("src").children(TreeItem::list(["main.rs", "lib.rs"])),
///     TreeItem::new("docs"),
/// ];
/// // Drag main.rs into docs.
/// let moved = TreeMove::new([[0, 0]], TreePosition::new([1], 0));
/// moved.apply(&mut items, |item| &mut item.children);
/// assert_eq!(items[0].children, TreeItem::list(["lib.rs"]));
/// assert_eq!(items[1].children, TreeItem::list(["main.rs"]));
/// assert_eq!(moved.new_path(&[0, 0]), [1, 0]); // main.rs
/// assert_eq!(moved.new_path(&[0, 1]), [0, 0]); // lib.rs
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct TreeMove {
    /// The items that move, in the order of the tree. No item is inside another.
    pub items: Vec<Vec<usize>>,
    /// Where they are put, counted before the move.
    pub to: TreePosition,
}

impl TreeMove {
    /// Moves `items` to `to`. The paths are sorted, and those inside another one of them
    /// are dropped, since they move along with it.
    ///
    /// ```
    /// # use naui_core::{TreeMove, TreePosition};
    /// let moved = TreeMove::new([vec![1], vec![0, 2], vec![1, 0]], TreePosition::default());
    /// assert_eq!(moved.items, [vec![0, 2], vec![1]]);
    /// ```
    pub fn new<I>(items: I, to: TreePosition) -> Self
    where
        I: IntoIterator,
        I::Item: Into<Vec<usize>>,
    {
        Self {
            items: outermost(items.into_iter().map(Into::into).collect()),
            to,
        }
    }

    /// The move limited to the tree `items`: paths that point at no item are dropped and
    /// `to.index` is kept within the children. `None` when the move is impossible (into
    /// one of the moved items or below it, or into an item that does not exist) or when
    /// nothing would change place.
    ///
    /// ```
    /// # use naui_core::{TreeItem, TreeMove, TreePosition};
    /// let items = [TreeItem::new("a").child(TreeItem::new("b")), TreeItem::new("c")];
    /// // Into its own child.
    /// assert_eq!(TreeMove::new([[0]], TreePosition::new([0, 0], 0)).within(&items), None);
    /// // Next to itself.
    /// assert_eq!(TreeMove::new([[0]], TreePosition::new([], 1)).within(&items), None);
    /// let moved = TreeMove::new([[0]], TreePosition::new([], 9)).within(&items);
    /// assert_eq!(moved.map(|moved| moved.to.index), Some(2));
    /// ```
    pub fn within(&self, items: &[TreeItem]) -> Option<Self> {
        let children = children_len(items, &self.to.parent)?;
        self.limited(children, |path| TreeItem::at(items, path).is_some())
    }

    /// The part of [`TreeMove::within`] that does not depend on the type of the tree.
    fn limited(&self, children: usize, exists: impl Fn(&[usize]) -> bool) -> Option<Self> {
        // `items` は公開の欄なので、作り直されていても揃え直す。
        let picked = self.items.iter().filter(|path| exists(path)).cloned();
        let moved = Self {
            items: outermost(picked.collect()),
            to: TreePosition {
                parent: self.to.parent.clone(),
                index: self.to.index.min(children),
            },
        };
        let into_itself = moved
            .items
            .iter()
            .any(|path| moved.to.parent.starts_with(path));
        (!into_itself && !moved.is_noop()).then_some(moved)
    }

    /// Whether every item stays where it was: no items, or items that already lie next
    /// to each other put into a gap at or inside their own block.
    pub fn is_noop(&self) -> bool {
        let (Some(first), Some(last)) = (self.items.first(), self.items.last()) else {
            return true;
        };
        let inside = |path: &Vec<usize>| {
            path.split_last()
                .is_some_and(|(_, parent)| parent == self.to.parent)
        };
        if !self.items.iter().all(inside) {
            return false;
        }
        let (first, last) = (first[first.len() - 1], last[last.len() - 1]);
        last - first + 1 == self.items.len() && (first..=last + 1).contains(&self.to.index)
    }

    /// Where the item that was at `old` is after the move. Items below a moved one go
    /// along with it.
    pub fn new_path(&self, old: &[usize]) -> Vec<usize> {
        let carried = self
            .items
            .iter()
            .enumerate()
            .find(|(_, path)| old.starts_with(path));
        if let Some((order, path)) = carried {
            let mut new = self.shifted(&self.to.parent);
            new.push(self.to.index - self.moved_before(&self.to.parent, self.to.index) + order);
            new.extend_from_slice(&old[path.len()..]);
            return new;
        }
        self.shifted(old)
    }

    /// Maps several paths with [`TreeMove::new_path`], in the order of the tree. Handy
    /// for a selection.
    pub fn new_paths<P: AsRef<[usize]>>(&self, old: &[P]) -> Vec<Vec<usize>> {
        let mut paths: Vec<_> = old
            .iter()
            .map(|path| self.new_path(path.as_ref()))
            .collect();
        paths.sort_unstable();
        paths
    }

    /// The branches a tree remembers as expanded, after the move. `after` is the tree
    /// after it: a branch that lost its last child is a leaf now and is left out.
    #[doc(hidden)]
    pub fn new_expanded(
        &self,
        expanded: &HashSet<Vec<usize>>,
        after: &[TreeItem],
    ) -> HashSet<Vec<usize>> {
        expanded
            .iter()
            .map(|path| self.new_path(path))
            .filter(|path| TreeItem::at(after, path).is_some_and(|item| !item.is_leaf()))
            .collect()
    }

    /// [`TreeMove::new_path`] for an item that is not moved itself: only its siblings, or
    /// those of its ancestors, come and go.
    fn shifted(&self, old: &[usize]) -> Vec<usize> {
        old.iter()
            .enumerate()
            .map(|(depth, &index)| {
                let parent = &old[..depth];
                let arrived = match parent == self.to.parent && self.to.index <= index {
                    true => self.items.len(),
                    false => 0,
                };
                index - self.moved_before(parent, index) + arrived
            })
            .collect()
    }

    /// How many of the children of `parent` before `index` move away.
    fn moved_before(&self, parent: &[usize], index: usize) -> usize {
        self.items
            .iter()
            .filter_map(|path| path.split_last())
            .filter(|(last, rest)| *rest == parent && **last < index)
            .count()
    }

    /// Moves the items of the app's own tree the same way. `children` returns the
    /// children of a node. Paths that point at no node are left out, and nothing happens
    /// if the move is impossible ([`TreeMove::within`]).
    pub fn apply<T>(&self, roots: &mut Vec<T>, mut children: impl FnMut(&mut T) -> &mut Vec<T>) {
        let Some(count) = level(roots, &self.to.parent, &mut children).map(|level| level.len())
        else {
            return;
        };
        let missing: Vec<Vec<usize>> = self
            .items
            .iter()
            .filter(|path| {
                !path.split_last().is_some_and(|(&last, parent)| {
                    level(roots, parent, &mut children).is_some_and(|level| last < level.len())
                })
            })
            .cloned()
            .collect();
        let Some(moved) = self.limited(count, |path| !missing.iter().any(|gone| gone == path))
        else {
            return;
        };
        // 後ろのものから抜けば、まだ抜いていないものの位置は変わらない。
        let mut picked = Vec::with_capacity(moved.items.len());
        for path in moved.items.iter().rev() {
            if let Some((&last, parent)) = path.split_last() {
                if let Some(level) = level(roots, parent, &mut children) {
                    picked.push(level.remove(last));
                }
            }
        }
        picked.reverse();
        let at = moved.to.index - moved.moved_before(&moved.to.parent, moved.to.index);
        if let Some(level) = level(roots, &moved.shifted(&moved.to.parent), &mut children) {
            level.splice(at..at, picked);
        }
    }
}

/// Sorts the paths and drops the duplicates and those inside another one.
fn outermost(mut paths: Vec<Vec<usize>>) -> Vec<Vec<usize>> {
    paths.retain(|path| !path.is_empty());
    paths.sort_unstable();
    // 祖先は必ず子孫の前に、間に無関係なものを挟まずに並ぶ。
    paths.dedup_by(|later, kept| later.starts_with(kept));
    paths
}

fn children_len(items: &[TreeItem], parent: &[usize]) -> Option<usize> {
    match parent.is_empty() {
        true => Some(items.len()),
        false => TreeItem::at(items, parent).map(|item| item.children.len()),
    }
}

/// The children of the node at `parent` in the app's own tree.
fn level<'a, T>(
    roots: &'a mut Vec<T>,
    parent: &[usize],
    children: &mut impl FnMut(&mut T) -> &mut Vec<T>,
) -> Option<&'a mut Vec<T>> {
    let mut level = roots;
    for &index in parent {
        level = children(level.get_mut(index)?);
    }
    Some(level)
}

/// How long a drag rests on a collapsed branch before it expands, where the native
/// control does not do it.
#[doc(hidden)]
pub const DRAG_EXPAND_DELAY: Duration = Duration::from_millis(700);

/// How a place to drop is shown.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreeDropMark {
    /// The row that receives the drop is highlighted.
    Row(usize),
    /// A line above row `gap` (below the last row when it is the number of rows),
    /// indented as an item `level` deep, 1 being a root item.
    Line { gap: usize, level: usize },
}

/// A place to drop and how it is shown.
#[doc(hidden)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeDropSpot {
    pub position: TreePosition,
    pub mark: TreeDropMark,
}

/// Where a drop would land with the pointer over `row`, best first.
///
/// `fraction` is how far down the row the pointer is (0 to 1), `level` how deep the
/// pointer is indented (1 for a root item), which chooses among the places a gap below
/// the last child of a branch stands for. `row` is `None` below the last row.
///
/// The middle of a row means "into the item"; when that is not allowed, the nearer edge
/// is tried.
#[doc(hidden)]
pub fn tree_drop_spots(
    items: &[TreeItem],
    rows: &VisibleItems,
    row: Option<usize>,
    fraction: f64,
    level: usize,
) -> Vec<TreeDropSpot> {
    let gap = |gap: usize| gap_spot(rows, gap, level);
    let Some((row, path)) = row.and_then(|row| Some((row, rows.path(row)?))) else {
        return vec![gap(rows.len())];
    };
    if fraction < 0.25 {
        return vec![gap(row)];
    }
    if fraction > 0.75 {
        return vec![gap(row + 1)];
    }
    let into = TreeDropSpot {
        position: TreePosition::new(path, children_len(items, path).unwrap_or(0)),
        mark: TreeDropMark::Row(row),
    };
    vec![into, gap(if fraction < 0.5 { row } else { row + 1 })]
}

fn gap_spot(rows: &VisibleItems, gap: usize, level: usize) -> TreeDropSpot {
    let above = gap.checked_sub(1).and_then(|row| rows.path(row));
    let below = rows.path(gap);
    let position = match (above, below) {
        (None, _) => TreePosition::default(),
        // 開いた枝のすぐ下は、その枝の最初の子の前。
        (Some(above), Some(below)) if below.len() > above.len() => TreePosition::new(above, 0),
        (Some(above), _) => {
            let shallowest = below.map_or(1, <[usize]>::len);
            let level = level.clamp(shallowest, above.len());
            TreePosition::new(&above[..level - 1], above[level - 1] + 1)
        }
    };
    let level = position.parent.len() + 1;
    TreeDropSpot {
        position,
        mark: TreeDropMark::Line { gap, level },
    }
}

/// What dropping at a place would do.
#[doc(hidden)]
#[derive(Debug, Clone)]
pub enum TreeDropAction {
    /// Items of the tree itself move.
    Move(TreeMove),
    /// Data from another widget, or from this one when it is not reorderable.
    Data(DragData),
}

/// The app's closure that decides which moves are allowed.
type Filter = Rc<dyn Fn(&TreeMove) -> bool>;
type OnReorder = Slot<dyn FnMut(&TreeMove)>;

/// Dragging in one `Tree`, apart from the native side.
#[doc(hidden)]
#[derive(Default)]
pub struct TreeDragging {
    pub rows: RowDragging<[Vec<usize>], TreePosition>,
    reorderable: Cell<bool>,
    dragged: RefCell<Vec<Vec<usize>>>,
    filter: RefCell<Option<Filter>>,
    /// Taken out only for the duration of the call.
    on_reorder: RefCell<OnReorder>,
}

impl TreeDragging {
    pub fn set_reorderable(&self, reorderable: bool) {
        self.reorderable.set(reorderable);
    }

    pub fn is_reorderable(&self) -> bool {
        self.reorderable.get()
    }

    /// Whether rows can be dragged at all.
    pub fn can_drag(&self) -> bool {
        self.is_reorderable() || self.rows.has_source()
    }

    pub fn set_filter(&self, filter: impl Fn(&TreeMove) -> bool + 'static) {
        let previous = self.filter.replace(Some(Rc::new(filter)));
        drop(previous);
    }

    pub fn set_on_reorder(&self, f: impl FnMut(&TreeMove) + 'static) {
        let previous = self.on_reorder.replace(Some(Box::new(f)));
        drop(previous);
    }

    pub fn notify(&self, moved: &TreeMove) {
        let Some(mut f) = self.on_reorder.borrow_mut().take() else {
            return;
        };
        f(moved);
        let mut slot = self.on_reorder.borrow_mut();
        if slot.is_none() {
            *slot = Some(f);
        }
    }

    /// The items that go along when the user grabs the row at `grabbed`: the whole
    /// selection if it is part of it, otherwise only itself. Empty if it cannot be
    /// dragged.
    pub fn grabbed(
        items: &[TreeItem],
        selection: &[Vec<usize>],
        grabbed: &[usize],
    ) -> Vec<Vec<usize>> {
        if !TreeItem::selectable(items, grabbed) {
            return Vec::new();
        }
        match selection.iter().any(|path| path == grabbed) {
            true => outermost(selection.to_vec()),
            false => vec![grabbed.to_vec()],
        }
    }

    /// Starts dragging `items`. `None` if they cannot be dragged: the app attaches no
    /// data and the tree is not reorderable. The data inside is `None` for a drag that
    /// only reorders.
    pub fn begin(&self, items: Vec<Vec<usize>>) -> Option<Option<DragData>> {
        if items.is_empty() {
            return None;
        }
        let data = self.rows.data_of(&items);
        if data.is_none() && !self.is_reorderable() {
            return None;
        }
        self.begin_with(items, data.clone());
        Some(data)
    }

    /// Starts dragging `items` with the data the app already returned for them.
    pub fn begin_with(&self, items: Vec<Vec<usize>>, data: Option<DragData>) {
        self.dragged.replace(items);
        self.rows.begin(data);
    }

    pub fn end(&self) {
        self.rows.end();
        self.dragged.take();
    }

    /// Whether the item at `path` is one of those being dragged.
    pub fn is_dragged(&self, path: &[usize]) -> bool {
        self.rows.is_active() && self.dragged.borrow().iter().any(|item| item == path)
    }

    /// Whether the drag under way may be dropped somewhere in the tree, so branches
    /// expand under it.
    pub fn takes_part(&self) -> bool {
        if self.rows.is_active() && self.is_reorderable() {
            return true;
        }
        self.rows.target.is_set() && active_drag_data().is_some()
    }

    /// What dropping the drag under way at each of `spots` would do, leaving out those
    /// where it cannot be dropped. Runs none of the app's code, so the items can stay
    /// borrowed.
    pub fn proposals(
        &self,
        items: &[TreeItem],
        spots: Vec<TreeDropSpot>,
    ) -> Vec<(TreeDropSpot, TreeDropAction)> {
        if self.rows.is_active() && self.is_reorderable() {
            let dragged = self.dragged.borrow();
            return spots
                .into_iter()
                .filter_map(|spot| {
                    let moved = TreeMove::new(dragged.iter().cloned(), spot.position.clone());
                    let moved = moved.within(items)?;
                    Some((spot, TreeDropAction::Move(moved)))
                })
                .collect();
        }
        let Some(data) = active_drag_data().filter(|_| self.rows.target.is_set()) else {
            return Vec::new();
        };
        spots
            .into_iter()
            .map(|spot| (spot, TreeDropAction::Data(data.clone())))
            .collect()
    }

    /// The first proposal the app allows.
    pub fn choose(
        &self,
        proposals: Vec<(TreeDropSpot, TreeDropAction)>,
    ) -> Option<(TreeDropSpot, TreeDropAction)> {
        proposals.into_iter().find(|(spot, action)| match action {
            TreeDropAction::Move(moved) => self.allows(moved),
            TreeDropAction::Data(data) => self.rows.target.accepts(data, &spot.position),
        })
    }

    /// Whether the app allows the user to make this move.
    pub fn allows(&self, moved: &TreeMove) -> bool {
        let filter = self.filter.borrow().clone();
        filter.is_none_or(|filter| filter(moved))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// a(b(c, d), e), f, g(h)
    fn sample() -> Vec<TreeItem> {
        vec![
            TreeItem::new("a").children([
                TreeItem::new("b").children(TreeItem::list(["c", "d"])),
                TreeItem::new("e"),
            ]),
            TreeItem::new("f"),
            TreeItem::new("g").child(TreeItem::new("h")),
        ]
    }

    fn paths(items: &[TreeItem]) -> Vec<(Vec<usize>, String)> {
        let mut all = Vec::new();
        TreeItem::walk(items, |path, item| {
            all.push((path.to_vec(), item.label.clone()))
        });
        all
    }

    #[test]
    fn every_move_keeps_every_item_and_new_path_finds_it() {
        let items = sample();
        let all = paths(&items);
        let mut parents: Vec<Vec<usize>> = all.iter().map(|(path, _)| path.clone()).collect();
        parents.push(Vec::new());
        // 動かす項目の組、親、番号のすべての組み合わせを確かめる。
        for set in 0_u32..1 << all.len() {
            let picked: Vec<_> = (0..all.len())
                .filter(|i| set & (1 << i) != 0)
                .map(|i| all[i].0.clone())
                .collect();
            for parent in &parents {
                let count = TreePosition::new(&parent[..], 99)
                    .within(&items)
                    .unwrap()
                    .index;
                for index in 0..=count {
                    let moved =
                        TreeMove::new(picked.clone(), TreePosition::new(&parent[..], index));
                    let inside = picked.iter().any(|path| parent.starts_with(path));
                    let mut after = items.clone();
                    moved.apply(&mut after, |item| &mut item.children);
                    let Some(limited) = moved.within(&items) else {
                        assert_eq!(after, items, "断る移動では何も変えないこと {moved:?}");
                        assert!(inside || moved.is_noop());
                        continue;
                    };
                    assert!(!inside, "{moved:?}");
                    assert_eq!(limited, moved);
                    assert_ne!(after, items, "{moved:?}");
                    assert_eq!(TreeItem::count(&after), all.len());
                    for (path, label) in &all {
                        let new = moved.new_path(path);
                        assert_eq!(
                            TreeItem::at(&after, &new).map(|item| &item.label),
                            Some(label),
                            "{path:?} → {new:?} ({moved:?})"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn expanded_branches_follow_the_move() {
        let items = sample();
        // g の唯一の子を a の先頭へ。g は葉になる。
        let moved = TreeMove::new([[2, 0]], TreePosition::new([0], 0));
        let mut after = items.clone();
        moved.apply(&mut after, |item| &mut item.children);
        let expanded = HashSet::from([vec![0], vec![0, 0], vec![2]]);
        assert_eq!(
            moved.new_expanded(&expanded, &after),
            HashSet::from([vec![0], vec![0, 1]])
        );
    }

    #[test]
    fn missing_items_are_left_out() {
        let items = sample();
        let moved = TreeMove::new([vec![1], vec![9], vec![]], TreePosition::new([2], 50));
        assert_eq!(
            moved.within(&items),
            Some(TreeMove::new([[1]], TreePosition::new([2], 1)))
        );
        let mut after = items.clone();
        moved.apply(&mut after, |item| &mut item.children);
        assert_eq!(after[1].children, TreeItem::list(["h", "f"]));
        assert_eq!(
            TreeMove::new([[1]], TreePosition::new([7], 0)).within(&items),
            None,
            "無い項目の中へは移せない"
        );
    }

    fn position(spots: &[TreeDropSpot]) -> Vec<(Vec<usize>, usize)> {
        spots
            .iter()
            .map(|spot| (spot.position.parent.clone(), spot.position.index))
            .collect()
    }

    #[test]
    fn the_place_in_a_row_decides_where_it_lands() {
        let items = sample();
        // a, b, c, d, e, f, g の 7 行。
        let rows = VisibleItems::new(&items, |path| path != [2]);
        assert_eq!(rows.len(), 7);
        let at =
            |row, fraction, level| position(&tree_drop_spots(&items, &rows, row, fraction, level));
        assert_eq!(at(Some(0), 0.1, 1), [(vec![], 0)]);
        assert_eq!(
            at(Some(0), 0.9, 1),
            [(vec![0], 0)],
            "開いた枝の下端は最初の子"
        );
        assert_eq!(at(Some(5), 0.4, 1), [(vec![1], 0), (vec![], 1)]);
        assert_eq!(at(Some(5), 0.6, 1), [(vec![1], 0), (vec![], 2)]);
        assert_eq!(at(Some(6), 0.5, 1)[0], (vec![2], 1), "中へは最後の子の後ろ");
        // d の下は b の中か、b の後ろ。e があるので根までは浅くならない。
        assert_eq!(at(Some(3), 0.9, 3), [(vec![0, 0], 2)]);
        assert_eq!(at(Some(3), 0.9, 1), [(vec![0], 1)]);
        assert_eq!(at(Some(3), 0.9, 9), [(vec![0, 0], 2)]);
        // e の下は a の中か、a の後ろ。
        assert_eq!(at(Some(4), 0.9, 2), [(vec![0], 2)]);
        assert_eq!(at(Some(4), 0.9, 1), [(vec![], 1)]);
        assert_eq!(at(None, 0.0, 1), [(vec![], 3)]);
        assert_eq!(
            position(&tree_drop_spots(
                &[],
                &VisibleItems::default(),
                None,
                0.0,
                1
            )),
            [(vec![], 0)]
        );
        assert_eq!(
            tree_drop_spots(&items, &rows, Some(3), 0.9, 1)[0].mark,
            TreeDropMark::Line { gap: 4, level: 2 }
        );
    }

    #[test]
    fn grabbing_a_selected_row_takes_the_whole_selection() {
        let items = sample();
        let selection = [vec![0], vec![0, 1], vec![2, 0]];
        let grab = |path: &[usize]| TreeDragging::grabbed(&items, &selection, path);
        assert_eq!(grab(&[2, 0]), [vec![0], vec![2, 0]], "子は親に含める");
        assert_eq!(grab(&[1]), [vec![1]]);
        assert!(grab(&[8]).is_empty());
        let disabled = [TreeItem::new("x").enabled(false)];
        assert!(TreeDragging::grabbed(&disabled, &[], &[0]).is_empty());
    }

    #[test]
    fn a_tree_moves_its_own_items_and_takes_data_from_others() {
        let items = sample();
        let rows = VisibleItems::new(&items, |_| true);
        let (tree, other) = (TreeDragging::default(), TreeDragging::default());
        let drop_on = |tree: &TreeDragging, row| {
            let spots = tree_drop_spots(&items, &rows, Some(row), 0.5, 1);
            tree.choose(tree.proposals(&items, spots))
        };
        assert!(
            tree.begin(vec![vec![1]]).is_none(),
            "既定ではドラッグできない"
        );
        tree.set_reorderable(true);
        assert!(matches!(tree.begin(vec![vec![0]]), Some(None)));
        // a (0 行目) の子孫の b (1 行目) へは、中へも前後へも入れない。
        assert!(drop_on(&tree, 1).is_none());
        let Some((_, TreeDropAction::Move(moved))) = drop_on(&tree, 5) else {
            panic!("f の中へ移せること");
        };
        assert_eq!(moved.to, TreePosition::new([1], 0));

        // アプリが断ると、中へではなく隣へ置く。
        tree.set_filter(|moved| moved.to.parent.is_empty());
        let (spot, _) = drop_on(&tree, 5).expect("隣へは置けること");
        assert_eq!(spot.position, TreePosition::new([], 2));

        // データの無いドラッグは、ほかのツリーでは受けない。
        other.rows.target.set(|_, _| true, |_, _| {});
        assert!(drop_on(&other, 5).is_none());
        tree.rows
            .set_source(|paths| Some(DragData::new().value(paths.len())));
        assert!(matches!(tree.begin(vec![vec![0], vec![1]]), Some(Some(_))));
        let Some((_, TreeDropAction::Data(data))) = drop_on(&other, 5) else {
            panic!("ほかのツリーが受けること");
        };
        assert_eq!(data.get::<usize>(), Some(&2));
        tree.end();
        assert!(drop_on(&other, 5).is_none());
    }
}
