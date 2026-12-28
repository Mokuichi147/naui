//! Dragging rows between widgets and out of the app.
//!
//! The rows of `List` and `Tree` are dragged with `ListViewBase`'s own item drag
//! (`CanDragItems`). The data the app attaches stays in `naui_core` for as long as the
//! drag lasts, and the `DataPackage` carries only what other applications can take, the
//! text and the files, and a mark that tells naui's own drags apart ([`fill`]).
//!
//! Drops arrive at the handlers on the window's root, as files do (see `file_drop`,
//! which also says why the pointer's place is not taken from the event). From the
//! element under the pointer outward, the first list, tree or widget that accepts the
//! data takes it ([`find`]). Lists and trees say where among their rows a drop would
//! land ([`RowTarget`]).
//!
//! WinUI leaves the rest to the app unless its own reordering is used: the line between
//! the rows, scrolling near the edges and expanding branches are done here. The line is
//! an element of the window's root rather than of the list, so nothing the app or WinUI
//! holds in the list changes. A timer runs while the drag is over a list or a tree,
//! because the pointer may rest without any event. WinUI also raises `DragOver` only for
//! some of the moves, often not for the last one, while a drop lands where the pointer
//! is: the timer moves the line there too, so that it shows where the drop goes.
//!
//! What a drop does runs after the event is over: `ListViewBase` is still in the middle
//! of its drag there, and the app may replace the very rows it drags.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use naui_core::{active_drag_data, finish_active_drag, with_active_drag, DragData, DropSlot};
use naui_winui3::Microsoft::UI::Dispatching::{
    DispatcherQueue, DispatcherQueueHandler, DispatcherQueueTimer,
};
use naui_winui3::Microsoft::UI::Xaml::Controls::{
    AutoSuggestBox, Border, ComboBox, Grid as XamlGrid, NumberBox, PasswordBox, ScrollViewer,
    TextBox,
};
use naui_winui3::Microsoft::UI::Xaml::Markup::XamlReader;
use naui_winui3::Microsoft::UI::Xaml::{
    DependencyObject, DragEventArgs, FrameworkElement, Thickness, UIElement,
};
use windows::ApplicationModel::DataTransfer::{
    DataPackage, DataPackageOperation, DataProviderHandler, DataProviderRequest,
    StandardDataFormats,
};
use windows::Foundation::{Point, PropertyValue, Rect, TimeSpan, TypedEventHandler};
use windows::Storage::{IStorageItem, StorageFile, StorageFolder};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetCursorPos, WindowFromPoint, GA_ROOT,
};
use windows_collections::IIterable;
use windows_core::{IInspectable, Interface, Weak, HSTRING};

use crate::file_drop::{element_at, is_within, parent, pointer_position};
use crate::keys::same;
use crate::ui_thread::{Registry, UiThreadCell};

/// How often the place under a resting drag is looked at again.
const TICK: Duration = Duration::from_millis(30);

/// How long after the last `DragOver` another window over the pointer ends the hover.
const SILENCE: Duration = Duration::from_secs(1);

/// The thickness of the line between rows (logical pixels).
const LINE: f32 = 2.0;

/// The mark of a drop place: filled as a line, or only its frame around a row.
const MARK_XAML: &str = r##"<Border
    xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"
    BorderBrush="{ThemeResource AccentFillColorDefaultBrush}" BorderThickness="2"
    CornerRadius="2" HorizontalAlignment="Left" VerticalAlignment="Top"
    IsHitTestVisible="False" Grid.RowSpan="100" Grid.ColumnSpan="100"/>"##;

/// The place under the pointer.
pub(crate) struct At {
    /// The window's root.
    pub(crate) root: UIElement,
    /// In the window's coordinates (which start at the left also right to left).
    pub(crate) point: Point,
    /// The innermost element there.
    pub(crate) element: UIElement,
}

impl At {
    fn new(root: &UIElement, hwnd: HWND) -> Option<Self> {
        Self::from_point(root, pointer_position(root, hwnd)?)
    }

    fn from_point(root: &UIElement, point: Point) -> Option<Self> {
        Some(Self {
            root: root.clone(),
            point,
            element: element_at(point, root)?,
        })
    }

    /// The place `dy` below this one, halfway across `element`.
    pub(crate) fn across(&self, element: &UIElement, dy: f32) -> Option<Self> {
        let width = element
            .cast::<FrameworkElement>()
            .and_then(|element| element.ActualWidth())
            .ok()?;
        let middle = Point {
            X: width as f32 / 2.0,
            Y: 0.0,
        };
        let middle = element
            .TransformToVisual(None)
            .and_then(|transform| transform.TransformPoint(middle))
            .ok()?;
        let point = Point {
            X: middle.X,
            Y: self.point.Y + dy,
        };
        Self::from_point(&self.root, point)
    }

    /// The point in `element`'s own coordinates (from its right right to left).
    pub(crate) fn within(&self, element: &UIElement) -> Option<Point> {
        element
            .TransformToVisual(None)
            .and_then(|transform| transform.Inverse())
            .and_then(|transform| transform.TransformPoint(self.point))
            .ok()
    }

    /// A rectangle in `element`'s coordinates, in the root's.
    pub(crate) fn in_root(&self, element: &UIElement, rect: Rect) -> Option<Rect> {
        element
            .TransformToVisual(&self.root)
            .and_then(|transform| transform.TransformBounds(rect))
            .ok()
    }
}

/// Where among the rows a drop lands and what it does.
pub(crate) struct Landing {
    pub(crate) mark: Option<Mark>,
    /// Run after the drop event.
    pub(crate) drop: Box<dyn FnOnce()>,
}

/// How a drop place is shown, in the root's coordinates.
pub(crate) enum Mark {
    /// A line along the top of the rectangle.
    Line(Rect),
    /// A frame around the rectangle.
    Row(Rect),
}

/// A list or a tree that takes drags among its rows.
pub(crate) trait RowTarget {
    /// The element whose bounds the rows are shown in.
    fn frame(&self) -> Option<UIElement>;
    /// Whether the drag under way may be dropped somewhere among the rows.
    fn takes_part(&self) -> bool;
    /// What a drop at `at` would do. `None` if it cannot be dropped there.
    fn landing(&self, at: &At) -> Option<Landing>;
    /// The drag rests at `at` for another `elapsed`. Returns whether the rows moved.
    fn rest(&self, at: &At, elapsed: Duration) -> bool;
    /// The drag is not over the rows any more.
    fn leave(&self);
}

/// A list or a tree the drag is over.
struct Hover {
    target: Rc<dyn RowTarget>,
    root: UIElement,
    hwnd: HWND,
    mark: Option<Border>,
    timer: Option<DispatcherQueueTimer>,
    /// When the last `DragOver` came.
    told: Instant,
    /// Where the pointer was when the mark was last placed.
    place: Point,
}

type DataDrop = DropSlot<()>;

thread_local! {
    static ROWS: Registry<(Weak<UIElement>, Rc<dyn RowTarget>)> = const { Registry::new() };
    static WIDGETS: Registry<(Weak<UIElement>, Rc<DataDrop>)> = const { Registry::new() };
    static HOVER: RefCell<Option<Hover>> = const { RefCell::new(None) };
}

/// Replaces what `registry` has for `element`.
fn register<T>(registry: &Registry<(Weak<UIElement>, T)>, element: &UIElement, value: T) {
    let Ok(weak) = element.downgrade() else {
        return;
    };
    let previous: Vec<_> = {
        let mut entries = registry.borrow_mut();
        let (kept, previous) = std::mem::take(&mut *entries)
            .into_iter()
            .partition(|(weak, _)| weak.upgrade().is_some_and(|other| !same(&other, element)));
        *entries = kept;
        entries.push((weak, value));
        previous
    };
    // アプリのクロージャは借用の外で捨てる。
    drop(previous);
}

fn lookup<T: Clone>(
    registry: &Registry<(Weak<UIElement>, T)>,
    object: &DependencyObject,
) -> Option<T> {
    registry
        .borrow()
        .iter()
        .find(|(weak, _)| weak.upgrade().is_some_and(|other| same(&other, object)))
        .map(|(_, value)| value.clone())
}

/// Lets the list or tree whose element is `element` take drags among its rows.
pub(crate) fn register_rows(element: &UIElement, target: Rc<dyn RowTarget>) {
    ROWS.with(|rows| register(rows, element, target));
}

/// Lets the widget whose element is `element` take data (`on_drop`). Setting it again
/// replaces the previous closures.
pub(crate) fn set_handler(
    element: &UIElement,
    accepts: impl Fn(&DragData) -> bool + 'static,
    mut f: impl FnMut(&DragData) + 'static,
) {
    let slot = Rc::new(DataDrop::default());
    slot.set(move |data, _| accepts(data), move |data, _| f(data));
    WIDGETS.with(|widgets| register(widgets, element, slot));
}

/// Releases every handler. Called on the shutdown path, before XAML's cleanup.
pub(crate) fn release_handlers() {
    leave();
    // 借用の外で捨てる。
    drop(ROWS.with(Registry::take));
    drop(WIDGETS.with(Registry::take));
}

// ------------------------------------------------------------------ 渡す側

/// The format that marks a drag of naui's rows. It names the process, so that rows of
/// another naui app are taken as what they carry: files.
fn row_format() -> HSTRING {
    HSTRING::from(format!("dev.naui.list-rows.{}", std::process::id()))
}

/// Puts what other applications can take in the drag's `package`. The data itself stays
/// in `naui_core`; `None` is a drag that only reorders.
///
/// Only copying is offered: with moving allowed, Explorer would take the file itself
/// away when it is dropped on the same drive.
pub(crate) fn fill(package: &DataPackage, data: Option<&DragData>) -> windows_core::Result<()> {
    package.SetRequestedOperation(DataPackageOperation::Copy)?;
    let mark = PropertyValue::CreateString(&HSTRING::from("rows"))?;
    package.SetData(&row_format(), &mark)?;
    let Some(data) = data else {
        return Ok(());
    };
    if let Some(text) = &data.text {
        package.SetText(&HSTRING::from(text))?;
    }
    if !data.files.is_empty() {
        let paths: Vec<HSTRING> = data
            .files
            .iter()
            .map(|path| HSTRING::from(path.as_os_str()))
            .collect();
        // `StorageFile` は非同期でしか作れないので、求められたときに用意する。
        let provider = DataProviderHandler::new(move |request| {
            if let Some(request) = request.as_ref() {
                provide_files(request.clone(), paths.clone())?;
            }
            Ok(())
        });
        package.SetDataProvider(&StandardDataFormats::StorageItems()?, &provider)?;
    }
    Ok(())
}

/// Answers a request for the files, on a thread of its own: opening them must not hold
/// up the UI thread.
fn provide_files(request: DataProviderRequest, paths: Vec<HSTRING>) -> windows_core::Result<()> {
    let deferral = request.GetDeferral()?;
    std::thread::spawn(move || {
        let items: Vec<Option<IStorageItem>> = paths
            .iter()
            .filter_map(|path| storage_item(path).ok())
            .map(Some)
            .collect();
        if !items.is_empty() {
            let _ = request.SetData(&IIterable::<IStorageItem>::from(items));
        }
        let _ = deferral.Complete();
    });
    Ok(())
}

/// The file or folder at `path`. Blocks, so never on the UI thread.
fn storage_item(path: &HSTRING) -> windows_core::Result<IStorageItem> {
    match StorageFile::GetFileFromPathAsync(path).and_then(|file| file.join()) {
        Ok(file) => file.cast(),
        Err(_) => StorageFolder::GetFolderFromPathAsync(path)?.join()?.cast(),
    }
}

// ------------------------------------------------------------------ 受ける側

/// Whether the drag is one of naui's rows, from this app. Such drags are not file drops
/// even when they carry files.
pub(crate) fn carries_rows(args: &DragEventArgs) -> bool {
    args.DataView()
        .and_then(|view| view.Contains(&row_format()))
        .unwrap_or(false)
}

/// Who takes the drag under way.
enum Taker {
    Rows(Landing),
    Widget(Rc<DataDrop>, DragData),
}

/// From the element at `at` outward, the first that takes the drag under way, and the
/// first list or tree that may take it somewhere (it scrolls, though it may refuse this
/// very place).
fn find(at: &At) -> (Option<Rc<dyn RowTarget>>, Option<Taker>) {
    let mut hovered = None;
    let mut current = at.element.cast::<DependencyObject>().ok();
    while let Some(object) = current {
        let rows = ROWS.with(|rows| lookup(rows, &object));
        if let Some(rows) = rows.filter(|rows| rows.takes_part()) {
            let landing = rows.landing(at);
            hovered.get_or_insert(rows);
            if let Some(landing) = landing {
                return (hovered, Some(Taker::Rows(landing)));
            }
        }
        if let Some(taker) = widget_taking(&object) {
            return (hovered, Some(taker));
        }
        current = parent(&object);
    }
    (hovered, None)
}

/// The widget at `object` itself, if its `on_drop` accepts the drag under way.
fn widget_taking(object: &DependencyObject) -> Option<Taker> {
    let slot = WIDGETS.with(|widgets| lookup(widgets, object))?;
    let data = active_drag_data()?;
    slot.accepts(&data, &())
        .then_some(Taker::Widget(slot, data))
}

/// The drag of rows is over `root`. Returns whether it can be dropped where the pointer
/// is.
pub(crate) fn over(root: &UIElement, hwnd: HWND) -> bool {
    let Some(at) = At::new(root, hwnd) else {
        leave();
        return false;
    };
    let taken = look(&at, hwnd);
    HOVER.with_borrow_mut(|hover| {
        if let Some(hover) = hover {
            hover.told = Instant::now();
        }
    });
    taken
}

/// Shows where the drag of rows would land at `at`. Returns whether it can be dropped
/// there.
fn look(at: &At, hwnd: HWND) -> bool {
    let (hovered, taker) = find(at);
    match hovered {
        Some(target) => {
            hover(target, at, hwnd);
            // 断った場所や、外側のウィジェットが受けるときは、行の間に印を出さない。
            let mark = match &taker {
                Some(Taker::Rows(landing)) => landing.mark.as_ref(),
                _ => None,
            };
            show_mark(mark);
        }
        None => leave(),
    }
    taker.is_some()
}

/// Drops the drag of rows where the pointer is. Returns whether something takes it.
pub(crate) fn drop_rows(root: &UIElement, hwnd: HWND) -> bool {
    let taker = At::new(root, hwnd).and_then(|at| find(&at).1);
    leave();
    let Some(taker) = taker else {
        return false;
    };
    finish_active_drag();
    after_event(move || match taker {
        Taker::Rows(landing) => (landing.drop)(),
        Taker::Widget(slot, data) => {
            slot.deliver(&data, &());
        }
    });
    true
}

/// Drops `data` onto the widget whose element is `element`. For `drop_data`.
pub(crate) fn drop_data(element: &UIElement, data: &DragData) -> bool {
    // 入力欄への本物のドロップは文字として入り、`on_drop` へは届かない。
    if element.cast::<TextBox>().is_ok()
        || element.cast::<PasswordBox>().is_ok()
        || element.cast::<AutoSuggestBox>().is_ok()
        || element.cast::<NumberBox>().is_ok()
        || element
            .cast::<ComboBox>()
            .and_then(|combo| combo.IsEditable())
            .unwrap_or(false)
    {
        return false;
    }
    with_active_drag(data, || {
        let mut current = element.cast::<DependencyObject>().ok();
        while let Some(object) = current {
            if let Some(Taker::Widget(slot, data)) = widget_taking(&object) {
                finish_active_drag();
                return slot.deliver(&data, &());
            }
            current = parent(&object);
        }
        false
    })
}

/// Runs `f` on the UI thread once the current event is over.
fn after_event(f: impl FnOnce() + 'static) {
    let Ok(queue) = DispatcherQueue::GetForCurrentThread() else {
        return;
    };
    let work = UiThreadCell::new(Some(f));
    let handler = DispatcherQueueHandler::new(move || {
        if let Some(f) = work.try_with_mut(Option::take).flatten() {
            f();
        }
        Ok(())
    });
    let _ = queue.TryEnqueue(&handler);
}

// ---------------------------------------------------------- 上にいる間の世話

/// The drag is over the rows of `target`.
fn hover(target: Rc<dyn RowTarget>, at: &At, hwnd: HWND) {
    let stays = HOVER.with_borrow_mut(|hover| match hover {
        Some(hover) if Rc::ptr_eq(&hover.target, &target) => {
            hover.place = at.point;
            true
        }
        _ => false,
    });
    if stays {
        return;
    }
    leave();
    let timer = start_timer();
    HOVER.set(Some(Hover {
        target,
        root: at.root.clone(),
        hwnd,
        mark: None,
        timer,
        told: Instant::now(),
        place: at.point,
    }));
}

/// The drag is not over a list or a tree any more: takes the mark away and stops the
/// timer.
pub(crate) fn leave() {
    let Some(hover) = HOVER.take() else {
        return;
    };
    if let Some(timer) = &hover.timer {
        let _ = timer.Stop();
    }
    if let Some(mark) = &hover.mark {
        remove_mark(&hover.root, mark);
    }
    hover.target.leave();
}

fn start_timer() -> Option<DispatcherQueueTimer> {
    let timer = DispatcherQueue::GetForCurrentThread()
        .and_then(|queue| queue.CreateTimer())
        .ok()?;
    let tick = TypedEventHandler::<DispatcherQueueTimer, IInspectable>::new(|_, _| {
        tick();
        Ok(())
    });
    timer
        .SetInterval(TimeSpan {
            // 100 ナノ秒単位。
            Duration: TICK.as_millis() as i64 * 10_000,
        })
        .and_then(|()| timer.SetIsRepeating(true))
        .and_then(|()| timer.Tick(&tick))
        .and_then(|_| timer.Start())
        .ok()?;
    Some(timer)
}

/// Looks after the rows under a drag that may be resting, or that has moved without a
/// `DragOver`.
fn tick() {
    let state = HOVER.with_borrow(|hover| {
        let hover = hover.as_ref()?;
        Some((
            hover.target.clone(),
            hover.root.clone(),
            hover.hwnd,
            hover.told.elapsed(),
            hover.place,
        ))
    });
    let Some((target, root, hwnd, silence, place)) = state else {
        return;
    };
    let at = At::new(&root, hwnd).filter(|at| {
        target
            .frame()
            .is_some_and(|frame| is_within(&at.element, &frame))
    });
    // 別の窓が重なった所へ出ても、根には何も届かない。
    let covered = silence > SILENCE && !is_window_under_pointer(hwnd);
    let Some(at) = at.filter(|_| !covered && target.takes_part()) else {
        leave();
        return;
    };
    if target.rest(&at, TICK) || at.point != place {
        look(&at, hwnd);
    }
}

fn is_window_under_pointer(hwnd: HWND) -> bool {
    let mut point = POINT::default();
    // SAFETY: 書き込み先として手元の POINT を渡し、得た窓の最上位の窓を尋ねるだけ。
    unsafe {
        GetCursorPos(&mut point).is_ok() && GetAncestor(WindowFromPoint(point), GA_ROOT) == hwnd
    }
}

/// Shows the mark over the hovered rows, or takes it away.
fn show_mark(mark: Option<&Mark>) {
    let Some((root, frame, previous)) = HOVER.with_borrow_mut(|hover| {
        let hover = hover.as_mut()?;
        Some((hover.root.clone(), hover.target.frame(), hover.mark.take()))
    }) else {
        return;
    };
    let shown = mark.zip(frame).and_then(|(mark, frame)| {
        let border = match previous.clone() {
            Some(border) => border,
            None => new_mark(&root)?,
        };
        place_mark(&border, mark, &visible_bounds(&frame, &root)?);
        Some(border)
    });
    if let (None, Some(previous)) = (&shown, &previous) {
        remove_mark(&root, previous);
    }
    HOVER.with_borrow_mut(|hover| {
        if let Some(hover) = hover {
            hover.mark = shown;
        }
    });
}

/// Adds a mark to the root. Marks are drawn above everything else in the window.
fn new_mark(root: &UIElement) -> Option<Border> {
    let mark = XamlReader::Load(&HSTRING::from(MARK_XAML))
        .and_then(|mark| mark.cast::<Border>())
        .ok()?;
    root.cast::<XamlGrid>()
        .and_then(|root| root.Children())
        .and_then(|children| children.Append(&mark))
        .ok()?;
    Some(mark)
}

fn remove_mark(root: &UIElement, mark: &Border) {
    let children = root.cast::<XamlGrid>().and_then(|root| root.Children());
    let (Ok(children), Ok(mark)) = (children, mark.cast::<UIElement>()) else {
        return;
    };
    let mut index = 0;
    if children.IndexOf(&mark, &mut index).unwrap_or(false) {
        let _ = children.RemoveAt(index);
    }
}

/// `element`'s bounds in the root's coordinates.
fn visible_bounds(element: &UIElement, root: &UIElement) -> Option<Rect> {
    let size = element.cast::<FrameworkElement>().ok()?;
    let rect = Rect {
        X: 0.0,
        Y: 0.0,
        Width: size.ActualWidth().ok()? as f32,
        Height: size.ActualHeight().ok()? as f32,
    };
    element
        .TransformToVisual(root)
        .and_then(|transform| transform.TransformBounds(rect))
        .ok()
}

/// Moves the mark into place, kept inside `bounds`.
fn place_mark(border: &Border, mark: &Mark, bounds: &Rect) {
    let rect = match mark {
        Mark::Line(rect) => Rect {
            Y: rect.Y - LINE / 2.0,
            Height: LINE,
            ..*rect
        },
        Mark::Row(rect) => *rect,
    };
    let bottom_edge = bounds.Y + bounds.Height;
    let left = rect.X.max(bounds.X);
    let right = (rect.X + rect.Width).min(bounds.X + bounds.Width);
    let top = rect.Y.clamp(bounds.Y, (bottom_edge - LINE).max(bounds.Y));
    let bottom = (rect.Y + rect.Height).min(bottom_edge).max(top + LINE);
    let _ = border.SetMargin(Thickness {
        Left: f64::from(left),
        Top: f64::from(top),
        Right: 0.0,
        Bottom: 0.0,
    });
    let _ = border.SetWidth(f64::from((right - left).max(0.0)));
    let _ = border.SetHeight(f64::from(bottom - top));
}

/// Scrolls `scroll` while a drag is held near its top or bottom edge. Returns whether it
/// moved.
pub(crate) fn scroll_near_edges(scroll: &ScrollViewer, at: &At, elapsed: Duration) -> bool {
    let moved = || {
        let y = f64::from(at.within(&scroll.cast().ok()?)?.Y);
        let viewport = scroll.ViewportHeight().ok()?;
        let speed = naui_core::drag_scroll_speed(y, viewport);
        let current = scroll.VerticalOffset().ok()?;
        let furthest = scroll.ScrollableHeight().ok()?;
        let offset = (current + speed * elapsed.as_secs_f64()).clamp(0.0, furthest.max(0.0));
        if (offset - current).abs() < 0.1 {
            return None;
        }
        scroll_to(scroll, offset).ok()
    };
    moved().is_some()
}

/// Moves the vertical scroll without animation.
pub(crate) fn scroll_to(scroll: &ScrollViewer, offset: f64) -> windows_core::Result<()> {
    let offset =
        PropertyValue::CreateDouble(offset)?.cast::<windows::Foundation::IReference<f64>>()?;
    scroll.ChangeViewWithOptionalAnimation(None, &offset, None, true)?;
    Ok(())
}
