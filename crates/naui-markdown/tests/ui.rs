//! Markdown shown with each platform's real widgets: the blocks become labels,
//! stacks and grids, and new text builds again only the blocks that changed.
//!
//! ```sh
//! cargo test -p naui-markdown --test ui                                  # macOS, Linux, Windows
//! cargo test -p naui-markdown --test ui --target wasm32-unknown-unknown  # the Web, in a browser
//! ```

use naui::{testing, AsWidget, Result, Ui};
use naui_markdown::{Block, MarkdownView};

naui::test_cases!(
    every_block_gets_a_widget,
    new_text_keeps_the_unchanged_blocks,
    a_dropped_view_keeps_its_widgets
);

const EVERY_BLOCK: &str = r#"# Title

A paragraph with **bold** and a [link](https://example.com).

> quoted

- [x] done
- open
  1. nested

```
code
```

| A | B |
|:--|--:|
| 1 | 2 |

![alt](missing.png)

---
"#;

/// Each block is one child of the view's stack, and the text of paragraphs,
/// headings and code blocks reaches their labels.
async fn every_block_gets_a_widget(ui: Ui) -> Result<()> {
    let window = ui.window("markdown", 480.0, 640.0)?;
    let view = MarkdownView::new(&ui, EVERY_BLOCK)?;
    window.set_child(&view);
    window.show();
    testing::settle(&ui).await;

    let document = view.document();
    assert_eq!(document.blocks().len(), 8, "{document:#?}");
    assert_eq!(view.root().len(), 8);
    assert!(matches!(
        document.blocks()[0],
        Block::Heading { level: 1, .. }
    ));
    assert_eq!(view.label(0).unwrap().text(), "Title");
    assert_eq!(
        view.label(1).unwrap().text(),
        "A paragraph with bold and a link."
    );
    assert_eq!(view.label(4).unwrap().text(), "code");
    // 引用・リスト・表・画像・区切り線はラベルではない。
    for index in [2, 3, 5, 6, 7] {
        assert!(view.label(index).is_none(), "block {index}");
    }

    view.set_visible(false);
    assert!(!view.root().is_visible());
    window.close();
    Ok(())
}

/// Only the blocks that differ are built again: the others keep their widgets,
/// which shows in a label changed from outside keeping its text.
async fn new_text_keeps_the_unchanged_blocks(ui: Ui) -> Result<()> {
    let window = ui.window("markdown", 480.0, 320.0)?;
    let view = MarkdownView::new(&ui, "first\n\nsecond\n\nthird")?;
    window.set_child(&view);
    window.show();
    testing::settle(&ui).await;
    // 作り直されたラベルなら、この印が消える。
    for index in 0..3 {
        view.label(index)
            .unwrap()
            .set_text(&format!("kept {index}"));
    }

    view.set_markdown("first\n\nchanged\n\nthird")?;
    assert_eq!(view.root().len(), 3);
    assert_eq!(view.label(0).unwrap().text(), "kept 0");
    assert_eq!(view.label(1).unwrap().text(), "changed");
    assert_eq!(view.label(2).unwrap().text(), "kept 2");

    // 間に足す・取り除く。
    view.set_markdown("first\n\nchanged\n\nnew\n\nthird")?;
    assert_eq!(view.root().len(), 4);
    assert_eq!(view.label(0).unwrap().text(), "kept 0");
    assert_eq!(view.label(2).unwrap().text(), "new");
    assert_eq!(view.label(3).unwrap().text(), "kept 2");
    view.set_markdown("first\n\nthird")?;
    assert_eq!(view.root().len(), 2);
    assert_eq!(view.label(0).unwrap().text(), "kept 0");
    assert_eq!(view.label(1).unwrap().text(), "kept 2");

    // 同じ文字列は何もしない。
    view.set_markdown("first\n\nthird")?;
    assert_eq!(view.label(1).unwrap().text(), "kept 2");
    assert_eq!(view.markdown(), "first\n\nthird");

    // 全部入れ替える・空にする。
    view.set_markdown("# other")?;
    assert_eq!(view.root().len(), 1);
    assert_eq!(view.label(0).unwrap().text(), "other");
    view.set_markdown("")?;
    assert!(view.root().is_empty());
    assert!(view.document().is_empty());
    window.close();
    Ok(())
}

/// The widgets stay in the window after the view is dropped, as other widgets in
/// a container do.
async fn a_dropped_view_keeps_its_widgets(ui: Ui) -> Result<()> {
    let window = ui.window("markdown", 480.0, 320.0)?;
    let stack = ui.stack(naui::Orientation::Vertical)?;
    let root = {
        let view = MarkdownView::new(&ui, "one\n\ntwo")?;
        stack.append(&view);
        view.root().clone()
    };
    window.set_child(&stack);
    window.show();
    testing::settle(&ui).await;
    assert_eq!(stack.len(), 1);
    assert_eq!(root.len(), 2);
    window.close();
    Ok(())
}
