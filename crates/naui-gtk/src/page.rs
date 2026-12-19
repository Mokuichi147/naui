//! Pages shown over a root, each going back to the one under it (`PageStack` on
//! Linux): an `AdwNavigationView`.
//!
//! libadwaita has the control for this: a pushed page slides in over the one under
//! it, and going back by Escape, Alt+←, the mouse's back button and a swipe is its
//! own, which naui follows through `popped`.
//!
//! As with `AdaptivePanes`, `AdwNavigationView` draws no back button: apps put an
//! `AdwHeaderBar` in each page, which shows it. naui's widgets live inside the
//! window's content rather than its title bar, so each page has a row above it with
//! a flat button with the same icon (`go-previous-symbolic`) and the page's title.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use adw::prelude::*;
use gtk::glib;
use naui_core::ui_strings;

use crate::bin::SizeBin;
use crate::widgets::{impl_widget, Widget};

/// The margin around the row with the back button and the title.
const HEADER_MARGIN: i32 = 6;
/// The gap between the back button and the title.
const HEADER_SPACING: i32 = 6;

/// Called once when the user leaves a page by going back.
type BackHandler = Box<dyn FnMut()>;

struct PageViewInner {
    native: adw::NavigationView,
    bin: SizeBin,
    /// The page at the bottom, which is never popped.
    root_page: adw::NavigationPage,
    /// The container the root is put into, inside the root page.
    root_pane: SizeBin,
    /// Holds the root's handle, keeping it alive along with its callbacks.
    root: RefCell<Option<Box<dyn Widget>>>,
    /// The pages over the root, bottom first.
    pages: RefCell<Vec<Rc<PageEntry>>>,
}

struct PageEntry {
    page: adw::NavigationPage,
    /// Holds the page's handle, keeping it alive along with its callbacks.
    _child: Box<dyn Widget>,
    /// Set once the page is off the view, or about to be taken off from code: then
    /// going back is not the user's.
    gone: Cell<bool>,
    on_back: RefCell<Option<BackHandler>>,
}

/// Pages shown over a root in an `AdwNavigationView`.
#[derive(Clone)]
pub struct PageView(Rc<PageViewInner>);
impl_widget!(PageView);

/// A page pushed with [`PageView::push`].
pub struct PushedPage {
    view: Weak<PageViewInner>,
    entry: Rc<PageEntry>,
}

impl PageView {
    pub(crate) fn new() -> Self {
        let native = adw::NavigationView::new();
        let root_pane = pane_container();
        // 根のページの見出しは画面に出ない (見出し帯を置かないため)。
        let root_page = adw::NavigationPage::new(&root_pane, "");
        root_page.set_can_pop(false);
        native.push(&root_page);
        let bin = SizeBin::wrap(&native);
        let this = Self(Rc::new(PageViewInner {
            native,
            bin,
            root_page,
            root_pane,
            root: RefCell::new(None),
            pages: RefCell::new(Vec::new()),
        }));
        // Escape、Alt+←、マウスの戻るボタン、スワイプなど、libadwaita 自身の「戻る」。
        // コードから外したページは `gone` が先に立っているので知らせない。
        let weak = Rc::downgrade(&this.0);
        this.0.native.connect_popped(move |_, page| {
            let Some(inner) = weak.upgrade() else {
                return;
            };
            let entry = {
                let mut pages = inner.pages.borrow_mut();
                let Some(at) = pages.iter().position(|entry| &entry.page == page) else {
                    return;
                };
                pages.remove(at)
            };
            if entry.gone.replace(true) {
                return;
            }
            // 知らせの中でページを積み直せるよう、借りたまま呼ばない。
            let handler = entry.on_back.borrow_mut().take();
            if let Some(mut handler) = handler {
                handler();
            }
        });
        this
    }

    /// What is shown under every page. Each call replaces it.
    ///
    /// A widget still in another container is refused, as GTK refuses it, and the
    /// previous root stays.
    pub fn set_root(&self, child: &dyn Widget) {
        let bin = child.size_bin();
        let mine = bin.parent().as_ref() == Some(self.0.root_pane.upcast_ref());
        if crate::handover::refuses(&bin, mine, "PageView::set_root") {
            return;
        }
        while let Some(previous) = self.0.root_pane.first_child() {
            crate::interaction::clear_focus(&previous);
            previous.unparent();
        }
        bin.fill_parent();
        bin.set_parent(&self.0.root_pane);
        *self.0.root.borrow_mut() = Some(child.boxed_clone());
    }

    /// Pushes `page`, titled `title`, over what is shown. `on_back` is called once if
    /// the user goes back from it. `None` when `page` is still in another container,
    /// which GTK refuses.
    pub fn push(&self, title: &str, page: &dyn Widget, on_back: BackHandler) -> Option<PushedPage> {
        let bin = page.size_bin();
        if crate::handover::refuses(&bin, false, "PageView::push") {
            return None;
        }
        let pane = pane_container();
        bin.fill_parent();
        bin.set_parent(&pane);

        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        content.append(&header(title));
        content.append(&pane);
        let navigation_page = adw::NavigationPage::new(&content, title);
        let entry = Rc::new(PageEntry {
            page: navigation_page,
            _child: page.boxed_clone(),
            gone: Cell::new(false),
            on_back: RefCell::new(Some(on_back)),
        });
        self.0.pages.borrow_mut().push(entry.clone());
        self.0.native.push(&entry.page);
        Some(PushedPage {
            view: Rc::downgrade(&self.0),
            entry,
        })
    }

    /// The corresponding `AdwNavigationView`. Public as a backend-specific escape
    /// hatch.
    pub fn native_navigation_view(&self) -> adw::NavigationView {
        self.0.native.clone()
    }
}

impl PushedPage {
    /// Takes the page off, with any pushed after it, without calling the handler given
    /// to [`PageView::push`] for any of them.
    pub fn pop(&self) {
        let Some(inner) = self.view.upgrade() else {
            self.entry.gone.set(true);
            return;
        };
        let below = {
            let pages = inner.pages.borrow();
            let Some(at) = pages
                .iter()
                .position(|entry| Rc::ptr_eq(entry, &self.entry))
            else {
                self.entry.gone.set(true);
                return;
            };
            for above in &pages[at..] {
                above.gone.set(true);
            }
            match at.checked_sub(1) {
                Some(below) => pages[below].page.clone(),
                None => inner.root_page.clone(),
            }
        };
        inner.native.pop_to_page(&below);
    }

    /// Whether the page is still in its view.
    pub fn is_shown(&self) -> bool {
        !self.entry.gone.get()
    }
}

/// The row above a page: a flat back button and the page's title.
fn header(title: &str) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, HEADER_SPACING);
    row.set_margin_start(HEADER_MARGIN);
    row.set_margin_end(HEADER_MARGIN);
    row.set_margin_top(HEADER_MARGIN);
    row.set_margin_bottom(HEADER_MARGIN);
    let back = gtk::Button::from_icon_name("go-previous-symbolic");
    back.add_css_class("flat");
    let label = ui_strings().back;
    back.set_tooltip_text(Some(label));
    back.update_property(&[gtk::accessible::Property::Label(label)]);
    // ボタンはそのページのナビゲーションビューへ「戻る」を頼む。Escape などと同じく
    // libadwaita が外し、`popped` で利用者の操作として知らせる。
    back.set_action_name(Some("navigation.pop"));
    row.append(&back);
    let heading = gtk::Label::new(Some(title));
    heading.add_css_class("heading");
    heading.set_ellipsize(gtk::pango::EllipsizeMode::End);
    row.append(&heading);
    row
}

/// The container for a page's content, filling the page.
fn pane_container() -> SizeBin {
    let container: SizeBin = glib::Object::new();
    container.set_halign(gtk::Align::Fill);
    container.set_valign(gtk::Align::Fill);
    container.set_hexpand(true);
    container.set_vexpand(true);
    container
}
