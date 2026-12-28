//! The rows of a tree that are on screen.
//!
//! A tree is handed its **shape** up front (the nested [`TreeItem`]s), and only what is
//! shown in each row is built when the row comes on screen. The shape answers what a
//! path means, what can be selected and how many items there are, so selecting,
//! scrolling to and expanding an item never needs its row to be built.
//!
//! Two things live here, both without drawing:
//!
//! - [`VisibleItems`]: the items that have a row now (every ancestor expanded), in
//!   order, so a row index and a path can be turned into each other. The range of row
//!   indices to build is [`crate::row_window`]'s, as for `List`.
//! - [`TreeRowSource`]: where the content of a row comes from.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ops::Range;

use crate::row_window::{keeps_hidden_selection, repeat_until_settled, SelectionGesture};
use crate::{Result, TreeItem, TreeMove};

/// The items of a tree that have a row now, from the top.
///
/// Rows inside collapsed branches are not counted. Computed again only when the items
/// or the expansion change, not on every scroll.
///
/// ```
/// # use naui_core::{TreeItem, VisibleItems};
/// let items = vec![
///     TreeItem::new("src").children(TreeItem::list(["main.rs", "lib.rs"])),
///     TreeItem::new("docs"),
/// ];
/// let rows = VisibleItems::new(&items, |path| path == [0]);
/// assert_eq!(rows.len(), 4);
/// assert_eq!(rows.path(2), Some(&[0, 1][..]));
/// assert_eq!(rows.index_of(&[1]), Some(3));
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct VisibleItems(Vec<Vec<usize>>);

impl VisibleItems {
    /// Collects the visible items. `is_expanded` is asked only about branches whose
    /// ancestors are all expanded.
    pub fn new(items: &[TreeItem], is_expanded: impl FnMut(&[usize]) -> bool) -> Self {
        Self(TreeItem::visible(items, is_expanded))
    }

    /// The number of rows.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The path of the item in row `index`.
    pub fn path(&self, index: usize) -> Option<&[usize]> {
        self.0.get(index).map(Vec::as_slice)
    }

    /// The row of the item at `path`. `None` if it is hidden or does not exist.
    pub fn index_of(&self, path: &[usize]) -> Option<usize> {
        // 木に並ぶ順 (親が先の深さ優先) は、パスの辞書順と同じ。
        self.0
            .binary_search_by(|candidate| candidate.as_slice().cmp(path))
            .ok()
    }

    /// The paths of all rows, from the top.
    pub fn paths(&self) -> &[Vec<usize>] {
        &self.0
    }

    /// The paths of the rows in `range`. The part outside the rows is left out.
    pub fn slice(&self, range: Range<usize>) -> &[Vec<usize>] {
        let end = range.end.min(self.0.len());
        &self.0[range.start.min(end)..end]
    }
}

/// The selection after the user changed it in a tree whose control knows only some of
/// the items.
///
/// `picked` is what the native control returned, `previous` the whole selection before
/// the change, and `is_built` answers whether the native control has a row for an item.
/// Items it has none for (inside a collapsed branch, or off screen) stay selected by the
/// same rule as in a long `List` ([`keeps_hidden_selection`]). The result is in the order
/// of the tree without duplicates.
///
/// ```
/// # use naui_core::{merge_hidden_paths, SelectionGesture};
/// // [5] has no row. Adding [0, 1] with ⌘ / Ctrl leaves it selected.
/// let merge = |gesture| {
///     merge_hidden_paths(|path| path[0] == 0, &[vec![5]], vec![vec![0, 1]], gesture)
/// };
/// assert_eq!(merge(SelectionGesture::Toggle), vec![vec![0, 1], vec![5]]);
/// // A plain click selects anew.
/// assert_eq!(merge(SelectionGesture::Plain), vec![vec![0, 1]]);
/// ```
pub fn merge_hidden_paths(
    is_built: impl Fn(&[usize]) -> bool,
    previous: &[Vec<usize>],
    mut picked: Vec<Vec<usize>>,
    gesture: SelectionGesture,
) -> Vec<Vec<usize>> {
    picked.sort_unstable();
    picked.dedup();
    let (built, hidden): (Vec<_>, Vec<_>) =
        previous.iter().cloned().partition(|path| is_built(path));
    if !hidden.is_empty() && keeps_hidden_selection(&built, &picked, gesture) {
        picked.extend(hidden);
        picked.sort_unstable();
        picked.dedup();
    }
    picked
}

/// The closure that builds the content of an item when its row becomes visible.
type TreeBuild<T> = Box<dyn FnMut(&[usize]) -> Result<T>>;

/// Where the content of a tree's rows comes from.
enum Contents<T> {
    /// The text of the [`TreeItem`]s themselves.
    Text,
    /// Widgets the app passed all at once, by path.
    Stored(HashMap<Vec<usize>, T>),
    /// A function that builds a widget when its row becomes visible.
    Built,
}

/// Where the content of a tree's rows comes from: the text of the items, widgets the app
/// passed all at once, or a function that builds a widget when its row becomes visible.
///
/// `T` is the backend's handle to a widget. The shape of the tree is not here: it is
/// the backend's [`TreeItem`]s in every case.
///
/// ```
/// # use naui_core::TreeRowSource;
/// let rows: TreeRowSource<String> = TreeRowSource::default();
/// assert!(rows.row(&[0]).is_none(), "text items have no widget");
/// rows.set_builder(|path| Ok(format!("{path:?}")));
/// assert_eq!(rows.row(&[4, 2]).unwrap().unwrap(), "[4, 2]");
/// ```
pub struct TreeRowSource<T> {
    contents: RefCell<Contents<T>>,
    /// Taken out only for the duration of the call, so the app can operate on the tree
    /// from inside it without a double borrow.
    build: RefCell<Option<TreeBuild<T>>>,
    /// The items built since the app last handed rows over ([`TreeRowSource::is_first`]).
    taken: RefCell<HashSet<Vec<usize>>>,
    /// Counts the replacements, so a build under way can notice one.
    generation: Cell<u64>,
}

impl<T> Default for TreeRowSource<T> {
    fn default() -> Self {
        Self {
            contents: RefCell::new(Contents::Text),
            build: RefCell::new(None),
            taken: RefCell::new(HashSet::new()),
            generation: Cell::new(0),
        }
    }
}

impl<T: Clone> TreeRowSource<T> {
    /// The rows show the text of the items.
    pub fn set_text(&self) {
        self.replace(Contents::Text, None);
    }

    /// The rows show widgets that already exist.
    pub fn set_rows(&self, rows: HashMap<Vec<usize>, T>) {
        self.replace(Contents::Stored(rows), None);
    }

    /// The rows show widgets that `build` makes when they become visible.
    pub fn set_builder(&self, build: impl FnMut(&[usize]) -> Result<T> + 'static) {
        self.replace(Contents::Built, Some(Box::new(build)));
    }

    fn replace(&self, contents: Contents<T>, build: Option<TreeBuild<T>>) {
        // 前の中身を捨てる間に、アプリのコードが動くことがある。借りたまま捨てない。
        let previous = self.contents.replace(contents);
        let previous_build = self.build.replace(build);
        self.hand_over_again();
        drop((previous, previous_build));
    }

    /// Whether the rows show widgets rather than the text of the items.
    pub fn holds_widgets(&self) -> bool {
        !matches!(&*self.contents.borrow(), Contents::Text)
    }

    /// Whether rows are built when they become visible ([`TreeRowSource::set_builder`]).
    pub fn is_built(&self) -> bool {
        matches!(&*self.contents.borrow(), Contents::Built)
    }

    /// The widget of the item at `path`. `None` for text items, for paths with no widget,
    /// and when asked for from inside the builder itself.
    pub fn row(&self, path: &[usize]) -> Option<Result<T>> {
        match &*self.contents.borrow() {
            Contents::Text => return None,
            Contents::Stored(rows) => return rows.get(path).cloned().map(Ok),
            Contents::Built => {}
        }
        let mut build = self.build.borrow_mut().take()?;
        let generation = self.generation();
        let row = build(path);
        let mut slot = self.build.borrow_mut();
        // 呼び出しの中で別の中身へ差し替えられていたら、そちらを残す。
        let replaced = self.generation() != generation && !self.is_built();
        if slot.is_none() && !replaced {
            *slot = Some(build);
        }
        Some(row)
    }

    /// Whether this is the first time the item is built since the app handed the rows
    /// over, which is when a tree takes a built widget from wherever it is. Building the
    /// row again when it scrolls back does not take it back.
    pub fn is_first(&self, path: &[usize]) -> bool {
        self.taken.borrow_mut().insert(path.to_vec())
    }

    /// The items moved within the tree. Widgets passed all at once go along with their
    /// items, and moving counts as handing none of them over again. A builder is asked
    /// for the new paths from now on.
    pub fn move_items(&self, moved: &TreeMove) {
        if let Contents::Stored(rows) = &mut *self.contents.borrow_mut() {
            *rows = std::mem::take(rows)
                .into_iter()
                .map(|(path, row)| (moved.new_path(&path), row))
                .collect();
        }
        let taken = self.taken.take();
        self.taken
            .replace(taken.iter().map(|path| moved.new_path(path)).collect());
        self.invalidate();
    }

    /// Starts over as if the app had just handed over the same rows.
    pub fn hand_over_again(&self) {
        self.taken.borrow_mut().clear();
        self.invalidate();
    }

    /// Changes whenever the rows are replaced. A row built while this changed belongs
    /// to the old rows.
    pub fn generation(&self) -> u64 {
        self.generation.get()
    }

    /// Makes a build under way start over, as if the rows had been replaced.
    pub fn invalidate(&self) {
        self.generation.set(self.generation.get().wrapping_add(1));
    }

    /// Runs `build`, and runs it again whenever the rows were replaced during it. The
    /// same as [`RowSource::build_until_settled`](crate::RowSource::build_until_settled).
    pub fn build_until_settled(&self, build: impl FnMut(bool)) {
        repeat_until_settled(|| self.generation(), build);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Error, SelectionMode};
    use std::rc::Rc;

    /// 1,000 branches of 100 items each.
    fn large() -> Vec<TreeItem> {
        (0..1_000)
            .map(|branch| {
                TreeItem::new(format!("枝 {branch}"))
                    .children((0..100).map(|leaf| TreeItem::new(format!("葉 {leaf}"))))
            })
            .collect()
    }

    #[test]
    fn rows_and_paths_turn_into_each_other() {
        let items = large();
        let rows = VisibleItems::new(&items, |path| path == [1] || path == [3]);
        assert_eq!(rows.len(), 1_200);
        for index in [0, 1, 2, 101, 102, 103, 104, 203, 1_199] {
            let path = rows.path(index).expect("行").to_vec();
            assert_eq!(rows.index_of(&path), Some(index), "{path:?}");
        }
        assert_eq!(rows.path(2), Some(&[1, 0][..]));
        assert_eq!(rows.index_of(&[2, 0]), None, "閉じた枝の中は行が無い");
        assert_eq!(rows.index_of(&[]), None);
        assert_eq!(rows.path(1_200), None);
    }

    #[test]
    fn slices_stay_inside_the_rows() {
        let rows = VisibleItems::new(&TreeItem::list(["a", "b", "c"]), |_| false);
        assert_eq!(rows.slice(1..9), [vec![1], vec![2]]);
        assert!(rows.slice(5..9).is_empty());
        assert!(VisibleItems::default().slice(0..3).is_empty());
    }

    #[test]
    fn hidden_selection_follows_the_gesture() {
        let is_built = |path: &[usize]| path[0] == 1;
        let previous = [vec![0], vec![1, 0], vec![2, 5]];
        let merge = |picked: &[Vec<usize>], gesture| {
            merge_hidden_paths(is_built, &previous, picked.to_vec(), gesture)
        };
        assert_eq!(
            merge(&[vec![1, 1], vec![1, 0]], SelectionGesture::Toggle),
            vec![vec![0], vec![1, 0], vec![1, 1], vec![2, 5]],
            "足し引きでは、行の無い項目の選択を残し、木の順に並べること"
        );
        assert_eq!(
            merge(&[vec![1, 1]], SelectionGesture::Plain),
            vec![vec![1, 1]]
        );
        assert_eq!(
            merge(&[vec![1, 0], vec![1, 1]], SelectionGesture::Extend),
            vec![vec![1, 0], vec![1, 1]]
        );
        // 修飾キーが読めなければ、変わり方から推し量る。
        assert_eq!(
            merge(&[], SelectionGesture::Unknown),
            vec![vec![0], vec![2, 5]]
        );
    }

    #[test]
    fn stored_widgets_follow_their_items() {
        let rows: TreeRowSource<&str> = TreeRowSource::default();
        rows.set_rows(HashMap::from([
            (vec![0], "a"),
            (vec![0, 0], "b"),
            (vec![1], "c"),
        ]));
        assert!(rows.is_first(&[0, 0]));
        // a を c の後ろへ。
        rows.move_items(&TreeMove::new([[0]], crate::TreePosition::new([], 2)));
        let row = |path: &[usize]| rows.row(path).map(|row| row.unwrap());
        assert_eq!(row(&[0]), Some("c"));
        assert_eq!(row(&[1]), Some("a"));
        assert_eq!(row(&[1, 0]), Some("b"));
        assert!(!rows.is_first(&[1, 0]), "受け取り済みの印も付いていくこと");
        assert!(rows.is_first(&[1]));
    }

    #[test]
    fn selecting_an_item_needs_no_row() {
        // まだ組み立てていない項目も、形だけで選べるかどうかが決まる。
        let items = large();
        let rows: TreeRowSource<()> = TreeRowSource::default();
        rows.set_builder(|path| panic!("{path:?} を組み立てた"));
        assert_eq!(
            SelectionMode::Multiple
                .normalize_paths(&items, &[vec![999, 99], vec![999, 100], vec![500, 1]]),
            vec![vec![500, 1], vec![999, 99]]
        );
        assert_eq!(TreeItem::count(&items), 101_000);
    }

    #[test]
    fn builds_only_what_is_asked() {
        let asked = Rc::new(RefCell::new(Vec::new()));
        let rows: TreeRowSource<String> = TreeRowSource::default();
        rows.set_builder({
            let asked = asked.clone();
            move |path| {
                asked.borrow_mut().push(path.to_vec());
                match path {
                    [9] => Err(Error::new("build the row", "作れない")),
                    _ => Ok(format!("{path:?}")),
                }
            }
        });
        assert!(rows.holds_widgets() && rows.is_built());
        assert_eq!(rows.row(&[0, 3]).unwrap().unwrap(), "[0, 3]");
        assert!(rows.row(&[9]).unwrap().is_err());
        assert_eq!(rows.row(&[1]).unwrap().unwrap(), "[1]", "失敗のあとも続く");
        assert_eq!(*asked.borrow(), vec![vec![0, 3], vec![9], vec![1]]);
    }

    #[test]
    fn stored_rows_are_looked_up_by_path() {
        let rows: TreeRowSource<&str> = TreeRowSource::default();
        rows.set_rows(HashMap::from([(vec![0], "枝"), (vec![0, 1], "葉")]));
        assert!(rows.holds_widgets() && !rows.is_built());
        assert_eq!(rows.row(&[0, 1]).unwrap().unwrap(), "葉");
        assert!(rows.row(&[0, 0]).is_none());
        rows.set_text();
        assert!(!rows.holds_widgets());
        assert!(rows.row(&[0]).is_none());
    }

    #[test]
    fn a_row_is_taken_once_per_hand_over() {
        let rows: TreeRowSource<()> = TreeRowSource::default();
        rows.set_builder(|_| Ok(()));
        assert!(rows.is_first(&[0]));
        assert!(!rows.is_first(&[0]), "見えるところへ戻っただけ");
        assert!(rows.is_first(&[0, 0]));
        rows.hand_over_again();
        assert!(rows.is_first(&[0]));
    }

    #[test]
    fn the_builder_can_replace_the_rows() {
        let rows: Rc<TreeRowSource<&str>> = Rc::new(TreeRowSource::default());
        rows.set_builder({
            let rows = Rc::downgrade(&rows);
            move |_| {
                let rows = rows.upgrade().expect("行");
                assert!(rows.row(&[0]).is_none(), "自分の中からは組み立てない");
                rows.set_builder(|_| Ok("新しい"));
                Ok("古い")
            }
        });
        let mut seen = Vec::new();
        rows.build_until_settled(|_| seen.push(rows.row(&[0]).unwrap().unwrap()));
        assert_eq!(seen, ["古い", "新しい"], "差し替えたら組み立て直すこと");

        // 文字へ戻したときは、呼び出し中の関数を戻さない。
        rows.set_builder({
            let rows = Rc::downgrade(&rows);
            move |_| {
                rows.upgrade().expect("行").set_text();
                Ok("古い")
            }
        });
        let _ = rows.row(&[0]);
        assert!(rows.build.borrow().is_none());
        assert!(rows.row(&[0]).is_none());
    }

    #[test]
    fn refreshing_inside_the_builder_keeps_it() {
        let rows: Rc<TreeRowSource<&str>> = Rc::new(TreeRowSource::default());
        rows.set_builder({
            let rows = Rc::downgrade(&rows);
            move |_| {
                rows.upgrade().expect("行").hand_over_again();
                Ok("行")
            }
        });
        assert!(rows.row(&[0]).is_some());
        assert!(rows.row(&[0]).is_some(), "同じ関数が使えること");
    }
}
