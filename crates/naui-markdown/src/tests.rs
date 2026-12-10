//! 窓を作らずに、Markdown がどのブロックに読まれるかを確かめる。

use naui::{RichText, TextRun};

use crate::{Block, ColumnAlign, Document, Item};

fn blocks(markdown: &str) -> Vec<Block> {
    Document::parse(markdown).into_blocks()
}

fn paragraph(text: RichText) -> Block {
    Block::Paragraph(text)
}

fn plain(text: &str) -> Block {
    paragraph(RichText::new().text(text))
}

#[test]
fn paragraphs_and_headings() {
    assert_eq!(
        blocks("# One\n\nFirst line\nsame paragraph.\n\n### Three\n\nSecond"),
        vec![
            Block::Heading {
                level: 1,
                text: RichText::new().text("One"),
            },
            plain("First line same paragraph."),
            Block::Heading {
                level: 3,
                text: RichText::new().text("Three"),
            },
            plain("Second"),
        ]
    );
    // Setext の見出しも同じ。
    assert_eq!(
        blocks("Two\n---\n"),
        vec![Block::Heading {
            level: 2,
            text: RichText::new().text("Two"),
        }]
    );
    assert!(Document::parse("").is_empty());
    assert!(Document::parse("\n\n  \n").is_empty());
}

#[test]
fn bold_and_links_become_runs() {
    assert_eq!(
        blocks("Some **bold** and [a **link**](https://example.com)."),
        vec![paragraph(
            RichText::new()
                .text("Some ")
                .bold("bold")
                .text(" and ")
                .link("a ", "https://example.com")
                .run(TextRun::new("link").bold().link("https://example.com"))
                .text(".")
        )]
    );
    // 自動リンク。
    assert_eq!(
        blocks("<https://example.com>"),
        vec![paragraph(
            RichText::new().link("https://example.com", "https://example.com")
        )]
    );
}

#[test]
fn italic_code_and_strikethrough_keep_their_text() {
    // RichText に見た目が無いので、文字だけ残る。
    assert_eq!(blocks("*a* _b_ `c` ~~d~~"), vec![plain("a b c d")]);
}

#[test]
fn line_breaks() {
    assert_eq!(blocks("a  \nb"), vec![plain("a\nb")]);
    assert_eq!(blocks("a\\\nb"), vec![plain("a\nb")]);
    assert_eq!(blocks("a<br>b"), vec![plain("a\nb")]);
    // 他の HTML は出さない。
    assert_eq!(blocks("a <span>b</span>"), vec![plain("a b")]);
    assert_eq!(
        blocks("<div>\nhidden\n</div>\n\nshown"),
        vec![plain("shown")]
    );
}

#[test]
fn code_blocks() {
    assert_eq!(
        blocks("```rust\nfn main() {}\n\n```\n\n    indented\n"),
        vec![
            Block::Code {
                language: Some("rust".into()),
                code: "fn main() {}\n".into(),
            },
            Block::Code {
                language: None,
                code: "indented".into(),
            },
        ]
    );
    // 中の Markdown は読まない。
    assert_eq!(
        blocks("```\n**not bold**\n```"),
        vec![Block::Code {
            language: None,
            code: "**not bold**".into(),
        }]
    );
}

#[test]
fn tight_and_loose_lists() {
    let item = |text: &str| Item {
        task: None,
        blocks: vec![plain(text)],
    };
    let expected = vec![Block::List {
        start: None,
        items: vec![item("one"), item("two")],
    }];
    assert_eq!(blocks("- one\n- two\n"), expected);
    assert_eq!(blocks("- one\n\n- two\n"), expected);
    assert_eq!(
        blocks("3. three\n4. four\n"),
        vec![Block::List {
            start: Some(3),
            items: vec![item("three"), item("four")],
        }]
    );
}

#[test]
fn nested_lists_and_blocks_in_items() {
    assert_eq!(
        blocks("- outer\n  - inner\n- second\n\n  ```\n  code\n  ```\n"),
        vec![Block::List {
            start: None,
            items: vec![
                Item {
                    task: None,
                    blocks: vec![
                        plain("outer"),
                        Block::List {
                            start: None,
                            items: vec![Item {
                                task: None,
                                blocks: vec![plain("inner")],
                            }],
                        },
                    ],
                },
                Item {
                    task: None,
                    blocks: vec![
                        plain("second"),
                        Block::Code {
                            language: None,
                            code: "code".into(),
                        },
                    ],
                },
            ],
        }]
    );
}

#[test]
fn task_lists() {
    assert_eq!(
        blocks("- [ ] todo\n- [x] done\n- plain"),
        vec![Block::List {
            start: None,
            items: vec![
                Item {
                    task: Some(false),
                    blocks: vec![plain("todo")],
                },
                Item {
                    task: Some(true),
                    blocks: vec![plain("done")],
                },
                Item {
                    task: None,
                    blocks: vec![plain("plain")],
                },
            ],
        }]
    );
}

/// The check box of a task item is named after the item's text, without its
/// formatting and nested lists, since the text itself sits in the label beside it.
#[test]
fn task_items_name_their_check_boxes() {
    let names = |markdown: &str| match &blocks(markdown)[..] {
        [Block::List { items, .. }] => items.iter().map(crate::task_name).collect::<Vec<_>>(),
        other => panic!("{other:#?}"),
    };
    assert_eq!(
        names("- [x] **Bold** and [a link](https://example.com)\n  hard\\\n  break\n- [ ]\n- [ ] parent\n  - [ ] child"),
        ["Bold and a link hard break", "", "parent"]
    );
}

#[test]
fn quotes_hold_blocks() {
    assert_eq!(
        blocks("> quoted **text**\n>\n> - item\n\nafter"),
        vec![
            Block::Quote(vec![
                paragraph(RichText::new().text("quoted ").bold("text")),
                Block::List {
                    start: None,
                    items: vec![Item {
                        task: None,
                        blocks: vec![plain("item")],
                    }],
                },
            ]),
            plain("after"),
        ]
    );
}

#[test]
fn tables() {
    assert_eq!(
        blocks("| A | **B** | C |\n|:--|:-:|--:|\n| 1 | 2 | 3 |\n| x | | z |\n"),
        vec![Block::Table {
            alignments: vec![ColumnAlign::Start, ColumnAlign::Center, ColumnAlign::End],
            header: vec![
                RichText::new().text("A"),
                RichText::new().bold("B"),
                RichText::new().text("C"),
            ],
            rows: vec![
                vec![
                    RichText::new().text("1"),
                    RichText::new().text("2"),
                    RichText::new().text("3"),
                ],
                vec![
                    RichText::new().text("x"),
                    RichText::new(),
                    RichText::new().text("z"),
                ],
            ],
        }]
    );
    assert_eq!(
        blocks("| A |\n|---|\n"),
        vec![Block::Table {
            alignments: vec![ColumnAlign::None],
            header: vec![RichText::new().text("A")],
            rows: vec![],
        }]
    );
}

#[test]
fn images() {
    assert_eq!(
        blocks("![A cat](cat.png)"),
        vec![Block::Image {
            url: "cat.png".into(),
            alt: "A cat".into(),
        }]
    );
    // 文中の画像は alt を画像へのリンクとして残す。
    assert_eq!(
        blocks("See ![the cat](cat.png) here."),
        vec![paragraph(
            RichText::new()
                .text("See ")
                .link("the cat", "cat.png")
                .text(" here.")
        )]
    );
    // alt が無ければ URL を見せる。
    assert_eq!(
        blocks("a ![](cat.png)"),
        vec![paragraph(
            RichText::new().text("a ").link("cat.png", "cat.png")
        )]
    );
    // リンクの中の画像 (バッジ) は、alt をそのリンクとして残す。
    assert_eq!(
        blocks(
            "[![build](badge.svg)](https://ci.example) [![docs](docs.svg)](https://docs.example)"
        ),
        vec![paragraph(
            RichText::new()
                .link("build", "https://ci.example")
                .text(" ")
                .link("docs", "https://docs.example")
        )]
    );
}

#[test]
fn rules() {
    assert_eq!(
        blocks("a\n\n---\n\nb"),
        vec![plain("a"), Block::Rule, plain("b")]
    );
}
