//! `on_focus_change` in popups (a sheet, a dialog, a popover), whose content is not under
//! the window's root.

use std::cell::RefCell;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::rc::Rc;
use std::time::Duration;

use naui_core::{Orientation, Result};
use naui_windows::{Stack, TextInput, Ui, Widget, Window};
use windows::Win32::UI::Input::KeyboardAndMouse::VK_TAB;

use crate::cases::{bring_to_front, pump_until, type_keys, FOCUS_TIMEOUT};

/// How long to wait for a notification that must not come.
const QUIET: Duration = Duration::from_millis(400);

/// The notifications so far, as `name:true` or `name:false`.
#[derive(Clone, Default)]
struct Log(Rc<RefCell<Vec<String>>>);

impl Log {
    /// A handler that writes down what it is told under `name`.
    fn note(&self, name: &'static str) -> impl FnMut(bool) + 'static {
        let log = self.0.clone();
        move |focused| log.borrow_mut().push(format!("{name}:{focused}"))
    }

    /// Checks that exactly `expected` came since the last call, and nothing after it.
    #[track_caller]
    fn expect(&self, expected: &[&str], when: &str) {
        pump_until(FOCUS_TIMEOUT, || self.0.borrow().len() >= expected.len());
        pump_until(QUIET, || false);
        assert_eq!(self.0.take(), expected, "{when}");
    }
}

/// Shows `window`, runs `body`, and closes the window even if it panics.
fn in_window(window: &Window, body: impl FnOnce()) -> Result<()> {
    window.show();
    let outcome = catch_unwind(AssertUnwindSafe(body));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// Calls `request` (a `request_focus`) until the widget is in the tree and takes focus.
#[track_caller]
fn focus(request: impl Fn() -> bool) {
    let mut moved = false;
    pump_until(FOCUS_TIMEOUT, || {
        moved = request();
        moved
    });
    assert!(moved, "フォーカスを移せること");
}

/// Two fields noted as `1` and `2`, stacked.
fn two_fields(ui: &Ui, log: &Log) -> Result<(Stack, TextInput)> {
    let body = ui.stack(Orientation::Vertical)?;
    let first = ui.text_input("")?;
    let second = ui.text_input("")?;
    first.on_focus_change(log.note("1"));
    second.on_focus_change(log.note("2"));
    body.append(&first);
    body.append(&second);
    Ok((body, second))
}

/// The field below is told when a sheet or a dialog takes the focus and when it comes
/// back, and the fields inside are told as the focus goes through them, each once.
pub(crate) fn sheet_and_dialog_fields_are_told(ui: &Ui) -> Result<()> {
    let window = ui.window("シートの on_focus_change", 420.0, 320.0)?;
    let below = ui.text_input("")?;
    window.set_child(&below);
    let log = Log::default();
    below.on_focus_change(log.note("下"));

    let sheet = ui.sheet("シート")?;
    let (body, in_sheet) = two_fields(ui, &log)?;
    sheet.set_child(&body);
    let dialog = ui.dialog("ダイアログ")?;
    let (body, in_dialog) = two_fields(ui, &log)?;
    dialog.set_child(&body);

    in_window(&window, || {
        focus(|| below.request_focus());
        log.expect(&["下:true"], "下の欄に移す");
        // 2 回目は、見張りを重ねて付けていないかを見る。
        for round in 1..=2 {
            sheet.open();
            log.expect(&["下:false", "1:true"], &format!("シートを開く ({round})"));
            focus(|| in_sheet.request_focus());
            log.expect(&["1:false", "2:true"], &format!("シートの中 ({round})"));
            sheet.close();
            log.expect(
                &["2:false", "下:true"],
                &format!("シートを閉じる ({round})"),
            );

            dialog.open();
            log.expect(
                &["下:false", "1:true"],
                &format!("ダイアログを開く ({round})"),
            );
            focus(|| in_dialog.request_focus());
            log.expect(&["1:false", "2:true"], &format!("ダイアログの中 ({round})"));
            dialog.close();
            log.expect(
                &["2:false", "下:true"],
                &format!("ダイアログを閉じる ({round})"),
            );
        }
    })
}

/// The same for a popover, also when its content is replaced and when it holds nothing
/// that takes a handler.
pub(crate) fn popover_fields_are_told(ui: &Ui) -> Result<()> {
    let window = ui.window("ポップオーバーの on_focus_change", 420.0, 320.0)?;
    let below = ui.text_input("")?;
    window.set_child(&below);
    let log = Log::default();
    below.on_focus_change(log.note("下"));

    let popover = ui.popover()?;
    let (body, second) = two_fields(ui, &log)?;
    popover.set_child(&body);
    let replaced = ui.text_input("")?;
    replaced.on_focus_change(log.note("差し替え"));
    let button = ui.button("閉じる")?;
    let label = ui.label("説明")?;

    in_window(&window, || {
        focus(|| below.request_focus());
        log.expect(&["下:true"], "下の欄に移す");
        for round in 1..=2 {
            popover.open(&below);
            log.expect(&["下:false", "1:true"], &format!("開く ({round})"));
            focus(|| second.request_focus());
            log.expect(&["1:false", "2:true"], &format!("中で移す ({round})"));
            popover.close();
            log.expect(&["2:false", "下:true"], &format!("閉じる ({round})"));
        }

        popover.set_child(&replaced);
        popover.open(&below);
        log.expect(&["下:false", "差し替え:true"], "差し替えた中身で開く");
        popover.close();
        log.expect(&["差し替え:false", "下:true"], "差し替えた中身を閉じる");

        // 通知先の無い中身でも、フォーカスは下の欄から出ている。
        for (child, what) in [(&button as &dyn Widget, "ボタン"), (&label, "ラベル")] {
            popover.set_child(child);
            popover.open(&below);
            log.expect(&["下:false"], &format!("{what}だけの中身で開く"));
            popover.close();
            log.expect(&["下:true"], &format!("{what}だけの中身を閉じる"));
        }
    })
}

/// A popover opened from a field in a sheet takes the focus from it and gives it back,
/// and the sheet then gives it back to the window.
pub(crate) fn a_popover_over_a_sheet_is_told(ui: &Ui) -> Result<()> {
    let window = ui.window("シートの上のポップオーバー", 420.0, 320.0)?;
    let below = ui.text_input("")?;
    window.set_child(&below);
    let log = Log::default();
    below.on_focus_change(log.note("下"));
    let sheet = ui.sheet("シート")?;
    let in_sheet = ui.text_input("")?;
    in_sheet.on_focus_change(log.note("シート"));
    sheet.set_child(&in_sheet);
    let popover = ui.popover()?;
    let in_popover = ui.text_input("")?;
    in_popover.on_focus_change(log.note("上"));
    popover.set_child(&in_popover);

    in_window(&window, || {
        focus(|| below.request_focus());
        log.expect(&["下:true"], "下の欄に移す");
        sheet.open();
        log.expect(&["下:false", "シート:true"], "シートを開く");
        popover.open(&in_sheet);
        log.expect(&["シート:false", "上:true"], "ポップオーバーを開く");
        popover.close();
        log.expect(&["上:false", "シート:true"], "ポップオーバーを閉じる");
        sheet.close();
        log.expect(&["シート:false", "下:true"], "シートを閉じる");
    })
}

/// Every widget with `on_focus_change` is told, in a sheet and in a popover.
pub(crate) fn every_field_is_told_in_popups(ui: &Ui) -> Result<()> {
    type Request = Box<dyn Fn() -> bool>;

    let window = ui.window("各部品の on_focus_change", 520.0, 640.0)?;
    let below = ui.button("下")?;
    window.set_child(&below);
    let log = Log::default();

    let fields = || -> Result<(Stack, Vec<(&'static str, Request)>)> {
        let body = ui.stack(Orientation::Vertical)?;
        // 開いたときのフォーカスは、通知先の無いボタンが取る。
        body.append(&ui.button("先頭")?);
        let mut all: Vec<(&'static str, Request)> = Vec::new();
        macro_rules! add {
            ($name:literal, $field:expr) => {{
                let field = $field;
                field.on_focus_change(log.note($name));
                body.append(&field);
                all.push(($name, Box::new(move || field.request_focus())));
            }};
        }
        add!("text_input", ui.text_input("")?);
        add!("text_area", ui.text_area("")?);
        add!("password_input", ui.password_input()?);
        add!("search_input", ui.search_input()?);
        add!("number_input", ui.number_input(1.0)?);
        add!("editable_combo_box", ui.editable_combo_box()?);
        Ok((body, all))
    };
    let walk = |all: &[(&'static str, Request)], place: &str| {
        // 出てきた直後に先頭のボタンが取るフォーカスを、先に済ませる。
        log.expect(&[], place);
        pump_until(QUIET, || false);
        let mut previous: Option<&str> = None;
        for (name, request) in all {
            focus(request);
            let left = previous.map(|previous| format!("{previous}:false"));
            let entered = format!("{name}:true");
            let expected: Vec<&str> = left.as_deref().into_iter().chain([&*entered]).collect();
            log.expect(&expected, &format!("{place}の {name} に移す"));
            previous = Some(name);
        }
    };
    let sheet = ui.sheet("シート")?;
    let (body, in_sheet) = fields()?;
    sheet.set_child(&body);
    let popover = ui.popover()?;
    let (body, in_popover) = fields()?;
    popover.set_child(&body);

    in_window(&window, || {
        focus(|| below.request_focus());
        sheet.open();
        walk(&in_sheet, "シート");
        sheet.close();
        log.expect(&["editable_combo_box:false"], "シートを閉じる");

        popover.open(&below);
        walk(&in_popover, "ポップオーバー");
        popover.close();
        log.expect(&["editable_combo_box:false"], "ポップオーバーを閉じる");
    })
}

/// The handler of a field that was in a sheet or a popover is freed once the field is
/// taken out and dropped, even though the popup itself lives on.
pub(crate) fn fields_leave_nothing_in_popups(ui: &Ui) -> Result<()> {
    let window = ui.window("ポップアップから捨てた欄", 420.0, 320.0)?;
    let below = ui.button("下")?;
    window.set_child(&below);
    let log = Log::default();
    // 通知先が捕まえている状態。解放されれば数が 1 へ戻る。
    let state = Rc::new(());
    let field = || -> Result<TextInput> {
        let field = ui.text_input("")?;
        let mut note = log.note("中");
        let state = state.clone();
        field.on_focus_change(move |focused| {
            let _ = &state;
            note(focused);
        });
        Ok(field)
    };
    let sheet = ui.sheet("シート")?;
    let popover = ui.popover()?;
    let (in_sheet, in_popover) = (field()?, field()?);
    let empty = [ui.label("空")?, ui.label("空")?];

    in_window(&window, || {
        focus(|| below.request_focus());
        sheet.set_child(&in_sheet);
        sheet.open();
        log.expect(&["中:true"], "シートを開く");
        sheet.close();
        log.expect(&["中:false"], "シートを閉じる");
        sheet.set_child(&empty[0]);
        drop(in_sheet);
        assert_eq!(Rc::strong_count(&state), 2, "シートから捨てた欄の通知先");

        popover.set_child(&in_popover);
        popover.open(&below);
        log.expect(&["中:true"], "ポップオーバーを開く");
        popover.close();
        log.expect(&["中:false"], "ポップオーバーを閉じる");
        popover.set_child(&empty[1]);
        drop(in_popover);
        assert_eq!(
            Rc::strong_count(&state),
            1,
            "ポップオーバーから捨てた欄の通知先"
        );
    })
}

/// A real Tab key moves between the fields of a sheet and of a popover, and they are told
/// (`SendInput`). It passes without checking when the window cannot come to the front.
pub(crate) fn tab_in_popups_tells_the_fields(ui: &Ui) -> Result<()> {
    let window = ui.window("Tab と on_focus_change", 420.0, 320.0)?;
    let below = ui.text_input("")?;
    window.set_child(&below);
    let log = Log::default();
    below.on_focus_change(log.note("下"));
    let sheet = ui.sheet("シート")?;
    sheet.set_child(&two_fields(ui, &log)?.0);
    let popover = ui.popover()?;
    popover.set_child(&two_fields(ui, &log)?.0);

    in_window(&window, || {
        if bring_to_front(&window).is_none() {
            return;
        }
        focus(|| below.request_focus());
        log.expect(&["下:true"], "下の欄に移す");

        sheet.open();
        log.expect(&["下:false", "1:true"], "シートを開く");
        // 欄 → 欄 → 「OK」ボタン → 先頭の欄。
        for expected in [&["1:false", "2:true"][..], &["2:false"], &["1:true"]] {
            if !type_keys(&[VK_TAB]) {
                return;
            }
            log.expect(expected, "シートの中の Tab");
        }
        sheet.close();
        log.expect(&["1:false", "下:true"], "シートを閉じる");

        popover.open(&below);
        log.expect(&["下:false", "1:true"], "ポップオーバーを開く");
        for expected in [["1:false", "2:true"], ["2:false", "1:true"]] {
            if !type_keys(&[VK_TAB]) {
                return;
            }
            log.expect(&expected, "ポップオーバーの中の Tab");
        }
        popover.close();
        log.expect(&["1:false", "下:true"], "ポップオーバーを閉じる");
    })
}
