use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use crate::{AsWidget, Stack, Ui, Widget};
use naui_core::{ui_strings, Align, Orientation, Padding, Result, Sizing, TextStyle, ToolbarIcon};

/// Pages shown over a root, each going back to the one under it: a settings page
/// over a document, an item's detail over a list.
///
/// Put the root in with [`set_root`](Self::set_root), and the stack where the root
/// would go (the window's child, for one). [`push`](Self::push) shows a page over
/// what is shown; going back takes it off and shows what was under it again.
///
/// ```no_run
/// # fn build(ui: &naui::Ui, window: &naui::Window) -> naui::Result<()> {
/// let pages = ui.page_stack()?;
/// let document = ui.label("Document")?;
/// pages.set_root(&document);
/// window.set_child(&pages);
/// let settings = ui.label("Settings")?;
/// pages.push("Settings", &settings)?;
/// # Ok(())
/// # }
/// ```
///
/// - **iOS** and **iPadOS**: each page is a view controller of its own on the
///   navigation controller the stack is shown in. UIKit puts its title and the back
///   button in the navigation bar, and swiping from the leading edge goes back. With
///   a [`Sidebar`](crate::Sidebar) that is the content's own, so on an iPhone going
///   back from a page shows the content again, not the sidebar. The window's
///   toolbar belongs to the root, so it is not shown over a page.
/// - **Linux**: an `AdwNavigationView`. A page slides in over the one under it,
///   and Escape, Alt+←, the mouse's back button and a swipe go back. A row with a
///   back button and the title sits above each page, as libadwaita leaves the back
///   button to the page.
/// - **Windows**: a `Frame`. A page comes in with the drill-in transition, and goes
///   out with it played backward. A row with a back button (Alt+← presses it) and
///   the title sits above each page, as the `Frame` draws no back button.
/// - **Elsewhere**: the page takes the root's place inside the stack, under a row
///   with a back button and its title. The window's toolbar and sidebar stay.
///
/// A page that cannot go onto a navigation controller (on iOS, while the stack is
/// not yet in a window) is shown the last way.
#[derive(Clone)]
pub struct PageStack(Rc<PageStackInner>);

#[cfg(any(
    all(
        not(target_arch = "wasm32"),
        unix,
        not(any(target_os = "macos", target_os = "ios", target_os = "android"))
    ),
    all(not(target_arch = "wasm32"), target_os = "windows")
))]
use view::PageView;

/// The native view the root and the pages go into: an `AdwNavigationView` on
/// Linux, a `Frame` on Windows.
#[cfg(any(
    all(
        not(target_arch = "wasm32"),
        unix,
        not(any(target_os = "macos", target_os = "ios", target_os = "android"))
    ),
    all(not(target_arch = "wasm32"), target_os = "windows")
))]
// `impl_widget!` が作る公開の操作のうち、ここで使わないものがある。
#[allow(dead_code)]
mod view {
    #[derive(Clone)]
    pub(crate) struct PageView(pub(crate) crate::sys::PageView);

    impl_widget!(PageView);
}

struct PageStackInner {
    this: Weak<PageStackInner>,
    ui: Ui,
    /// What goes into containers: `root`, then the pages shown in place.
    outer: Stack,
    /// Holds the root.
    root: Stack,
    /// Holds `root` and the pages, inside `outer`.
    #[cfg(any(
        all(
            not(target_arch = "wasm32"),
            unix,
            not(any(target_os = "macos", target_os = "ios", target_os = "android"))
        ),
        all(not(target_arch = "wasm32"), target_os = "windows")
    ))]
    view: PageView,
    pages: RefCell<Vec<Page>>,
    next_id: Cell<u64>,
    on_back: RefCell<Option<Box<dyn FnMut()>>>,
}

struct Page {
    id: u64,
    shown: Shown,
}

enum Shown {
    /// In `outer`, after the root and the pages under it.
    #[cfg_attr(
        any(
            all(
                not(target_arch = "wasm32"),
                unix,
                not(any(target_os = "macos", target_os = "ios", target_os = "android"))
            ),
            all(not(target_arch = "wasm32"), target_os = "windows")
        ),
        allow(dead_code)
    )]
    InPlace(Stack),
    #[cfg(any(
        target_os = "ios",
        any(
            all(
                not(target_arch = "wasm32"),
                unix,
                not(any(target_os = "macos", target_os = "ios", target_os = "android"))
            ),
            all(not(target_arch = "wasm32"), target_os = "windows")
        )
    ))]
    Pushed(crate::sys::PushedPage),
}

impl Shown {
    fn in_place(&self) -> Option<&Stack> {
        match self {
            Shown::InPlace(holder) => Some(holder),
            #[cfg(any(
                target_os = "ios",
                any(
                    all(
                        not(target_arch = "wasm32"),
                        unix,
                        not(any(target_os = "macos", target_os = "ios", target_os = "android"))
                    ),
                    all(not(target_arch = "wasm32"), target_os = "windows")
                )
            ))]
            Shown::Pushed(_) => None,
        }
    }
}

impl AsWidget for PageStack {
    fn as_widget(&self) -> &dyn Widget {
        &self.0.outer
    }
}

impl PageStack {
    pub(crate) fn new(ui: &Ui) -> Result<Self> {
        let outer = filling(ui)?;
        let root = filling(ui)?;
        #[cfg(not(any(
            all(
                not(target_arch = "wasm32"),
                unix,
                not(any(target_os = "macos", target_os = "ios", target_os = "android"))
            ),
            all(not(target_arch = "wasm32"), target_os = "windows")
        )))]
        outer.append(&root);
        #[cfg(any(
            all(
                not(target_arch = "wasm32"),
                unix,
                not(any(target_os = "macos", target_os = "ios", target_os = "android"))
            ),
            all(not(target_arch = "wasm32"), target_os = "windows")
        ))]
        let view = {
            let view = PageView(ui.0.page_view()?);
            view.set_sizing(Sizing::fill());
            view.0.set_root(root.as_backend());
            outer.append(&view);
            view
        };
        Ok(Self(Rc::new_cyclic(|this| PageStackInner {
            this: this.clone(),
            ui: ui.clone(),
            outer,
            root,
            #[cfg(any(
                all(
                    not(target_arch = "wasm32"),
                    unix,
                    not(any(target_os = "macos", target_os = "ios", target_os = "android"))
                ),
                all(not(target_arch = "wasm32"), target_os = "windows")
            ))]
            view,
            pages: RefCell::new(Vec::new()),
            next_id: Cell::new(0),
            on_back: RefCell::new(None),
        })))
    }

    /// What is shown under every page. Each call replaces it; the pages over it
    /// stay.
    pub fn set_root(&self, root: &dyn AsWidget) {
        self.0.root.clear();
        root.set_sizing(Sizing::fill());
        self.0.root.append(root);
    }

    /// Shows `page` over what is shown, titled `title`.
    pub fn push(&self, title: &str, page: &dyn AsWidget) -> Result<()> {
        let inner = &self.0;
        let id = inner.next_id.get();
        inner.next_id.set(id + 1);
        #[cfg(target_os = "ios")]
        {
            let this = inner.this.clone();
            let pushed = crate::sys::push_page(
                inner.outer.as_widget().as_backend(),
                title,
                page.as_widget().as_backend(),
                Box::new(move || {
                    if let Some(inner) = this.upgrade() {
                        PageStack(inner).went_back(id);
                    }
                }),
            );
            if let Some(pushed) = pushed {
                inner.pages.borrow_mut().push(Page {
                    id,
                    shown: Shown::Pushed(pushed),
                });
                return Ok(());
            }
        }
        #[cfg(any(
            all(
                not(target_arch = "wasm32"),
                unix,
                not(any(target_os = "macos", target_os = "ios", target_os = "android"))
            ),
            all(not(target_arch = "wasm32"), target_os = "windows")
        ))]
        {
            let this = inner.this.clone();
            let pushed = inner.view.0.push(
                title,
                page.as_widget().as_backend(),
                Box::new(move || {
                    if let Some(inner) = this.upgrade() {
                        PageStack(inner).went_back(id);
                    }
                }),
            );
            // バックエンドが断った (ページがまだ別のコンテナにある) ときは何も積まない。
            if let Some(pushed) = pushed {
                inner.pages.borrow_mut().push(Page {
                    id,
                    shown: Shown::Pushed(pushed),
                });
            }
            Ok(())
        }
        #[cfg(not(any(
            all(
                not(target_arch = "wasm32"),
                unix,
                not(any(target_os = "macos", target_os = "ios", target_os = "android"))
            ),
            all(not(target_arch = "wasm32"), target_os = "windows")
        )))]
        {
            let holder = inner.page_in_place(title, page, id)?;
            inner.outer.append(&holder);
            inner.pages.borrow_mut().push(Page {
                id,
                shown: Shown::InPlace(holder),
            });
            inner.show_top();
            Ok(())
        }
    }

    /// Takes the top page off, as going back does, but without calling
    /// [`on_back`](Self::on_back). Does nothing with no page.
    pub fn pop(&self) {
        let top = self.0.pages.borrow().last().map(|page| page.id);
        if let Some(id) = top {
            self.0.take_from(id);
        }
    }

    /// Takes every page off, showing the root. [`on_back`](Self::on_back) is not
    /// called.
    pub fn pop_all(&self) {
        let bottom = self.0.pages.borrow().first().map(|page| page.id);
        if let Some(id) = bottom {
            self.0.take_from(id);
        }
    }

    /// How many pages are shown over the root.
    pub fn len(&self) -> usize {
        self.0.pages.borrow().len()
    }

    /// Whether only the root is shown.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Called after the user goes back from a page, once for each page taken off.
    /// Not called for [`pop`](Self::pop) and [`pop_all`](Self::pop_all). Calling it
    /// again replaces the previous one.
    pub fn on_back(&self, f: impl FnMut() + 'static) {
        *self.0.on_back.borrow_mut() = Some(Box::new(f));
    }

    /// Goes back from the top page as the user does (for tests and automation).
    pub fn go_back(&self) {
        let top = self.0.pages.borrow().last().map(|page| page.id);
        if let Some(id) = top {
            self.0.take_from(id);
            self.0.notify_back(1);
        }
    }

    /// The user went back past the page `id` (on iOS: UIKit took it off).
    #[cfg_attr(
        not(any(
            target_os = "ios",
            any(
                all(
                    not(target_arch = "wasm32"),
                    unix,
                    not(any(target_os = "macos", target_os = "ios", target_os = "android"))
                ),
                all(not(target_arch = "wasm32"), target_os = "windows")
            )
        )),
        allow(dead_code)
    )]
    fn went_back(&self, id: u64) {
        let count = {
            let pages = self.0.pages.borrow();
            pages.iter().filter(|page| page.id >= id).count()
        };
        if count == 0 {
            return;
        }
        self.0.take_from(id);
        self.0.notify_back(count);
    }
}

impl PageStackInner {
    /// A page shown in place: a row with the back button and the title, then `page`.
    #[cfg_attr(
        any(
            all(
                not(target_arch = "wasm32"),
                unix,
                not(any(target_os = "macos", target_os = "ios", target_os = "android"))
            ),
            all(not(target_arch = "wasm32"), target_os = "windows")
        ),
        allow(dead_code)
    )]
    fn page_in_place(&self, title: &str, page: &dyn AsWidget, id: u64) -> Result<Stack> {
        let ui = &self.ui;
        let holder = filling(ui)?;
        let header = ui.stack(Orientation::Horizontal)?;
        header.set_spacing(8.0);
        header.set_padding(Padding::symmetric(4.0, 12.0));
        let back = ui.button("")?;
        back.set_icon(Some(ToolbarIcon::Back));
        back.set_accessible_label(Some(ui_strings().back));
        back.set_tooltip(Some(ui_strings().back));
        let this = self.this.clone();
        back.on_click(move || {
            if let Some(inner) = this.upgrade() {
                let shown = inner.pages.borrow().iter().any(|page| page.id == id);
                if shown {
                    inner.take_from(id);
                    inner.notify_back(1);
                }
            }
        });
        header.append(&back);
        let heading = ui.label(title)?;
        heading.set_style(TextStyle::Heading);
        header.append(&heading);
        holder.append(&header);
        page.set_sizing(Sizing::fill());
        holder.append(page);
        Ok(holder)
    }

    /// Takes off the page `id` and every page over it.
    fn take_from(&self, id: u64) {
        let taken = {
            let mut pages = self.pages.borrow_mut();
            let at = pages.iter().position(|page| page.id >= id);
            match at {
                Some(at) => pages.split_off(at),
                None => return,
            }
        };
        // The topmost pushed one takes the others over it with it.
        #[cfg(any(
            target_os = "ios",
            any(
                all(
                    not(target_arch = "wasm32"),
                    unix,
                    not(any(target_os = "macos", target_os = "ios", target_os = "android"))
                ),
                all(not(target_arch = "wasm32"), target_os = "windows")
            )
        ))]
        if let Some(Shown::Pushed(pushed)) = taken
            .iter()
            .map(|page| &page.shown)
            .find(|shown| matches!(shown, Shown::Pushed(_)))
        {
            pushed.pop();
        }
        let in_place = taken
            .iter()
            .filter(|page| matches!(page.shown, Shown::InPlace(_)))
            .count();
        for _ in 0..in_place {
            let last = self.outer.len().saturating_sub(1);
            self.outer.remove(last);
        }
        if in_place > 0 {
            self.show_top();
        }
    }

    /// Shows only the top page in place, or the root when there is none.
    fn show_top(&self) {
        let pages = self.pages.borrow();
        let holders = pages.iter().filter_map(|page| page.shown.in_place());
        let top = holders.clone().count();
        for (at, holder) in holders.enumerate() {
            holder.set_visible(at + 1 == top);
        }
        self.root.set_visible(top == 0);
    }

    fn notify_back(&self, count: usize) {
        // Not borrowed while it runs, so it can push or pop.
        let handler = self.on_back.borrow_mut().take();
        if let Some(mut handler) = handler {
            for _ in 0..count {
                handler();
            }
            let mut slot = self.on_back.borrow_mut();
            if slot.is_none() {
                *slot = Some(handler);
            }
        }
    }
}

/// A vertical stack that fills where it is put.
fn filling(ui: &Ui) -> Result<Stack> {
    let stack = ui.stack(Orientation::Vertical)?;
    stack.set_align(Align::Fill);
    stack.set_sizing(Sizing::fill());
    Ok(stack)
}
