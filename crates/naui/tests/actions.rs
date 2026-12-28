//! The testing actions (typing, answering dialogs, a toast's buttons, the close
//! button, pointer events, choosing and dropping files, a calendar's day, pressing
//! shortcuts, switching away from a window), run with `naui::testing` on every platform's real event loop.
//!
//! ```sh
//! cargo test -p naui --test actions                                   # macOS, Linux, Windows
//! cargo test -p naui --test actions --target wasm32-unknown-unknown   # the Web, in a browser
//! ```
//!
//! Each backend's own integration tests check the native side in more detail. These
//! check what an app's tests rely on, the same way on every platform. Windows
//! needs this event loop: its integration tests run before the window is on screen,
//! where a `TextBox` raises no `TextChanged` and a `ContentDialog` cannot be shown.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use naui::{
    testing, CloseResponse, DateTime, DesktopNotification, DialogButtons, DialogResponse, DragData,
    EventResponse, FileEntry, Key, KeyEvent, ListItem, MenuItem, MenuSpec, Modifiers,
    NotificationPermission, Orientation, Point, PointerButton, PointerEvent, PointerPhase, Result,
    Shortcut, TextInput, TreeItem, TreeMove, TreePosition, Ui, Window,
};

naui::test_cases!(
    typing_notifies_like_the_user,
    typing_and_enter_do_nothing_while_disabled,
    respond_answers_a_dialog_opened_by_a_click,
    respond_answers_a_sheet,
    click_action_clicks_a_toast_button,
    request_close_asks_before_closing,
    canvas_receives_the_pointer_events_sent,
    choose_picks_files_without_the_dialog,
    pick_selects_a_calendar_day_like_a_click,
    drop_files_goes_where_a_real_drop_would,
    rows_carry_data_to_other_widgets,
    tree_items_are_dragged_like_the_user,
    open_url_is_recorded_instead_of_opened,
    desktop_notifications_are_kept_instead_of_sent,
    shortcuts_go_from_the_focus_outward,
    focus_moves_to_the_next_and_previous_field,
    focus_moves_on_from_inside_a_fields_own_enter,
    focus_stays_inside_an_open_sheet,
    focus_stays_inside_an_open_popover,
    a_page_goes_over_the_root_and_back,
    switching_away_from_a_window_is_reported,
    a_window_may_close_when_it_becomes_active,
    a_sheet_leaves_its_window_active,
);

/// Records every value a notification passes.
fn recorder<T: 'static>() -> (Rc<RefCell<Vec<T>>>, impl FnMut(T) + 'static) {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = {
        let seen = seen.clone();
        move |value: T| seen.borrow_mut().push(value)
    };
    (seen, sink)
}

/// Records every string a text notification passes.
fn text_recorder() -> (Rc<RefCell<Vec<String>>>, impl FnMut(&str) + 'static) {
    let (seen, mut sink) = recorder::<String>();
    (seen, move |text: &str| sink(text.to_string()))
}

/// Whether the last string recorded is `text`.
fn last_is(seen: &Rc<RefCell<Vec<String>>>, text: &str) -> bool {
    seen.borrow().last().map(String::as_str) == Some(text)
}

/// A shown window. On Windows, UI Automation reaches a field only once its window
/// is drawn.
fn shown_window(ui: &Ui, title: &str) -> Result<Window> {
    let window = ui.window(title, 480.0, 520.0)?;
    window.show();
    Ok(window)
}

/// `enter_text` replaces the text so that `on_change` is called with it, and
/// `submit` / `search` call `on_submit` / `on_search`, on every text field.
async fn typing_notifies_like_the_user(ui: Ui) -> Result<()> {
    let window = ui.window("typing", 480.0, 520.0)?;
    let column = ui.stack(Orientation::Vertical)?;
    let field = ui.text_input("before")?;
    let password = ui.password_input()?;
    let search = ui.search_input()?;
    let area = ui.text_area("first line")?;
    let number = ui.number_input(1.0)?;
    let combo = ui.editable_combo_box()?;
    combo.set_items(&["Apple", "Banana"]);
    column.append(&field);
    column.append(&password);
    column.append(&search);
    column.append(&area);
    column.append(&number);
    column.append(&combo);
    window.set_child(&column);
    window.show();
    // Windows の `NumberBox` と `ComboBox` は、テンプレートが当たってから入力欄を探す。
    testing::settle(&ui).await;

    let (changes, sink) = text_recorder();
    field.on_change(sink);
    let (submits, sink) = text_recorder();
    field.on_submit(sink);
    field.enter_text("Ada");
    assert_eq!(field.text(), "Ada");
    testing::wait_until(&ui, || last_is(&changes, "Ada")).await?;
    field.submit();
    assert_eq!(*submits.borrow(), ["Ada"]);
    // 続けて打っても、打つたびに 1 度だけ呼ぶ (Windows では、あとから来る
    // `TextChanged` で二重に呼ばない)。
    field.enter_text("Grace");
    field.enter_text("Hopper");
    testing::settle(&ui).await;
    assert_eq!(*changes.borrow(), ["Ada", "Grace", "Hopper"]);

    let (changes, sink) = text_recorder();
    password.on_change(sink);
    let (submits, sink) = text_recorder();
    password.on_submit(sink);
    password.enter_text("secret");
    testing::wait_until(&ui, || last_is(&changes, "secret")).await?;
    password.submit();
    assert_eq!(password.text(), "secret");
    assert_eq!(*submits.borrow(), ["secret"]);

    let (changes, sink) = text_recorder();
    search.on_change(sink);
    let (searches, sink) = text_recorder();
    search.on_search(sink);
    search.enter_text("naui");
    testing::wait_until(&ui, || last_is(&changes, "naui")).await?;
    search.search();
    testing::wait_until(&ui, || last_is(&searches, "naui")).await?;

    let (changes, sink) = text_recorder();
    area.on_change(sink);
    area.enter_text("one\ntwo");
    testing::wait_until(&ui, || last_is(&changes, "one\ntwo")).await?;
    assert_eq!(area.text(), "one\ntwo");

    number.set_range(Some(0.0), Some(10.0));
    let (values, sink) = recorder::<f64>();
    number.on_change(sink);
    let (submits, sink) = recorder::<f64>();
    number.on_submit(sink);
    number.enter_text("4");
    testing::wait_until(&ui, || values.borrow().last() == Some(&4.0)).await?;
    assert_eq!(number.value(), 4.0);
    number.submit();
    assert_eq!(*submits.borrow(), [4.0]);

    let (changes, sink) = text_recorder();
    combo.on_change(sink);
    combo.enter_text("Ap");
    testing::wait_until(&ui, || last_is(&changes, "Ap")).await?;
    assert_eq!(
        combo.text(),
        "Ap",
        "nothing is completed from the suggestions"
    );
    combo.enter_text("Banana");
    testing::wait_until(&ui, || last_is(&changes, "Banana")).await?;
    assert_eq!(combo.selected(), Some(1));

    window.close();
    Ok(())
}

/// A user cannot type into or confirm a disabled or read-only field, and neither
/// can `enter_text` and `submit`.
async fn typing_and_enter_do_nothing_while_disabled(ui: Ui) -> Result<()> {
    let window = shown_window(&ui, "disabled")?;
    let column = ui.stack(Orientation::Vertical)?;
    let field = ui.text_input("kept")?;
    let area = ui.text_area("kept")?;
    let number = ui.number_input(3.0)?;
    column.append(&field);
    column.append(&area);
    column.append(&number);
    window.set_child(&column);
    testing::settle(&ui).await;

    let (changes, sink) = text_recorder();
    field.on_change(sink);
    let (submits, sink) = text_recorder();
    field.on_submit(sink);
    field.set_read_only(true);
    field.enter_text("typed");
    field.submit();
    field.set_read_only(false);
    field.set_enabled(false);
    field.enter_text("typed");
    field.submit();

    let (area_changes, sink) = text_recorder();
    area.on_change(sink);
    area.set_read_only(true);
    area.enter_text("typed");
    area.set_read_only(false);
    area.set_enabled(false);
    area.enter_text("typed");

    let (values, sink) = recorder::<f64>();
    number.on_change(sink);
    let (number_submits, sink) = recorder::<f64>();
    number.on_submit(sink);
    number.set_enabled(false);
    number.enter_text("7");
    number.submit();

    // 届くとしても後からなので、間を置いてから何も起きていないことを見る。
    testing::settle(&ui).await;
    assert_eq!(field.text(), "kept");
    assert!(changes.borrow().is_empty() && submits.borrow().is_empty());
    assert_eq!(area.text(), "kept");
    assert!(area_changes.borrow().is_empty());
    assert_eq!(number.value(), 3.0);
    assert!(values.borrow().is_empty() && number_submits.borrow().is_empty());
    window.close();
    Ok(())
}

/// The answer is given before the click that opens the dialog: on macOS that click
/// returns only once the dialog has been answered, and elsewhere the answer comes a
/// moment after it opens.
async fn respond_answers_a_dialog_opened_by_a_click(ui: Ui) -> Result<()> {
    let window = shown_window(&ui, "dialog")?;
    let opener = ui.button("Delete…")?;
    window.set_child(&opener);
    let dialog = ui.dialog("Delete it?")?;
    dialog.set_buttons(
        DialogButtons::new()
            .primary("Delete")
            .secondary("Later")
            .cancel("Keep"),
    );
    let (responses, sink) = recorder::<DialogResponse>();
    dialog.on_response(sink);
    opener.on_click({
        let dialog = dialog.clone();
        move || dialog.open()
    });

    for (round, response) in [
        DialogResponse::Primary,
        DialogResponse::Secondary,
        DialogResponse::Cancel,
    ]
    .into_iter()
    .enumerate()
    {
        dialog.respond(response);
        opener.click();
        testing::wait_until(&ui, || responses.borrow().len() == round + 1).await?;
        assert_eq!(responses.borrow()[round], response);
        assert!(!dialog.is_open());
        // 閉じ終えるまで間を置いてから、次の回で開き直す。
        testing::settle(&ui).await;
    }
    window.close();
    Ok(())
}

/// A sheet is answered the same way, and a disabled or missing button cannot be
/// clicked, so the sheet stays open.
async fn respond_answers_a_sheet(ui: Ui) -> Result<()> {
    let window = shown_window(&ui, "sheet")?;
    window.set_child(&ui.label("body")?);
    let sheet = ui.sheet("New folder")?;
    sheet.set_child(&ui.text_input("")?);
    sheet.set_buttons(DialogButtons::new().primary("Create").cancel("Cancel"));
    let (responses, sink) = recorder::<DialogResponse>();
    sheet.on_response(sink);

    sheet.respond(DialogResponse::Primary);
    sheet.open();
    testing::wait_until(&ui, || !responses.borrow().is_empty()).await?;
    assert_eq!(*responses.borrow(), [DialogResponse::Primary]);
    assert!(!sheet.is_open());
    testing::settle(&ui).await;

    sheet.set_button_enabled(DialogResponse::Primary, false);
    sheet.open();
    testing::settle(&ui).await;
    sheet.respond(DialogResponse::Primary);
    sheet.respond(DialogResponse::Secondary);
    testing::settle(&ui).await;
    assert!(
        sheet.is_open(),
        "a disabled or missing button cannot be clicked"
    );
    sheet.respond(DialogResponse::Cancel);
    testing::wait_until(&ui, || !sheet.is_open()).await?;
    assert_eq!(
        *responses.borrow(),
        [DialogResponse::Primary, DialogResponse::Cancel]
    );
    window.close();
    Ok(())
}

/// `click_action` clicks a toast's button only while it is on screen, so
/// `on_action` and then `on_dismiss` are called.
async fn click_action_clicks_a_toast_button(ui: Ui) -> Result<()> {
    let window = shown_window(&ui, "toast")?;
    window.set_child(&ui.label("body")?);
    let toast = ui.toast("Deleted")?;
    toast.set_actions(&["Undo", "Open"]);
    toast.set_timeout(0.0);
    let (seen, mut sink) = recorder::<String>();
    let seen_dismiss = seen.clone();
    toast.on_action(move |index| sink(format!("action {index}")));
    toast.on_dismiss(move || seen_dismiss.borrow_mut().push("dismiss".to_string()));

    toast.click_action(0);
    testing::settle(&ui).await;
    assert!(
        seen.borrow().is_empty(),
        "a toast not on screen has no buttons to click"
    );

    toast.show();
    testing::wait_until(&ui, || toast.is_visible()).await?;
    toast.click_action(2);
    testing::settle(&ui).await;
    assert!(seen.borrow().is_empty(), "there is no third button");
    assert!(toast.is_visible());

    toast.click_action(1);
    testing::wait_until(&ui, || seen.borrow().len() == 2).await?;
    assert_eq!(*seen.borrow(), ["action 1", "dismiss"]);
    testing::wait_until(&ui, || !toast.is_visible()).await?;
    window.close();
    Ok(())
}

/// `request_close` asks `on_close_request` first, as the close button does. The Web
/// has no close button for a window inside the page, so nothing happens there.
async fn request_close_asks_before_closing(ui: Ui) -> Result<()> {
    let window = shown_window(&ui, "close")?;
    window.set_child(&ui.label("unsaved changes")?);
    let answers = Rc::new(RefCell::new(vec![
        CloseResponse::KeepOpen,
        CloseResponse::Close,
    ]));
    let asked = Rc::new(Cell::new(0));
    window.on_close_request({
        let answers = answers.clone();
        let asked = asked.clone();
        move || {
            asked.set(asked.get() + 1);
            answers.borrow_mut().remove(0)
        }
    });

    window.request_close();
    testing::settle(&ui).await;
    if cfg!(target_arch = "wasm32") {
        assert_eq!(
            asked.get(),
            0,
            "on_close_request is never called on the Web"
        );
        assert!(window.is_visible());
        window.close();
        return Ok(());
    }
    assert_eq!(asked.get(), 1);
    assert!(window.is_visible(), "KeepOpen keeps it open");
    window.request_close();
    testing::wait_until(&ui, || !window.is_visible()).await?;
    assert_eq!(asked.get(), 2);

    let bare = shown_window(&ui, "close without asking")?;
    bare.set_child(&ui.label("nothing to save")?);
    bare.request_close();
    testing::wait_until(&ui, || !bare.is_visible()).await?;
    Ok(())
}

/// `send_pointer` and `send_wheel` hand the events to `on_pointer` and `on_wheel`
/// as given.
async fn canvas_receives_the_pointer_events_sent(ui: Ui) -> Result<()> {
    let window = shown_window(&ui, "canvas")?;
    let canvas = ui.canvas()?;
    window.set_child(&canvas);
    let (pointers, sink) = recorder::<PointerEvent>();
    canvas.on_pointer(sink);

    let press = PointerEvent::new(PointerPhase::Down, Point::new(10.0, 20.0))
        .button(Some(PointerButton::Primary))
        .modifiers(Modifiers {
            shift: true,
            ..Modifiers::default()
        });
    let drag = PointerEvent::new(PointerPhase::Move, Point::new(60.0, 45.5));
    let release = PointerEvent::new(PointerPhase::Up, Point::new(60.0, 45.5))
        .button(Some(PointerButton::Primary));
    canvas.send_pointer(press);
    canvas.send_pointer(drag);
    canvas.send_pointer(release);
    assert_eq!(*pointers.borrow(), [press, drag, release]);

    let wheel = PointerEvent::wheel(Point::new(5.0, 5.0), 0.0, 24.0);
    assert_eq!(canvas.send_wheel(wheel), EventResponse::Continue);
    let (wheels, mut sink) = recorder::<PointerEvent>();
    canvas.on_wheel(move |event| {
        sink(event);
        EventResponse::Handled
    });
    assert_eq!(canvas.send_wheel(wheel), EventResponse::Handled);
    canvas.send_pointer(wheel);
    assert_eq!(
        *wheels.borrow(),
        [wheel, wheel],
        "a Wheel event goes to on_wheel"
    );
    assert_eq!(pointers.borrow().len(), 3);
    window.close();
    Ok(())
}

/// The names of `files`.
fn names(files: &[FileEntry]) -> Vec<String> {
    files.iter().map(|file| file.name().to_string()).collect()
}

/// `FilePicker::choose` and `FileSaver::choose` answer as the dialog would, without
/// showing it.
async fn choose_picks_files_without_the_dialog(ui: Ui) -> Result<()> {
    let window = shown_window(&ui, "files")?;
    let column = ui.stack(Orientation::Vertical)?;
    let picker = ui.file_picker("Open…")?;
    let saver = ui.file_saver("Save…")?;
    column.append(&picker);
    column.append(&saver);
    window.set_child(&column);

    let (picks, mut sink) = recorder::<Vec<String>>();
    picker.on_select(move |files| sink(names(files)));
    let files = [
        FileEntry::from_path("/tmp/photo.png"),
        FileEntry::from_path("/tmp/notes.txt"),
    ];
    picker.choose(&files);
    testing::wait_until(&ui, || picks.borrow().len() == 1).await?;
    assert_eq!(picks.borrow()[0], ["photo.png", "notes.txt"]);
    assert_eq!(names(&picker.selection()), ["photo.png", "notes.txt"]);
    picker.choose(&[]);
    picker.set_enabled(false);
    picker.choose(&files[..1]);
    testing::settle(&ui).await;
    assert_eq!(
        picks.borrow().len(),
        1,
        "a cancelled or disabled picker picks nothing"
    );

    let (saves, mut sink) = recorder::<String>();
    saver.on_save(move |entry| sink(entry.name().to_string()));
    let (errors, mut sink) = recorder::<String>();
    saver.on_error(move |error| sink(error.to_string()));
    saver.set_contents(b"saved by a test");
    #[cfg(not(target_arch = "wasm32"))]
    let destination = {
        let path = std::env::temp_dir().join("naui-actions-choose.txt");
        let _ = std::fs::remove_file(&path);
        FileEntry::from_path(path)
    };
    #[cfg(target_arch = "wasm32")]
    let destination = FileEntry::from_name("naui-actions-choose.txt");
    saver.choose(&destination);
    testing::wait_until(&ui, || saves.borrow().len() == 1).await?;
    assert_eq!(saves.borrow()[0], "naui-actions-choose.txt");
    assert!(errors.borrow().is_empty(), "{:?}", errors.borrow());
    #[cfg(not(target_arch = "wasm32"))]
    {
        let path = destination.path().expect("a path");
        assert_eq!(
            std::fs::read(path).ok().as_deref(),
            Some(&b"saved by a test"[..])
        );
        let _ = std::fs::remove_file(path);
    }
    saver.set_enabled(false);
    saver.choose(&destination);
    testing::settle(&ui).await;
    assert_eq!(saves.borrow().len(), 1, "a disabled saver saves nothing");
    window.close();
    Ok(())
}

/// `Calendar::pick` selects a day as a click does: `on_change` gets the new value
/// with the time kept, the range stops it at the end, and nothing happens for the
/// selected day or while disabled.
async fn pick_selects_a_calendar_day_like_a_click(ui: Ui) -> Result<()> {
    let window = shown_window(&ui, "calendar")?;
    let calendar = ui.calendar()?;
    window.set_child(&calendar);
    calendar.set_value(DateTime::new(2026, 8, 22, 9, 30));
    let (seen, sink) = recorder::<DateTime>();
    calendar.on_change(sink);
    testing::settle(&ui).await;

    calendar.pick(DateTime::date(2026, 9, 3));
    testing::wait_until(&ui, || seen.borrow().len() == 1).await?;
    assert_eq!(seen.borrow()[0], DateTime::new(2026, 9, 3, 9, 30));
    assert_eq!(calendar.value(), DateTime::new(2026, 9, 3, 9, 30));

    calendar.set_range(None, Some(DateTime::date(2026, 9, 10)));
    calendar.pick(DateTime::date(2027, 1, 1));
    testing::wait_until(&ui, || seen.borrow().len() == 2).await?;
    assert_eq!(seen.borrow()[1], DateTime::new(2026, 9, 10, 9, 30));

    calendar.pick(DateTime::date(2026, 9, 10));
    calendar.set_enabled(false);
    calendar.pick(DateTime::date(2026, 9, 1));
    testing::settle(&ui).await;
    assert_eq!(
        seen.borrow().len(),
        2,
        "the selected day or a disabled calendar picks nothing"
    );
    assert_eq!(calendar.value(), DateTime::new(2026, 9, 10, 9, 30));
    window.close();
    Ok(())
}

/// `drop_files` reaches the widget's own `on_file_drop`, else the nearest enclosing
/// widget's, else the window's.
async fn drop_files_goes_where_a_real_drop_would(ui: Ui) -> Result<()> {
    let window = shown_window(&ui, "drop")?;
    let column = ui.stack(Orientation::Vertical)?;
    let outer = ui.stack(Orientation::Vertical)?;
    let inner = ui.label("Drop here")?;
    let plain = ui.label("Takes nothing itself")?;
    let elsewhere = ui.button("Elsewhere")?;
    outer.append(&inner);
    outer.append(&plain);
    column.append(&outer);
    column.append(&elsewhere);
    window.set_child(&column);

    let (to_inner, mut sink) = recorder::<Vec<String>>();
    inner.on_file_drop(move |files| sink(names(files)));
    let (to_outer, mut sink) = recorder::<Vec<String>>();
    outer.on_file_drop(move |files| sink(names(files)));
    let (to_window, mut sink) = recorder::<Vec<String>>();
    window.on_file_drop(move |files| sink(names(files)));
    let files = [
        FileEntry::from_path("/tmp/photo.png"),
        FileEntry::from_path("/tmp/notes.txt"),
    ];

    inner.drop_files(&files);
    testing::wait_until(&ui, || to_inner.borrow().len() == 1).await?;
    assert_eq!(to_inner.borrow()[0], ["photo.png", "notes.txt"]);
    plain.drop_files(&files[..1]);
    testing::wait_until(&ui, || to_outer.borrow().len() == 1).await?;
    assert_eq!(to_outer.borrow()[0], ["photo.png"]);
    elsewhere.drop_files(&files[1..]);
    window.drop_files(&files);
    testing::wait_until(&ui, || to_window.borrow().len() == 2).await?;
    assert_eq!(to_window.borrow()[0], ["notes.txt"]);
    assert_eq!(to_window.borrow()[1], ["photo.png", "notes.txt"]);
    inner.drop_files(&[]);
    window.drop_files(&[]);
    testing::settle(&ui).await;
    assert_eq!(to_inner.borrow().len(), 1, "an empty drop delivers nothing");
    assert_eq!(to_outer.borrow().len(), 1);
    assert_eq!(to_window.borrow().len(), 2);
    window.close();
    Ok(())
}

/// The data of a row goes between the rows of another list, among the items of a tree,
/// or to the nearest widget that accepts it, and the rows stay where they are.
async fn rows_carry_data_to_other_widgets(ui: Ui) -> Result<()> {
    #[derive(Clone, Debug, PartialEq)]
    struct City(&'static str);

    let window = shown_window(&ui, "rows")?;
    let column = ui.stack(Orientation::Vertical)?;
    let (from, to) = (ui.list()?, ui.list()?);
    let tree = ui.tree()?;
    let trash = ui.label("Trash")?;
    column.append(&from);
    column.append(&to);
    column.append(&tree);
    column.append(&trash);
    window.set_child(&column);

    const CITIES: [&str; 3] = ["Tokyo", "Osaka", "Naha"];
    from.set_items(&CITIES.map(|city| ListItem::new(city).enabled(city != "Naha")));
    to.set_items(&[ListItem::new("Kyoto")]);
    tree.set_items(&[TreeItem::new("Japan").child("Nara")]);
    assert!(from.row_drag_data(&[0]).is_none());
    from.set_row_drag(|rows| {
        let city = CITIES[*rows.first()?];
        Some(DragData::new().text(city).value(City(city)))
    });
    assert!(from.row_drag_data(&[2]).is_none(), "cannot be selected");
    let osaka = from.row_drag_data(&[2, 1]).expect("the data of a row");
    assert_eq!(osaka.text.as_deref(), Some("Osaka"));

    let (rows, mut sink) = recorder();
    to.on_row_drop(
        |data, gap| gap > 0 && data.get::<City>().is_some(),
        move |data, gap| sink((data.get::<City>().cloned(), gap)),
    );
    assert!(!to.drop_data_at(&osaka, 0));
    assert!(!to.drop_data_at(&DragData::new().text("Osaka"), 1));
    assert!(to.drop_data_at(&osaka, 1));
    assert_eq!(*rows.borrow(), [(Some(City("Osaka")), 1)]);
    assert_eq!((from.len(), to.len()), (3, 1), "the app moves its own data");

    let (items, mut sink) = recorder();
    tree.on_item_drop(
        |_, to| !to.parent.is_empty(),
        move |data, to| sink((data.get::<City>().cloned(), to.clone())),
    );
    assert!(!tree.drop_data_at(&osaka, &TreePosition::new([], 0)));
    assert!(!tree.drop_data_at(&osaka, &TreePosition::new([4], 0)));
    let inside = TreePosition::new([0], 1);
    assert!(tree.drop_data_at(&osaka, &inside));
    assert_eq!(*items.borrow(), [(Some(City("Osaka")), inside)]);

    let (outside, mut sink) = recorder();
    column.on_drop(
        |data| data.get::<City>().is_some(),
        move |data| sink(data.get::<City>().cloned()),
    );
    assert!(trash.drop_data(&osaka), "goes to the enclosing widget");
    assert!(!trash.drop_data(&DragData::new()));
    trash.on_drop(|_| true, |_| {});
    assert!(trash.drop_data(&osaka));
    assert_eq!(*outside.borrow(), [Some(City("Osaka"))]);
    window.close();
    Ok(())
}

/// `drag_items` moves the items with what is inside them, and `TreeMove` keeps the app's
/// data in step.
async fn tree_items_are_dragged_like_the_user(ui: Ui) -> Result<()> {
    let window = shown_window(&ui, "tree")?;
    let tree = ui.tree()?;
    window.set_child(&tree);
    let items = Rc::new(RefCell::new(vec![
        TreeItem::new("src")
            .expanded(true)
            .children(TreeItem::list(["main.rs", "lib.rs"])),
        TreeItem::new("docs").child("README"),
    ]));
    tree.set_items(&items.borrow());
    tree.set_selected(&[0, 1]);
    let (moves, mut sink) = recorder::<TreeMove>();
    tree.on_reorder({
        let items = items.clone();
        move |moved| {
            moved.apply(&mut items.borrow_mut(), |item| &mut item.children);
            sink(moved.clone());
        }
    });
    let into_docs = TreePosition::new([1], 1);
    tree.drag_items(&[vec![0]], &into_docs);
    assert!(moves.borrow().is_empty(), "not reorderable yet");

    tree.set_reorderable(true);
    tree.drag_items(&[vec![0]], &TreePosition::new([0], 0));
    assert!(moves.borrow().is_empty(), "not into itself");
    tree.set_reorder_filter(|moved| !moved.to.parent.is_empty());
    tree.drag_items(&[vec![0]], &TreePosition::new([], 2));
    assert!(moves.borrow().is_empty(), "the app refuses the top level");
    tree.drag_items(&[vec![0]], &into_docs);
    assert_eq!(moves.borrow().len(), 1);
    assert_eq!(tree.selected(), Some(vec![0, 1, 1]));
    assert!(tree.is_expanded(&[0, 1]));
    assert_eq!(items.borrow()[0].children[1].label, "src");
    let back = TreeMove::new([[0, 1]], TreePosition::new([], 0));
    tree.move_items(&back);
    assert_eq!(moves.borrow().len(), 1, "moving from code is not notified");
    assert_eq!(tree.selected(), Some(vec![0, 1]));
    assert!(tree.item_drag_data(&[vec![0]]).is_none());
    window.close();
    Ok(())
}

/// Inside a test case `Ui::open_url` opens nothing and records the URL; one it
/// cannot read is still an error and is not recorded.
async fn open_url_is_recorded_instead_of_opened(ui: Ui) -> Result<()> {
    assert!(
        testing::opened_urls(&ui).is_empty(),
        "each case starts with none"
    );
    ui.open_url("https://example.com/help")?;
    ui.open_url("mailto:someone@example.com")?;
    assert_eq!(
        testing::opened_urls(&ui),
        ["https://example.com/help", "mailto:someone@example.com"]
    );
    if !cfg!(target_arch = "wasm32") {
        // Web の `window.open` は相対 URL を文書の URL から解決するので、読めない
        // 文字列が少ない。ネイティブでは scheme の無いものを読めない。
        assert!(ui.open_url("").is_err());
        assert_eq!(testing::opened_urls(&ui).len(), 2);
    }
    Ok(())
}

/// Inside a test case desktop notifications reach no OS: `send` keeps an accepted
/// one (replacing one with the same identifier), `withdraw` takes it out, and
/// `activate` reaches `on_activate` as a click does.
async fn desktop_notifications_are_kept_instead_of_sent(ui: Ui) -> Result<()> {
    let notifications = ui.desktop_notifications();
    assert!(
        testing::desktop_notifications(&ui).is_empty(),
        "each case starts with none"
    );
    let (permission, record_permission) = recorder();
    let mut record_permission = record_permission;
    notifications
        .request_permission(move |result| record_permission(result.map_err(|e| e.to_string())));
    let (sent, record_sent) = recorder();
    let record_sent = Rc::new(RefCell::new(record_sent));
    let send = |notification: &DesktopNotification| {
        let record_sent = record_sent.clone();
        notifications.send(notification, move |result| {
            (record_sent.borrow_mut())(result.map_err(|e| e.to_string()))
        });
    };
    send(&DesktopNotification::new("export", "Export started"));
    send(&DesktopNotification::new("upload", "Upload finished"));
    send(&DesktopNotification::new("export", "Export finished").with_body("report.pdf"));
    send(&DesktopNotification::new("", "No identifier"));
    assert!(
        sent.borrow().is_empty(),
        "results arrive after send returns"
    );
    testing::wait_until(&ui, || {
        sent.borrow().len() == 4 && permission.borrow().len() == 1
    })
    .await?;
    assert_eq!(*permission.borrow(), [Ok(NotificationPermission::Granted)]);
    assert!(sent.borrow()[..3].iter().all(|result| result.is_ok()));
    assert!(sent.borrow()[3].is_err(), "an empty identifier is refused");

    let shown = testing::desktop_notifications(&ui);
    assert_eq!(shown.len(), 2, "the second export replaced the first");
    assert_eq!(shown[0].title(), "Export finished");
    assert_eq!(shown[0].body(), "report.pdf");
    assert_eq!(shown[1].id(), "upload");

    notifications.withdraw("upload");
    assert_eq!(testing::desktop_notifications(&ui).len(), 1);

    let (clicked, record_click) = recorder();
    let mut record_click = record_click;
    notifications.on_activate(move |id: &str| record_click(id.to_string()));
    notifications.activate("export");
    assert_eq!(*clicked.borrow(), ["export"]);
    // 次のケースへ閉包を残さない。
    notifications.on_activate(|_| {});
    Ok(())
}

/// The primary modifier as a platform's keys carry it: ⌘ on macOS and iOS, Ctrl elsewhere
/// (the Web takes either).
fn primary() -> Modifiers {
    if cfg!(all(target_vendor = "apple", not(target_arch = "wasm32"))) {
        Modifiers {
            meta: true,
            ..Modifiers::default()
        }
    } else {
        Modifiers {
            control: true,
            ..Modifiers::default()
        }
    }
}

/// A closure that writes `name` into `log`.
fn note(log: &Rc<RefCell<Vec<&'static str>>>, name: &'static str) -> impl FnMut() + 'static {
    let log = log.clone();
    move || log.borrow_mut().push(name)
}

/// Fields and the names they go by in a test.
#[cfg(target_os = "windows")]
type NamedFields = Vec<(naui::WeakWidget<TextInput>, &'static str)>;

/// Which of the fields given to [`watch`](Self::watch) has the focus.
#[derive(Clone, Default)]
struct Focused {
    /// The field `on_focus_change` last named.
    told: Rc<Cell<&'static str>>,
    /// The fields to ask on Windows, see [`now`](Self::now).
    #[cfg(target_os = "windows")]
    fields: Rc<RefCell<NamedFields>>,
}

impl Focused {
    fn watch(&self, field: &TextInput, name: &'static str) {
        #[cfg(target_os = "windows")]
        self.fields.borrow_mut().push((field.downgrade(), name));
        let told = self.told.clone();
        field.on_focus_change(move |focused| {
            if focused {
                told.set(name);
            } else if told.get() == name {
                told.set("");
            }
        });
    }

    /// The field with the focus, or `""`.
    ///
    /// On Windows `on_focus_change` does not reach fields in a sheet or a popover
    /// (they are not under the window's root, where naui listens), so the `TextBox`es
    /// themselves are asked.
    #[cfg(target_os = "windows")]
    fn now(&self) -> &'static str {
        use naui::windows::Widget as _;
        let fields = self.fields.borrow();
        let focused = fields.iter().find(|(field, _)| {
            field.upgrade().is_some_and(|field| {
                let state = field.backend().native_element().FocusState();
                state.is_ok_and(|state| state.0 != 0)
            })
        });
        focused.map_or("", |(_, name)| name)
    }

    #[cfg(not(target_os = "windows"))]
    fn now(&self) -> &'static str {
        self.told.get()
    }

    /// Waits until the focus is in `name`: some platforms notify a turn later.
    async fn wait(&self, ui: &Ui, name: &'static str) -> Result<()> {
        let reached = testing::wait_until(ui, || self.now() == name).await;
        assert_eq!(self.now(), name);
        reached
    }

    /// Gives the focus to `field` and waits until it is there. It asks again when the
    /// focus was put back, as a window does that becomes active only after the first
    /// request.
    async fn give(&self, ui: &Ui, field: &TextInput, name: &'static str) -> Result<()> {
        let reached = testing::wait_until(ui, || {
            self.now() == name || {
                field.request_focus();
                false
            }
        })
        .await;
        assert_eq!(self.now(), name);
        reached
    }
}

/// `focus_next` and `focus_previous` go through the fields in order, wrap around at
/// the ends, pass over what cannot take the focus, and reach fields added while the
/// window is shown.
async fn focus_moves_to_the_next_and_previous_field(ui: Ui) -> Result<()> {
    let window = ui.window("focus", 480.0, 520.0)?;
    let column = ui.stack(Orientation::Vertical)?;
    let focused = Focused::default();
    let field = |name: &'static str| -> Result<TextInput> {
        let field = ui.text_input(name)?;
        focused.watch(&field, name);
        Ok(field)
    };
    let first = field("first")?;
    let second = field("second")?;
    let last = field("last")?;
    column.append(&ui.label("a label takes no focus")?);
    column.append(&first);
    let row = ui.stack(Orientation::Horizontal)?;
    row.append(&second);
    column.append(&row);
    column.append(&last);
    window.set_child(&column);
    // On the Web a window is on the page as soon as it is created.
    if !cfg!(target_arch = "wasm32") {
        assert!(!window.focus_next(), "not before the window is shown");
    }

    window.show();
    focused.give(&ui, &first, "first").await?;
    assert!(window.focus_next());
    focused.wait(&ui, "second").await?;
    assert!(window.focus_next());
    focused.wait(&ui, "last").await?;
    assert!(window.focus_next(), "past the last one is the first");
    focused.wait(&ui, "first").await?;
    assert!(window.focus_previous(), "and back from the first, the last");
    focused.wait(&ui, "last").await?;
    assert!(window.focus_previous());
    focused.wait(&ui, "second").await?;

    // A hidden field and a disabled one are passed over.
    let disabled = field("disabled")?;
    disabled.set_enabled(false);
    column.insert(1, &disabled);
    first.set_visible(false);
    testing::settle(&ui).await;
    assert!(window.focus_previous());
    focused.wait(&ui, "last").await?;
    first.set_visible(true);

    // A field put between others later takes its place in the order.
    let added = field("added")?;
    column.insert(3, &added);
    testing::settle(&ui).await;
    first.request_focus();
    focused.wait(&ui, "first").await?;
    assert!(window.focus_next());
    focused.wait(&ui, "added").await?;
    assert!(window.focus_next());
    focused.wait(&ui, "second").await?;

    // With nowhere else to go, it stays.
    for other in [&first, &added, &last] {
        other.set_visible(false);
    }
    testing::settle(&ui).await;
    assert!(!window.focus_next());
    assert!(!window.focus_previous());
    assert_eq!(focused.now(), "second");
    window.close();
    Ok(())
}

/// Enter moves on to the next field from inside the field's own `on_submit` and
/// `on_key_down`, one field at a time.
async fn focus_moves_on_from_inside_a_fields_own_enter(ui: Ui) -> Result<()> {
    let window = shown_window(&ui, "enter")?;
    let column = ui.stack(Orientation::Vertical)?;
    let focused = Focused::default();
    let submitted = Rc::new(Cell::new(0));
    let mut fields = Vec::new();
    for name in ["first", "second", "last"] {
        let field = ui.text_input(name)?;
        focused.watch(&field, name);
        field.on_submit({
            let window = window.downgrade();
            let submitted = submitted.clone();
            move |_| {
                submitted.set(submitted.get() + 1);
                if let Some(window) = window.upgrade() {
                    window.focus_next();
                }
            }
        });
        column.append(&field);
        fields.push(field);
    }
    window.set_child(&column);

    focused.give(&ui, &fields[0], "first").await?;
    fields[0].submit();
    focused.wait(&ui, "second").await?;
    testing::settle(&ui).await;
    assert_eq!(focused.now(), "second", "the focus stays there");
    assert_eq!(submitted.get(), 1, "and the next field is not submitted");

    fields[1].on_key_down({
        let window = window.downgrade();
        move |event| {
            let Some(window) = window.upgrade().filter(|_| event.key == Key::Enter) else {
                return EventResponse::Continue;
            };
            window.focus_next();
            EventResponse::Handled
        }
    });
    let enter = KeyEvent::new(Key::Enter, Modifiers::default());
    assert_eq!(window.send_key(&enter), EventResponse::Handled);
    focused.wait(&ui, "last").await?;
    testing::settle(&ui).await;
    assert_eq!(focused.now(), "last");
    window.close();
    Ok(())
}

/// While a sheet has the focus, `focus_next` on its window moves inside the sheet.
async fn focus_stays_inside_an_open_sheet(ui: Ui) -> Result<()> {
    let window = shown_window(&ui, "focus in a sheet")?;
    let under = ui.text_input("under")?;
    window.set_child(&under);
    let sheet = ui.sheet("Sheet")?;
    let column = ui.stack(Orientation::Vertical)?;
    let focused = Focused::default();
    let one = ui.text_input("one")?;
    let two = ui.text_input("two")?;
    focused.watch(&under, "under");
    focused.watch(&one, "one");
    focused.watch(&two, "two");
    column.append(&one);
    column.append(&two);
    sheet.set_child(&column);
    testing::settle(&ui).await;
    sheet.open();
    focused.give(&ui, &one, "one").await?;
    assert!(window.focus_next());
    focused.wait(&ui, "two").await?;
    // Buttons of the sheet may come in between, but never the field under it.
    for _ in 0..4 {
        window.focus_next();
        testing::settle(&ui).await;
        assert_ne!(focused.now(), "under");
    }
    sheet.close();
    testing::settle(&ui).await;
    window.close();
    Ok(())
}

/// The same for a popover: the focus goes around inside it, both ways, and moves in
/// the window again once it is closed.
async fn focus_stays_inside_an_open_popover(ui: Ui) -> Result<()> {
    let window = shown_window(&ui, "focus in a popover")?;
    let page = ui.stack(Orientation::Vertical)?;
    let focused = Focused::default();
    let field = |name: &'static str| -> Result<TextInput> {
        let field = ui.text_input(name)?;
        focused.watch(&field, name);
        Ok(field)
    };
    let under = field("under")?;
    let below = field("below")?;
    page.append(&under);
    page.append(&below);
    window.set_child(&page);
    let popover = ui.popover()?;
    let column = ui.stack(Orientation::Vertical)?;
    let one = field("one")?;
    let two = field("two")?;
    column.append(&one);
    column.append(&two);
    popover.set_child(&column);
    focused.give(&ui, &under, "under").await?;

    popover.open(&under);
    testing::wait_until(&ui, || popover.is_open()).await?;
    focused.give(&ui, &one, "one").await?;
    for name in ["two", "one", "two"] {
        assert!(window.focus_next(), "to {name}");
        focused.wait(&ui, name).await?;
    }
    for name in ["one", "two"] {
        assert!(window.focus_previous(), "back to {name}");
        focused.wait(&ui, name).await?;
    }

    // On iOS, closing it before it has finished appearing puts the focus back later.
    testing::settle(&ui).await;
    popover.close();
    testing::wait_until(&ui, || !popover.is_open()).await?;
    focused.give(&ui, &under, "under").await?;
    assert!(window.focus_next());
    focused.wait(&ui, "below").await?;
    testing::settle(&ui).await;
    assert_eq!(focused.now(), "below", "it stays there");
    window.close();
    Ok(())
}

/// `send_key` delivers a key the way naui does on every platform: the focused
/// widget's `on_key_down`, the shortcuts of the widgets around the focus from the
/// inside out, the window's `on_key_down` and shortcuts, then the menu bar.
async fn shortcuts_go_from_the_focus_outward(ui: Ui) -> Result<()> {
    let window = shown_window(&ui, "shortcuts")?;
    let column = ui.stack(Orientation::Vertical)?;
    let group = ui.stack(Orientation::Vertical)?;
    let inner = ui.text_input("inner")?;
    let outside = ui.text_input("outside")?;
    group.append(&inner);
    column.append(&group);
    column.append(&outside);
    window.set_child(&column);

    let log = Rc::new(RefCell::new(Vec::<&'static str>::new()));
    let take = || std::mem::take(&mut *log.borrow_mut());
    let escape = Shortcut::from_key(Key::Escape);
    let press_escape = KeyEvent::new(Key::Escape, Modifiers::default());
    inner.on_shortcut(escape, note(&log, "inner"));
    group.on_shortcut(escape, note(&log, "group"));
    window.on_shortcut(escape, note(&log, "window"));

    // Windows では、置いた欄がビジュアルツリーに載るまでフォーカスを受けない。
    testing::wait_until(&ui, || inner.request_focus()).await?;
    assert_eq!(window.send_key(&press_escape), EventResponse::Handled);
    assert_eq!(take(), ["inner"], "the innermost shortcut wins");
    inner.remove_shortcut(escape);
    window.send_key(&press_escape);
    assert_eq!(take(), ["group"], "then the next widget out");

    testing::wait_until(&ui, || outside.request_focus()).await?;
    window.send_key(&press_escape);
    assert_eq!(
        take(),
        ["window"],
        "a widget's shortcut needs the focus inside it"
    );

    // `on_key_down` comes before the shortcuts at each step.
    testing::wait_until(&ui, || inner.request_focus()).await?;
    let stop = Rc::new(Cell::new(true));
    inner.on_key_down({
        let log = log.clone();
        let stop = stop.clone();
        move |event| {
            log.borrow_mut().push("inner key_down");
            if event.key == Key::Escape && stop.get() {
                EventResponse::Handled
            } else {
                EventResponse::Continue
            }
        }
    });
    assert_eq!(window.send_key(&press_escape), EventResponse::Handled);
    assert_eq!(take(), ["inner key_down"]);
    stop.set(false);
    window.send_key(&press_escape);
    assert_eq!(take(), ["inner key_down", "group"]);
    group.remove_shortcut(escape);
    window.on_key_down({
        let log = log.clone();
        move |_| {
            log.borrow_mut().push("window key_down");
            EventResponse::Continue
        }
    });
    window.send_key(&press_escape);
    assert_eq!(take(), ["inner key_down", "window key_down", "window"]);

    // The window's shortcuts come before the menu bar's.
    let menu_bar = ui.menu_bar()?;
    menu_bar.set_menus(&[MenuSpec::new(
        "Edit",
        [MenuItem::new("Mark").shortcut(Shortcut::new('k'))],
    )]);
    menu_bar.on_activate({
        let log = log.clone();
        move |_| log.borrow_mut().push("menu")
    });
    window.set_menu_bar(&menu_bar);
    testing::wait_until(&ui, || outside.request_focus()).await?;
    let press_k = KeyEvent::new(Key::Character('k'), primary());
    window.on_shortcut(Shortcut::new('k'), note(&log, "window k"));
    window.send_key(&press_k);
    assert_eq!(take(), ["window key_down", "window k"]);
    window.remove_shortcut(Shortcut::new('k'));
    assert_eq!(window.send_key(&press_k), EventResponse::Handled);
    assert_eq!(take(), ["window key_down", "menu"]);

    // A key nobody takes, and one without the primary modifier.
    let plain_k = KeyEvent::new(Key::Character('k'), Modifiers::default());
    assert_eq!(window.send_key(&plain_k), EventResponse::Continue);
    assert_eq!(
        window.send_key(&KeyEvent::new(Key::F(4), Modifiers::default())),
        EventResponse::Continue
    );
    assert_eq!(take(), ["window key_down", "window key_down"]);
    window.close();
    Ok(())
}

/// Pages go over the root and come off again: `on_back` once for each time the
/// user goes back, never for `pop`.
async fn a_page_goes_over_the_root_and_back(ui: Ui) -> Result<()> {
    let window = shown_window(&ui, "pages")?;
    let pages = ui.page_stack()?;
    let root = ui.label("root")?;
    pages.set_root(&root);
    window.set_child(&pages);
    let backs = Rc::new(Cell::new(0));
    pages.on_back({
        let backs = Rc::clone(&backs);
        move || backs.set(backs.get() + 1)
    });

    let settings = ui.label("settings")?;
    pages.push("Settings", &settings)?;
    assert_eq!(pages.len(), 1);
    let detail = ui.label("detail")?;
    pages.push("Detail", &detail)?;
    assert_eq!(pages.len(), 2);

    pages.go_back();
    assert_eq!((pages.len(), backs.get()), (1, 1));
    pages.pop();
    assert_eq!((pages.len(), backs.get()), (0, 1));
    pages.go_back();
    assert_eq!(backs.get(), 1, "nothing to go back from");
    window.close();
    Ok(())
}

/// `simulate_active` reaches `on_active_change` once per change, on the event loop's
/// next turn, and a window that is not shown is inactive.
async fn switching_away_from_a_window_is_reported(ui: Ui) -> Result<()> {
    let window = ui.window("activity", 320.0, 200.0)?;
    window.simulate_active(true);
    // On the Web a window is shown from the start.
    assert!(!window.is_active() || cfg!(target_arch = "wasm32"));
    window.show();
    testing::wait_until(&ui, || window.is_active()).await?;
    testing::settle(&ui).await;

    let (seen, sink) = recorder::<bool>();
    window.on_active_change(sink);
    window.simulate_active(true);
    testing::settle(&ui).await;
    assert!(seen.borrow().is_empty(), "already active");

    window.simulate_active(false);
    assert!(!window.is_active());
    assert!(seen.borrow().is_empty(), "not from inside the call");
    testing::wait_until(&ui, || !seen.borrow().is_empty()).await?;
    window.simulate_active(false);
    window.simulate_active(true);
    window.simulate_active(false);
    testing::settle(&ui).await;
    assert_eq!(*seen.borrow(), [false], "there and back is not a change");

    window.simulate_active(true);
    testing::wait_until(&ui, || seen.borrow().len() == 2).await?;
    window.close();
    assert!(!window.is_active());
    testing::wait_until(&ui, || seen.borrow().len() == 3).await?;
    assert_eq!(*seen.borrow(), [false, true, false]);
    Ok(())
}

/// Closing the window from inside `on_active_change` is safe, and is reported once the
/// closure has returned.
async fn a_window_may_close_when_it_becomes_active(ui: Ui) -> Result<()> {
    let window = shown_window(&ui, "closes itself")?;
    window.simulate_active(false);
    testing::settle(&ui).await;
    let (seen, mut sink) = recorder::<bool>();
    window.on_active_change({
        let window = window.downgrade();
        move |active| {
            sink(active);
            if let Some(window) = window.upgrade().filter(|_| active) {
                window.close();
            }
        }
    });
    window.simulate_active(true);
    testing::wait_until(&ui, || seen.borrow().len() == 2).await?;
    testing::settle(&ui).await;
    assert_eq!(*seen.borrow(), [true, false]);
    assert!(!window.is_visible());
    Ok(())
}

/// Opening a sheet on a window does not make it inactive. Where the test's window is not
/// in front to begin with, it stays inactive.
async fn a_sheet_leaves_its_window_active(ui: Ui) -> Result<()> {
    let window = shown_window(&ui, "under a sheet")?;
    window.set_child(&ui.label("content")?);
    testing::settle(&ui).await;
    let before = window.is_active();
    let (seen, sink) = recorder::<bool>();
    window.on_active_change(sink);
    let sheet = ui.sheet("a sheet")?;
    sheet.set_child(&ui.text_input("")?);
    sheet.set_buttons(DialogButtons::new().primary("Done"));
    sheet.open();
    testing::settle(&ui).await;
    assert_eq!(window.is_active(), before);
    assert!(seen.borrow().is_empty());
    sheet.close();
    testing::settle(&ui).await;
    window.close();
    Ok(())
}
