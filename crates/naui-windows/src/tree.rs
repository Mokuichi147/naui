//! Trees (WinUI 3).
//!
//! WinUI's standard `TreeView` is used as is. Items are mapped to `TreeViewNode`s
//! and handed over as a tree, so indentation, expander chevrons, keyboard navigation
//! and the selection look are all owned by WinUI. Only the collapsed chevron is
//! turned to point left in a right-to-left layout, where WinUI keeps it pointing
//! right ([`RTL_COLLAPSED_GLYPH_SETTER`]).
//!
//! | Part | Built from |
//! | --- | --- |
//! | Frame | A `Border` with the same color and rounded corners as `List` |
//! | Row content | Built elements put in `TreeViewNode.Content`, shown with an `ItemTemplate` |
//! | Indentation and expansion | `TreeView` (notified through `Expanding` / `Collapsed`) |
//! | Selection | The `TreeView`'s `SelectedNode` (notified through `SelectionChanged`) |
//!
//! Scrolling is owned by the `TreeView` itself (unlike `List`, it cannot be
//! entrusted to an outer `ScrollViewer`: the inner list lays out only as many rows
//! as fit its given height, so entrusting it outward would cut it off instead of
//! growing). For the window-wide wheel helper (`crate::layout`), the `ScrollViewer`
//! inside the template is found and registered.
//!
//! naui's [`TreeItem::enabled`] has no WinUI counterpart (disabling a
//! `TreeViewItem` also prevents expanding it for branches). So **the text is dimmed
//! and a cover that absorbs presses is laid over the row's content**. The cover
//! covers only what is right of the expander chevron, so branches that cannot be
//! selected can still be expanded.
//!
//! `TreeView`'s multiple selection is check boxes that also select a branch's
//! descendants, which is not what naui's multiple selection means. With
//! [`SelectionMode::Multiple`] the frame holds a `ListView` laid out as a tree instead
//! ([`multi`]).
//!
//! **Only what is needed is built.** The nodes inside a branch are made when it is first
//! expanded (`HasUnrealizedChildren` shows the chevron until then). WinUI makes the
//! `TreeViewItem`s for the rows on screen only, but the content on a node is ours, so with
//! more than [`ROW_WINDOW_THRESHOLD`] items a node holds an empty slot instead, filled when
//! WinUI puts the slot on screen (`Loading`) and emptied when it takes it off
//! (`Unloaded`). The rows of the multiple selection surface work the same way.
//!
//! Items made from widgets ([`TreeRow`]) follow the same rules as `List` rows: the tree
//! takes each widget that has no parent (or is in one of its rows) when it is handed
//! over, and puts it in a holder of its own (a transparent `Grid`) when the rows are
//! built, only while nothing else holds it. Before building again, in either surface,
//! the holders let go of their widgets, since an element can be in only one parent.
//! Controls inside a row take their own presses and keys, as in `List`; the holder
//! keeps taps on them and the movement keys typed in a text field from the row.
//!
//! Dragging items is in [`drag`]. `TreeView`'s own reordering is always off, because it
//! moves the nodes without telling which items may go where.

mod drag;
mod multi;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use naui_core::{
    DragData, Result, SelectionMode, TreeDragging, TreeItem, TreeMove, TreePosition, TreeRowSource,
    ROW_WINDOW_THRESHOLD,
};
use naui_winui3::Microsoft::UI::Dispatching::{DispatcherQueue, DispatcherQueueHandler};
use naui_winui3::Microsoft::UI::Xaml::Controls::{
    Border, FontIcon, Grid as XamlGrid, ListViewBase, PasswordBox, TextBox, TreeView,
    TreeViewCollapsedEventArgs, TreeViewExpandingEventArgs, TreeViewNode,
    TreeViewSelectionChangedEventArgs, TreeViewSelectionMode,
};
use naui_winui3::Microsoft::UI::Xaml::Input::{
    DoubleTappedEventHandler, KeyEventHandler, PointerEventHandler, TappedEventHandler,
};
use naui_winui3::Microsoft::UI::Xaml::Markup::XamlReader;
use naui_winui3::Microsoft::UI::Xaml::Media::VisualTreeHelper;
use naui_winui3::Microsoft::UI::Xaml::{
    DataTemplate, DependencyObject, FrameworkElement, ResourceDictionary, RoutedEventHandler,
    Style, UIElement,
};
use windows::Foundation::{PropertyValue, TypedEventHandler};
use windows::System::VirtualKey;
use windows_core::{IInspectable, Interface, HSTRING};

use crate::layout::ListScrollTarget;
use crate::list::{
    hold_unselectable_press, item_content, name_tree_view_row_on_load,
    pass_tree_view_row_drags_on_load, pressed_on_control, transparent_grid, SelectionHandler,
};
use crate::to_error;
use crate::ui_thread::{HandlerCell, UiThreadCell};
use crate::widgets::{impl_widget, Widget};

/// The themed frame. The color and rounded corners are the same as `List`'s frame
/// (`crate::list`).
const SURFACE_XAML: &str = r##"<Border
    xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"
    Background="{ThemeResource ControlFillColorDefaultBrush}"
    BorderBrush="{ThemeResource ControlStrokeColorDefaultBrush}"
    BorderThickness="1"
    CornerRadius="{ThemeResource ControlCornerRadius}"
    Padding="4">
    <TreeView Background="Transparent"/>
</Border>"##;

/// A `Style` for placing a row's content across the row's full width.
///
/// WinUI's `TreeViewItem` binds the content's horizontal position to
/// `HorizontalContentAlignment` (the default template's `ContentPresenter` has
/// `HorizontalAlignment="{TemplateBinding HorizontalContentAlignment}"`). By default
/// it spreads only to the content's width, and the text does not use the rest of the
/// row's width. As with `List` and `Table` rows, it is set to `Stretch`.
///
/// `x:Key` must be the same string as [`ITEM_STYLE_KEY`]. In a right-to-left layout
/// [`RTL_COLLAPSED_GLYPH_SETTER`] goes in before `</Style>`.
const ITEM_STYLE_XAML: &str = r##"<ResourceDictionary
    xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"
    xmlns:x="http://schemas.microsoft.com/winfx/2006/xaml">
    <Style x:Key="NauiTreeItemStyle" TargetType="TreeViewItem">
        <Setter Property="HorizontalContentAlignment" Value="Stretch"/>
    </Style>
</ResourceDictionary>"##;

const ITEM_STYLE_KEY: &str = "NauiTreeItemStyle";

/// The chevron of a collapsed branch in a right-to-left layout: pointing left
/// (`ChevronLeft`).
///
/// `TreeViewItem` draws its `CollapsedGlyph` (`\u{E76C}`, pointing right) in a
/// `TextBlock`, and XAML does not mirror a private use glyph under a right-to-left
/// `FlowDirection`, so WinUI's `TreeView` keeps pointing right there. naui points it
/// along the reading direction instead, as the multiple selection surface
/// ([`multi`]) and the breadcrumbs' separator do. The expanded glyph points down and
/// stays.
const RTL_COLLAPSED_GLYPH_SETTER: &str =
    r##"<Setter Property="CollapsedGlyph" Value="&#xE76B;"/>"##;

/// The row style's XAML for the given direction.
fn item_style_xaml(rtl: bool) -> String {
    match rtl {
        true => ITEM_STYLE_XAML.replacen(
            "</Style>",
            &format!("{RTL_COLLAPSED_GLYPH_SETTER}\n    </Style>"),
            1,
        ),
        false => ITEM_STYLE_XAML.to_owned(),
    }
}

/// The `DataTemplate` applied to rows.
///
/// It just shows the element put on the node ([`TreeViewNode::Content`]) as is.
/// Without it, WinUI would try to turn the node itself into text and list type names.
const ITEM_TEMPLATE_XAML: &str = r##"<DataTemplate
    xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation">
    <ContentPresenter Content="{Binding Content}"/>
</DataTemplate>"##;

/// The opacity of the text of rows that cannot be selected. The same as `List`'s
/// disabled rows.
const DISABLED_OPACITY: f64 = 0.4;

/// The cover wrapping the content of rows that cannot be selected.
///
/// Even when transparent, being filled gives it a hit area, so it absorbs presses
/// across the full row width. The chevron is on the `TreeViewItem` side, outside
/// this cover, so branches that cannot be selected can still be expanded.
const BLOCKER_XAML: &str = r##"<Grid
    xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"
    Background="Transparent"
    HorizontalAlignment="Stretch" VerticalAlignment="Stretch"/>"##;

/// The widgets of items made from [`TreeRow`]s, by path.
type Contents = HashMap<Vec<usize>, Rc<dyn Widget>>;

/// What this tree made for one row, in either surface.
#[derive(Default)]
struct RowCell {
    /// The slot that stands for the row's content while the content may come and go. Not
    /// used for content that stays, that is, with few items and no builder.
    slot: Option<XamlGrid>,
    /// Whether the slot has its content now.
    filled: bool,
    /// The holder a widget is in. It lets go of the widget before the row is built again,
    /// since an element can be in only one parent.
    holder: Option<XamlGrid>,
    /// The chevron of a branch in the multiple selection surface.
    glyph: Option<FontIcon>,
    /// The widget a builder made, which nobody else holds.
    kept: Option<Rc<dyn Widget>>,
}

/// The nodes made so far: the roots, and what is inside the branches expanded at least
/// once.
#[derive(Default)]
struct Nodes {
    by_path: HashMap<Vec<usize>, TreeViewNode>,
    /// The paths by the identity of the node ([`node_key`]), to look up the node of a
    /// notification.
    by_key: HashMap<usize, Vec<usize>>,
    /// The branches whose children have nodes.
    realized: HashSet<Vec<usize>>,
}

/// The identity of a node.
fn node_key(node: &TreeViewNode) -> usize {
    node.cast::<windows_core::IUnknown>()
        .map_or(0, |unknown| unknown.as_raw() as usize)
}

/// One item to put in a tree, with a widget as its content.
///
/// [`TreeItem`] is a convenience API for trees that need only strings. To combine
/// icons, several labels, check boxes, buttons and so on, build the content with
/// `Grid` / `Stack` and wrap it in this type.
///
/// ```no_run
/// # use naui_windows::{TreeRow, Widget};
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

/// The notification receiving the path of the expanded or collapsed branch and
/// whether it expanded.
type ExpandCallback = dyn FnMut(&[usize], bool);

/// The handler notified when expansion changes.
///
/// WinRT delegates require `Send + Sync`, so it is placed in a `UiThreadCell`. The
/// closure is taken out only for the duration of the call, so operating on the same
/// tree from inside the notification does not double-borrow.
#[derive(Clone)]
struct ExpandHandler(HandlerCell<ExpandCallback>);

impl ExpandHandler {
    fn new() -> Self {
        Self(Arc::new(UiThreadCell::new(None)))
    }

    fn set(&self, f: impl FnMut(&[usize], bool) + 'static) {
        self.0.with_mut(|slot| *slot = Some(Box::new(f)));
    }

    fn emit(&self, path: &[usize], expanded: bool) {
        let Some(mut f) = self.0.with_mut(|slot| slot.take()) else {
            return;
        };
        f(path, expanded);
        self.0.with_mut(|slot| {
            if slot.is_none() {
                *slot = Some(f);
            }
        });
    }
}

struct TreeInner {
    native: Border,
    tree_view: TreeView,
    /// The registration with the wheel helper. It cannot be made until the template's
    /// `ScrollViewer` appears, so it waits for `Loaded`.
    wheel: RefCell<Option<Rc<ListScrollTarget>>>,
    /// The destination of a [`Tree::scroll_to_item`] requested before showing. Scrolled
    /// to on `Loaded`, when the inner list is assembled.
    pending_scroll: RefCell<Option<Vec<usize>>>,
    items: RefCell<Rc<Vec<TreeItem>>>,
    /// Where the content of the rows comes from: the items' text or widgets.
    rows: TreeRowSource<Rc<dyn Widget>>,
    /// Whether the rows' content is built only while on screen, because there are many.
    lazy: Cell<bool>,
    /// Whether the app's function is building a row right now, possibly in the middle of
    /// WinUI's layout. The rows are not replaced under it ([`Tree::show_items_later`]).
    building: Cell<bool>,
    /// Whether showing the items anew waits for the current event to be over.
    show_queued: Cell<bool>,
    /// Whether the frame holds the multiple selection surface now.
    shows_multi: Cell<bool>,
    /// The widgets this tree took when they were handed over ([`Tree::set_rows`]), by
    /// [`crate::layout::element_key`]. Only these are placed, and only while this tree
    /// is the last to have taken them and nothing holds them.
    taken: RefCell<HashSet<usize>>,
    /// What was made for the rows, in the surface shown now, by path.
    cells: RefCell<HashMap<Vec<usize>, RowCell>>,
    nodes: RefCell<Nodes>,
    /// The items remembered as expanded. Those inside collapsed branches remain too.
    ///
    /// WinUI holds the same state, but this one is used **to decide whether to send a
    /// notification**. Matching what we wrote ourselves against what arrived from user
    /// actions prevents notifying twice for the same expansion.
    expanded: RefCell<HashSet<Vec<usize>>>,
    /// The selected items, normalized ([`SelectionMode::normalize_paths`]). Those
    /// inside collapsed branches remain too. At most one with single selection.
    selected: RefCell<Vec<Vec<usize>>>,
    mode: Cell<SelectionMode>,
    /// The `ListView` used for multiple selection ([`multi`]). Created the first time
    /// multiple selection is chosen.
    multi: RefCell<Option<multi::MultiView>>,
    handler: SelectionHandler,
    expand: ExpandHandler,
    /// Dragging the items, and what is dropped among them.
    drag: TreeDragging,
    /// The collapsed branch a drag rests on, and for how long.
    resting: RefCell<Option<(Vec<usize>, Duration)>>,
    /// The list inside the `TreeView` whose drags are watched.
    watched_list: RefCell<Option<ListViewBase>>,
    /// Stops notifications only while selection or expansion is being changed from
    /// code.
    silent: Rc<Cell<bool>>,
    /// State for the window-wide wheel helper to choose this ScrollViewer.
    hovered: Arc<UiThreadCell<usize>>,
}

/// A list whose nested items can be expanded and collapsed (TreeView).
///
/// Items are referred to by the sequence of child indices from the root (a path).
/// `[0, 2]` is "the third child of the first root", and an empty path means "no
/// selection".
///
/// To fix its height regardless of the number of rows, specify it with
/// `set_sizing`.
#[derive(Clone)]
pub struct Tree(Rc<TreeInner>);
impl_widget!(Tree, native);

impl Tree {
    pub(crate) fn new() -> Result<Self> {
        let (native, tree_view) = build_surface()?;
        tree_view
            .SetSelectionMode(TreeViewSelectionMode::Single)
            .map_err(|e| to_error("set the tree selection mode", e))?;
        match item_template() {
            Ok(template) => tree_view
                .SetItemTemplate(&template)
                .map_err(|e| to_error("set the tree row template", e))?,
            // 読めなくても動きは保てるので、見た目を諦めて先へ進む。
            Err(error) => {
                eprintln!("naui-windows: failed to create the tree row template: {error}")
            }
        }
        let hovered = Arc::new(UiThreadCell::new(0));

        let this = Self(Rc::new(TreeInner {
            native,
            tree_view,
            wheel: RefCell::new(None),
            pending_scroll: RefCell::new(None),
            items: RefCell::default(),
            rows: TreeRowSource::default(),
            lazy: Cell::new(false),
            building: Cell::new(false),
            show_queued: Cell::new(false),
            shows_multi: Cell::new(false),
            taken: RefCell::new(HashSet::new()),
            cells: RefCell::default(),
            nodes: RefCell::default(),
            expanded: RefCell::new(HashSet::new()),
            selected: RefCell::new(Vec::new()),
            mode: Cell::new(SelectionMode::Single),
            multi: RefCell::new(None),
            handler: SelectionHandler::new(),
            expand: ExpandHandler::new(),
            drag: TreeDragging::default(),
            resting: RefCell::new(None),
            watched_list: RefCell::new(None),
            silent: Rc::new(Cell::new(false)),
            hovered,
        }));

        this.install_selection_handler()?;
        this.install_expand_handlers()?;
        this.install_pointer_handlers()?;
        this.install_wheel_target()?;
        this.apply_draggable();
        Ok(this)
    }

    /// Rebuilds the items. Paths change meaning, so the selection is cleared.
    ///
    /// Expansion returns to what [`TreeItem::expanded`] says.
    pub fn set_items(&self, items: &[TreeItem]) {
        self.0.taken.borrow_mut().clear();
        self.0.rows.set_text();
        self.load(items);
    }

    /// Rebuilds the items with widgets as their content. Paths change meaning, so the
    /// selection is cleared.
    ///
    /// Expansion returns to what [`TreeRow::expanded`] says. Each widget is put in its row
    /// when the row is built: when its branch is first expanded, and with many items when
    /// it comes on screen. A widget still in another container is not taken: its row stays
    /// empty, also after that container lets go of it, until it is given again. A widget already in one of this tree's rows can be given
    /// again. To give one to another container, replace this tree's items first.
    pub fn set_rows(&self, rows: &[TreeRow]) {
        let mut contents = Contents::new();
        TreeRow::collect(rows, &mut Vec::new(), &mut contents);
        self.take(&contents);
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
    /// # use naui_windows::{Tree, TreeRow, Ui};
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
        self.0.taken.borrow_mut().clear();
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
        if !self.0.rows.is_built() {
            return;
        }
        if self.0.building.get() {
            self.show_items_later();
            return;
        }
        let generation = self.0.rows.generation();
        let filled: Vec<Vec<usize>> = self
            .0
            .cells
            .borrow()
            .iter()
            .filter(|(_, cell)| cell.filled)
            .map(|(path, _)| path.clone())
            .collect();
        for path in filled {
            // 閉じた枝の行の `Unloaded` は、遅れて届くことがある。もう画面に無い行は
            // 組み直さずに、ここで手放す。
            let gone = |slot: XamlGrid| !slot.IsLoaded().unwrap_or(false);
            if !self.is_path_shown(&path) && self.slot_of(&path).is_some_and(gone) {
                self.empty_slot(&path);
                continue;
            }
            self.fill_slot(&path);
            // 組み立てる関数の中で差し替えられたら、残りはもう古い。
            if self.0.rows.generation() != generation {
                return;
            }
        }
    }

    /// Replaces the items and shows them anew. Where their content comes from has been
    /// set already.
    fn load(&self, items: &[TreeItem]) {
        *self.0.items.borrow_mut() = Rc::new(items.to_vec());
        self.0.selected.borrow_mut().clear();
        let mut expanded = HashSet::new();
        TreeItem::walk(items, |path, item| {
            if item.expanded && !item.is_leaf() {
                expanded.insert(path.to_vec());
            }
        });
        *self.0.expanded.borrow_mut() = expanded;
        self.show_items();
    }

    /// Builds the surface for the selection mode from the items, the expansion and the
    /// selection remembered here.
    fn show_items(&self) {
        // 行を組み立てている間は、WinUI がその行を並べている途中のことがある。
        if self.0.building.get() {
            self.show_items_later();
            return;
        }
        let multi = self.is_multi();
        let switched = match self.0.shows_multi.replace(multi) != multi {
            true if multi => self.enter_multi(),
            true => {
                self.leave_multi();
                Ok(())
            }
            false => Ok(()),
        };
        self.0.lazy.set(self.len() > ROW_WINDOW_THRESHOLD);
        let built = switched.and_then(|()| match multi {
            true => self.multi_rebuild(),
            false => self.rebuild(),
        });
        if let Err(error) = built {
            eprintln!("naui-windows: failed to build the tree: {error}");
        }
    }

    /// Shows the items anew once the current event is over.
    fn show_items_later(&self) {
        if self.0.show_queued.replace(true) {
            return;
        }
        self.later(|tree| {
            tree.0.show_queued.set(false);
            tree.show_items();
        });
    }

    /// Runs `f` once the current event is over.
    fn later(&self, f: impl FnOnce(&Tree) + 'static) {
        let Ok(queue) = DispatcherQueue::GetForCurrentThread() else {
            return;
        };
        let state = UiThreadCell::new(Some((Rc::downgrade(&self.0), f)));
        let work = DispatcherQueueHandler::new(move || {
            if let Some((weak, f)) = state.try_with_mut(Option::take).flatten() {
                if let Some(inner) = weak.upgrade() {
                    f(&Tree(inner));
                }
            }
            Ok(())
        });
        let _ = queue.TryEnqueue(&work);
    }

    /// The total number of items, descendants included.
    pub fn len(&self) -> usize {
        TreeItem::count(&self.0.items.borrow())
    }

    /// The items, to go through while the app's code may replace them.
    fn items(&self) -> Rc<Vec<TreeItem>> {
        self.0.items.borrow().clone()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Switches between single and multiple selection. The selection is cleared
    /// without notifying.
    ///
    /// Multiple selection lays the tree out in a `ListView` with Ctrl / Shift
    /// selection instead of the `TreeView` ([`Tree::native_list_view`]), because the
    /// `TreeView`'s own multiple selection also selects a branch's descendants.
    /// Switching back shows the `TreeView` again.
    pub fn set_selection_mode(&self, mode: SelectionMode) {
        let was_multi = self.is_multi();
        self.0.mode.set(mode);
        self.0.selected.borrow_mut().clear();
        if was_multi != self.is_multi() || self.0.building.get() {
            self.show_items();
        }
        if self.0.building.get() {
            return;
        }
        match self.is_multi() {
            true => self.multi_write_selection(),
            false => self.write_native_selection(None),
        }
    }

    pub fn selection_mode(&self) -> SelectionMode {
        self.0.mode.get()
    }

    /// The path of the first selected item. `None` if nothing is selected.
    pub fn selected(&self) -> Option<Vec<usize>> {
        self.0.selected.borrow().first().cloned()
    }

    /// The paths of the selected items in the order the tree shows them, including
    /// items hidden inside collapsed branches.
    pub fn selection(&self) -> Vec<Vec<usize>> {
        self.0.selected.borrow().clone()
    }

    /// Scrolls until the item at `path` is visible. The selection does not change.
    ///
    /// If it is inside a collapsed branch, its ancestors are expanded first (as with
    /// [`set_selected`](Self::set_selected), expansion is not notified). If it is
    /// already visible nothing moves. Does nothing for a path that does not exist. When
    /// called before showing, it scrolls once shown.
    pub fn scroll_to_item(&self, path: &[usize]) {
        if TreeItem::at(&self.0.items.borrow(), path).is_none() {
            return;
        }
        if self.0.building.get() {
            let path = path.to_vec();
            self.later(move |tree| tree.scroll_to_item(&path));
            return;
        }
        // 開くと WinUI が開閉を知らせてくるので、ここでは通知を止める。
        self.without_notifying(|this| {
            this.write_expanded(&path[..path.len().saturating_sub(1)], true)
        });
        if self.is_multi() {
            self.multi_scroll_to(path);
            return;
        }
        let Some(node) = self.node_at(path) else {
            return;
        };
        // 行の要素は見えている辺りの分しか作られない (仮想化) ので、要素では
        // なく、テンプレートの中の一覧 (`TreeViewList`) へ節そのものを渡して
        // 送らせる。一覧の項目は開いている節を平らに並べたものなので、祖先を
        // 開いた後なら節が入っている。既定の寄せ方は List と同じく「見えて
        // いれば動かさず、近いほうの端」。
        match crate::layout::descendant_of_type::<_, ListViewBase>(&self.0.tree_view) {
            Some(list) => {
                let _ = list.ScrollIntoView(&node);
            }
            // 中の一覧は `Loaded` まで組み上がらない。そこで送る。
            None => *self.0.pending_scroll.borrow_mut() = Some(path.to_vec()),
        }
    }

    /// Selects one item without notifying.
    ///
    /// Passing an unselectable item or a path that does not exist clears the
    /// selection. Items inside a collapsed branch are selected after their ancestors
    /// are expanded so they become visible.
    pub fn set_selected(&self, path: &[usize]) {
        self.write_selection(&[path.to_vec()]);
    }

    /// Replaces the selection without notifying. Paths that cannot be selected are
    /// left out, and the branches holding the rest are expanded.
    pub fn set_selection(&self, paths: &[Vec<usize>]) {
        self.write_selection(paths);
    }

    /// Clears the selection without notifying.
    pub fn clear_selection(&self) {
        self.write_selection(&[]);
    }

    /// Selects one item through the same path as a user's selection (notifies).
    pub fn select(&self, path: &[usize]) {
        self.select_many(&[path.to_vec()]);
    }

    /// Replaces the selection through the same path as a user's selection
    /// (notifies).
    pub fn select_many(&self, paths: &[Vec<usize>]) {
        self.write_selection(paths);
        // 同じ行を選び直すと `SelectionChanged` は起きないため、
        // 通知の回数をそろえてここで 1 回だけ出す。
        let actual = self.selected().unwrap_or_default();
        self.0.handler.emit(&actual);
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
        self.write_expanded(path, expanded);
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
        self.set_all(true);
    }

    /// Collapses every branch without notifying.
    pub fn collapse_all(&self) {
        self.set_all(false);
    }

    /// Called with the item's path and its new state when its expansion changes.
    pub fn on_expand(&self, f: impl FnMut(&[usize], bool) + 'static) {
        self.0.expand.set(f);
    }

    /// Lets the user move the items by dragging them within this tree: to another place
    /// among their siblings, or into another branch. Off by default.
    ///
    /// The rows are dragged with WinUI's own item drag, which collapses the branch being
    /// dragged ([`Tree::on_expand`] is called), except with multiple selection. The user
    /// drags an item, or the selection when the item pressed is selected. Near the edge
    /// of a row the items land beside it, where a line in the accent color is drawn, and
    /// in the middle **into** it, after its last child, where the row is framed. The tree
    /// scrolls while the pointer is held near its top or bottom edge, and a collapsed
    /// branch expands while the drag rests on it ([`Tree::on_expand`] is called). Items
    /// cannot be dropped into themselves, and those that cannot be selected cannot be
    /// dragged. naui moves the items when they are dropped ([`Tree::on_reorder`]).
    ///
    /// A leaf takes items too and becomes a branch, since an empty folder is a leaf as
    /// well. Say which items take others with [`Tree::set_reorder_filter`].
    pub fn set_reorderable(&self, reorderable: bool) {
        self.0.drag.set_reorderable(reorderable);
        self.apply_draggable();
    }

    pub fn is_reorderable(&self) -> bool {
        self.0.drag.is_reorderable()
    }

    /// Decides which moves the user can make. It is asked while the drag is over the
    /// tree, and a place it returns `false` for is not offered. Every move is allowed by
    /// default. [`Tree::move_items`] does not ask it.
    pub fn set_reorder_filter(&self, f: impl Fn(&TreeMove) -> bool + 'static) {
        self.0.drag.set_filter(f);
    }

    /// Called after the user moved items by dragging them ([`Tree::set_reorderable`]).
    ///
    /// The selection and the expansion have followed the items ([`Tree::on_select`] is
    /// not called). Move the app's data the same way with [`TreeMove::apply`]; the rows
    /// on screen are built again once this returns, and for rows from
    /// [`Tree::set_row_builder`] they read it.
    pub fn on_reorder(&self, f: impl FnMut(&TreeMove) + 'static) {
        self.0.drag.set_on_reorder(f);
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
        if let Some(moved) = moved.filter(|moved| self.0.drag.allows(moved)) {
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
        self.0.drag.rows.set_source(f);
        self.apply_draggable();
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
        self.0.drag.rows.target.set(accepts, f);
        self.join_drags();
    }

    /// The data dragging the items at `paths` would carry ([`Tree::set_item_drag`]), for
    /// tests and automation. Items that cannot be selected are left out.
    pub fn item_drag_data(&self, paths: &[Vec<usize>]) -> Option<DragData> {
        let moved = TreeMove::new(self.draggable_items(paths), TreePosition::default());
        (!moved.items.is_empty())
            .then(|| self.0.drag.rows.data_of(&moved.items))
            .flatten()
    }

    /// Drops `data` at `to` through the same path as the user's drop
    /// ([`Tree::on_item_drop`]). `false` if it is refused or `to` does not exist.
    pub fn drop_data_at(&self, data: &DragData, to: &TreePosition) -> bool {
        let to = to.within(&self.0.items.borrow());
        to.is_some_and(|to| self.0.drag.rows.target.deliver(data, &to))
    }

    /// The inner `TreeView`. Public as a backend-specific escape hatch.
    ///
    /// With multiple selection the frame shows a `ListView` instead
    /// ([`Tree::native_list_view`]).
    pub fn native_tree_view(&self) -> TreeView {
        self.0.tree_view.clone()
    }

    /// The `ListView` shown in place of the `TreeView` with multiple selection. `None`
    /// until multiple selection is first chosen. Public as a backend-specific escape
    /// hatch.
    pub fn native_list_view(&self) -> Option<naui_winui3::Microsoft::UI::Xaml::Controls::ListView> {
        self.native_multi_list_view()
    }

    /// Whether the tree is laid out for multiple selection now.
    fn is_multi(&self) -> bool {
        self.0.mode.get().is_multiple()
    }

    // -------------------------------------------------------------- 購読

    /// The selection subscription.
    ///
    /// Holding the handle strongly would create a cycle with the subscription, so it is
    /// held weakly. Rewriting the selection inside the notification fires
    /// `SelectionChanged` again on the spot, so with `with_mut` a double-borrow panic
    /// would cross the WinRT boundary and crash. `try_with_mut`, which can treat
    /// re-entrancy as a miss, is used (on re-entry `silent` is set, so it is a
    /// notification to be discarded anyway).
    fn install_selection_handler(&self) -> Result<()> {
        let state = UiThreadCell::new(Rc::downgrade(&self.0));
        let handler = TypedEventHandler::<TreeView, TreeViewSelectionChangedEventArgs>::new(
            move |_sender, _args| {
                let _ = state.try_with_mut(|weak| {
                    if let Some(inner) = weak.upgrade() {
                        let tree = Tree(inner);
                        if !tree.0.silent.get() {
                            tree.on_native_selection();
                        }
                    }
                });
                Ok(())
            },
        );
        self.0
            .tree_view
            .SelectionChanged(&handler)
            .map_err(|e| to_error("subscribe to the tree", e))?;
        Ok(())
    }

    /// The expansion subscriptions. Expanding and collapsing come as different events.
    fn install_expand_handlers(&self) -> Result<()> {
        let state = UiThreadCell::new(Rc::downgrade(&self.0));
        let expanding =
            TypedEventHandler::<TreeView, TreeViewExpandingEventArgs>::new(move |_sender, args| {
                let node = args.as_ref().and_then(|args| args.Node().ok());
                let _ = state.try_with_mut(|weak| {
                    if let (Some(inner), Some(node)) = (weak.upgrade(), node) {
                        let tree = Tree(inner);
                        if !tree.0.silent.get() {
                            tree.on_native_expand(&node, true);
                        }
                    }
                });
                Ok(())
            });
        self.0
            .tree_view
            .Expanding(&expanding)
            .map_err(|e| to_error("subscribe to tree expanding and collapsing", e))?;

        let state = UiThreadCell::new(Rc::downgrade(&self.0));
        let collapsed =
            TypedEventHandler::<TreeView, TreeViewCollapsedEventArgs>::new(move |_sender, args| {
                let node = args.as_ref().and_then(|args| args.Node().ok());
                let _ = state.try_with_mut(|weak| {
                    if let (Some(inner), Some(node)) = (weak.upgrade(), node) {
                        let tree = Tree(inner);
                        if !tree.0.silent.get() {
                            tree.on_native_expand(&node, false);
                        }
                    }
                });
                Ok(())
            });
        self.0
            .tree_view
            .Collapsed(&collapsed)
            .map_err(|e| to_error("subscribe to tree expanding and collapsing", e))?;
        Ok(())
    }

    /// Registers the `ScrollViewer` inside the template as a destination of the wheel
    /// helper.
    ///
    /// The `TreeView`'s contents are not assembled until `Loaded`, so it waits for that.
    /// If it is not found it simply does not register; the control's own scrolling still
    /// works.
    fn install_wheel_target(&self) -> Result<()> {
        let state = UiThreadCell::new(Rc::downgrade(&self.0));
        let loaded = RoutedEventHandler::new(move |_, _| {
            let _ = state.try_with_mut(|weak| {
                if let Some(inner) = weak.upgrade() {
                    let tree = Tree(inner);
                    tree.register_wheel_target();
                    tree.watch_tree_view_drags();
                    let pending = tree.0.pending_scroll.borrow_mut().take();
                    if let Some(path) = pending {
                        tree.scroll_to_item(&path);
                    }
                }
            });
            Ok(())
        });
        self.0
            .tree_view
            .Loaded(&loaded)
            .map_err(|e| to_error("subscribe to tree Loaded", e))?;
        Ok(())
    }

    /// Registers with the wheel helper, exactly once.
    fn register_wheel_target(&self) {
        if self.0.wheel.borrow().is_some() {
            return;
        }
        let Some(scroll) = crate::layout::scroll_viewer_within(&self.0.tree_view) else {
            return;
        };
        let target = crate::layout::register_list_scroll(scroll, self.0.hovered.clone());
        *self.0.wheel.borrow_mut() = Some(target);
    }

    /// The hover state used to choose the wheel's destination (the same as `List`).
    fn install_pointer_handlers(&self) -> Result<()> {
        let entered_state = self.0.hovered.clone();
        let entered = PointerEventHandler::new(move |_, _| {
            entered_state.with_mut(|hovered| *hovered = hovered.saturating_add(1));
            Ok(())
        });
        let exited_state = self.0.hovered.clone();
        let exited = PointerEventHandler::new(move |_, _| {
            exited_state.with_mut(|hovered| {
                if *hovered > 0 {
                    *hovered -= 1;
                }
            });
            Ok(())
        });
        let moved_state = self.0.hovered.clone();
        let moved = PointerEventHandler::new(move |_, _| {
            moved_state.with_mut(|hovered| {
                if *hovered == 0 {
                    *hovered = 1;
                }
            });
            Ok(())
        });
        self.0
            .native
            .PointerEntered(&entered)
            .map_err(|e| to_error("subscribe to tree pointer events", e))?;
        self.0
            .native
            .PointerExited(&exited)
            .map_err(|e| to_error("subscribe to tree pointer events", e))?;
        self.0
            .native
            .PointerMoved(&moved)
            .map_err(|e| to_error("subscribe to tree pointer events", e))?;
        Ok(())
    }

    // ------------------------------------------------------------ 組み立て

    /// Maps the items onto `TreeViewNode`s: the roots, and what is inside the branches
    /// remembered as expanded.
    fn rebuild(&self) -> Result<()> {
        // 前の節 (や複数選択の行) の受け皿にいるウィジェットは、新しい受け皿へ
        // 入れる前に外す。XAML の要素は親を 1 つしか持てない。
        self.release_cells();
        *self.0.nodes.borrow_mut() = Nodes::default();
        self.without_notifying(|this| {
            this.0
                .tree_view
                .RootNodes()
                .and_then(|roots| roots.Clear())
                .map_err(|e| to_error("clear the tree", e))?;
            this.append_nodes(&[])
        })?;
        self.restore_selection();
        Ok(())
    }

    /// Makes the nodes of the items directly inside `parent` (the roots for an empty
    /// path), and expands those remembered as expanded.
    fn append_nodes(&self, parent: &[usize]) -> Result<()> {
        // 行を組み立てる間はアプリの関数が動くので、何も借りずに進める。
        let items = self.items();
        let generation = self.0.rows.generation();
        let (target, children, enabled) = match TreeItem::at(&items, parent) {
            Some(item) => {
                let Some(node) = self.node_at(parent) else {
                    return Ok(());
                };
                let selectable = TreeItem::selectable(&items, parent);
                (node.Children(), &item.children, selectable)
            }
            None => (self.0.tree_view.RootNodes(), &*items, true),
        };
        let target = target.map_err(|e| to_error("get the tree children", e))?;
        for (index, item) in children.iter().enumerate() {
            let mut path = parent.to_vec();
            path.push(index);
            let content = self.row_content(&path, item, enabled && item.enabled)?;
            // 差し替えられたら、この行も残りももう古い。
            if self.0.rows.generation() != generation {
                return Ok(());
            }
            let node = TreeViewNode::new().map_err(|e| to_error("create the TreeViewNode", e))?;
            node.SetContent(&content)
                .map_err(|e| to_error("set the row content", e))?;
            if !item.is_leaf() {
                // 子の節はまだ無くても、山形を出す。
                let _ = node.SetHasUnrealizedChildren(true);
            }
            {
                let mut nodes = self.0.nodes.borrow_mut();
                nodes.by_key.insert(node_key(&node), path.clone());
                nodes.by_path.insert(path, node.clone());
            }
            target
                .Append(&node)
                .map_err(|e| to_error("add to the tree", e))?;
        }
        for index in 0..children.len() {
            let mut path = parent.to_vec();
            path.push(index);
            if self.is_expanded(&path) {
                self.open_node(&path);
            }
        }
        Ok(())
    }

    /// Makes the nodes inside a branch, unless they have been made already.
    fn realize(&self, path: &[usize]) {
        let Some(node) = self.node_at(path) else {
            return;
        };
        if !self.0.nodes.borrow_mut().realized.insert(path.to_vec()) {
            return;
        }
        let filled = self.without_notifying(|this| {
            let filled = this.append_nodes(path);
            let _ = node.SetHasUnrealizedChildren(false);
            filled
        });
        if let Err(error) = filled {
            eprintln!("naui-windows: failed to build the inside of a tree branch: {error}");
        }
    }

    /// Expands a branch on the WinUI side, with its inside made first (notifications are
    /// stopped).
    fn open_node(&self, path: &[usize]) {
        self.realize(path);
        self.write_native_expanded(path, true);
    }

    /// The content for the row of the item at `path` in the `TreeView`.
    fn row_content(&self, path: &[usize], item: &TreeItem, selectable: bool) -> Result<UIElement> {
        match self.uses_slots() {
            true => self.row_slot(path),
            false => self.row_element(path, item, selectable),
        }
    }

    /// Builds what a row of the surface shown now shows.
    fn row_element(&self, path: &[usize], item: &TreeItem, selectable: bool) -> Result<UIElement> {
        if self.is_multi() {
            return self.multi_line(path, item, selectable);
        }
        let content = match self.0.rows.holds_widgets() {
            // 選べない行は受け皿が押下を受け止める。中のコントロールは受け皿の子
            // なので、自分の押下を先に受けて止める。
            true => self.widget_holder(path, !selectable)?,
            false => row_content(item, selectable)?,
        };
        // 行の `TreeViewItem` は WinUI が作って使い回すので、中身が載るたびに名前を付ける。
        name_tree_view_row_on_load(&content);
        pass_tree_view_row_drags_on_load(&content);
        Ok(content)
    }

    // ---------------------------------------------------------- 中身の出し入れ

    /// Whether the content of a row can be built again on its own, so it goes in a slot.
    fn uses_slots(&self) -> bool {
        self.0.lazy.get() || self.0.rows.is_built()
    }

    /// The slot for the content of the row at `path`. With many items it has the content
    /// only while on screen.
    fn row_slot(&self, path: &[usize]) -> Result<UIElement> {
        // 画面に出るまでは空のまま大量に作るので、XAML を読まない素の `Grid` にする。
        let slot = XamlGrid::new().map_err(|e| to_error("create the tree row", e))?;
        self.0.cells.borrow_mut().insert(
            path.to_vec(),
            RowCell {
                slot: Some(slot.clone()),
                ..RowCell::default()
            },
        );
        match self.0.lazy.get() {
            true => self.fill_on_screen(&slot, path)?,
            false => self.fill_slot(path),
        }
        slot.cast::<UIElement>()
            .map_err(|e| to_error("convert the row to UIElement", e))
    }

    /// Fills the slot when WinUI puts it on screen, and empties it when it goes off.
    fn fill_on_screen(&self, slot: &XamlGrid, path: &[usize]) -> Result<()> {
        // `sender` ではなくパスで引く。作り直しで古くなった受け口からの通知は、
        // いまの行の受け口と同じものかで見分ける。
        let on_slot = |f: fn(&Tree, &[usize], &XamlGrid)| {
            let state = UiThreadCell::new(Rc::downgrade(&self.0));
            let path = path.to_vec();
            move |sender: Option<XamlGrid>| {
                // アプリの関数が動くので、借りたまま呼ばない。
                let inner = state.try_with_mut(|weak| weak.upgrade()).flatten();
                if let Some((tree, slot)) = inner.map(Tree).zip(sender) {
                    if tree.is_slot_of(&path, &slot) {
                        f(&tree, &path, &slot);
                    }
                }
            }
        };
        // 大きさを測る前に来る `Loading` で組み立てる。ここで入れられなければ
        // `Loaded` でもう一度試す。
        let fill = on_slot(|tree, path, _| {
            if !tree.is_filled(path) {
                tree.fill_slot(path);
            }
        });
        let loading = TypedEventHandler::<FrameworkElement, IInspectable>::new(move |sender, _| {
            fill(sender.as_ref().and_then(|slot| slot.cast().ok()));
            Ok(())
        });
        slot.Loading(&loading)
            .map_err(|e| to_error("subscribe to the tree row", e))?;
        let fill = on_slot(|tree, path, _| {
            if !tree.is_filled(path) {
                tree.fill_slot(path);
            }
        });
        let loaded = RoutedEventHandler::new(move |sender, _| {
            fill(sender.as_ref().and_then(|slot| slot.cast().ok()));
            Ok(())
        });
        slot.Loaded(&loaded)
            .map_err(|e| to_error("subscribe to the tree row", e))?;
        // 行の入れ物が使い回されると、次の `Loaded` のあとに前の `Unloaded` が届く
        // ことがある。
        let empty = on_slot(|tree, path, slot| {
            if !slot.IsLoaded().unwrap_or(false) {
                tree.empty_slot(path);
            }
        });
        let unloaded = RoutedEventHandler::new(move |sender, _| {
            empty(sender.as_ref().and_then(|slot| slot.cast().ok()));
            Ok(())
        });
        slot.Unloaded(&unloaded)
            .map_err(|e| to_error("subscribe to the tree row", e))?;
        Ok(())
    }

    fn slot_of(&self, path: &[usize]) -> Option<XamlGrid> {
        self.0.cells.borrow().get(path)?.slot.clone()
    }

    fn is_slot_of(&self, path: &[usize], slot: &XamlGrid) -> bool {
        self.slot_of(path)
            .is_some_and(|own| crate::keys::same(&own, slot))
    }

    fn is_filled(&self, path: &[usize]) -> bool {
        self.0
            .cells
            .borrow()
            .get(path)
            .is_some_and(|cell| cell.filled)
    }

    /// Builds the content of a slot anew.
    fn fill_slot(&self, path: &[usize]) {
        let items = self.items();
        let (Some(slot), Some(item)) = (self.slot_of(path), TreeItem::at(&items, path)) else {
            return;
        };
        self.empty_slot(path);
        let filled = self
            .row_element(path, item, TreeItem::selectable(&items, path))
            .and_then(|content| {
                slot.Children()
                    .and_then(|children| children.Append(&content))
                    .map_err(|e| to_error("add to the tree row", e))
            });
        if let Err(error) = filled {
            eprintln!("naui-windows: failed to build a tree row: {error}");
            return;
        }
        // 組み立てる間に作り直されていたら、いまの行は別の受け口になっている。
        if self.is_slot_of(path, &slot) {
            if let Some(cell) = self.0.cells.borrow_mut().get_mut(path) {
                cell.filled = true;
            }
        }
    }

    /// Takes the content out of a slot and forgets it.
    fn empty_slot(&self, path: &[usize]) {
        let previous = {
            let mut cells = self.0.cells.borrow_mut();
            let Some(cell) = cells.get_mut(path) else {
                return;
            };
            let slot = cell.slot.clone();
            std::mem::replace(
                cell,
                RowCell {
                    slot,
                    ..RowCell::default()
                },
            )
        };
        release_cell(&previous);
        if let Some(children) = previous.slot.as_ref().and_then(|slot| slot.Children().ok()) {
            let _ = children.Clear();
        }
    }

    /// Takes the widgets out of every row, so they can go in new rows.
    ///
    /// A widget the app has moved elsewhere is no longer in the holder, so it is not
    /// touched.
    fn release_cells(&self) {
        let cells = std::mem::take(&mut *self.0.cells.borrow_mut());
        for cell in cells.values() {
            release_cell(cell);
        }
    }

    // ------------------------------------------------- ウィジェットの項目

    /// The key of this tree as the last to take a widget
    /// ([`crate::layout::last_row_owner`]).
    fn owner(&self) -> usize {
        Rc::as_ptr(&self.0) as usize
    }

    /// Takes the widgets handed over with [`Tree::set_rows`] that have no parent or are in
    /// one of this tree's holders, and remembers them. The same rule as `List::set_rows`.
    fn take(&self, contents: &Contents) {
        // 自分の受け皿にいるウィジェット。画面に出ていない要素は `Parent` が空なので、
        // 受け皿の子から引く。
        let in_holders: HashSet<usize> = self
            .0
            .cells
            .borrow()
            .values()
            .filter_map(|cell| cell.holder.as_ref()?.Children().ok())
            .flat_map(|children| {
                (0..children.Size().unwrap_or(0))
                    .filter_map(move |index| children.GetAt(index).ok())
            })
            .map(|element| crate::layout::element_key(&element))
            .collect();
        let mut taken = HashSet::new();
        for content in contents.values() {
            let element = content.native_element();
            let key = crate::layout::element_key(&element);
            if in_holders.contains(&key) || !crate::layout::has_parent(&element) {
                crate::layout::set_last_row_owner(&element, self.owner());
                taken.insert(key);
            }
        }
        *self.0.taken.borrow_mut() = taken;
    }

    /// Creates the holder of a widget item's row and puts the widget in it (none for a
    /// widget this tree cannot place, or one that could not be built).
    ///
    /// `hold_presses` is for rows that cannot be selected when nothing around the holder
    /// holds the press already (the `TreeView`'s rows; the multiple selection rows hold
    /// it on the whole line). The row is not dimmed.
    fn widget_holder(&self, path: &[usize], hold_presses: bool) -> Result<UIElement> {
        let holder = transparent_grid()?;
        let generation = self.0.rows.generation();
        let was_building = self.0.building.replace(true);
        let widget = self.0.rows.row(path);
        self.0.building.set(was_building);
        // 差し替えられたら、この中身は前の行のもの。
        let widget = widget
            .and_then(Result::ok)
            .filter(|_| self.0.rows.generation() == generation);
        let element = widget
            .as_ref()
            .map(|widget| widget.native_element())
            .filter(|element| self.may_place(element));
        // 失敗しても次の組み立てで外せるよう、ウィジェットを入れる前に覚える。
        {
            let mut cells = self.0.cells.borrow_mut();
            let cell = cells.entry(path.to_vec()).or_default();
            cell.holder = Some(holder.clone());
            cell.kept = widget.filter(|_| self.0.rows.is_built());
        }
        if let Some(element) = element {
            holder
                .Children()
                .and_then(|children| children.Append(&element))
                .map_err(|e| to_error("add to the tree row", e))?;
            crate::layout::note_place(&element, crate::layout::Place::panel(&holder));
        }
        keep_input_in_controls(&holder)?;
        if hold_presses {
            hold_unselectable_press(&holder)?;
        }
        holder
            .cast::<UIElement>()
            .map_err(|e| to_error("convert the row to UIElement", e))
    }

    /// Whether the widget is this tree's to place now. If not, its row stays empty, and
    /// nothing is written to the widget.
    ///
    /// The holders must have let go of their widgets first ([`Tree::release_cells`]), so a
    /// widget still in a parent is in someone else's. A widget from the builder is handed
    /// over right now, so it is taken if it has no parent (the same rule as `List`).
    fn may_place(&self, element: &UIElement) -> bool {
        if crate::layout::has_parent(element) {
            return false;
        }
        if self.0.rows.is_built() {
            crate::layout::set_last_row_owner(element, self.owner());
            return true;
        }
        crate::layout::last_row_owner(element) == Some(self.owner())
            && self
                .0
                .taken
                .borrow()
                .contains(&crate::layout::element_key(element))
    }

    /// The node the path points at. `None` if there is none.
    fn node_at(&self, path: &[usize]) -> Option<TreeViewNode> {
        self.0.nodes.borrow().by_path.get(path).cloned()
    }

    /// The path pointing at the node. `None` for nodes not in our table, such as those
    /// in notifications that arrive in the middle of a rebuild.
    fn path_of(&self, node: &TreeViewNode) -> Option<Vec<usize>> {
        let nodes = self.0.nodes.borrow();
        nodes.by_key.get(&node_key(node)).cloned()
    }

    // --------------------------------------------------------- 状態の反映

    /// Remembers and writes the selection (no notification).
    fn write_selection(&self, paths: &[Vec<usize>]) {
        let picked = self
            .0
            .mode
            .get()
            .normalize_paths(&self.0.items.borrow(), paths);
        // 先に覚えておく。祖先を開くと、開いた先の選択の書き戻しが走る。
        let previous = self.0.selected.replace(picked.clone());
        for path in &picked {
            // 見えていないと選んだことが分からないので、祖先を開く。
            // 葉には開閉が無いので、開くのは親から上だけ。
            self.write_expanded(&path[..path.len() - 1], true);
        }
        if self.0.building.get() {
            // 行を組み立てる関数が毎回同じ選択を書いても、出し直しを繰り返さない。
            if previous != picked {
                self.show_items_later();
            }
            return;
        }
        match self.is_multi() {
            true => self.multi_write_selection(),
            false => self.write_native_selection(picked.first().map(Vec::as_slice)),
        }
    }

    /// Rewrites only the selection on the WinUI side (notifications are stopped).
    ///
    /// Nodes inside collapsed branches are not passed. WinUI's `SelectedNode` handles
    /// only visible nodes, and passing a hidden node makes it recurse internally until
    /// the stack overflows. naui keeps its own record separately, so
    /// [`Tree::restore_selection`] writes it back when the branch is reopened.
    fn write_native_selection(&self, path: Option<&[usize]>) {
        let node = path
            .filter(|path| self.is_path_shown(path))
            .and_then(|path| self.node_at(path));
        self.without_notifying(|this| match node {
            Some(node) => {
                let _ = this.0.tree_view.SetSelectedNode(&node);
            }
            // 選択を外す口は `SelectedNode` に無いので、選択の集合を空にする。
            None => {
                if let Ok(selected) = this.0.tree_view.SelectedNodes() {
                    let _ = selected.Clear();
                }
            }
        });
    }

    /// Remembers and applies the expansion state (no notification). Expanding also
    /// expands the ancestors.
    fn write_expanded(&self, path: &[usize], expanded: bool) {
        if TreeItem::at(&self.0.items.borrow(), path).is_none_or(|item| item.is_leaf()) {
            return;
        }
        let branches: Vec<Vec<usize>> = match expanded {
            // 祖先から順に開く。
            true => (1..=path.len())
                .map(|depth| path[..depth].to_vec())
                .collect(),
            false => vec![path.to_vec()],
        };
        let mut changed = false;
        {
            let mut set = self.0.expanded.borrow_mut();
            for branch in &branches {
                changed |= match expanded {
                    true => set.insert(branch.clone()),
                    false => set.remove(branch),
                };
            }
        }
        if self.0.building.get() {
            if changed {
                self.show_items_later();
            }
            return;
        }
        if self.is_multi() {
            self.multi_sync();
            return;
        }
        for branch in &branches {
            match expanded {
                true => self.open_node(branch),
                false => self.write_native_expanded(branch, false),
            }
        }
        self.restore_selection();
    }

    /// Rewrites only the expansion on the WinUI side (notifications are stopped).
    fn write_native_expanded(&self, path: &[usize], expanded: bool) {
        let Some(node) = self.node_at(path) else {
            return;
        };
        self.without_notifying(|_| {
            let _ = node.SetIsExpanded(expanded);
        });
    }

    /// Changes the expansion state and notifies once.
    fn toggle(&self, path: &[usize], expanded: bool) {
        let before = self.is_expanded(path);
        self.write_expanded(path, expanded);
        if self.is_expanded(path) != before {
            self.0.expand.emit(path, expanded);
        }
    }

    /// Expands or collapses every branch at once (no notification).
    fn set_all(&self, expanded: bool) {
        let mut branches = Vec::new();
        TreeItem::walk(&self.0.items.borrow(), |path, item| {
            if !item.is_leaf() {
                branches.push(path.to_vec());
            }
        });
        let wanted: HashSet<Vec<usize>> = match expanded {
            true => branches.iter().cloned().collect(),
            false => HashSet::new(),
        };
        let changed = self.0.expanded.replace(wanted.clone()) != wanted;
        if self.0.building.get() {
            if changed {
                self.show_items_later();
            }
            return;
        }
        if self.is_multi() {
            self.multi_sync();
            return;
        }
        // 開いた行が増えるほど、WinUI は節を足すたびに並びを長く探す。中の節を先に
        // 全部作ってから開く。
        if expanded {
            for path in &branches {
                self.realize(path);
            }
        }
        // `walk` は親が先なので、開くときも祖先から順に届く。
        for path in &branches {
            match expanded {
                true => self.open_node(path),
                false => self.write_native_expanded(path, false),
            }
        }
        self.restore_selection();
    }

    /// Writes the remembered selection back to the WinUI side (no notification).
    ///
    /// When a branch is collapsed, WinUI discards the selection inside it. naui keeps it
    /// as "merely hidden", so the selection's look is restored here when the branch is
    /// reopened.
    ///
    /// **It writes only when they disagree.** Writing the selection also moves focus and
    /// the scroll position, so rewriting the same selection would make the screen jump
    /// to the selected row just from expanding an unrelated branch.
    fn restore_selection(&self) {
        // 見えていない選択は、WinUI 側では「選択なし」として表す。
        let wanted = self
            .0
            .selected
            .borrow()
            .first()
            .cloned()
            .filter(|path| self.is_path_shown(path));
        let current = self
            .0
            .tree_view
            .SelectedNode()
            .ok()
            .and_then(|node| self.path_of(&node));
        if current == wanted {
            return;
        }
        self.write_native_selection(wanted.as_deref());
    }

    /// Writes the remembered selection back after leaving the current event.
    ///
    /// Rewriting the selection inside a selection event makes WinUI reselect the
    /// clicked row and fire the event again, a back-and-forth that never stops until the
    /// stack overflows. So it is queued on the `DispatcherQueue` and written back
    /// outside the event.
    fn restore_selection_later(&self) {
        self.later(Tree::restore_selection);
    }

    /// Whether the path is visible now (whether all its ancestors are expanded).
    fn is_path_shown(&self, path: &[usize]) -> bool {
        let expanded = self.0.expanded.borrow();
        (1..path.len()).all(|depth| expanded.contains(&path[..depth]))
    }

    /// When the selection changes on the WinUI side.
    fn on_native_selection(&self) {
        let picked = self
            .0
            .tree_view
            .SelectedNode()
            .ok()
            .and_then(|node| self.path_of(&node));

        // 押下は覆い ([`pointer_blocker`]) で止めてあるが、矢印キーでは
        // 選べない項目にも選択が移る。その場合は直前の選択を書き戻して、
        // 選択状態を変えない。
        if picked
            .as_ref()
            .is_some_and(|path| !TreeItem::selectable(&self.0.items.borrow(), path))
        {
            self.restore_selection_later();
            return;
        }
        // 枝を閉じると WinUI は中の選択を捨てる。naui は「隠れているだけ」と
        // 見なすので、覚えたまま通知もしない (開き直すと戻る)。
        if picked.is_none()
            && self
                .0
                .selected
                .borrow()
                .first()
                .is_some_and(|path| !self.is_path_shown(path))
        {
            return;
        }
        // 自分で書き換えた分が遅れて届くことがあるので、変わったときだけ
        // 通知する。
        if self.0.selected.borrow().first() == picked.as_ref() {
            return;
        }
        *self.0.selected.borrow_mut() = picked.into_iter().collect();
        let actual = self.selected().unwrap_or_default();
        self.0.handler.emit(&actual);
    }

    /// When expansion changes on the WinUI side.
    fn on_native_expand(&self, node: &TreeViewNode, expanded: bool) {
        let Some(path) = self.path_of(node) else {
            return;
        };
        // 葉に開閉は無い。ただし `TreeViewItem` は子の無い節でも山形の位置に
        // 当たり判定を持っていて、そこを押すと `IsExpanded` が動く。naui では
        // 何も起きなかったことにする。
        if TreeItem::at(&self.0.items.borrow(), &path).is_none_or(|item| item.is_leaf()) {
            return;
        }
        let changed = {
            let mut set = self.0.expanded.borrow_mut();
            match expanded {
                true => set.insert(path.clone()),
                false => set.remove(&path),
            }
        };
        // 初めて開いた枝は、ここで中の節を作る。そのあとで、開いて出てきた選択の
        // 見た目を戻す (`restore_selection` 参照)。
        if expanded {
            self.realize(&path);
            self.restore_selection();
        }
        if changed {
            self.0.expand.emit(&path, expanded);
        }
    }

    /// Operates with notifications from WinUI stopped.
    fn without_notifying<R>(&self, f: impl FnOnce(&Self) -> R) -> R {
        let previous = self.0.silent.replace(true);
        let result = f(self);
        self.0.silent.set(previous);
        result
    }
}

impl Drop for TreeInner {
    fn drop(&mut self) {
        self.hovered.with_mut(|hovered| *hovered = 0);
    }
}

/// Makes the holder of a row let go of its widget.
fn release_cell(cell: &RowCell) {
    if let Some(children) = cell
        .holder
        .as_ref()
        .and_then(|holder| holder.Children().ok())
    {
        let _ = children.Clear();
    }
}

/// Builds a row's content. The text is built the same way as in `List` (two lines
/// if there is secondary text).
fn row_content(item: &TreeItem, selectable: bool) -> Result<UIElement> {
    let content = item_content(&item.label, item.detail.as_deref(), true)?.native_element();
    if selectable {
        return Ok(content);
    }
    // 行そのものは無効にできない (枝の開閉まで止まる) ので、文字だけを
    // 無効な行と同じ濃さにしたうえで、押下を受け止める覆いで包む。
    let _ = content.SetOpacity(DISABLED_OPACITY);
    let blocker = pointer_blocker()?;
    blocker
        .Children()
        .and_then(|children| children.Append(&content))
        .map_err(|e| to_error("add to the row cover", e))?;
    blocker
        .cast::<UIElement>()
        .map_err(|e| to_error("convert the row to UIElement", e))
}

/// Creates the cover that wraps rows that cannot be selected.
///
/// Presses are swallowed here, so they never reach the `TreeViewItem` and the row is
/// not selected. Letting WinUI select it and then undoing the selection would visibly
/// move the selection and focus while undoing.
fn pointer_blocker() -> Result<XamlGrid> {
    let blocker = XamlReader::Load(&HSTRING::from(BLOCKER_XAML))
        .and_then(|element| element.cast::<XamlGrid>())
        .map_err(|e| to_error("create the row cover", e))?;
    let swallow = PointerEventHandler::new(|_, args| {
        if let Some(args) = args.as_ref() {
            let _ = args.SetHandled(true);
        }
        Ok(())
    });
    // 押した / 離したの両方を止める。`TreeViewItem` はどちらでも選ぶ。
    blocker
        .PointerPressed(&swallow)
        .map_err(|e| to_error("subscribe to the row cover", e))?;
    blocker
        .PointerReleased(&swallow)
        .map_err(|e| to_error("subscribe to the row cover", e))?;
    Ok(blocker)
}

/// Keeps what is done to a control inside a widget row in that control.
///
/// Presses are already the control's: buttons, check boxes and fields stop
/// `PointerPressed`, so the row is not selected (the same division as `List`). Buttons
/// do not stop `DoubleTapped` (see `List`'s row activation), and possibly not `Tapped`
/// either, so in case `TreeViewItem` / `ListViewItem` act on them, the holder stops
/// those when they come from a control ([`pressed_on_control`]). And the movement keys
/// and Space typed in a text field are stopped here once the field has had them, so the
/// tree does not move the selection or expand and collapse while typing. Keys with
/// Ctrl, Alt or the Windows key go on (menu shortcuts are picked up on the way up), and
/// so does Enter (it may be meant for something above, as in `List`).
fn keep_input_in_controls(holder: &XamlGrid) -> Result<()> {
    let tapped = TappedEventHandler::new(|sender, args| {
        if let (Some(sender), Some(args)) = (sender.as_ref(), args.as_ref()) {
            if args
                .OriginalSource()
                .is_ok_and(|source| pressed_on_control(&source, sender))
            {
                let _ = args.SetHandled(true);
            }
        }
        Ok(())
    });
    holder
        .Tapped(&tapped)
        .map_err(|e| to_error("subscribe to tree row taps", e))?;
    let double = DoubleTappedEventHandler::new(|sender, args| {
        if let (Some(sender), Some(args)) = (sender.as_ref(), args.as_ref()) {
            if args
                .OriginalSource()
                .is_ok_and(|source| pressed_on_control(&source, sender))
            {
                let _ = args.SetHandled(true);
            }
        }
        Ok(())
    });
    holder
        .DoubleTapped(&double)
        .map_err(|e| to_error("subscribe to tree row double taps", e))?;
    let keyed = KeyEventHandler::new(|sender, args| {
        let (Some(sender), Some(args)) = (sender.as_ref(), args.as_ref()) else {
            return Ok(());
        };
        let modifiers = crate::keys::modifiers();
        let plain = !modifiers.control && !modifiers.alt && !modifiers.meta;
        let movement = matches!(
            args.Key().unwrap_or(VirtualKey::None),
            VirtualKey::Left
                | VirtualKey::Right
                | VirtualKey::Up
                | VirtualKey::Down
                | VirtualKey::Home
                | VirtualKey::End
                | VirtualKey::PageUp
                | VirtualKey::PageDown
                | VirtualKey::Space
        );
        if plain
            && movement
            && args
                .OriginalSource()
                .is_ok_and(|source| typed_in_text_field(&source, sender))
        {
            let _ = args.SetHandled(true);
        }
        Ok(())
    });
    holder
        .KeyDown(&keyed)
        .map_err(|e| to_error("subscribe to tree row keys", e))?;
    Ok(())
}

/// Whether `source`, which got a key inside the row holder `holder`, is in a text field
/// (`AutoSuggestBox` and `NumberBox` have a `TextBox` inside).
fn typed_in_text_field(source: &IInspectable, holder: &IInspectable) -> bool {
    let mut current = source.cast::<DependencyObject>().ok();
    while let Some(object) = current {
        if crate::keys::same(&object, holder) {
            return false;
        }
        if object.cast::<TextBox>().is_ok() || object.cast::<PasswordBox>().is_ok() {
            return true;
        }
        current = VisualTreeHelper::GetParent(&object).ok();
    }
    false
}

/// Loads the themed frame. Falls back to a plain `Border` + `TreeView` if it cannot
/// be read.
fn build_surface() -> Result<(Border, TreeView)> {
    let surface = match load_surface() {
        Ok(surface) => surface,
        Err(error) => {
            eprintln!("naui-windows: failed to create the themed tree frame: {error}");
            plain_surface()?
        }
    };
    // 枠がテーマ付きでも素でも、行の寄せ方は同じにする。
    if let Some(style) = item_style() {
        let _ = surface.1.SetItemContainerStyle(&style);
    }
    Ok(surface)
}

/// The `Style` applied to rows. `None` if it cannot be read (WinUI's default
/// alignment stays).
///
/// The chevron's direction is taken from the app's layout direction when the tree is
/// built: a `Setter` cannot follow `FlowDirection`, and naui's direction does not
/// change while the app runs.
fn item_style() -> Option<Style> {
    let xaml = item_style_xaml(crate::direction::layout_direction().is_rtl());
    let dictionary = match XamlReader::Load(&HSTRING::from(xaml))
        .and_then(|element| element.cast::<ResourceDictionary>())
    {
        Ok(dictionary) => dictionary,
        Err(error) => {
            eprintln!("naui-windows: failed to create the tree row style: {error}");
            return None;
        }
    };
    PropertyValue::CreateString(&HSTRING::from(ITEM_STYLE_KEY))
        .and_then(|key| dictionary.Lookup(&key))
        .and_then(|style| style.cast::<Style>())
        .ok()
}

fn load_surface() -> Result<(Border, TreeView)> {
    let native = XamlReader::Load(&HSTRING::from(SURFACE_XAML))
        .and_then(|element| element.cast::<Border>())
        .map_err(|e| to_error("create the tree frame", e))?;
    let tree_view = native
        .Child()
        .and_then(|child| child.cast::<TreeView>())
        .map_err(|e| to_error("get the tree's TreeView", e))?;
    Ok((native, tree_view))
}

fn plain_surface() -> Result<(Border, TreeView)> {
    let tree_view = TreeView::new().map_err(|e| to_error("create the TreeView", e))?;
    let native = Border::new().map_err(|e| to_error("create the tree Border", e))?;
    let element = tree_view
        .cast::<UIElement>()
        .map_err(|e| to_error("convert the TreeView to UIElement", e))?;
    native
        .SetChild(&element)
        .map_err(|e| to_error("add to the tree Border", e))?;
    Ok((native, tree_view))
}

/// The `DataTemplate` applied to rows.
fn item_template() -> Result<DataTemplate> {
    XamlReader::Load(&HSTRING::from(ITEM_TEMPLATE_XAML))
        .and_then(|element| element.cast::<DataTemplate>())
        .map_err(|e| to_error("create the tree row template", e))
}
