//! naui-extras の例。上にタグとバッジを色の役割ごとに並べ、下の受信箱で件数の
//! バッジと状態のタグを動かす。
//!
//! どちらも各環境の文字の部品 (macOS は NSTextField、Linux は GtkLabel、Windows は
//! TextBlock、Web は `<span>`) に色を敷いたもので、naui の `NativeHost` の上に置かれる。

use naui::{
    Align, AsWidget, GridCell, Orientation, Padding, Result, Settings, Sizing, TextColor, Theme, Ui,
};
use naui_extras::{Badge, Tag, Tone};

fn name(tone: Tone) -> &'static str {
    match tone {
        Tone::Neutral => "Neutral",
        Tone::Accent => "Accent",
        Tone::Success => "Success",
        Tone::Warning => "Warning",
        Tone::Danger => "Danger",
        _ => "?",
    }
}

/// 色の役割ごとに、タグ・1 桁の件数・上限を超えた件数・点を 1 行に並べる。
fn tones(ui: &Ui) -> Result<naui::Grid> {
    let grid = ui.grid()?;
    grid.set_spacing(10.0, 16.0);
    for (row, tone) in Tone::ALL.iter().copied().enumerate() {
        let tag = Tag::new(ui, name(tone))?;
        let one = Badge::new(ui, 3)?;
        let many = Badge::new(ui, 120)?;
        let dot = Badge::dot(ui)?;
        dot.set_label(Some(name(tone)));
        tag.set_tone(tone);
        for badge in [&one, &many, &dot] {
            badge.set_tone(tone);
        }
        grid.attach(&tag, GridCell::new(0, row));
        grid.attach(&one, GridCell::new(1, row));
        grid.attach(&many, GridCell::new(2, row));
        grid.attach(&dot, GridCell::new(3, row));
    }
    Ok(grid)
}

/// 件数と、それに応じて変わる状態のタグ。
fn inbox(ui: &Ui) -> Result<naui::Stack> {
    let unread = Badge::new(ui, 0)?;
    unread.set_tone(Tone::Danger);
    let state = Tag::new(ui, "")?;

    let show = {
        let unread = unread.clone();
        let state = state.clone();
        move |count: u32| {
            unread.set_count(Some(count));
            unread.set_label(Some(&format!("{count} unread messages")));
            unread.set_visible(count > 0);
            let (text, tone) = match count {
                0 => ("All read", Tone::Success),
                1..=99 => ("Unread", Tone::Accent),
                _ => ("Too many", Tone::Warning),
            };
            state.set_text(text);
            state.set_tone(tone);
        }
    };
    show(3);

    let heading = ui.stack(Orientation::Horizontal)?;
    heading.set_spacing(8.0);
    heading.set_align(Align::Center);
    heading.append(&ui.label("Inbox")?);
    heading.append(&unread);
    heading.append(&state);

    let buttons = ui.stack(Orientation::Horizontal)?;
    buttons.set_spacing(8.0);
    for (title, change) in [
        ("+1", (|count| count + 1) as fn(u32) -> u32),
        ("+50", |count| count + 50),
        ("Read all", |_| 0),
    ] {
        let button = ui.button(title)?;
        button.on_click({
            let unread = unread.clone();
            let show = show.clone();
            move || show(change(unread.count().unwrap_or(0)))
        });
        buttons.append(&button);
    }

    let column = ui.stack(Orientation::Vertical)?;
    column.set_spacing(10.0);
    column.set_align(Align::Start);
    column.append(&heading);
    column.append(&buttons);
    Ok(column)
}

fn build(ui: &Ui) -> Result<()> {
    let window = ui.window("naui extras", 420.0, 400.0)?;

    let theme = ui.combo_box()?;
    theme.set_items(&["System", "Light", "Dark"]);
    theme.set_selected(0);
    theme.on_select({
        let ui = ui.clone();
        move |index| {
            let theme = [Theme::System, Theme::Light, Theme::Dark][index];
            if let Err(error) = ui.set_theme(theme) {
                eprintln!("{error}");
            }
        }
    });

    let note = ui.label("Tags and badges in each tone")?;
    note.set_color(TextColor::Secondary);

    let root = ui.stack(Orientation::Vertical)?;
    root.set_spacing(18.0);
    root.set_padding(Padding::all(20.0));
    root.set_sizing(Sizing::fill());
    root.set_align(Align::Start);
    root.append(&theme);
    root.append(&note);
    root.append(&tones(ui)?);
    root.append(&inbox(ui)?);
    window.set_child(&root);
    window.show();
    Ok(())
}

naui::entry!(Settings::new("naui extras"), build);
