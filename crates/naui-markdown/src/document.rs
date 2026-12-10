//! Markdown をブロックの並びへ読む。UI を作らないので、窓なしで確かめられる。

use naui::{RichText, TextRun};
use pulldown_cmark::{Alignment, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

/// Markdown read into blocks, each to be shown by one widget (or a few).
///
/// Inline parts (bold, links) are [`RichText`]; see [the crate's
/// documentation](crate#what-is-shown) for what has no look of its own.
///
/// ```
/// # use naui_markdown::{Block, Document};
/// let doc = Document::parse("# Title\n\nSome **bold** text.\n\n- one\n- two\n");
/// assert_eq!(doc.blocks().len(), 3);
/// let Block::Heading { level, text } = &doc.blocks()[0] else { panic!() };
/// assert_eq!((*level, text.plain_text()), (1, "Title".to_string()));
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct Document {
    blocks: Vec<Block>,
}

/// One block of a [`Document`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Block {
    /// A paragraph of text.
    Paragraph(RichText),
    /// A heading, `level` 1 to 6.
    Heading { level: u8, text: RichText },
    /// A fenced or indented code block, without its last line break.
    Code {
        /// The word after the opening fence (`rust` in ```` ```rust ````).
        language: Option<String>,
        code: String,
    },
    /// A block quote (`> `), with the blocks inside it.
    Quote(Vec<Block>),
    /// A bulleted or numbered list.
    List {
        /// The first number of a numbered list. `None` for a bulleted one.
        start: Option<u64>,
        items: Vec<Item>,
    },
    /// A table (GitHub's extension).
    Table {
        /// How each column is aligned, from the delimiter row (`:--`, `:-:`, `--:`).
        alignments: Vec<ColumnAlign>,
        header: Vec<RichText>,
        rows: Vec<Vec<RichText>>,
    },
    /// A paragraph that is a single image (`![alt](url)`). An image among other
    /// text stays in its paragraph as its alt text, linking to the image, and an
    /// image inside a link (a badge) as its alt text with that link.
    Image { url: String, alt: String },
    /// A thematic break (`---`).
    Rule,
}

/// An item of a [`Block::List`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct Item {
    /// `Some(checked)` for a task list item (`- [ ]`, `- [x]`).
    pub task: Option<bool>,
    pub blocks: Vec<Block>,
}

/// The alignment of a table column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ColumnAlign {
    /// Not given (`---`).
    #[default]
    None,
    Start,
    Center,
    End,
}

impl Document {
    /// Reads `markdown` as CommonMark with GitHub's tables, task lists and
    /// strikethrough.
    pub fn parse(markdown: &str) -> Document {
        let options =
            Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS | Options::ENABLE_STRIKETHROUGH;
        let mut builder = Builder::default();
        for event in Parser::new_ext(markdown, options) {
            builder.event(event);
        }
        builder.finish()
    }

    /// A document of `blocks`, to show blocks made some other way.
    pub fn from_blocks(blocks: Vec<Block>) -> Document {
        Document { blocks }
    }

    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    pub fn into_blocks(self) -> Vec<Block> {
        self.blocks
    }

    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }
}

/// 読んでいる途中の表。
#[derive(Default)]
struct TableParts {
    alignments: Vec<ColumnAlign>,
    header: Vec<RichText>,
    rows: Vec<Vec<RichText>>,
}

/// 読んでいる途中の入れ物。閉じたときに 1 つ外側へ渡す。
enum Container {
    Root(Vec<Block>),
    Quote(Vec<Block>),
    List(Option<u64>, Vec<Item>),
    Item(Item),
    Table(TableParts),
    /// 表の行。見出しの行も同じ形で集め、閉じるときに振り分ける。
    Row(Vec<RichText>),
}

/// 段落・見出し・表のセルなど、インラインを集めている途中の状態。
#[derive(Default)]
struct Inline {
    text: RichText,
    /// `**` の入れ子の深さ。
    bold: usize,
    /// 入れ子のリンクの行き先。いちばん内側が効く。
    links: Vec<String>,
    /// 中にある画像 (行き先と alt)。画像だけの段落を見分けるため。
    images: Vec<(String, String)>,
    /// 画像の中 (alt を集めている間) なら、その画像の番号。
    in_image: Option<usize>,
    /// 画像の外に、空白以外の文字があったか。
    other_text: bool,
}

impl Inline {
    fn push(&mut self, text: &str) {
        if let Some(index) = self.in_image {
            self.images[index].1.push_str(text);
            return;
        }
        if !text.trim().is_empty() {
            self.other_text = true;
        }
        let mut run = TextRun::new(text);
        if self.bold > 0 {
            run = run.bold();
        }
        if let Some(href) = self.links.last() {
            run = run.link(href.clone());
        }
        self.text = std::mem::take(&mut self.text).run(run);
    }
}

/// 何のためにインラインを集めているか。閉じたときの行き先を決める。
#[derive(Clone, Copy, PartialEq)]
enum InlineKind {
    Paragraph,
    Heading(u8),
    Cell,
    /// リストの項目の中で、段落に包まれていない文字 (詰まったリスト)。
    Loose,
}

struct Builder {
    stack: Vec<Container>,
    inline: Option<(InlineKind, Inline)>,
    code: Option<(Option<String>, String)>,
    /// HTML のブロックの中。中身は表示しない。
    in_html: bool,
}

impl Default for Builder {
    fn default() -> Self {
        Self {
            stack: vec![Container::Root(Vec::new())],
            inline: None,
            code: None,
            in_html: false,
        }
    }
}

impl Builder {
    fn event(&mut self, event: Event<'_>) {
        if self.in_html {
            if matches!(event, Event::End(TagEnd::HtmlBlock)) {
                self.in_html = false;
            }
            return;
        }
        if let Some((_, code)) = &mut self.code {
            match event {
                Event::Text(text) => code.push_str(&text),
                Event::End(TagEnd::CodeBlock) => {
                    let (language, mut code) = self.code.take().unwrap();
                    if code.ends_with('\n') {
                        code.pop();
                    }
                    self.push_block(Block::Code { language, code });
                }
                _ => {}
            }
            return;
        }
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(text) | Event::Code(text) => self.inline_mut().push(&text),
            Event::SoftBreak => self.inline_mut().push(" "),
            Event::HardBreak => self.inline_mut().push("\n"),
            Event::InlineHtml(html) => {
                // 改行だけは HTML で書かれることが多いので活かす。他のタグは出さない。
                let tag = html.trim().to_ascii_lowercase();
                if matches!(tag.as_str(), "<br>" | "<br/>" | "<br />") {
                    self.inline_mut().push("\n");
                }
            }
            Event::Rule => self.push_block(Block::Rule),
            Event::TaskListMarker(checked) => {
                if let Some(Container::Item(item)) = self.stack.last_mut() {
                    item.task = Some(checked);
                }
            }
            // 数式・脚注は有効にしていないので来ない。HTML は表示しない。
            _ => {}
        }
    }

    fn start(&mut self, tag: Tag<'_>) {
        match tag {
            Tag::Paragraph => self.begin_inline(InlineKind::Paragraph),
            Tag::Heading { level, .. } => self.begin_inline(InlineKind::Heading(heading(level))),
            Tag::CodeBlock(kind) => {
                self.flush_loose();
                let language = match kind {
                    CodeBlockKind::Fenced(info) => info
                        .split_whitespace()
                        .next()
                        .map(str::to_string)
                        .filter(|language| !language.is_empty()),
                    CodeBlockKind::Indented => None,
                };
                self.code = Some((language, String::new()));
            }
            Tag::HtmlBlock => {
                self.flush_loose();
                self.in_html = true;
            }
            Tag::BlockQuote(_) => {
                self.flush_loose();
                self.stack.push(Container::Quote(Vec::new()));
            }
            Tag::List(start) => {
                self.flush_loose();
                self.stack.push(Container::List(start, Vec::new()));
            }
            Tag::Item => self.stack.push(Container::Item(Item::default())),
            Tag::Table(alignments) => self.stack.push(Container::Table(TableParts {
                alignments: alignments.into_iter().map(column_align).collect(),
                ..TableParts::default()
            })),
            Tag::TableHead | Tag::TableRow => self.stack.push(Container::Row(Vec::new())),
            Tag::TableCell => self.begin_inline(InlineKind::Cell),
            Tag::Strong => self.inline_mut().bold += 1,
            Tag::Link { dest_url, .. } => self.inline_mut().links.push(dest_url.to_string()),
            Tag::Image { dest_url, .. } => {
                let inline = self.inline_mut();
                inline.images.push((dest_url.to_string(), String::new()));
                inline.in_image = Some(inline.images.len() - 1);
                // リンクの中の画像 (バッジなど) は、リンクを活かすため文中の扱いにする。
                if !inline.links.is_empty() {
                    inline.other_text = true;
                }
            }
            // 斜体・取り消し線は RichText に見た目が無いので、文字だけ出す。
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::TableCell => self.end_inline(),
            TagEnd::BlockQuote(_) => {
                self.flush_loose();
                if let Some(Container::Quote(blocks)) = self.stack.pop() {
                    self.push_block(Block::Quote(blocks));
                }
            }
            TagEnd::List(_) => {
                if let Some(Container::List(start, items)) = self.stack.pop() {
                    self.push_block(Block::List { start, items });
                }
            }
            TagEnd::Item => {
                self.flush_loose();
                if let Some(Container::Item(item)) = self.stack.pop() {
                    if let Some(Container::List(_, items)) = self.stack.last_mut() {
                        items.push(item);
                    }
                }
            }
            TagEnd::TableHead | TagEnd::TableRow => {
                if let Some(Container::Row(cells)) = self.stack.pop() {
                    if let Some(Container::Table(table)) = self.stack.last_mut() {
                        if tag == TagEnd::TableHead {
                            table.header = cells;
                        } else {
                            table.rows.push(cells);
                        }
                    }
                }
            }
            TagEnd::Table => {
                if let Some(Container::Table(table)) = self.stack.pop() {
                    self.push_block(Block::Table {
                        alignments: table.alignments,
                        header: table.header,
                        rows: table.rows,
                    });
                }
            }
            TagEnd::Strong => {
                let inline = self.inline_mut();
                inline.bold = inline.bold.saturating_sub(1);
            }
            TagEnd::Link => {
                self.inline_mut().links.pop();
            }
            TagEnd::Image => {
                let inline = self.inline_mut();
                if let Some(index) = inline.in_image.take() {
                    // 文中の画像は、alt を画像へのリンクとして残す (リンクの中なら
                    // そのリンクのまま)。画像だけの段落なら、閉じるときに
                    // Block::Image に置き換わる。
                    let (url, alt) = inline.images[index].clone();
                    let label = if alt.is_empty() { url.clone() } else { alt };
                    let other_text = inline.other_text;
                    let outer = inline.links.is_empty();
                    if outer {
                        inline.links.push(url);
                    }
                    inline.push(&label);
                    if outer {
                        inline.links.pop();
                    }
                    inline.other_text = other_text;
                }
            }
            _ => {}
        }
    }

    fn begin_inline(&mut self, kind: InlineKind) {
        self.flush_loose();
        self.inline = Some((kind, Inline::default()));
    }

    /// 段落の外で来たインライン (詰まったリストの項目) は、暗黙の段落として集める。
    fn inline_mut(&mut self) -> &mut Inline {
        &mut self
            .inline
            .get_or_insert_with(|| (InlineKind::Loose, Inline::default()))
            .1
    }

    fn flush_loose(&mut self) {
        if matches!(self.inline, Some((InlineKind::Loose, _))) {
            self.end_inline();
        }
    }

    fn end_inline(&mut self) {
        let Some((kind, inline)) = self.inline.take() else {
            return;
        };
        match kind {
            InlineKind::Paragraph | InlineKind::Loose => {
                let only_image = inline.images.len() == 1 && !inline.other_text;
                if only_image {
                    let (url, alt) = inline.images.into_iter().next().unwrap();
                    self.push_block(Block::Image { url, alt });
                } else if !inline.text.runs().is_empty() {
                    self.push_block(Block::Paragraph(inline.text));
                }
            }
            InlineKind::Heading(level) => self.push_block(Block::Heading {
                level,
                text: inline.text,
            }),
            InlineKind::Cell => {
                if let Some(Container::Row(cells)) = self.stack.last_mut() {
                    cells.push(inline.text);
                }
            }
        }
    }

    fn push_block(&mut self, block: Block) {
        match self.stack.last_mut() {
            Some(Container::Root(blocks) | Container::Quote(blocks)) => blocks.push(block),
            Some(Container::Item(item)) => item.blocks.push(block),
            // 表やリストの直下にブロックは来ない。
            _ => {}
        }
    }

    fn finish(mut self) -> Document {
        self.flush_loose();
        // 閉じていない入れ物は無いはずだが、念のため外側から畳む。
        while self.stack.len() > 1 {
            match self.stack.pop() {
                Some(Container::Quote(blocks)) => self.push_block(Block::Quote(blocks)),
                Some(Container::List(start, items)) => {
                    self.push_block(Block::List { start, items })
                }
                _ => {}
            }
        }
        match self.stack.pop() {
            Some(Container::Root(blocks)) => Document { blocks },
            _ => Document::default(),
        }
    }
}

fn heading(level: HeadingLevel) -> u8 {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

fn column_align(align: Alignment) -> ColumnAlign {
    match align {
        Alignment::None => ColumnAlign::None,
        Alignment::Left => ColumnAlign::Start,
        Alignment::Center => ColumnAlign::Center,
        Alignment::Right => ColumnAlign::End,
    }
}
