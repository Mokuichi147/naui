//! Non-editable text.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use naui_core::{EventResponse, LinkHandler, RichText, TextColor, TextRun, TextStyle};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject};
use objc2::{
    define_class, msg_send, AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, Message,
};
use objc2_foundation::{
    NSAttributedString, NSAttributedStringKey, NSDictionary, NSMutableAttributedString, NSNumber,
    NSObject, NSString,
};
use objc2_ui_kit::{
    NSFontAttributeName, NSForegroundColorAttributeName, NSLineBreakMode, NSLinkAttributeName,
    NSTextAlignment, NSUnderlineStyle, NSUnderlineStyleAttributeName, UIAction, UIColor, UIFont,
    UIFontDescriptorSymbolicTraits, UIFontTextStyle, UIFontTextStyleBody, UIFontTextStyleFootnote,
    UIFontTextStyleHeadline, UIFontTextStyleLargeTitle, UIFontTextStyleTitle1,
    UIFontTextStyleTitle3, UILabel, UIScrollViewDelegate, UITextItem, UITextView,
    UITextViewDelegate, UIView,
};

use crate::layout::{self, Container};
use crate::row::Row;
use crate::widgets::impl_widget;

define_class!(
    /// Receives taps on links.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "NauiLinkDelegate"]
    #[ivars = Rc<LinkHandler>]
    struct LinkDelegate;

    unsafe impl NSObjectProtocol for LinkDelegate {}
    unsafe impl UIScrollViewDelegate for LinkDelegate {}

    unsafe impl UITextViewDelegate for LinkDelegate {
        #[unsafe(method_id(textView:primaryActionForTextItem:defaultAction:))]
        fn primary_action(
            &self,
            _text_view: &UITextView,
            item: &UITextItem,
            default: &UIAction,
        ) -> Option<Retained<UIAction>> {
            self.action_for(item, default)
        }
    }
);

impl LinkDelegate {
    fn action_for(&self, item: &UITextItem, default: &UIAction) -> Option<Retained<UIAction>> {
        let Some(link) = item.link().and_then(|url| url.absoluteString()) else {
            return Some(default.retain());
        };
        let handler = self.ivars().clone();
        let href = link.to_string();
        let action = crate::menu_bar::action(self.mtm(), "", None, true, None, move || {
            follow(&handler, &href);
        });
        action.downcast::<UIAction>().ok()
    }
}

/// Reports a tapped link, and opens it unless the app took it.
fn follow(handler: &LinkHandler, href: &str) {
    if handler.emit(href) == EventResponse::Continue {
        if let Err(error) = crate::open_url(href) {
            eprintln!("naui-ios: could not open the link: {error}");
        }
    }
}

/// What draws the text. `UILabel` reacts to neither links nor selection, so a label
/// with either is drawn by a `UITextView` that cannot be edited.
enum Face {
    Plain(Retained<UILabel>),
    Interactive(Retained<UITextView>),
}

impl Face {
    fn view(&self) -> &UIView {
        match self {
            Self::Plain(label) => label,
            Self::Interactive(text) => text,
        }
    }
}

struct LabelInner {
    native: Retained<Container>,
    mtm: MainThreadMarker,
    row: Row,
    face: RefCell<Face>,
    text: RefCell<String>,
    /// The formatted content being shown. `None` while showing plain text.
    rich: RefCell<Option<RichText>>,
    wraps: Cell<bool>,
    selectable: Cell<bool>,
    style: Cell<TextStyle>,
    color: Cell<TextColor>,
    links: Rc<LinkHandler>,
    delegate: Retained<LinkDelegate>,
}

/// Non-editable text (`UILabel`, and `UITextView` while it holds links or can be
/// selected).
#[derive(Clone)]
pub struct Label(Rc<LabelInner>);
impl_widget!(Label);

impl Label {
    pub(crate) fn new(mtm: MainThreadMarker, text: &str) -> Self {
        let links: Rc<LinkHandler> = Rc::default();
        let delegate = LinkDelegate::alloc(mtm).set_ivars(links.clone());
        let delegate: Retained<LinkDelegate> = unsafe { msg_send![super(delegate), init] };
        let face = UILabel::new(mtm);
        let row = Row::covering(mtm, &face);
        let this = Self(Rc::new(LabelInner {
            native: row.view(),
            mtm,
            row,
            face: RefCell::new(Face::Plain(face)),
            text: RefCell::new(text.to_string()),
            rich: RefCell::new(None),
            wraps: Cell::new(false),
            selectable: Cell::new(false),
            style: Cell::new(TextStyle::default()),
            color: Cell::new(TextColor::default()),
            links,
            delegate,
        }));
        this.0.apply();
        this
    }

    pub fn text(&self) -> String {
        self.0.text.borrow().clone()
    }

    pub fn set_text(&self, text: &str) {
        // 表示中と同じ値なら何もしない (選択が外れてしまうため)。飾りが付いている
        // ときは、文字が同じでも飾りを外す必要がある。
        if self.0.rich.borrow().is_none() && *self.0.text.borrow() == text {
            return;
        }
        self.0.rich.borrow_mut().take();
        *self.0.text.borrow_mut() = text.to_string();
        self.0.apply();
    }

    /// Shows text that mixes bold, colors and links (`NSAttributedString`).
    ///
    /// Setting the content already shown does nothing, so the selection survives, and
    /// `render` can call it every time. [`text`](Self::text) returns the text without
    /// its formatting, and [`set_text`](Self::set_text) goes back to plain text.
    ///
    /// UIKit reacts to links only in a selectable text view, so **a label holding links
    /// can be selected whatever [`set_selectable`](Self::set_selectable) says**.
    pub fn set_rich_text(&self, text: &RichText) {
        if text.is_plain() {
            self.set_text(&text.plain_text());
            return;
        }
        if self.0.rich.borrow().as_ref() == Some(text) {
            return;
        }
        *self.0.rich.borrow_mut() = Some(text.clone());
        *self.0.text.borrow_mut() = text.plain_text();
        self.0.apply();
    }

    /// Called with the `href` when a link in the text is tapped. Calling it again
    /// removes the previous one.
    ///
    /// Answering [`EventResponse::Continue`] then opens the `href` with the default
    /// handler; [`EventResponse::Handled`] keeps it from being opened, for links that
    /// act inside the app.
    pub fn on_link(&self, f: impl FnMut(&str) -> EventResponse + 'static) {
        self.0.links.set(f);
    }

    /// Whether the text can be selected and copied. Not selectable by default.
    ///
    /// Use it for text readers will want to copy, such as chat messages or error
    /// details. Unlike a text field, the text cannot be edited.
    pub fn set_selectable(&self, selectable: bool) {
        if self.0.selectable.replace(selectable) != selectable {
            self.0.apply();
        }
    }

    pub fn is_selectable(&self) -> bool {
        self.0.selectable.get()
    }

    /// Whether long text wraps. Does not wrap by default.
    ///
    /// When not wrapping, it stays on one line and whatever does not fit is cut off
    /// with a trailing ellipsis (…).
    ///
    /// The parent decides the wrapping width.
    pub fn set_wrap(&self, wrap: bool) {
        if self.0.wraps.replace(wrap) != wrap {
            self.0.apply();
        }
    }

    /// The level of text size and weight. The default is [`TextStyle::Body`].
    ///
    /// The fonts UIKit provides for each level are used as is
    /// (`preferredFontForTextStyle:`), so they follow the text size chosen in the
    /// Settings app (Dynamic Type).
    pub fn set_style(&self, style: TextStyle) {
        if self.0.style.replace(style) != style {
            self.0.apply();
        }
    }

    /// The text color role. The default is [`TextColor::Default`].
    ///
    /// UIKit's semantic colors (`labelColor` and so on) are used as is, so they follow
    /// light / dark switching and the tint color.
    pub fn set_color(&self, color: TextColor) {
        if self.0.color.replace(color) != color {
            self.0.apply();
        }
    }

    /// The `UILabel` drawing the text. `None` while a `UITextView` draws it
    /// ([`native_text_view`](Self::native_text_view)).
    pub fn native_label(&self) -> Option<Retained<UILabel>> {
        match &*self.0.face.borrow() {
            Face::Plain(label) => Some(label.clone()),
            Face::Interactive(_) => None,
        }
    }

    /// The `UITextView` drawing the text while it holds links or can be selected.
    pub fn native_text_view(&self) -> Option<Retained<UITextView>> {
        match &*self.0.face.borrow() {
            Face::Plain(_) => None,
            Face::Interactive(text) => Some(text.clone()),
        }
    }
}

impl LabelInner {
    /// Writes everything remembered to the native view, exchanging it when the other
    /// kind is needed.
    fn apply(&self) {
        let links = self.rich.borrow().as_ref().is_some_and(RichText::has_links);
        let interactive = links || self.selectable.get();
        if matches!(&*self.face.borrow(), Face::Interactive(_)) != interactive {
            let face = if interactive {
                Face::Interactive(self.text_view())
            } else {
                Face::Plain(UILabel::new(self.mtm))
            };
            self.row.clear();
            self.row.push(face.view(), true);
            *self.face.borrow_mut() = face;
        }

        let font = preferred_font(self.style.get());
        let color = text_color(self.color.get());
        let rich = self.rich.borrow().as_ref().map(|rich| {
            let whole = NSMutableAttributedString::new();
            for run in rich.runs() {
                whole.appendAttributedString(&self.attributed_run(run, &font));
            }
            whole
        });
        let text = NSString::from_str(&self.text.borrow());
        let wraps = self.wraps.get();
        let lines = if wraps { 0 } else { 1 };
        let mode = if wraps {
            NSLineBreakMode::ByWordWrapping
        } else {
            NSLineBreakMode::ByTruncatingTail
        };
        match &*self.face.borrow() {
            Face::Plain(label) => {
                // SAFETY: どちらも空を受けない属性で、空は渡していない。
                unsafe {
                    label.setFont(Some(&font));
                    label.setTextColor(Some(&color));
                }
                label.setText(Some(&text));
                if let Some(rich) = &rich {
                    label.setAttributedText(Some(rich));
                }
                // 文字を入れ替えると段落の指定も変わるので、後から書く。
                label.setTextAlignment(NSTextAlignment::Natural);
                label.setNumberOfLines(lines);
                label.setLineBreakMode(mode);
            }
            Face::Interactive(view) => {
                view.setText(Some(&text));
                view.setFont(Some(&font));
                view.setTextColor(Some(&color));
                if let Some(rich) = &rich {
                    view.setAttributedText(Some(rich));
                }
                view.setTextAlignment(NSTextAlignment::Natural);
                let container = view.textContainer();
                container.setMaximumNumberOfLines(lines as usize);
                container.setLineBreakMode(mode);
            }
        }
        layout::invalidate(&self.native);
    }

    /// A text view that looks like a label.
    fn text_view(&self) -> Retained<UITextView> {
        let view = UITextView::new(self.mtm);
        view.setEditable(false);
        view.setScrollEnabled(false);
        view.setBackgroundColor(None);
        view.setTextContainerInset(objc2_ui_kit::UIEdgeInsets {
            top: 0.0,
            left: 0.0,
            bottom: 0.0,
            right: 0.0,
        });
        view.textContainer().setLineFragmentPadding(0.0);
        // SAFETY: デリゲートはこのラベルが持ち続ける。
        unsafe { view.setDelegate(Some(ProtocolObject::from_ref(&*self.delegate))) };
        view
    }

    fn attributed_run(&self, run: &TextRun, base: &UIFont) -> Retained<NSAttributedString> {
        let font = if run.is_bold() {
            bold_font(base)
        } else {
            base.retain()
        };
        let color = match (run.href(), run.text_color()) {
            (Some(_), _) => UIColor::linkColor(),
            (None, TextColor::Default) => text_color(self.color.get()),
            (None, role) => text_color(role),
        };
        let underline = NSNumber::new_isize(NSUnderlineStyle::Single.0);
        let href = run.href().map(NSString::from_str);
        // SAFETY: どれも UIKit が持つ属性名の定数で、値の型は各属性の約束どおり
        // (NSLinkAttributeName は NSString を受ける)。
        unsafe {
            let mut keys: Vec<&NSAttributedStringKey> =
                vec![NSFontAttributeName, NSForegroundColorAttributeName];
            let mut values: Vec<&AnyObject> = vec![font.as_ref(), color.as_ref()];
            if let Some(href) = &href {
                keys.extend([NSLinkAttributeName, NSUnderlineStyleAttributeName]);
                values.extend::<[&AnyObject; 2]>([href.as_ref(), underline.as_ref()]);
            }
            NSAttributedString::initWithString_attributes(
                NSAttributedString::alloc(),
                &NSString::from_str(run.text()),
                Some(&NSDictionary::from_slices(&keys, &values)),
            )
        }
    }
}

/// The UIKit text style for the level.
pub(crate) fn font_text_style(style: TextStyle) -> &'static UIFontTextStyle {
    // SAFETY: どれも UIKit が持つ定数。
    unsafe {
        match style {
            TextStyle::LargeTitle => UIFontTextStyleLargeTitle,
            TextStyle::Title => UIFontTextStyleTitle1,
            TextStyle::Subtitle => UIFontTextStyleTitle3,
            TextStyle::Heading => UIFontTextStyleHeadline,
            TextStyle::Body => UIFontTextStyleBody,
            TextStyle::Caption => UIFontTextStyleFootnote,
        }
    }
}

/// The UIKit font for the level, at the text size the user chose.
pub(crate) fn preferred_font(style: TextStyle) -> Retained<UIFont> {
    UIFont::preferredFontForTextStyle(font_text_style(style))
}

/// The UIKit color for the role.
pub(crate) fn text_color(color: TextColor) -> Retained<UIColor> {
    match color {
        TextColor::Default => UIColor::labelColor(),
        TextColor::Secondary => UIColor::secondaryLabelColor(),
        TextColor::Accent => UIColor::tintColor(),
        TextColor::Success => UIColor::systemGreenColor(),
        TextColor::Warning => UIColor::systemOrangeColor(),
        TextColor::Danger => UIColor::systemRedColor(),
    }
}

/// The bold face of `font`. `font` itself if it has none.
fn bold_font(font: &UIFont) -> Retained<UIFont> {
    // SAFETY: 生きているフォントの属性を読むだけ。
    let descriptor = unsafe { font.fontDescriptor() };
    let traits = unsafe { descriptor.symbolicTraits() } | UIFontDescriptorSymbolicTraits::TraitBold;
    descriptor
        .fontDescriptorWithSymbolicTraits(traits)
        .map_or_else(
            || font.retain(),
            |bold| UIFont::fontWithDescriptor_size(&bold, 0.0),
        )
}
