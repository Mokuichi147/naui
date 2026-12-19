//! Pages shown over a root, each going back to the one under it (`PageStack` on
//! Windows): a `Frame`.
//!
//! The Windows App SDK has the control for this: a `Frame` goes from page to page,
//! keeps the pages it left in its back stack, and plays the page transition (here
//! `DrillInNavigationTransitionInfo`, for going deeper, played backward when going
//! back). A `Frame` goes to a page *type* and makes the page itself, so naui goes to
//! `Page` (a type XAML knows without an app's own metadata) and puts the content into
//! the `Page` it made. Going back, the `Frame` makes the page under it again, so naui
//! moves that page's content into the `Page` shown.
//!
//! As with `AdaptivePanes`, the control draws no back button (apps put one in a
//! `NavigationView` or the title bar), so a `Button` with the back arrow (`E72B`, the
//! glyph of Fluent's back buttons) and the page's title sit above each page. Alt+←
//! presses it, as a `KeyboardAccelerator`.
//!
//! The arrow is a `FontIcon` with `MirroredWhenRightToLeft`, as in
//! `NavigationView`'s back button, so it points right in a right-to-left layout.
//! XAML does not mirror text, so a glyph (and `SymbolIcon`, which has no such
//! property) would otherwise keep pointing left.
//!
//! The content of a page that comes off is taken out of it once the page has left
//! the visual tree (`Unloaded`), so the transition still shows it. A page that was
//! not in the tree (in a window not shown) gives it back at once, and so does one
//! whose content is pushed again (or made the root) before then.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use naui_core::{ui_strings, Result, TextColor, TextStyle};
use naui_winui3::Microsoft::UI::Xaml::Controls::{
    Button as XamlButton, Frame, Grid as XamlGrid, Page, Panel, RowDefinition, TextBlock,
};
use naui_winui3::Microsoft::UI::Xaml::Markup::XamlReader;
use naui_winui3::Microsoft::UI::Xaml::Media::Animation::DrillInNavigationTransitionInfo;
use naui_winui3::Microsoft::UI::Xaml::{
    FrameworkElement, GridLength, GridUnitType, HorizontalAlignment, RoutedEventHandler, UIElement,
    VerticalAlignment,
};
use naui_winui3::Windows::UI::Xaml::Interop::{TypeKind, TypeName};
use windows_core::{IInspectable, Interface, HSTRING};

use crate::to_error;
use crate::ui_thread::UiThreadCell;
use crate::widgets::{impl_widget, Widget};

/// The row above a page: the back button and the title. `{label}` stands for the
/// back button's text and `{title}` for the page's title. A `Grid`, not a
/// `StackPanel`, so the title gets only the width left and a long one is trimmed
/// on one line (`NoWrap` locally, over the type ramp's `Style`, which wraps).
const HEADER_XAML: &str = r##"<Grid
    xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"
    ColumnSpacing="8"
    Margin="8">
    <Grid.ColumnDefinitions>
        <ColumnDefinition Width="Auto"/>
        <ColumnDefinition Width="*"/>
    </Grid.ColumnDefinitions>
    <Button AutomationProperties.Name="{label}" ToolTipService.ToolTip="{label}">
        <Button.KeyboardAccelerators>
            <KeyboardAccelerator Key="Left" Modifiers="Menu"/>
        </Button.KeyboardAccelerators>
        <FontIcon Glyph="&#xE72B;" FontSize="20" MirroredWhenRightToLeft="True"/>
    </Button>
    <TextBlock Grid.Column="1" Text="{title}" VerticalAlignment="Center" TextWrapping="NoWrap" TextTrimming="CharacterEllipsis"/>
</Grid>"##;

/// Called once when the user leaves a page by going back.
type BackHandler = Box<dyn FnMut()>;

struct PageViewInner {
    native: Frame,
    /// The `Page` that shows the root now.
    root_page: RefCell<Page>,
    /// The container the root is put into, the content of the first page.
    root_pane: XamlGrid,
    /// Holds the root's handle, keeping it alive along with its callbacks.
    root: RefCell<Option<Box<dyn Widget>>>,
    /// The pages over the root, bottom first.
    pages: RefCell<Vec<Rc<PageEntry>>>,
    /// Pages taken off that still show their content while they leave the visual
    /// tree. Held here until `Unloaded` takes the content out, as nothing else may
    /// hold them by then (`naui::PageStack` drops its `PushedPage` at once).
    leaving: RefCell<Vec<Rc<PageEntry>>>,
}

struct PageEntry {
    /// The `Page` that shows it now.
    page: RefCell<Page>,
    /// The page's content: the row with the back button and the title, then `pane`.
    side: XamlGrid,
    /// The container the page's content is put into.
    pane: XamlGrid,
    /// Holds the page's handle until its content is taken out.
    child: RefCell<Option<Box<dyn Widget>>>,
    /// Set once the page is off the frame, or about to be taken off from code: then
    /// going back is not the user's.
    gone: Cell<bool>,
    on_back: RefCell<Option<BackHandler>>,
}

impl PageEntry {
    /// Takes the content out of the page, so it can go into another container.
    fn release(&self) {
        if let Some(child) = self.child.borrow_mut().take() {
            let element = child.native_element();
            if let Ok(children) = self.pane.Children() {
                let _ = children.Clear();
            }
            crate::layout::note_place(&element, None);
        }
    }
}

/// Pages shown over a root in a `Frame`.
#[derive(Clone)]
pub struct PageView(Rc<PageViewInner>);
impl_widget!(PageView, native);

/// A page pushed with [`PageView::push`].
pub struct PushedPage {
    view: Weak<PageViewInner>,
    entry: Rc<PageEntry>,
}

impl PageView {
    pub(crate) fn new() -> Result<Self> {
        let native = Frame::new().map_err(|e| to_error("create the Frame", e))?;
        let root_pane = pane()?;
        let root_page = navigate(&native, false)?;
        root_page
            .SetContent(&root_pane)
            .map_err(|e| to_error("put the root into its page", e))?;
        Ok(Self(Rc::new(PageViewInner {
            native,
            root_page: RefCell::new(root_page),
            root_pane,
            root: RefCell::new(None),
            pages: RefCell::new(Vec::new()),
            leaving: RefCell::new(Vec::new()),
        })))
    }

    /// What is shown under every page. Each call replaces it.
    ///
    /// A widget still in another container is refused, and the previous root stays.
    pub fn set_root(&self, child: &dyn Widget) {
        let element = child.native_element();
        self.0.reclaim(&element);
        let current = self.0.root.borrow().as_ref().map(|c| c.native_element());
        if crate::layout::refuses(&element, current.as_ref()) {
            return;
        }
        if put(&self.0.root_pane, &element) {
            *self.0.root.borrow_mut() = Some(child.boxed_clone());
        }
    }

    /// Pushes `page`, titled `title`, over what is shown. `on_back` is called once if
    /// the user goes back from it. `None` when `page` is still in another container,
    /// or the frame cannot go to a new page.
    pub fn push(&self, title: &str, page: &dyn Widget, on_back: BackHandler) -> Option<PushedPage> {
        let element = page.native_element();
        self.0.reclaim(&element);
        if crate::layout::refuses(&element, None) {
            return None;
        }
        let built = (|| -> Result<(XamlGrid, XamlGrid, XamlButton)> {
            let (header, back) = header(title)?;
            let pane = pane()?;
            let side = side(&header, &pane)?;
            Ok((side, pane, back))
        })();
        let (side, pane, back) = match built {
            Ok(parts) => parts,
            Err(error) => {
                eprintln!("naui-windows: failed to make a page: {error}");
                return None;
            }
        };
        if !put(&pane, &element) {
            return None;
        }
        let navigated = navigate(&self.0.native, true).and_then(|new_page| {
            new_page
                .SetContent(&side)
                .map_err(|e| to_error("put the content into the page", e))?;
            Ok(new_page)
        });
        let new_page = match navigated {
            Ok(new_page) => new_page,
            Err(error) => {
                eprintln!("naui-windows: failed to push a page: {error}");
                if let Ok(children) = pane.Children() {
                    let _ = children.Clear();
                }
                crate::layout::note_place(&element, None);
                return None;
            }
        };
        let entry = Rc::new(PageEntry {
            page: RefCell::new(new_page),
            side,
            pane,
            child: RefCell::new(Some(page.boxed_clone())),
            gone: Cell::new(false),
            on_back: RefCell::new(Some(on_back)),
        });

        // 戻るボタン (と Alt+←) は利用者の「戻る」。
        let target = UiThreadCell::new((Rc::downgrade(&self.0), Rc::downgrade(&entry)));
        let clicked = RoutedEventHandler::new(move |_, _| {
            let found = target
                .try_with_mut(|(view, entry)| Some((view.upgrade()?, entry.upgrade()?)))
                .flatten();
            if let Some((inner, entry)) = found {
                inner.user_back(&entry);
            }
            Ok(())
        });
        if let Err(error) = back.Click(&clicked) {
            eprintln!("naui-windows: failed to subscribe to the back button: {error}");
        }
        // 外したページの中身は、遷移を見せ終えて木から外れてから取り出す。
        let target = UiThreadCell::new((Rc::downgrade(&self.0), Rc::downgrade(&entry)));
        let unloaded = RoutedEventHandler::new(move |_, _| {
            let found = target
                .try_with_mut(|(view, entry)| Some((view.upgrade(), entry.upgrade()?)))
                .flatten();
            if let Some((view, entry)) = found {
                if entry.gone.get() {
                    entry.release();
                    if let Some(view) = view {
                        view.leaving
                            .borrow_mut()
                            .retain(|page| !Rc::ptr_eq(page, &entry));
                    }
                }
            }
            Ok(())
        });
        if let Err(error) = entry.side.Unloaded(&unloaded) {
            eprintln!("naui-windows: failed to subscribe to the page leaving: {error}");
        }

        self.0.pages.borrow_mut().push(entry.clone());
        Some(PushedPage {
            view: Rc::downgrade(&self.0),
            entry,
        })
    }

    /// The corresponding `Frame`. Public as a backend-specific escape hatch.
    pub fn native_frame(&self) -> Frame {
        self.0.native.clone()
    }
}

impl PageViewInner {
    /// Takes `element` back out of a page that is still leaving the visual tree, so
    /// that it can be shown again before that page's `Unloaded` comes. The page then
    /// shows nothing for the rest of its transition, and its `Unloaded` finds nothing
    /// to take out.
    fn reclaim(&self, element: &UIElement) {
        let key = crate::layout::element_key(element);
        let found = {
            let mut leaving = self.leaving.borrow_mut();
            let at = leaving.iter().position(|page| {
                page.child
                    .borrow()
                    .as_ref()
                    .is_some_and(|child| crate::layout::element_key(&child.native_element()) == key)
            });
            at.map(|at| leaving.remove(at))
        };
        // 中身を外すとネイティブの知らせが走ることがあるので、表を借りたまま外さない。
        if let Some(page) = found {
            page.release();
        }
    }

    /// The user went back from `entry` (the back button or Alt+←).
    fn user_back(&self, entry: &Rc<PageEntry>) {
        let on_top = self
            .pages
            .borrow()
            .last()
            .is_some_and(|top| Rc::ptr_eq(top, entry));
        if !on_top || entry.gone.get() {
            return;
        }
        self.take_from(entry);
        // 知らせの中でページを積み直せるよう、借りたまま呼ばない。
        let handler = entry.on_back.borrow_mut().take();
        if let Some(mut handler) = handler {
            handler();
        }
    }

    /// Takes `entry` and every page over it off, showing the page under it.
    fn take_from(&self, entry: &Rc<PageEntry>) {
        let taken = {
            let mut pages = self.pages.borrow_mut();
            let Some(at) = pages.iter().position(|page| Rc::ptr_eq(page, entry)) else {
                entry.gone.set(true);
                return;
            };
            pages.split_off(at)
        };
        for page in &taken {
            page.gone.set(true);
        }
        // 一番上のページが木に入っていなければ (窓に出ていないなど)、`Unloaded` は来ない。
        let top_loaded = taken
            .last()
            .is_some_and(|top| top.side.IsLoaded().unwrap_or(false));
        // 一番上のページは Frame の今の中身で、それより下のものは戻る履歴にある。
        // 履歴から外してから 1 つ戻れば、`entry` の下のページへ着く。
        let back_stack = self.native.BackStack();
        if let Ok(back_stack) = &back_stack {
            let keep = back_stack
                .Size()
                .unwrap_or(0)
                .saturating_sub(taken.len().saturating_sub(1) as u32);
            while back_stack.Size().is_ok_and(|size| size > keep) {
                if back_stack.RemoveAtEnd().is_err() {
                    break;
                }
            }
        }
        if self.native.CanGoBack().unwrap_or(false) {
            if let Err(error) = self.native.GoBack() {
                eprintln!("naui-windows: failed to go back: {error}");
            }
        }
        self.adopt_shown();
        // 戻った後に「進む」先へ残ったページは使わない。
        if let Ok(forward) = self.native.ForwardStack() {
            let _ = forward.Clear();
        }
        // 一番上のページは `Unloaded` で中身を取り出すまで持っておく。ほかに持つ者は
        // もういないことがある (naui の PageStack は戻ると `PushedPage` を捨てる)。
        if top_loaded {
            if let Some(top) = taken.last() {
                self.leaving.borrow_mut().push(top.clone());
            }
        }
        // 一番上より下のページはもう木に無いので、すぐに中身を取り出す。
        let skip = usize::from(top_loaded);
        for page in taken.iter().rev().skip(skip) {
            page.release();
        }
    }
}

impl PageViewInner {
    /// Puts the content of the page now on top (or the root) into the `Page` the
    /// `Frame` shows, which going back makes anew.
    fn adopt_shown(&self) {
        let Ok(shown) = self
            .native
            .Content()
            .and_then(|content| content.cast::<Page>())
        else {
            return;
        };
        let top = self.pages.borrow().last().cloned();
        let (holder, content) = match &top {
            Some(entry) => (&entry.page, entry.side.cast::<UIElement>()),
            None => (&self.root_page, self.root_pane.cast::<UIElement>()),
        };
        let Ok(content) = content else {
            return;
        };
        let previous = holder.borrow().clone();
        if previous == shown {
            return;
        }
        // 前の Page から外してからでないと、新しい Page へ入れられない。
        let _ = previous.SetContent(None::<&UIElement>);
        if let Err(error) = shown.SetContent(&content) {
            eprintln!("naui-windows: failed to show the page again: {error}");
        }
        *holder.borrow_mut() = shown;
    }
}

impl PushedPage {
    /// Takes the page off, with any pushed after it, without calling the handler given
    /// to [`PageView::push`] for any of them.
    pub fn pop(&self) {
        match self.view.upgrade() {
            Some(inner) => inner.take_from(&self.entry),
            None => self.entry.gone.set(true),
        }
    }

    /// Whether the page is still in its frame.
    pub fn is_shown(&self) -> bool {
        !self.entry.gone.get()
    }
}

/// Goes to a new `Page` in `frame`, and returns it.
fn navigate(frame: &Frame, transition: bool) -> Result<Page> {
    let page_type = TypeName {
        Name: HSTRING::from("Microsoft.UI.Xaml.Controls.Page"),
        Kind: TypeKind::Metadata,
    };
    let navigated = if transition {
        DrillInNavigationTransitionInfo::new().and_then(|info| {
            frame.NavigateWithTransitionInfo(&page_type, None::<&IInspectable>, &info)
        })
    } else {
        frame.Navigate(&page_type, None::<&IInspectable>)
    }
    .map_err(|e| to_error("go to a new page", e))?;
    if !navigated {
        return Err(naui_core::Error::new(
            "go to a new page",
            "the Frame refused",
        ));
    }
    frame
        .Content()
        .and_then(|content| content.cast::<Page>())
        .map_err(|e| to_error("read the new page", e))
}

/// Puts `element` into `pane`, replacing what was there. `false` if it could not.
fn put(pane: &XamlGrid, element: &UIElement) -> bool {
    let Ok(children) = pane.Children() else {
        return false;
    };
    let _ = children.Clear();
    if children.Append(element).is_err() {
        return false;
    }
    crate::layout::note_place(element, crate::layout::Place::panel(pane));
    true
}

/// The container for a page's content. Its content is placed to fill the page.
fn pane() -> Result<XamlGrid> {
    let pane = XamlGrid::new().map_err(|e| to_error("create the page's container", e))?;
    let element = pane
        .cast::<FrameworkElement>()
        .map_err(|e| to_error("convert the page's container", e))?;
    let _ = element.SetHorizontalAlignment(HorizontalAlignment::Stretch);
    let _ = element.SetVerticalAlignment(VerticalAlignment::Stretch);
    Ok(pane)
}

/// A page's content: the row with the back button and the title, then `pane`.
fn side(header: &Panel, pane: &XamlGrid) -> Result<XamlGrid> {
    let side = self::pane()?;
    for length in [
        GridLength {
            Value: 0.0,
            GridUnitType: GridUnitType::Auto,
        },
        GridLength {
            Value: 1.0,
            GridUnitType: GridUnitType::Star,
        },
    ] {
        let row = RowDefinition::new().map_err(|e| to_error("create the page's row", e))?;
        row.SetHeight(length)
            .and_then(|()| side.RowDefinitions()?.Append(&row))
            .map_err(|e| to_error("add the page's row", e))?;
    }
    let pane_element = pane
        .cast::<FrameworkElement>()
        .map_err(|e| to_error("convert the page's container", e))?;
    XamlGrid::SetRow(&pane_element, 1).map_err(|e| to_error("place the page's content", e))?;
    for part in [header.cast::<UIElement>(), pane.cast::<UIElement>()] {
        let part = part.map_err(|e| to_error("convert the page's part", e))?;
        side.Children()
            .and_then(|children| children.Append(&part))
            .map_err(|e| to_error("add to the page", e))?;
    }
    Ok(side)
}

/// The row with the back button and the title, and the back button in it.
fn header(title: &str) -> Result<(Panel, XamlButton)> {
    let xaml = HEADER_XAML
        .replace("{label}", &escape_xml(ui_strings().back))
        .replace("{title}", &escape_xml(title));
    let header = XamlReader::Load(&HSTRING::from(xaml))
        .and_then(|element| element.cast::<Panel>())
        .map_err(|e| to_error("create the page's header", e))?;
    let children = header
        .Children()
        .map_err(|e| to_error("read the page's header", e))?;
    let back = children
        .GetAt(0)
        .and_then(|element| element.cast::<XamlButton>())
        .map_err(|e| to_error("read the back button", e))?;
    if let Some(style) = crate::widgets::label_style(TextStyle::Heading, TextColor::Default) {
        if let Ok(text) = children
            .GetAt(1)
            .and_then(|element| element.cast::<TextBlock>())
        {
            let _ = text.SetStyle(&style);
        }
    }
    Ok((header, back))
}

/// Escapes text for an XML attribute value.
fn escape_xml(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
