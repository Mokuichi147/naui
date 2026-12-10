//! Markdown shown with [naui](https://crates.io/crates/naui)'s own widgets: each
//! paragraph is a [`Label`] with [`RichText`] (bold and links), and blocks are laid
//! out in [`Stack`]s, so the text is the platform's and follows its fonts, colors,
//! light and dark, and selection.
//!
//! ```no_run
//! use naui::{ScrollPolicy, Settings};
//! use naui_markdown::MarkdownView;
//!
//! fn main() -> naui::Result<()> {
//!     naui::run(Settings::new("readme"), |ui| {
//!         let window = ui.window("Read me", 640.0, 480.0)?;
//!         let view = MarkdownView::new(ui, "# Hello\n\nSome **bold** text and a [link](https://example.com).")?;
//!         // Scroll only vertically, so that paragraphs wrap to the window's width.
//!         let scroll = ui.scroll()?;
//!         scroll.set_policy(ScrollPolicy::Never, ScrollPolicy::Auto);
//!         scroll.set_child(&view);
//!         window.set_child(&scroll);
//!         window.show();
//!         Ok(())
//!     })
//! }
//! ```
//!
//! [`Document::parse`] reads the text (CommonMark, with GitHub's tables, task
//! lists and strikethrough) into [`Block`]s without making any widget, to check what
//! is shown in a unit test or to show it some other way. [`MarkdownView`] shows a
//! document and, when it is given new text, builds again only the blocks that
//! changed, so it can follow an editor as the user types.
//!
//! # What is shown
//!
//! | Markdown | Shown as |
//! | --- | --- |
//! | Paragraph | A wrapping, selectable [`Label`] with [`RichText`] |
//! | `**bold**` | Bold ([`TextRun::bold`](naui::TextRun::bold)) |
//! | `[link](url)` | A link ([`TextRun::link`](naui::TextRun::link)), opened by the platform unless [`MarkdownView::on_link`] answers `Handled` |
//! | Heading 1, 2, 3–6 | [`TextStyle::Title`], [`TextStyle::Subtitle`], [`TextStyle::Heading`] |
//! | Code block | A selectable [`Label`] in a [`Group`](naui::Group) without a heading |
//! | Block quote | A vertical [`Separator`] beside its blocks, in [`TextColor::Secondary`] |
//! | List | A marker (`•`, `◦`, `1.`) beside each item's blocks |
//! | Task list item | A disabled [`Checkbox`](naui::Checkbox) beside the item, named after its text for screen readers |
//! | Table | A [`Grid`](naui::Grid), the header in [`TextStyle::Heading`] |
//! | Image alone in a paragraph | An [`Image`](naui::Image) with the alt text |
//! | `---` | A horizontal [`Separator`] |
//!
//! [`RichText`] has bold, colors and links only, so **`*italic*`, `` `code` `` and
//! `~~strikethrough~~` show as plain text**, and a code block is not in a monospaced
//! font. Raw HTML is left out, except `<br>`, which breaks the line. An image among
//! other text stays a link to the image, with its alt text. Images are loaded from
//! their URL as [`Image::set_source`](naui::Image::set_source) does: relative paths
//! are read from the working directory (the page's address on the Web).

mod document;

#[cfg(test)]
mod tests;

use std::cell::RefCell;
use std::rc::Rc;

use naui::{
    Align, AsWidget, EventResponse, GridCell, Label, Orientation, Result, RichText, Separator,
    Sizing, Stack, TextColor, TextStyle, Ui, Widget,
};

pub use document::{Block, ColumnAlign, Document, Item};

/// [`Document`]s shown with naui's widgets, in a vertical [`Stack`].
///
/// It implements [`AsWidget`], so it goes into a container as it is
/// (`stack.append(&view)`), and the common methods
/// ([`set_sizing`](AsWidget::set_sizing), [`set_visible`](AsWidget::set_visible) and
/// the others) reach the `Stack` inside it. It does not scroll: put it in a
/// [`Scroll`](naui::Scroll) for text longer than the window, scrolling only
/// vertically (`set_policy(ScrollPolicy::Never, ScrollPolicy::Auto)`). A `Scroll`
/// that may also scroll horizontally gives the view its one-line width on GTK, and
/// paragraphs no longer wrap.
///
/// The widgets keep working when the view is dropped, as other widgets in a
/// container do; keep the view to change the text later.
#[derive(Clone)]
pub struct MarkdownView {
    root: Stack,
    state: Rc<State>,
}

struct State {
    ui: Ui,
    source: RefCell<String>,
    /// 表示しているブロックと、それを表すウィジェット。`root` の子と同じ順。
    shown: RefCell<Vec<(Block, Shown)>>,
    links: Rc<Links>,
}

impl MarkdownView {
    /// A view showing `markdown`.
    pub fn new(ui: &Ui, markdown: &str) -> Result<MarkdownView> {
        let root = ui.stack(Orientation::Vertical)?;
        root.set_spacing(BLOCK_SPACING);
        root.set_align(Align::Start);
        let view = MarkdownView {
            root,
            state: Rc::new(State {
                ui: ui.clone(),
                source: RefCell::new(String::new()),
                shown: RefCell::new(Vec::new()),
                links: Rc::new(Links::default()),
            }),
        };
        view.set_markdown(markdown)?;
        Ok(view)
    }

    /// The text last given to [`new`](Self::new) or [`set_markdown`](Self::set_markdown).
    pub fn markdown(&self) -> String {
        self.state.source.borrow().clone()
    }

    /// Shows `markdown` instead.
    ///
    /// Only the blocks that differ from those shown are built again: the blocks
    /// before the first change and after the last one keep their widgets, so their
    /// selection and scroll position survive, and calling it on every keystroke of
    /// an editor stays cheap. If a widget cannot be made, the view is left as it was.
    pub fn set_markdown(&self, markdown: &str) -> Result<()> {
        if *self.state.source.borrow() == markdown && !self.state.shown.borrow().is_empty() {
            return Ok(());
        }
        self.set_document(Document::parse(markdown))?;
        *self.state.source.borrow_mut() = markdown.to_string();
        Ok(())
    }

    /// The blocks shown.
    pub fn document(&self) -> Document {
        Document::from_blocks(
            self.state
                .shown
                .borrow()
                .iter()
                .map(|(block, _)| block.clone())
                .collect(),
        )
    }

    /// Called with the `href` when a link is clicked. Calling it again replaces the
    /// previous one.
    ///
    /// Answering [`EventResponse::Continue`] lets the platform open the link (a new
    /// tab on the Web), as [`Label::on_link`] does; [`EventResponse::Handled`] keeps
    /// it from being opened, for links that act inside the app (to another part of
    /// the document, say).
    pub fn on_link(&self, f: impl FnMut(&str) -> EventResponse + 'static) {
        *self.state.links.0.borrow_mut() = Some(Box::new(f));
    }

    /// The vertical [`Stack`] holding a widget per block, in order.
    pub fn root(&self) -> &Stack {
        &self.root
    }

    /// The [`Label`] showing the block at `index` in [`document`](Self::document),
    /// if it is a paragraph, a heading or a code block. `None` for other blocks.
    pub fn label(&self, index: usize) -> Option<Label> {
        self.state.shown.borrow().get(index)?.1.label.clone()
    }

    fn set_document(&self, document: Document) -> Result<()> {
        let blocks = document.into_blocks();
        let mut shown = self.state.shown.borrow_mut();
        // 前と後ろで同じブロックはそのまま残し、間だけ作り直す。
        let prefix = shown
            .iter()
            .zip(&blocks)
            .take_while(|((old, _), new)| old == *new)
            .count();
        let room = shown.len().min(blocks.len()) - prefix;
        let suffix = shown
            .iter()
            .rev()
            .zip(blocks.iter().rev())
            .take(room)
            .take_while(|((old, _), new)| old == *new)
            .count();

        let builder = Builder {
            ui: &self.state.ui,
            links: &self.state.links,
        };
        let changed = &blocks[prefix..blocks.len() - suffix];
        let built = changed
            .iter()
            .map(|block| builder.top_level(block))
            .collect::<Result<Vec<_>>>()?;

        for _ in prefix..shown.len() - suffix {
            self.root.remove(prefix);
        }
        for (offset, widget) in built.iter().enumerate() {
            self.root.insert(prefix + offset, widget.widget.as_ref());
        }
        let end = shown.len() - suffix;
        shown.splice(prefix..end, changed.iter().cloned().zip(built));
        Ok(())
    }
}

impl AsWidget for MarkdownView {
    fn as_widget(&self) -> &dyn Widget {
        &self.root
    }
}

/// The space between blocks, in logical pixels.
const BLOCK_SPACING: f64 = 12.0;
/// The space between a list's marker and its item, and between items.
const LIST_SPACING: f64 = 6.0;

type LinkFn = dyn FnMut(&str) -> EventResponse;

/// The link handler, shared by every label of a view.
#[derive(Default)]
struct Links(RefCell<Option<Box<LinkFn>>>);

impl Links {
    fn emit(&self, href: &str) -> EventResponse {
        // 呼んでいる間は取り出しておく。通知の中から on_link や set_markdown を
        // 呼んでもよいように。
        let Some(mut f) = self.0.borrow_mut().take() else {
            return EventResponse::Continue;
        };
        let response = f(href);
        let mut slot = self.0.borrow_mut();
        if slot.is_none() {
            *slot = Some(f);
        }
        response
    }
}

/// A block shown at the top level, with its label if it is text.
struct Shown {
    widget: Box<dyn AsWidget>,
    label: Option<Label>,
}

/// Where a block sits: inside a quote, how deep in lists.
#[derive(Clone, Copy, Default)]
struct Context {
    quoted: bool,
    list_depth: usize,
}

struct Builder<'a> {
    ui: &'a Ui,
    links: &'a Rc<Links>,
}

impl Builder<'_> {
    fn top_level(&self, block: &Block) -> Result<Shown> {
        let context = Context::default();
        let label = match block {
            Block::Paragraph(text) | Block::Heading { text, .. } => {
                Some(self.heading(text, block, context)?)
            }
            Block::Code { code, .. } => {
                Some(self.text(&RichText::new().text(code.as_str()), context)?)
            }
            _ => None,
        };
        let widget: Box<dyn AsWidget> = match (block, &label) {
            (Block::Code { .. }, Some(label)) => Box::new(self.code(label)?),
            (_, Some(label)) => Box::new(label.clone()),
            _ => self.block(block, context)?,
        };
        Ok(Shown { widget, label })
    }

    /// The label of a paragraph or a heading, in the heading's style.
    fn heading(&self, text: &RichText, block: &Block, context: Context) -> Result<Label> {
        let label = self.text(text, context)?;
        if let Block::Heading { level, .. } = block {
            label.set_style(match level {
                1 => TextStyle::Title,
                2 => TextStyle::Subtitle,
                _ => TextStyle::Heading,
            });
        }
        Ok(label)
    }

    /// A code block's label in a frame.
    fn code(&self, label: &Label) -> Result<naui::Group> {
        let group = self.ui.group("")?;
        group.set_child(label);
        group.set_sizing(Sizing::fill_width());
        Ok(group)
    }

    fn block(&self, block: &Block, context: Context) -> Result<Box<dyn AsWidget>> {
        Ok(match block {
            Block::Paragraph(text) | Block::Heading { text, .. } => {
                Box::new(self.heading(text, block, context)?)
            }
            Block::Code { code, .. } => {
                let label = self.text(&RichText::new().text(code.as_str()), context)?;
                Box::new(self.code(&label)?)
            }
            Block::Quote(blocks) => {
                let row = self.ui.stack(Orientation::Horizontal)?;
                row.set_spacing(BLOCK_SPACING);
                row.set_align(Align::Fill);
                row.set_sizing(Sizing::fill_width());
                row.append(&self.ui.separator(Orientation::Vertical)?);
                let inner = Context {
                    quoted: true,
                    ..context
                };
                row.append(&self.blocks(blocks, inner, BLOCK_SPACING)?);
                Box::new(row)
            }
            Block::List { start, items } => Box::new(self.list(*start, items, context)?),
            Block::Table {
                alignments,
                header,
                rows,
            } => Box::new(self.table(alignments, header, rows, context)?),
            Block::Image { url, alt } => {
                let image = self.ui.image(url)?;
                image.set_alt(alt);
                Box::new(image)
            }
            Block::Rule => {
                let rule: Separator = self.ui.separator(Orientation::Horizontal)?;
                Box::new(rule)
            }
        })
    }

    /// Blocks one under another, filling the width.
    fn blocks(&self, blocks: &[Block], context: Context, spacing: f64) -> Result<Stack> {
        let stack = self.ui.stack(Orientation::Vertical)?;
        stack.set_spacing(spacing);
        stack.set_align(Align::Start);
        stack.set_sizing(Sizing::fill_width());
        for block in blocks {
            stack.append(self.block(block, context)?.as_ref());
        }
        Ok(stack)
    }

    fn text(&self, text: &RichText, context: Context) -> Result<Label> {
        let label = self.ui.label("")?;
        label.set_rich_text(text);
        label.set_wrap(true);
        keep_line_breaks(&label);
        label.set_selectable(true);
        label.set_sizing(Sizing::fill_width());
        if context.quoted {
            label.set_color(TextColor::Secondary);
        }
        if text.has_links() {
            let links = self.links.clone();
            label.on_link(move |href| links.emit(href));
        }
        Ok(label)
    }

    fn list(&self, start: Option<u64>, items: &[Item], context: Context) -> Result<Stack> {
        let list = self.ui.stack(Orientation::Vertical)?;
        list.set_spacing(LIST_SPACING);
        list.set_align(Align::Start);
        list.set_sizing(Sizing::fill_width());
        let inner = Context {
            list_depth: context.list_depth + 1,
            ..context
        };
        for (index, item) in items.iter().enumerate() {
            let row = self.ui.stack(Orientation::Horizontal)?;
            row.set_spacing(LIST_SPACING);
            row.set_align(Align::Start);
            row.set_sizing(Sizing::fill_width());
            match item.task {
                Some(checked) => {
                    let check = self.ui.checkbox("")?;
                    check.set_checked(checked);
                    check.set_enabled(false);
                    // 項目の文字は隣のラベルにあるので、読み上げの名前には地の文を付ける。
                    let name = task_name(item);
                    if !name.is_empty() {
                        check.set_accessible_label(Some(&name));
                    }
                    row.append(&check);
                }
                None => {
                    let marker = match start {
                        Some(first) => format!("{}.", first + index as u64),
                        None if context.list_depth.is_multiple_of(2) => "•".to_string(),
                        None => "◦".to_string(),
                    };
                    let marker = self.ui.label(&marker)?;
                    if context.quoted {
                        marker.set_color(TextColor::Secondary);
                    }
                    row.append(&marker);
                }
            }
            row.append(&self.blocks(&item.blocks, inner, LIST_SPACING)?);
            list.append(&row);
        }
        Ok(list)
    }

    fn table(
        &self,
        alignments: &[ColumnAlign],
        header: &[RichText],
        rows: &[Vec<RichText>],
        context: Context,
    ) -> Result<naui::Grid> {
        let grid = self.ui.grid()?;
        grid.set_spacing(16.0, 6.0);
        let lines = std::iter::once(header).chain(rows.iter().map(Vec::as_slice));
        for (row, cells) in lines.enumerate() {
            for (column, text) in cells.iter().enumerate() {
                let label = self.text(text, context)?;
                label.set_wrap(false);
                label.set_sizing(Sizing::AUTO);
                if row == 0 {
                    label.set_style(TextStyle::Heading);
                }
                let cell = GridCell::new(column, row);
                let align = alignments.get(column).copied().unwrap_or_default();
                if align == ColumnAlign::None {
                    grid.attach(&label, cell);
                } else {
                    grid.attach(&self.aligned(label, align)?, cell);
                }
            }
        }
        Ok(grid)
    }

    /// `label` pushed to one side of its cell, or centered, as the cross axis of a
    /// vertical stack filling the cell.
    fn aligned(&self, label: Label, align: ColumnAlign) -> Result<Stack> {
        let cell = self.ui.stack(Orientation::Vertical)?;
        cell.set_sizing(Sizing::fill_width());
        cell.set_align(match align {
            ColumnAlign::Center => Align::Center,
            ColumnAlign::End => Align::End,
            ColumnAlign::Start | ColumnAlign::None => Align::Start,
        });
        cell.append(&label);
        Ok(cell)
    }
}

/// The name screen readers give a task list item's check box: the text of the
/// item's own paragraphs and headings without formatting, one line. Nested lists
/// and other blocks are left out, since their widgets are read on their own.
fn task_name(item: &Item) -> String {
    let mut parts = Vec::new();
    for block in &item.blocks {
        let text = match block {
            Block::Paragraph(text) | Block::Heading { text, .. } => text.plain_text(),
            _ => continue,
        };
        let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if !line.is_empty() {
            parts.push(line);
        }
    }
    parts.join(" ")
}

/// Keeps the line breaks and runs of spaces of a label's text (hard breaks, and the
/// lines and indentation of code), as the other platforms' labels do.
///
/// A `<span>` collapses white space by default, and naui's Web label leaves it to
/// do so; `white-space: pre-wrap` keeps it and still wraps.
fn keep_line_breaks(label: &Label) {
    #[cfg(target_arch = "wasm32")]
    {
        use naui::web::wasm_bindgen::JsCast;
        use naui::web::Widget as _;
        if let Ok(element) = label
            .backend()
            .native_element()
            .dyn_into::<web_sys::HtmlElement>()
        {
            let _ = element.style().set_property("white-space", "pre-wrap");
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    let _ = label;
}
