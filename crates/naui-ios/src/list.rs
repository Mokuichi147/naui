//! Lists (`UITableView`), and what the other row widgets ([`crate::Table`],
//! [`crate::Tree`]) share with them.
//!
//! `UITableView` asks only for the rows on screen, so that is all that gets built. Each
//! cell is a [`RowCell`]: it measures its row with naui's layout, and UIKit takes the
//! height from it (a self-sizing cell). What an app's widget in a row wants can change
//! at any time; `layout::invalidate` reaches the cell on its way up, and UIKit measures
//! the cell again.
//!
//! The selection naui answers with is kept here, not read back from the table, because
//! `reloadData` drops the table's.
//!
//! # Widgets in cells
//!
//! Most containers put a child in place as soon as they are given it, and afterwards
//! leave it alone if it has moved to another parent. A table instead makes a new cell
//! every time it shows a row, and puts the widget in it then. So it works the other way
//! round:
//!
//! - Handing a widget to the table takes it out of wherever it is and marks the table
//!   as its last taker ([`claim`]). That is when the app put it there, so a later move
//!   by the app wins over it.
//! - A new cell takes the widget only if it is in a cell this table made earlier, or in
//!   no parent with this table as its last taker ([`CellOwner::may_take`]). Otherwise
//!   the widget was moved since, and the cell stays empty.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};

use naui_core::{
    finish_active_drag, Align, DragData, Length, ListItem, Point, Result, RowDragging,
    RowDropAction, RowMove, RowSource, SelectionMode, Sizing, TextStyle,
};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject};
use objc2::{
    define_class, ffi, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly, Message as _,
};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{NSArray, NSIndexPath, NSInteger, NSNumber, NSObject, NSString};
use objc2_ui_kit::{
    NSIndexPathUIKitAdditions as _, UIColor, UIContentSizeCategoryAdjusting,
    UIContextMenuConfiguration, UIDragDropSession as _, UIDragItem, UIDragSession, UIDropOperation,
    UIDropSession, UIFont, UILabel, UILayoutPriority, UIResponder, UIScrollViewDelegate,
    UITableView, UITableViewAutomaticDimension, UITableViewCell, UITableViewCellSelectionStyle,
    UITableViewCellStyle, UITableViewDataSource, UITableViewDelegate, UITableViewDragDelegate,
    UITableViewDropCoordinator, UITableViewDropDelegate, UITableViewDropIntent,
    UITableViewDropProposal, UITableViewScrollPosition, UITableViewStyle, UITapGestureRecognizer,
    UIView,
};

use crate::label::preferred_font;
use crate::layout::{self, Arrange, Available, Container, RetainView as _, Size};
use crate::trampoline::{ActionTarget, EventHandler, Handler, ValueHandler};
use crate::widgets::{impl_widget, Widget};

/// The space above and below the content of a row.
pub(crate) const ROW_PADDING: f64 = 4.0;

/// The space before and after the content of a row: the system's margin for rows.
pub(crate) const ROW_MARGIN: f64 = 16.0;

/// The gap between a row's text and its secondary text.
const DETAIL_SPACING: f64 = 1.0;

/// The least height of a row whose height is not specified: what a finger needs.
pub(crate) const MIN_ROW_HEIGHT: f64 = 44.0;

/// The room rows are measured in before the widget has a width.
const UNKNOWN_WIDTH: f64 = 320.0;

/// How far down rows are measured one by one for the height of the whole; the rest is
/// taken to be like them, so that asking does not build every row.
const MEASURED_HEIGHT: f64 = 2000.0;

/// The handler notified with the selected rows.
pub(crate) type SelectionHandler = Handler<dyn FnMut(&[usize])>;

/// A row's closure, shared by the clones of the row.
pub(crate) type Activation = Rc<EventHandler>;

// ------------------------------------------------------------------ 引き取りの印

/// Which table made a cell.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct CellOwner(u64);

thread_local! {
    static NEXT_OWNER: Cell<u64> = const { Cell::new(1) };
}

impl Default for CellOwner {
    /// A mark no other table has.
    fn default() -> Self {
        Self(NEXT_OWNER.with(|next| next.replace(next.get() + 1)))
    }
}

impl CellOwner {
    /// Whether a new cell of this table may put `view` in itself.
    pub(crate) fn may_take(self, view: &UIView) -> bool {
        let Some(parent) = view.superview() else {
            return last_taker(view).is_none_or(|taker| taker == self.0);
        };
        // ウィジェットは「枠 → contentView → セル」の中に入る。
        parent
            .superview()
            .and_then(|content| content.superview())
            .and_then(|cell| cell.downcast::<RowCell>().ok())
            .is_some_and(|cell| cell.ivars().owner == self)
    }
}

/// The key of the associated object that records the last taker of a view.
static LAST_TAKER_KEY: u8 = 0;

fn last_taker(view: &UIView) -> Option<u64> {
    let key = std::ptr::addr_of!(LAST_TAKER_KEY).cast();
    // SAFETY: この鍵で付けるのは `claim` だけで、付けるのは必ず NSNumber。
    let number = unsafe {
        ffi::objc_getAssociatedObject((view as *const UIView).cast::<AnyObject>(), key)
            .cast::<NSNumber>()
            .as_ref()
    }?;
    Some(number.as_u64())
}

/// Takes a widget handed to `owner` out of its current parent and marks `owner` as its
/// last taker.
pub(crate) fn claim(view: &UIView, owner: CellOwner) {
    let number = NSNumber::new_u64(owner.0);
    // SAFETY: 関連オブジェクトが強く持ち、ビューの解放のときに手放す。
    unsafe {
        ffi::objc_setAssociatedObject(
            (view as *const UIView).cast_mut().cast::<AnyObject>(),
            std::ptr::addr_of!(LAST_TAKER_KEY).cast(),
            Retained::as_ptr(&number).cast_mut().cast(),
            ffi::OBJC_ASSOCIATION_RETAIN_NONATOMIC,
        );
    }
    if let Some(parent) = view.superview() {
        view.removeFromSuperview();
        layout::invalidate(&parent);
    }
}

// ------------------------------------------------------------------ セルの中身

struct SlotInner {
    native: Retained<Container>,
    child: Box<dyn Widget>,
    align: Align,
}

/// An app's widget inside a cell: aligned across, centered down.
#[derive(Clone)]
pub(crate) struct Slot(Rc<SlotInner>);

impl Slot {
    /// Puts the widget in, or leaves the slot empty if the app moved it elsewhere.
    pub(crate) fn new(
        mtm: MainThreadMarker,
        child: &dyn Widget,
        align: Align,
        owner: CellOwner,
    ) -> Self {
        let inner = Rc::new(SlotInner {
            native: Container::new(mtm),
            child: child.boxed_clone(),
            align,
        });
        inner
            .native
            .set_arrange(Rc::downgrade(&inner) as Weak<dyn Arrange>);
        let view = child.native_view();
        if owner.may_take(&view) {
            inner.native.addSubview(&view);
        }
        Self(inner)
    }

    pub(crate) fn view(&self) -> Retained<UIView> {
        self.0.native.retain_view()
    }
}

impl SlotInner {
    fn child(&self) -> Option<Retained<UIView>> {
        Some(self.child.native_view())
            .filter(|view| layout::is_placed_in(view, &self.native) && layout::takes_space(view))
    }
}

/// A length within the limits of a size specification.
fn within(length: f64, minimum: Option<f64>, maximum: Option<f64>) -> f64 {
    let length = maximum.map_or(length, |maximum| length.min(maximum));
    minimum.map_or(length, |minimum| length.max(minimum))
}

impl SlotInner {
    /// The width of the child in a slot this wide.
    fn width(&self, view: &UIView, sizing: Sizing, room: f64) -> f64 {
        match sizing.width {
            Length::Fixed(width) => width,
            Length::Auto if self.align != Align::Fill => {
                layout::measure(view, Available::at_most(room)).0
            }
            _ => within(room, sizing.min_width, sizing.max_width),
        }
    }
}

impl Arrange for SlotInner {
    fn measure(&self, available: Available) -> Size {
        let Some(view) = self.child() else {
            return (0.0, 0.0);
        };
        if !available.exact_width {
            return layout::measure(&view, available);
        }
        let width = self.width(&view, layout::sizing_of(&view), available.width);
        let height = layout::measure(&view, Available::exactly(width)).1;
        (width, height)
    }

    fn arrange(&self, host: &UIView, (width, height): Size) {
        let Some(view) = self.child() else {
            return;
        };
        let sizing = layout::sizing_of(&view);
        let w = self.width(&view, sizing, width);
        let h = match sizing.height {
            Length::Fill => within(height, sizing.min_height, sizing.max_height),
            Length::Fixed(height) => height,
            Length::Auto => layout::measure(&view, Available::exactly(w)).1.min(height),
        };
        let x = match self.align {
            Align::Start | Align::Fill => 0.0,
            Align::Center => (width - w) / 2.0,
            Align::End => width - w,
        };
        let origin = CGPoint::new(x, ((height - h) / 2.0).max(0.0));
        layout::place(host, &view, CGRect::new(origin, CGSize::new(w, h)));
    }
}

/// The lines of a row that is only text.
pub(crate) struct TextLines {
    views: Vec<Retained<UILabel>>,
}

/// A label of one line for a cell.
pub(crate) fn text_line(
    mtm: MainThreadMarker,
    text: &str,
    font: &UIFont,
    color: &UIColor,
) -> Retained<UILabel> {
    let label = UILabel::new(mtm);
    label.setText(Some(&NSString::from_str(text)));
    label.setNumberOfLines(1);
    label.setUserInteractionEnabled(false);
    UIContentSizeCategoryAdjusting::setAdjustsFontForContentSizeCategory(&*label, true);
    // SAFETY: フォントも色も nil ではない。
    unsafe {
        label.setFont(Some(font));
        label.setTextColor(Some(color));
    }
    label
}

/// The color of text in a row, dimmed when the row cannot be chosen.
pub(crate) fn row_text_color(enabled: bool) -> Retained<UIColor> {
    if enabled {
        UIColor::labelColor()
    } else {
        UIColor::tertiaryLabelColor()
    }
}

fn body_font() -> Retained<UIFont> {
    preferred_font(TextStyle::Body)
}

fn detail_font() -> Retained<UIFont> {
    preferred_font(TextStyle::Caption)
}

impl TextLines {
    pub(crate) fn new(
        mtm: MainThreadMarker,
        label: &str,
        detail: Option<&str>,
        enabled: bool,
    ) -> Self {
        let mut views = vec![text_line(
            mtm,
            label,
            &body_font(),
            &row_text_color(enabled),
        )];
        if let Some(detail) = detail {
            let color = if enabled {
                UIColor::secondaryLabelColor()
            } else {
                UIColor::tertiaryLabelColor()
            };
            views.push(text_line(mtm, detail, &detail_font(), &color));
        }
        Self { views }
    }

    pub(crate) fn views(&self) -> impl Iterator<Item = &UIView> {
        self.views.iter().map(|label| -> &UIView { label })
    }

    /// Places the lines in the middle of `rect`.
    pub(crate) fn place(&self, host: &UIView, rect: CGRect) {
        let rtl = layout::is_rtl(host);
        let heights: Vec<f64> = self.views.iter().map(|view| line_height(view)).collect();
        let total = heights.iter().sum::<f64>() + DETAIL_SPACING * (heights.len() - 1) as f64;
        let mut y = rect.origin.y + ((rect.size.height - total) / 2.0).max(0.0);
        for (view, height) in self.views.iter().zip(heights) {
            view.setTextAlignment(if rtl {
                objc2_ui_kit::NSTextAlignment::Right
            } else {
                objc2_ui_kit::NSTextAlignment::Left
            });
            let origin = CGPoint::new(rect.origin.x, y);
            layout::place(
                host,
                view,
                CGRect::new(origin, CGSize::new(rect.size.width, height)),
            );
            y += height + DETAIL_SPACING;
        }
    }
}

fn line_height(label: &UILabel) -> f64 {
    label
        .sizeThatFits(CGSize::new(f64::from(f32::MAX), f64::from(f32::MAX)))
        .height
        .ceil()
}

/// The height of a line of text at the size the user chose.
pub(crate) fn line_of(style: TextStyle) -> f64 {
    // SAFETY: 生きているフォントの寸法を読むだけ。
    unsafe { preferred_font(style).lineHeight() }.ceil()
}

/// The height of a row that is only text. It does not wrap, so the text and the width
/// do not matter.
pub(crate) fn text_height(has_detail: bool) -> f64 {
    let mut height = line_of(TextStyle::Body);
    if has_detail {
        height += DETAIL_SPACING + line_of(TextStyle::Caption);
    }
    height + ROW_PADDING * 2.0
}

// ---------------------------------------------------------------------- セル

type PlaceFn = Box<dyn Fn(&UIView, Size)>;
type HeightFn = Box<dyn Fn(f64) -> f64>;

/// What a cell shows and how tall it is.
pub(crate) struct CellContent {
    pub(crate) views: Vec<Retained<UIView>>,
    /// Places the views in the cell's content view.
    pub(crate) place: PlaceFn,
    /// The height the row wants at a width. `None` leaves it to the table.
    pub(crate) height: Option<HeightFn>,
}

pub(crate) struct CellState {
    owner: CellOwner,
    /// Which building of the row it shows ([`Rows::forget`]).
    stamp: u64,
    content: CellContent,
}

define_class!(
    /// A cell laid out by naui.
    #[unsafe(super(UITableViewCell, UIView, UIResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "NauiRowCell"]
    #[ivars = CellState]
    pub(crate) struct RowCell;

    unsafe impl NSObjectProtocol for RowCell {}

    impl RowCell {
        #[unsafe(method(layoutSubviews))]
        fn layout_subviews(&self) {
            let _: () = unsafe { msg_send![super(self), layoutSubviews] };
            let host = self.contentView();
            let size = host.bounds().size;
            (self.ivars().content.place)(&host, (size.width, size.height));
        }

        #[unsafe(method(systemLayoutSizeFittingSize:withHorizontalFittingPriority:verticalFittingPriority:))]
        fn fitting_size(
            &self,
            target: CGSize,
            horizontal: UILayoutPriority,
            vertical: UILayoutPriority,
        ) -> CGSize {
            match &self.ivars().content.height {
                Some(height) => CGSize::new(target.width, height(target.width)),
                None => unsafe {
                    msg_send![
                        super(self),
                        systemLayoutSizeFittingSize: target,
                        withHorizontalFittingPriority: horizontal,
                        verticalFittingPriority: vertical
                    ]
                },
            }
        }
    }
);

impl RowCell {
    pub(crate) fn create(
        mtm: MainThreadMarker,
        owner: CellOwner,
        stamp: u64,
        highlights: bool,
        content: CellContent,
    ) -> Retained<UITableViewCell> {
        let this = Self::alloc(mtm).set_ivars(CellState {
            owner,
            stamp,
            content,
        });
        let reuse: Option<&NSString> = None;
        let this: Retained<Self> = unsafe {
            msg_send![
                super(this),
                initWithStyle: UITableViewCellStyle::Default,
                reuseIdentifier: reuse
            ]
        };
        if !highlights {
            this.setSelectionStyle(UITableViewCellSelectionStyle::None);
        }
        let host = this.contentView();
        for view in &this.ivars().content.views {
            host.addSubview(view);
        }
        Retained::into_super(this)
    }

    /// Which building of its row the cell shows. 0 for a row that was not built.
    pub(crate) fn stamp_of(cell: &UITableViewCell) -> Option<u64> {
        cell.downcast_ref::<RowCell>()
            .map(|cell| cell.ivars().stamp)
    }

    /// A cell for a row that is no longer there.
    fn blank(mtm: MainThreadMarker) -> Retained<UITableViewCell> {
        UITableViewCell::initWithStyle_reuseIdentifier(
            UITableViewCell::alloc(mtm),
            UITableViewCellStyle::Default,
            None,
        )
    }
}

// --------------------------------------------------------------- 行の出どころ

/// One row of a widget whose rows the app may build as they appear.
pub(crate) trait RowLike: Clone + 'static {
    /// Takes the row's widgets out of their current parents.
    fn claim(&self, owner: CellOwner);
    fn can_select(&self) -> bool;
    /// What stands for a row that could not be built.
    fn blank() -> Self;
}

/// The rows the app passed, or builds as they become visible. Built rows are remembered
/// until they leave the screen.
pub(crate) struct Rows<T> {
    pub(crate) source: RowSource<T>,
    built: RefCell<HashMap<usize, (u64, T)>>,
    stamp: Cell<u64>,
    /// Whether the app's function is building a row right now.
    building: Cell<bool>,
    pub(crate) owner: CellOwner,
    /// The built rows whose widgets were taken since the app last handed rows over.
    /// Building such a row again, because UIKit showed it again, does not take its
    /// widget back from a parent the app moved it to.
    claimed: RefCell<HashSet<usize>>,
}

impl<T: Clone> Default for Rows<T> {
    fn default() -> Self {
        Self {
            source: RowSource::default(),
            built: RefCell::default(),
            stamp: Cell::new(0),
            building: Cell::new(false),
            owner: CellOwner::default(),
            claimed: RefCell::default(),
        }
    }
}

impl<T: RowLike> Rows<T> {
    pub(crate) fn len(&self) -> usize {
        self.source.len()
    }

    pub(crate) fn set_rows(&self, rows: Vec<T>) {
        self.forget_built();
        self.hand_over_again();
        for row in &rows {
            row.claim(self.owner);
        }
        self.source.set_rows(rows);
    }

    pub(crate) fn set_builder(
        &self,
        count: usize,
        build: impl FnMut(usize) -> Result<T> + 'static,
    ) {
        self.forget_built();
        self.hand_over_again();
        self.source.set_builder(count, build);
    }

    pub(crate) fn is_building(&self) -> bool {
        self.building.get()
    }

    /// The row and the number of its building, building it if it is not built yet.
    ///
    /// `None` if the rows were replaced while building it: the row belongs to the old
    /// rows, and the table reloads afterwards.
    pub(crate) fn row(&self, index: usize) -> Option<(u64, T)> {
        if !self.source.is_built() {
            return Some((0, self.source.row(index)?.ok()?));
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
        let row = row?.unwrap_or_else(|_| T::blank());
        if self.claimed.borrow_mut().insert(index) {
            row.claim(self.owner);
        }
        self.source.note_selectable(index, row.can_select());
        let stamp = self.stamp.get() + 1;
        self.stamp.set(stamp);
        self.built.borrow_mut().insert(index, (stamp, row.clone()));
        Some((stamp, row))
    }

    /// Looks at a row that is there already, without building anything.
    pub(crate) fn read<R>(&self, index: usize, read: impl FnOnce(&T) -> R) -> Option<R> {
        if !self.source.is_built() {
            return self.source.with_stored(index, read);
        }
        self.built.borrow().get(&index).map(|(_, row)| read(row))
    }

    pub(crate) fn is_selectable(&self, index: usize) -> bool {
        self.source.is_selectable(index, T::can_select)
    }

    pub(crate) fn forget_built(&self) {
        // 行のウィジェットの後始末が行へ戻ってきてもよいよう、借りたまま捨てない。
        drop(std::mem::take(&mut *self.built.borrow_mut()));
    }

    /// Lets the next build of each row take its widgets again, as the app handed the
    /// rows over again.
    pub(crate) fn hand_over_again(&self) {
        self.claimed.borrow_mut().clear();
    }

    /// Forgets the row a cell that left the screen showed, unless it was built again
    /// since.
    pub(crate) fn forget(&self, cell: &UITableViewCell) {
        let Some(stamp) = RowCell::stamp_of(cell) else {
            return;
        };
        let mut built = self.built.borrow_mut();
        let index = built
            .iter()
            .find(|(_, (at, _))| *at == stamp)
            .map(|(index, _)| *index);
        let row = index.and_then(|index| built.remove(&index));
        drop(built);
        drop(row);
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
}

// ----------------------------------------------------------------- 共通の表

/// What a row widget answers its `UITableView`.
pub(crate) trait RowModel {
    fn count(&self) -> usize;
    fn cell(&self, index: usize) -> Option<Retained<UITableViewCell>>;
    /// A cell left the screen.
    fn ended(&self, _cell: &UITableViewCell) {}
    fn can_select(&self, index: usize) -> bool;
    /// The user tapped a row that cannot be selected.
    fn tapped(&self, index: usize);
    /// The user changed the selection by choosing this row.
    fn selected(&self, index: usize);
    /// Whether choosing the row also activates it.
    fn can_activate(&self, _index: usize) -> bool {
        false
    }
    fn activated(&self, _index: usize) {}
    /// The user asked for the menu of a row, at a point measured from the top left shown.
    fn menu_asked(&self, _index: usize, _point: Point) {}
    /// The user starts a drag on this row: the data of the rows that go along, if they
    /// carry any. `None` refuses.
    fn begin_drag(&self, _index: usize) -> Option<Option<DragData>> {
        None
    }
    fn end_drag(&self) {}
    /// Whether the drag under way may be dropped somewhere in the table.
    fn takes_drag(&self) -> bool {
        false
    }
    /// The drag is over the table. `None` where it cannot be dropped.
    fn drag_moved(&self, _at: DragPlace) -> Option<DropAnswer> {
        None
    }
    /// The drag is not over the table any more.
    fn drag_left(&self) {}
    /// The drag was dropped. Whether the table took it.
    fn drag_dropped(&self, _at: DragPlace) -> bool {
        false
    }
}

/// Where a drag is in a table.
pub(crate) struct DragPlace {
    /// The row UIKit would insert at, counted without the rows it moves away
    /// (`lifted`). `None` below the last one.
    pub(crate) row: Option<usize>,
    /// The rows UIKit has lifted from the table the drag started in, ascending.
    pub(crate) lifted: Vec<usize>,
    /// The finger, in the table's coordinates.
    pub(crate) point: CGPoint,
}

/// What a drop would do, and how UIKit shows it.
pub(crate) type DropAnswer = (UIDropOperation, UITableViewDropIntent);

#[derive(Default)]
pub(crate) struct DelegateState {
    model: RefCell<Option<Weak<dyn RowModel>>>,
    /// Whether the drag under way has nothing for other applications.
    stays_inside: Cell<bool>,
    /// The session of the drag that started last. UIKit asks for the items of every
    /// selected row in turn, in one session.
    session: RefCell<objc2::rc::Weak<ProtocolObject<dyn UIDragSession>>>,
    /// The row whose items carry the data in that session, and those items.
    carrier: RefCell<Option<(usize, Retained<NSArray<UIDragItem>>)>>,
    /// The rows items were given for in that session, ascending.
    lifted: RefCell<Vec<usize>>,
}

define_class!(
    /// The data source and delegate of a table. `UITableView` holds neither strongly.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "NauiRowsDelegate"]
    #[ivars = DelegateState]
    pub(crate) struct RowsDelegate;

    unsafe impl NSObjectProtocol for RowsDelegate {}

    unsafe impl UIScrollViewDelegate for RowsDelegate {}

    unsafe impl UITableViewDataSource for RowsDelegate {
        #[unsafe(method(tableView:numberOfRowsInSection:))]
        fn row_count(&self, _table: &UITableView, _section: NSInteger) -> NSInteger {
            self.model().map_or(0, |model| model.count()) as NSInteger
        }

        #[unsafe(method_id(tableView:cellForRowAtIndexPath:))]
        fn cell(&self, _table: &UITableView, path: &NSIndexPath) -> Retained<UITableViewCell> {
            self.model()
                .and_then(|model| model.cell(path.row() as usize))
                .unwrap_or_else(|| RowCell::blank(self.mtm()))
        }
    }

    unsafe impl UITableViewDelegate for RowsDelegate {
        #[unsafe(method(tableView:didEndDisplayingCell:forRowAtIndexPath:))]
        fn ended(&self, _table: &UITableView, cell: &UITableViewCell, _path: &NSIndexPath) {
            if let Some(model) = self.model() {
                model.ended(cell);
            }
        }

        // 選べない行でも、押されたことはここへ届く。中のボタンや入力欄を押したときは、
        // それらが指を受け取るので来ない。
        #[unsafe(method_id(tableView:willSelectRowAtIndexPath:))]
        fn will_select(
            &self,
            _table: &UITableView,
            path: &NSIndexPath,
        ) -> Option<Retained<NSIndexPath>> {
            self.accept(path)
        }

        #[unsafe(method(tableView:didSelectRowAtIndexPath:))]
        fn did_select(&self, _table: &UITableView, path: &NSIndexPath) {
            if let Some(model) = self.model() {
                model.selected(path.row() as usize);
            }
        }

        #[unsafe(method(tableView:didDeselectRowAtIndexPath:))]
        fn did_deselect(&self, table: &UITableView, path: &NSIndexPath) {
            // 1 つだけ選ぶ表では、別の行を選んだときにも来る。そちらは didSelect で扱う。
            if table.allowsMultipleSelection() {
                if let Some(model) = self.model() {
                    model.selected(path.row() as usize);
                }
            }
        }

        #[unsafe(method(tableView:canPerformPrimaryActionForRowAtIndexPath:))]
        fn can_activate(&self, _table: &UITableView, path: &NSIndexPath) -> bool {
            self.model()
                .is_some_and(|model| model.can_activate(path.row() as usize))
        }

        #[unsafe(method(tableView:performPrimaryActionForRowAtIndexPath:))]
        fn activate(&self, _table: &UITableView, path: &NSIndexPath) {
            if let Some(model) = self.model() {
                model.activated(path.row() as usize);
            }
        }

        #[unsafe(method_id(tableView:contextMenuConfigurationForRowAtIndexPath:point:))]
        fn context_menu(
            &self,
            table: &UITableView,
            path: &NSIndexPath,
            point: CGPoint,
        ) -> Option<Retained<UIContextMenuConfiguration>> {
            self.menu_of(table, path, point)
        }
    }

    unsafe impl UITableViewDragDelegate for RowsDelegate {
        #[unsafe(method_id(tableView:itemsForBeginningDragSession:atIndexPath:))]
        fn drag_items(
            &self,
            table: &UITableView,
            session: &ProtocolObject<dyn UIDragSession>,
            path: &NSIndexPath,
        ) -> Retained<NSArray<UIDragItem>> {
            self.begin_drag(table, session, path.row() as usize)
        }

        // 渡すものが無ければ、ほかのアプリへは出さない。
        #[unsafe(method(tableView:dragSessionIsRestrictedToDraggingApplication:))]
        fn stays_inside(
            &self,
            _table: &UITableView,
            _session: &ProtocolObject<dyn UIDragSession>,
        ) -> bool {
            self.ivars().stays_inside.get()
        }

        #[unsafe(method(tableView:dragSessionDidEnd:))]
        fn drag_ended(&self, _table: &UITableView, _session: &ProtocolObject<dyn UIDragSession>) {
            self.ivars().session.take();
            self.ivars().carrier.take();
            self.ivars().lifted.take();
            if let Some(model) = self.model() {
                model.end_drag();
            }
        }
    }

    unsafe impl UITableViewDropDelegate for RowsDelegate {
        // このアプリの行のドラッグだけを受ける。
        #[unsafe(method(tableView:canHandleDropSession:))]
        fn can_drop(
            &self,
            _table: &UITableView,
            session: &ProtocolObject<dyn UIDropSession>,
        ) -> bool {
            session.localDragSession().is_some()
                && self.model().is_some_and(|model| model.takes_drag())
        }

        #[unsafe(method_id(tableView:dropSessionDidUpdate:withDestinationIndexPath:))]
        fn drop_proposal(
            &self,
            table: &UITableView,
            session: &ProtocolObject<dyn UIDropSession>,
            path: Option<&NSIndexPath>,
        ) -> Retained<UITableViewDropProposal> {
            let (operation, intent) = self.answer(table, session, path);
            UITableViewDropProposal::initWithDropOperation_intent(
                UITableViewDropProposal::alloc(self.mtm()),
                operation,
                intent,
            )
        }

        #[unsafe(method(tableView:dropSessionDidExit:))]
        fn drop_left(&self, _table: &UITableView, _session: &ProtocolObject<dyn UIDropSession>) {
            if let Some(model) = self.model() {
                model.drag_left();
            }
        }

        #[unsafe(method(tableView:dropSessionDidEnd:))]
        fn drop_ended(&self, _table: &UITableView, _session: &ProtocolObject<dyn UIDropSession>) {
            if let Some(model) = self.model() {
                model.drag_left();
            }
        }

        #[unsafe(method(tableView:performDropWithCoordinator:))]
        fn drop(
            &self,
            table: &UITableView,
            coordinator: &ProtocolObject<dyn UITableViewDropCoordinator>,
        ) {
            self.finish_drop(table, coordinator);
        }
    }
);

impl RowsDelegate {
    fn model(&self) -> Option<Rc<dyn RowModel>> {
        self.ivars().model.borrow().as_ref().and_then(Weak::upgrade)
    }

    fn menu_of(
        &self,
        table: &UITableView,
        path: &NSIndexPath,
        point: CGPoint,
    ) -> Option<Retained<UIContextMenuConfiguration>> {
        let model = self.model()?;
        let origin = table.bounds().origin;
        let point = Point::new(point.x - origin.x, point.y - origin.y);
        crate::popup::menu_opened_by(table.contextMenuInteraction(), || {
            model.menu_asked(path.row() as usize, point);
        })
    }

    /// Whether the row may be selected; a tap on one that may not is passed on.
    fn accept(&self, path: &NSIndexPath) -> Option<Retained<NSIndexPath>> {
        let model = self.model()?;
        let index = path.row() as usize;
        if model.can_select(index) {
            return Some(path.retain());
        }
        model.tapped(index);
        None
    }

    /// The items of `row` in the drag that is starting. One row brings the data of all of
    /// them, so the others must not bring it again.
    fn begin_drag(
        &self,
        table: &UITableView,
        session: &ProtocolObject<dyn UIDragSession>,
        row: usize,
    ) -> Retained<NSArray<UIDragItem>> {
        let state = self.ivars();
        let known = state.session.borrow().load();
        if !known.is_some_and(|known| std::ptr::eq(&*known, session)) {
            let begun = self.model().and_then(|model| model.begin_drag(row));
            let Some(data) = begun else {
                return NSArray::new();
            };
            let for_others = data.as_ref().is_some_and(DragData::is_for_other_apps);
            state.stays_inside.set(!for_others);
            *state.session.borrow_mut() = objc2::rc::Weak::from_retained(&session.retain());
            state.lifted.take();
            let items = crate::drag::items(self.mtm(), data.as_ref());
            *state.carrier.borrow_mut() = Some((held_row(table, session, row), items));
        }
        let items = match &*state.carrier.borrow() {
            Some((carrier, items)) if *carrier == row => items.clone(),
            // 中身の無い項目が混ざると、ほかのアプリはドラッグごと断ることがある。
            // アプリの中だけのドラッグなら、行がそろって持ち上がるように渡す。
            _ if state.stays_inside.get() => crate::drag::items(self.mtm(), None),
            _ => return NSArray::new(),
        };
        let mut lifted = state.lifted.borrow_mut();
        if let Err(place) = lifted.binary_search(&row) {
            lifted.insert(place, row);
        }
        items
    }

    fn answer(
        &self,
        table: &UITableView,
        session: &ProtocolObject<dyn UIDropSession>,
        path: Option<&NSIndexPath>,
    ) -> DropAnswer {
        let at = DragPlace {
            row: path.map(|path| path.row() as usize),
            lifted: self.ivars().lifted.borrow().clone(),
            point: session.locationInView(table),
        };
        let answer = self.model().and_then(|model| model.drag_moved(at));
        answer.unwrap_or_else(|| {
            // ここでは受けられない場所なら、外側の受け取り手に聞く。
            let operation = match crate::drag::accepted_from(Some(table.retain_view())) {
                true => UIDropOperation::Copy,
                false => UIDropOperation::Cancel,
            };
            (operation, UITableViewDropIntent::Unspecified)
        })
    }

    fn finish_drop(
        &self,
        table: &UITableView,
        coordinator: &ProtocolObject<dyn UITableViewDropCoordinator>,
    ) {
        let at = DragPlace {
            row: coordinator
                .destinationIndexPath()
                .map(|path| path.row() as usize),
            lifted: self.ivars().lifted.borrow().clone(),
            point: coordinator.session().locationInView(table),
        };
        if !self.model().is_some_and(|model| model.drag_dropped(at)) {
            crate::drag::drop_from(Some(table.retain_view()));
        }
    }
}

/// The row under the finger when a drag starts, if UIKit will ask for its items: it asks
/// for those of the selected rows. Otherwise `asked`, the row it asks about first.
fn held_row(
    table: &UITableView,
    session: &ProtocolObject<dyn UIDragSession>,
    asked: usize,
) -> usize {
    let selected = table.indexPathsForSelectedRows();
    let is_selected = |row: usize| {
        let mut paths = selected.iter().flatten();
        paths.any(|path| path.row() as usize == row)
    };
    table
        .indexPathForRowAtPoint(session.locationInView(table))
        .map(|path| path.row() as usize)
        .filter(|&row| is_selected(row) && is_selected(asked))
        .unwrap_or(asked)
}

/// The gap, counted among all rows, that `rest` of the rows not in `rows` come before.
fn gap_before_removal(rows: &[usize], rest: usize) -> usize {
    let mut gap = rest;
    for &row in rows {
        if row <= gap {
            gap += 1;
        }
    }
    gap
}

/// The `UITableView` of a row widget.
pub(crate) struct RowsView {
    pub(crate) mtm: MainThreadMarker,
    pub(crate) table: Retained<UITableView>,
    delegate: Retained<RowsDelegate>,
    queued: Cell<bool>,
}

impl RowsView {
    pub(crate) fn new(mtm: MainThreadMarker) -> Self {
        let table = UITableView::initWithFrame_style(
            UITableView::alloc(mtm),
            CGRect::ZERO,
            UITableViewStyle::Plain,
        );
        let delegate = RowsDelegate::alloc(mtm).set_ivars(DelegateState::default());
        let delegate: Retained<RowsDelegate> = unsafe { msg_send![super(delegate), init] };
        table.setDataSource(Some(ProtocolObject::from_ref(&*delegate)));
        // SAFETY: デリゲートは表と一緒にウィジェットが持ち続ける。
        unsafe { table.setDelegate(Some(ProtocolObject::from_ref(&*delegate))) };
        // 余白は naui が配るので、安全領域の分を足させない。
        table.setContentInsetAdjustmentBehavior(
            objc2_ui_kit::UIScrollViewContentInsetAdjustmentBehavior::Never,
        );
        table.setAlwaysBounceVertical(false);
        table.setEstimatedRowHeight(MIN_ROW_HEIGHT);
        // SAFETY: UIKit が定義する定数。
        table.setRowHeight(unsafe { UITableViewAutomaticDimension });
        // 行の無いところに線を引かせない。
        table.setTableFooterView(Some(&UIView::new(mtm)));
        Self {
            mtm,
            table,
            delegate,
            queued: Cell::new(false),
        }
    }

    pub(crate) fn set_model(&self, model: Weak<dyn RowModel>) {
        *self.delegate.ivars().model.borrow_mut() = Some(model);
    }

    /// Lets the user drag rows out, and drop rows here.
    pub(crate) fn set_dragging(&self, drags: bool, drops: bool) {
        let table = &self.table;
        let delegate = &*self.delegate;
        table.setDragDelegate(drags.then(|| ProtocolObject::from_ref(delegate)));
        table.setDropDelegate(drops.then(|| ProtocolObject::from_ref(delegate)));
        // iPhone では既定で切れている。
        table.setDragInteractionEnabled(drags);
    }

    /// Reads the rows again and shows `selection`.
    ///
    /// While the app's function is building a row (`building`), the table is in the
    /// middle of asking, so it waits until that is over. `again` then reloads.
    pub(crate) fn reload(&self, selection: &[usize], building: bool, again: impl Fn() + 'static) {
        if building {
            if !self.queued.replace(true) {
                crate::main_thread::defer(self.mtm, again);
            }
            return;
        }
        self.queued.set(false);
        self.table.reloadData();
        self.show_selection(selection);
        layout::invalidate(&self.table);
    }

    /// Whether a reload is waiting for the build of a row to finish.
    pub(crate) fn is_stale(&self) -> bool {
        self.queued.get()
    }

    /// Selects exactly these rows in the table (`selectRowAtIndexPath:` calls no
    /// delegate).
    pub(crate) fn show_selection(&self, rows: &[usize]) {
        // 読み直しを待っている間、表はまだ前の行のまま。読み直したあとで当てる。
        if self.is_stale() {
            return;
        }
        let shown = self.selection();
        for &row in shown.iter().filter(|row| !rows.contains(row)) {
            self.table
                .deselectRowAtIndexPath_animated(&path_of(row), false);
        }
        let count = self.count();
        let shown: HashSet<usize> = shown.into_iter().collect();
        for &row in rows {
            if row < count && !shown.contains(&row) {
                self.table.selectRowAtIndexPath_animated_scrollPosition(
                    Some(&path_of(row)),
                    false,
                    UITableViewScrollPosition::None,
                );
            }
        }
    }

    /// The rows selected in the table, ascending.
    pub(crate) fn selection(&self) -> Vec<usize> {
        let mut rows: Vec<usize> = self
            .table
            .indexPathsForSelectedRows()
            .map(|paths| paths.iter().map(|path| path.row() as usize).collect())
            .unwrap_or_default();
        rows.sort_unstable();
        rows
    }

    /// How many rows the table knows of.
    pub(crate) fn count(&self) -> usize {
        match self.table.numberOfSections() {
            0 => 0,
            _ => self.table.numberOfRowsInSection(0) as usize,
        }
    }

    /// Scrolls until the row is visible, by as little as possible.
    pub(crate) fn scroll_to(&self, row: usize) {
        // 出ていない行の高さは見当なので、並べてみてからもう一度合わせる。
        for _ in 0..2 {
            if row >= self.count() {
                return;
            }
            if self.table.window().is_some() {
                self.table.layoutIfNeeded();
            }
            self.table.scrollToRowAtIndexPath_atScrollPosition_animated(
                &path_of(row),
                UITableViewScrollPosition::None,
                false,
            );
        }
    }

    /// The width rows have now.
    pub(crate) fn width(&self) -> f64 {
        match self.table.bounds().size.width {
            width if width > 0.0 => width,
            _ => UNKNOWN_WIDTH,
        }
    }

    /// The height of all rows. `height_of` is asked row by row from the top, until the
    /// rows are taller than `limit` or a couple of screens; the rest is estimated.
    pub(crate) fn natural_height(
        &self,
        count: usize,
        limit: f64,
        height_of: impl Fn(usize) -> f64,
    ) -> f64 {
        let mut total = 0.0;
        for index in 0..count {
            total += height_of(index);
            if total >= limit {
                return total;
            }
            if total >= MEASURED_HEIGHT {
                return total / (index + 1) as f64 * count as f64;
            }
        }
        total
    }
}

pub(crate) fn path_of(row: usize) -> Retained<NSIndexPath> {
    NSIndexPath::indexPathForRow_inSection(row as NSInteger, 0)
}

// ---------------------------------------------------------------------- 一覧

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
/// # use naui_ios::{ListRow, Widget};
/// # fn row(content: &dyn Widget) {
/// let row = ListRow::new(content).selectable(false);
/// row.on_activate(|| println!("row tapped"));
/// # let _ = row;
/// # }
/// ```
#[derive(Clone)]
pub struct ListRow {
    content: ListRowContent,
    selectable: bool,
    activation: Activation,
}

impl ListRow {
    /// Uses a widget as the content of one row. By default the whole row can be
    /// selected too.
    pub fn new(content: &dyn Widget) -> Self {
        Self {
            content: ListRowContent::Custom(content.boxed_clone()),
            selectable: true,
            activation: Activation::default(),
        }
    }

    fn from_item(item: ListItem) -> Self {
        let selectable = item.enabled;
        Self {
            content: ListRowContent::Item(item),
            selectable,
            activation: Activation::default(),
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

    /// What to do when a label, icon or empty space inside the row is tapped.
    ///
    /// It is not called when a control such as a check box, button or text field is
    /// tapped directly, so the same action does not fire twice.
    pub fn on_activate(&self, f: impl FnMut() + 'static) {
        self.activation.put(Box::new(f));
    }

    /// A row that can be neither selected nor operated (`ListItem::enabled(false)`).
    fn is_disabled_item(&self) -> bool {
        matches!(&self.content, ListRowContent::Item(item) if !item.enabled)
    }

    /// The height its content wants in a list this wide.
    fn content_height(&self, width: f64, owner: CellOwner) -> f64 {
        match &self.content {
            ListRowContent::Item(item) => text_height(item.detail.is_some()),
            ListRowContent::Custom(content) => {
                let view = content.native_view();
                let height = if owner.may_take(&view) && layout::takes_space(&view) {
                    layout::measure(&view, Available::exactly(row_room(width))).1
                } else {
                    0.0
                };
                height + ROW_PADDING * 2.0
            }
        }
    }

    /// What its cell shows. Every row is at least `minimum` tall.
    fn cell_content(&self, mtm: MainThreadMarker, minimum: f64, owner: CellOwner) -> CellContent {
        match &self.content {
            ListRowContent::Item(item) => {
                let lines = TextLines::new(mtm, &item.label, item.detail.as_deref(), item.enabled);
                let has_detail = item.detail.is_some();
                CellContent {
                    views: lines.views().map(|view| view.retain_view()).collect(),
                    place: Box::new(move |host, (width, height)| {
                        let origin = CGPoint::new(ROW_MARGIN, 0.0);
                        let size = CGSize::new(row_room(width), height);
                        lines.place(host, CGRect::new(origin, size));
                    }),
                    height: Some(Box::new(move |_| text_height(has_detail).max(minimum))),
                }
            }
            ListRowContent::Custom(content) => {
                let slot = Slot::new(mtm, &**content, Align::Fill, owner);
                let measured = slot.clone();
                CellContent {
                    views: vec![slot.view()],
                    place: Box::new(move |host, (width, height)| {
                        let origin = CGPoint::new(ROW_MARGIN, ROW_PADDING);
                        let height = (height - ROW_PADDING * 2.0).max(0.0);
                        let size = CGSize::new(row_room(width), height);
                        layout::place(host, &slot.view(), CGRect::new(origin, size));
                    }),
                    height: Some(Box::new(move |width| {
                        let room = Available::exactly(row_room(width));
                        let height = layout::measure(&measured.view(), room).1;
                        (height + ROW_PADDING * 2.0).ceil().max(minimum)
                    })),
                }
            }
        }
    }
}

/// The width left for the content of a row.
fn row_room(width: f64) -> f64 {
    (width - ROW_MARGIN * 2.0).max(0.0)
}

impl RowLike for ListRow {
    fn claim(&self, owner: CellOwner) {
        if let ListRowContent::Custom(content) = &self.content {
            claim(&content.native_view(), owner);
        }
    }

    fn can_select(&self) -> bool {
        self.selectable
    }

    fn blank() -> Self {
        Self::from_item(ListItem::new(""))
    }
}

/// More rows than this move without an animation.
const MOVE_LIMIT: usize = 1000;

struct ListInner {
    this: Weak<ListInner>,
    /// The list itself: the table is the widget's view.
    native: Retained<UITableView>,
    view: RowsView,
    rows: Rows<ListRow>,
    row_height: Cell<Option<f64>>,
    mode: Cell<SelectionMode>,
    selection: RefCell<Vec<usize>>,
    reorderable: Cell<bool>,
    on_select: SelectionHandler,
    on_row_activate: ValueHandler<usize>,
    on_context_menu: ValueHandler<(usize, Point)>,
    on_reorder: ValueHandler<RowMove>,
    /// The rows being dragged out of this list, from the start of the drag to the drop.
    dragging: RefCell<Option<Vec<usize>>>,
    /// The data the rows carry to other widgets, and the data dropped between rows.
    row_drag: RowDragging<[usize], usize>,
    /// The gestures added for the closures above, once they are set.
    double_tap: RefCell<Option<Gesture<UITapGestureRecognizer>>>,
}

/// A gesture and the target it does not keep alive.
struct Gesture<G> {
    gesture: Retained<G>,
    _target: Retained<ActionTarget>,
}

/// A list of rows (`UITableView`).
///
/// With its height left to the content it is as tall as all its rows together; with a
/// height that does not fit them, it scrolls.
///
/// A tap selects a row. With multiple selection each tap adds the row to the selection
/// or takes it out, as there are no modifier keys on a touch screen.
#[derive(Clone)]
pub struct List(Rc<ListInner>);
impl_widget!(List);

impl ListInner {
    fn minimum(&self) -> f64 {
        self.row_height.get().unwrap_or(MIN_ROW_HEIGHT)
    }

    fn height_of(&self, index: usize, width: f64) -> f64 {
        let height = self.rows.row(index).map_or(0.0, |(_, row)| {
            row.content_height(width, self.rows.owner).ceil()
        });
        height.max(self.minimum())
    }

    /// The row, if activation and the context menu may reach it.
    fn live_row(&self, at: CGPoint) -> Option<usize> {
        let index = self.native.indexPathForRowAtPoint(at)?.row() as usize;
        self.is_live(index).then_some(index)
    }

    fn is_live(&self, index: usize) -> bool {
        index < self.rows.len()
            && !self
                .rows
                .read(index, ListRow::is_disabled_item)
                .unwrap_or(false)
    }

    fn activation(&self, index: usize) -> Option<Activation> {
        self.rows.read(index, |row| row.activation.clone())
    }
}

impl RowModel for ListInner {
    fn count(&self) -> usize {
        self.rows.len()
    }

    fn cell(&self, index: usize) -> Option<Retained<UITableViewCell>> {
        let (stamp, row) = self.rows.row(index)?;
        Some(RowCell::create(
            self.view.mtm,
            self.rows.owner,
            stamp,
            row.selectable || row.activation.is_set(),
            row.cell_content(self.view.mtm, self.minimum(), self.rows.owner),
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

    fn can_activate(&self, index: usize) -> bool {
        !self.mode.get().is_multiple() && self.on_row_activate.is_set() && self.is_live(index)
    }

    fn activated(&self, index: usize) {
        self.on_row_activate.emit(index);
    }

    fn menu_asked(&self, index: usize, point: Point) {
        if self.is_live(index) {
            self.on_context_menu.emit((index, point));
        }
    }

    fn begin_drag(&self, index: usize) -> Option<Option<DragData>> {
        let can_drag = self.reorderable.get() || self.row_drag.has_source();
        if !can_drag || !self.rows.is_selectable(index) {
            return None;
        }
        let selection = self.draggable_rows(&self.selection.borrow());
        let rows = match selection.contains(&index) {
            true => selection,
            false => vec![index],
        };
        let data = self.row_drag.data_of(&rows);
        if data.is_none() && !self.reorderable.get() {
            return None;
        }
        self.dragging.replace(Some(rows));
        self.row_drag.begin(data.clone());
        Some(data)
    }

    fn end_drag(&self) {
        self.dragging.take();
        self.row_drag.end();
    }

    fn takes_drag(&self) -> bool {
        self.row_drag.takes_part(self.reorderable.get())
    }

    fn drag_moved(&self, at: DragPlace) -> Option<DropAnswer> {
        // 自分の行を動かすときだけ、UIKit は元の行を抜いて見せる。
        let operation = match self.drop_at(at)?.0 {
            RowDropAction::Move(_) => UIDropOperation::Move,
            RowDropAction::Data(_) => UIDropOperation::Copy,
        };
        Some((
            operation,
            UITableViewDropIntent::InsertAtDestinationIndexPath,
        ))
    }

    fn drag_dropped(&self, at: DragPlace) -> bool {
        let Some((action, gap)) = self.drop_at(at) else {
            return false;
        };
        finish_active_drag();
        self.dragging.take();
        match action {
            RowDropAction::Move(rows) => {
                self.drop_rows(&rows, gap);
                true
            }
            RowDropAction::Data(data) => self.row_drag.target.deliver(&data, &gap),
        }
    }
}

impl ListInner {
    /// The rows of `rows` that can be dragged, ascending.
    fn draggable_rows(&self, rows: &[usize]) -> Vec<usize> {
        let mut rows: Vec<usize> = rows
            .iter()
            .copied()
            .filter(|&row| self.rows.is_selectable(row))
            .collect();
        rows.sort_unstable();
        rows.dedup();
        rows
    }

    /// What dropping the drag under way there would do, and the gap it lands in.
    fn drop_at(&self, at: DragPlace) -> Option<(RowDropAction, usize)> {
        let count = self.rows.len();
        let dragged = self.dragging.borrow().clone();
        let moves = self.reorderable.get() && self.row_drag.is_active();
        let gap = match at.row {
            None => count,
            // UIKit の行き先は、持ち上げた行を抜いたあとの番号。naui は抜く前のすき間で
            // 数える。
            Some(row) if moves => gap_before_removal(&at.lifted, row),
            Some(row) => row,
        };
        let gap = gap.min(count);
        let action = self.row_drag.action(self.reorderable.get(), dragged, gap)?;
        Some((action, gap))
    }

    fn update_dragging(&self) {
        let reorderable = self.reorderable.get();
        self.view.set_dragging(
            reorderable || self.row_drag.has_source(),
            reorderable || self.row_drag.target.is_set(),
        );
    }

    /// Moves the rows the user dropped, and notifies.
    fn drop_rows(&self, rows: &[usize], to: usize) {
        let rows = rows
            .iter()
            .copied()
            .filter(|&row| self.rows.is_selectable(row));
        if let Some(moved) = self.apply_move(&RowMove::new(rows, to)) {
            self.on_reorder.emit(moved);
        }
    }

    /// Moves the rows on screen and the selection with them. `None` if nothing moved.
    fn apply_move(&self, moved: &RowMove) -> Option<RowMove> {
        let moved = moved.within(self.rows.len())?;
        let picked = moved.new_indices(&self.selection.borrow());
        self.rows.move_rows(&moved);
        *self.selection.borrow_mut() = picked.clone();
        if self.rows.is_building() {
            // 行を組み立てている最中には動かせない。あとで読み直す。
            self.rows.source.invalidate();
        }
        // 窓に出ていない表や、大きく動いたときは、動きを見せずに読み直す。
        if self.rows.is_building()
            || self.view.is_stale()
            || self.native.window().is_none()
            || moved.rows.len() > MOVE_LIMIT
        {
            let weak = self.this.clone();
            let building = self.rows.is_building();
            self.view.reload(&picked, building, move || {
                if let Some(inner) = weak.upgrade() {
                    let picked = inner.selection.borrow().clone();
                    inner.view.reload(&picked, false, || {});
                }
            });
        } else {
            self.show_move(&moved);
            self.view.show_selection(&picked);
            layout::invalidate(&self.native);
        }
        Some(moved)
    }
}

impl List {
    pub(crate) fn new(mtm: MainThreadMarker) -> Self {
        let view = RowsView::new(mtm);
        let inner = Rc::new_cyclic(|this: &Weak<ListInner>| ListInner {
            this: this.clone(),
            native: view.table.clone(),
            view,
            rows: Rows::default(),
            row_height: Cell::new(None),
            mode: Cell::new(SelectionMode::Single),
            selection: RefCell::new(Vec::new()),
            reorderable: Cell::new(false),
            on_select: SelectionHandler::default(),
            on_row_activate: ValueHandler::default(),
            on_context_menu: ValueHandler::default(),
            on_reorder: ValueHandler::default(),
            dragging: RefCell::new(None),
            row_drag: RowDragging::default(),
            double_tap: RefCell::new(None),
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
                UNKNOWN_WIDTH
            };
            let count = inner.rows.len();
            // 行を組み立てている最中に別の行を組み立てない。
            if inner.rows.is_building() {
                return (width, inner.minimum() * count as f64);
            }
            let height = inner.view.natural_height(count, available.height, |index| {
                inner.height_of(index, width)
            });
            (width, height)
        });
        Self(inner)
    }

    /// Rebuilds the rows. Indices change meaning, so the selection is cleared.
    pub fn set_items(&self, items: &[ListItem]) {
        self.0
            .rows
            .set_rows(items.iter().cloned().map(ListRow::from_item).collect());
        self.reload_anew();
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
        self.reload_anew();
    }

    /// Passes rows in a form that **builds each row when it becomes visible**.
    ///
    /// `count` is the number of rows, and `build` receives an index from 0 to
    /// `count - 1` and returns that row ([`ListRow`]). It is called only for the rows on
    /// screen (and, while the list's height is left to its content, for the first few
    /// screens of rows, to measure them), so opening stays fast even with hundreds of
    /// thousands of rows. Indices change meaning, so the selection is cleared.
    ///
    /// The widgets in a row may be recreated every time it is built. Keep per-row state
    /// in the app's data and build from it inside `build`.
    ///
    /// A widget `build` returns is taken out of its current parent the first time its
    /// row is built after this call or [`List::refresh`]. If the app then moves it
    /// elsewhere, the row is left empty when UIKit shows it again, rather than taking
    /// the widget back.
    ///
    /// ```no_run
    /// # use naui_ios::{List, ListRow, Ui};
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
        self.reload_anew();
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
        self.0.rows.forget_built();
        self.0.rows.source.forget_selectable();
        if self.0.rows.is_building() {
            // いま組み立てている行も古い。
            self.0.rows.source.invalidate();
        }
        self.reload();
    }

    /// Sets the row height in logical pixels. Passing 0 or less measures it from the
    /// rows.
    ///
    /// Every row gets at least this height, and a row whose content needs more grows.
    /// Measured rows are at least 44 points tall, what a finger needs. UIKit measures
    /// rows only when they appear, so with many rows of varying height the scroll
    /// indicator shifts as it finds out their real heights; setting a height that fits
    /// every row avoids that.
    pub fn set_row_height(&self, height: f64) {
        self.0.row_height.set((height > 0.0).then_some(height));
        self.0.native.setEstimatedRowHeight(self.0.minimum());
        self.rebuild();
    }

    /// The row height (logical pixels). 0 if there are no rows.
    ///
    /// With no height set, rows may differ in height, and this is the first row's.
    pub fn row_height(&self) -> f64 {
        if let Some(height) = self.0.row_height.get() {
            return height;
        }
        match self.len() {
            0 => 0.0,
            _ => self.0.height_of(0, self.0.view.width()),
        }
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
                        List(inner).reload();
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
        self.0.native.setAllowsMultipleSelection(mode.is_multiple());
        self.update_double_tap();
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
    /// selection only the first remains ([`SelectionMode::normalize`]).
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

    /// Called with the row's index when a row is activated.
    ///
    /// On iOS that is a **single tap**, right after the tap selects the row: UIKit's
    /// "primary action", which Return on a hardware keyboard performs too. With multiple
    /// selection a tap only changes the selection, and a double tap activates the row.
    /// Not called for rows of `ListItem`s that cannot be selected (`enabled(false)`),
    /// nor for other rows that cannot be selected.
    pub fn on_row_activate(&self, f: impl FnMut(usize) + 'static) {
        self.0.on_row_activate.put(Box::new(f));
        self.update_double_tap();
    }

    /// Listens for double taps where a tap does not activate.
    fn update_double_tap(&self) {
        let wanted = self.0.mode.get().is_multiple() && self.0.on_row_activate.is_set();
        let mut slot = self.0.double_tap.borrow_mut();
        if let Some(double_tap) = &*slot {
            double_tap.gesture.setEnabled(wanted);
            return;
        }
        if !wanted {
            return;
        }
        let gesture = tap_gesture(self.0.view.mtm);
        gesture.setNumberOfTapsRequired(2);
        // 1 回ずつのタップとしても届かせる。2 回で選択は元に戻る。
        gesture.setCancelsTouchesInView(false);
        let weak = Rc::downgrade(&self.0);
        let target = ActionTarget::new(self.0.view.mtm, {
            let gesture = objc2::rc::Weak::from_retained(&gesture);
            move || {
                let (Some(inner), Some(gesture)) = (weak.upgrade(), gesture.load()) else {
                    return;
                };
                let at = gesture.locationInView(Some(&inner.native));
                if let Some(index) = inner.live_row(at) {
                    inner.on_row_activate.emit(index);
                }
            }
        });
        target.watch(&gesture);
        self.0.native.addGestureRecognizer(&gesture);
        *slot = Some(Gesture {
            gesture,
            _target: target,
        });
    }

    /// Called with the row's index and the position when a row is pressed long, or
    /// right-clicked with a trackpad or mouse.
    ///
    /// The position is in logical pixels from the top left of this list and can be
    /// passed straight to [`crate::PopupMenu::open_at`]. The selection does not change.
    /// Not called for empty space without rows.
    ///
    /// A menu opened **before this returns** is shown by UIKit as the row's own menu, and
    /// in a list that is [reorderable](List::set_reorderable) moving the finger then drags
    /// the row.
    pub fn on_context_menu(&self, mut f: impl FnMut(usize, Point) + 'static) {
        self.0
            .on_context_menu
            .put(Box::new(move |(index, point)| f(index, point)));
    }

    /// Lets the user rearrange the rows by dragging them within this list. Off by
    /// default.
    ///
    /// This is `UITableView`'s own drag and drop: the user presses a row long and drags
    /// it, or the selection when the row pressed is selected, UIKit opens a gap where
    /// the rows will land and scrolls near an edge, and naui moves the rows when they
    /// are dropped ([`List::on_reorder`]). Rows that cannot be selected cannot be
    /// dragged. Drops from other widgets go to [`List::on_row_drop`].
    pub fn set_reorderable(&self, reorderable: bool) {
        if self.0.reorderable.replace(reorderable) != reorderable {
            self.0.update_dragging();
        }
    }

    pub fn is_reorderable(&self) -> bool {
        self.0.reorderable.get()
    }

    /// Called when the user has moved rows by dragging them. naui has already moved the
    /// rows; move the app's data the same way with [`RowMove::apply`].
    ///
    /// Not called when nothing moved. The selection moves with the rows, and
    /// [`List::on_select`] is not called.
    pub fn on_reorder(&self, mut f: impl FnMut(&RowMove) + 'static) {
        self.0.on_reorder.put(Box::new(move |moved| f(&moved)));
    }

    /// Moves rows as if the user had dragged them (notifies). `to` is the gap they are
    /// dropped in, counted before the move. Does nothing unless the list is
    /// [reorderable](List::set_reorderable).
    pub fn drag_rows(&self, rows: &[usize], to: usize) {
        if self.is_reorderable() {
            self.0.drop_rows(rows, to);
        }
    }

    /// Moves rows without notifying. The selection stays on the rows it was on.
    pub fn move_rows(&self, moved: &RowMove) {
        self.0.apply_move(moved);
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
        self.0.update_dragging();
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
        self.0.update_dragging();
    }

    /// The data dragging `rows` would carry ([`List::set_row_drag`]), for tests and
    /// automation. Rows that cannot be selected are left out.
    pub fn row_drag_data(&self, rows: &[usize]) -> Option<DragData> {
        let rows = self.0.draggable_rows(rows);
        (!rows.is_empty())
            .then(|| self.0.row_drag.data_of(&rows))
            .flatten()
    }

    /// Drops `data` into the gap `to` through the same path as the user's drop
    /// ([`List::on_row_drop`]). `false` if it is refused.
    pub fn drop_data_at(&self, data: &DragData, to: usize) -> bool {
        self.0.row_drag.target.deliver(data, &to.min(self.len()))
    }

    /// The table. Public as a backend-specific escape hatch.
    pub fn native_table(&self) -> Retained<UITableView> {
        self.0.native.clone()
    }
}

impl ListInner {
    /// Moves the rows on screen the way `moved` says, animated by UIKit.
    fn show_move(&self, moved: &RowMove) {
        let table = &self.native;
        let updates = block2::RcBlock::new({
            let (table, moved) = (table.clone(), moved.clone());
            move || {
                for &from in &moved.rows {
                    let to = moved.new_index(from);
                    if to != from {
                        table.moveRowAtIndexPath_toIndexPath(&path_of(from), &path_of(to));
                    }
                }
            }
        });
        table.performBatchUpdates_completion(Some(&updates), None);
    }
}

fn tap_gesture(mtm: MainThreadMarker) -> Retained<UITapGestureRecognizer> {
    // SAFETY: ターゲットとアクションは使う側で足す。
    unsafe {
        UITapGestureRecognizer::initWithTarget_action(
            UITapGestureRecognizer::alloc(mtm),
            None,
            None,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::gap_before_removal;

    #[test]
    fn counts_the_gap_among_all_rows() {
        // 5 行の 1 番目をつかんで、残り 4 行の 3 番目の前へ。
        assert_eq!(gap_before_removal(&[1], 3), 4);
        assert_eq!(gap_before_removal(&[3], 1), 1);
        assert_eq!(gap_before_removal(&[0, 1], 0), 2);
    }
}
