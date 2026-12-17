//! The sidebar of a window (`UISplitViewController`).
//!
//! UIKit decides from the width whether the sidebar sits beside the content or the two
//! are shown one at a time with a back button, as it does for every split view on iPad
//! and iPhone.
//!
//! The items are a `UICollectionView` list in UIKit's sidebar appearance, the one the
//! sidebar of the Files app has.

use std::cell::{Cell, RefCell};
use std::ptr::NonNull;
use std::rc::{Rc, Weak};

use naui_core::{
    sidebar_item, sidebar_len, sidebar_menu_can_choose, SidebarAutoChange, SidebarAutoCollapse,
    SidebarItem, SidebarSection, DEFAULT_SIDEBAR_WIDTH, SIDEBAR_COLLAPSE_CONTENT_WIDTH,
    SIDEBAR_MIN_WIDTH,
};
use objc2::rc::Retained;
use objc2::runtime::{NSObjectProtocol, ProtocolObject};
use objc2::{
    define_class, msg_send, sel, ClassType, DefinedClass, MainThreadMarker, MainThreadOnly,
};
use objc2_core_foundation::CGPoint;
use objc2_foundation::{NSIndexPath, NSInteger, NSObject, NSString};
use objc2_ui_kit::{
    NSCollectionLayoutEnvironment, NSCollectionLayoutSection, NSIndexPathUIKitAdditions,
    UICollectionElementKindSectionHeader, UICollectionLayoutListAppearance,
    UICollectionLayoutListConfiguration, UICollectionLayoutListHeaderMode,
    UICollectionReusableView, UICollectionView, UICollectionViewCell,
    UICollectionViewCompositionalLayout, UICollectionViewDataSource, UICollectionViewDelegate,
    UICollectionViewListCell, UICollectionViewScrollPosition, UIColor, UIContextMenuConfiguration,
    UIImage, UINavigationController, UIResponder, UIScrollViewDelegate, UISplitViewController,
    UISplitViewControllerColumn, UISplitViewControllerDelegate, UISplitViewControllerDisplayMode,
    UISplitViewControllerSplitBehavior, UISplitViewControllerStyle, UISwipeGestureRecognizer,
    UISwipeGestureRecognizerDirection, UIView, UIViewController,
};

use crate::popup::PopupMenu;
use crate::trampoline::ValueHandler;

struct SidebarInner {
    split: Retained<UISplitViewController>,
    controller: Retained<SidebarController>,
    navigation: Retained<UINavigationController>,
    list: Retained<UICollectionView>,
    sections: RefCell<Vec<SidebarSection>>,
    selected: Cell<Option<usize>>,
    width: Cell<f64>,
    auto_collapse: Cell<bool>,
    /// Decides the automatic collapsing while the two sit side by side.
    auto: RefCell<SidebarAutoCollapse>,
    /// Whether it is collapsed, as last known. Changes from elsewhere are notified.
    collapsed: Cell<bool>,
    attached: Cell<bool>,
    on_select: ValueHandler<usize>,
    on_resize: ValueHandler<f64>,
    on_collapse: ValueHandler<bool>,
    on_menu_select: ValueHandler<(usize, Vec<usize>)>,
    /// The menu of the item whose menu is open, kept alive while UIKit shows it.
    menu: RefCell<Option<PopupMenu>>,
}

type Owner = RefCell<Weak<SidebarInner>>;

define_class!(
    /// The controller of the sidebar's column, and the delegate of its list and of the
    /// split view.
    #[unsafe(super(UIViewController, UIResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "NauiSidebarController"]
    #[ivars = Owner]
    struct SidebarController;

    unsafe impl NSObjectProtocol for SidebarController {}

    impl SidebarController {
        #[unsafe(method(viewDidLayoutSubviews))]
        fn view_did_layout_subviews(&self) {
            let _: () = unsafe { msg_send![super(self), viewDidLayoutSubviews] };
            self.sync_later();
        }

        #[unsafe(method(viewDidAppear:))]
        fn view_did_appear(&self, animated: bool) {
            let _: () = unsafe { msg_send![super(self), viewDidAppear: animated] };
            self.sync_later();
        }

        #[unsafe(method(viewDidDisappear:))]
        fn view_did_disappear(&self, animated: bool) {
            let _: () = unsafe { msg_send![super(self), viewDidDisappear: animated] };
            self.sync_later();
        }

        // 狭い画面で一覧を横にスワイプすると、離れたばかりの中身へ戻る。
        #[unsafe(method(nauiSwipeToContent:))]
        fn swipe_to_content(&self, _gesture: &UISwipeGestureRecognizer) {
            if let Some(inner) = self.ivars().borrow().upgrade() {
                Sidebar(inner).show_content();
            }
        }
    }

    unsafe impl UISplitViewControllerDelegate for SidebarController {
        // 狭い画面では中身を先に見せる。一覧へは戻るボタンで行ける。
        #[unsafe(method(splitViewController:topColumnForCollapsingToProposedTopColumn:))]
        fn top_column(
            &self,
            _split: &UISplitViewController,
            _proposed: UISplitViewControllerColumn,
        ) -> UISplitViewControllerColumn {
            UISplitViewControllerColumn::Secondary
        }

        #[unsafe(method(splitViewController:willChangeToDisplayMode:))]
        fn will_change(
            &self,
            _split: &UISplitViewController,
            _mode: UISplitViewControllerDisplayMode,
        ) {
            self.sync_later();
        }
    }

    unsafe impl UIScrollViewDelegate for SidebarController {}

    unsafe impl UICollectionViewDataSource for SidebarController {
        #[unsafe(method(numberOfSectionsInCollectionView:))]
        fn section_count(&self, _list: &UICollectionView) -> NSInteger {
            self.read(0, |inner| inner.sections.borrow().len() as NSInteger)
        }

        #[unsafe(method(collectionView:numberOfItemsInSection:))]
        fn item_count(&self, _list: &UICollectionView, section: NSInteger) -> NSInteger {
            self.read(0, |inner| {
                inner
                    .sections
                    .borrow()
                    .get(section as usize)
                    .map_or(0, |section| section.len() as NSInteger)
            })
        }

        #[unsafe(method_id(collectionView:cellForItemAtIndexPath:))]
        fn cell(
            &self,
            list: &UICollectionView,
            path: &NSIndexPath,
        ) -> Retained<UICollectionViewCell> {
            let cell = list.dequeueReusableCellWithReuseIdentifier_forIndexPath(
                &NSString::from_str(REUSE),
                path,
            );
            let item = self.read(None, |inner| {
                let index = inner.index_at(path)?;
                sidebar_item(&inner.sections.borrow(), index).cloned()
            });
            if let (Some(cell), Some(item)) = (cell.downcast_ref(), item) {
                fill(cell, &item);
            }
            cell
        }

        #[unsafe(method_id(collectionView:viewForSupplementaryElementOfKind:atIndexPath:))]
        fn header(
            &self,
            list: &UICollectionView,
            kind: &NSString,
            path: &NSIndexPath,
        ) -> Retained<UICollectionReusableView> {
            let view = list
                .dequeueReusableSupplementaryViewOfKind_withReuseIdentifier_forIndexPath(
                    kind,
                    &NSString::from_str(REUSE),
                    path,
                );
            let title = self.read(None, |inner| inner.title_of(path.section()));
            if let Some(header) = view.downcast_ref::<UICollectionViewListCell>() {
                // 見出しのセルなので、sidebar 様式の見出しの形が返る。
                let content = header.defaultContentConfiguration();
                content.setText(title.map(|title| NSString::from_str(&title)).as_deref());
                header.setContentConfiguration(Some(ProtocolObject::from_ref(&*content)));
            }
            view
        }
    }

    unsafe impl UICollectionViewDelegate for SidebarController {
        #[unsafe(method(collectionView:shouldHighlightItemAtIndexPath:))]
        fn should_highlight(&self, _list: &UICollectionView, path: &NSIndexPath) -> bool {
            self.is_enabled(path)
        }

        #[unsafe(method(collectionView:shouldSelectItemAtIndexPath:))]
        fn should_select(&self, _list: &UICollectionView, path: &NSIndexPath) -> bool {
            self.is_enabled(path)
        }

        #[unsafe(method(collectionView:didSelectItemAtIndexPath:))]
        fn did_select(&self, _list: &UICollectionView, path: &NSIndexPath) {
            let Some(inner) = self.ivars().borrow().upgrade() else {
                return;
            };
            if let Some(index) = inner.index_at(path) {
                let sidebar = Sidebar(inner);
                sidebar.choose(index);
                sidebar.show_content();
            }
        }

        // 長押し（ポインタでは副ボタンのクリック）で、行のメニューを UIKit が出す。
        #[unsafe(method_id(collectionView:contextMenuConfigurationForItemAtIndexPath:point:))]
        fn context_menu(
            &self,
            list: &UICollectionView,
            path: &NSIndexPath,
            _point: CGPoint,
        ) -> Option<Retained<UIContextMenuConfiguration>> {
            self.menu_of(list, path)
        }
    }
);

/// The name the cells and the headings are reused under.
const REUSE: &str = "naui";

/// Writes an item into its cell.
fn fill(cell: &UICollectionViewListCell, item: &SidebarItem) {
    // 一覧の様式に合わせた余白・文字・アイコンの色を UIKit が決める。
    let content = cell.defaultContentConfiguration();
    content.setText(Some(&NSString::from_str(&item.label)));
    if let Some(icon) = item.icon {
        let image = UIImage::systemImageNamed(&NSString::from_str(icon.sf_symbol()));
        content.setImage(image.as_deref());
    }
    // 2 行目は、一覧の様式が決める小さく淡い文字で出る。
    if let Some(detail) = &item.detail {
        content.setSecondaryText(Some(&NSString::from_str(detail)));
    }
    if !item.enabled {
        let dimmed = UIColor::tertiaryLabelColor();
        content.textProperties().setColor(&dimmed);
        content.secondaryTextProperties().setColor(&dimmed);
        content.imageProperties().setTintColor(Some(&dimmed));
    }
    cell.setContentConfiguration(Some(ProtocolObject::from_ref(&*content)));
}

/// The list in the sidebar appearance. `controller` is asked which groups have a heading.
fn new_list(mtm: MainThreadMarker, controller: &SidebarController) -> Retained<UICollectionView> {
    let weak = objc2::rc::Weak::from(controller);
    let provider = block2::RcBlock::new(
        move |section: NSInteger,
              environment: NonNull<ProtocolObject<dyn NSCollectionLayoutEnvironment>>|
              -> *mut NSCollectionLayoutSection {
            let configuration = UICollectionLayoutListConfiguration::initWithAppearance(
                UICollectionLayoutListConfiguration::alloc(mtm),
                UICollectionLayoutListAppearance::Sidebar,
            );
            let titled = weak
                .load()
                .is_some_and(|it| it.read(None, |inner| inner.title_of(section)).is_some());
            configuration.setHeaderMode(if titled {
                UICollectionLayoutListHeaderMode::Supplementary
            } else {
                UICollectionLayoutListHeaderMode::None
            });
            // SAFETY: UIKit が渡す、呼び出しの間は生きている環境。
            let environment = unsafe { environment.as_ref() };
            let section = NSCollectionLayoutSection::sectionWithListConfiguration_layoutEnvironment(
                &configuration,
                environment,
            );
            Retained::autorelease_return(section)
        },
    );
    // SAFETY: ブロックは UIKit が写して持つ。
    let layout = unsafe {
        UICollectionViewCompositionalLayout::initWithSectionProvider(
            UICollectionViewCompositionalLayout::alloc(mtm),
            block2::RcBlock::as_ptr(&provider),
        )
    };
    let list = UICollectionView::initWithFrame_collectionViewLayout(
        UICollectionView::alloc(mtm),
        objc2_core_foundation::CGRect::ZERO,
        &layout,
    );
    let (reuse, class) = (NSString::from_str(REUSE), UICollectionViewListCell::class());
    // SAFETY: どちらも UICollectionViewCell の子のクラスで、見出しの種類は UIKit の定数。
    unsafe {
        list.registerClass_forCellWithReuseIdentifier(Some(class), &reuse);
        list.registerClass_forSupplementaryViewOfKind_withReuseIdentifier(
            Some(class),
            UICollectionElementKindSectionHeader,
            &reuse,
        );
    }
    list.setDataSource(Some(ProtocolObject::from_ref(controller)));
    // SAFETY: コントローラはこのサイドバーが持ち続ける。
    unsafe { list.setDelegate(Some(ProtocolObject::from_ref(controller))) };
    list
}

impl SidebarController {
    /// The menu of the item at `path`, for UIKit to show as the row's own.
    fn menu_of(
        &self,
        list: &UICollectionView,
        path: &NSIndexPath,
    ) -> Option<Retained<UIContextMenuConfiguration>> {
        let inner = self.ivars().borrow().upgrade()?;
        let index = inner.index_at(path)?;
        let items = sidebar_item(&inner.sections.borrow(), index)
            .filter(|item| item.enabled && !item.menu.is_empty())?
            .menu
            .clone();
        let menu = PopupMenu::new(self.mtm());
        menu.set_items(&items);
        let weak = Rc::downgrade(&inner);
        menu.on_select(move |path| {
            if let Some(inner) = weak.upgrade() {
                inner.on_menu_select.emit((index, path.to_vec()));
            }
        });
        let configuration = menu.row_configuration(list.contextMenuInteraction());
        *inner.menu.borrow_mut() = Some(menu);
        configuration
    }

    fn read<T>(&self, default: T, f: impl FnOnce(&SidebarInner) -> T) -> T {
        self.ivars()
            .borrow()
            .upgrade()
            .map_or(default, |inner| f(&inner))
    }

    /// Whether the item at `path` can be chosen.
    fn is_enabled(&self, path: &NSIndexPath) -> bool {
        self.read(false, |inner| {
            inner.index_at(path).is_some_and(|index| {
                sidebar_item(&inner.sections.borrow(), index).is_some_and(|item| item.enabled)
            })
        })
    }

    /// Looks at the width and at whether it is collapsed once UIKit is done.
    fn sync_later(&self) {
        let weak = self.ivars().borrow().clone();
        crate::main_thread::defer(self.mtm(), move || {
            if let Some(inner) = weak.upgrade() {
                Sidebar(inner).sync();
            }
        });
    }
}

impl SidebarInner {
    /// The running number of the item at `path`.
    fn index_at(&self, path: &NSIndexPath) -> Option<usize> {
        let sections = self.sections.borrow();
        let (section, row) = (path.section() as usize, path.row() as usize);
        (row < sections.get(section)?.len()).then(|| {
            let before: usize = sections[..section].iter().map(SidebarSection::len).sum();
            before + row
        })
    }

    /// The heading of a group.
    fn title_of(&self, section: NSInteger) -> Option<String> {
        self.sections.borrow().get(section as usize)?.title.clone()
    }

    fn path_of(&self, index: usize) -> Option<Retained<NSIndexPath>> {
        let mut rest = index;
        for (section, entry) in self.sections.borrow().iter().enumerate() {
            if rest < entry.len() {
                return Some(NSIndexPath::indexPathForRow_inSection(
                    rest as NSInteger,
                    section as NSInteger,
                ));
            }
            rest -= entry.len();
        }
        None
    }
}

/// A sidebar attached to a window.
#[derive(Clone)]
pub struct Sidebar(Rc<SidebarInner>);

impl Sidebar {
    pub(crate) fn new(mtm: MainThreadMarker) -> Self {
        let controller = SidebarController::alloc(mtm).set_ivars(RefCell::new(Weak::new()));
        let controller: Retained<SidebarController> = unsafe { msg_send![super(controller), init] };
        let list = new_list(mtm, &controller);
        // SAFETY: コントローラはこのサイドバーが持ち続け、動作は上で定めた 1 引数のもの。
        let swipe = unsafe {
            UISwipeGestureRecognizer::initWithTarget_action(
                UISwipeGestureRecognizer::alloc(mtm),
                Some(&controller),
                Some(sel!(nauiSwipeToContent:)),
            )
        };
        swipe.setDirection(
            UISwipeGestureRecognizerDirection::Left | UISwipeGestureRecognizerDirection::Right,
        );
        list.addGestureRecognizer(&swipe);
        controller.setView(Some(&list));
        let navigation = UINavigationController::initWithRootViewController(
            UINavigationController::alloc(mtm),
            &controller,
        );
        let split = UISplitViewController::initWithStyle(
            UISplitViewController::alloc(mtm),
            UISplitViewControllerStyle::DoubleColumn,
        );
        split.setDelegate(Some(ProtocolObject::from_ref(&*controller)));
        split.setViewController_forColumn(Some(&navigation), UISplitViewControllerColumn::Primary);
        let this = Self(Rc::new(SidebarInner {
            split,
            controller: controller.clone(),
            navigation,
            list,
            sections: RefCell::new(Vec::new()),
            selected: Cell::new(None),
            width: Cell::new(DEFAULT_SIDEBAR_WIDTH),
            auto_collapse: Cell::new(true),
            auto: RefCell::default(),
            collapsed: Cell::new(false),
            attached: Cell::new(false),
            on_select: ValueHandler::default(),
            on_resize: ValueHandler::default(),
            on_collapse: ValueHandler::default(),
            on_menu_select: ValueHandler::default(),
            menu: RefCell::new(None),
        }));
        *controller.ivars().borrow_mut() = Rc::downgrade(&this.0);
        this.apply_width();
        // 重ねて見せる形は使わず、並べるか隠すかにする。
        this.0
            .split
            .setPreferredSplitBehavior(UISplitViewControllerSplitBehavior::Tile);
        this
    }

    pub(crate) fn is_same(&self, other: &Sidebar) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }

    pub(crate) fn controller(&self) -> Retained<UIViewController> {
        Retained::into_super(self.0.split.clone())
    }

    /// Puts the window's content beside it.
    pub(crate) fn attach(&self, content: &UINavigationController) {
        content.willMoveToParentViewController(None);
        if let Some(view) = content.viewIfLoaded() {
            view.removeFromSuperview();
        }
        content.removeFromParentViewController();
        self.0
            .split
            .setViewController_forColumn(Some(content), UISplitViewControllerColumn::Secondary);
        self.0.attached.set(true);
        self.apply_collapsed(self.0.collapsed.get());
    }

    pub(crate) fn detach(&self) {
        self.0.attached.set(false);
        self.0
            .split
            .setViewController_forColumn(None, UISplitViewControllerColumn::Secondary);
    }

    /// Lays out items by group. Each call replaces them.
    ///
    /// The selected item stays selected (without notifying) if the same running number
    /// can still be selected.
    pub fn set_sections(&self, sections: &[SidebarSection]) {
        // 開いているメニューは前の項目の番号を持つので、閉じて捨てる。
        let open = self.0.menu.borrow_mut().take();
        if let Some(menu) = open {
            menu.close();
        }
        *self.0.sections.borrow_mut() = sections.to_vec();
        let keep = self
            .0
            .selected
            .take()
            .filter(|index| self.is_selectable(*index));
        self.0.list.reloadData();
        if let Some(index) = keep {
            self.select_row_of(index);
        }
    }

    /// Lays out items as a single group without a heading.
    pub fn set_items(&self, items: &[SidebarItem]) {
        self.set_sections(&[SidebarSection::untitled(items.iter().cloned())]);
    }

    /// The number of items across groups.
    pub fn len(&self) -> usize {
        sidebar_len(&self.0.sections.borrow())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The running number of the selected item.
    pub fn selected(&self) -> Option<usize> {
        self.0.selected.get()
    }

    fn is_selectable(&self, index: usize) -> bool {
        sidebar_item(&self.0.sections.borrow(), index).is_some_and(|item| item.enabled)
    }

    /// Selects the row without notifying (`selectItemAtIndexPath:` calls no delegate).
    fn select_row_of(&self, index: usize) {
        self.0.selected.set(Some(index));
        if let Some(path) = self.0.path_of(index) {
            self.0.list.selectItemAtIndexPath_animated_scrollPosition(
                Some(&path),
                false,
                UICollectionViewScrollPosition::None,
            );
        }
    }

    /// Changes the selection without notifying. Out-of-range and unselectable items are
    /// ignored.
    pub fn set_selected(&self, index: usize) {
        if self.is_selectable(index) {
            self.select_row_of(index);
        }
    }

    /// Clears the selection (without notifying).
    pub fn clear_selection(&self) {
        self.0.selected.set(None);
        let shown = self.0.list.indexPathsForSelectedItems();
        for path in shown.iter().flat_map(|paths| paths.iter()) {
            self.0.list.deselectItemAtIndexPath_animated(&path, false);
        }
    }

    /// Selects as if the user had chosen it, and notifies.
    ///
    /// Out-of-range and unselectable items are ignored. Notifies even if the item is
    /// already selected.
    pub fn select(&self, index: usize) {
        if self.is_selectable(index) {
            self.choose(index);
        }
    }

    fn choose(&self, index: usize) {
        self.select_row_of(index);
        self.0.on_select.emit(index);
    }

    /// The handler called when an item is chosen. The argument is the running number.
    pub fn on_select(&self, f: impl FnMut(usize) + 'static) {
        self.0.on_select.put(Box::new(f));
    }

    /// Called with the item's running number and the entry's path when an entry of an
    /// item's menu is chosen. UIKit opens the menu on a long press, or on a secondary
    /// click with a trackpad or mouse, as the row's own context menu.
    pub fn on_menu_select(&self, mut f: impl FnMut(usize, &[usize]) + 'static) {
        self.0
            .on_menu_select
            .put(Box::new(move |(index, path): (usize, Vec<usize>)| {
                f(index, &path)
            }));
    }

    /// Chooses an entry of an item's menu as the user does (for tests and automation).
    pub fn select_menu_item(&self, index: usize, path: &[usize]) {
        if sidebar_menu_can_choose(&self.0.sections.borrow(), index, path) {
            self.0.on_menu_select.emit((index, path.to_vec()));
        }
    }

    /// The sidebar width where it sits beside the content. The default is
    /// [`DEFAULT_SIDEBAR_WIDTH`]. Does not call [`on_resize`](Self::on_resize).
    pub fn set_width(&self, width: f64) {
        if width.is_finite() && width > 0.0 {
            self.0.width.set(width.max(SIDEBAR_MIN_WIDTH));
            self.apply_width();
        }
    }

    fn apply_width(&self) {
        let split = &self.0.split;
        split.setMinimumPrimaryColumnWidth(SIDEBAR_MIN_WIDTH);
        split.setMaximumPrimaryColumnWidth(self.0.width.get().max(600.0));
        split.setPreferredPrimaryColumnWidth(self.0.width.get());
        // iOS 26 からは、並べておく幅の下限を UIKit にも伝える。伝えないと、naui が
        // 畳むより広いうちに UIKit が一覧を隠す。それより前は UIKit の判断のまま。
        // どちらでも、全体が 640 くらいを下回ると UIKit が隠す (指定では変わらない)。
        if split.respondsToSelector(sel!(setMinimumSecondaryColumnWidth:)) {
            // SAFETY: どちらも iOS 26 で同時に入った、CGFloat を 1 つ受けるプロパティ。
            unsafe {
                let width = SIDEBAR_COLLAPSE_CONTENT_WIDTH;
                let _: () = msg_send![&**split, setMinimumSecondaryColumnWidth: width];
                let _: () = msg_send![&**split, setPreferredSecondaryColumnWidth: width];
            }
        }
    }

    /// The sidebar width. Even while collapsed, the width it has when expanded.
    pub fn width(&self) -> f64 {
        self.0.width.get()
    }

    /// Called with the new width when the user changes it with the divider (iPadOS).
    pub fn on_resize(&self, f: impl FnMut(f64) + 'static) {
        self.0.on_resize.put(Box::new(f));
    }

    /// Collapses (`true`) or expands (`false`) the sidebar. On a narrow screen,
    /// expanding shows the list in place of the content.
    ///
    /// [`on_collapse`](Self::on_collapse) is not called.
    pub fn set_collapsed(&self, collapsed: bool) {
        self.0.auto.borrow_mut().overridden();
        self.0.collapsed.set(collapsed);
        if self.0.attached.get() {
            self.apply_collapsed(collapsed);
            if self.0.split.isCollapsed() {
                self.0.split.showColumn(if collapsed {
                    UISplitViewControllerColumn::Secondary
                } else {
                    UISplitViewControllerColumn::Primary
                });
            }
        }
    }

    /// How the two are shown where they fit side by side.
    fn apply_collapsed(&self, collapsed: bool) {
        let split = &self.0.split;
        split.setPreferredDisplayMode(if collapsed {
            UISplitViewControllerDisplayMode::SecondaryOnly
        } else {
            UISplitViewControllerDisplayMode::OneBesideSecondary
        });
    }

    /// On a narrow screen, goes from the list to the content.
    fn show_content(&self) {
        if self.0.attached.get() && self.0.split.isCollapsed() {
            self.0
                .split
                .showColumn(UISplitViewControllerColumn::Secondary);
        }
    }

    /// The handler called when the sidebar collapses or expands other than by
    /// [`set_collapsed`](Self::set_collapsed). The argument is whether it is now
    /// collapsed.
    pub fn on_collapse(&self, f: impl FnMut(bool) + 'static) {
        self.0.on_collapse.put(Box::new(f));
    }

    /// Whether the sidebar collapses by itself when there is little room. On by
    /// default.
    ///
    /// In a narrow size class (an iPhone, or a narrow window on iPad) UIKit always shows
    /// one of the two at a time, whatever is set here.
    pub fn set_auto_collapse(&self, auto: bool) {
        self.0.auto_collapse.set(auto);
    }

    /// Whether the sidebar collapses by itself when there is little room.
    pub fn auto_collapse(&self) -> bool {
        self.0.auto_collapse.get()
    }

    /// Whether the sidebar is out of sight.
    pub fn is_collapsed(&self) -> bool {
        let inner = &self.0;
        if !inner.attached.get() || inner.split.view().is_none_or(|v| v.window().is_none()) {
            return inner.collapsed.get();
        }
        if inner.split.isCollapsed() {
            let on_top = inner.navigation.topViewController();
            let controller: &UIViewController = &inner.controller;
            return !on_top.is_some_and(|top| std::ptr::eq(&*top, controller));
        }
        inner.split.displayMode() == UISplitViewControllerDisplayMode::SecondaryOnly
    }

    /// The width it takes from the window while it sits beside `content`, the gap
    /// around it included (on iPadOS 26 it floats).
    pub(crate) fn width_beside(&self, content: &UIView) -> f64 {
        let split = &self.0.split;
        if !self.0.attached.get()
            || split.isCollapsed()
            || split.displayMode() == UISplitViewControllerDisplayMode::SecondaryOnly
        {
            return 0.0;
        }
        let Some(view) = split.view() else {
            return 0.0;
        };
        let frame = content.convertRect_toView(content.bounds(), Some(&view));
        let after = view.bounds().size.width - frame.origin.x - frame.size.width;
        // 右から左の配置では、一覧は右にある。
        frame.origin.x.max(after).max(0.0)
    }

    /// Notifies what UIKit or the user changed.
    fn sync(&self) {
        let inner = &self.0;
        if !inner.attached.get() || inner.split.view().is_none_or(|v| v.window().is_none()) {
            return;
        }
        let total = inner.split.view().map_or(0.0, |v| v.bounds().size.width);
        if !inner.split.isCollapsed() && inner.auto_collapse.get() {
            let now = self.is_collapsed();
            let change = inner
                .auto
                .borrow_mut()
                .resized(total, inner.width.get(), now);
            if let Some(change) = change {
                self.apply_collapsed(change == SidebarAutoChange::Collapse);
            }
        }
        let collapsed = self.is_collapsed();
        if inner.collapsed.replace(collapsed) != collapsed {
            inner.on_collapse.emit(collapsed);
        }
        if collapsed || inner.split.isCollapsed() {
            return;
        }
        let width = inner.split.primaryColumnWidth();
        // 明示した幅へ寄せている途中の値は、利用者の操作と取り違えない。
        if width > 0.0
            && inner.split.transitionCoordinator().is_none()
            && (width - inner.width.get()).abs() >= 0.5
        {
            let known = inner.width.replace(width);
            if known != DEFAULT_SIDEBAR_WIDTH || width != known {
                inner.on_resize.emit(width);
            }
        }
    }

    /// The real UIKit object. Public as a backend-specific escape hatch.
    pub fn native_split_view_controller(&self) -> Retained<UISplitViewController> {
        self.0.split.clone()
    }

    /// The real list of items. Public as a backend-specific escape hatch.
    pub fn native_collection_view(&self) -> Retained<UICollectionView> {
        self.0.list.clone()
    }
}
