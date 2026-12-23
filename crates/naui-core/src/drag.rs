//! What a drag between widgets carries, and the drag that is under way.
//!
//! naui knows rows only by their indices and items only by their paths, not what they
//! stand for, so a drag carries **data the app attaches** ([`DragData`]) rather than
//! the widget it came from and its rows. The same data is what other applications get
//! (its text and files).
//!
//! Every platform's drag can hold only text, files or bytes, and the Web does not even
//! let a page read them before the drop. Both ends of a drag between widgets are on the
//! same UI thread, though, so the data stays here for as long as the drag lasts and the
//! native side only carries a marker.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::fmt;
use std::path::PathBuf;
use std::rc::Rc;

use crate::Slot;

/// The data a drag carries.
///
/// [`text`](DragData::text) and [`files`](DragData::files) can be dropped on other
/// applications as well. [`value`](DragData::value) is a value of any type and is seen
/// only by the widgets of this application.
///
/// ```
/// # use naui_core::DragData;
/// #[derive(Debug, PartialEq)]
/// struct Track(u32);
///
/// let data = DragData::new().text("Song 7").value(Track(7));
/// assert_eq!(data.text.as_deref(), Some("Song 7"));
/// assert_eq!(data.get::<Track>(), Some(&Track(7)));
/// assert_eq!(data.get::<String>(), None);
/// ```
#[derive(Clone, Default)]
#[non_exhaustive]
pub struct DragData {
    /// The text other applications get.
    pub text: Option<String>,
    /// The files other applications get.
    pub files: Vec<PathBuf>,
    value: Option<Rc<dyn Any>>,
}

impl DragData {
    /// Data with nothing in it. Dragging it still works between the widgets of the
    /// application, but no other application takes it.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the text.
    pub fn text(mut self, text: impl Into<String>) -> Self {
        self.text = Some(text.into());
        self
    }

    /// Sets the files. Use absolute paths of files that exist.
    pub fn files<I, P>(mut self, files: I) -> Self
    where
        I: IntoIterator<Item = P>,
        P: Into<PathBuf>,
    {
        self.files = files.into_iter().map(Into::into).collect();
        self
    }

    /// Sets the value only this application sees, replacing the one set before.
    pub fn value<T: 'static>(mut self, value: T) -> Self {
        self.value = Some(Rc::new(value));
        self
    }

    /// The value, if it is a `T`. This is how a drop target tells what is dragged.
    pub fn get<T: 'static>(&self) -> Option<&T> {
        self.value.as_deref()?.downcast_ref()
    }

    /// Whether there is something in it other applications can take.
    pub fn is_for_other_apps(&self) -> bool {
        self.text.is_some() || !self.files.is_empty()
    }
}

impl fmt::Debug for DragData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DragData")
            .field("text", &self.text)
            .field("files", &self.files)
            .field("has_value", &self.value.is_some())
            .finish()
    }
}

type Accepts<P> = Box<dyn Fn(&DragData, &P) -> bool>;
type Dropped<P> = Box<dyn FnMut(&DragData, &P)>;
/// The app's closure that attaches data to the rows being dragged.
type Source<K> = Slot<dyn FnMut(&K) -> Option<DragData>>;

/// What a drop target runs.
struct Target<P> {
    accepts: Accepts<P>,
    dropped: RefCell<Dropped<P>>,
}

/// The drop target of a widget. `P` is where in the widget the drop lands: the gap in a
/// `List`, the [`crate::TreePosition`] in a `Tree`, `()` in any other widget.
///
/// Both closures run without anything borrowed, so they can set another target.
#[doc(hidden)]
pub struct DropSlot<P>(RefCell<Option<Rc<Target<P>>>>);

impl<P> Default for DropSlot<P> {
    fn default() -> Self {
        Self(RefCell::new(None))
    }
}

impl<P> DropSlot<P> {
    pub fn set(
        &self,
        accepts: impl Fn(&DragData, &P) -> bool + 'static,
        dropped: impl FnMut(&DragData, &P) + 'static,
    ) {
        let previous = self.0.replace(Some(Rc::new(Target {
            accepts: Box::new(accepts),
            dropped: RefCell::new(Box::new(dropped)),
        })));
        drop(previous);
    }

    pub fn is_set(&self) -> bool {
        self.0.borrow().is_some()
    }

    pub fn accepts(&self, data: &DragData, at: &P) -> bool {
        let target = self.0.borrow().clone();
        target.is_some_and(|target| (target.accepts)(data, at))
    }

    /// Drops `data`. `false` if it is not accepted.
    pub fn deliver(&self, data: &DragData, at: &P) -> bool {
        let Some(target) = self.0.borrow().clone() else {
            return false;
        };
        if !(target.accepts)(data, at) {
            return false;
        }
        // 通知の中から同じ受け取り手へ落とされたら、内側の分は呼ばない。
        if let Ok(mut dropped) = target.dropped.try_borrow_mut() {
            dropped(data, at);
        }
        true
    }
}

thread_local! {
    /// The drag that is under way: the widget it started in and its data.
    static ACTIVE: RefCell<Option<(u64, Option<DragData>)>> = const { RefCell::new(None) };
    static NEXT_ORIGIN: Cell<u64> = const { Cell::new(0) };
}

/// The data of the drag under way that started in this application. `None` when there is
/// no such drag, or it carries nothing (a drag that only reorders).
#[doc(hidden)]
pub fn active_drag_data() -> Option<DragData> {
    ACTIVE.with_borrow(|active| active.as_ref().and_then(|(_, data)| data.clone()))
}

/// Forgets the drag under way once it has been dropped, wherever it started. The
/// notification that a drag ended does not always reach the widget it started in (its
/// row may be gone by then).
#[doc(hidden)]
pub fn finish_active_drag() {
    let previous = ACTIVE.take();
    drop(previous);
}

/// Runs `f` as if `data` were being dragged, for the drops made from code.
#[doc(hidden)]
pub fn with_active_drag<R>(data: &DragData, f: impl FnOnce() -> R) -> R {
    /// Puts back the drag there was, even if `f` panics.
    struct Restore(Option<(u64, Option<DragData>)>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let current = ACTIVE.replace(self.0.take());
            drop(current);
        }
    }
    let _restore = Restore(ACTIVE.replace(Some((u64::MAX, Some(data.clone())))));
    f()
}

/// Dragging the rows of one `List` or `Tree`: the data its rows carry, and its drop
/// target. `K` is what identifies the dragged rows (`[usize]`, `[Vec<usize>]`).
#[doc(hidden)]
pub struct RowDragging<K: ?Sized, P> {
    origin: u64,
    /// Taken out only for the duration of the call.
    source: RefCell<Source<K>>,
    pub target: DropSlot<P>,
}

impl<K: ?Sized, P> Default for RowDragging<K, P> {
    fn default() -> Self {
        Self {
            origin: NEXT_ORIGIN.replace(NEXT_ORIGIN.get() + 1),
            source: RefCell::new(None),
            target: DropSlot::default(),
        }
    }
}

impl<K: ?Sized, P> RowDragging<K, P> {
    pub fn set_source(&self, source: impl FnMut(&K) -> Option<DragData> + 'static) {
        let previous = self.source.replace(Some(Box::new(source)));
        drop(previous);
    }

    /// Whether the app attaches data to the rows.
    pub fn has_source(&self) -> bool {
        self.source.borrow().is_some()
    }

    /// Asks the app for the data of `rows`.
    pub fn data_of(&self, rows: &K) -> Option<DragData> {
        let mut source = self.source.borrow_mut().take()?;
        let data = source(rows);
        let mut slot = self.source.borrow_mut();
        // 呼び出しの中で差し替えられていたら、新しいほうを残す。
        if slot.is_none() {
            *slot = Some(source);
        }
        data
    }

    /// Starts a drag from this widget carrying `data`.
    pub fn begin(&self, data: Option<DragData>) {
        let previous = ACTIVE.replace(Some((self.origin, data)));
        drop(previous);
    }

    /// Ends the drag that started in this widget. Leaves a later one alone.
    pub fn end(&self) {
        if self.is_active() {
            let previous = ACTIVE.take();
            drop(previous);
        }
    }

    /// Whether the drag under way started in this widget.
    pub fn is_active(&self) -> bool {
        ACTIVE.with_borrow(|active| {
            active
                .as_ref()
                .is_some_and(|(origin, _)| *origin == self.origin)
        })
    }
}

/// What a drop between the rows of a `List` does.
#[doc(hidden)]
#[derive(Debug, Clone)]
pub enum RowDropAction {
    /// Rows of the list itself move.
    Move(Vec<usize>),
    /// Data arrives from another widget, or from this one when it is not reorderable.
    Data(DragData),
}

impl RowDragging<[usize], usize> {
    /// Whether the drag under way may be dropped between the rows somewhere.
    /// `reorderable` is whether the list moves its own rows.
    pub fn takes_part(&self, reorderable: bool) -> bool {
        (reorderable && self.is_active()) || (self.target.is_set() && active_drag_data().is_some())
    }

    /// What dropping the drag under way into `gap` would do. `dragged` are the rows the
    /// list is dragging. `None` if it cannot be dropped there.
    pub fn action(
        &self,
        reorderable: bool,
        dragged: Option<Vec<usize>>,
        gap: usize,
    ) -> Option<RowDropAction> {
        if reorderable && self.is_active() {
            return dragged.map(RowDropAction::Move);
        }
        let data = active_drag_data()?;
        self.target
            .accepts(&data, &gap)
            .then_some(RowDropAction::Data(data))
    }
}

impl<K: ?Sized, P> Drop for RowDragging<K, P> {
    fn drop(&mut self) {
        // ドラッグの途中で元のウィジェットが捨てられると、終わりの通知は届かない。
        // スレッドの終わりに捨てられるときは、置き場所のほうが先に無い。
        let previous = ACTIVE.try_with(|active| {
            let mut active = active.try_borrow_mut().ok()?;
            match &*active {
                Some((origin, _)) if *origin == self.origin => active.take(),
                _ => None,
            }
        });
        drop(previous);
    }
}

/// How fast to scroll while a drag is held at `position` along a viewport `length` long,
/// in logical pixels per second. Negative scrolls towards the start, 0 away from both
/// edges. For the native lists that do not scroll by themselves during a drag.
#[doc(hidden)]
pub fn drag_scroll_speed(position: f64, length: f64) -> f64 {
    const EDGE: f64 = 32.0;
    const FASTEST: f64 = 720.0;
    let edge = EDGE.min(length / 4.0);
    if edge <= 0.0 {
        return 0.0;
    }
    let depth = |distance: f64| ((edge - distance) / edge).clamp(0.0, 1.0);
    FASTEST * (depth(length - position) - depth(position))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_is_told_apart_by_type() {
        let data = DragData::new().files(["/a/b.txt"]).value(3_u32);
        assert_eq!(data.get::<u32>(), Some(&3));
        assert_eq!(data.get::<i32>(), None);
        assert_eq!(data.files, [PathBuf::from("/a/b.txt")]);
        assert!(data.is_for_other_apps());
        assert!(!DragData::new().value(1).is_for_other_apps());
        assert_eq!(data.clone().get::<u32>(), Some(&3));
    }

    #[test]
    fn a_target_refuses_before_it_is_told() {
        let slot = Rc::new(DropSlot::<usize>::default());
        assert!(!slot.deliver(&DragData::new(), &0), "受け取り手が無い");
        let seen = Rc::new(RefCell::new(Vec::new()));
        let log = seen.clone();
        slot.set(
            |data, at| data.text.is_some() && *at > 0,
            move |data, at| log.borrow_mut().push((data.text.clone(), *at)),
        );
        let data = DragData::new().text("a");
        assert!(!slot.deliver(&DragData::new(), &1));
        assert!(!slot.deliver(&data, &0));
        assert!(slot.accepts(&data, &2) && slot.deliver(&data, &2));
        assert_eq!(*seen.borrow(), [(Some("a".to_owned()), 2)]);
    }

    #[test]
    fn a_target_can_be_replaced_from_inside_its_own_notification() {
        let slot = Rc::new(DropSlot::<()>::default());
        let count = Rc::new(Cell::new(0));
        let (inner, counted) = (slot.clone(), count.clone());
        slot.set(
            |_, _| true,
            move |_, _| {
                let counted = counted.clone();
                inner.set(|_, _| true, move |_, _| counted.set(counted.get() + 10));
            },
        );
        slot.deliver(&DragData::new(), &());
        slot.deliver(&DragData::new(), &());
        assert_eq!(count.get(), 10);
    }

    #[test]
    fn only_the_widget_that_started_a_drag_ends_it() {
        let a = RowDragging::<[usize], usize>::default();
        let b = RowDragging::<[usize], usize>::default();
        a.set_source(|rows| Some(DragData::new().value(rows.to_vec())));
        assert!(b.data_of(&[1]).is_none());
        a.begin(a.data_of(&[1, 2]));
        assert!(a.is_active() && !b.is_active());
        b.end();
        assert_eq!(
            active_drag_data().and_then(|data| data.get::<Vec<usize>>().cloned()),
            Some(vec![1, 2])
        );
        a.end();
        assert!(active_drag_data().is_none());

        // 並べ替えだけのドラッグは、進行中でもデータを持たない。
        b.begin(None);
        assert!(b.is_active() && active_drag_data().is_none());
        drop(b);
        a.begin(Some(DragData::new()));
        drop(a);
        assert!(active_drag_data().is_none(), "元が捨てられたら終わること");
    }

    #[test]
    fn a_list_moves_its_own_rows_and_takes_data_from_others() {
        let own = RowDragging::<[usize], usize>::default();
        let other = RowDragging::<[usize], usize>::default();
        other.target.set(|_, gap| *gap == 1, |_, _| {});
        own.begin(None);
        assert!(own.takes_part(true) && !own.takes_part(false));
        assert!(matches!(
            own.action(true, Some(vec![2]), 0),
            Some(RowDropAction::Move(rows)) if rows == [2]
        ));
        assert!(!other.takes_part(true), "並べ替えだけのドラッグは受けない");
        assert!(other.action(true, None, 1).is_none());
        own.begin(Some(DragData::new()));
        assert!(other.takes_part(false));
        assert!(other.action(false, None, 0).is_none());
        assert!(matches!(
            other.action(true, None, 1),
            Some(RowDropAction::Data(_))
        ));
    }

    #[test]
    fn a_drop_from_code_leaves_the_real_drag_alone() {
        let row = RowDragging::<[usize], usize>::default();
        row.begin(Some(DragData::new().text("real")));
        let seen = with_active_drag(&DragData::new().text("code"), || {
            assert!(!row.is_active());
            active_drag_data().and_then(|data| data.text)
        });
        assert_eq!(seen.as_deref(), Some("code"));
        assert!(row.is_active());
        finish_active_drag();
        assert!(!row.is_active() && active_drag_data().is_none());
    }

    #[test]
    fn scrolls_only_near_the_edges() {
        assert_eq!(drag_scroll_speed(100.0, 200.0), 0.0);
        assert_eq!(drag_scroll_speed(0.0, 200.0), -720.0);
        assert_eq!(drag_scroll_speed(200.0, 200.0), 720.0);
        assert_eq!(drag_scroll_speed(250.0, 200.0), 720.0, "はみ出しても頭打ち");
        assert!(drag_scroll_speed(16.0, 200.0) < 0.0);
        assert_eq!(drag_scroll_speed(0.0, 0.0), 0.0);
        assert_eq!(
            drag_scroll_speed(20.0, 40.0),
            0.0,
            "低い表でも中央では止まる"
        );
    }
}
