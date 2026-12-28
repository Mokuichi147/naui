use std::cell::Cell;
use std::rc::Rc;

use naui::{
    Align, Breakpoint, EventResponse, GridCell, Key, Length, ListItem, Orientation, Padding, Pane,
    Result, ScrollMetrics, ScrollPolicy, Sizing, TextColor, Track, Ui,
};

use crate::parts::{self, Notice};

/// Stack、Grid、Flow、Spacer、Separator、Group、Expander、SplitView、AdaptivePanes、Scroll の配置特性と、
/// 表示・非表示、フォーカス、ツールチップ。
///
/// 並べ方の違いが目で見えるよう、マスや端にはボタンを置く。ボタンの文字が
/// そのマスの指定 (固定幅・Fill・またがり) を表す。
pub(crate) fn build(ui: &Ui, window: &naui::Window, notice: &Notice) -> Result<naui::Stack> {
    let pane = parts::pane(ui)?;

    // Horizontal は横へ順番に並べる。隠したものは Stack の中で場所を空けない
    // ので、「中央」を隠すと右が詰まる。向きはあとから変えられ、子はそのまま
    // 縦に並び直す。
    parts::section(ui, &pane, "Stack")?;
    let horizontal = ui.stack(Orientation::Horizontal)?;
    horizontal.set_spacing(8.0);
    let middle = ui.button("Middle")?;
    horizontal.append(&ui.button("Left")?);
    horizontal.append(&middle);
    horizontal.append(&ui.button("Right")?);
    pane.append(&horizontal);

    let hide = ui.button("Hide “Middle”")?;
    hide.set_tooltip(Some("set_visible on the Middle button"));
    hide.on_click({
        let middle = middle.clone();
        let hide = hide.downgrade();
        move || {
            let visible = !middle.is_visible();
            middle.set_visible(visible);
            let Some(hide) = hide.upgrade() else {
                return;
            };
            hide.set_text(if visible {
                "Hide “Middle”"
            } else {
                "Show “Middle”"
            });
        }
    });

    let turn = ui.button("Stack vertically")?;
    turn.set_tooltip(Some("set_orientation on the stack above"));
    turn.on_click({
        let horizontal = horizontal.clone();
        let turn = turn.downgrade();
        move || {
            let vertical = !horizontal.orientation().is_vertical();
            horizontal.set_orientation(if vertical {
                Orientation::Vertical
            } else {
                Orientation::Horizontal
            });
            let Some(turn) = turn.upgrade() else {
                return;
            };
            turn.set_text(if vertical {
                "Stack horizontally"
            } else {
                "Stack vertically"
            });
        }
    });
    let controls = parts::row(ui)?;
    controls.append(&hide);
    controls.append(&turn);
    pane.append(&controls);

    // しきい値を持つ Stack は、自分の幅で向きを切り替える。幅いっぱいに広げて
    // おくと、窓を狭めたときに縦へ積み直す。
    parts::group(ui, &pane, "Breakpoint")?;
    pane.append(&ui.label("Side by side from 560 wide, stacked below that.")?);
    let arranged = ui.stack(Orientation::Vertical)?;
    arranged.set_spacing(8.0);
    arranged.set_align(Align::Start);
    arranged.set_sizing(Sizing::fill_width());
    for title in ["Name", "Email", "Phone"] {
        let field = ui.text_input("")?;
        field.set_placeholder(title);
        // 幅の Fill を横に並べると、macOS では配分が決まらず 1 つが余りを取る。
        field.set_sizing(Sizing::new().width(Length::Fixed(170.0)));
        arranged.append(&field);
    }
    arranged.set_breakpoint(Some(Breakpoint::new(560.0, Orientation::Horizontal)));
    pane.append(&arranged);

    build_dynamic_children(ui, &pane)?;
    build_focus(ui, window, &pane)?;

    parts::section(ui, &pane, "Grid")?;
    let grid = ui.grid()?;
    grid.set_spacing(10.0, 8.0);
    grid.set_column_track(0, Track::Fixed(120.0));
    grid.set_column_track(1, Track::FILL);
    grid.set_sizing(Sizing::fill_width());
    for (title, cell) in [
        ("Fixed 120", GridCell::new(0, 0)),
        ("Fill", GridCell::new(1, 0)),
        ("Span 2 columns", GridCell::new(0, 1).span(2, 1)),
    ] {
        let button = ui.button(title)?;
        button.set_sizing(Sizing::fill_width());
        grid.attach(&button, cell);
    }
    pane.append(&grid);

    build_flow(ui, &pane)?;

    // 余った幅を吸収し、後ろの要素を端へ押す。
    parts::section(ui, &pane, "Spacer")?;
    let spacer_example = ui.stack(Orientation::Horizontal)?;
    spacer_example.set_sizing(Sizing::fill_width());
    spacer_example.append(&ui.button("Start")?);
    spacer_example.append(&ui.spacer()?);
    spacer_example.append(&ui.button("End")?);
    pane.append(&spacer_example);

    // 区切り線は引いた向きいっぱいに伸びる。グループは見出し付きの枠で
    // 中身を囲む (Windows は見出しの下にカードを置く)。
    parts::section(ui, &pane, "Separator and Group")?;
    let divided = ui.stack(Orientation::Horizontal)?;
    divided.set_spacing(12.0);
    divided.append(&ui.button("Cut")?);
    divided.append(&ui.button("Copy")?);
    divided.append(&ui.separator(Orientation::Vertical)?);
    divided.append(&ui.button("Undo")?);
    pane.append(&divided);
    pane.append(&ui.separator(Orientation::Horizontal)?);
    let display_body = ui.stack(Orientation::Vertical)?;
    display_body.set_spacing(8.0);
    display_body.set_align(Align::Start);
    display_body.append(&ui.checkbox("Show the status bar")?);
    display_body.append(&ui.checkbox("Wrap long lines")?);
    let display = ui.group("Display")?;
    display.set_child(&display_body);
    display.set_sizing(Sizing::fill_width());
    pane.append(&display);

    // 見出しを押すと中身を出し入れする。閉じている間は場所も空けない。
    parts::section(ui, &pane, "Expander")?;
    let details_body = ui.stack(Orientation::Vertical)?;
    details_body.set_spacing(8.0);
    // 交差軸の既定は中央ぞろえなので、チェックボックスの左端をそろえる。
    details_body.set_align(Align::Start);
    details_body.append(&ui.checkbox("Back up")?);
    details_body.append(&ui.checkbox("Format on save")?);
    let details = ui.expander("Advanced")?;
    details.set_child(&details_body);
    details.set_sizing(Sizing::fill_width());
    details.on_toggle({
        let notice = notice.clone();
        move |expanded| {
            notice.show(if expanded {
                "Expander: expanded"
            } else {
                "Expander: collapsed"
            });
        }
    });
    pane.append(&details);

    // 見出しの文字だけに役割の色を付ける。三角と中身の色は変わらない。
    let danger = ui.expander("Danger zone")?;
    danger.set_color(TextColor::Danger);
    danger.set_child(&ui.label("Only the heading takes the color.")?);
    danger.set_sizing(Sizing::fill_width());
    pane.append(&danger);

    // 仕切りをドラッグすると区画の大きさが変わる。余った幅は右側が受け取る。
    // 仕切りを左へ動かすと、本文は区画の幅で折り返す。
    parts::section(ui, &pane, "SplitView")?;
    let mailboxes = ui.stack(Orientation::Vertical)?;
    mailboxes.set_spacing(6.0);
    mailboxes.set_padding(Padding::all(10.0));
    mailboxes.set_align(Align::Start);
    for name in ["Inbox", "Sent", "Drafts"] {
        mailboxes.append(&ui.button(name)?);
    }
    let body = ui.stack(Orientation::Vertical)?;
    body.set_spacing(6.0);
    body.set_padding(Padding::all(10.0));
    body.set_align(Align::Start);
    let subject = ui.label("Weekly sync")?;
    subject.set_style(naui::TextStyle::Heading);
    body.append(&subject);
    // 区画は狭くなるので、本文は折り返す (Label の既定は 1 行)。
    // 折り返す幅は親が決めるため、幅も与えておく。
    let message = ui.label(
        "The weekly sync moves to Tuesday at 10:00. I will put the slides in the shared folder the day before.",
    )?;
    message.set_wrap(true);
    message.set_sizing(Sizing::fill_width());
    body.append(&message);
    let split = ui.split_view(Orientation::Horizontal)?;
    split.set_start(&mailboxes);
    split.set_end(&body);
    split.set_min_sizes(120.0, 140.0);
    split.on_resize({
        let notice = notice.clone();
        move |position| notice.show(&format!("SplitView: divider at {position:.0} px"))
    });
    // Scroll と同じく中身の高さでは決まらないので、大きさを指定する。
    split.set_sizing(
        Sizing::new()
            .width(Length::Fill)
            .height(Length::Fixed(160.0)),
    );
    pane.append(&split);

    build_adaptive_panes(ui, &pane, notice)?;
    build_scroll(ui, &pane)?;
    Ok(pane)
}

/// 子を横に並べ、幅が尽きたら次の行へ折り返す。窓を狭めると行が増える。
///
/// 末尾の欄は幅の Fill なので、その行の残りを受け取る。揃えは Fill の子の
/// いない行だけに効く。
fn build_flow(ui: &Ui, pane: &naui::Stack) -> Result<()> {
    parts::section(ui, pane, "Flow")?;
    let tags = ui.flow()?;
    tags.set_spacing(8.0, 8.0);
    tags.set_sizing(Sizing::fill_width());
    let names = [
        "Rust",
        "AppKit",
        "GTK4",
        "libadwaita",
        "WinUI 3",
        "Web",
        "Accessibility",
        "Layout",
        "Dark mode",
        "Right to left",
    ];
    for name in names {
        tags.append(&ui.button(name)?);
    }
    let note = ui.text_input("")?;
    note.set_placeholder("Fills the rest of its line");
    note.set_sizing(Sizing::new().width(Length::Fill).min_width(160.0));
    tags.append(&note);

    let controls = parts::row(ui)?;
    let add = ui.button("Add tag")?;
    let count = Rc::new(Cell::new(0));
    add.on_click({
        let ui = ui.clone();
        let tags = tags.clone();
        let count = count.clone();
        move || {
            count.set(count.get() + 1);
            let Ok(tag) = ui.button(&format!("Tag {}", count.get())) else {
                return;
            };
            // 入力欄の手前へ足す。
            tags.insert(tags.len().saturating_sub(1), &tag);
        }
    });
    let remove = ui.button("Remove tag")?;
    remove.on_click({
        let tags = tags.clone();
        move || {
            if tags.len() > 1 {
                tags.remove(tags.len() - 2);
            }
        }
    });
    let align = ui.button("Align: Start")?;
    align.set_tooltip(Some("set_align on the flow above"));
    align.on_click({
        let tags = tags.clone();
        let align = align.downgrade();
        let current = Cell::new(0);
        move || {
            let next = (current.get() + 1) % 3;
            current.set(next);
            let (value, title) = [
                (Align::Start, "Align: Start"),
                (Align::Center, "Align: Center"),
                (Align::End, "Align: End"),
            ][next];
            tags.set_align(value);
            if let Some(align) = align.upgrade() {
                align.set_text(title);
            }
        }
    });
    controls.append(&add);
    controls.append(&remove);
    controls.append(&align);
    pane.append(&controls);
    pane.append(&tags);
    Ok(())
}

/// 一覧と詳細。窓を狭めると 1 区画になり、一覧で選ぶと詳細へ移り、戻るボタンで
/// 一覧へ戻る。
fn build_adaptive_panes(ui: &Ui, pane: &naui::Stack, notice: &Notice) -> Result<()> {
    const MESSAGES: [(&str, &str); 3] = [
        ("Weekly sync", "The weekly sync moves to Tuesday at 10:00."),
        ("Release notes", "The release notes are ready for review."),
        ("Lunch", "Shall we try the new place on Friday?"),
    ];
    parts::section(ui, pane, "AdaptivePanes")?;
    pane.append(&ui.label(
        "Side by side from 560 wide, one at a time below that. Choose a message to open it.",
    )?);
    let messages = ui.list()?;
    let items: Vec<ListItem> = MESSAGES
        .iter()
        .map(|(subject, _)| ListItem::new(*subject))
        .collect();
    messages.set_items(&items);
    messages.set_sizing(Sizing::fill());

    let detail = ui.stack(Orientation::Vertical)?;
    detail.set_spacing(6.0);
    detail.set_padding(Padding::all(10.0));
    detail.set_align(Align::Start);
    let subject = ui.label("No message selected")?;
    subject.set_style(naui::TextStyle::Heading);
    let body = ui.label("")?;
    body.set_wrap(true);
    body.set_sizing(Sizing::fill_width());
    detail.append(&subject);
    detail.append(&body);

    let panes = ui.adaptive_panes()?;
    panes.set_list(&messages);
    panes.set_detail(&detail);
    panes.set_list_width(180.0);
    panes.set_breakpoint(560.0);
    messages.on_select({
        let panes = panes.downgrade();
        move |selected: &[usize]| {
            let (Some(&index), Some(panes)) = (selected.first(), panes.upgrade()) else {
                return;
            };
            let (title, text) = MESSAGES[index];
            subject.set_text(title);
            body.set_text(text);
            // 並んでいるときは何も変わらず、1 区画のときは詳細へ移る。
            panes.show(Pane::Detail);
        }
    });
    panes.on_back({
        let messages = messages.downgrade();
        let notice = notice.clone();
        move || {
            // 選んだままだと、同じ項目を選び直しても通知が来ない。
            if let Some(messages) = messages.upgrade() {
                messages.clear_selection();
            }
            notice.show("AdaptivePanes: back to the list");
        }
    });
    // SplitView と同じく中身の高さでは決まらないので、大きさを指定する。
    panes.set_sizing(
        Sizing::new()
            .width(Length::Fill)
            .height(Length::Fixed(180.0)),
    );
    pane.append(&panes);
    Ok(())
}

/// 高さを固定し、はみ出した内容だけをスクロールする。
///
/// 行を足すと、末尾の近くを見ていたときだけ末尾へ追従する。位置は操作の行の
/// 右端に出す。
fn build_scroll(ui: &Ui, pane: &naui::Stack) -> Result<()> {
    parts::section(ui, pane, "Scroll")?;
    let content = ui.stack(Orientation::Vertical)?;
    content.set_spacing(5.0);
    content.set_padding(Padding::all(8.0));
    content.set_align(Align::Start);
    for index in 1..=20 {
        content.append(&ui.label(&format!("Line {index}"))?);
    }
    let scroll = ui.scroll()?;
    scroll.set_policy(ScrollPolicy::Never, ScrollPolicy::Auto);
    scroll.set_child(&content);
    scroll.set_sizing(
        Sizing::new()
            .width(Length::Fill)
            .height(Length::Fixed(220.0)),
    );

    let position = parts::readout(ui, "0 px")?;
    scroll.on_scroll({
        let position = position.clone();
        move |m: ScrollMetrics| position.set_text(&format!("{:.0} / {:.0} px", m.y, m.max_y()))
    });

    let controls = parts::row(ui)?;
    let append = ui.button("Add line")?;
    let count = Rc::new(Cell::new(20));
    append.on_click({
        let ui = ui.clone();
        let content = content.clone();
        let scroll = scroll.clone();
        move || {
            // 追従するかどうかは、足す前の位置で決める。
            let following = scroll.metrics().distance_to_end() < 40.0;
            count.set(count.get() + 1);
            let Ok(label) = ui.label(&format!("Line {}", count.get())) else {
                return;
            };
            content.append(&label);
            if following {
                scroll.scroll_to_end();
            }
        }
    });
    let top = ui.button("Top")?;
    top.on_click({
        let scroll = scroll.clone();
        move || scroll.scroll_to(0.0, 0.0)
    });
    let end = ui.button("End")?;
    end.on_click({
        let scroll = scroll.clone();
        move || scroll.scroll_to_end()
    });
    controls.append(&append);
    controls.append(&top);
    controls.append(&end);
    controls.append(&position);
    pane.append(&controls);
    pane.append(&scroll);
    Ok(())
}

/// フォーカスとツールチップ。ボタンにポインターを重ねると説明が出る。
///
/// 下の 3 つの欄は、Enter で次へ、Shift + Enter で前へ移る (Tab と同じ順)。
fn build_focus(ui: &Ui, window: &naui::Window, pane: &naui::Stack) -> Result<()> {
    parts::section(ui, pane, "Focus")?;
    let actions = parts::row(ui)?;
    let field = ui.text_input("")?;
    field.set_placeholder("Text field");
    field.set_sizing(Sizing::new().width(Length::Fixed(200.0)));
    let focus = ui.button("Focus the field →")?;
    focus.set_tooltip(Some("request_focus on the field to the right"));
    focus.on_click({
        let field = field.clone();
        move || {
            field.request_focus();
        }
    });
    actions.append(&focus);
    actions.append(&field);
    pane.append(&actions);

    let fields = parts::row(ui)?;
    for hint in [
        "Enter: next field",
        "Shift+Enter: previous",
        "Same order as Tab",
    ] {
        let field = ui.text_input("")?;
        field.set_placeholder(hint);
        field.set_sizing(Sizing::new().width(Length::Fixed(180.0)));
        field.on_submit({
            let window = window.downgrade();
            move |_| {
                if let Some(window) = window.upgrade() {
                    window.focus_next();
                }
            }
        });
        field.on_key_down({
            let window = window.downgrade();
            move |event| {
                if event.key != Key::Enter || !event.modifiers.shift {
                    return EventResponse::Continue;
                }
                if let Some(window) = window.upgrade() {
                    window.focus_previous();
                }
                EventResponse::Handled
            }
        });
        fields.append(&field);
    }
    pane.append(&fields);
    Ok(())
}

/// `Stack` の子を後から足したり外したりする例。
///
/// コールバックの中で Ui を clone して子を作り、insert / remove / clear で
/// 並びを変える。
fn build_dynamic_children(ui: &Ui, pane: &naui::Stack) -> Result<()> {
    parts::section(ui, pane, "Adding and removing children")?;
    let items = ui.stack(Orientation::Vertical)?;
    items.set_spacing(4.0);
    items.set_align(Align::Start);
    let count = Rc::new(Cell::new(0));

    let actions = parts::row(ui)?;

    let add = ui.button("Append")?;
    add.on_click({
        // コールバックへ持ち込むのは clone した Ui。中身は同じ。
        let ui = ui.clone();
        let items = items.clone();
        let count = count.clone();
        move || {
            count.set(count.get() + 1);
            let Ok(label) = ui.label(&format!("Item {}", count.get())) else {
                return;
            };
            items.append(&label);
        }
    });
    actions.append(&add);

    let insert = ui.button("Insert at top")?;
    insert.on_click({
        let ui = ui.clone();
        let items = items.clone();
        let count = count.clone();
        move || {
            count.set(count.get() + 1);
            let Ok(label) = ui.label(&format!("Item {} (top)", count.get())) else {
                return;
            };
            items.insert(0, &label);
        }
    });
    actions.append(&insert);

    let remove = ui.button("Remove first")?;
    remove.on_click({
        let items = items.clone();
        move || items.remove(0)
    });
    actions.append(&remove);

    let clear = ui.button("Clear")?;
    clear.on_click({
        let items = items.clone();
        move || items.clear()
    });
    actions.append(&clear);

    pane.append(&actions);
    pane.append(&items);
    Ok(())
}
