//! Lists (AppKit).
//!
//! A single-column `NSTableView` placed in an `NSScrollView`. It is the same
//! control as macOS's source lists and file lists, and row drawing, scrolling,
//! multiple selection with ⌘ / Shift and keyboard navigation are all done by
//! AppKit.
//!
//! Text-only [`ListItem`]s are also normalized into [`ListRow`]s and handled
//! through the same row model and cell creation path. Selection and row activation
//! are passed to Rust closures.
//!
//! **Row clicks are received through the `NSTableView`'s action.** Hit-testing a
//! click on a display-only label or icon returns the table rather than the cell, so
//! real clicks never reach the cell's `mouseDown:`. Buttons and fields are hit
//! themselves, so this action is not called and nothing fires twice.
//!
//! **Row activation (double-click) is also received through the `NSTableView`'s
//! `doubleAction`.** Return / Enter are keys `NSTableView` does nothing with, so
//! they are caught in `keyDown:` and sent to the same notification. Right-clicks
//! come through `rightMouseDown:`, and other ways of asking for a context menu, such
//! as Control + click, through `menuForEvent:`, which AppKit calls when it wants a
//! context menu; the clicked row and position are passed to the app. The app shows
//! the menu itself with [`crate::PopupMenu`].

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use dispatch2::{DispatchQueue, MainThreadBound};
use naui_core::{
    finish_active_drag, Align, DragData, ListItem, Orientation, Point, Result, RowDragging,
    RowDropAction, RowMove, RowSource, SelectionMode, Sizing, TextColor, TextStyle,
};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly, Message};
use objc2_app_kit::{
    NSColor, NSControlTextEditingDelegate, NSDragOperation, NSDraggingInfo, NSDraggingSession,
    NSEvent, NSEventModifierFlags, NSLayoutConstraint, NSMenu, NSPasteboardWriting, NSScrollView,
    NSTableCellView, NSTableColumn, NSTableColumnResizingOptions, NSTableView,
    NSTableViewColumnAutoresizingStyle, NSTableViewDataSource, NSTableViewDelegate,
    NSTableViewDropOperation, NSTableViewStyle, NSTextField, NSView, NSViewNoIntrinsicMetric,
};
use objc2_foundation::{
    NSArray, NSIndexSet, NSInteger, NSMutableIndexSet, NSNotification, NSPoint, NSSize, NSString,
};

use crate::drag::{is_local, Prepared};
use crate::row_cell::{CellOwner, WidgetCell};
use crate::trampoline::{SelectHandler, SharedSlot, ValueHandler};
use crate::widgets::{Label, Stack, Widget};

/// Only one column is used, so the identifier can be fixed.
const COLUMN_ID: &str = "naui.list.column";

/// The padding above and below a row. AppKit computes the row height from the
/// constraints.
pub(crate) const ROW_PADDING: f64 = 4.0;
/// The spacing between the label and the secondary text.
const DETAIL_SPACING: f64 = 1.0;

/// The handler notified when a row is clicked.
///
/// Replacing the same row's callback during the call does not double-borrow.
#[derive(Clone, Default)]
pub(crate) struct ActivationHandler(SharedSlot<dyn FnMut()>);

impl ActivationHandler {
    pub(crate) fn set(&self, f: impl FnMut() + 'static) {
        *self.0.borrow_mut() = Some(Box::new(f));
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
/// [`ListItem`] is a convenience API for lists that need only strings. To combine
/// icons, several labels, check boxes, trailing buttons and so on, as in a settings
/// screen, build the content with `Grid` / `Stack` and wrap it in this type.
///
/// ```no_run
/// # use naui_macos::{ListRow, Widget};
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

    /// Whether the whole row can be selected.
    ///
    /// Set to `false` for settings rows where only the buttons or check boxes inside
    /// are operated.
    pub fn selectable(mut self, selectable: bool) -> Self {
        self.selectable = selectable;
        self
    }

    pub fn is_selectable(&self) -> bool {
        self.selectable
    }

    /// What to do when a label, icon or empty space inside the row is clicked.
    ///
    /// It is not called when a control such as a check box, button or text field is
    /// clicked directly, so the same action does not fire twice.
    pub fn on_activate(&self, f: impl FnMut() + 'static) {
        self.activation.set(f);
    }

    /// The view for one row. With `min_height`, the row is at least that tall.
    fn cell_view(
        &self,
        mtm: MainThreadMarker,
        min_height: Option<f64>,
        owner: CellOwner,
    ) -> Retained<NSView> {
        match &self.content {
            ListRowContent::Item(item) => list_item_cell_view(mtm, item, min_height),
            ListRowContent::Custom(content) => custom_cell_view(mtm, &**content, min_height, owner),
        }
    }

    /// Takes the row's widget out of its current parent, as the list now holds it
    /// (see [`crate::row_cell`]).
    fn claim(&self, owner: CellOwner) {
        if let ListRowContent::Custom(content) = &self.content {
            crate::row_cell::claim(&content.native_view(), owner);
        }
    }

    /// A row that can be neither selected nor operated (`ListItem::enabled(false)`).
    ///
    /// The other platforms disable the row itself, so neither activation nor the
    /// context menu reaches it. `NSTableView` has no disabled rows, so this checks it
    /// here to match.
    fn is_disabled_item(&self) -> bool {
        matches!(&self.content, ListRowContent::Item(item) if !item.enabled)
    }
}

/// Where rows come from: rows the app passed ([`List::set_rows`]) or rows built when
/// they become visible ([`List::set_row_builder`]).
///
/// `NSTableView` asks only for the rows it shows, so nothing else limits the rows here.
/// Built rows are remembered until they leave the screen, because whether a row can be
/// selected and its activation are looked up from them.
#[derive(Default)]
struct ListRows {
    source: RowSource<ListRow>,
    built: RefCell<HashMap<usize, ListRow>>,
    /// Whether the app's function is building a row right now.
    building: Cell<bool>,
    /// The mark on the cells this list makes, telling them from a parent a row's
    /// widget was moved to.
    owner: CellOwner,
    /// The built rows whose widgets were taken since the app last handed rows over
    /// ([`List::set_row_builder`], [`List::refresh`]). Building such a row again,
    /// because AppKit showed it again, does not take its widget back from a parent the
    /// app moved it to.
    claimed: RefCell<HashSet<usize>>,
}

impl ListRows {
    fn len(&self) -> usize {
        self.source.len()
    }

    fn set_rows(&self, rows: Vec<ListRow>) {
        self.built.borrow_mut().clear();
        self.claimed.borrow_mut().clear();
        for row in &rows {
            row.claim(self.owner);
        }
        self.source.set_rows(rows);
    }

    fn set_builder(&self, count: usize, build: impl FnMut(usize) -> Result<ListRow> + 'static) {
        self.built.borrow_mut().clear();
        self.claimed.borrow_mut().clear();
        self.source.set_builder(count, build);
    }

    /// Whether this is being called from inside the app's function that builds a row.
    fn is_building(&self) -> bool {
        self.building.get()
    }

    /// The contents of that row, building it if it is not built yet.
    ///
    /// `None` if the rows were replaced while building it: the row belongs to the old
    /// rows, and the table reloads afterwards ([`List::reload_after_build`]).
    fn row(&self, index: usize) -> Option<ListRow> {
        if !self.source.is_built() {
            return self.source.row(index)?.ok();
        }
        if let Some(row) = self.built.borrow().get(&index) {
            return Some(row.clone());
        }
        let generation = self.source.generation();
        let was_building = self.building.replace(true);
        let row = self.source.row(index);
        self.building.set(was_building);
        if self.source.generation() != generation {
            return None;
        }
        // 組み立てに失敗した行は、空の行にする。
        let row = row?.unwrap_or_else(|_| ListRow::from_item(ListItem::new("")));
        // アプリが行を渡し直してから初めて組み立てた行は、中身をいまの親から
        // 引き取る。AppKit が出し直すための組み立てでは引き取らない。
        if self.claimed.borrow_mut().insert(index) {
            row.claim(self.owner);
        }
        self.source.note_selectable(index, row.is_selectable());
        self.built.borrow_mut().insert(index, row.clone());
        Some(row)
    }

    /// A row that can already be read, without building anything.
    fn read<R>(&self, index: usize, read: impl FnOnce(&ListRow) -> R) -> Option<R> {
        if !self.source.is_built() {
            return self.source.with_stored(index, read);
        }
        self.built.borrow().get(&index).map(read)
    }

    fn is_selectable(&self, index: usize) -> bool {
        self.source.is_selectable(index, ListRow::is_selectable)
    }

    fn is_disabled_item(&self, index: usize) -> bool {
        self.read(index, ListRow::is_disabled_item).unwrap_or(false)
    }

    fn activation(&self, index: usize) -> Option<ActivationHandler> {
        self.read(index, |row| row.activation.clone())
    }

    fn forget_built(&self) {
        self.built.borrow_mut().clear();
    }

    /// Lets the next build of each row take its widgets again, as the app handed the
    /// rows over again ([`List::refresh`]).
    fn hand_over_again(&self) {
        self.claimed.borrow_mut().clear();
    }

    /// Moves the rows, along with what was built for them.
    fn move_rows(&self, moved: &RowMove) {
        self.source.move_rows(moved);
        let built = std::mem::take(&mut *self.built.borrow_mut());
        *self.built.borrow_mut() = built
            .into_iter()
            .map(|(index, row)| (moved.new_index(index), row))
            .collect();
        let claimed = std::mem::take(&mut *self.claimed.borrow_mut());
        *self.claimed.borrow_mut() = claimed
            .into_iter()
            .map(|index| moved.new_index(index))
            .collect();
    }

    /// Forgets a row that left the screen, so built rows do not pile up without limit.
    fn forget_row(&self, index: usize) {
        self.built.borrow_mut().remove(&index);
    }
}

/// The key codes of Return and the keypad Enter.
const RETURN_KEY_CODES: [u16; 2] = [36, 76];

/// The state seen by the `NSTableView` that receives row activation and context
/// menus.
struct ListTableState {
    rows: Rc<ListRows>,
    /// The handler for double-clicks and Return / Enter.
    row_activate: SelectHandler,
    /// The handler for right-clicks.
    context_menu: ValueHandler<(usize, Point)>,
}

impl ListTableState {
    /// The index, if `row` is a row that can receive activation and context menus.
    fn live_row(&self, row: NSInteger) -> Option<usize> {
        let index = usize::try_from(row).ok().filter(|&i| i < self.rows.len())?;
        (!self.rows.is_disabled_item(index)).then_some(index)
    }
}

define_class!(
    #[unsafe(super(NSTableView))]
    #[thread_kind = MainThreadOnly]
    #[name = "NauiListTableView"]
    #[ivars = ListTableState]
    /// An `NSTableView` that receives row clicks, activation and context menus.
    ///
    /// It also receives its own target / action (`NSTableView` does not retain its
    /// target, but there is no lifetime concern when it is itself).
    struct ListTableView;

    unsafe impl NSObjectProtocol for ListTableView {}

    impl ListTableView {
        /// A row click (action).
        #[unsafe(method(nauiRowClicked:))]
        fn row_clicked(&self, _sender: Option<&AnyObject>) {
            let Ok(index) = usize::try_from(self.clickedRow()) else {
                return;
            };
            // 通知の中から `set_rows` を呼べるように、借りたまま呼ばない。
            let activation = self.ivars().rows.activation(index);
            if let Some(activation) = activation {
                activation.emit();
            }
        }

        /// A row double-click (doubleAction).
        #[unsafe(method(nauiRowDoubleClicked:))]
        fn row_double_clicked(&self, _sender: Option<&AnyObject>) {
            let state = self.ivars();
            if let Some(index) = state.live_row(self.clickedRow()) {
                state.row_activate.emit(index);
            }
        }

        /// Right-click. Over a row with a handler set, it notifies and stops here.
        ///
        /// If `menuForEvent:` merely returned `nil`, AppKit would pass the right-click to
        /// the parent (the scroll view), and even a menu attached with `PopupMenu::attach`
        /// would appear.
        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, event: &NSEvent) {
            if !self.notify_context_menu(event) {
                let _: () = unsafe { msg_send![super(self), rightMouseDown: event] };
            }
        }

        /// Where AppKit asks for a context menu by means other than right-click (Control +
        /// click and so on).
        ///
        /// If a handler is set and the click was over a row, it passes the row and position
        /// and returns `nil` (the app shows the menu with `PopupMenu::open_at`). Otherwise
        /// it leaves it to `NSTableView`'s default behavior (its own `menu`).
        #[unsafe(method_id(menuForEvent:))]
        fn menu_for_event(&self, event: &NSEvent) -> Option<Retained<NSMenu>> {
            if self.notify_context_menu(event) {
                None
            } else {
                unsafe { msg_send![super(self), menuForEvent: event] }
            }
        }

        /// Return / Enter activates the selected row (the most recently selected one).
        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            let state = self.ivars();
            let modifiers = event.modifierFlags()
                & (NSEventModifierFlags::Command
                    | NSEventModifierFlags::Option
                    | NSEventModifierFlags::Control
                    | NSEventModifierFlags::Shift);
            if RETURN_KEY_CODES.contains(&event.keyCode())
                && modifiers.is_empty()
                && state.row_activate.is_set()
            {
                if let Some(index) = state.live_row(self.selectedRow()) {
                    state.row_activate.emit(index);
                    return;
                }
            }
            let _: () = unsafe { msg_send![super(self), keyDown: event] };
        }
    }
);

impl ListTableView {
    fn new(mtm: MainThreadMarker, state: ListTableState) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(state);
        unsafe { msg_send![super(this), init] }
    }

    /// If a handler is set and the click was over a row, notifies the row and position
    /// and returns `true`.
    fn notify_context_menu(&self, event: &NSEvent) -> bool {
        let state = self.ivars();
        if !state.context_menu.is_set() {
            return false;
        }
        let at_table = self.convertPoint_fromView(event.locationInWindow(), None);
        let Some(index) = state.live_row(self.rowAtPoint(at_table)) else {
            return false;
        };
        let point = self.list_point(event);
        state.context_menu.emit((index, point));
        true
    }

    /// Returns the event's position in coordinates from the top left of the `List`'s
    /// view (the outer scroll view). Can be passed straight to `PopupMenu::open_at`.
    fn list_point(&self, event: &NSEvent) -> Point {
        let outer: Retained<NSView> = match self.enclosingScrollView() {
            Some(scroll) => {
                let view: &NSView = &scroll;
                view.retain()
            }
            None => {
                let view: &NSView = self;
                view.retain()
            }
        };
        let local = outer.convertPoint_fromView(event.locationInWindow(), None);
        // AppKit のビュー座標は既定で左下原点。naui は左上原点でそろえる。
        let y = if outer.isFlipped() {
            local.y
        } else {
            outer.bounds().size.height - local.y
        };
        Point::new(local.x, y)
    }
}

/// The closure notified with the selected rows.
type SelectionFn = dyn FnMut(&[usize]);

/// The handler notified when the selection changes.
///
/// To use the same shape for single and multiple selection, the selected rows are
/// passed in ascending order. With multiple selection it can be empty.
#[derive(Clone, Default)]
pub(crate) struct SelectionHandler(SharedSlot<SelectionFn>);

impl SelectionHandler {
    pub(crate) fn set(&self, f: impl FnMut(&[usize]) + 'static) {
        *self.0.borrow_mut() = Some(Box::new(f));
    }

    /// Notifies the selection. Does nothing if not set yet.
    pub(crate) fn emit(&self, indices: &[usize]) {
        // クロージャの中からリストを操作しても二重借用にならないよう、
        // 呼び出しの間だけ取り出す (`SelectHandler` と同じ形)。
        let Some(mut f) = self.0.borrow_mut().take() else {
            return;
        };
        f(indices);
        let mut slot = self.0.borrow_mut();
        if slot.is_none() {
            *slot = Some(f);
        }
    }
}

/// The state seen by the data source and delegate. Shared with the handle.
struct SourceState {
    rows: Rc<ListRows>,
    handler: SelectionHandler,
    /// Stops notifications only while the selection is being changed from code, since
    /// AppKit calls the delegate even for `selectRowIndexes:`.
    silent: Rc<Cell<bool>>,
    /// The row height decided by the app ([`List::set_row_height`]).
    fixed_row_height: Rc<Cell<Option<f64>>>,
    /// Whether the user can drag rows ([`List::set_reorderable`]).
    reorderable: Cell<bool>,
    /// The rows being dragged out of this list, from the start of the drag to its end.
    ///
    /// This is what a drag carries within the list: the pasteboard gets only a marker
    /// ([`crate::drag`]).
    dragging: RefCell<Option<Vec<usize>>>,
    /// The data the rows carry to other widgets, and the data dropped between rows.
    row_drag: RowDragging<[usize], usize>,
    prepared: Prepared<Vec<usize>>,
    /// The list, for moving the rows when they are dropped. Set right after it is made.
    list: RefCell<std::rc::Weak<ListInner>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "NauiListSource"]
    #[ivars = SourceState]
    struct ListSource;

    unsafe impl NSObjectProtocol for ListSource {}

    unsafe impl NSTableViewDataSource for ListSource {
        #[unsafe(method(numberOfRowsInTableView:))]
        fn number_of_rows(&self, _table_view: &NSTableView) -> NSInteger {
            self.ivars().rows.len() as NSInteger
        }

        /// What a row puts on the pasteboard when dragged. Rows that cannot be selected
        /// answer `nil`, so they cannot be dragged.
        #[unsafe(method_id(tableView:pasteboardWriterForRow:))]
        fn pasteboard_writer_for_row(
            &self,
            _table_view: &NSTableView,
            row: NSInteger,
        ) -> Option<Retained<ProtocolObject<dyn NSPasteboardWriting>>> {
            self.writer_for_row(row)
        }

        #[unsafe(method(tableView:draggingSession:willBeginAtPoint:forRowIndexes:))]
        fn dragging_will_begin(
            &self,
            _table_view: &NSTableView,
            session: Option<&NSDraggingSession>,
            _screen_point: NSPoint,
            row_indexes: &NSIndexSet,
        ) {
            let rows = indices_of(row_indexes, self.ivars().rows.len());
            self.begin_drag(session, rows);
        }

        #[unsafe(method(tableView:draggingSession:endedAtPoint:operation:))]
        fn dragging_ended(
            &self,
            _table_view: &NSTableView,
            _session: Option<&NSDraggingSession>,
            _screen_point: NSPoint,
            _operation: NSDragOperation,
        ) {
            self.end_drag();
        }

        /// Takes this table's own rows and the data of other widgets' rows, always
        /// between two rows.
        #[unsafe(method(tableView:validateDrop:proposedRow:proposedDropOperation:))]
        fn validate_drop(
            &self,
            table_view: &NSTableView,
            info: &ProtocolObject<dyn NSDraggingInfo>,
            row: NSInteger,
            _operation: NSTableViewDropOperation,
        ) -> NSDragOperation {
            let lands_here = self.drop_at(info, row).is_some();
            if !lands_here && !(is_local(info) && crate::drag::accepted_above(table_view)) {
                return NSDragOperation::None;
            }
            crate::drag::show_feedback(table_view, lands_here);
            table_view.setDropRow_dropOperation(row, NSTableViewDropOperation::Above);
            NSDragOperation::Move
        }

        #[unsafe(method(tableView:acceptDrop:row:dropOperation:))]
        fn accept_drop(
            &self,
            table_view: &NSTableView,
            info: &ProtocolObject<dyn NSDraggingInfo>,
            row: NSInteger,
            _operation: NSTableViewDropOperation,
        ) -> bool {
            self.accept_rows(table_view, info, row)
        }
    }

    // NSTableViewDelegate は NSControlTextEditingDelegate を継承している。
    unsafe impl NSControlTextEditingDelegate for ListSource {}

    unsafe impl NSTableViewDelegate for ListSource {
        // Retained を返すので `method_id`。所有権の扱いは objc2 が面倒を見る。
        #[unsafe(method_id(tableView:viewForTableColumn:row:))]
        fn view_for_row(
            &self,
            _table_view: &NSTableView,
            _column: Option<&NSTableColumn>,
            row: NSInteger,
        ) -> Option<Retained<NSView>> {
            let mtm = MainThreadMarker::from(self);
            // 組み立てでアプリのコードが動くので、借用を持ったまま呼ばない。
            usize::try_from(row)
                .ok()
                .and_then(|row| self.ivars().rows.row(row))
                .map(|row| {
                    let state = self.ivars();
                    row.cell_view(mtm, state.fixed_row_height.get(), state.rows.owner)
                })
        }

        #[unsafe(method(tableView:shouldSelectRow:))]
        fn should_select_row(&self, _table_view: &NSTableView, row: NSInteger) -> bool {
            usize::try_from(row)
                .ok()
                .is_some_and(|row| self.ivars().rows.is_selectable(row))
        }

        // 行が画面から外れたら、その行のために組み立てたものを忘れる。
        // ここからテーブルへ問い合わせない (`Table` と同じ。再入の警告になる)。
        #[unsafe(method(tableView:didRemoveRowView:forRow:))]
        fn did_remove_row_view(
            &self,
            _table_view: &NSTableView,
            _row_view: &NSView,
            row: NSInteger,
        ) {
            // 行が消されたときは -1 が来る。
            if let Ok(row) = usize::try_from(row) {
                self.ivars().rows.forget_row(row);
            }
        }

        #[unsafe(method(tableViewSelectionDidChange:))]
        fn selection_did_change(&self, notification: &NSNotification) {
            // 行数は `items` から見る。`set_items` が `items` を書き換えてから
            // `reloadData` を呼ぶまでの間はテーブルと食い違うが、その区間は
            // `without_notifying` で囲まれていてここへは来ない。
            let state = self.ivars();
            if state.silent.get() {
                return;
            }
            let Some(object) = notification.object() else {
                return;
            };
            let Ok(table) = object.downcast::<NSTableView>() else {
                return;
            };
            let indices = selected_indices(&table, state.rows.len());
            state.handler.emit(&indices);
        }
    }
);

/// Creates the view for one row.
///
/// The content is built from naui's `Stack` and `Label`. The smallness and dimness
/// of the secondary text come from [`TextStyle::Caption`] and
/// [`TextColor::Secondary`], so no point size or color is written here.
pub(crate) fn cell_view(
    mtm: MainThreadMarker,
    label: &str,
    detail: Option<&str>,
    enabled: bool,
) -> Retained<NSView> {
    item_cell_view(mtm, label, detail, enabled, None)
}

/// [`cell_view`] with a minimum row height.
fn item_cell_view(
    mtm: MainThreadMarker,
    label: &str,
    detail: Option<&str>,
    enabled: bool,
    min_height: Option<f64>,
) -> Retained<NSView> {
    let (content, title) = item_content(mtm, label, detail, enabled);
    let cell = cell_with_content(NSTableCellView::new(mtm), &content, min_height);
    // `textField` に入れておくと、行の背景色に合わせた文字色や
    // アクセシビリティの扱いを NSTableCellView が面倒を見る。
    unsafe { cell.setTextField(Some(&title)) };
    let view: &NSView = cell.as_ref();
    view.retain()
}

/// Puts `ListItem`s on the same cell path as `ListRow`s.
fn list_item_cell_view(
    mtm: MainThreadMarker,
    item: &ListItem,
    min_height: Option<f64>,
) -> Retained<NSView> {
    item_cell_view(
        mtm,
        &item.label,
        item.detail.as_deref(),
        item.enabled,
        min_height,
    )
}

/// The content of a text-only row. The returned `NSTextField` is the first line's.
fn item_content(
    mtm: MainThreadMarker,
    label: &str,
    detail: Option<&str>,
    enabled: bool,
) -> (Stack, Retained<NSTextField>) {
    let content = Stack::new(mtm, Orientation::Vertical);
    content.set_align(Align::Fill);
    content.set_spacing(DETAIL_SPACING);

    let title = row_label(mtm, label);
    let mut lines = vec![title.clone()];
    content.append(&title);
    if let Some(detail) = detail {
        let sub = row_label(mtm, detail);
        sub.set_style(TextStyle::Caption);
        sub.set_color(TextColor::Secondary);
        content.append(&sub);
        lines.push(sub);
    }
    // 無効の色は**役割の色より後に**当てる。補助は役割としては `Secondary`
    // だが、選べない行ではそちらより無効の色が勝つ。
    if !enabled {
        for line in &lines {
            dim_disabled(line);
        }
    }
    (content, native_field(&title))
}

/// One piece of text placed in a row.
///
/// **It stretches to the full width of the row.** Only once the width is decided
/// can text that does not fit be cut off with an ellipsis.
fn row_label(mtm: MainThreadMarker, text: &str) -> Label {
    let label = Label::new(mtm, text);
    label.set_sizing(Sizing::fill_width());
    label
}

/// The text color of rows that cannot be selected.
///
/// `NSTableView` has no notion of disabled rows, so the color AppKit uses for
/// disabled controls is applied to the text (the other platforms can disable
/// the row itself, so this treatment is macOS only).
fn dim_disabled(label: &Label) {
    native_field(label).setTextColor(Some(&NSColor::disabledControlTextColor()));
}

/// The label's real object. Needed only when passing it to `NSTableCellView`.
fn native_field(label: &Label) -> Retained<NSTextField> {
    label
        .native_view()
        .downcast()
        .expect("the label is an NSTextField")
}

/// Creates an `NSTableCellView` holding one content view.
///
/// If an `NSTextField` with only text were used as the row as is, AppKit would draw
/// the text at the top of its frame, misaligning it from the selection highlight
/// that fills the row. Putting it inside AppKit's standard `NSTableCellView`, with
/// the top and bottom margins **connected by constraints**, lets Auto Layout
/// (`usesAutomaticRowHeights`) decide the height, so the highlight and the text line
/// up with one line or two.
///
/// With `min_height`, the row is at least that tall and the content is centered in it. A
/// row whose content needs more grows, so nothing is cut off.
fn cell_with_content(
    cell: Retained<NSTableCellView>,
    content: &dyn Widget,
    min_height: Option<f64>,
) -> Retained<NSTableCellView> {
    let view = content.native_view();
    view.setTranslatesAutoresizingMaskIntoConstraints(false);
    cell.addSubview(&view);
    let mut constraints = vec![
        view.leadingAnchor()
            .constraintEqualToAnchor(&cell.leadingAnchor()),
        view.trailingAnchor()
            .constraintEqualToAnchor(&cell.trailingAnchor()),
    ];
    match min_height {
        None => constraints.extend([
            view.topAnchor()
                .constraintEqualToAnchor_constant(&cell.topAnchor(), ROW_PADDING),
            cell.bottomAnchor()
                .constraintEqualToAnchor_constant(&view.bottomAnchor(), ROW_PADDING),
        ]),
        Some(height) => constraints.extend([
            view.centerYAnchor()
                .constraintEqualToAnchor(&cell.centerYAnchor()),
            view.topAnchor()
                .constraintGreaterThanOrEqualToAnchor_constant(&cell.topAnchor(), ROW_PADDING),
            cell.bottomAnchor()
                .constraintGreaterThanOrEqualToAnchor_constant(&view.bottomAnchor(), ROW_PADDING),
            cell.heightAnchor()
                .constraintGreaterThanOrEqualToConstant(height),
        ]),
    }
    NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&constraints));
    cell
}

/// The cell of a row whose widget could not be built.
pub(crate) fn empty_cell_view(mtm: MainThreadMarker, owner: CellOwner) -> Retained<NSView> {
    let cell = WidgetCell::with_owner(mtm, owner);
    let view: &NSView = cell.as_ref();
    view.retain()
}

/// Connects any widget to Auto Layout, including the row height.
///
/// If the app moved the widget to another parent after handing it to the list, the
/// row stays empty rather than taking it back (see [`crate::row_cell`]).
pub(crate) fn custom_cell_view(
    mtm: MainThreadMarker,
    content: &dyn Widget,
    min_height: Option<f64>,
    owner: CellOwner,
) -> Retained<NSView> {
    let cell = WidgetCell::with_owner(mtm, owner);
    let cell = if owner.may_take(&content.native_view()) {
        cell_with_content(cell, content, min_height)
    } else {
        // 空の行にも高さを決める制約を置く。自動の行の高さは制約から測るため。
        cell.heightAnchor()
            .constraintEqualToConstant(min_height.unwrap_or(0.0).max(ROW_PADDING * 2.0))
            .setActive(true);
        cell
    };
    let view: &NSView = cell.as_ref();
    view.retain()
}

impl ListSource {
    fn writer_for_row(
        &self,
        row: NSInteger,
    ) -> Option<Retained<ProtocolObject<dyn NSPasteboardWriting>>> {
        let row = usize::try_from(row).ok()?;
        let rows = self.grabbed(row)?;
        let data = self.data_of(&rows);
        if data.is_none() && !self.ivars().reorderable.get() {
            return None;
        }
        let nth = rows.iter().position(|&other| other == row)?;
        Some(crate::drag::writer(data.as_ref(), nth))
    }

    /// The rows that go along when the user grabs `row`: the selection when it is in it.
    /// `None` if it cannot be dragged.
    fn grabbed(&self, row: usize) -> Option<Vec<usize>> {
        let state = self.ivars();
        let can_drag = state.reorderable.get() || state.row_drag.has_source();
        if !can_drag || !state.rows.is_selectable(row) {
            return None;
        }
        let list = List(state.list.borrow().upgrade()?);
        let selection = list.draggable_rows(&list.selection());
        Some(match selection.contains(&row) {
            true => selection,
            false => vec![row],
        })
    }

    /// The data the app attaches to `rows`, asked once for each drag.
    fn data_of(&self, rows: &Vec<usize>) -> Option<DragData> {
        let state = self.ivars();
        state.prepared.data(MainThreadMarker::from(self), rows, || {
            state.row_drag.data_of(rows)
        })
    }

    fn begin_drag(&self, session: Option<&NSDraggingSession>, rows: Vec<usize>) {
        let data = self.data_of(&rows);
        crate::drag::match_files(session, data.as_ref(), rows.len());
        self.ivars().dragging.replace(Some(rows));
        self.ivars().row_drag.begin(data);
    }

    fn end_drag(&self) {
        self.ivars().dragging.take();
        self.ivars().prepared.clear();
        self.ivars().row_drag.end();
    }

    /// Takes the drop into the gap above `row`, or passes it on to the widgets around
    /// the table.
    fn accept_rows(
        &self,
        table_view: &NSTableView,
        info: &ProtocolObject<dyn NSDraggingInfo>,
        row: NSInteger,
    ) -> bool {
        let Some((action, gap)) = self.drop_at(info, row) else {
            return is_local(info) && crate::drag::drop_above(table_view);
        };
        finish_active_drag();
        match action {
            RowDropAction::Move(rows) => {
                let list = self.ivars().list.borrow().upgrade();
                list.is_some_and(|inner| {
                    List(inner).drop_rows(&rows, gap);
                    true
                })
            }
            RowDropAction::Data(data) => self.ivars().row_drag.target.deliver(&data, &gap),
        }
    }

    /// What dropping a drag into the gap above `row` would do, and the gap.
    fn drop_at(
        &self,
        info: &ProtocolObject<dyn NSDraggingInfo>,
        row: NSInteger,
    ) -> Option<(RowDropAction, usize)> {
        if !is_local(info) {
            return None;
        }
        let state = self.ivars();
        // 表の外側の余白は、最後の行より後ろ。
        let len = state.rows.len();
        let gap = usize::try_from(row).map_or(len, |row| row.min(len));
        let dragged = state.dragging.borrow().clone();
        let action = state
            .row_drag
            .action(state.reorderable.get(), dragged, gap)?;
        Some((action, gap))
    }

    fn new(mtm: MainThreadMarker, state: SourceState) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(state);
        unsafe { msg_send![super(this), init] }
    }
}

/// Reads the table's selection as an ascending sequence.
/// The indices in `set` below `len`, in ascending order.
fn indices_of(set: &NSIndexSet, len: usize) -> Vec<usize> {
    let mut indices = Vec::new();
    let mut index = set.firstIndex();
    while index != objc2_foundation::NSNotFound as usize && index < len {
        indices.push(index);
        index = set.indexGreaterThanIndex(index);
    }
    indices
}

pub(crate) fn selected_indices(table: &NSTableView, len: usize) -> Vec<usize> {
    let indexes = table.selectedRowIndexes();
    let mut picked = Vec::with_capacity(indexes.count());
    // 行ではなく選択をたどる。矢印キーのたびに読むので、全行を見ると重くなる。
    // 尽きると `NSNotFound` (どの行番号よりも大きい) が返る。
    let mut index = indexes.firstIndex();
    while index < len {
        picked.push(index);
        index = indexes.indexGreaterThanIndex(index);
    }
    picked
}

/// Supplies the "natural height showing every row" that `NSScrollView` lacks.
///
/// `NSTableView` itself returns an intrinsic size including the automatic row
/// heights, so that is passed on to the outer scroll view. Fixed heights and
/// `Fill` take precedence over this value in `apply_sizing`, so it still scrolls as
/// before.
struct ContentSizedScrollState {
    last_height: Cell<f64>,
}

define_class!(
    #[unsafe(super(NSScrollView))]
    #[thread_kind = MainThreadOnly]
    #[name = "NauiContentSizedListScrollView"]
    #[ivars = ContentSizedScrollState]
    struct ContentSizedScrollView;

    unsafe impl NSObjectProtocol for ContentSizedScrollView {}

    impl ContentSizedScrollView {
        #[unsafe(method(intrinsicContentSize))]
        fn intrinsic_content_size(&self) -> NSSize {
            let height = self.document_height();
            self.ivars().last_height.set(height);
            NSSize::new(unsafe { NSViewNoIntrinsicMetric }, height)
        }

        /// Once the parent hands out a width, the heights of rows that wrap change from
        /// when they were created. Only that change is fed back into the next Auto Layout
        /// pass.
        #[unsafe(method(layout))]
        fn layout(&self) {
            let _: () = unsafe { msg_send![super(self), layout] };
            // 子 Grid の Auto 行高は、親から幅が配られた後に確定する。
            // 先に文書側を解き、更新後の NSTableView の自然高をこの回で読む。
            if let Some(document) = self.documentView() {
                document.layoutSubtreeIfNeeded();
            }
            let height = self.document_height();
            let previous = self.ivars().last_height.get();
            if !previous.is_finite() || (previous - height).abs() > 0.5 {
                self.ivars().last_height.set(height);
                self.invalidateIntrinsicContentSize();
            }
        }
    }
);

impl ContentSizedScrollView {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(ContentSizedScrollState {
            last_height: Cell::new(f64::NAN),
        });
        unsafe { msg_send![super(this), init] }
    }

    fn document_height(&self) -> f64 {
        self.documentView()
            .map(|document| document.intrinsicContentSize().height.max(0.0))
            .unwrap_or(0.0)
    }

    fn invalidate_document_size(&self) {
        self.ivars().last_height.set(f64::NAN);
        // 行が増減すると一覧の自然高が変わる。intrinsic size を捨てるだけでは
        // 親のレイアウトが回らないので (`Grid` の `Auto` 行は自分の `layout` で
        // 行高を引き直す)、親の連なりへも伝える。
        let view: &NSView = self;
        crate::layout::invalidate_ancestors(view);
    }
}

struct ListInner {
    /// The view visible from outside. The list is one widget together with this scroll
    /// view.
    scroll: Retained<ContentSizedScrollView>,
    table: Retained<ListTableView>,
    rows: Rc<ListRows>,
    /// The row height decided by the app ([`List::set_row_height`]).
    fixed_row_height: Rc<Cell<Option<f64>>>,
    /// AppKit's row height, used as its estimate while heights are automatic.
    default_row_height: f64,
    mode: Cell<SelectionMode>,
    handler: SelectionHandler,
    silent: Rc<Cell<bool>>,
    /// The selection to apply once the table has reloaded, while a reload is waiting for
    /// a row build to finish ([`List::reload_after_build`]).
    pending_selection: RefCell<Option<Vec<usize>>>,
    /// The handler told about rows the user moved ([`List::on_reorder`]).
    reorder: ValueHandler<RowMove>,
    /// Delegates and data sources are weak references, so they are held.
    source: Retained<ListSource>,
}

/// A vertical list of selectable rows (NSTableView).
///
/// Inside is a single-column `NSTableView` in an `NSScrollView`, and
/// [`Widget::native_view`] returns that scroll view. Without a height set
/// ([`naui_core::Length::Auto`]), it follows the height of all its rows; with a
/// fixed height or `Fill`, it scrolls whatever overflows.
#[derive(Clone)]
pub struct List(Rc<ListInner>);

impl Widget for List {
    fn native_view(&self) -> Retained<NSView> {
        let scroll: &NSScrollView = self.0.scroll.as_ref();
        let view: &NSView = scroll;
        view.retain()
    }
    fn boxed_clone(&self) -> Box<dyn Widget> {
        Box::new(self.clone())
    }
}

crate::widgets::impl_sizing!(List);

impl List {
    pub(crate) fn new(mtm: MainThreadMarker) -> Self {
        let rows: Rc<ListRows> = Rc::default();
        let table = ListTableView::new(
            mtm,
            ListTableState {
                rows: rows.clone(),
                row_activate: SelectHandler::default(),
                context_menu: ValueHandler::default(),
            },
        );
        table.setStyle(NSTableViewStyle::Inset);
        table.setHeaderView(None);
        table.setAllowsMultipleSelection(false);
        // 単一選択でも「何も選ばれていない」状態を持てるようにする。
        // `<select>` と WinUI の ListBox がどちらも未選択を持てるため。
        table.setAllowsEmptySelection(true);
        table.setColumnAutoresizingStyle(
            NSTableViewColumnAutoresizingStyle::UniformColumnAutoresizingStyle,
        );
        // 行の高さは中身の制約から AppKit に求めさせる。
        // 補助の文字がある行だけ高くなるのはこの指定による。
        table.setUsesAutomaticRowHeights(true);

        let column = NSTableColumn::initWithIdentifier(
            NSTableColumn::alloc(mtm),
            &NSString::from_str(COLUMN_ID),
        );
        column.setResizingMask(NSTableColumnResizingOptions::AutoresizingMask);
        table.addTableColumn(&column);

        let handler = SelectionHandler::default();
        let silent = Rc::new(Cell::new(false));
        let fixed_row_height = Rc::new(Cell::new(None));
        let source = ListSource::new(
            mtm,
            SourceState {
                rows: rows.clone(),
                handler: handler.clone(),
                silent: silent.clone(),
                fixed_row_height: fixed_row_height.clone(),
                reorderable: Cell::new(false),
                dragging: RefCell::new(None),
                row_drag: RowDragging::default(),
                prepared: Prepared::default(),
                list: RefCell::new(std::rc::Weak::new()),
            },
        );
        unsafe {
            table.setDataSource(Some(ProtocolObject::from_ref(&*source)));
            table.setDelegate(Some(ProtocolObject::from_ref(&*source)));
        }

        // 行のクリックは `NSTableView` の action で受ける。
        // 表示専用のラベルやアイコンを押すと、AppKit のヒットテストは
        // セルではなくテーブルを返すため、セル側の `mouseDown` では届かない。
        // ボタンやチェックボックスは自分がヒットするので、この action は
        // 呼ばれず、行の activation と二重に発火しない。ダブルクリックも
        // 同じ切り分けで `doubleAction` に届く。
        unsafe {
            let target: &AnyObject = &table;
            table.setTarget(Some(target));
            table.setAction(Some(sel!(nauiRowClicked:)));
            table.setDoubleAction(Some(sel!(nauiRowDoubleClicked:)));
        }

        let default_row_height = table.rowHeight();
        let scroll = ContentSizedScrollView::new(mtm);
        scroll.setHasVerticalScroller(true);
        let document: &NSView = &table;
        scroll.setDocumentView(Some(document));

        // データを付けるまでは、ほかのアプリへ出さない (同じアプリの中の並べ替えだけ)。
        table.setDraggingSourceOperationMask_forLocal(NSDragOperation::None, false);
        table.setDraggingSourceOperationMask_forLocal(NSDragOperation::Move, true);

        let inner = Rc::new(ListInner {
            scroll,
            table,
            rows,
            fixed_row_height,
            default_row_height,
            mode: Cell::new(SelectionMode::Single),
            handler,
            silent,
            pending_selection: RefCell::new(None),
            reorder: ValueHandler::default(),
            source,
        });
        inner.source.ivars().list.replace(Rc::downgrade(&inner));
        Self(inner)
    }

    /// Rebuilds the rows. Indices change meaning, so the selection is cleared.
    pub fn set_items(&self, items: &[ListItem]) {
        self.0
            .rows
            .set_rows(items.iter().cloned().map(ListRow::from_item).collect());
        self.reload_rows();
    }

    /// Replaces the rows with rows built from any widgets.
    ///
    /// Controls inside a row can have their own callbacks as usual. Indices change
    /// meaning, so the selection is cleared.
    ///
    /// The widgets leave their current parents now. If the app later moves one
    /// elsewhere, its row is left empty rather than taking it back.
    pub fn set_rows(&self, rows: &[ListRow]) {
        self.0.rows.set_rows(rows.to_vec());
        self.reload_rows();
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
    /// A widget `build` returns is taken out of its current parent the first time its
    /// row is built after this call or [`List::refresh`]. If the app then moves it
    /// elsewhere, the row is left empty when AppKit shows it again, rather than taking
    /// the widget back.
    ///
    /// ```no_run
    /// # use naui_macos::{List, ListRow, Ui};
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
        self.0.rows.set_builder(count, build);
        self.reload_rows();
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
        self.0.rows.source.set_selectable(selectable);
    }

    /// Rebuilds the visible rows. The row count and selection stay.
    ///
    /// Use it when what the function passed to [`List::set_row_builder`] returns has
    /// changed. Widgets it returns are taken from wherever they are now, as when the
    /// function was first passed.
    pub fn refresh(&self) {
        self.0.rows.hand_over_again();
        self.rebuild();
    }

    /// Rebuilds the visible rows without handing them over again: a widget the app moved
    /// out of a row stays where it is.
    fn rebuild(&self) {
        let picked = self.selection();
        self.0.rows.forget_built();
        self.0.rows.source.forget_selectable();
        // AppKit が行を聞いている最中には読み直せない。いま組み立てている行も古い。
        if self.0.rows.is_building() {
            self.0.rows.source.invalidate();
            self.reload_after_build();
            self.without_notifying(|this| this.apply_selection(&picked));
            return;
        }
        // ここで読み直すので、予約した読み直しは要らない。
        self.0.pending_selection.take();
        self.without_notifying(|this| {
            this.apply_row_height();
            this.0.table.reloadData();
            this.apply_selection(&picked);
            this.0.scroll.invalidate_document_size();
        });
    }

    /// Sets the row height in logical pixels. Passing 0 or less measures it from the
    /// rows.
    ///
    /// Every row gets at least this height, and a row whose content needs more grows.
    /// AppKit measures rows only when they appear, so with many rows of varying height
    /// the scroll bar shifts as it finds out their real heights; setting a height that
    /// fits every row avoids that.
    pub fn set_row_height(&self, height: f64) {
        self.0
            .fixed_row_height
            .set((height > 0.0).then_some(height));
        self.rebuild();
    }

    /// The row height (logical pixels). 0 if there are no rows.
    ///
    /// With no height set, rows may differ in height, and this is the first row's.
    pub fn row_height(&self) -> f64 {
        if let Some(height) = self.0.fixed_row_height.get() {
            return height;
        }
        match self.len() {
            0 => 0.0,
            _ => self.0.table.rectOfRow(0).size.height,
        }
    }

    fn reload_rows(&self) {
        // AppKit が行を聞いている最中には読み直せない (再入の警告になる)。
        if self.0.rows.is_building() {
            self.reload_after_build();
            return;
        }
        // ここで読み直すので、予約した読み直しと、そのときの行へ向けた選択は要らない。
        self.0.pending_selection.take();
        self.without_notifying(|this| {
            this.apply_row_height();
            this.0.table.reloadData();
            unsafe { this.0.table.deselectAll(None) };
            this.0.scroll.invalidate_document_size();
        });
    }

    /// Reloads the table once the row build in progress has finished, and clears the
    /// selection. The app can still set a selection until then; it is applied afterwards.
    ///
    /// A reload that happens first takes its place by clearing `pending_selection`.
    fn reload_after_build(&self) {
        if self.0.pending_selection.replace(Some(Vec::new())).is_some() {
            return;
        }
        let mtm = MainThreadMarker::from(&*self.0.table);
        let weak = MainThreadBound::new(Rc::downgrade(&self.0), mtm);
        DispatchQueue::main().exec_async(move || {
            // メインキューの仕事はメインスレッドで走る。
            let mtm = MainThreadMarker::new().expect("called outside the main queue");
            if let Some(inner) = weak.into_inner(mtm).upgrade() {
                let list = List(inner);
                // 先に読み直していれば、いまの選択を消さずに終わる。
                let Some(picked) = list.0.pending_selection.take() else {
                    return;
                };
                list.without_notifying(|this| {
                    this.apply_row_height();
                    this.0.table.reloadData();
                    this.apply_selection(&picked);
                    this.0.scroll.invalidate_document_size();
                });
            }
        });
    }

    /// Gives AppKit its estimate for rows it has not measured.
    ///
    /// **Heights stay automatic even with a height set.** A fixed `rowHeight` would cut
    /// off the rows that need more; the minimum is a constraint on each cell instead.
    fn apply_row_height(&self) {
        let estimate = self.0.fixed_row_height.get();
        self.0
            .table
            .setRowHeight(estimate.unwrap_or(self.0.default_row_height));
    }

    /// The number of rows.
    pub fn len(&self) -> usize {
        self.0.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Changes how rows are selected. The meaning of the selection changes, so the
    /// selection is cleared.
    pub fn set_selection_mode(&self, mode: SelectionMode) {
        self.0.mode.set(mode);
        self.0.table.setAllowsMultipleSelection(mode.is_multiple());
        self.without_notifying(|this| this.apply_selection(&[]));
    }

    pub fn selection_mode(&self) -> SelectionMode {
        self.0.mode.get()
    }

    /// The topmost of the selected rows.
    pub fn selected(&self) -> Option<usize> {
        self.selection().first().copied()
    }

    /// The selected rows (ascending). Zero or one for single selection.
    pub fn selection(&self) -> Vec<usize> {
        if let Some(picked) = &*self.0.pending_selection.borrow() {
            return picked.clone();
        }
        selected_indices(&self.0.table, self.len())
    }

    /// Scrolls until row `index` is visible. The selection does not change.
    ///
    /// If it is already visible nothing moves; otherwise it is aligned to the nearer
    /// edge (the top if it is above, the bottom if it is below). Does nothing if out of
    /// range.
    pub fn scroll_to_row(&self, index: usize) {
        if index < self.len() {
            self.0.table.scrollRowToVisible(index as isize);
        }
    }

    /// Selects exactly one row without notifying.
    pub fn set_selected(&self, index: usize) {
        self.set_selection(&[index]);
    }

    /// Replaces the selection without notifying.
    ///
    /// Out-of-range rows, unselectable rows and duplicates are removed, and with single
    /// selection only the first remains ([`SelectionMode::normalize`]).
    pub fn set_selection(&self, indices: &[usize]) {
        let picked = self.normalize(indices);
        self.without_notifying(|this| this.apply_selection(&picked));
    }

    /// Clears the whole selection without notifying.
    pub fn clear_selection(&self) {
        self.without_notifying(|this| this.apply_selection(&[]));
    }

    /// Selects one row through the same path as a user's selection (notifies).
    pub fn select(&self, index: usize) {
        self.select_many(&[index]);
    }

    /// Replaces the selection through the same path as a user's selection (notifies).
    pub fn select_many(&self, indices: &[usize]) {
        let picked = self.normalize(indices);
        // AppKit は同じ選択を選び直すとデリゲートを呼ばない。
        // 通知の回数をそろえるため、ここで 1 回だけ出す。
        self.without_notifying(|this| this.apply_selection(&picked));
        let actual = self.selection();
        self.0.handler.emit(&actual);
    }

    /// Called with the selected rows (ascending) when the selection changes.
    ///
    /// With multiple selection it may be called with none.
    pub fn on_select(&self, f: impl FnMut(&[usize]) + 'static) {
        self.0.handler.set(f);
    }

    /// Called with the row's index when a row is activated (double-clicked, or Return
    /// / Enter).
    ///
    /// With Return / Enter, the target is the selected row (the most recently selected
    /// one if several). To open everything in a multiple selection, read
    /// [`List::selection`] inside it. Not called for rows of `ListItem`s that cannot be
    /// selected (`enabled(false)`).
    pub fn on_row_activate(&self, f: impl FnMut(usize) + 'static) {
        self.0.table.ivars().row_activate.set(f);
    }

    /// Called with the row's index and the click position when a row is right-clicked
    /// (including Control + click).
    ///
    /// The position is in logical pixels from the top left of this list and can be
    /// passed straight to [`crate::PopupMenu::open_at`]. Once set, the `NSTableView`'s
    /// own `menu` no longer appears over rows. The selection does not change (the same
    /// as AppKit). Not called for empty space without rows.
    pub fn on_context_menu(&self, mut f: impl FnMut(usize, Point) + 'static) {
        self.0
            .table
            .ivars()
            .context_menu
            .set(move |(index, point)| f(index, point));
    }

    /// Lets the user rearrange the rows by dragging them within this list. Off by
    /// default.
    ///
    /// This is `NSTableView`'s own drag and drop: the user drags a row, or the selection
    /// when the row pressed is selected, AppKit draws the line where the rows will land
    /// and scrolls while the pointer is near an edge, and naui moves the rows when they
    /// are dropped ([`List::on_reorder`]). Rows that cannot be selected cannot be
    /// dragged. Drops from other widgets go to [`List::on_row_drop`].
    pub fn set_reorderable(&self, reorderable: bool) {
        self.0.source.ivars().reorderable.set(reorderable);
        self.register_for_drops();
    }

    /// Makes the table a destination while it can take something. While it is not, the
    /// window looks for the widget that takes the drag.
    fn register_for_drops(&self) {
        let state = self.0.source.ivars();
        let takes_rows = state.reorderable.get() || state.row_drag.target.is_set();
        crate::drag::register(&self.0.table, takes_rows);
    }

    pub fn is_reorderable(&self) -> bool {
        self.0.source.ivars().reorderable.get()
    }

    /// Called after the user moved rows by dragging them ([`List::set_reorderable`]).
    ///
    /// The rows have already moved and the selection has followed them ([`List::on_select`]
    /// is not called). Move the app's data the same way with [`RowMove::apply`]; for
    /// rows from [`List::set_row_builder`], rows built later read it.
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
        self.apply_move(moved);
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
        let state = self.0.source.ivars();
        state.prepared.clear();
        state.row_drag.set_source(f);
        crate::drag::allow_leaving(&self.0.table);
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
        self.0.source.ivars().row_drag.target.set(
            move |data, gap| accepts(data, *gap),
            move |data, gap| f(data, *gap),
        );
        self.register_for_drops();
    }

    /// The data dragging `rows` would carry ([`List::set_row_drag`]), for tests and
    /// automation. Rows that cannot be selected are left out.
    pub fn row_drag_data(&self, rows: &[usize]) -> Option<DragData> {
        let rows = self.draggable_rows(rows);
        (!rows.is_empty())
            .then(|| self.0.source.ivars().row_drag.data_of(&rows))
            .flatten()
    }

    /// Drops `data` into the gap `to` through the same path as the user's drop
    /// ([`List::on_row_drop`]). `false` if it is refused.
    pub fn drop_data_at(&self, data: &DragData, to: usize) -> bool {
        self.0
            .source
            .ivars()
            .row_drag
            .target
            .deliver(data, &to.min(self.len()))
    }

    /// The rows of `rows` that can be dragged, ascending.
    fn draggable_rows(&self, rows: &[usize]) -> Vec<usize> {
        let mut rows: Vec<usize> = rows
            .iter()
            .copied()
            .filter(|&row| self.0.rows.is_selectable(row))
            .collect();
        rows.sort_unstable();
        rows.dedup();
        rows
    }

    /// Moves the rows the user dropped, and notifies.
    fn drop_rows(&self, rows: &[usize], to: usize) {
        let rows = rows
            .iter()
            .copied()
            .filter(|&row| self.0.rows.is_selectable(row));
        if let Some(moved) = self.apply_move(&RowMove::new(rows, to)) {
            self.0.reorder.emit(moved);
        }
    }

    /// Moves the rows on screen and the selection with them. `None` if nothing moved.
    fn apply_move(&self, moved: &RowMove) -> Option<RowMove> {
        let moved = moved.within(self.len())?;
        let picked = moved.new_indices(&self.selection());
        self.0.rows.move_rows(&moved);
        // 行を組み立てている最中には動かせない。あとで読み直す。
        if self.0.rows.is_building() {
            self.0.rows.source.invalidate();
            self.reload_after_build();
            self.without_notifying(|this| this.apply_selection(&picked));
            return Some(moved);
        }
        self.without_notifying(|this| {
            this.show_move(&moved);
            this.apply_selection(&picked);
            this.0.scroll.invalidate_document_size();
        });
        Some(moved)
    }

    /// Moves the row views the way `moved` says, so AppKit animates them into place.
    /// Very many moved rows reload instead.
    fn show_move(&self, moved: &RowMove) {
        const MOVE_LIMIT: usize = 1000;
        if moved.rows.len() > MOVE_LIMIT {
            self.0.table.reloadData();
            return;
        }
        let table = &self.0.table;
        table.beginUpdates();
        for (from, to) in moved.steps() {
            table.moveRowAtIndex_toIndex(from as NSInteger, to as NSInteger);
        }
        table.endUpdates();
    }

    /// The inner `NSTableView`. Public as a backend-specific escape hatch.
    ///
    /// Settings not in the common API, such as adding columns or sorting, are done from
    /// here.
    pub fn native_table(&self) -> Retained<NSTableView> {
        let table: &NSTableView = &self.0.table;
        table.retain()
    }

    fn normalize(&self, indices: &[usize]) -> Vec<usize> {
        let rows = self.0.rows.clone();
        self.0
            .mode
            .get()
            .normalize_by(indices, |index| rows.is_selectable(index))
    }

    fn apply_selection(&self, indices: &[usize]) {
        // テーブルはまだ前の行のままなので、読み直してから当てる。
        if let Some(pending) = &mut *self.0.pending_selection.borrow_mut() {
            *pending = indices.to_vec();
            return;
        }
        if indices.is_empty() {
            unsafe { self.0.table.deselectAll(None) };
            return;
        }
        let set = NSMutableIndexSet::new();
        for &index in indices {
            set.addIndex(index);
        }
        let set: &NSIndexSet = set.as_ref();
        self.0
            .table
            .selectRowIndexes_byExtendingSelection(set, false);
    }

    /// Operates with notifications from AppKit stopped.
    fn without_notifying(&self, f: impl FnOnce(&Self)) {
        let previous = self.0.silent.replace(true);
        f(self);
        self.0.silent.set(previous);
    }
}
