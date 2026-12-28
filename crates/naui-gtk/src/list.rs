//! A list of selectable rows (a `GtkListBox` in a `GtkScrolledWindow`).
//!
//! Both text-only [`ListItem`]s and custom-content [`ListRow`]s are normalized into
//! the same row model, and `GtkListBoxRow`s are built through the same path.
//! Selection and row activation are passed to Rust closures.
//!
//! **Row activation (double-click) and right-clicks are received by a
//! `GtkGestureClick` on each row.** `GtkListBox`'s `row-activated` fires on a
//! single click in single selection (which [`ListRow::on_activate`] relies on), so
//! it cannot be used to detect double-clicks. The gestures are attached to the
//! rows in the bubble phase, so they are not delivered over controls inside the row
//! that take clicks themselves, such as buttons. Enter is caught by a key receiver
//! in `GtkListBox`'s capture phase, only when the row itself has focus.
//!
//! **With many rows, only the rows on screen are built** (the same mechanism as
//! [`crate::Table`]). `GtkListBoxRow`s exist only for the window, spacers outside the
//! `GtkListBox` carry the height of the rest, and the selection is held here because
//! `GtkListBox` knows only the rows it has.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::{Rc, Weak};

use gtk::prelude::*;
use gtk::{gdk, glib, graphene};
use naui_core::{
    finish_active_drag, keeps_row_window, list_row_window, merge_hidden_selection, Align, DragData,
    ListItem, Orientation, Point, Result, RowDragging, RowDropAction, RowMove, RowSource,
    RowWindow, SelectionGesture, SelectionMode, Sizing, TextColor, TextStyle, ROW_WINDOW_OVERSCAN,
};

use crate::bin::{Placement, SizeBin};
use crate::callback::{Notifier, SelectionNotifier, Slot};
use crate::drag::{drop_above, install_drop_style, EdgeScroll};
use crate::handover::Owner;
use crate::widgets::{impl_widget, without_signal, Label, Stack, Widget};

/// The spacing between the label and the secondary text.
const DETAIL_SPACING: f64 = 2.0;

/// The handler notified when a row is clicked.
///
/// Replacing the same row's callback during the call does not double-borrow.
#[derive(Clone, Default)]
pub(crate) struct ActivationHandler(Rc<Slot<dyn FnMut()>>);

impl ActivationHandler {
    pub(crate) fn set(&self, f: impl FnMut() + 'static) {
        *self.0.borrow_mut() = Some(Box::new(f));
    }

    pub(crate) fn is_some(&self) -> bool {
        self.0.borrow().is_some()
    }

    pub(crate) fn emit(&self) {
        let Some(mut f) = self.0.borrow_mut().take() else {
            return;
        };
        f();
        let mut slot = self.0.borrow_mut();
        if slot.is_none() {
            *slot = Some(f);
        }
    }
}

/// The content of one row. Plain text rows and custom widget rows are normalized
/// into the same type.
enum ListRowContent {
    Item(ListItem),
    Custom(Box<dyn Widget>),
}

impl Clone for ListRowContent {
    fn clone(&self) -> Self {
        match self {
            Self::Item(item) => Self::Item(item.clone()),
            Self::Custom(content) => Self::Custom(content.boxed_clone()),
        }
    }
}

/// One row to put in a list.
///
/// [`ListItem`] is a convenience API for lists that need only strings. Rows that
/// combine icons, several labels, check boxes, trailing buttons and so on, as in a
/// settings screen, are built with `Grid` / `Stack` and wrapped in a `ListRow`.
///
/// ```no_run
/// # use naui_gtk::{ListRow, Widget};
/// # fn row(content: &dyn Widget) {
/// let row = ListRow::new(content).selectable(false);
/// row.on_activate(|| println!("row clicked"));
/// # let _ = row;
/// # }
/// ```
pub struct ListRow {
    content: ListRowContent,
    selectable: bool,
    activation: ActivationHandler,
}

impl Clone for ListRow {
    fn clone(&self) -> Self {
        Self {
            content: self.content.clone(),
            selectable: self.selectable,
            activation: self.activation.clone(),
        }
    }
}

impl ListRow {
    /// Uses a widget as the content of one row. By default the whole row can be
    /// selected too.
    pub fn new(content: &dyn Widget) -> Self {
        Self {
            content: ListRowContent::Custom(content.boxed_clone()),
            selectable: true,
            activation: ActivationHandler::default(),
        }
    }

    /// Converts a `ListItem` into a plain text row. The normalization path for
    /// `List::set_items`.
    fn from_item(item: ListItem) -> Self {
        let selectable = item.enabled;
        Self {
            content: ListRowContent::Item(item),
            selectable,
            activation: ActivationHandler::default(),
        }
    }

    /// Set to `false` for rows where only the controls inside are operated.
    pub fn selectable(mut self, selectable: bool) -> Self {
        self.selectable = selectable;
        self
    }

    pub fn is_selectable(&self) -> bool {
        self.selectable
    }

    /// What to do when a label, icon or empty space inside the row is clicked.
    ///
    /// When a control such as a check box, button or text field is clicked directly, it
    /// is not called (each control receives its own clicks), so the same action does
    /// not fire twice.
    ///
    /// Whether a `GtkListBoxRow` is clickable is decided when the row is built, so set
    /// this before passing it to [`List::set_rows`].
    pub fn on_activate(&self, f: impl FnMut() + 'static) {
        self.activation.set(f);
    }
}

struct ListInner {
    native: gtk::ListBox,
    /// `GtkListBox` does not scroll by itself, so it is placed in a scroll area.
    scroller: gtk::ScrolledWindow,
    /// Fills in for the rows outside the window, keeping the scroll bar length.
    top_spacer: gtk::Box,
    bottom_spacer: gtk::Box,
    bin: SizeBin,
    rows: RowSource<ListRow>,
    /// The range of rows currently built. With many rows, only those around the screen.
    window: Cell<RowWindow>,
    /// The first row the `GtkListBox` has now. `window` moves ahead of it just before the
    /// rows are rebuilt.
    built_start: Cell<usize>,
    /// Whether rows are being built right now. Prevents nested rebuilds.
    rebuilding: Cell<bool>,
    /// Whether moving the window is already waiting for the current handling to finish.
    window_update_queued: Cell<bool>,
    /// How the selection was changed (modifier keys), as inferred from the last input.
    gesture: Cell<SelectionGesture>,
    /// The contents of the built rows, in order from `window.start`.
    realized: RefCell<Vec<ListRow>>,
    /// The selected rows (ascending). **Rows outside the window are included**, so this
    /// is the source of truth, not the `GtkListBox`.
    selected: RefCell<Vec<usize>>,
    /// The anchor of a Shift range selection. `GtkListBox` remembers it as a row, so it
    /// forgets it when the rows are rebuilt.
    anchor: Cell<Option<usize>>,
    /// The height of one row (logical pixels). Either measured or set with
    /// [`List::set_row_height`].
    row_height: Cell<f64>,
    /// Whether `row_height` is from rows that are gone, so the next measurement replaces
    /// it instead of only growing it.
    row_height_stale: Cell<bool>,
    /// The row height decided by the app. If absent, it is measured from the built rows.
    fixed_row_height: Cell<Option<i32>>,
    on_select: SelectionNotifier,
    handler: RefCell<Option<glib::SignalHandlerId>>,
    /// The handler for double-clicks and Enter.
    row_activate: Notifier<usize>,
    /// The handler for right-clicks.
    context_menu: Notifier<(usize, Point)>,
    /// Marks the rows' widgets as this list's (see [`crate::handover`]).
    owner: Owner,
    /// The rows built since the app last handed rows over ([`List::set_row_builder`],
    /// [`List::refresh`]) whose widgets were claimed. Building such a row again, when it
    /// scrolls back into view, does not claim its widget again.
    claimed: RefCell<HashSet<usize>>,
    /// Whether the user can drag rows ([`List::set_reorderable`]).
    reorderable: Cell<bool>,
    /// The rows being dragged out of this list, from the start of the drag to the drop.
    dragging: RefCell<Option<Vec<usize>>>,
    /// The row showing where a drop would land, and the class drawing the line.
    drop_marker: RefCell<Option<(gtk::ListBoxRow, &'static str)>>,
    /// The handler told about rows the user moved ([`List::on_reorder`]).
    reorder: Notifier<RowMove>,
    /// The data the rows carry to other widgets, and the data dropped between rows.
    row_drag: RowDragging<[usize], usize>,
    /// Scrolls while a drag is held near an edge.
    edge_scroll: Rc<EdgeScroll>,
}

/// The classes that draw where dropped rows would land (see [`crate::drag::install_drop_style`]).
const DROP_BEFORE: &str = "naui-drop-before";
const DROP_AFTER: &str = "naui-drop-after";

/// A list of selectable rows. It scrolls by itself.
///
/// Without a height set, it follows the height of all its rows; with a fixed height
/// or `Fill`, it scrolls whatever overflows.
#[derive(Clone)]
pub struct List(Rc<ListInner>);
impl_widget!(List, after_sizing: |list: &List| list.update_window());

impl List {
    pub(crate) fn new() -> Self {
        let native = gtk::ListBox::new();
        native.set_selection_mode(gtk::SelectionMode::Single);
        // libadwaita の `boxed-list` (角丸のカード) は付けない。スクロール領域の
        // 枠と二重になって、角丸の中身に四角い枠が付いて見えるため。枠のほうを
        // 残すのは、一覧の高さが指定で決まる (行が少なくても場所を取る) ので、
        // どこまでが一覧なのかが分かるようにするため。macOS の `NSTableView` /
        // Windows の `ListBox` / Web の `<select size>` とも同じ見え方になる。
        let scroller = gtk::ScrolledWindow::new();
        scroller.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroller.set_has_frame(true);
        scroller.set_propagate_natural_height(true);
        // 詰め物を一覧の**外**に置くのは、`GtkListBox` の行として入れると
        // キーボード操作や行のインデックスに混ざってしまうため (`Table` と同じ)。
        let top_spacer = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let bottom_spacer = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        content.append(&top_spacer);
        content.append(&native);
        content.append(&bottom_spacer);
        scroller.set_child(Some(&content));

        let bin = SizeBin::wrap(&scroller);
        let inner = Rc::new(ListInner {
            native,
            scroller,
            top_spacer,
            bottom_spacer,
            bin,
            rows: RowSource::default(),
            owner: Owner::new(),
            claimed: RefCell::new(HashSet::new()),
            window: Cell::new(RowWindow::default()),
            built_start: Cell::new(0),
            rebuilding: Cell::new(false),
            window_update_queued: Cell::new(false),
            gesture: Cell::new(SelectionGesture::Unknown),
            realized: RefCell::new(Vec::new()),
            selected: RefCell::new(Vec::new()),
            anchor: Cell::new(None),
            row_height: Cell::new(0.0),
            row_height_stale: Cell::new(false),
            fixed_row_height: Cell::new(None),
            on_select: SelectionNotifier::default(),
            handler: RefCell::new(None),
            row_activate: Notifier::default(),
            context_menu: Notifier::default(),
            reorderable: Cell::new(false),
            dragging: RefCell::new(None),
            drop_marker: RefCell::new(None),
            reorder: Notifier::default(),
            row_drag: RowDragging::default(),
            edge_scroll: Rc::default(),
        });
        inner
            .native
            .add_controller(drop_target(Rc::downgrade(&inner)));
        // 選択の通知は常時つないでおき、プログラムから変えるときだけ止める。
        let id = {
            let weak = Rc::downgrade(&inner);
            inner.native.connect_selected_rows_changed(move |_| {
                if let Some(inner) = weak.upgrade() {
                    let list = List(inner);
                    let selection = list.read_native_selection();
                    *list.0.selected.borrow_mut() = selection.clone();
                    list.0.on_select.emit(&selection);
                }
            })
        };
        *inner.handler.borrow_mut() = Some(id);
        // 行のクリックは `GtkListBox` の `row-activated` にだけ出る。
        // `GtkListBoxRow` の `activate` (キーボードの Enter / Space) も
        // 同じ経路へ入るので、通知はここ 1 か所で受ける。
        {
            let weak = Rc::downgrade(&inner);
            inner.native.connect_row_activated(move |_, row| {
                let Some(inner) = weak.upgrade() else {
                    return;
                };
                let Ok(offset) = usize::try_from(row.index()) else {
                    return;
                };
                // 通知の中から `set_rows` を呼べるように、借りたまま呼ばない。
                let activation = inner
                    .realized
                    .borrow()
                    .get(offset)
                    .map(|row| row.activation.clone());
                if let Some(activation) = activation {
                    activation.emit();
                }
            });
        }
        inner
            .native
            .add_controller(enter_controller(Rc::downgrade(&inner)));
        // 選択が変わる前に、そのとき押されていた修飾キーを覚えておく。
        // `selected-rows-changed` には修飾キーが乗らないが、窓の外の選択を
        // 残すかどうかの判断に要る。捕捉の段で見るので、一覧が選択を決めるより
        // 先に入る (`Table` と同じ)。
        {
            let controller = gtk::EventControllerLegacy::new();
            controller.set_propagation_phase(gtk::PropagationPhase::Capture);
            let weak = Rc::downgrade(&inner);
            controller.connect_event(move |_, event| {
                if let Some(inner) = weak.upgrade() {
                    inner
                        .gesture
                        .set(crate::table::gesture_of(event.modifier_state()));
                }
                glib::Propagation::Proceed
            });
            inner.native.add_controller(controller);
        }
        // キーでの移動は、クラスのハンドラより先にここへ来る。
        {
            let weak = Rc::downgrade(&inner);
            inner
                .native
                .connect_move_cursor(move |native, step, count, extend, modify| {
                    let Some(inner) = weak.upgrade() else {
                        return;
                    };
                    let list = List(inner);
                    list.0.gesture.set(match extend {
                        true => SelectionGesture::Extend,
                        false => SelectionGesture::Plain,
                    });
                    let moved = match step {
                        gtk::MovementStep::Pages => list.move_by_pages(count, extend, modify),
                        gtk::MovementStep::BufferEnds => {
                            list.move_to_the_end(count, extend, modify)
                        }
                        _ => false,
                    };
                    if moved {
                        native.stop_signal_emission_by_name("move-cursor");
                    }
                });
        }
        // Ctrl + A と Ctrl + Shift + A。`GtkListBox` は持っている行しか扱えない。
        {
            let weak = Rc::downgrade(&inner);
            inner.native.connect_select_all(move |native| {
                if let Some(inner) = weak.upgrade() {
                    List(inner).select_every_row();
                }
                native.stop_signal_emission_by_name("select-all");
            });
            let weak = Rc::downgrade(&inner);
            inner.native.connect_unselect_all(move |native| {
                let Some(list) = weak.upgrade().map(List) else {
                    return;
                };
                if list.selection_mode().is_multiple() {
                    list.change_selection(&[]);
                    native.stop_signal_emission_by_name("unselect-all");
                }
            });
        }
        // スクロールと一覧の大きさに合わせて、組み立てる範囲を動かす。
        {
            let weak = Rc::downgrade(&inner);
            let update = move |_: &gtk::Adjustment| {
                if let Some(inner) = weak.upgrade() {
                    List(inner).queue_window_update();
                }
            };
            let adjustment = inner.scroller.vadjustment();
            adjustment.connect_value_changed(update.clone());
            adjustment.connect_page_size_notify(move |adjustment| update(adjustment));
        }
        Self(inner)
    }

    /// Rebuilds the rows. Indices change meaning, so the selection is cleared.
    pub fn set_items(&self, items: &[ListItem]) {
        self.0
            .rows
            .set_rows(items.iter().cloned().map(ListRow::from_item).collect());
        self.reset_rows();
    }

    /// Rebuilds the rows. Both plain rows and rows with custom content are drawn
    /// through this path.
    ///
    /// Controls inside a row can have their own callbacks as usual.
    ///
    /// A row's widget that is still in another container is refused, as GTK refuses
    /// it: the row is left empty and the widget stays where it is. The widget is placed
    /// each time the row is built, so if the app puts it in another container later,
    /// the row is left empty from then on.
    pub fn set_rows(&self, rows: &[ListRow]) {
        self.0.claimed.borrow_mut().clear();
        for row in rows {
            self.claim(row);
        }
        self.0.rows.set_rows(rows.to_vec());
        self.reset_rows();
    }

    /// Passes rows in a form that **builds each row when it becomes visible**.
    ///
    /// `count` is the number of rows, and `build` receives an index from 0 to
    /// `count - 1` and returns that row ([`ListRow`]). It is called only for the rows on
    /// screen (and a few before and after), so opening stays fast even with hundreds of
    /// thousands of rows. Indices change meaning, so the selection is cleared.
    ///
    /// The widgets in a row may be recreated every time it is built. Keep per-row state
    /// in the app's data and build from it inside `build`.
    ///
    /// The first time each row is built after this call or [`List::refresh`], its
    /// widget is handed over the same way as with [`List::set_rows`]. Building it again
    /// when it scrolls back into view does not take it back from a container the app
    /// has put it in since.
    ///
    /// ```no_run
    /// # use naui_gtk::{List, ListRow, Ui};
    /// # fn fill(ui: &Ui, list: &List, cities: Vec<String>) {
    /// let ui = ui.clone();
    /// list.set_row_builder(cities.len(), move |index| {
    ///     Ok(ListRow::new(&ui.label(&cities[index])?))
    /// });
    /// # }
    /// ```
    pub fn set_row_builder(
        &self,
        count: usize,
        build: impl FnMut(usize) -> Result<ListRow> + 'static,
    ) {
        self.0.claimed.borrow_mut().clear();
        self.0.rows.set_builder(count, build);
        self.reset_rows();
    }

    /// Passes a function that answers whether a row can be selected **without building
    /// the row**.
    ///
    /// For rows built with [`List::set_row_builder`], naui does not know whether rows
    /// not yet built can be selected. With this function, [`List::set_selection`] can
    /// keep its promise of "removing rows that cannot be selected" even for rows off
    /// screen. Without it, rows follow the [`ListRow::selectable`] they were last built
    /// with, even after leaving the screen, and rows not built since the rows were passed
    /// or refreshed are treated as selectable.
    ///
    /// Its answers must match the [`ListRow::selectable`] returned by `build`. It stays when
    /// the rows are replaced, so pass a new one if its answers change.
    pub fn set_row_selectable(&self, selectable: impl Fn(usize) -> bool + 'static) {
        self.0.rows.set_selectable(selectable);
    }

    /// Rebuilds the visible rows. The row count and selection stay.
    ///
    /// Use it when what the function passed to [`List::set_row_builder`] returns has
    /// changed. The rows' widgets are handed over again.
    pub fn refresh(&self) {
        self.0.claimed.borrow_mut().clear();
        self.rebuild();
    }

    /// Takes a row's widget as this list's, if it has no parent or is in one of this
    /// list's rows (see [`crate::handover`]).
    fn claim(&self, row: &ListRow) {
        let ListRowContent::Custom(content) = &row.content else {
            return;
        };
        let bin = content.size_bin();
        let in_own_row = bin
            .parent()
            .and_then(|row| row.parent())
            .is_some_and(|list| list == *self.0.native.upcast_ref::<gtk::Widget>());
        self.0.owner.claim(&bin, in_own_row, "List");
    }

    /// Rebuilds the visible rows, without handing their widgets over again.
    fn rebuild(&self) {
        self.0.row_height_stale.set(true);
        self.0.rows.forget_selectable();
        // 行を組み立てる関数の中から呼ばれたら、組み立てている側が最初からやり直す。
        if self.0.rebuilding.get() {
            self.0.rows.invalidate();
            return;
        }
        self.build_window();
        // 中身や指定が変わって行の高さが動いていれば、窓の位置も変わる。測った結果が
        // 同じでも窓を引き直す (`set_row_height` は先に高さを書き換えている)。
        self.settle_row_height();
        self.update_window();
    }

    /// Sets the row height in logical pixels. Passing 0 or less measures it from the
    /// rows.
    ///
    /// Every row gets at least this height. With more rows than
    /// [`ROW_WINDOW_THRESHOLD`](naui_core::ROW_WINDOW_THRESHOLD), rows off screen are
    /// filled in as "row count × this height", so set it when the rows' heights vary. A
    /// row built later that needs more raises the height for every row.
    ///
    /// GTK sizes are whole pixels, so a fraction is rounded up.
    pub fn set_row_height(&self, height: f64) {
        // 指定は下限なので、切り捨てると指定を下回る。
        let height = height.max(0.0).ceil();
        self.0
            .fixed_row_height
            .set((height > 0.0).then_some(height as i32));
        // 指定を外したときは、組み立て直した行から測り直す。
        self.0.row_height.set(height);
        self.rebuild();
    }

    /// The row height (logical pixels). 0 if there are no rows or none has been built yet.
    ///
    /// With few rows and no height set, rows may differ, and this is the tallest built.
    pub fn row_height(&self) -> f64 {
        if self.is_empty() && self.0.fixed_row_height.get().is_none() {
            return 0.0;
        }
        self.0.row_height.get()
    }

    pub fn len(&self) -> usize {
        self.0.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn set_selection_mode(&self, mode: SelectionMode) {
        self.0.selected.borrow_mut().clear();
        self.0.anchor.set(None);
        let multiple = mode.is_multiple();
        self.0.native.set_selection_mode(if multiple {
            // `Multiple` は「⌘ / Ctrl や Shift を押しながら選ぶ」形。
            gtk::SelectionMode::Multiple
        } else {
            gtk::SelectionMode::Single
        });
        // `GtkListBox` は「1 クリックで確定」(既定) の間、クリックに付いている
        // Ctrl / Shift を読まず、必ず「その行だけを選ぶ」に倒す。複数選択では
        // これを切らないと、行を足すことも外すこともできない。
        self.0.native.set_activate_on_single_click(!multiple);
        // GTK4 がモードの変更で選択を落とすとは限らないので、明示的に外す。
        without_signal(&self.0.native, &self.0.handler, || {
            self.0.native.unselect_all();
        });
    }

    pub fn selection_mode(&self) -> SelectionMode {
        match self.0.native.selection_mode() {
            gtk::SelectionMode::Multiple => SelectionMode::Multiple,
            _ => SelectionMode::Single,
        }
    }

    /// The first selected row.
    pub fn selected(&self) -> Option<usize> {
        self.selection().first().copied()
    }

    /// Returns the selected rows in ascending order.
    ///
    /// Rows outside the window are included. `GtkListBox` knows only the rows that are
    /// built, so the remembered selection is returned.
    pub fn selection(&self) -> Vec<usize> {
        self.0.selected.borrow().clone()
    }

    /// Scrolls until row `index` is visible. The selection does not change.
    ///
    /// If it is already visible nothing moves; otherwise it is aligned to the nearer
    /// edge (the top if it is above, the bottom if it is below). Does nothing if out of
    /// range.
    pub fn scroll_to_row(&self, index: usize) {
        if index >= self.len() {
            return;
        }
        // すべての行があるなら、高さのそろわない行でも実際の位置へ送れる。
        if self.0.window.get().is_complete() {
            if let Some(row) = self.0.native.row_at_index(index as i32) {
                reveal_widget(&self.0.scroller, &row, false);
            }
            return;
        }
        // 絞っている間は、まだ無い行へ送れるように位置を行の高さから求める。
        // 詰め物の高さがまだレイアウトに載っていなければ、載るのを待つ。
        if self.reveal_computed(index) {
            return;
        }
        let list = Rc::downgrade(&self.0);
        let frames = Cell::new(0u8);
        self.0.scroller.add_tick_callback(move |_, _| {
            frames.set(frames.get() + 1);
            let revealed = list
                .upgrade()
                .is_none_or(|inner| List(inner).reveal_computed(index));
            if revealed || frames.get() >= REVEAL_FRAMES {
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
    }

    /// Selects a single row without notifying.
    pub fn set_selected(&self, index: usize) {
        self.set_selection(&[index]);
    }

    /// Replaces the selection without notifying.
    pub fn set_selection(&self, indices: &[usize]) {
        let picked = self.normalize(indices);
        self.replace_selection(&picked);
    }

    /// Clears the whole selection without notifying.
    pub fn clear_selection(&self) {
        self.replace_selection(&[]);
    }

    /// Selects one row through the same path as a user's selection (notifies).
    pub fn select(&self, index: usize) {
        self.select_many(&[index]);
    }

    /// Replaces the selection through the same path as a user's selection (notifies).
    pub fn select_many(&self, indices: &[usize]) {
        let picked = self.normalize(indices);
        self.replace_selection(&picked);
        self.0.on_select.emit(&picked);
    }

    /// Called with the indices of the selected rows every time the selection changes.
    pub fn on_select(&self, f: impl FnMut(&[usize]) + 'static) {
        self.0.on_select.set(f);
    }

    /// Called with the row's index when a row is activated (double-clicked, or Enter
    /// while the row has focus).
    ///
    /// To open everything in a multiple selection, read [`List::selection`] inside it.
    /// Not called for rows of `ListItem`s that cannot be selected (`enabled(false)`).
    pub fn on_row_activate(&self, f: impl FnMut(usize) + 'static) {
        self.0.row_activate.set(f);
    }

    /// Called with the row's index and the click position when a row is right-clicked.
    ///
    /// The position is in this list's coordinates (logical pixels, y pointing down) and
    /// can be passed straight to [`crate::PopupMenu::open_at`]. The selection does not
    /// change. Not called for empty space without rows.
    pub fn on_context_menu(&self, mut f: impl FnMut(usize, Point) + 'static) {
        self.0
            .context_menu
            .set(move |(index, point)| f(index, point));
    }

    /// Lets the user rearrange the rows by dragging them within this list. Off by
    /// default.
    ///
    /// Each row is a `GtkDragSource` and the `GtkListBox` a `GtkDropTarget`. The user
    /// drags a row, or the selection when the row pressed is selected, a line in the
    /// accent color shows where the rows will land, and naui moves the rows when they
    /// are dropped ([`List::on_reorder`]). Rows that cannot be selected cannot be
    /// dragged. The list scrolls while the pointer is held near its top or bottom edge.
    /// Drops from other widgets go to [`List::on_row_drop`].
    pub fn set_reorderable(&self, reorderable: bool) {
        self.0.reorderable.set(reorderable);
    }

    pub fn is_reorderable(&self) -> bool {
        self.0.reorderable.get()
    }

    /// Called after the user moved rows by dragging them ([`List::set_reorderable`]).
    ///
    /// The selection has followed the rows ([`List::on_select`] is not called). Move the
    /// app's data the same way with [`RowMove::apply`]; the rows on screen are built
    /// again once this returns, and for rows from [`List::set_row_builder`] they read
    /// it.
    pub fn on_reorder(&self, mut f: impl FnMut(&RowMove) + 'static) {
        self.0.reorder.set(move |moved: RowMove| f(&moved));
    }

    /// Moves `rows` into the gap `to` through the same path as the user's drop
    /// (notifies). Does nothing unless the list is reorderable; rows that cannot be
    /// selected stay where they are.
    pub fn drag_rows(&self, rows: &[usize], to: usize) {
        if self.is_reorderable() {
            self.drop_rows(rows, to);
        }
    }

    /// Moves rows without notifying. The selection stays on the rows it was on.
    pub fn move_rows(&self, moved: &RowMove) {
        self.apply_move(moved, false);
    }

    /// Lets the user drag rows to other widgets and applications, carrying the data
    /// `f` returns.
    ///
    /// `f` receives the dragged rows (ascending) when a drag starts: the row pressed, or
    /// the selection when that row is selected. Return `None` for rows that cannot leave
    /// the list. Rows that cannot be selected cannot be dragged. Widgets of this app
    /// receive the data with [`List::on_row_drop`], `Tree::on_item_drop` and `on_drop`;
    /// other applications get a copy of [`DragData::text`] and [`DragData::files`]. A
    /// list that is also reorderable moves the rows by itself when they are dropped on
    /// it.
    pub fn set_row_drag(&self, f: impl FnMut(&[usize]) -> Option<DragData> + 'static) {
        self.0.row_drag.set_source(f);
    }

    /// Lets data dragged from a `List` or `Tree` of this app be dropped between the
    /// rows.
    ///
    /// `accepts` is asked while the drag is over the list, with the gap it would land in
    /// (0 above the first row, the number of rows below the last one), and `f` runs when
    /// it is dropped. naui changes no rows: put the data into the app's own and set the
    /// rows again. Rows dragged from this list itself arrive here only while it is not
    /// [reorderable](List::set_reorderable). What is refused here goes to `on_drop` of
    /// the list and of the widgets around it.
    pub fn on_row_drop(
        &self,
        accepts: impl Fn(&DragData, usize) -> bool + 'static,
        mut f: impl FnMut(&DragData, usize) + 'static,
    ) {
        self.0.row_drag.target.set(
            move |data, gap| accepts(data, *gap),
            move |data, gap| f(data, *gap),
        );
    }

    /// The data dragging `rows` would carry ([`List::set_row_drag`]), for tests and
    /// automation. Rows that cannot be selected are left out.
    pub fn row_drag_data(&self, rows: &[usize]) -> Option<DragData> {
        let rows = self.draggable_rows(rows);
        (!rows.is_empty())
            .then(|| self.0.row_drag.data_of(&rows))
            .flatten()
    }

    /// Drops `data` into the gap `to` through the same path as the user's drop
    /// ([`List::on_row_drop`]). `false` if it is refused.
    pub fn drop_data_at(&self, data: &DragData, to: usize) -> bool {
        self.0.row_drag.target.deliver(data, &to.min(self.len()))
    }

    /// The rows of `rows` that can be dragged, ascending.
    fn draggable_rows(&self, rows: &[usize]) -> Vec<usize> {
        let mut rows: Vec<usize> = rows
            .iter()
            .copied()
            .filter(|&row| self.is_selectable(row))
            .collect();
        rows.sort_unstable();
        rows.dedup();
        rows
    }

    /// Moves the rows the user dropped, and notifies.
    fn drop_rows(&self, rows: &[usize], to: usize) {
        let rows = rows.iter().copied().filter(|&row| self.is_selectable(row));
        self.apply_move(&RowMove::new(rows, to), true);
    }

    /// Moves the rows and the selection with them, notifies if asked, and builds the
    /// rows on screen again.
    ///
    /// The app moves its data in the notification, and rows from a builder read it, so
    /// the rows are built only after it. If the app replaced the rows in it, they are
    /// built already.
    fn apply_move(&self, moved: &RowMove, notify: bool) {
        let Some(moved) = moved.within(self.len()) else {
            return;
        };
        self.0.rows.move_rows(&moved);
        let claimed: HashSet<usize> = self
            .0
            .claimed
            .borrow()
            .iter()
            .map(|&index| moved.new_index(index))
            .collect();
        *self.0.claimed.borrow_mut() = claimed;
        let picked = moved.new_indices(&self.selection());
        *self.0.selected.borrow_mut() = picked;
        self.0
            .anchor
            .set(self.0.anchor.get().map(|index| moved.new_index(index)));
        let generation = self.0.rows.generation();
        if notify {
            self.0.reorder.emit(moved);
        }
        if self.0.rows.generation() != generation {
            return;
        }
        // 行を組み立てる関数の中から呼ばれたら、組み立てている側が最初からやり直す。
        if self.0.rebuilding.get() {
            self.0.rows.invalidate();
            return;
        }
        self.build_window();
    }

    /// The gap a drop at `y` (in the `GtkListBox`'s coordinates) lands in: above the row
    /// under the pointer when in its upper half, below it otherwise.
    fn drop_gap(&self, y: f64) -> usize {
        let start = self.0.built_start.get();
        let built = self.0.realized.borrow().len();
        let Some(row) = self.0.native.row_at_y(y as i32) else {
            return if y < 0.0 { start } else { start + built };
        };
        let offset = usize::try_from(row.index()).unwrap_or(0);
        let below = row
            .compute_bounds(&self.0.native)
            .is_some_and(|bounds| y >= f64::from(bounds.y() + bounds.height() / 2.0));
        start + offset + usize::from(below)
    }

    /// Starts dragging the row at `index`, or the selection when it is in it. `None` if
    /// it cannot be dragged; the data inside is `None` for a drag that only reorders.
    fn begin_drag(&self, index: usize) -> Option<Option<DragData>> {
        let can_drag = self.is_reorderable() || self.0.row_drag.has_source();
        if !can_drag || !self.is_selectable(index) {
            return None;
        }
        let selection = self.selection();
        let rows = match selection.contains(&index) {
            true => self.draggable_rows(&selection),
            false => vec![index],
        };
        let data = self.0.row_drag.data_of(&rows);
        if data.is_none() && !self.is_reorderable() {
            return None;
        }
        install_drop_style(&self.0.native);
        self.0.dragging.replace(Some(rows));
        self.0.row_drag.begin(data.clone());
        Some(data)
    }

    /// What dropping the drag under way at `y` (in the `GtkListBox`'s coordinates) would
    /// do, and the gap it lands in.
    fn drop_at(&self, y: f64) -> Option<(RowDropAction, usize)> {
        let gap = self.drop_gap(y);
        let dragged = self.0.dragging.borrow().clone();
        let action = self
            .0
            .row_drag
            .action(self.is_reorderable(), dragged, gap)?;
        Some((action, gap))
    }

    /// The drag is at `x`, `y` of the `GtkListBox`. Whether it can be dropped there.
    fn drag_moved(&self, x: f64, y: f64) -> bool {
        if !self.0.row_drag.takes_part(self.is_reorderable()) {
            self.leave_drag();
            return false;
        }
        let weak = Rc::downgrade(&self.0);
        self.0
            .edge_scroll
            .update(&self.0.scroller, &self.0.native, (x, y), move |x, y| {
                if let Some(inner) = weak.upgrade() {
                    List(inner).drag_moved(x, y);
                }
            });
        let drop = self.drop_at(y);
        if drop.is_some() {
            install_drop_style(&self.0.native);
        }
        self.show_drop_marker(drop.as_ref().map(|(_, gap)| *gap));
        drop.is_some()
    }

    /// The drag is not over the list any more.
    fn leave_drag(&self) {
        self.0.edge_scroll.stop();
        self.show_drop_marker(None);
    }

    /// Drops the drag under way at `y`. Whether something took it.
    fn drag_dropped(&self, y: f64) -> bool {
        self.leave_drag();
        let Some((action, gap)) = self.drop_at(y) else {
            // ここでは受けられない場所なら、外側の受け取り手へ回す。
            return drop_above(&self.0.native);
        };
        finish_active_drag();
        self.0.dragging.take();
        match action {
            RowDropAction::Move(rows) => {
                self.drop_rows(&rows, gap);
                true
            }
            RowDropAction::Data(data) => self.0.row_drag.target.deliver(&data, &gap),
        }
    }

    /// Draws the line where a drop into `gap` lands: at the top of the row below it, or
    /// at the bottom of the last row.
    fn show_drop_marker(&self, gap: Option<usize>) {
        let marker = gap.and_then(|gap| {
            let start = self.0.built_start.get();
            let built = self.0.realized.borrow().len();
            let offset = gap.checked_sub(start)?;
            match offset < built {
                true => Some((self.0.native.row_at_index(offset as i32)?, DROP_BEFORE)),
                false => Some((
                    self.0.native.row_at_index(built.checked_sub(1)? as i32)?,
                    DROP_AFTER,
                )),
            }
        });
        let previous = self.0.drop_marker.replace(marker.clone());
        if previous == marker {
            return;
        }
        if let Some((row, class)) = previous {
            row.remove_css_class(class);
        }
        if let Some((row, class)) = marker {
            row.add_css_class(class);
        }
    }

    // ------------------------------------------------------- 行を絞る窓

    /// Rebuilds the rows and moves the window back to the start. The selection is
    /// cleared too.
    fn reset_rows(&self) {
        self.0.selected.borrow_mut().clear();
        self.0.anchor.set(None);
        self.0.row_height_stale.set(true);
        // 組み立ての途中で差し替えられたら、組み立てている側が新しい行でやり直す。
        if self.0.rebuilding.get() {
            self.0.realized.borrow_mut().clear();
            return;
        }
        self.0.window.set(self.compute_window(ROW_WINDOW_OVERSCAN));
        self.build_window();
        // 行の高さが分かったら、その高さで窓を引き直す。
        if self.settle_row_height() {
            self.update_window();
        }
    }

    /// Rebuilds every `GtkListBox` row of the current window.
    fn build_window(&self) {
        self.build_window_from(None);
    }

    /// Builds the current window. The rows `previous` has in common with it stay as they
    /// are, unless the rows are replaced during the build.
    fn build_window_from(&self, previous: Option<RowWindow>) {
        // 組み立ての途中でアプリのコードが動くので、そこから呼ばれても
        // 二重に作り直さない。
        if self.0.rebuilding.replace(true) {
            return;
        }
        self.0.rows.build_until_settled(|replaced| {
            if replaced {
                self.0.window.set(self.compute_window(ROW_WINDOW_OVERSCAN));
            }
            self.build_window_once(previous.filter(|_| !replaced));
        });
        self.0.rebuilding.set(false);
    }

    fn build_window_once(&self, previous: Option<RowWindow>) {
        let window = self.0.window.get();
        let generation = self.0.rows.generation();
        let fixed_height = self.0.fixed_row_height.get();
        let focused = self.focused_row();
        let built = self.native_rows();
        let built_start = self.0.built_start.get();
        // 窓に残る行は触らない。作り直すと、中のコントロールのフォーカスが失われる。
        // 前回の組み立てが途中で終わっていたら、位置が合わないので全部作り直す。
        // 全行を組み立てるときも、そろえた高さから行ごとの高さへ戻すために作り直す。
        let kept = previous
            .filter(|previous| previous.len() == built.len() && !window.is_complete())
            .map_or(0..0, |previous| previous.overlap(window));
        let mut realized: Vec<ListRow> = {
            let rows = self.0.realized.borrow();
            let offsets =
                kept.start.saturating_sub(built_start)..kept.end.saturating_sub(built_start);
            rows.get(offsets).map_or(Vec::new(), <[ListRow]>::to_vec)
        };
        let mut before_kept = 0;
        without_signal(&self.0.native, &self.0.handler, || {
            for (offset, row) in built.iter().enumerate() {
                if kept.contains(&(built_start + offset)) {
                    continue;
                }
                // 中身を先に放す。アプリが持ち続ける行の中身は、次に組み立てるときに
                // 別の行へ入る。古い行に親として残っていると入れられない。
                // 行が書いた余白と広げ方も消す (`Placement::Loose` は作ったときと同じ)。
                if let Some(row) = row.downcast_ref::<gtk::ListBoxRow>() {
                    let content = row.child().and_downcast::<SizeBin>();
                    row.set_child(gtk::Widget::NONE);
                    if let Some(content) = content {
                        content.set_placement(Placement::Loose);
                    }
                }
                self.0.native.remove(row);
            }
            for index in window.indices().filter(|index| !kept.contains(index)) {
                let Some(row) = self.0.rows.row(index) else {
                    continue;
                };
                // 差し替えられたら、この行も残りの窓ももう古い。
                if self.0.rows.generation() != generation {
                    break;
                }
                // 組み立てに失敗した行は、空の行にする。
                let row = row.unwrap_or_else(|_| ListRow::from_item(ListItem::new("")));
                // アプリが行を渡し直してから初めて組み立てた行は、中身を引き取る。
                // 見えるところへ戻ってきたための組み立てでは引き取らない。
                if self.0.rows.is_built() && self.0.claimed.borrow_mut().insert(index) {
                    self.claim(&row);
                }
                self.0.rows.note_selectable(index, row.is_selectable());
                let native = build_row(&row, Rc::downgrade(&self.0), self.0.owner);
                if let Some(height) = fixed_height {
                    native.set_size_request(-1, height);
                }
                report_row_position(&native, index, window.count);
                if index < kept.start {
                    self.0.native.insert(&native, before_kept as i32);
                    realized.insert(before_kept, row);
                    before_kept += 1;
                } else {
                    self.0.native.append(&native);
                    realized.push(row);
                }
            }
            self.0.native.unselect_all();
        });
        *self.0.realized.borrow_mut() = realized;
        self.0.built_start.set(window.start);

        // `GtkListBox` の Page Up / Down は自分の座標をそのままスクロール位置として
        // 使う。上に詰め物があるとずれるので、そのときは渡さない (カーソルは動き、
        // スクロールは `GtkViewport` がフォーカスに付いてくる)。
        let adjustment = self.0.scroller.vadjustment();
        self.0
            .native
            .set_adjustment((window.start == 0).then_some(&adjustment));

        let height = self.0.row_height.get();
        set_spacer_height(&self.0.top_spacer, window.leading(height));
        set_spacer_height(&self.0.bottom_spacer, window.trailing(height));

        // 覚えている選択を、組み立て直した行へ写す。
        let picked = self.selection();
        without_signal(&self.0.native, &self.0.handler, || self.show(&picked));

        // 矢印キーで窓の端まで来たときに組み立て直しても、操作が続けられるように。
        // 取り除いた行にフォーカスが残ったままだと、キーがどこにも届かなくなる。
        if let Some(index) = focused.filter(|index| !kept.contains(index)) {
            let offset = match window.contains(index) {
                true => index - window.start,
                // スクロールバーで遠くへ送ったときは、見えている先頭の行から続ける。窓の
                // 先頭は画面より上にあり、次のキーでそこまで戻ってしまう。
                false => self.first_visible_row().saturating_sub(window.start),
            };
            if let Some(row) = self.0.native.row_at_index(offset as i32) {
                grab_focus_in_place(&row);
            }
        }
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

    /// The row holding the keyboard focus (itself, or a control inside it).
    fn focused_row(&self) -> Option<usize> {
        let focus = self.0.native.root()?.focus()?;
        let row = focus
            .ancestor(gtk::ListBoxRow::static_type())
            .and_downcast::<gtk::ListBoxRow>()
            .filter(|row| row.parent().as_ref() == Some(self.0.native.upcast_ref()))?;
        let offset = usize::try_from(row.index()).ok()?;
        Some(self.0.built_start.get() + offset)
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
        let Some(from) = self.focused_row() else {
            return false;
        };
        let adjustment = self.0.scroller.vadjustment();
        let page = adjustment.page_size();
        let distance = (page / height).floor().max(1.0) as usize * pages.unsigned_abs() as usize;
        let target = match pages < 0 {
            true => from.saturating_sub(distance),
            false => from.saturating_add(distance).min(self.len() - 1),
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
        let Some(from) = self.focused_row() else {
            return false;
        };
        let target = match count < 0 {
            true => 0,
            false => self.len() - 1,
        };
        self.land_cursor(from, target, extend, modify);
        true
    }

    /// Scrolls to `target`, builds the rows there, and lets `GtkListBox` move the rest of
    /// the way to select as usual.
    fn land_cursor(&self, from: usize, target: usize, extend: bool, modify: bool) {
        // 範囲の起点は、選択を変える前の行。
        if extend && self.0.anchor.get().is_none() {
            self.0.anchor.set(Some(from));
        }
        self.reveal_computed(target);
        self.update_window();

        // 作り直しで元の行が窓から外れると、フォーカスも移っている。
        let Some(from) = self.focused_row() else {
            return;
        };
        let window = self.0.window.get();
        let target = target.clamp(window.start, window.end - 1);
        let count = i32::try_from(target as i64 - from as i64).unwrap_or(0);
        // すでにその行にいると、`GtkListBox` は動いた先が無いとみなして何も選ばない。
        if count == 0 {
            if !extend && !modify {
                let picked = self.normalize(&[target]);
                self.change_selection(&picked);
            }
            return;
        }
        self.without_scroll_to_focus(|| {
            self.0
                .native
                .emit_move_cursor(gtk::MovementStep::DisplayLines, count, extend, modify);
        });
    }

    /// Selects every row for Ctrl + A, including those not built.
    fn select_every_row(&self) {
        if self.selection_mode().is_multiple() {
            let every: Vec<usize> = (0..self.len()).collect();
            let picked = self.normalize(&every);
            self.change_selection(&picked);
        }
    }

    /// Changes the selection for an operation of the user's, notifying if it changed.
    fn change_selection(&self, picked: &[usize]) {
        if picked != self.selection() {
            self.replace_selection(picked);
            self.0.on_select.emit(picked);
        }
    }

    /// Computes the range of rows to build from the current scroll position.
    fn compute_window(&self, overscan: usize) -> RowWindow {
        let adjustment = self.0.scroller.vadjustment();
        // 詰め物が窓の外の行と同じ高さを持つので、スクロール位置は
        // 「全行を作ったとき」と同じ座標になる。
        list_row_window(
            self.0.bin.sizing().height != naui_core::Length::Auto,
            self.len(),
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
                List(inner).update_window();
            }
            glib::ControlFlow::Break
        });
    }

    /// Moves the built range along with scrolling.
    ///
    /// Rebuilding for every row scrolled is heavy, so the window is reused until you
    /// have scrolled through half of the extra rows ([`ROW_WINDOW_OVERSCAN`]). Even then,
    /// only the rows that were not there are built.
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
        self.build_window_from(Some(current));
        if self.settle_row_height() {
            self.update_window();
        }
    }

    /// Finds the height of one row from the built rows. `true` if it changed.
    ///
    /// Row height is decided by the content, so it is not known until a row is built.
    /// **The tallest built row is used, and every built row is given that height.**
    /// The rows outside the window are filled in as "row count × this height", so rows
    /// of differing height (only some with `detail`, for instance) would make the
    /// scroll bar drift every time the window moves. A taller row appearing later grows
    /// the height once.
    fn settle_row_height(&self) -> bool {
        let rows = self.native_rows();
        let tallest = rows
            .iter()
            .map(|row| row.measure(gtk::Orientation::Vertical, -1).1 as f64)
            .fold(0.0, f64::max);
        let previous = self.0.row_height.get();
        // 指定は下限。中身がそれより高い行は伸びるので、窓の計算もそちらに合わせる。
        let floor = f64::from(self.0.fixed_row_height.get().unwrap_or(0));
        let measured = match self.0.row_height_stale.replace(false) {
            true => tallest,
            false => tallest.max(previous),
        }
        .max(floor);
        if measured <= 0.0 {
            return false;
        }
        let window = self.0.window.get();
        // 行が少なければ行ごとの高さのまま (窓の外の行が無いので、ずれない)。
        if !window.is_complete() {
            for row in &rows {
                row.set_size_request(-1, measured as i32);
            }
        }
        self.0.row_height.set(measured);
        set_spacer_height(&self.0.top_spacer, window.leading(measured));
        set_spacer_height(&self.0.bottom_spacer, window.trailing(measured));
        (previous - measured).abs() >= 0.5
    }

    /// The rows the `GtkListBox` has now.
    fn native_rows(&self) -> Vec<gtk::Widget> {
        let mut rows = Vec::with_capacity(self.0.window.get().len());
        let mut child = self.0.native.first_child();
        while let Some(row) = child {
            child = row.next_sibling();
            rows.push(row);
        }
        rows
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
        reveal_range(&self.0.scroller, top, top + height);
        true
    }

    /// Normalizes the requested selection into a form meaningful for this list.
    fn normalize(&self, indices: &[usize]) -> Vec<usize> {
        self.selection_mode()
            .normalize_by(indices, |index| self.is_selectable(index))
    }

    /// Whether the row can be selected.
    fn is_selectable(&self, index: usize) -> bool {
        self.0.rows.is_selectable(index, ListRow::is_selectable)
    }

    /// Replaces the selection from code. A Shift range then starts from its last row, as
    /// `GtkListBox` does.
    fn replace_selection(&self, picked: &[usize]) {
        self.0.anchor.set(picked.last().copied());
        without_signal(&self.0.native, &self.0.handler, || self.show(picked));
    }

    /// Remembers the selection and applies it to the built rows.
    ///
    /// Rows outside the window have no `GtkListBoxRow`, so it cannot be applied to them.
    /// When the window moves and rows are rebuilt, it is applied again from the
    /// remembered selection.
    fn show(&self, picked: &[usize]) {
        *self.0.selected.borrow_mut() = picked.to_vec();
        let window = self.0.window.get();
        self.0.native.unselect_all();
        for &index in picked {
            if !window.contains(index) {
                continue;
            }
            if let Some(row) = self.0.native.row_at_index((index - window.start) as i32) {
                self.0.native.select_row(Some(&row));
            }
        }
    }

    /// Reads the selection the user changed. How rows outside the window are treated is
    /// decided here too.
    fn read_native_selection(&self) -> Vec<usize> {
        let window = self.0.window.get();
        // `GtkListBox` はカーソルを動かしてから選択を変えるので、フォーカスの行が
        // いま操作された行になる。
        let cursor = self.focused_row();
        let extending =
            self.selection_mode().is_multiple() && self.0.gesture.get() == SelectionGesture::Extend;
        if let Some((anchor, cursor)) = self.0.anchor.get().zip(cursor).filter(|_| extending) {
            let range: Vec<usize> = (anchor.min(cursor)..=anchor.max(cursor)).collect();
            let picked = self.normalize(&range);
            // `GtkListBox` が広げた範囲は、覚えている行が起点なので合っているとは限らない。
            without_signal(&self.0.native, &self.0.handler, || self.show(&picked));
            return picked;
        }
        self.0.anchor.set(cursor);
        let picked = self
            .0
            .native
            .selected_rows()
            .iter()
            .map(|row| self.0.built_start.get() + row.index().max(0) as usize)
            .collect();
        let previous = self.0.selected.borrow().clone();
        // 単一選択では、窓の外の行を残すと 2 行選ばれてしまう。
        let gesture = match self.selection_mode().is_multiple() {
            true => self.0.gesture.get(),
            false => SelectionGesture::Plain,
        };
        merge_hidden_selection(window, &previous, picked, gesture)
    }
}

/// Moves the focus to a row just built, without scrolling.
///
/// The row has no position yet, and every `GtkViewport` around it would scroll to where it
/// believes the row is (`scroll-to-focus`): the list's own one to the top of the list, and
/// those of the scroll views the list is in to somewhere else on the page.
pub(crate) fn grab_focus_in_place(row: &gtk::ListBoxRow) {
    let viewports: Vec<gtk::Viewport> =
        std::iter::successors(row.parent(), |widget| widget.parent())
            .filter_map(|widget| widget.downcast().ok())
            .filter(|viewport: &gtk::Viewport| viewport.is_scroll_to_focus())
            .collect();
    // `GtkListBox` も、フォーカスを受けた行の位置へ自分でスクロールを合わせる。
    let list = row.parent().and_downcast::<gtk::ListBox>();
    let adjustment = list.as_ref().and_then(|list| list.adjustment());
    if let Some(list) = &list {
        list.set_adjustment(None::<&gtk::Adjustment>);
    }
    for viewport in &viewports {
        viewport.set_scroll_to_focus(false);
    }
    row.grab_focus();
    for viewport in &viewports {
        viewport.set_scroll_to_focus(true);
    }
    if let Some(list) = &list {
        list.set_adjustment(adjustment.as_ref());
    }
}

/// Gives the spacer the height of the rows outside the window.
pub(crate) fn set_spacer_height(spacer: &gtk::Box, height: f64) {
    let height = height.max(0.0).min(i32::MAX as f64) as i32;
    spacer.set_size_request(-1, height);
    spacer.set_visible(height > 0);
}

/// The content of a text-only row.
///
/// The smallness and dimness of the secondary text come from
/// [`TextStyle::Caption`] and [`TextColor::Secondary`], so no style classes are
/// written here.
pub(crate) fn item_content(label: &str, detail: Option<&str>) -> Stack {
    let content = Stack::new(Orientation::Vertical);
    content.set_align(Align::Fill);
    content.set_spacing(DETAIL_SPACING);
    content.append(&row_label(label));
    if let Some(detail) = detail {
        let sub = row_label(detail);
        sub.set_style(TextStyle::Caption);
        sub.set_color(TextColor::Secondary);
        content.append(&sub);
    }
    content
}

/// One piece of text placed in a row.
///
/// **It stretches to the full width of the row.** `GtkLabel` cuts the end with
/// `PangoEllipsizeMode::End`, but that works only once the width is decided. Even
/// when stretched, the text stays left-aligned (`Label` sets `xalign` to 0).
fn row_label(text: &str) -> Label {
    let label = Label::new(text);
    label.set_sizing(Sizing::fill_width());
    label
}

/// Applies the same look as a `List`'s secondary text (small and dim) to a raw
/// `GtkLabel`.
///
/// For places where naui's `Label` cannot be used (such as table headings, which
/// deal with widths and `GtkSizeGroup` directly). The classes applied are taken
/// from [`TextStyle::Caption`] and [`TextColor::Secondary`].
pub(crate) fn apply_caption(label: &gtk::Label) {
    for class in [
        TextStyle::Caption.style_class(),
        TextColor::Secondary.style_class(),
    ]
    .into_iter()
    .flatten()
    {
        label.add_css_class(class);
    }
}

/// Tells assistive technology a row's place among all the rows and how many there are.
///
/// The `GtkListBox` has only the rows built, so it would answer with those alone.
pub(crate) fn report_row_position(row: &gtk::ListBoxRow, index: usize, count: usize) {
    row.update_relation(&[
        gtk::accessible::Relation::PosInSet(i32::try_from(index + 1).unwrap_or(i32::MAX)),
        gtk::accessible::Relation::SetSize(i32::try_from(count).unwrap_or(i32::MAX)),
    ]);
}

/// Builds one row. Both `ListItem`s and custom content go through the same path.
///
/// Custom content goes in only if `owner` may place it (see [`crate::handover`]).
/// Otherwise the row is left empty, and nothing is written on the content.
fn build_row(item: &ListRow, list: Weak<ListInner>, owner: Owner) -> gtk::ListBoxRow {
    let content: Option<SizeBin> = match &item.content {
        ListRowContent::Item(item) => {
            Some(item_content(&item.label, item.detail.as_deref()).size_bin())
        }
        ListRowContent::Custom(content) => {
            Some(content.size_bin()).filter(|content| owner.may_place(content))
        }
    };
    let row = crate::row::new();
    if let Some(content) = content {
        place_row_content(&row, &content);
    }
    row.set_selectable(item.selectable);
    row.set_activatable(item.selectable || item.activation.is_some());
    if matches!(&item.content, ListRowContent::Item(item) if !item.enabled) {
        // 無効の行にはジェスチャーも届かないので、起動も文脈メニューも出ない。
        row.set_sensitive(false);
    }
    row.add_controller(row_double_click_controller(list.clone()));
    row.add_controller(row_context_menu_controller(list.clone()));
    row.add_controller(row_drag_source(list));
    row
}

/// The drag source of a row.
fn row_drag_source(list: Weak<ListInner>) -> gtk::DragSource {
    let ended = list.clone();
    crate::drag::row_source(
        move |row| {
            let inner = list.upgrade()?;
            let index = inner.built_start.get() + usize::try_from(row.index()).ok()?;
            List(inner).begin_drag(index)
        },
        move || {
            if let Some(inner) = ended.upgrade() {
                inner.dragging.take();
                inner.row_drag.end();
            }
        },
    )
}

/// The drop target on the `GtkListBox`. It takes this list's own rows while it is
/// reorderable, and the data of other widgets' rows.
fn drop_target(list: Weak<ListInner>) -> gtk::DropTarget {
    let target = crate::drag::row_target();
    target.connect_accept({
        let list = list.clone();
        move |_, drop| {
            crate::drag::carries_rows(drop)
                && list
                    .upgrade()
                    .is_some_and(|inner| inner.row_drag.takes_part(inner.reorderable.get()))
        }
    });
    target.connect_motion({
        let list = list.clone();
        move |target, x, y| match list.upgrade().map(List) {
            Some(list) if list.drag_moved(x, y) => crate::drag::action_for(target),
            _ => gdk::DragAction::empty(),
        }
    });
    target.connect_leave({
        let list = list.clone();
        move |_| {
            if let Some(inner) = list.upgrade() {
                List(inner).leave_drag();
            }
        }
    });
    target.connect_drop(move |_, _, _, y| {
        list.upgrade()
            .is_some_and(|inner| List(inner).drag_dropped(y))
    });
    target
}

/// Puts a row's content in the row, filling its width.
///
/// The fill and the row's margins are recorded as the content's placement, so they go
/// away when the content is taken out of the row or placed somewhere else.
fn place_row_content(row: &gtk::ListBoxRow, content: &SizeBin) {
    // 行の幅いっぱいに置く。`SizeBin` の既定は `Center` (中身の大きさに合わせる)
    // なので、そのままでは文字が行の真ん中へ寄る。大きさを自分で指定している
    // 中身はそちらが優先される。
    content.set_placement(Placement::ListRow);
    row.set_child(Some(content));
}

/// The gesture that receives double-clicks on a row.
///
/// It does not claim the sequence (passing it on to `GtkListBox`'s own selection
/// gesture).
fn row_double_click_controller(list: Weak<ListInner>) -> gtk::GestureClick {
    let gesture = gtk::GestureClick::new();
    gesture.set_button(gdk::BUTTON_PRIMARY);
    gesture.connect_pressed(move |gesture, presses, _, _| {
        if presses != 2 {
            return;
        }
        let Some((inner, _, index)) = pressed_row(&list, gesture) else {
            return;
        };
        inner.row_activate.emit(index);
    });
    gesture
}

/// The gesture that receives right-clicks on a row.
fn row_context_menu_controller(list: Weak<ListInner>) -> gtk::GestureClick {
    let gesture = gtk::GestureClick::new();
    gesture.set_button(gdk::BUTTON_SECONDARY);
    gesture.connect_pressed(move |gesture, _, x, y| {
        let Some((inner, row, index)) = pressed_row(&list, gesture) else {
            return;
        };
        // `PopupMenu::open_at(&list, ..)` は `GtkListBox` の座標で受けるので、
        // 行の座標からそこへ直す。
        let local = graphene::Point::new(x as f32, y as f32);
        let Some(at) = row.compute_point(&inner.native, &local) else {
            return;
        };
        // ほかの右クリックの受け口 (祖先に付けた `PopupMenu` など) と
        // 二重にメニューを出さないよう、通知先があるときはここで握る。
        if inner.context_menu.is_set() {
            gesture.set_state(gtk::EventSequenceState::Claimed);
        }
        inner
            .context_menu
            .emit((index, Point::new(f64::from(at.x()), f64::from(at.y()))));
    });
    gesture
}

/// The row the gesture is attached to, and that row's index.
///
/// The index is looked up from the position at the time of the press (so it stays
/// correct even if the rows are rebuilt).
fn pressed_row(
    list: &Weak<ListInner>,
    gesture: &gtk::GestureClick,
) -> Option<(Rc<ListInner>, gtk::ListBoxRow, usize)> {
    let inner = list.upgrade()?;
    let row = gesture
        .widget()
        .and_downcast::<gtk::ListBoxRow>()
        .filter(|row| row.is_sensitive())?;
    let index = inner.built_start.get() + usize::try_from(row.index()).ok()?;
    Some((inner, row, index))
}

/// A key receiver that picks up Enter while a row has focus, as a row activation.
///
/// `GtkListBox`'s own Enter (`activate-cursor-row`) still works as before
/// (selection and [`ListRow::on_activate`]). Enter while a field or button inside
/// the row has focus belongs to that control, so it is not picked up.
fn enter_controller(list: Weak<ListInner>) -> gtk::EventControllerKey {
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    keys.connect_key_pressed(move |_, key, _, state| {
        let enter = matches!(
            key,
            gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::ISO_Enter
        );
        let modifiers = gdk::ModifierType::SHIFT_MASK
            | gdk::ModifierType::CONTROL_MASK
            | gdk::ModifierType::ALT_MASK
            | gdk::ModifierType::SUPER_MASK
            | gdk::ModifierType::META_MASK;
        if !enter || state.intersects(modifiers) {
            return glib::Propagation::Proceed;
        }
        let Some(inner) = list.upgrade() else {
            return glib::Propagation::Proceed;
        };
        let focused = inner
            .native
            .root()
            .and_then(|root| root.focus())
            .and_downcast::<gtk::ListBoxRow>()
            .filter(|row| row.parent().as_ref() == Some(inner.native.upcast_ref()));
        if let Some(row) = focused.filter(|row| row.is_sensitive()) {
            if let Ok(offset) = usize::try_from(row.index()) {
                inner.row_activate.emit(inner.built_start.get() + offset);
            }
        }
        glib::Propagation::Proceed
    });
    keys
}

/// Moves the vertical scroll to where `top..bottom` (content coordinates) is
/// visible.
///
/// If it is visible nothing moves; if it sticks out above, the top is aligned, and
/// if below, the bottom.
pub(crate) fn reveal_range(scroller: &gtk::ScrolledWindow, top: f64, bottom: f64) {
    let adjustment = scroller.vadjustment();
    let view_top = adjustment.value();
    let page = adjustment.page_size();
    if top < view_top {
        adjustment.set_value(top);
    } else if bottom > view_top + page {
        adjustment.set_value(bottom - page);
    }
}

/// Makes `row` (a descendant of the scroll area's content) visible.
///
/// Right after the rows are rebuilt, or right after a collapsed branch is
/// expanded, no space has been allotted yet, so it tries again on the next frame.
///
/// If `after_layout` is `true`, it does not try on the spot but after the next
/// layout has finished. A row right after its collapsed branch is expanded reports
/// a bogus position from before allocation (a few px high), so the immediate value
/// cannot be trusted.
pub(crate) fn reveal_widget(
    scroller: &gtk::ScrolledWindow,
    row: &impl IsA<gtk::Widget>,
    after_layout: bool,
) {
    fn attempt(scroller: &gtk::ScrolledWindow, row: &gtk::Widget) -> bool {
        // `GtkViewport` は中身をスクロールのぶんずらして置くので、ビューポート
        // 基準では「見えている範囲の中」の位置になる。中身の座標で測るため、
        // ビューポートの子を基準にする。
        let Some(content) = scroller.child().and_then(|viewport| viewport.first_child()) else {
            return false;
        };
        let Some(bounds) = row.compute_bounds(&content) else {
            return false;
        };
        if bounds.height() <= 0.0 {
            return false;
        }
        let top = f64::from(bounds.y());
        let bottom = top + f64::from(bounds.height());
        // 閉じていた枝の行は、前に配られた古い場所を持ったままのことがある。
        // 中身の高さがまだ伸びていなければ、レイアウトの前とみなして待つ。
        if bottom > scroller.vadjustment().upper() + 0.5 {
            return false;
        }
        reveal_range(scroller, top, bottom);
        true
    }
    let row = row.as_ref().clone();
    if !after_layout && attempt(scroller, &row) {
        return;
    }
    // フレームの最初 (tick) はレイアウトより前に来るので、1 回目の tick は
    // まだ古い場所を見る。2 回目からは前のフレームのレイアウトが済んでいる。
    // 数フレーム試してだめなら諦める。
    let frames = std::cell::Cell::new(0u8);
    scroller.add_tick_callback(move |scroller, _| {
        frames.set(frames.get() + 1);
        if frames.get() < 2 {
            return glib::ControlFlow::Continue;
        }
        if attempt(scroller, &row) || frames.get() >= REVEAL_FRAMES {
            glib::ControlFlow::Break
        } else {
            glib::ControlFlow::Continue
        }
    });
}

/// The maximum number of frames to wait for a row's position to be allotted.
const REVEAL_FRAMES: u8 = 5;
