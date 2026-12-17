//! Tables with column headings (`UITableView` under a row of headings).
//!
//! UIKit's table has one column. So each cell lays out the cells of its row in naui's
//! columns, the headings are a row of buttons above the table, and both sit in a
//! `UIScrollView` that scrolls sideways when the columns need more width than there is.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use naui_core::{
    Align, Result, SelectionMode, SortOrder, TableColumn, TableRow, TextStyle, MIN_COLUMN_WIDTH,
};
use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::NSString;
use objc2_ui_kit::{
    NSDirectionalEdgeInsets, NSTextAlignment, UIButton, UIButtonConfiguration, UIColor,
    UIControlContentHorizontalAlignment, UIControlEvents, UIGestureRecognizerState, UIImage,
    UILabel, UIPanGestureRecognizer, UIScrollView, UIScrollViewContentInsetAdjustmentBehavior,
    UITableView, UITableViewCell, UIView,
};

use crate::button::{configure, configured_button};
use crate::label::preferred_font;
use crate::layout::{self, Arrange, Available, Container, RetainView as _, Size};
use crate::list::{
    claim, line_of, row_text_color, text_line, Activation, CellContent as RowContent, CellOwner,
    RowCell, RowLike, RowModel, Rows, RowsView, SelectionHandler, Slot, MIN_ROW_HEIGHT,
    ROW_PADDING,
};
use crate::trampoline::{ActionTarget, Handler};
use crate::widgets::{impl_widget, Widget};

/// The space on each side of a cell's content.
const CELL_MARGIN: f64 = 8.0;

/// The least width a column without a width of its own gets before the table starts to
/// scroll sideways. Narrower ones could not be read.
const FLEXIBLE_WIDTH: f64 = 100.0;

/// The width of the area at a heading's end that resizes the column.
const RESIZE_AREA: f64 = 20.0;

/// The thickness of the line below the headings.
const LINE: f64 = 1.0;

// ---------------------------------------------------------------------- 行の中身

/// The content of one cell.
///
/// Both text-only rows ([`TableRow`]) and built rows ([`TableCells`]) are
/// normalized into this for display.
enum CellContent {
    Text(String),
    Widget(Box<dyn Widget>),
}

impl Clone for CellContent {
    fn clone(&self) -> Self {
        match self {
            Self::Text(text) => Self::Text(text.clone()),
            Self::Widget(content) => Self::Widget(content.boxed_clone()),
        }
    }
}

/// The contents of one row to put in a table.
///
/// [`TableRow`] is a convenience API for tables that need only strings. To put
/// buttons, check boxes or icons in cells, build the contents with `Grid` / `Stack`
/// and line them up in this type. Rows are returned from
/// [`Table::set_row_builder`].
///
/// ```no_run
/// # use naui_ios::{TableCells, Widget};
/// # fn row(button: &dyn Widget) {
/// let cells = TableCells::new().text("Tokyo").cell(button).selectable(false);
/// cells.on_activate(|| println!("row tapped"));
/// # let _ = cells;
/// # }
/// ```
#[derive(Clone)]
pub struct TableCells {
    cells: Vec<CellContent>,
    selectable: bool,
    /// For text-only rows whose `enabled` is `false`. Dims the text.
    dimmed: bool,
    activation: Activation,
}

impl Default for TableCells {
    fn default() -> Self {
        Self::new()
    }
}

impl TableCells {
    /// Creates a row with no cells.
    pub fn new() -> Self {
        Self {
            cells: Vec::new(),
            selectable: true,
            dimmed: false,
            activation: Activation::default(),
        }
    }

    /// Adds one text cell. Alignment follows the column's setting.
    pub fn text(mut self, text: impl Into<String>) -> Self {
        self.cells.push(CellContent::Text(text.into()));
        self
    }

    /// Adds one widget cell.
    ///
    /// The column's [`TableColumn::align`] is used to decide where in the column the
    /// cell is placed ([`Align::Fill`] stretches it to fill the column).
    pub fn cell(mut self, content: &dyn Widget) -> Self {
        self.cells.push(CellContent::Widget(content.boxed_clone()));
        self
    }

    /// Whether the whole row can be selected (it can by default).
    ///
    /// Set to `false` for rows where only the buttons or check boxes inside are
    /// operated.
    pub fn selectable(mut self, selectable: bool) -> Self {
        self.selectable = selectable;
        self
    }

    pub fn is_selectable(&self) -> bool {
        self.selectable
    }

    /// The number of columns.
    pub fn len(&self) -> usize {
        self.cells.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    /// What to do when a cell or empty space in the row is tapped.
    ///
    /// It is not called when a button, check box or text field is tapped directly, so
    /// the row's action and the inner control's action do not both fire (the same
    /// division as [`crate::ListRow`]).
    pub fn on_activate(&self, f: impl FnMut() + 'static) {
        self.activation.put(Box::new(f));
    }

    /// Creates one from a text-only row. `enabled` becomes "whether it can be
    /// selected" as is.
    fn from_row(row: &TableRow) -> Self {
        Self {
            cells: row.cells.iter().cloned().map(CellContent::Text).collect(),
            selectable: row.enabled,
            dimmed: !row.enabled,
            activation: Activation::default(),
        }
    }
}

impl RowLike for TableCells {
    fn claim(&self, owner: CellOwner) {
        for cell in &self.cells {
            if let CellContent::Widget(content) = cell {
                claim(&content.native_view(), owner);
            }
        }
    }

    fn can_select(&self) -> bool {
        self.selectable
    }

    fn blank() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------------- 列

/// The width of each column in a table `room` wide. Columns without a width share what
/// the others leave.
fn column_widths(columns: &[TableColumn], room: f64) -> Vec<f64> {
    let fixed: f64 = columns.iter().filter_map(|column| column.width).sum();
    let flexible = columns
        .iter()
        .filter(|column| column.width.is_none())
        .count();
    let each = ((room - fixed) / flexible.max(1) as f64).max(FLEXIBLE_WIDTH);
    columns
        .iter()
        .map(|column| column.width.unwrap_or(each).max(0.0))
        .collect()
}

fn text_alignment(align: Align, rtl: bool) -> NSTextAlignment {
    match (align, rtl) {
        (Align::Center, _) => NSTextAlignment::Center,
        // 文字にとっての Fill は、行の始まりへ寄せるのと同じ。
        (Align::Start | Align::Fill, false) | (Align::End, true) => NSTextAlignment::Left,
        (Align::Start | Align::Fill, true) | (Align::End, false) => NSTextAlignment::Right,
    }
}

fn heading_alignment(align: Align) -> UIControlContentHorizontalAlignment {
    match align {
        Align::Center => UIControlContentHorizontalAlignment::Center,
        Align::Start | Align::Fill => UIControlContentHorizontalAlignment::Leading,
        Align::End => UIControlContentHorizontalAlignment::Trailing,
    }
}

/// One column's heading.
struct Heading {
    button: Retained<UIButton>,
    /// The area that resizes the column.
    handle: Retained<UIView>,
    _targets: [Retained<ActionTarget>; 2],
}

// ---------------------------------------------------------------------- 表

struct TableInner {
    native: Retained<Container>,
    scroll: Retained<UIScrollView>,
    /// The line below the headings.
    line: Retained<UIView>,
    view: RowsView,
    rows: Rows<TableCells>,
    /// The columns, with the widths the user dragged them to.
    columns: Rc<RefCell<Vec<TableColumn>>>,
    /// The widths on screen. Shared with the cells.
    widths: Rc<RefCell<Vec<f64>>>,
    headings: RefCell<Vec<Heading>>,
    row_height: Cell<Option<f64>>,
    mode: Cell<SelectionMode>,
    selection: RefCell<Vec<usize>>,
    sort: Cell<Option<(usize, SortOrder)>>,
    /// The width of the column being resized when the drag began.
    dragged_from: Cell<f64>,
    on_select: SelectionHandler,
    on_sort: Handler<dyn FnMut(usize, SortOrder)>,
}

/// A table with column headings (`UITableView`).
///
/// With its height left to the content it is as tall as all its rows together; with a
/// height that does not fit them, the rows scroll under the headings. When the columns
/// need more width than there is, as on an iPhone, the table scrolls sideways.
///
/// A tap selects a row. With multiple selection each tap adds the row to the selection
/// or takes it out, as there are no modifier keys on a touch screen.
#[derive(Clone)]
pub struct Table(Rc<TableInner>);
impl_widget!(Table);

impl TableInner {
    fn row_height(&self) -> f64 {
        self.row_height
            .get()
            .unwrap_or_else(|| (line_of(TextStyle::Body) + ROW_PADDING * 2.0).max(MIN_ROW_HEIGHT))
    }

    /// The height of the headings, the line below them included. 0 without columns.
    fn heading_height(&self) -> f64 {
        let height = self
            .headings
            .borrow()
            .iter()
            .map(|heading| layout::measure(&heading.button, Available::FREE).1)
            .fold(0.0, f64::max);
        if height > 0.0 {
            height + LINE
        } else {
            0.0
        }
    }

    /// Follows the drag of a heading's end.
    fn resized(&self, index: usize, gesture: &UIPanGestureRecognizer) {
        if gesture.state() == UIGestureRecognizerState::Began {
            let width = self.widths.borrow().get(index).copied();
            self.dragged_from.set(width.unwrap_or(MIN_COLUMN_WIDTH));
        }
        let moved = gesture.translationInView(Some(&self.native)).x;
        let moved = if layout::is_rtl(&self.native) {
            -moved
        } else {
            moved
        };
        // 動かした列は、その幅を指定したのと同じに扱う。はみ出せば横へ送れる。
        if let Some(column) = self.columns.borrow_mut().get_mut(index) {
            column.width = Some((self.dragged_from.get() + moved).max(MIN_COLUMN_WIDTH));
        }
        self.native.setNeedsLayout();
    }

    /// Shows which column the rows are sorted by.
    fn show_sort(&self) {
        let sort = self.sort.get();
        for (index, heading) in self.headings.borrow().iter().enumerate() {
            let symbol = sort
                .filter(|(column, _)| *column == index)
                .map(|(_, order)| {
                    if order.is_ascending() {
                        "chevron.up"
                    } else {
                        "chevron.down"
                    }
                });
            configure(&heading.button, |configuration| {
                let image =
                    symbol.and_then(|name| UIImage::systemImageNamed(&NSString::from_str(name)));
                configuration.setImage(image.as_deref());
            });
        }
    }

    /// The user pressed a heading: the other direction if the rows are sorted by it
    /// already.
    fn heading_pressed(&self, column: usize) {
        let order = match self.sort.get() {
            Some((current, order)) if current == column => order.reversed(),
            _ => SortOrder::Ascending,
        };
        self.sort.set(Some((column, order)));
        self.show_sort();
        self.on_sort.with(|f| f(column, order));
    }

    fn activation(&self, index: usize) -> Option<Activation> {
        self.rows.read(index, |row| row.activation.clone())
    }
}

impl Arrange for TableInner {
    fn measure(&self, available: Available) -> Size {
        let columns = self.columns.borrow();
        let width = if available.width.is_finite() {
            available.width
        } else {
            column_widths(&columns, 0.0).iter().sum()
        };
        let height = self.heading_height() + self.row_height() * self.rows.len() as f64;
        (width, height)
    }

    fn arrange(&self, _host: &UIView, (width, height): Size) {
        let rtl = layout::is_rtl(&self.native);
        let rect = |x: f64, y: f64, w: f64, h: f64| {
            CGRect::new(CGPoint::new(x, y), CGSize::new(w.max(0.0), h.max(0.0)))
        };
        let widths = column_widths(&self.columns.borrow(), width);
        let total = widths.iter().sum::<f64>().max(width);
        self.scroll.setFrame(rect(0.0, 0.0, width, height));
        let before = self.scroll.contentSize();
        self.scroll.setContentSize(CGSize::new(total, height));
        // 右から並ぶ言語では、右端から見せ始める。
        if rtl && before.width != total {
            self.scroll
                .setContentOffset(CGPoint::new(total - width, 0.0));
        }
        let top = self.heading_height();
        let place = |view: &UIView, frame: CGRect| {
            let mut frame = frame;
            if rtl {
                frame.origin.x = total - frame.origin.x - frame.size.width;
            }
            if view.frame() != frame {
                view.setFrame(frame);
            }
        };
        let mut x = 0.0;
        for (heading, width) in self.headings.borrow().iter().zip(&widths) {
            place(&heading.button, rect(x, 0.0, *width, top - LINE));
            x += width;
            place(
                &heading.handle,
                rect(x - RESIZE_AREA, 0.0, RESIZE_AREA, top - LINE),
            );
        }
        place(&self.line, rect(0.0, top - LINE, total, LINE));
        let row_height = self.row_height();
        let table = &self.view.table;
        if (table.rowHeight() - row_height).abs() > 0.01 {
            table.setRowHeight(row_height);
        }
        place(table, rect(0.0, top, total, height - top));
        if self.widths.replace(widths.clone()) != widths {
            for cell in table.visibleCells().iter() {
                cell.setNeedsLayout();
            }
        }
    }
}

/// One cell of a row on screen.
enum Shown {
    Text(Retained<UILabel>, Align),
    Widget(Slot),
}

impl RowModel for TableInner {
    fn count(&self) -> usize {
        self.rows.len()
    }

    fn cell(&self, index: usize) -> Option<Retained<UITableViewCell>> {
        let (stamp, row) = self.rows.row(index)?;
        let mtm = self.view.mtm;
        let font = preferred_font(TextStyle::Body);
        let color = row_text_color(!row.dimmed);
        // 列が足りない行の残りは空のまま。多い分は出さない。
        let shown: Vec<Shown> = self
            .columns
            .borrow()
            .iter()
            .zip(&row.cells)
            .map(|(column, cell)| match cell {
                CellContent::Text(text) => {
                    Shown::Text(text_line(mtm, text, &font, &color), column.align)
                }
                CellContent::Widget(content) => {
                    Shown::Widget(Slot::new(mtm, &**content, column.align, self.rows.owner))
                }
            })
            .collect();
        let widths = self.widths.clone();
        let content = RowContent {
            views: shown
                .iter()
                .map(|cell| match cell {
                    Shown::Text(label, _) => label.retain_view(),
                    Shown::Widget(slot) => slot.view(),
                })
                .collect(),
            place: Box::new(move |host, (_, height)| {
                let rtl = layout::is_rtl(host);
                let mut x = 0.0;
                for (cell, width) in shown.iter().zip(widths.borrow().iter()) {
                    let rect = CGRect::new(
                        CGPoint::new(x + CELL_MARGIN, 0.0),
                        CGSize::new((width - CELL_MARGIN * 2.0).max(0.0), height),
                    );
                    x += width;
                    match cell {
                        Shown::Text(label, align) => {
                            label.setTextAlignment(text_alignment(*align, rtl));
                            layout::place(host, label, rect);
                        }
                        Shown::Widget(slot) => layout::place(host, &slot.view(), rect),
                    }
                }
            }),
            height: None,
        };
        Some(RowCell::create(
            mtm,
            self.rows.owner,
            stamp,
            row.selectable || row.activation.is_set(),
            content,
        ))
    }

    fn ended(&self, cell: &UITableViewCell) {
        self.rows.forget(cell);
    }

    fn can_select(&self, index: usize) -> bool {
        self.rows.is_selectable(index)
    }

    fn tapped(&self, index: usize) {
        if let Some(activation) = self.activation(index) {
            activation.fire();
        }
    }

    fn selected(&self, index: usize) {
        // 選択の通知の中で行が差し替えられても、押された行のほうを呼ぶ。
        let activation = self.activation(index);
        let picked = self.view.selection();
        if self.selection.replace(picked.clone()) != picked {
            self.on_select.with(|f| f(&picked));
        }
        if let Some(activation) = activation {
            activation.fire();
        }
    }
}

impl Table {
    pub(crate) fn new(mtm: MainThreadMarker) -> Self {
        let view = RowsView::new(mtm);
        let scroll = UIScrollView::new(mtm);
        scroll.setContentInsetAdjustmentBehavior(UIScrollViewContentInsetAdjustmentBehavior::Never);
        scroll.setAlwaysBounceVertical(false);
        scroll.setDirectionalLockEnabled(true);
        let line = UIView::new(mtm);
        line.setBackgroundColor(Some(&UIColor::separatorColor()));
        line.setUserInteractionEnabled(false);
        // 余白はセルの中で列ごとに取る。行の区切りは端から端まで引く。
        view.table.setSeparatorInset(objc2_ui_kit::UIEdgeInsets {
            top: 0.0,
            left: 0.0,
            bottom: 0.0,
            right: 0.0,
        });
        let inner = Rc::new(TableInner {
            native: Container::new(mtm),
            scroll,
            line,
            view,
            rows: Rows::default(),
            columns: Rc::default(),
            widths: Rc::default(),
            headings: RefCell::new(Vec::new()),
            row_height: Cell::new(None),
            mode: Cell::new(SelectionMode::Single),
            selection: RefCell::new(Vec::new()),
            sort: Cell::new(None),
            dragged_from: Cell::new(0.0),
            on_select: SelectionHandler::default(),
            on_sort: Handler::default(),
        });
        inner
            .native
            .set_arrange(Rc::downgrade(&inner) as Weak<dyn Arrange>);
        inner.native.addSubview(&inner.scroll);
        inner.scroll.addSubview(&inner.view.table);
        inner.scroll.addSubview(&inner.line);
        inner
            .view
            .set_model(Rc::downgrade(&inner) as Weak<dyn RowModel>);
        Self(inner)
    }

    /// Rebuilds the columns. Rows and selection stay; only the cells are rearranged.
    ///
    /// Widths the user dragged a heading's end to are dropped, and each column starts
    /// again from [`TableColumn::width`].
    pub fn set_columns(&self, columns: &[TableColumn]) {
        *self.0.columns.borrow_mut() = columns.to_vec();
        let headings: Vec<Heading> = columns
            .iter()
            .enumerate()
            .map(|(index, column)| self.make_heading(index, column))
            .collect();
        let previous = self.0.headings.replace(headings);
        for heading in previous {
            heading.button.removeFromSuperview();
            heading.handle.removeFromSuperview();
        }
        for heading in self.0.headings.borrow().iter() {
            self.0.scroll.addSubview(&heading.button);
        }
        // つまむところは、隣の見出しより手前に置く。
        for heading in self.0.headings.borrow().iter() {
            self.0.scroll.addSubview(&heading.handle);
        }
        // 並べ替えの指定は、その列がまだあって押せるなら残す。
        self.set_sort(self.0.sort.get());
        self.reload();
    }

    fn make_heading(&self, index: usize, column: &TableColumn) -> Heading {
        let mtm = self.0.view.mtm;
        let configuration = UIButtonConfiguration::plainButtonConfiguration(mtm);
        let title = NSString::from_str(&column.title);
        configuration.setTitle(Some(&title));
        configuration.setImagePlacement(objc2_ui_kit::NSDirectionalRectEdge::Trailing);
        configuration.setImagePadding(4.0);
        configuration.setButtonSize(objc2_ui_kit::UIButtonConfigurationSize::Small);
        configuration.setBaseForegroundColor(Some(&UIColor::secondaryLabelColor()));
        configuration.setTitleLineBreakMode(objc2_ui_kit::NSLineBreakMode::ByTruncatingTail);
        configuration.setContentInsets(NSDirectionalEdgeInsets {
            top: 8.0,
            leading: CELL_MARGIN,
            bottom: 8.0,
            trailing: CELL_MARGIN,
        });
        let button = configured_button(mtm, &configuration);
        button.setContentHorizontalAlignment(heading_alignment(column.align));
        button.setUserInteractionEnabled(column.sortable);
        let weak = Rc::downgrade(&self.0);
        let pressed =
            ActionTarget::on_control(&button, UIControlEvents::TouchUpInside, move || {
                if let Some(inner) = weak.upgrade() {
                    inner.heading_pressed(index);
                }
            });

        let handle = UIView::new(mtm);
        // SAFETY: ターゲットとアクションは下で足す。
        let gesture = unsafe {
            UIPanGestureRecognizer::initWithTarget_action(
                UIPanGestureRecognizer::alloc(mtm),
                None,
                None,
            )
        };
        let weak = Rc::downgrade(&self.0);
        let dragged = ActionTarget::new(mtm, {
            let gesture = objc2::rc::Weak::from_retained(&gesture);
            move || {
                if let (Some(inner), Some(gesture)) = (weak.upgrade(), gesture.load()) {
                    inner.resized(index, &gesture);
                }
            }
        });
        dragged.watch(&gesture);
        handle.addGestureRecognizer(&gesture);
        Heading {
            button,
            handle,
            _targets: [pressed, dragged],
        }
    }

    /// The number of columns.
    pub fn column_count(&self) -> usize {
        self.0.columns.borrow().len()
    }

    /// Rebuilds the rows. Indices change meaning, so the selection is cleared.
    ///
    /// However many rows there are, cells are built only for those on screen
    /// (`UITableView` asks only for the rows it needs), so it is fine to pass all rows
    /// as is.
    pub fn set_rows(&self, rows: &[TableRow]) {
        self.0
            .rows
            .set_rows(rows.iter().map(TableCells::from_row).collect());
        self.reload_anew();
    }

    /// Passes rows whose cells can hold widgets, in a form that **builds each row when
    /// it becomes visible**.
    ///
    /// `count` is the number of rows, and `build` receives an index from 0 to
    /// `count - 1` and returns that row's contents ([`TableCells`]). It is called only
    /// for the rows on screen, so opening stays fast even with hundreds of thousands of
    /// rows. That needs a height for the table: with its height left to its content,
    /// all rows are on screen at once inside whatever scrolls around it.
    ///
    /// The widgets in a row may be recreated every time it is built. Keep per-row state
    /// in the app's data and build from it inside `build`.
    ///
    /// A widget `build` returns is taken out of its current parent the first time its
    /// row is built after this call or [`Table::refresh`]. If the app then moves it
    /// elsewhere, the cell is left empty when UIKit shows it again, rather than taking
    /// the widget back.
    ///
    /// ```no_run
    /// # use naui_ios::{Table, TableCells};
    /// # fn fill(table: &Table, cities: Vec<String>) {
    /// table.set_row_builder(cities.len(), move |index| {
    ///     Ok(TableCells::new().text(&cities[index]).text("13,960,000"))
    /// });
    /// # }
    /// ```
    pub fn set_row_builder(
        &self,
        count: usize,
        build: impl FnMut(usize) -> Result<TableCells> + 'static,
    ) {
        self.0.rows.set_builder(count, build);
        self.reload_anew();
    }

    /// Passes a function that answers whether a row can be selected **without building
    /// the row**.
    ///
    /// For rows built with [`Table::set_row_builder`], naui does not know whether rows
    /// not yet built can be selected. With this function, [`Table::set_selection`] can
    /// keep its promise of "removing rows that cannot be selected" even for rows off
    /// screen. Without it, rows follow the [`TableCells::selectable`] they were last
    /// built with, and rows not yet built are treated as selectable.
    ///
    /// Its answers must match the [`TableCells::selectable`] returned by `build`.
    ///
    /// ```no_run
    /// # use naui_ios::{Table, TableCells};
    /// # fn fill(table: &Table, done: std::rc::Rc<Vec<bool>>) {
    /// let rows = done.clone();
    /// table.set_row_selectable(move |index| !rows[index]);
    /// # }
    /// ```
    pub fn set_row_selectable(&self, selectable: impl Fn(usize) -> bool + 'static) {
        self.0.rows.source.set_selectable(selectable);
    }

    /// Rebuilds the visible rows. The row count and selection stay.
    ///
    /// Use it when what the function passed to [`Table::set_row_builder`] returns has
    /// changed. Widgets it returns are taken from wherever they are now, as when the
    /// function was first passed.
    pub fn refresh(&self) {
        self.0.rows.hand_over_again();
        self.0.rows.forget_built();
        self.0.rows.source.forget_selectable();
        if self.0.rows.is_building() {
            // いま組み立てている行も古い。
            self.0.rows.source.invalidate();
        }
        self.reload();
    }

    /// Sets the row height in logical pixels. Passing 0 or less uses the default (a
    /// height that fits the text and a finger, 44 points or more).
    ///
    /// Every row gets the same height. Increase it when buttons or images in cells do
    /// not fit the default.
    pub fn set_row_height(&self, height: f64) {
        self.0.row_height.set((height > 0.0).then_some(height));
        self.0.view.table.setRowHeight(self.0.row_height());
        layout::invalidate(&self.0.native);
    }

    /// The row height (logical pixels).
    pub fn row_height(&self) -> f64 {
        self.0.row_height()
    }

    /// Shows new rows, with nothing selected.
    fn reload_anew(&self) {
        self.0.selection.borrow_mut().clear();
        self.reload();
    }

    fn reload(&self) {
        let weak = Rc::downgrade(&self.0);
        let selection = self.selection();
        self.0
            .view
            .reload(&selection, self.0.rows.is_building(), move || {
                if let Some(inner) = weak.upgrade() {
                    if inner.view.is_stale() {
                        Table(inner).reload();
                    }
                }
            });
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
        self.apply_selection(Vec::new());
        self.0.mode.set(mode);
        self.0
            .view
            .table
            .setAllowsMultipleSelection(mode.is_multiple());
    }

    pub fn selection_mode(&self) -> SelectionMode {
        self.0.mode.get()
    }

    /// The topmost of the selected rows.
    pub fn selected(&self) -> Option<usize> {
        self.0.selection.borrow().first().copied()
    }

    /// The selected rows (ascending). Zero or one for single selection.
    pub fn selection(&self) -> Vec<usize> {
        self.0.selection.borrow().clone()
    }

    /// Scrolls until row `index` is visible. The selection does not change.
    ///
    /// If it is already visible nothing moves; otherwise it is aligned to the nearer
    /// edge (the top if it is above, the bottom if it is below). Does nothing if out of
    /// range.
    pub fn scroll_to_row(&self, index: usize) {
        if index < self.len() && !self.0.rows.is_building() {
            // 表の枠は、外側の並べ直しで決まる。
            if self.0.native.window().is_some() {
                self.0.native.layoutIfNeeded();
            }
            self.0.view.scroll_to(index);
        }
    }

    /// Selects exactly one row without notifying.
    pub fn set_selected(&self, index: usize) {
        self.set_selection(&[index]);
    }

    /// Replaces the selection without notifying.
    ///
    /// Out-of-range rows, unselectable rows and duplicates are removed, and with single
    /// selection only the first remains ([`SelectionMode::normalize_by`]).
    pub fn set_selection(&self, indices: &[usize]) {
        let rows = &self.0.rows;
        let picked = self
            .0
            .mode
            .get()
            .normalize_by(indices, |index| rows.is_selectable(index));
        self.apply_selection(picked);
    }

    fn apply_selection(&self, picked: Vec<usize>) {
        self.0.view.show_selection(&picked);
        *self.0.selection.borrow_mut() = picked;
    }

    /// Clears the whole selection without notifying.
    pub fn clear_selection(&self) {
        self.apply_selection(Vec::new());
    }

    /// Selects one row through the same path as a user's selection (notifies).
    pub fn select(&self, index: usize) {
        self.select_many(&[index]);
    }

    /// Replaces the selection through the same path as a user's selection (notifies).
    pub fn select_many(&self, indices: &[usize]) {
        self.set_selection(indices);
        let picked = self.selection();
        self.0.on_select.with(|f| f(&picked));
    }

    /// Called with the selected rows (ascending) when the selection changes.
    ///
    /// With multiple selection it may be called with none.
    pub fn on_select(&self, f: impl FnMut(&[usize]) + 'static) {
        self.0.on_select.put(Box::new(f));
    }

    /// Called with the tapped column and direction when a heading is tapped and the
    /// sort setting changes.
    ///
    /// Only columns with [`TableColumn::sortable`] set can be tapped. **Sorting the
    /// rows is the app's job**: when notified, pass the sorted rows again with
    /// [`Table::set_rows`] (`set_rows` clears the selection, so reselect if needed).
    pub fn on_sort(&self, f: impl FnMut(usize, SortOrder) + 'static) {
        self.0.on_sort.put(Box::new(f));
    }

    /// The current sort setting (column and direction). `None` if no heading has been
    /// tapped.
    pub fn sort(&self) -> Option<(usize, SortOrder)> {
        self.0.sort.get()
    }

    /// Replaces the sort setting without notifying. Only the heading's indicator
    /// changes.
    ///
    /// Pointing at a column that cannot be sorted, or one out of range, clears the
    /// setting.
    pub fn set_sort(&self, sort: Option<(usize, SortOrder)>) {
        let sort = sort.filter(|&(column, _)| {
            self.0
                .columns
                .borrow()
                .get(column)
                .is_some_and(|spec| spec.sortable)
        });
        self.0.sort.set(sort);
        self.0.show_sort();
    }

    /// The table of rows. Public as a backend-specific escape hatch.
    pub fn native_table(&self) -> Retained<UITableView> {
        self.0.view.table.clone()
    }

    /// The button of a column's heading. `None` if out of range. Public as a
    /// backend-specific escape hatch.
    pub fn native_heading(&self, column: usize) -> Option<Retained<UIButton>> {
        self.0
            .headings
            .borrow()
            .get(column)
            .map(|heading| heading.button.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_without_a_width_share_the_rest() {
        let columns = [
            TableColumn::new("a").width(120.0),
            TableColumn::new("b"),
            TableColumn::new("c"),
        ];
        assert_eq!(column_widths(&columns, 520.0), [120.0, 200.0, 200.0]);
        // 読める幅を割るくらいなら、横へはみ出す。
        assert_eq!(column_widths(&columns, 200.0), [120.0, 100.0, 100.0]);
    }
}
