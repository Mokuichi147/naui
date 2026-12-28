use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

use naui::{
    Align, DragData, GridCell, Length, ListItem, ListRow, Orientation, PopupItem, Result,
    SelectionMode, Sizing, Track, TreeItem, TreeRow, Ui,
};

use crate::parts::{self, Notice};

/// List の補足表示、無効な行、単一・複数選択、行の起動と行ごとのコンテキストメニュー、
/// 行がとても多いリスト、行の並べ替えとリストのあいだのドラッグ、ListRow の任意内容の行と行クリック、Tree の開閉・選択、
/// TreeRow のウィジェットの項目、項目がとても多い Tree。
pub(crate) fn build(ui: &Ui, notice: &Notice) -> Result<naui::Stack> {
    let pane = parts::pane(ui)?;

    // ListItem を set_items で並べる。行の起動はダブルクリックか Enter、
    // 行を右クリックすると、その行についての PopupMenu が開く。
    parts::section(ui, &pane, "List")?;

    let detailed = vec![
        ListItem::new("Inbox").detail("3 unread"),
        ListItem::new("Drafts").detail("1 draft"),
        ListItem::new("Sent").detail("Updated today"),
        ListItem::new("Archive").detail("128 items").enabled(false),
        ListItem::new("Trash"),
    ];
    let plain: Vec<ListItem> = detailed
        .iter()
        .map(|item| ListItem::new(&item.label).enabled(item.enabled))
        .collect();

    let list = ui.list()?;
    list.set_items(&detailed);
    list.set_sizing(
        Sizing::new()
            .width(Length::Fill)
            .height(Length::Fixed(180.0)),
    );
    // GTK はダブルクリックの 2 回目でも同じ選択を通知する。そのまま出すと
    // 直前の「起動」のトーストを上書きしてしまうので、変わったときだけ出す。
    // 行の作り直しや select などは通知せずに選択を変えるので、そのたびに
    // 覚えた選択を忘れる (同じ行を選び直したときにトーストが出なくなる)。
    let last_selection: Rc<RefCell<Option<Vec<usize>>>> = Rc::new(RefCell::new(None));
    list.on_select({
        let notice = notice.clone();
        let detailed = detailed.clone();
        let last_selection = last_selection.clone();
        move |indices| {
            let mut last = last_selection.borrow_mut();
            if last.as_deref() == Some(indices) {
                return;
            }
            *last = Some(indices.to_vec());
            drop(last);
            let labels: Vec<&str> = indices
                .iter()
                .filter_map(|&index| detailed.get(index).map(|item| item.label.as_str()))
                .collect();
            if labels.is_empty() {
                notice.show("Selected: none");
            } else {
                notice.show(&format!("Selected: {}", labels.join(" / ")));
            }
        }
    });

    // 一覧を操作するものは、一覧のすぐ上に 1 行でまとめる。
    let (mode_row, mode) = parts::choice(ui, "Selection", &["Single", "Multiple"])?;
    mode.on_select({
        let list = list.clone();
        let last_selection = last_selection.clone();
        move |index| {
            list.set_selection_mode(if index == 0 {
                SelectionMode::Single
            } else {
                SelectionMode::Multiple
            });
            *last_selection.borrow_mut() = None;
        }
    });

    list.on_row_activate({
        let notice = notice.clone();
        let detailed = detailed.clone();
        move |index| {
            if let Some(item) = detailed.get(index) {
                notice.show(&format!("Activated: {}", item.label));
            }
        }
    });

    // 行ごとの文脈メニュー。右クリックされた行を覚えておき、
    // 項目の文言もその行に合わせてから出す。
    let popup = ui.popup_menu()?;
    let clicked: Rc<Cell<Option<usize>>> = Rc::new(Cell::new(None));
    // list の通知が popup を持つので、popup の通知の側は list を弱参照で捕まえる
    // (PopupMenu には downgrade() が無い)。
    popup.on_select({
        let list = list.downgrade();
        let notice = notice.clone();
        let detailed = detailed.clone();
        let clicked = clicked.clone();
        let last_selection = last_selection.clone();
        move |path| {
            let (Some(row), Some(list)) = (clicked.get(), list.upgrade()) else {
                return;
            };
            match *path {
                [0] => {
                    list.select(row);
                    *last_selection.borrow_mut() = None;
                }
                [1] => {
                    if let Some(item) = detailed.get(row) {
                        notice.show(&format!("Open: {}", item.label));
                    }
                }
                [2] => {
                    list.clear_selection();
                    *last_selection.borrow_mut() = None;
                }
                _ => {}
            }
        }
    });
    list.on_context_menu({
        let list = list.downgrade();
        let detailed = detailed.clone();
        move |index, at| {
            let (Some(item), Some(list)) = (detailed.get(index), list.upgrade()) else {
                return;
            };
            clicked.set(Some(index));
            popup.set_items(&[
                PopupItem::new(format!("Select “{}”", item.label)),
                PopupItem::new(format!("Open “{}”", item.label)),
                PopupItem::new("Clear selection"),
                PopupItem::separator(),
                PopupItem::new("Disabled item").enabled(false),
            ]);
            popup.open_at(&list, at.x, at.y);
        }
    });

    let select_example = ui.button("Select 1 and 3")?;
    select_example.on_click({
        let list = list.clone();
        let last_selection = last_selection.clone();
        move || {
            list.select_many(&[0, 2]);
            *last_selection.borrow_mut() = None;
        }
    });
    let detail_toggle = ui.checkbox("Details")?;
    detail_toggle.set_checked(true);
    detail_toggle.on_toggle({
        let list = list.clone();
        let detailed = detailed.clone();
        move |showing| {
            list.set_items(if showing { &detailed } else { &plain });
            *last_selection.borrow_mut() = None;
        }
    });
    let actions = parts::row(ui)?;
    actions.append(&mode_row);
    actions.append(&select_example);
    actions.append(&detail_toggle);
    pane.append(&actions);
    pane.append(&list);

    build_large_list(ui, &pane, notice)?;
    build_reorderable_list(ui, &pane, notice)?;
    build_dragging_between(ui, &pane, notice)?;
    build_composed_list(ui, &pane)?;
    build_dynamic_rows(ui, &pane)?;

    build_tree(ui, &pane, notice)?;
    build_widget_tree(ui, &pane, notice)?;
    build_large_tree(ui, &pane, notice)?;
    Ok(pane)
}

/// 設定画面のような、先頭・本文・末尾を自由に組んだ行 (`ListRow`)。
///
/// 組み立てたウィジェットを set_rows で並べる。行を押すと on_activate で
/// チェックが切り替わる。
/// 行がとても多いリスト。組み立てるのは画面に出ている分だけなので、開くのも
/// スクロールするのも行数によらない。選択は画面の外の行にも残る。
fn build_large_list(ui: &Ui, pane: &naui::Stack, notice: &Notice) -> Result<()> {
    const ROWS: usize = 100_000;
    parts::section(ui, pane, "Large list")?;

    let list = ui.list()?;
    list.set_selection_mode(SelectionMode::Multiple);
    list.set_items(&ListItem::list(
        (1..=ROWS).map(|number| format!("Row {number}")),
    ));
    list.set_sizing(
        Sizing::new()
            .width(Length::Fill)
            .height(Length::Fixed(180.0)),
    );
    list.on_select({
        let notice = notice.clone();
        move |indices| notice.show(&format!("{} of {ROWS} rows selected", indices.len()))
    });

    let actions = ui.stack(Orientation::Horizontal)?;
    let jump = ui.button("Go to the middle")?;
    jump.on_click({
        let list = list.downgrade();
        move || {
            if let Some(list) = list.upgrade() {
                list.scroll_to_row(ROWS / 2);
            }
        }
    });
    actions.append(&jump);
    pane.append(&actions);
    pane.append(&list);
    Ok(())
}

/// 行をドラッグで並べ替えられるリスト。選んだ行をつかむと選択ごと動き、
/// on_reorder で手元のデータも同じように動かす。
fn build_reorderable_list(ui: &Ui, pane: &naui::Stack, notice: &Notice) -> Result<()> {
    parts::section(ui, pane, "Reorderable list")?;

    let tasks = Rc::new(RefCell::new(vec![
        "Write the draft",
        "Ask for a review",
        "Fix the comments",
        "Merge",
        "Release",
    ]));
    let list = ui.list()?;
    list.set_selection_mode(SelectionMode::Multiple);
    list.set_items(
        &tasks
            .borrow()
            .iter()
            .map(|&task| ListItem::new(task))
            .collect::<Vec<_>>(),
    );
    list.set_sizing(
        Sizing::new()
            .width(Length::Fill)
            .height(Length::Fixed(180.0)),
    );
    list.set_reorderable(true);
    list.on_reorder({
        let notice = notice.clone();
        let tasks = tasks.clone();
        move |moved| {
            moved.apply(&mut tasks.borrow_mut());
            notice.show(&format!("Order: {}", tasks.borrow().join(" / ")));
        }
    });
    pane.append(&list);
    Ok(())
}

/// 2 つのリストのあいだで行を運ぶ。運んだ文字はほかのアプリへも落とせ、下の
/// ラベルへ落とすと行が消える。どちらのリストの行かは、アプリの型で見分ける。
fn build_dragging_between(ui: &Ui, pane: &naui::Stack, notice: &Notice) -> Result<()> {
    parts::section(ui, pane, "Dragging between lists")?;

    /// 運んでいる行。`side` は元のリスト。
    struct Carried {
        side: usize,
        rows: Vec<usize>,
    }

    let tasks = Rc::new(RefCell::new([
        vec!["Write the draft", "Ask for a review", "Fix the comments"],
        vec!["Choose a title"],
    ]));
    let lists = [ui.list()?, ui.list()?];
    let show = {
        let lists = lists.clone();
        let tasks = tasks.clone();
        Rc::new(move || {
            for (list, tasks) in lists.iter().zip(tasks.borrow().iter()) {
                list.set_items(&ListItem::list(tasks.iter().copied()));
            }
        })
    };
    // `Carried` の行を手元のデータから抜き出す。
    let take = {
        let tasks = tasks.clone();
        move |carried: &Carried| {
            let from = &mut tasks.borrow_mut()[carried.side];
            let mut taken: Vec<_> = carried
                .rows
                .iter()
                .rev()
                .map(|&row| from.remove(row))
                .collect();
            taken.reverse();
            taken
        }
    };

    let row = parts::row(ui)?;
    for (side, list) in lists.iter().enumerate() {
        list.set_selection_mode(SelectionMode::Multiple);
        list.set_sizing(
            Sizing::new()
                .width(Length::Fill)
                .height(Length::Fixed(140.0)),
        );
        list.set_reorderable(true);
        list.on_reorder({
            let tasks = tasks.clone();
            move |moved| moved.apply(&mut tasks.borrow_mut()[side])
        });
        list.set_row_drag({
            let tasks = tasks.clone();
            move |rows| {
                let tasks = &tasks.borrow()[side];
                let text: Vec<_> = rows.iter().map(|&row| tasks[row]).collect();
                let rows = rows.to_vec();
                let data = DragData::new().text(text.join("\n"));
                Some(data.value(Carried { side, rows }))
            }
        });
        list.on_row_drop(|data, _| data.get::<Carried>().is_some(), {
            let (tasks, take, show) = (tasks.clone(), take.clone(), show.clone());
            let notice = notice.clone();
            move |data, gap| {
                let Some(carried) = data.get::<Carried>() else {
                    return;
                };
                let taken = take(carried);
                notice.show(&format!("Moved: {}", taken.join(" / ")));
                tasks.borrow_mut()[side].splice(gap..gap, taken);
                show();
            }
        });
        row.append(list);
    }
    let trash = ui.label("Drop rows here to remove them.")?;
    trash.set_sizing(
        Sizing::new()
            .width(Length::Fill)
            .height(Length::Fixed(40.0)),
    );
    trash.on_drop(|data| data.get::<Carried>().is_some(), {
        let (notice, show) = (notice.clone(), show.clone());
        move |data| {
            if let Some(carried) = data.get::<Carried>() {
                notice.show(&format!("Removed: {}", take(carried).join(" / ")));
                show();
            }
        }
    });
    show();
    pane.append(&row);
    pane.append(&trash);
    Ok(())
}

fn build_composed_list(ui: &Ui, pane: &naui::Stack) -> Result<()> {
    parts::section(ui, pane, "ListRow")?;

    let mut rows = Vec::new();
    for (checked, title, detail, action) in [
        (true, "Wi-Fi", "Show in menu bar", "Options…"),
        (false, "Bluetooth", "Manage nearby devices", "Details…"),
        (true, "Battery", "Show percentage", "Settings…"),
    ] {
        let row = ui.grid()?;
        row.set_column_track(0, Track::Auto);
        row.set_column_track(1, Track::FILL);
        row.set_column_track(2, Track::Auto);
        row.set_spacing(10.0, 0.0);

        let check = ui.checkbox("")?;
        check.set_checked(checked);
        row.attach(&check, GridCell::new(0, 0));

        let text = ui.stack(Orientation::Vertical)?;
        text.set_align(Align::Start);
        text.set_spacing(2.0);
        text.append(&ui.label(title)?);
        text.append(&ui.label(detail)?);
        text.set_sizing(Sizing::fill_width());
        row.attach(&text, GridCell::new(1, 0));

        row.attach(&ui.button(action)?, GridCell::new(2, 0));
        row.set_sizing(Sizing::fill_width());
        let list_row = ListRow::new(&row).selectable(false);
        // 行のラベルや余白を押したときだけ呼ばれる。チェックボックスや
        // ボタンを直接押したときは、それぞれのコールバックだけが動く。
        list_row.on_activate({
            let check = check.clone();
            move || check.set_checked(!check.is_checked())
        });
        rows.push(list_row);
    }

    let settings = ui.list()?;
    settings.set_rows(&rows);
    settings.set_sizing(Sizing::fill_width());
    pane.append(&settings);
    Ok(())
}

/// コールバックの中で `Ui` を clone し、行を後から組み立てる。
///
/// 押されたところで行の中身を組み立て、set_rows へ渡す。
fn build_dynamic_rows(ui: &Ui, pane: &naui::Stack) -> Result<()> {
    parts::section(ui, pane, "Rows built later")?;

    let list = ui.list()?;
    list.set_sizing(Sizing::fill_width());
    // 行は積み上げていくので、並びはアプリ側で持つ。
    let rows: Rc<RefCell<Vec<ListRow>>> = Rc::new(RefCell::new(Vec::new()));

    let actions = parts::row(ui)?;
    let add = ui.button("Add row")?;
    add.on_click({
        // コールバックへ持ち込むのは clone した Ui。中身は同じ。
        let ui = ui.clone();
        let list = list.clone();
        let rows = rows.clone();
        move || {
            let index = rows.borrow().len() + 1;
            // ウィジェットを作る API は Result を返すので、ここで受ける。
            let (Ok(content), Ok(check), Ok(label)) = (
                ui.grid(),
                ui.checkbox(""),
                ui.label(&format!("Row {index}")),
            ) else {
                return;
            };
            content.set_column_track(0, Track::Auto);
            content.set_column_track(1, Track::FILL);
            content.set_spacing(10.0, 0.0);
            content.attach(&check, GridCell::new(0, 0));
            label.set_sizing(Sizing::fill_width());
            content.attach(&label, GridCell::new(1, 0));
            content.set_sizing(Sizing::fill_width());

            // 後から作った行でも、通知の付け方はふつうの行と同じ。
            let row = ListRow::new(&content).selectable(false);
            row.on_activate(move || check.set_checked(!check.is_checked()));
            rows.borrow_mut().push(row);
            list.set_rows(&rows.borrow());
        }
    });
    actions.append(&add);

    let clear = ui.button("Clear")?;
    clear.on_click({
        let list = list.clone();
        let rows = rows.clone();
        move || {
            rows.borrow_mut().clear();
            list.set_rows(&rows.borrow());
        }
    });
    actions.append(&clear);

    pane.append(&actions);
    pane.append(&list);
    Ok(())
}

/// Tree の入れ子・開閉・選べない枝・複数選択・ドラッグでの並べ替え・通知。
fn build_tree(ui: &Ui, pane: &naui::Stack, notice: &Notice) -> Result<()> {
    parts::section(ui, pane, "Tree")?;

    let items = Rc::new(RefCell::new(vec![
        TreeItem::new("src").expanded(true).children([
            TreeItem::new("main.rs").detail("Entry point"),
            TreeItem::new("lib.rs"),
            TreeItem::new("ui").children([
                TreeItem::new("list.rs"),
                TreeItem::new("tree.rs").detail("This page"),
            ]),
        ]),
        TreeItem::new("docs").child(TreeItem::new("guide.md").detail("12 KB")),
        TreeItem::new("target")
            .enabled(false)
            .detail("Build output")
            .child(TreeItem::new("debug")),
    ]));

    let tree = ui.tree()?;
    tree.set_items(&items.borrow());
    tree.set_sizing(
        Sizing::new()
            .width(Length::Fill)
            .height(Length::Fixed(200.0)),
    );

    // 通知は先頭の 1 つ。複数選択では、選ばれているものを `selection` で読む。
    tree.on_select({
        let notice = notice.clone();
        let items = items.clone();
        let this = tree.clone();
        move |_| {
            let items = items.borrow();
            let labels: Vec<&str> = this
                .selection()
                .iter()
                .filter_map(|path| TreeItem::at(&items, path))
                .map(|item| item.label.as_str())
                .collect();
            match labels.is_empty() {
                true => notice.show("Selected: none"),
                false => notice.show(&format!("Selected: {}", labels.join(" / "))),
            }
        }
    });
    tree.on_expand({
        let notice = notice.clone();
        let items = items.clone();
        move |path, expanded| {
            let items = items.borrow();
            let Some(item) = TreeItem::at(&items, path) else {
                return;
            };
            let state = if expanded { "Expanded" } else { "Collapsed" };
            notice.show(&format!("{state} {}", item.label));
        }
    });

    // 行をドラッグして並べ替えるか、別の枝の中へ移す。手元の項目も同じように動かす。
    tree.set_reorderable(true);
    tree.on_reorder({
        let notice = notice.clone();
        move |moved| {
            moved.apply(&mut items.borrow_mut(), |item| &mut item.children);
            let count = moved.items.len();
            notice.show(&format!("Moved {count} item(s) to {:?}", moved.to.parent));
        }
    });

    let actions = parts::row(ui)?;
    let expand_all = ui.button("Expand all")?;
    expand_all.on_click({
        let tree = tree.clone();
        move || tree.expand_all()
    });
    let collapse_all = ui.button("Collapse all")?;
    collapse_all.on_click({
        let tree = tree.clone();
        move || tree.collapse_all()
    });
    // 閉じた枝の中でも、祖先ごと開いてから選ばれる。
    let select_deep = ui.button("Select tree.rs")?;
    select_deep.on_click({
        let tree = tree.clone();
        move || tree.select(&[0, 2, 1])
    });

    actions.append(&expand_all);
    actions.append(&collapse_all);
    actions.append(&select_deep);

    // 複数選択では ⌘ / Ctrl と Shift で選ぶ。枝を選んでも子は選ばれない。
    let (mode_row, mode) = parts::choice(ui, "Selection", &["Single", "Multiple"])?;
    mode.on_select({
        let tree = tree.clone();
        move |index| {
            tree.set_selection_mode(match index {
                0 => SelectionMode::Single,
                _ => SelectionMode::Multiple,
            })
        }
    });
    pane.append(&mode_row);
    pane.append(&actions);
    pane.append(&tree);
    Ok(())
}

/// 項目にウィジェットを置いた Tree (`TreeRow`)。チェックボックスやボタンを押しても
/// 項目は選ばれない。
fn build_widget_tree(ui: &Ui, pane: &naui::Stack, notice: &Notice) -> Result<()> {
    parts::section(ui, pane, "Tree with widgets")?;

    // 同期するフォルダを選ぶ画面のような行: チェックボックスと、末尾の大きさ。
    let folder = |name: &str, size: &str, synced: bool| -> Result<naui::Stack> {
        let content = ui.stack(Orientation::Horizontal)?;
        content.set_align(Align::Center);
        let check = ui.checkbox(name)?;
        check.set_checked(synced);
        check.on_toggle({
            let notice = notice.clone();
            let name = name.to_string();
            move |checked| {
                let state = if checked { "Syncing" } else { "Not syncing" };
                notice.show(&format!("{state} {name}"));
            }
        });
        content.append(&check);
        let spacer = ui.spacer()?;
        content.append(&spacer);
        content.append(&ui.label(size)?);
        content.set_sizing(Sizing::fill_width());
        Ok(content)
    };
    let shared = ui.stack(Orientation::Horizontal)?;
    shared.set_align(Align::Center);
    shared.append(&ui.label("Shared with me")?);
    let spacer = ui.spacer()?;
    shared.append(&spacer);
    let refresh = ui.button("Refresh")?;
    refresh.on_click({
        let notice = notice.clone();
        move || notice.show("Refreshed the shared folders")
    });
    shared.append(&refresh);
    shared.set_sizing(Sizing::fill_width());

    let rows = [
        TreeRow::new(&folder("Documents", "1.2 GB", true)?)
            .expanded(true)
            .children([
                TreeRow::new(&folder("Invoices", "48 MB", true)?),
                TreeRow::new(&folder("Photos", "860 MB", false)?),
            ]),
        TreeRow::new(&folder("Music", "12 GB", false)?),
        // 選べない項目でも、中のボタンは押せる。
        TreeRow::new(&shared)
            .selectable(false)
            .child(TreeRow::new(&folder("Team", "3.4 GB", false)?)),
    ];

    let tree = ui.tree()?;
    tree.set_rows(&rows);
    tree.set_sizing(
        Sizing::new()
            .width(Length::Fill)
            .height(Length::Fixed(200.0)),
    );
    tree.on_select({
        let notice = notice.clone();
        move |path| match path.is_empty() {
            true => notice.show("Selected: none"),
            false => notice.show(&format!("Selected item {path:?}")),
        }
    });
    pane.append(&tree);
    Ok(())
}

/// 項目が 1 万を超える Tree。形は先に渡し、行の中身は画面に出たときに
/// 組み立てる (`Tree::set_row_builder`)。
fn build_large_tree(ui: &Ui, pane: &naui::Stack, notice: &Notice) -> Result<()> {
    const FOLDERS: usize = 100;
    const FILES: usize = 100;

    parts::section(ui, pane, "Tree built as you scroll")?;

    // 形だけを渡すので、文字は空でよい。
    let shape: Vec<TreeItem> = (0..FOLDERS)
        .map(|_| {
            TreeItem::new("")
                .expanded(true)
                .children((0..FILES).map(|_| TreeItem::new("")))
        })
        .collect();
    let name = |path: &[usize]| match path {
        [folder] => format!("Folder {}", folder + 1),
        [folder, file, ..] => format!("File {}-{}", folder + 1, file + 1),
        [] => String::new(),
    };

    // 行は離れると手放され、戻ると作り直される。印はアプリ側で覚えておく。
    let starred = Rc::new(RefCell::new(HashSet::<Vec<usize>>::new()));
    let tree = ui.tree()?;
    tree.set_row_builder(&shape, {
        let ui = ui.clone();
        move |path| {
            let row = ui.stack(Orientation::Horizontal)?;
            row.set_align(Align::Center);
            if path.len() == 1 {
                row.append(&ui.label(&name(path))?);
                return Ok(TreeRow::new(&row));
            }
            let check = ui.checkbox(&name(path))?;
            check.set_checked(starred.borrow().contains(path));
            check.on_toggle({
                let starred = starred.clone();
                let path = path.to_vec();
                move |checked| {
                    let mut starred = starred.borrow_mut();
                    match checked {
                        true => starred.insert(path.clone()),
                        false => starred.remove(&path),
                    };
                }
            });
            row.append(&check);
            Ok(TreeRow::new(&row))
        }
    });
    tree.set_sizing(
        Sizing::new()
            .width(Length::Fill)
            .height(Length::Fixed(240.0)),
    );
    tree.on_select({
        let notice = notice.clone();
        move |path| match path.is_empty() {
            true => notice.show("Selected: none"),
            false => notice.show(&format!("Selected {}", name(path))),
        }
    });

    let actions = parts::row(ui)?;
    // まだ組み立てていない行でも、選んで見えるところまで送れる。
    let far = ui.button("Select File 90-50")?;
    far.on_click({
        let tree = tree.clone();
        move || {
            tree.select(&[89, 49]);
            tree.scroll_to_item(&[89, 49]);
        }
    });
    let expand_all = ui.button("Expand all")?;
    expand_all.on_click({
        let tree = tree.clone();
        move || tree.expand_all()
    });
    let collapse_all = ui.button("Collapse all")?;
    collapse_all.on_click({
        let tree = tree.clone();
        move || tree.collapse_all()
    });
    actions.append(&far);
    actions.append(&expand_all);
    actions.append(&collapse_all);
    pane.append(&actions);
    pane.append(&tree);
    Ok(())
}
