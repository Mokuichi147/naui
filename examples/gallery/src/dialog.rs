use naui::{
    Align, DesktopNotification, DialogButtons, DialogResponse, Orientation, PopoverPosition,
    Result, ToastPosition, ToastPriority, Ui,
};

use crate::parts::{self, Notice};

/// Dialog の既定ボタンと3つの応答、任意の子ウィジェット。Sheet・Popover・Toast の出し方
/// (Toast は待ち行列・複数の操作・優先度・位置)。OS が窓の外に出すデスクトップ通知。
pub(crate) fn build(ui: &Ui, notice: &Notice) -> Result<naui::Stack> {
    let pane = parts::pane(ui)?;

    // 見出し、本文、任意の子ウィジェット、最大 3 種類の応答ボタンを持てる。
    parts::section(ui, &pane, "Dialog")?;
    let dialogs = parts::row(ui)?;

    // ボタンを指定しないと、閉じるための OK ボタンが自動で付く。
    let simple = ui.dialog("Simple dialog")?;
    simple.set_message("This dialog has no buttons of its own, so OK is added.");
    simple.on_response({
        let notice = notice.clone();
        move |_| notice.show("Dialog: OK")
    });
    let open_simple = ui.button("Simple…")?;
    open_simple.on_click({
        let simple = simple.clone();
        move || simple.open()
    });
    dialogs.append(&open_simple);

    // ボタンの並びは各 OS の標準に従う。押したボタンは役割で通知される。
    let option = ui.checkbox("Don't ask again")?;
    let roles = ui.dialog("Save changes?")?;
    roles.set_message("Your changes will be lost if you don't save them.");
    roles.set_child(&option);
    roles.set_buttons(
        DialogButtons::new()
            .primary("Save")
            .secondary("Don't Save")
            .cancel("Cancel"),
    );
    roles.on_response({
        let notice = notice.clone();
        let option = option.clone();
        move |response| {
            let name = match response {
                DialogResponse::Primary => "Primary",
                DialogResponse::Secondary => "Secondary",
                DialogResponse::Cancel => "Cancel",
            };
            notice.show(&format!(
                "Dialog: {name}, checkbox {}",
                if option.is_checked() { "on" } else { "off" }
            ));
        }
    });
    let open_roles = ui.button("Three buttons…")?;
    open_roles.on_click({
        let roles = roles.clone();
        move || roles.open()
    });
    dialogs.append(&open_roles);
    pane.append(&dialogs);

    // 任意の中身を持つダイアログ。ボタンは役割で渡し、置き場所は OS に従う
    // (macOS はシートの右下、Linux は見出しの帯、Windows は ContentDialog の下端)。
    parts::section(ui, &pane, "Sheet")?;
    let sheet = ui.sheet("New folder")?;
    let form = ui.stack(Orientation::Vertical)?;
    form.set_spacing(8.0);
    form.set_align(Align::Start);
    form.append(&ui.label("Name")?);
    let name = ui.text_input("")?;
    form.append(&name);
    let open_after = ui.checkbox("Open after creating")?;
    form.append(&open_after);
    sheet.set_child(&form);
    sheet.set_buttons(DialogButtons::new().primary("Create").cancel("Cancel"));
    // 名前が空の間は作成できない。Enter でも押せない。
    sheet.set_button_enabled(DialogResponse::Primary, false);
    name.on_change({
        let sheet = sheet.clone();
        move |text| sheet.set_button_enabled(DialogResponse::Primary, !text.trim().is_empty())
    });
    sheet.on_response({
        let notice = notice.clone();
        let name = name.clone();
        let open_after = open_after.clone();
        move |response| match response {
            DialogResponse::Primary => notice.show(&format!(
                "Sheet: create “{}”{}",
                name.text().trim(),
                if open_after.is_checked() {
                    " and open it"
                } else {
                    ""
                }
            )),
            _ => notice.show("Sheet: Cancel"),
        }
    });
    let open_sheet = ui.button("New folder…")?;
    open_sheet.on_click({
        let sheet = sheet.clone();
        let name = name.clone();
        move || {
            name.set_text("");
            sheet.set_button_enabled(DialogResponse::Primary, false);
            sheet.open();
        }
    });
    pane.append(&open_sheet);

    // ボタンの横に出る小さな画面。外側を押すか Esc で閉じ、出す側に場所が
    // 無ければ反対側へ回る (どれも OS の部品が自分で行う)。
    parts::section(ui, &pane, "Popover")?;
    let popover = ui.popover()?;
    let content = ui.stack(Orientation::Vertical)?;
    content.set_spacing(8.0);
    content.append(&ui.checkbox("Wrap lines")?);
    content.append(&ui.toggle("Show line numbers")?);
    let done = ui.button("Done")?;
    content.append(&done);
    popover.set_child(&content);
    // 利用者が閉じたときだけ届く。close() はアプリ自身の操作なので呼ばれない。
    popover.on_close({
        let notice = notice.clone();
        move || notice.show("Popover closed by the user (on_close)")
    });
    done.on_click({
        let popover = popover.clone();
        let notice = notice.clone();
        move || {
            popover.close();
            notice.show("Popover: Done");
        }
    });
    let open_popover = ui.button("Settings…")?;
    open_popover.on_click({
        // 自分の通知の中から自分を指すので、弱い参照で持つ。
        let button = open_popover.downgrade();
        let popover = popover.clone();
        move || {
            if let Some(button) = button.upgrade() {
                popover.open(&button);
            }
        }
    });
    let sides = [
        ("Bottom", PopoverPosition::Bottom),
        ("Top", PopoverPosition::Top),
        ("Left", PopoverPosition::Left),
        ("Right", PopoverPosition::Right),
    ];
    let (side_row, side) = parts::choice(ui, "Side", &sides.map(|(name, _)| name))?;
    side.on_select(move |index| popover.set_position(sides[index].1));
    pane.append(&open_popover);
    pane.append(&side_row);

    // 画面の端に出て自分で消える通知。同時に出るのは 1 つで、後から出したものは
    // 前のものが消えるまで並んで待つ。
    parts::section(ui, &pane, "Toast")?;
    let toasts = parts::row(ui)?;

    // ギャラリーの操作結果の知らせもトーストなので、ここで出すものと同じ列に並ぶ。

    // 何秒かで自分から消えるトースト。
    let saved = ui.toast("Saved")?;
    saved.set_timeout(3.0);
    saved.on_dismiss({
        let notice = notice.clone();
        move || notice.show("“Saved” timed out (on_dismiss)")
    });
    let show_saved = ui.button("3 seconds")?;
    show_saved.on_click({
        let saved = saved.clone();
        move || saved.show()
    });
    toasts.append(&show_saved);

    // 操作ボタン付き。押したボタンの番号が届き、そのまま消える。
    let deleted = ui.toast("Deleted")?;
    deleted.set_actions(&["Undo", "Show"]);
    deleted.on_action({
        let notice = notice.clone();
        move |index| match index {
            0 => notice.show("Undone (on_action 0)"),
            _ => notice.show("Shown (on_action 1)"),
        }
    });
    let show_deleted = ui.button("With actions")?;
    show_deleted.on_click({
        let deleted = deleted.clone();
        move || deleted.show()
    });
    toasts.append(&show_deleted);

    // 優先度 High は並ばずにすぐ出て、出ていたものを列の先頭へ戻す。
    let urgent = ui.toast("Connection lost")?;
    urgent.set_priority(ToastPriority::High);
    let show_urgent = ui.button("High priority")?;
    show_urgent.on_click({
        let urgent = urgent.clone();
        move || urgent.show()
    });
    toasts.append(&show_urgent);

    // 時間 0 は「自分では消えない」。アプリ側で消す。
    // dismiss() はアプリ自身の操作なので on_dismiss を呼ばない。
    let sticky = ui.toast("Stays until dismissed")?;
    sticky.set_timeout(0.0);
    let show_sticky = ui.button("Sticky")?;
    show_sticky.on_click({
        let sticky = sticky.clone();
        move || sticky.show()
    });
    let hide_sticky = ui.button("Dismiss sticky")?;
    hide_sticky.on_click({
        let sticky = sticky.clone();
        move || sticky.dismiss()
    });
    toasts.append(&show_sticky);
    toasts.append(&hide_sticky);
    pane.append(&toasts);

    // 出る場所。次に出たときから効く (Linux は下中央のまま)。
    let positions = [
        ("Top start", ToastPosition::TopStart),
        ("Top center", ToastPosition::TopCenter),
        ("Top end", ToastPosition::TopEnd),
        ("Bottom start", ToastPosition::BottomStart),
        ("Bottom center", ToastPosition::BottomCenter),
        ("Bottom end", ToastPosition::BottomEnd),
    ];
    let (position_row, position) = parts::choice(ui, "Position", &positions.map(|(name, _)| name))?;
    position.set_selected(4);
    position.on_select({
        let all = [
            saved.clone(),
            deleted.clone(),
            urgent.clone(),
            sticky.clone(),
        ];
        move |index| {
            for toast in &all {
                toast.set_position(positions[index].1);
            }
        }
    });
    pane.append(&position_row);

    // OS の通知センターに出る通知。Toast と違って窓の外に出て、OS の一覧に残る。
    // macOS は .app から、GNOME は .desktop を入れたときだけ出る。
    parts::section(ui, &pane, "Desktop notification")?;
    let desktop = parts::row(ui)?;
    let notifications = ui.desktop_notifications();
    notifications.on_activate({
        let notice = notice.clone();
        move |id| notice.show(&format!("Desktop notification clicked: {id}"))
    });
    let report = {
        let notice = notice.clone();
        move |what: &'static str| {
            let notice = notice.clone();
            move |result: Result<()>| {
                if let Err(error) = result {
                    notice.show(&format!("{what}: {error}"));
                }
            }
        }
    };

    // macOS と Web は最初の 1 回だけ尋ねる。Web は利用者の操作の中でしか尋ねない。
    let ask = ui.button("Ask permission")?;
    ask.on_click({
        let notifications = notifications.clone();
        let notice = notice.clone();
        move || {
            let notice = notice.clone();
            notifications.request_permission(move |result| match result {
                Ok(permission) => notice.show(&format!("Permission: {permission:?}")),
                Err(error) => notice.show(&error.to_string()),
            })
        }
    });
    desktop.append(&ask);

    // 同じ識別子で送り直すと、出ているものが差し替わる。
    let count = std::rc::Rc::new(std::cell::Cell::new(0));
    let send = ui.button("Send")?;
    send.on_click({
        let notifications = notifications.clone();
        let report = report.clone();
        let count = count.clone();
        move || {
            count.set(count.get() + 1);
            let notification = DesktopNotification::new("gallery", "naui UI gallery")
                .with_body(&format!("Sent {} time(s) from the gallery", count.get()));
            notifications.send(&notification, report("Send"));
        }
    });
    desktop.append(&send);

    // 窓を後ろへ回してから届くように、少し待ってから送る。
    let later = ui.button("Send in 5 s")?;
    later.on_click({
        let notifications = notifications.clone();
        let report = report.clone();
        let tasks = ui.tasks();
        move || {
            let notifications = notifications.clone();
            let report = report.clone();
            // 捨てても止まらない。
            let _ = tasks.after(std::time::Duration::from_secs(5), move || {
                let notification = DesktopNotification::new("gallery-later", "Five seconds later")
                    .with_body("Click to come back to the gallery");
                notifications.send(&notification, report("Send in 5 s"));
            });
        }
    });
    desktop.append(&later);

    let withdraw = ui.button("Withdraw")?;
    withdraw.on_click({
        let notifications = notifications.clone();
        move || {
            notifications.withdraw("gallery");
            notifications.withdraw("gallery-later");
        }
    });
    desktop.append(&withdraw);
    pane.append(&desktop);
    Ok(pane)
}
