//! The surface `Tree` uses for multiple selection (WinUI 3).
//!
//! WinUI's `TreeView` has only one kind of multiple selection: a check box on every
//! row, where selecting a branch also selects all its descendants and selecting all
//! the children selects their parent (`ViewModel::UpdateSelection` in WinUI; it
//! cannot be turned off). naui's [`SelectionMode::Multiple`] means "select with Ctrl
//! or Shift, each item on its own", the same as `List`, so for multiple selection the
//! tree is laid out in a `ListView` with `SelectionMode="Extended"` instead, inside the
//! same frame.
//!
//! | Part | Built from |
//! | --- | --- |
//! | Rows | A `ListViewItem` per item, made when the item first becomes visible |
//! | Content | The text built as in `List`, or the widget of a [`TreeRow`](super::TreeRow) in a holder |
//! | Indentation | The left margin of the row's content (16 per level, as on GTK and the Web) |
//! | Expand / collapse | A borderless `Button` holding a copy of `TreeViewItem`'s chevron (`\u{E76C}` / `\u{E70D}`, the same size and place) in a `FontIcon` that mirrors right to left |
//! | Selection | The `ListView`'s own Ctrl / Shift handling (`Extended`) |
//!
//! Collapsing a branch takes its rows out of the `ListView` (and expanding puts them
//! back), so the `ListView` holds only the visible rows. Selected items inside a
//! collapsed branch are kept by naui and written back when they come back, following
//! the same rule as rows outside the window of a long `List`
//! ([`keeps_hidden_selection`]). A selected row comes back in a new `ListViewItem`
//! (`Tree::renew_selected_rows`).
//!
//! With many items, a row's content is there only while it is on screen, as in the
//! `TreeView` ([`super`]). The `ListViewItem` itself stays, because the `ListView` keeps
//! the selection on it.
//!
//! [`SelectionMode::Multiple`]: naui_core::SelectionMode::Multiple

use std::collections::HashMap;
use std::rc::Rc;

use naui_core::{keeps_hidden_selection, Result, TreeItem, VisibleItems};
use naui_winui3::Microsoft::UI::Xaml::Automation::AutomationProperties;
use naui_winui3::Microsoft::UI::Xaml::Controls::{
    Button as XamlButton, FontIcon, Grid as XamlGrid, ListView, ListViewItem,
    SelectionChangedEventHandler,
};
use naui_winui3::Microsoft::UI::Xaml::Input::KeyEventHandler;
use naui_winui3::Microsoft::UI::Xaml::Markup::XamlReader;
use naui_winui3::Microsoft::UI::Xaml::Media::VisualTreeHelper;
use naui_winui3::Microsoft::UI::Xaml::{
    FlowDirection, FocusState, FrameworkElement, HorizontalAlignment, RoutedEventHandler,
    Thickness, UIElement,
};
use windows::Foundation::Point;
use windows::System::VirtualKey;
use windows_collections::IVector;
use windows_core::{IInspectable, IUnknown, Interface, HSTRING};

use super::Tree;
use crate::layout::ListScrollTarget;
use crate::list::{
    hold_unselectable_press, item_content, item_padding, name_row_on_load, new_row_item,
};
use crate::to_error;
use crate::ui_thread::UiThreadCell;
use crate::widgets::Widget;

/// The indentation per level (logical pixels). The same as GTK and the Web.
const INDENT: f64 = 16.0;

/// The chevron of a collapsed branch (`TreeViewItem`'s `CollapsedGlyph`).
const GLYPH_COLLAPSED: &str = "\u{E76C}";
/// The chevron of an expanded branch (`TreeViewItem`'s `ExpandedGlyph`).
const GLYPH_EXPANDED: &str = "\u{E70D}";

/// How many rows may be added to or taken from the `ListView`'s selection one by one.
/// Each takes longer the more rows are selected (about 3 ms with 10,000), so beyond this
/// the selection is written at once where that is less work.
const ONE_BY_ONE: usize = 100;

/// The `ListView`. Rows are added and removed as branches are expanded and collapsed,
/// so the item transitions are cleared (otherwise every row slides in on expanding).
const LIST_XAML: &str = r##"<ListView
    xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"
    Background="Transparent" BorderThickness="0" Padding="0"
    SelectionMode="Extended" HorizontalContentAlignment="Stretch">
    <ListView.ItemContainerTransitions>
        <TransitionCollection/>
    </ListView.ItemContainerTransitions>
</ListView>"##;

/// One row's content: the chevron in the first column, the text in the second.
///
/// The chevron is a borderless `Button`, so pressing it does not select the row (the
/// button takes the press) and it is not a tab stop of its own, as in `TreeViewItem`.
/// Leaves keep its space with the button hidden, so their text lines up.
///
/// The chevron copies `TreeViewItem`'s `ExpandCollapseChevron` (WinUI's template): a
/// 12 × 12 box with the glyph at font size 8 (`GlyphSize`) in its middle, 14 clear on
/// its right. `TreeViewItem` puts it 18 from the row's left and the text 44 from it;
/// the row's own padding is 12 here, so the button pads 6 on the left. The chevron of
/// `TreeViewItem` is not a button and shows no background of its own, so the button's
/// background and border stay transparent on hover and press too. As in
/// `TreeViewItem`, the glyph is hidden from assistive technology (it is a private use
/// character that would be read out as is).
///
/// It is a `FontIcon` rather than `TreeViewItem`'s `TextBlock`, so that it mirrors in a
/// right-to-left layout (`MirroredWhenRightToLeft`, which also follows a change of
/// direction): XAML does not mirror a private use glyph by itself, and the collapsed
/// chevron would keep pointing right. Left to right it looks the same as the
/// `TextBlock`. The expanded chevron points down, so mirroring leaves it as it is.
const ROW_XAML: &str = r##"<Grid
    xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"
    xmlns:x="http://schemas.microsoft.com/winfx/2006/xaml"
    Background="Transparent">
    <Grid.ColumnDefinitions>
        <ColumnDefinition Width="Auto"/>
        <ColumnDefinition Width="*"/>
    </Grid.ColumnDefinitions>
    <Button MinWidth="0" MinHeight="0" Padding="6,0,14,0" Margin="0"
        Background="Transparent" BorderThickness="0" IsTabStop="False"
        VerticalAlignment="Stretch">
        <Button.Resources>
            <SolidColorBrush x:Key="ButtonBackgroundPointerOver" Color="Transparent"/>
            <SolidColorBrush x:Key="ButtonBackgroundPressed" Color="Transparent"/>
            <SolidColorBrush x:Key="ButtonBorderBrushPointerOver" Color="Transparent"/>
            <SolidColorBrush x:Key="ButtonBorderBrushPressed" Color="Transparent"/>
        </Button.Resources>
        <FontIcon Width="12" Height="12" FontSize="8"
            FontFamily="{ThemeResource SymbolThemeFontFamily}"
            MirroredWhenRightToLeft="True"
            IsTextScaleFactorEnabled="False" VerticalAlignment="Center"
            IsHitTestVisible="False" AutomationProperties.AccessibilityView="Raw"/>
    </Button>
</Grid>"##;

/// The `ListView` that stands in for the `TreeView` during multiple selection.
pub(super) struct MultiView {
    list_view: ListView,
    /// The rows made so far, by path. Rows of branches collapsed again stay here.
    rows: HashMap<Vec<usize>, ListViewItem>,
    /// The items whose rows are in the `ListView` now.
    shown: Rc<VisibleItems>,
    /// The registration with the wheel helper, made on `Loaded`.
    wheel: Option<Rc<ListScrollTarget>>,
    /// The destination of a scroll requested before the `ListView` was loaded.
    pending_scroll: Option<Vec<usize>>,
}

impl MultiView {
    /// The rows the `ListView` has selected, from the top: the path of each and its place
    /// in `SelectedItems`.
    ///
    /// `ListViewItem.IsSelected` agrees with the `ListView` only while the row is laid
    /// out: Ctrl + A, a Shift range and End also select rows that have not been, whose
    /// `IsSelected` stays `false`, and writing `IsSelected` on such a row does not reach
    /// the `ListView`.
    fn native_selection(&self) -> Vec<(Vec<usize>, u32)> {
        let Ok(items) = self.list_view.SelectedItems() else {
            return Vec::new();
        };
        let count = items.Size().unwrap_or(0);
        if count == 0 {
            return Vec::new();
        }
        // COM では、同じ物かどうかは `IUnknown` のポインターで決まる。
        let identity = |row: windows_core::Result<IUnknown>| row.ok().map(|row| row.as_raw());
        let paths: HashMap<_, &Vec<usize>> = self
            .shown
            .paths()
            .iter()
            .filter_map(|path| Some((identity(self.rows.get(path)?.cast())?, path)))
            .collect();
        let mut picked: Vec<(Vec<usize>, u32)> = (0..count)
            .filter_map(|at| {
                let row = identity(items.GetAt(at).and_then(|item| item.cast()))?;
                Some((paths.get(&row)?.to_vec(), at))
            })
            .collect();
        picked.sort_unstable();
        picked
    }

    /// A row in view, preferably one that `wanted` accepts. `None` before the rows are
    /// laid out.
    fn row_in_view(&self, wanted: impl Fn(&[usize]) -> bool) -> Option<&Vec<usize>> {
        let list = self.list_view.cast::<UIElement>().ok()?;
        let height = self.list_view.ActualHeight().ok()?;
        // `IsLoaded` は見ない。`ListView` の `Loaded` の時点では、並んだ行でもまだ立って
        // いない。
        let in_view = |row: &ListViewItem| {
            let tall = row.ActualHeight().unwrap_or(0.0);
            if tall <= 0.0 {
                return false;
            }
            // 使い回しを待つ行は、画面の外に置かれている。
            let top = row
                .TransformToVisual(&list)
                .and_then(|to| to.TransformPoint(Point { X: 0.0, Y: 0.0 }))
                .map_or(-1.0, |point| f64::from(point.Y));
            top >= 0.0 && top + tall <= height
        };
        let mut found = None;
        for path in self.shown.paths() {
            if !self.rows.get(path).is_some_and(in_view) {
                continue;
            }
            if wanted(path) {
                return Some(path);
            }
            found = found.or(Some(path));
        }
        found
    }

    /// Makes the `ListView`'s own selection the rows of `selected` it holds.
    fn write_native_selection(
        &self,
        selected: &[Vec<usize>],
        is_selected: impl Fn(&[usize]) -> bool,
    ) -> windows_core::Result<()> {
        let items = self.list_view.SelectedItems()?;
        let (mut kept, extra): (Vec<_>, Vec<_>) = self
            .native_selection()
            .into_iter()
            .partition(|(path, _)| is_selected(path));
        // 1 つずつ外すと、そのつど残りの並びを詰めることになる。外すほうが多ければ、
        // 空にしてから足し直す。
        if extra.len() > kept.len() {
            items.Clear()?;
            kept.clear();
        } else {
            deselect(&items, &extra)?;
        }
        // 作れなかった行は `ListView` に無い。
        let missing: Vec<&Vec<usize>> = selected
            .iter()
            .filter(|path| self.shown.index_of(path).is_some() && self.rows.contains_key(*path))
            .filter(|path| kept.binary_search_by(|(other, _)| other.cmp(path)).is_err())
            .collect();
        if missing.is_empty() {
            return Ok(());
        }
        let append = |path: &Vec<usize>| -> windows_core::Result<IInspectable> {
            let element = self.rows[path].cast::<IInspectable>()?;
            items.Append(&element)?;
            Ok(element)
        };
        // `ListView` は、何も選ばれていないところへ 1 つ目を足すと、その行まで画面を
        // 送る。見えている行を先に足しておけば動かない。
        let first = match items.Size()? {
            0 => self.row_in_view(&is_selected),
            _ => None,
        };
        let added = first.map(append).transpose()?;
        let wanted = kept.len() + missing.len();
        if missing.len() > ONE_BY_ONE && is_most(wanted, self.shown.paths().len()) {
            // ほとんどの行を選ぶなら、全部を選んでから余りを外すほうがずっと早い。
            self.list_view.SelectAll()?;
            let mut extra = self.native_selection();
            extra.retain(|(path, _)| !is_selected(path));
            return deselect(&items, &extra);
        }
        for path in missing {
            if Some(path) != first {
                append(path)?;
            }
        }
        if let (Some(path), Some(element)) = (first, added) {
            let mut at = 0;
            if !is_selected(path) && items.IndexOf(&element, &mut at)? {
                items.RemoveAt(at)?;
            }
        }
        Ok(())
    }
}

impl Tree {
    /// Puts the multiple selection surface in the frame, creating it the first time.
    pub(super) fn enter_multi(&self) -> Result<()> {
        if self.0.multi.borrow().is_none() {
            let list_view = self.create_multi_list()?;
            *self.0.multi.borrow_mut() = Some(MultiView {
                list_view,
                rows: HashMap::new(),
                shown: Rc::default(),
                wheel: None,
                pending_scroll: None,
            });
        }
        // ホイールの補助は、登録の新しいものからポインターの乗っている側を選ぶ。
        // 外した `TreeView` の登録を残すと、そちらへ吸われるので手放す (戻したときに
        // `Loaded` で登録し直される)。
        *self.0.wheel.borrow_mut() = None;
        let list_view = self.multi_list_view();
        if let Some(list_view) = list_view {
            let _ = self.0.native.SetChild(&list_view);
        }
        Ok(())
    }

    /// Puts the `TreeView` back in the frame.
    pub(super) fn leave_multi(&self) {
        if let Some(multi) = self.0.multi.borrow_mut().as_mut() {
            // `enter_multi` と同じ理由で、外す側の登録を手放す。
            multi.wheel = None;
        }
        let _ = self.0.native.SetChild(&self.0.tree_view);
    }

    fn multi_list_view(&self) -> Option<ListView> {
        self.0
            .multi
            .borrow()
            .as_ref()
            .map(|multi| multi.list_view.clone())
    }

    /// Creates the `ListView` and subscribes to it.
    fn create_multi_list(&self) -> Result<ListView> {
        let list_view = XamlReader::Load(&HSTRING::from(LIST_XAML))
            .and_then(|element| element.cast::<ListView>())
            .map_err(|e| to_error("create the tree's ListView", e))?;

        // 選択を書き戻すと `SelectionChanged` がその場で起きるので、再入は取りこぼしと
        // して扱える `try_with_mut` で受ける (その間は `silent` が立っている)。
        let state = UiThreadCell::new(Rc::downgrade(&self.0));
        let changed = SelectionChangedEventHandler::new(move |_, _| {
            let _ = state.try_with_mut(|weak| {
                if let Some(inner) = weak.upgrade() {
                    let tree = Tree(inner);
                    if !tree.0.silent.get() {
                        tree.on_multi_selection();
                    }
                }
            });
            Ok(())
        });
        list_view
            .SelectionChanged(&changed)
            .map_err(|e| to_error("subscribe to the tree's ListView", e))?;

        let state = UiThreadCell::new(Rc::downgrade(&self.0));
        let loaded = RoutedEventHandler::new(move |_, _| {
            let _ = state.try_with_mut(|weak| {
                if let Some(inner) = weak.upgrade() {
                    Tree(inner).on_multi_loaded();
                }
            });
            Ok(())
        });
        list_view
            .Loaded(&loaded)
            .map_err(|e| to_error("subscribe to the tree's ListView Loaded", e))?;
        self.watch_list_drags(&list_view)?;
        let _ = list_view.SetCanDragItems(self.0.drag.can_drag());
        Ok(list_view)
    }

    /// Registers the `ListView`'s `ScrollViewer` with the wheel helper, writes the
    /// selection again (each time it is put on screen) and scrolls to what was asked
    /// before it was loaded.
    fn on_multi_loaded(&self) {
        let pending = {
            let mut multi = self.0.multi.borrow_mut();
            let Some(multi) = multi.as_mut() else {
                return;
            };
            if multi.wheel.is_none() {
                if let Some(scroll) = crate::layout::scroll_viewer_within(&multi.list_view) {
                    multi.wheel = Some(crate::layout::register_list_scroll(
                        scroll,
                        self.0.hovered.clone(),
                    ));
                }
            }
            multi.pending_scroll.take()
        };
        // 載る前に行へ書いた `IsSelected` は、載るときに `ListView` に消される
        // (`List` と同じ)。覚えている選択を書き直す。見えている行が分かるように、先に
        // 並べておく。
        if let Some(list_view) = self.multi_list_view() {
            let _ = list_view.UpdateLayout();
        }
        self.multi_write_selection();
        if let Some(path) = pending {
            self.multi_scroll_to(&path);
        }
    }

    /// The path of the row shown as `object`, or whose content it is.
    pub(super) fn multi_path_of(&self, object: &impl Interface) -> Option<Vec<usize>> {
        let multi = self.0.multi.borrow();
        let is_row = |row: &ListViewItem| {
            crate::keys::same(row, object)
                || row
                    .Content()
                    .is_ok_and(|content| crate::keys::same(&content, object))
        };
        let mut rows = multi.as_ref()?.rows.iter();
        rows.find(|(_, row)| is_row(row))
            .map(|(path, _)| path.clone())
    }

    /// The row of the item at `path`.
    pub(super) fn multi_row(&self, path: &[usize]) -> Option<ListViewItem> {
        self.0.multi.borrow().as_ref()?.rows.get(path).cloned()
    }

    /// Forgets the rows and shows the visible items anew.
    pub(super) fn multi_rebuild(&self) -> Result<()> {
        // 前の行 (や `TreeView` の節) の受け皿にいるウィジェットは先に外す。XAML の
        // 要素は親を 1 つしか持てない。
        self.release_cells();
        let Some(list_view) = self.multi_list_view() else {
            return Ok(());
        };
        self.without_notifying(|_| {
            let _ = list_view.Items().and_then(|items| items.Clear());
        });
        if let Some(multi) = self.0.multi.borrow_mut().as_mut() {
            multi.rows.clear();
            multi.shown = Rc::default();
        }
        self.multi_sync();
        Ok(())
    }

    /// Makes the rows of the visible items that have none yet. `false` if the items were
    /// replaced meanwhile.
    fn make_multi_rows(&self, wanted: &VisibleItems) -> Result<bool> {
        // 行を組み立てる間はアプリの関数が動くので、何も借りずに進める。
        let items = self.items();
        let generation = self.0.rows.generation();
        for path in wanted.paths() {
            let made = {
                let multi = self.0.multi.borrow();
                multi
                    .as_ref()
                    .is_none_or(|multi| multi.rows.contains_key(path))
            };
            let Some(item) = TreeItem::at(&items, path).filter(|_| !made) else {
                continue;
            };
            let siblings = match TreeItem::at(&items, &path[..path.len() - 1]) {
                Some(parent) => parent.children.len(),
                None => items.len(),
            };
            let selectable = TreeItem::selectable(&items, path);
            let row = self.build_multi_row(path, item, selectable, siblings)?;
            if self.0.rows.generation() != generation {
                return Ok(false);
            }
            if let Some(multi) = self.0.multi.borrow_mut().as_mut() {
                multi.rows.insert(path.clone(), row);
            }
        }
        Ok(true)
    }

    /// Builds one row.
    fn build_multi_row(
        &self,
        path: &[usize],
        item: &TreeItem,
        selectable: bool,
        siblings: usize,
    ) -> Result<ListViewItem> {
        let native = self.new_multi_item(path, selectable, siblings)?;
        let content = self.row_content(path, item, selectable)?;
        native
            .SetContent(&content)
            .map_err(|e| to_error("set the tree row content", e))?;
        Ok(native)
    }

    /// Creates the `ListViewItem` of one row, without its content.
    fn new_multi_item(
        &self,
        path: &[usize],
        selectable: bool,
        siblings: usize,
    ) -> Result<ListViewItem> {
        let native = new_row_item()?;
        let _ = native.SetHorizontalContentAlignment(HorizontalAlignment::Stretch);
        // 行の余白は `List` と同じ。選べない行は余白を行の中身へ移し、字下げも含めて
        // 行の全体で押下を受け止める (`List` の選べない行と同じ形)。字下げは内側の
        // 余白で付けるので、どちらでも中身の左が段の分だけ下がる。
        let _ = native.SetPadding(item_padding(selectable));

        // 支援技術には、木の中の深さと兄弟の中の位置を伝える。
        let _ = AutomationProperties::SetLevel(&native, path.len() as i32);
        let _ = AutomationProperties::SetPositionInSet(
            &native,
            path.last().map_or(1, |index| *index as i32 + 1),
        );
        let _ = AutomationProperties::SetSizeOfSet(&native, siblings as i32);

        self.listen_multi_keys(&native, path)?;
        Ok(native)
    }

    /// Builds what a row shows: the chevron, and the text or the widget.
    pub(super) fn multi_line(
        &self,
        path: &[usize],
        item: &TreeItem,
        selectable: bool,
    ) -> Result<UIElement> {
        let line = XamlReader::Load(&HSTRING::from(ROW_XAML))
            .and_then(|element| element.cast::<XamlGrid>())
            .map_err(|e| to_error("create the tree row", e))?;
        // 選べない行の余白は、ここで行の中身に付ける ([`Tree::build_multi_row`])。
        let depth = path.len().saturating_sub(1) as f64;
        let inner = match selectable {
            true => Thickness {
                Left: 0.0,
                Top: 0.0,
                Right: 0.0,
                Bottom: 0.0,
            },
            false => item_padding(true),
        };
        let _ = line.SetPadding(Thickness {
            Left: inner.Left + INDENT * depth,
            ..inner
        });
        if !selectable {
            // 山形のボタンは自分で押下を受けるので、ここまで届かず開閉できる。
            hold_unselectable_press(&line)?;
        }
        let twisty = line
            .Children()
            .and_then(|children| children.GetAt(0))
            .and_then(|child| child.cast::<XamlButton>())
            .map_err(|e| to_error("get the tree row's chevron", e))?;
        let glyph = twisty
            .Content()
            .and_then(|content| content.cast::<FontIcon>())
            .map_err(|e| to_error("get the tree row's chevron", e))?;
        let glyph = match item.is_leaf() {
            // 葉は山形の場所だけを空けて、文字の左端をそろえる。
            true => {
                let _ = twisty.SetOpacity(0.0);
                let _ = twisty.SetIsHitTestVisible(false);
                None
            }
            false => {
                let state = UiThreadCell::new(Rc::downgrade(&self.0));
                let target = path.to_vec();
                let clicked = RoutedEventHandler::new(move |_, _| {
                    if let Some(inner) = state.try_with_mut(|weak| weak.upgrade()).flatten() {
                        let tree = Tree(inner);
                        let expanded = tree.is_expanded(&target);
                        tree.toggle(&target, !expanded);
                    }
                    Ok(())
                });
                twisty
                    .Click(&clicked)
                    .map_err(|e| to_error("subscribe to the tree row's chevron", e))?;
                Some(glyph)
            }
        };

        // 文字は `List` と同じ組み方 (選べない項目は淡くなる)。行ごと無効にはしない
        // (山形まで押せなくなる)。ウィジェットの項目は受け皿に入れ、淡くしない。列の
        // 指定もアプリのウィジェットではなく受け皿へ書く。選べない行の押下は行の全体
        // (`line`) が受け止めるので、受け皿では止めない。
        let content: UIElement = match self.0.rows.holds_widgets() {
            true => self.widget_holder(path, false)?,
            false => {
                item_content(&item.label, item.detail.as_deref(), selectable)?.native_element()
            }
        };
        if let Ok(framework) = content.cast::<FrameworkElement>() {
            let _ = XamlGrid::SetColumn(&framework, 1);
        }
        // 単一選択の木と同じく、行の名前は文字から付ける (山形のボタンは入れない)。
        name_row_on_load(&content);
        line.Children()
            .and_then(|children| children.Append(&content))
            .map_err(|e| to_error("add to the tree row", e))?;
        if let Some(glyph) = glyph {
            show_glyph(&glyph, self.is_expanded(path));
            let mut cells = self.0.cells.borrow_mut();
            cells.entry(path.to_vec()).or_default().glyph = Some(glyph);
        }
        line.cast::<UIElement>()
            .map_err(|e| to_error("convert the tree row", e))
    }

    /// ← / → on a row collapse and expand it, as in `TreeView`: → expands a collapsed
    /// branch or moves to its first child, ← collapses an expanded branch or moves to
    /// the parent. They are mirrored right to left. Keys a control inside the row gets
    /// are left to it.
    fn listen_multi_keys(&self, native: &ListViewItem, path: &[usize]) -> Result<()> {
        let state = UiThreadCell::new(Rc::downgrade(&self.0));
        let target = path.to_vec();
        let row = native.clone();
        let handler = KeyEventHandler::new(move |sender, args| {
            let Some(args) = args.as_ref() else {
                return Ok(());
            };
            // 行の中のコントロール (ウィジェットの項目) が受けたキーは、そのコントロールの
            // もの。行そのものにフォーカスがあるときだけ開閉する (`List` と同じ)。
            let on_row = match (args.OriginalSource(), sender.as_ref()) {
                (Ok(source), Some(sender)) => &source == sender,
                _ => false,
            };
            if !on_row {
                return Ok(());
            }
            let rtl = row.FlowDirection() == Ok(FlowDirection::RightToLeft);
            let key = match (args.Key().unwrap_or(VirtualKey::None), rtl) {
                (VirtualKey::Left, false) | (VirtualKey::Right, true) => VirtualKey::Left,
                (VirtualKey::Right, false) | (VirtualKey::Left, true) => VirtualKey::Right,
                _ => return Ok(()),
            };
            let handled = state
                .try_with_mut(|weak| {
                    weak.upgrade()
                        .is_some_and(|inner| Tree(inner).on_multi_arrow(&target, key))
                })
                .unwrap_or(false);
            if handled {
                let _ = args.SetHandled(true);
            }
            Ok(())
        });
        native
            .KeyDown(&handler)
            .map_err(|e| to_error("subscribe to tree row keys", e))?;
        Ok(())
    }

    /// ← (`VirtualKey::Left`) or → on the row at `path`. Returns whether it was used.
    fn on_multi_arrow(&self, path: &[usize], key: VirtualKey) -> bool {
        let branch = TreeItem::at(&self.0.items.borrow(), path).is_some_and(|item| !item.is_leaf());
        let expanded = self.is_expanded(path);
        match key {
            VirtualKey::Right if branch && !expanded => {
                self.toggle(path, true);
                true
            }
            VirtualKey::Right if branch => {
                let mut child = path.to_vec();
                child.push(0);
                self.focus_multi_row(&child)
            }
            VirtualKey::Left if branch && expanded => {
                self.toggle(path, false);
                true
            }
            VirtualKey::Left if path.len() > 1 => self.focus_multi_row(&path[..path.len() - 1]),
            _ => false,
        }
    }

    /// Moves the keyboard focus to the row at `path` (the selection stays).
    fn focus_multi_row(&self, path: &[usize]) -> bool {
        let (list_view, item) = {
            let multi = self.0.multi.borrow();
            let Some(multi) = multi.as_ref() else {
                return false;
            };
            let Some(item) = multi.rows.get(path) else {
                return false;
            };
            (multi.list_view.clone(), item.clone())
        };
        if item.Focus(FocusState::Keyboard).unwrap_or(false) {
            return true;
        }
        // 画面の外の行はツリーに載っていないので、送ってから移す。
        if let Ok(element) = item.cast::<IInspectable>() {
            let _ = list_view.ScrollIntoView(&element);
            let _ = list_view.UpdateLayout();
        }
        item.Focus(FocusState::Keyboard).unwrap_or(false)
    }

    /// Gives the selected rows about to come back to the `ListView` a new `ListViewItem`
    /// with the same content.
    ///
    /// A `ListViewItem` taken out of its `ListView` while selected loses its selection
    /// indicator (the bar at its left). Put back still selected, WinUI does not make the
    /// indicator again, since the selected state has not changed, and the next time the
    /// pointer comes onto the row it writes the indicator's color without checking that
    /// it is there: the app crashes (Windows App SDK 2.7.2, `Microsoft.UI.Xaml.dll`
    /// 3.3.0.0). A row that has not been on screen yet has no such state and stays.
    fn renew_selected_rows(&self, wanted: &VisibleItems) {
        let stale: Vec<(Vec<usize>, ListViewItem)> = {
            let multi = self.0.multi.borrow();
            let Some(multi) = multi.as_ref() else {
                return;
            };
            let selected = self.0.selected.borrow();
            selected
                .iter()
                .filter(|path| {
                    wanted.index_of(path).is_some() && multi.shown.index_of(path).is_none()
                })
                .filter_map(|path| Some((path.clone(), multi.rows.get(path)?.clone())))
                // 画面に出たことがあれば、テンプレートから作った子を持っている。
                .filter(|(_, row)| VisualTreeHelper::GetChildrenCount(row).unwrap_or(0) > 0)
                .collect()
        };
        let items = self.items();
        for (path, old) in stale {
            let siblings = match TreeItem::at(&items, &path[..path.len() - 1]) {
                Some(parent) => parent.children.len(),
                None => items.len(),
            };
            let selectable = TreeItem::selectable(&items, &path);
            let renewed = self
                .new_multi_item(&path, selectable, siblings)
                .and_then(|row| {
                    // 要素は親を 1 つしか持てないので、前の行から外してから渡す。
                    old.Content()
                        .and_then(|content| {
                            old.SetContent(None::<&IInspectable>)?;
                            row.SetContent(&content)
                        })
                        .map_err(|e| to_error("move the tree row content", e))?;
                    Ok(row)
                });
            match renewed {
                Ok(row) => {
                    if let Some(multi) = self.0.multi.borrow_mut().as_mut() {
                        multi.rows.insert(path, row);
                    }
                }
                Err(error) => eprintln!("naui-windows: failed to renew a tree row: {error}"),
            }
        }
    }

    /// Where the keyboard focus goes if it is on a row about to be taken out: the nearest
    /// ancestor that stays, that is, the branch being collapsed. Left alone, the `ListView`
    /// gives it to the row that moves up into the same place, the one after the branch.
    fn focus_after_hiding(&self, wanted: &VisibleItems) -> Option<(ListViewItem, FocusState)> {
        let multi = self.0.multi.borrow();
        let multi = multi.as_ref()?;
        let hidden = multi.shown.paths().iter();
        hidden
            .filter(|path| wanted.index_of(path).is_none())
            .find_map(|path| {
                let state = multi.rows.get(path)?.FocusState().ok()?;
                (state != FocusState::Unfocused).then_some((path, state))
            })
            .and_then(|(path, state)| {
                let branch = (1..path.len())
                    .rev()
                    .map(|depth| &path[..depth])
                    .find(|ancestor| wanted.index_of(ancestor).is_some())?;
                Some((multi.rows.get(branch)?.clone(), state))
            })
    }

    /// Makes the `ListView` hold exactly the visible rows, adding and removing only
    /// those that changed (so the scroll position stays), updates the chevrons and
    /// writes the selection back.
    pub(super) fn multi_sync(&self) {
        let wanted = {
            let expanded = self.0.expanded.borrow();
            let items = self.0.items.borrow();
            Rc::new(VisibleItems::new(&items, |path| expanded.contains(path)))
        };
        match self.make_multi_rows(&wanted) {
            Ok(true) => {}
            // 差し替えられたときは、新しい項目で出し直すのを待っている。
            Ok(false) => return,
            // 作れなかった行は抜かして、残りを出す。
            Err(error) => eprintln!("naui-windows: failed to build a tree row: {error}"),
        }
        self.renew_selected_rows(&wanted);
        let focus = self.focus_after_hiding(&wanted);
        {
            let multi = self.0.multi.borrow();
            let Some(multi) = multi.as_ref() else {
                return;
            };
            let Ok(items) = multi.list_view.Items() else {
                return;
            };
            let selected = self.0.selected.borrow();
            let previous = self.0.silent.replace(true);
            // 選んだ行の出し入れは、`ListView` の選択への足し引きにもなる。多ければ、選択を
            // 空にして行だけを動かし、最後の `multi_write_selection` でまとめて選び直す。
            let (moving, staying) =
                selected.iter().fold((0, 0), |(moving, staying), path| {
                    match (
                        multi.shown.index_of(path).is_some(),
                        wanted.index_of(path).is_some(),
                    ) {
                        (true, true) => (moving, staying + 1),
                        (false, true) => (moving + 1, staying + 1),
                        (true, false) => (moving + 1, staying),
                        (false, false) => (moving, staying),
                    }
                });
            let rewrites = moving > ONE_BY_ONE
                && (moving > staying || is_most(staying, wanted.paths().len()))
                && multi.list_view.IsLoaded().unwrap_or(false)
                && multi
                    .list_view
                    .SelectedItems()
                    .and_then(|picked| picked.Clear())
                    .is_ok();
            // どちらも深さ優先の順 (パスの辞書順) なので、並べて突き合わせる。
            let (mut old, mut new, mut at) = (0, 0, 0u32);
            let (shown, wanted) = (multi.shown.paths(), wanted.paths());
            while old < shown.len() || new < wanted.len() {
                match (shown.get(old), wanted.get(new)) {
                    (Some(a), Some(b)) if a == b => {
                        old += 1;
                        new += 1;
                        at += u32::from(multi.rows.contains_key(a));
                    }
                    (Some(a), b) if b.is_none_or(|b| a < b) => {
                        if multi.rows.contains_key(a) {
                            let _ = items.RemoveAt(at);
                        }
                        old += 1;
                    }
                    (_, Some(b)) => {
                        new += 1;
                        let Some(row) = multi.rows.get(b) else {
                            continue;
                        };
                        // 入れる行の `IsSelected` を、覚えている選択に合わせてから入れる。
                        // `ListView` は入れた行の `IsSelected` を自分の選択として拾い、
                        // あとから書いた分は行を組むときに消してしまう。抜いたときの
                        // `IsSelected` が残っていると、外した選択が戻ってくる。
                        let picked = !rewrites && selected.binary_search(b).is_ok();
                        let _ = row.SetIsSelected(picked);
                        if let Ok(element) = row.cast::<IInspectable>() {
                            let _ = items.InsertAt(at, &element);
                        }
                        at += 1;
                    }
                    // 前の腕で済んでいる。
                    (Some(_), None) => old += 1,
                    (None, None) => break,
                }
            }
            self.0.silent.set(previous);
            let expanded = self.0.expanded.borrow();
            for (path, cell) in self.0.cells.borrow().iter() {
                if let Some(glyph) = &cell.glyph {
                    show_glyph(glyph, expanded.contains(path));
                }
            }
        }
        if let Some(multi) = self.0.multi.borrow_mut().as_mut() {
            multi.shown = wanted;
        }
        // `ListView` は行を抜いたときに自分でフォーカスを移すので、そのあとに移す。
        if let Some((row, state)) = focus {
            let _ = row.Focus(state);
        }
        self.multi_write_selection();
    }

    /// Writes the remembered selection into the `ListView` (no notification). Hidden
    /// items have no row there; they are written when they come back.
    ///
    /// It goes through `SelectedItems` for the reason given in
    /// [`MultiView::native_selection`], and touches only what differs. The view does not
    /// move.
    pub(super) fn multi_write_selection(&self) {
        let multi = self.0.multi.borrow();
        let Some(multi) = multi.as_ref() else {
            return;
        };
        let selected = self.0.selected.borrow();
        let is_selected = |path: &[usize]| {
            selected
                .binary_search_by(|other| other.as_slice().cmp(path))
                .is_ok()
        };
        let previous = self.0.silent.replace(true);
        if multi.list_view.IsLoaded().unwrap_or(false) {
            let _ = multi.write_native_selection(&selected, is_selected);
        } else {
            // 載る前の `ListView` の選択は、載るときに消える。行にだけ書いておき、
            // `Loaded` で書き直す。
            for path in multi.shown.paths() {
                if let Some(row) = multi.rows.get(path) {
                    let _ = row.SetIsSelected(is_selected(path));
                }
            }
        }
        self.0.silent.set(previous);
    }

    /// When the user changed the selection in the `ListView`.
    fn on_multi_selection(&self) {
        let native: Vec<Vec<usize>> = {
            let multi = self.0.multi.borrow();
            let Some(multi) = multi.as_ref() else {
                return;
            };
            let picked = multi.native_selection();
            picked.into_iter().map(|(path, _)| path).collect()
        };
        let before = self.0.selected.borrow().clone();
        let (shown, hidden): (Vec<_>, Vec<_>) = before
            .iter()
            .cloned()
            .partition(|path| self.is_path_shown(path));
        // 見えている選択が覚えているとおりなら、何も変わっていない。枝を閉じて行を
        // 抜いた分や、自分で書いた分が遅れて届いたもの。ここで選び直しとして扱うと、
        // 隠れた選択を落としてしまう。
        if native == shown {
            return;
        }
        // Ctrl は足し引きなので隠れた選択を残し、ふつうのクリックと Shift の範囲は
        // 選び直しなので落とす (`List` の窓の外の行と同じ決まり)。
        let gesture = crate::table::selection_gesture();
        let mut picked = native.clone();
        if keeps_hidden_selection(&shown, &native, gesture) {
            picked.extend(hidden);
        }
        let picked = self
            .0
            .mode
            .get()
            .normalize_paths(&self.0.items.borrow(), &picked);
        *self.0.selected.borrow_mut() = picked.clone();
        // Ctrl + A や Shift の範囲は選べない項目にも届くので、ここで外して書き戻す。
        let visible: Vec<Vec<usize>> = picked
            .iter()
            .filter(|path| self.is_path_shown(path))
            .cloned()
            .collect();
        if visible != native {
            self.multi_write_selection();
        }
        if picked != before {
            let first = picked.first().cloned().unwrap_or_default();
            self.0.handler.emit(&first);
        }
    }

    /// Scrolls the row at `path` into view (its ancestors are already expanded).
    pub(super) fn multi_scroll_to(&self, path: &[usize]) {
        let mut multi = self.0.multi.borrow_mut();
        let Some(multi) = multi.as_mut() else {
            return;
        };
        let Some(row) = multi.rows.get(path) else {
            return;
        };
        if !multi.list_view.IsLoaded().unwrap_or(false) {
            multi.pending_scroll = Some(path.to_vec());
            return;
        }
        if let Ok(element) = row.cast::<IInspectable>() {
            let _ = multi.list_view.ScrollIntoView(&element);
        }
    }

    /// The `ListView` of the multiple selection surface. `None` while the tree has
    /// single selection and has never had multiple selection.
    pub(super) fn native_multi_list_view(&self) -> Option<ListView> {
        self.multi_list_view()
    }
}

/// Whether selecting every row and taking the rest out is the shorter way to select
/// `wanted` rows of `rows`.
fn is_most(wanted: usize, rows: usize) -> bool {
    wanted > rows / 2
}

/// Takes rows out of the `ListView`'s selection by their places in it.
fn deselect(items: &IVector<IInspectable>, rows: &[(Vec<usize>, u32)]) -> windows_core::Result<()> {
    let mut places: Vec<u32> = rows.iter().map(|(_, at)| *at).collect();
    places.sort_unstable();
    // 後ろから外せば、残りの番号はずれない。
    for at in places.into_iter().rev() {
        items.RemoveAt(at)?;
    }
    Ok(())
}

/// Shows on a chevron whether its branch is expanded.
fn show_glyph(glyph: &FontIcon, expanded: bool) {
    let _ = glyph.SetGlyph(&HSTRING::from(match expanded {
        true => GLYPH_EXPANDED,
        false => GLYPH_COLLAPSED,
    }));
}
