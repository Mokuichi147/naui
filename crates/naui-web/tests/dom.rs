//! Behavior checks against the browser's real DOM.
//!
//! DOM events (`click` / `input` / `change`) are **actually fired** to check that
//! they reach Rust closures and that the browser-side state changes. Sizes and
//! positions are measured with the results of `getBoundingClientRect`.
//!
//! The Web backend does not draw widgets itself; it relies directly on browser
//! behavior (clicking a label checks the box, radios with the same `name` are
//! automatically exclusive, Flexbox lays out children). That can only be verified
//! in a browser, so `wasm_bindgen_test_configure!(run_in_browser)` puts the tests in
//! a real browser.
//!
//!   cargo test --target wasm32-unknown-unknown -p naui-web
//!
//! A driver (chromedriver / geckodriver) is required. If you do not have one
//! locally, setting `NO_HEADLESS=1` makes the runner print the URL it is listening
//! on, and opening it in any browser runs the same tests.

#![cfg(target_arch = "wasm32")]

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use naui_core::{
    Align, Bitmap, ButtonRole, Color, DialogButtons, DialogResponse, EventResponse, Gradient,
    GridCell, Key, KeyEvent, LayoutDirection, Length, ListItem, MenuItem, MenuSpec, Modifiers,
    NavItem, Orientation, Padding, Pane, Point, PointerButton, PointerPhase, PopupItem, Rect,
    Result, RichText, ScrollMetrics, SelectionMode, Shortcut, SidebarItem, SidebarSection, Sizing,
    TableColumn, TableRow, TextColor, TextRun, TextStyle, Theme, ToastPosition, ToastPriority,
    ToolbarIcon, ToolbarItem, TreeItem, WindowPlacement, WindowState, DEFAULT_SIDEBAR_WIDTH,
    ROW_WINDOW_OVERSCAN, ROW_WINDOW_THRESHOLD,
};
use naui_web::{run_for_test, ListRow, TableCells, TreeRow, Ui, WebWidgetExt, Widget};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_test::{wasm_bindgen_test, wasm_bindgen_test_configure};
use web_sys::{
    CanvasRenderingContext2d, Element, EventTarget, HtmlElement, HtmlInputElement,
    HtmlSelectElement, KeyboardEvent, KeyboardEventInit, MouseEvent, MouseEventInit, PointerEvent,
    PointerEventInit, WheelEvent, WheelEventInit,
};

wasm_bindgen_test_configure!(run_in_browser);

// ------------------------------------------------------------- 補助

/// Creates widgets and inspects them. Fails the test if building fails.
fn with_ui(build: impl FnOnce(&Ui) -> Result<()>) {
    run_for_test(build).expect("テスト用の UI を組み立てられませんでした");
}

/// A guard that lives only while placed in `<body>`.
///
/// Browsers do not lay out elements that are not in the document,
/// `getComputedStyle` returns empty values for them, and calling `click()` does not
/// fire `change` (only `checked` changes). Tests that look at positions, computed
/// styles and notifications place the element on the page first, just as a real
/// app does.
struct Mounted(Element);

impl Mounted {
    fn new(widget: &dyn Widget) -> Self {
        Self::new_element(&widget.native_element())
    }

    /// Places something that is not a [`Widget`] (a menu bar, for example).
    fn new_element(element: &Element) -> Self {
        body().append_child(element).expect("body への追加");
        Self(element.clone())
    }
}

impl Drop for Mounted {
    fn drop(&mut self) {
        self.0.remove();
    }
}

fn body() -> HtmlElement {
    web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.body())
        .expect("body")
}

/// Fires the same event the browser would.
fn dispatch(target: &EventTarget, kind: &str) {
    let event = web_sys::Event::new(kind).expect("イベントの生成");
    target.dispatch_event(&event).expect("イベントの配送");
}

/// Fires an Escape `keydown`. **The return value is whether the default action was
/// prevented** (`dispatchEvent` returns `false` when `preventDefault()` was
/// called).
fn press_escape(target: &EventTarget, composing: bool) -> bool {
    let init = KeyboardEventInit::new();
    init.set_key("Escape");
    init.set_bubbles(true);
    init.set_cancelable(true);
    init.set_is_composing(composing);
    let event = KeyboardEvent::new_with_keyboard_event_init_dict("keydown", &init)
        .expect("キーイベントの生成");
    !target.dispatch_event(&event).expect("イベントの配送")
}

/// Fires an Enter `keydown`. **The return value is whether the default action was
/// prevented.**
fn press_enter(target: &EventTarget, composing: bool) -> bool {
    let init = KeyboardEventInit::new();
    init.set_key("Enter");
    init.set_bubbles(true);
    init.set_cancelable(true);
    init.set_is_composing(composing);
    let event = KeyboardEvent::new_with_keyboard_event_init_dict("keydown", &init)
        .expect("キーイベントの生成");
    !target.dispatch_event(&event).expect("イベントの配送")
}

/// Fires a shortcut `keydown`. **The return value is whether the default action was
/// prevented.**
fn press_shortcut(target: &EventTarget, key: &str, ctrl: bool, shift: bool, alt: bool) -> bool {
    let init = KeyboardEventInit::new();
    init.set_key(key);
    init.set_bubbles(true);
    init.set_cancelable(true);
    init.set_ctrl_key(ctrl);
    init.set_shift_key(shift);
    init.set_alt_key(alt);
    let event = KeyboardEvent::new_with_keyboard_event_init_dict("keydown", &init)
        .expect("キーイベントの生成");
    !target.dispatch_event(&event).expect("イベントの配送")
}

/// The computed style (the result as interpreted by the browser).
fn computed(element: &Element, property: &str) -> String {
    web_sys::window()
        .expect("window")
        .get_computed_style(element)
        .expect("算出スタイルの取得")
        .expect("算出スタイル")
        .get_property_value(property)
        .expect("プロパティの取得")
}

/// The first `<input>` inside the element.
fn first_input(element: &Element) -> HtmlInputElement {
    element
        .query_selector("input")
        .expect("input の検索")
        .expect("input が見つかりません")
        .unchecked_into()
}

/// Waits for the next paint. `ResizeObserver` is called after layout, so it has
/// arrived after waiting two frames.
async fn next_frames() {
    for _ in 0..2 {
        let promise = js_sys::Promise::new(&mut |resolve, _reject| {
            web_sys::window()
                .expect("window")
                .request_animation_frame(&resolve)
                .expect("requestAnimationFrame");
        });
        wasm_bindgen_futures::JsFuture::from(promise)
            .await
            .expect("フレーム待ち");
    }
}

// ------------------------------------------------------------- Button

#[wasm_bindgen_test]
fn button_click_reaches_the_closure() {
    with_ui(|ui| {
        let count = Rc::new(Cell::new(0));
        let button = ui.button("押す")?;
        button.on_click({
            let count = count.clone();
            move || count.set(count.get() + 1)
        });
        let _mounted = Mounted::new(&button);

        button.click();
        assert_eq!(count.get(), 1, "click() が通知されていません");

        // ブラウザ側から押しても同じ。
        let element: HtmlElement = button.native_element().unchecked_into();
        element.click();
        assert_eq!(count.get(), 2, "DOM のクリックが通知されていません");
        Ok(())
    });
}

/// `click` on the widgets notifies as the user's click does, on the spot, and does
/// nothing while disabled. It works before the widget is placed in the page, where
/// the browser does not fire `change` for `click()` on a check box.
#[wasm_bindgen_test]
fn clicks_notify_like_the_user() {
    with_ui(|ui| {
        let button = ui.button("押す")?;
        let clicks = Rc::new(Cell::new(0));
        button.on_click({
            let clicks = clicks.clone();
            move || clicks.set(clicks.get() + 1)
        });
        button.click();
        assert_eq!(clicks.get(), 1, "ボタン");
        button.set_enabled(false);
        button.click();
        assert_eq!(clicks.get(), 1, "無効なボタンは押せない");

        for mounted in [false, true] {
            let checkbox = ui.checkbox("同意")?;
            let _mounted = mounted.then(|| Mounted::new(&checkbox));
            let checks = Rc::new(RefCell::new(Vec::new()));
            checkbox.on_toggle({
                let checks = checks.clone();
                move |checked| checks.borrow_mut().push(checked)
            });
            checkbox.click();
            assert!(checkbox.is_checked());
            checkbox.click();
            assert!(!checkbox.is_checked());
            checkbox.set_enabled(false);
            checkbox.click();
            assert!(!checkbox.is_checked(), "無効なチェックボックスは変わらない");
            assert_eq!(
                *checks.borrow(),
                [true, false],
                "ページに置いたか: {mounted}"
            );

            let toggle = ui.toggle("通知")?;
            let _mounted = mounted.then(|| Mounted::new(&toggle));
            let switches = Rc::new(RefCell::new(Vec::new()));
            toggle.on_toggle({
                let switches = switches.clone();
                move |on| switches.borrow_mut().push(on)
            });
            toggle.click();
            assert!(toggle.is_on());
            toggle.set_enabled(false);
            toggle.click();
            assert!(toggle.is_on(), "無効なスイッチは変わらない");
            assert_eq!(*switches.borrow(), [true], "ページに置いたか: {mounted}");
        }

        // `toggle` イベントを待たずに、その場で通知する。
        let expander = ui.expander("詳細")?;
        let _mounted = Mounted::new(&expander);
        let expansions = Rc::new(RefCell::new(Vec::new()));
        expander.on_toggle({
            let expansions = expansions.clone();
            move |expanded| expansions.borrow_mut().push(expanded)
        });
        expander.click();
        assert!(expander.is_expanded());
        expander.click();
        assert!(!expander.is_expanded());
        expander.set_enabled(false);
        expander.click();
        assert!(!expander.is_expanded(), "無効な見出しは開かない");
        assert_eq!(*expansions.borrow(), [true, false]);

        // 行き先があっても、click はページを離れずに通知だけする。
        let link = ui.link("naui", "https://example.com/")?;
        let _mounted = Mounted::new(&link);
        let follows = Rc::new(Cell::new(0));
        link.on_click({
            let follows = follows.clone();
            move || follows.set(follows.get() + 1)
        });
        link.click();
        assert_eq!(follows.get(), 1, "リンク");
        link.set_enabled(false);
        link.click();
        assert_eq!(follows.get(), 1, "無効なリンクは押せない");
        Ok(())
    });
}

/// The `toggle` the browser fires later for an `Expander::click` is not reported a
/// second time.
#[wasm_bindgen_test]
async fn expander_click_notifies_once() {
    let mut kept = None;
    with_ui(|ui| {
        let expander = ui.expander("詳細")?;
        let seen = Rc::new(RefCell::new(Vec::new()));
        expander.on_toggle({
            let seen = seen.clone();
            move |expanded| seen.borrow_mut().push(expanded)
        });
        kept = Some((Mounted::new(&expander), expander, seen));
        Ok(())
    });
    let (_mounted, expander, seen) = kept.expect("組み立て");
    expander.click();
    next_frames().await;
    assert_eq!(*seen.borrow(), [true], "後から届く toggle を数えない");
}

#[wasm_bindgen_test]
fn button_on_click_replaces_the_previous_closure() {
    with_ui(|ui| {
        let first = Rc::new(Cell::new(0));
        let second = Rc::new(Cell::new(0));
        let button = ui.button("押す")?;
        button.on_click({
            let first = first.clone();
            move || first.set(first.get() + 1)
        });
        button.on_click({
            let second = second.clone();
            move || second.set(second.get() + 1)
        });
        let _mounted = Mounted::new(&button);

        button.click();
        assert_eq!(first.get(), 0, "古い購読が外れていません");
        assert_eq!(second.get(), 1);
        Ok(())
    });
}

#[wasm_bindgen_test]
fn button_disabled_does_not_notify() {
    with_ui(|ui| {
        let count = Rc::new(Cell::new(0));
        let button = ui.button("押す")?;
        button.on_click({
            let count = count.clone();
            move || count.set(count.get() + 1)
        });
        button.set_enabled(false);
        let _mounted = Mounted::new(&button);

        button.click();
        assert_eq!(count.get(), 0, "無効な <button> が押せています");
        Ok(())
    });
}

// ----------------------------------------------------------- Checkbox

#[wasm_bindgen_test]
fn checkbox_toggles_and_notifies() {
    with_ui(|ui| {
        let seen = Rc::new(Cell::new(None));
        let checkbox = ui.checkbox("同意する")?;
        checkbox.on_toggle({
            let seen = seen.clone();
            move |on| seen.set(Some(on))
        });
        let _mounted = Mounted::new(&checkbox);

        assert!(!checkbox.is_checked());
        checkbox.click();
        assert!(checkbox.is_checked());
        assert_eq!(seen.get(), Some(true));

        checkbox.click();
        assert!(!checkbox.is_checked());
        assert_eq!(seen.get(), Some(false));
        Ok(())
    });
}

#[wasm_bindgen_test]
fn checkbox_set_is_silent() {
    with_ui(|ui| {
        let seen = Rc::new(Cell::new(None));
        let checkbox = ui.checkbox("同意する")?;
        checkbox.on_toggle({
            let seen = seen.clone();
            move |on| seen.set(Some(on))
        });
        let _mounted = Mounted::new(&checkbox);

        checkbox.set_checked(true);
        assert!(checkbox.is_checked());
        assert_eq!(seen.get(), None, "set_checked が通知しています");
        Ok(())
    });
}

#[wasm_bindgen_test]
fn checkbox_label_click_toggles_the_box() {
    with_ui(|ui| {
        let seen = Rc::new(Cell::new(None));
        let checkbox = ui.checkbox("同意する")?;
        checkbox.on_toggle({
            let seen = seen.clone();
            move |on| seen.set(Some(on))
        });
        let mounted = Mounted::new(&checkbox);

        // 文字の側を押しても入る。この結び付けはブラウザが `<label>` に対して
        // 行うもので、naui は何もしていない。
        let label: HtmlElement = mounted.0.clone().unchecked_into();
        label.click();
        assert!(checkbox.is_checked(), "ラベルのクリックが届いていません");
        assert_eq!(seen.get(), Some(true));
        Ok(())
    });
}

// ------------------------------------------------------------- Toggle

#[wasm_bindgen_test]
fn toggle_switches_and_notifies() {
    with_ui(|ui| {
        let seen = Rc::new(Cell::new(None));
        let toggle = ui.toggle("通知")?;
        toggle.on_toggle({
            let seen = seen.clone();
            move |on| seen.set(Some(on))
        });
        let _mounted = Mounted::new(&toggle);

        assert!(!toggle.is_on());
        toggle.click();
        assert!(toggle.is_on());
        assert_eq!(seen.get(), Some(true));

        // ブラウザが未対応でもスイッチとして読み上げられるようにしてある。
        let input = toggle.native_switch();
        assert_eq!(input.get_attribute("role").as_deref(), Some("switch"));
        Ok(())
    });
}

#[wasm_bindgen_test]
fn toggle_set_is_silent() {
    with_ui(|ui| {
        let seen = Rc::new(Cell::new(None));
        let toggle = ui.toggle("通知")?;
        toggle.on_toggle({
            let seen = seen.clone();
            move |on| seen.set(Some(on))
        });
        let _mounted = Mounted::new(&toggle);

        toggle.set_on(true);
        assert!(toggle.is_on());
        assert_eq!(seen.get(), None, "set_on が通知しています");
        Ok(())
    });
}

// ---------------------------------------------------------- TextInput

#[wasm_bindgen_test]
fn text_input_round_trips_japanese() {
    with_ui(|ui| {
        let input = ui.text_input("はじめの値")?;
        assert_eq!(input.text(), "はじめの値");

        input.set_text("日本語のテキスト");
        let native: HtmlInputElement = input.native_element().unchecked_into();
        assert_eq!(native.value(), "日本語のテキスト");
        assert_eq!(input.text(), "日本語のテキスト");
        Ok(())
    });
}

#[wasm_bindgen_test]
fn text_input_notifies_while_typing() {
    with_ui(|ui| {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let input = ui.text_input("")?;
        input.on_change({
            let seen = seen.clone();
            move |text| seen.borrow_mut().push(text.to_string())
        });
        let _mounted = Mounted::new(&input);

        // 打鍵と同じ経路 (`input` イベント) を通す。
        let native: HtmlInputElement = input.native_element().unchecked_into();
        for text in ["あ", "あい", "あいう"] {
            native.set_value(text);
            dispatch(native.as_ref(), "input");
        }
        assert_eq!(*seen.borrow(), vec!["あ", "あい", "あいう"]);

        // set_text は通知しない。
        input.set_text("差し替え");
        assert_eq!(seen.borrow().len(), 3, "set_text が通知しています");
        Ok(())
    });
}

#[wasm_bindgen_test]
fn password_input_hides_what_is_typed() {
    with_ui(|ui| {
        let input = ui.password_input()?;
        let native: HtmlInputElement = input.native_element().unchecked_into();
        assert_eq!(native.type_(), "password");

        input.set_text("ひみつ");
        assert_eq!(input.text(), "ひみつ");
        Ok(())
    });
}

#[wasm_bindgen_test]
fn text_area_keeps_line_breaks() {
    with_ui(|ui| {
        let area = ui.text_area("1 行目\n2 行目")?;
        assert_eq!(area.text(), "1 行目\n2 行目");

        area.set_text("上\n中\n下");
        assert_eq!(area.text(), "上\n中\n下");
        Ok(())
    });
}

// ------------------------------------------------------------- Slider

#[wasm_bindgen_test]
fn slider_clamps_and_keeps_fractions() {
    with_ui(|ui| {
        let slider = ui.slider(0.0, 10.0)?;

        slider.set_value(20.0);
        assert_eq!(slider.value(), 10.0, "上限でクランプされていません");
        slider.set_value(-5.0);
        assert_eq!(slider.value(), 0.0, "下限でクランプされていません");

        // `<input type="range">` の既定の刻みは 1。連続値を扱えるよう
        // 細かくしてあることを、ブラウザの丸め結果で確かめる。
        slider.set_value(2.5);
        assert_eq!(slider.value(), 2.5);
        Ok(())
    });
}

#[wasm_bindgen_test]
fn slider_notifies_while_dragging() {
    with_ui(|ui| {
        let seen = Rc::new(Cell::new(None));
        let slider = ui.slider(0.0, 10.0)?;
        slider.on_change({
            let seen = seen.clone();
            move |value| seen.set(Some(value))
        });
        let _mounted = Mounted::new(&slider);

        let native: HtmlInputElement = slider.native_element().unchecked_into();
        native.set_value("7.5");
        dispatch(native.as_ref(), "input");
        assert_eq!(seen.get(), Some(7.5));
        assert_eq!(slider.value(), 7.5);
        Ok(())
    });
}

#[wasm_bindgen_test]
fn progress_clamps_to_the_unit_range() {
    with_ui(|ui| {
        let progress = ui.progress_bar()?;
        assert_eq!(progress.value(), 0.0);

        progress.set_value(0.25);
        assert_eq!(progress.value(), 0.25);
        progress.set_value(2.0);
        assert_eq!(progress.value(), 1.0);
        progress.set_value(-1.0);
        assert_eq!(progress.value(), 0.0);
        Ok(())
    });
}

// ----------------------------------------------------------- ComboBox

#[wasm_bindgen_test]
fn combo_box_starts_unselected() {
    with_ui(|ui| {
        let combo = ui.combo_box()?;
        combo.set_items(&["赤", "青", "緑"]);

        // `<select>` は既定で最初の `<option>` を選ぶ。naui は 4 環境で
        // 「作った直後は未選択」にそろえているので、そこを確かめる。
        assert_eq!(combo.len(), 3);
        assert_eq!(combo.selected(), None, "ブラウザの自動選択が残っています");
        Ok(())
    });
}

#[wasm_bindgen_test]
fn combo_box_change_event_notifies() {
    with_ui(|ui| {
        let seen = Rc::new(Cell::new(None));
        let combo = ui.combo_box()?;
        combo.set_items(&["赤", "青", "緑"]);
        combo.on_select({
            let seen = seen.clone();
            move |index| seen.set(Some(index))
        });
        let _mounted = Mounted::new(&combo);

        // 利用者が選んだときと同じ経路。
        let native: HtmlSelectElement = combo.native_element().unchecked_into();
        native.set_selected_index(1);
        dispatch(native.as_ref(), "change");
        assert_eq!(seen.get(), Some(1));
        assert_eq!(combo.selected(), Some(1));

        // set_selected は通知しない。
        combo.set_selected(2);
        assert_eq!(combo.selected(), Some(2));
        assert_eq!(seen.get(), Some(1), "set_selected が通知しています");
        Ok(())
    });
}

// --------------------------------------------------------- RadioGroup

#[wasm_bindgen_test]
fn radio_group_is_exclusive_in_the_browser() {
    with_ui(|ui| {
        let radio = ui.radio_group()?;
        radio.set_items(&["小", "中", "大"]);
        let _mounted = Mounted::new(&radio);

        assert_eq!(radio.selected(), None);
        radio.set_selected(0);
        assert_eq!(radio.selected(), Some(0));

        // 排他は naui ではなくブラウザが行う (同じ `name` を共有している)。
        radio.set_selected(2);
        assert_eq!(radio.selected(), Some(2), "前の選択が外れていません");
        Ok(())
    });
}

#[wasm_bindgen_test]
fn radio_group_notifies_the_clicked_index() {
    with_ui(|ui| {
        let seen = Rc::new(Cell::new(None));
        let radio = ui.radio_group()?;
        radio.set_items(&["小", "中", "大"]);
        radio.on_select({
            let seen = seen.clone();
            move |index| seen.set(Some(index))
        });
        let mounted = Mounted::new(&radio);

        // 2 番目のラジオをブラウザ側から押す。
        let second: HtmlElement = mounted
            .0
            .query_selector("label:nth-of-type(2) input")
            .expect("2 番目のラジオの検索")
            .expect("2 番目のラジオが見つかりません")
            .unchecked_into();
        second.click();
        assert_eq!(seen.get(), Some(1));
        assert_eq!(radio.selected(), Some(1));
        Ok(())
    });
}

// -------------------------------------------------------- ColorPicker

/// The day buttons of a calendar's table, in order.
fn calendar_days(calendar: &naui_web::Calendar) -> Vec<HtmlElement> {
    let list = calendar
        .native_table()
        .query_selector_all("tbody button[data-day]")
        .expect("日のボタン");
    (0..list.length())
        .filter_map(|i| list.item(i))
        .map(|node| node.unchecked_into())
        .collect()
}

/// The column (0..7) of a day's button in the table.
fn calendar_column(calendar: &naui_web::Calendar, day: u8) -> u32 {
    let button = calendar
        .native_table()
        .query_selector(&format!("button[data-day=\"{day}\"]"))
        .ok()
        .flatten()
        .expect("日のボタン");
    let cell = button.parent_element().expect("td");
    let mut column = 0;
    let mut previous = cell.previous_element_sibling();
    while let Some(sibling) = previous {
        column += 1;
        previous = sibling.previous_element_sibling();
    }
    column
}

/// The selected day: the button with `aria-pressed="true"`, its number in `<mark>`.
fn calendar_selected_day(calendar: &naui_web::Calendar) -> Option<String> {
    let button = calendar
        .native_table()
        .query_selector("button[aria-pressed=\"true\"]")
        .ok()
        .flatten()?;
    let mark = button.query_selector("mark").ok().flatten()?;
    button
        .get_attribute("data-day")
        .filter(|_| mark.text_content().is_some())
}

#[wasm_bindgen_test]
fn calendar_lays_out_the_month_with_dom_parts() {
    with_ui(|ui| {
        let calendar = ui.calendar()?;
        let _mounted = Mounted::new(&calendar);
        assert!(calendar.value().is_valid(), "初期値は現在日時");
        calendar.set_value(naui_core::DateTime::new(2026, 11, 22, 9, 30));

        // 6 週 × 7 日の表に、その月の日だけボタンが入る。
        let table = calendar.native_table();
        assert_eq!(table.query_selector_all("tbody tr").unwrap().length(), 6);
        assert_eq!(table.query_selector_all("tbody td").unwrap().length(), 42);
        assert_eq!(table.query_selector_all("thead th").unwrap().length(), 7);
        assert_eq!(calendar_days(&calendar).len(), 30);
        assert_eq!(calendar_selected_day(&calendar).as_deref(), Some("22"));
        assert_eq!(
            table
                .query_selector_all("button[aria-pressed=\"true\"]")
                .unwrap()
                .length(),
            1
        );
        // 見出しと読み上げ名は Intl で書く。
        let (previous, next) = calendar.native_month_buttons();
        let heading = previous.next_element_sibling().expect("見出し");
        assert!(!heading.text_content().unwrap_or_default().is_empty());
        assert!(previous.get_attribute("aria-label").is_some());
        assert!(next.get_attribute("aria-label").is_some());
        // 2026-11-01 は日曜日、11-04 は水曜日。週の始まりにかかわらず 3 列ずれる。
        assert_eq!(
            (calendar_column(&calendar, 4) + 7 - calendar_column(&calendar, 1)) % 7,
            3
        );
        // Tab で止まるのは選んだ日だけ。
        let stops: Vec<_> = calendar_days(&calendar)
            .into_iter()
            .filter(|button| button.tab_index() == 0)
            .collect();
        assert_eq!(stops.len(), 1);
        assert_eq!(stops[0].get_attribute("data-day").as_deref(), Some("22"));
        // 日の数字だけを書く (日本語の「22日」のような語は付けない)。
        let number = stops[0].text_content().unwrap_or_default();
        assert!(
            !number.is_empty() && number.chars().all(char::is_numeric),
            "日の数字だけ: {number}"
        );
        // 2026 年 11 月は 5 週で終わるが、6 週目も同じ高さを取る。
        let rows = table.query_selector_all("tbody tr").unwrap();
        let height = |i: u32| {
            rows.item(i)
                .unwrap()
                .unchecked_into::<Element>()
                .get_bounding_client_rect()
                .height()
        };
        assert!(height(0) > 0.0);
        assert_eq!(height(5), height(0), "日の無い週も同じ高さ");
        // 見た目は付けない (ボタンの幅だけ)。
        assert_eq!(computed(&stops[0], "background-color"), {
            let plain = calendar_days(&calendar)[0].clone();
            computed(&plain, "background-color")
        });
        Ok(())
    });
}

#[wasm_bindgen_test]
fn calendar_pick_and_clicks_notify_like_the_user() {
    with_ui(|ui| {
        use naui_core::DateTime;
        let calendar = ui.calendar()?;
        let _mounted = Mounted::new(&calendar);
        calendar.set_value(DateTime::new(2026, 8, 22, 9, 30));
        let seen = Rc::new(RefCell::new(Vec::new()));
        calendar.on_change({
            let seen = seen.clone();
            move |value| seen.borrow_mut().push(value)
        });

        calendar.set_value(DateTime::new(2026, 11, 31, 9, 30));
        assert_eq!(
            calendar.value(),
            DateTime::new(2026, 11, 30, 9, 30),
            "丸める"
        );
        assert!(seen.borrow().is_empty(), "set_value は通知しない");

        // 日のボタンを押すと、時刻はそのままで日付だけ変わる。
        let third = calendar_days(&calendar)[2].clone();
        third.click();
        assert_eq!(calendar.value(), DateTime::new(2026, 11, 3, 9, 30));
        assert_eq!(calendar_selected_day(&calendar).as_deref(), Some("3"));

        calendar.pick(DateTime::new(2027, 1, 5, 18, 0));
        assert_eq!(calendar.value(), DateTime::new(2027, 1, 5, 9, 30));
        assert_eq!(calendar_selected_day(&calendar).as_deref(), Some("5"));
        calendar.pick(DateTime::date(2027, 1, 5));
        assert_eq!(
            *seen.borrow(),
            vec![
                DateTime::new(2026, 11, 3, 9, 30),
                DateTime::new(2027, 1, 5, 9, 30)
            ],
            "選ばれている日なら通知しない"
        );

        calendar.set_enabled(false);
        assert!(calendar_days(&calendar)
            .iter()
            .all(|button| button.has_attribute("disabled")));
        calendar.pick(DateTime::date(2027, 1, 9));
        assert_eq!(calendar.value(), DateTime::new(2027, 1, 5, 9, 30));
        assert_eq!(seen.borrow().len(), 2, "無効なら何もしない");

        // 通知の中で同じカレンダーを触っても二重借用にならない。
        calendar.set_enabled(true);
        calendar.on_change({
            let calendar = calendar.clone();
            let seen = seen.clone();
            move |value| {
                seen.borrow_mut().push(value);
                calendar.set_value(DateTime::date(2030, 1, 1));
                calendar.on_change(|_| {});
            }
        });
        calendar.pick(DateTime::date(2027, 1, 9));
        assert_eq!(seen.borrow().len(), 3);
        assert_eq!(calendar.value(), DateTime::date(2030, 1, 1));
        Ok(())
    });
}

#[wasm_bindgen_test]
fn calendar_month_buttons_and_range() {
    with_ui(|ui| {
        use naui_core::DateTime;
        let calendar = ui.calendar()?;
        let _mounted = Mounted::new(&calendar);
        calendar.set_value(DateTime::new(2026, 6, 15, 9, 30));
        let seen = Rc::new(RefCell::new(Vec::new()));
        calendar.on_change({
            let seen = seen.clone();
            move |value| seen.borrow_mut().push(value)
        });

        // 月のボタンは別の月を見せるだけで、選んだ日は動かない。
        let (previous, next) = calendar.native_month_buttons();
        next.click();
        assert_eq!(calendar_days(&calendar).len(), 31, "7 月");
        assert_eq!(calendar_selected_day(&calendar), None);
        assert_eq!(calendar.value(), DateTime::new(2026, 6, 15, 9, 30));
        // 選んだ日が無い月でも Tab で入れる。
        assert_eq!(
            calendar_days(&calendar)
                .iter()
                .filter(|button| button.tab_index() == 0)
                .count(),
            1
        );
        previous.click();
        assert_eq!(calendar_selected_day(&calendar).as_deref(), Some("15"));
        assert!(seen.borrow().is_empty());

        calendar.set_range(
            Some(DateTime::new(2026, 6, 10, 12, 0)),
            Some(DateTime::new(2026, 6, 20, 12, 0)),
        );
        // 範囲の外の日と、範囲の外の月へのボタンは押せない。
        let enabled: Vec<String> = calendar_days(&calendar)
            .iter()
            .filter(|button| !button.has_attribute("disabled"))
            .filter_map(|button| button.get_attribute("data-day"))
            .collect();
        assert_eq!(enabled.first().map(String::as_str), Some("10"));
        assert_eq!(enabled.last().map(String::as_str), Some("20"));
        assert_eq!(enabled.len(), 11);
        assert!(previous.disabled() && next.disabled());

        // 端の日は値の時刻にかかわらず選べ、外を渡すと端で止まる。
        calendar.pick(DateTime::date(2026, 6, 20));
        assert_eq!(calendar.value(), DateTime::new(2026, 6, 20, 9, 30));
        calendar.pick(DateTime::date(2026, 1, 1));
        assert_eq!(calendar.value(), DateTime::new(2026, 6, 10, 9, 30));
        assert_eq!(seen.borrow().len(), 2);
        calendar.set_value(DateTime::date(2030, 1, 1));
        assert_eq!(
            calendar.value(),
            DateTime::date(2026, 6, 20),
            "通知せずに端へ"
        );
        assert_eq!(seen.borrow().len(), 2);

        calendar.set_range(None, None);
        assert!(!previous.disabled() && !next.disabled());
        assert_eq!(
            calendar_days(&calendar)
                .iter()
                .filter(|button| button.has_attribute("disabled"))
                .count(),
            0
        );
        Ok(())
    });
}

#[wasm_bindgen_test]
fn calendar_arrow_keys_move_the_selection() {
    with_ui(|ui| {
        use naui_core::DateTime;
        let calendar = ui.calendar()?;
        let _mounted = Mounted::new(&calendar);
        calendar.set_value(DateTime::new(2026, 11, 30, 9, 30));
        let seen = Rc::new(RefCell::new(Vec::new()));
        calendar.on_change({
            let seen = seen.clone();
            move |value| seen.borrow_mut().push(value)
        });
        let selected_button = |calendar: &naui_web::Calendar| -> EventTarget {
            calendar
                .native_table()
                .query_selector("button[aria-pressed=\"true\"]")
                .ok()
                .flatten()
                .expect("選んだ日")
                .unchecked_into()
        };

        // 本物のキーはフォーカスのある日にだけ届くので、先に選んだ日へ置く。
        selected_button(&calendar)
            .unchecked_into::<HtmlElement>()
            .focus()
            .unwrap();
        // 月をまたいで動き、フォーカスも新しい日へ移る。
        assert!(press_shortcut(
            &selected_button(&calendar),
            "ArrowRight",
            false,
            false,
            false
        ));
        assert_eq!(calendar.value(), DateTime::new(2026, 12, 1, 9, 30));
        let focused = web_sys::window()
            .and_then(|w| w.document())
            .and_then(|d| d.active_element())
            .and_then(|e| e.get_attribute("data-day"));
        assert_eq!(focused.as_deref(), Some("1"), "フォーカスが移る");
        press_shortcut(&selected_button(&calendar), "ArrowUp", false, false, false);
        assert_eq!(calendar.value(), DateTime::new(2026, 11, 24, 9, 30));
        press_shortcut(&selected_button(&calendar), "PageDown", false, false, false);
        assert_eq!(calendar.value(), DateTime::new(2026, 12, 24, 9, 30));
        press_shortcut(
            &selected_button(&calendar),
            "ArrowLeft",
            false,
            false,
            false,
        );
        assert_eq!(calendar.value(), DateTime::new(2026, 12, 23, 9, 30));
        assert_eq!(seen.borrow().len(), 4);

        // 日のボタンは作り直されるが、押した日にフォーカスがあれば新しい日へ移る。
        // 通知の中で値を変えても同じ (表の外のフォーカスは奪わない)。
        let active_day = || {
            web_sys::window()
                .and_then(|w| w.document())
                .and_then(|d| d.active_element())
                .and_then(|e| e.get_attribute("data-day"))
        };
        let tenth = calendar
            .native_table()
            .query_selector("button[data-day=\"10\"]")
            .ok()
            .flatten()
            .expect("10 日")
            .unchecked_into::<HtmlElement>();
        tenth.focus().unwrap();
        tenth.click();
        assert_eq!(calendar.value(), DateTime::new(2026, 12, 10, 9, 30));
        assert_eq!(
            active_day().as_deref(),
            Some("10"),
            "押した日にフォーカスが残る"
        );
        calendar.on_change({
            let calendar = calendar.clone();
            move |_| calendar.set_value(DateTime::new(2026, 12, 23, 9, 30))
        });
        press_shortcut(
            &selected_button(&calendar),
            "ArrowDown",
            false,
            false,
            false,
        );
        assert_eq!(calendar.value(), DateTime::new(2026, 12, 23, 9, 30));
        assert_eq!(
            active_day().as_deref(),
            Some("23"),
            "通知の中で変えた日へ移る"
        );
        calendar.on_change({
            let seen = seen.clone();
            move |value| seen.borrow_mut().push(value)
        });
        seen.borrow_mut().truncate(4);
        // 表の外にフォーカスがあるときの pick は、フォーカスを奪わない。
        let (_, next) = calendar.native_month_buttons();
        next.focus().unwrap();
        calendar.pick(DateTime::date(2026, 12, 2));
        assert_eq!(
            web_sys::window()
                .and_then(|w| w.document())
                .and_then(|d| d.active_element()),
            Some(next.clone().unchecked_into::<Element>())
        );
        calendar.set_value(DateTime::new(2026, 12, 23, 9, 30));
        seen.borrow_mut().truncate(4);

        // 右から左の配置では左右が入れ替わる。
        let _ = calendar.native_element().set_attribute("dir", "rtl");
        press_shortcut(
            &selected_button(&calendar),
            "ArrowLeft",
            false,
            false,
            false,
        );
        assert_eq!(calendar.value(), DateTime::new(2026, 12, 24, 9, 30));

        // 範囲の端より先へは動かない。
        calendar.set_range(None, Some(DateTime::date(2026, 12, 24)));
        press_shortcut(
            &selected_button(&calendar),
            "ArrowDown",
            false,
            false,
            false,
        );
        assert_eq!(calendar.value(), DateTime::new(2026, 12, 24, 9, 30));
        assert_eq!(seen.borrow().len(), 5);

        // 修飾キー付きと、関係の無いキーは受け取らない。
        assert!(!press_shortcut(
            &selected_button(&calendar),
            "ArrowUp",
            true,
            false,
            false
        ));
        assert!(!press_shortcut(
            &selected_button(&calendar),
            "a",
            false,
            false,
            false
        ));
        assert_eq!(seen.borrow().len(), 5);
        Ok(())
    });
}

#[wasm_bindgen_test]
fn color_picker_round_trips() {
    with_ui(|ui| {
        let seen = Rc::new(Cell::new(None));
        let picker = ui.color_picker()?;
        picker.on_change({
            let seen = seen.clone();
            move |color| seen.set(Some(color))
        });
        let _mounted = Mounted::new(&picker);

        assert_eq!(picker.value(), Color::BLACK);
        picker.set_value(Color::rgb(0x12, 0x34, 0x56));
        assert_eq!(picker.value(), Color::rgb(0x12, 0x34, 0x56));
        assert_eq!(seen.get(), None, "set_value が通知しています");

        // 色を選び終えたときと同じ経路 (`change`)。
        let native = picker.native_input();
        native.set_value("#ff8800");
        dispatch(native.as_ref(), "change");
        assert_eq!(seen.get(), Some(Color::rgb(0xff, 0x88, 0x00)));
        Ok(())
    });
}

// ------------------------------------------------------------- Canvas

/// The drawing surface is a `<canvas>`, and the commands recorded by `on_draw` are
/// painted with the 2D context. The backing pixel count matches the CSS size ×
/// `devicePixelRatio`, and coordinates can be passed in CSS pixels as is. Pixels are
/// read with `getImageData`.
#[wasm_bindgen_test]
fn canvas_paints_recorded_commands() {
    with_ui(|ui| {
        let canvas = ui.canvas()?;
        canvas.set_sizing(
            Sizing::new()
                .width(Length::Fixed(120.0))
                .height(Length::Fixed(80.0)),
        );
        let sizes = Rc::new(RefCell::new(Vec::new()));
        canvas.on_draw({
            let sizes = sizes.clone();
            move |painter| {
                sizes.borrow_mut().push((painter.width(), painter.height()));
                painter.fill_rect(painter.bounds(), Color::WHITE);
                painter.fill_rect(Rect::new(10.0, 10.0, 40.0, 20.0), Color::rgb(0xff, 0, 0));
                painter.set_text_align(Align::End);
                painter.text("naui", Point::new(110.0, 50.0), 12.0, Color::BLACK);
            }
        });
        let _mounted = Mounted::new(&canvas);
        canvas.draw_for_test();

        assert_eq!(
            *sizes.borrow(),
            vec![(120.0, 80.0)],
            "CSS の大きさで呼ばれること"
        );
        let native = canvas.native_canvas();
        let ratio = web_sys::window().expect("window").device_pixel_ratio();
        assert_eq!(
            f64::from(native.width()),
            (120.0 * ratio).round(),
            "裏の画素数は倍率ぶん増えること"
        );

        let context: CanvasRenderingContext2d = native
            .get_context("2d")
            .expect("2D コンテキスト")
            .expect("2D コンテキスト")
            .unchecked_into();
        let read = |x: f64, y: f64| -> (u8, u8, u8, u8) {
            let data = context
                .get_image_data((x * ratio).floor(), (y * ratio).floor(), 1.0, 1.0)
                .expect("画素の読み出し")
                .data();
            (data[0], data[1], data[2], data[3])
        };
        assert_eq!(read(20.0, 15.0), (255, 0, 0, 255), "矩形の中は赤いこと");
        assert_eq!(read(80.0, 60.0), (255, 255, 255, 255), "矩形の外は白いこと");

        // 右寄せの文字は x=110 より左にだけ描かれる。
        let dark = |x: f64, y: f64| {
            let (r, g, b, _) = read(x, y);
            u32::from(r) + u32::from(g) + u32::from(b) < 600
        };
        let found = (85..110).any(|x| (50..64).any(|y| dark(f64::from(x), f64::from(y))));
        assert!(found, "文字が右寄せで描かれていること");
        assert!(
            (50..64).all(|y| !dark(114.0, f64::from(y))),
            "右端より右には描かないこと"
        );
        Ok(())
    });
}

/// `Painter::text`'s `at.y` is the top of the em box, as on the other platforms:
/// the baseline of an "H" 40 high drawn from y = 10 comes about 0.8 × 40 lower,
/// the font's ascent over its ascent plus descent.
#[wasm_bindgen_test]
fn canvas_text_top_is_the_em_box() {
    with_ui(|ui| {
        let canvas = ui.canvas()?;
        canvas.set_sizing(
            Sizing::new()
                .width(Length::Fixed(120.0))
                .height(Length::Fixed(80.0)),
        );
        canvas.on_draw(|painter| {
            painter.fill_rect(painter.bounds(), Color::WHITE);
            painter.text("H", Point::new(10.0, 10.0), 40.0, Color::BLACK);
        });
        let _mounted = Mounted::new(&canvas);
        canvas.draw_for_test();

        let native = canvas.native_canvas();
        let (width, height) = (native.width(), native.height());
        let ratio = f64::from(width) / 120.0;
        let context: CanvasRenderingContext2d = native
            .get_context("2d")
            .expect("2D コンテキスト")
            .expect("2D コンテキスト")
            .unchecked_into();
        let data = context
            .get_image_data(0.0, 0.0, f64::from(width), f64::from(height))
            .expect("画素の読み出し")
            .data();
        let dark = |x: u32, y: u32| {
            let i = ((y * width + x) * 4) as usize;
            u32::from(data[i]) + u32::from(data[i + 1]) + u32::from(data[i + 2]) < 384
        };
        let inked: Vec<u32> = (0..height)
            .filter(|&y| (0..width).any(|x| dark(x, y)))
            .collect();
        let top = f64::from(inked[0]) / ratio;
        let baseline = f64::from(inked[inked.len() - 1] + 1) / ratio;
        let depth = baseline - 10.0;
        assert!(
            (28.8..=35.2).contains(&depth),
            "baseline は em box の上端から大きさの 0.8 倍ほど下: 上端から {depth} (H は {top}..{baseline})"
        );
        assert!(top >= 9.0, "H の上は em box の中: {top}");
        Ok(())
    });
}

/// 4 x 4 RGBA pixels: the top two rows red, the bottom two blue.
fn two_bands() -> Vec<u8> {
    (0..16)
        .flat_map(|i| {
            if i < 8 {
                [255, 0, 0, 255]
            } else {
                [0, 0, 255, 255]
            }
        })
        .collect()
}

// ------------------------------------------------------------- NativeHost

/// A `<canvas>` made outside naui, as a drawing crate makes one.
fn foreign_canvas() -> Element {
    web_sys::window()
        .and_then(|w| w.document())
        .expect("document")
        .create_element("canvas")
        .expect("canvas")
}

#[wasm_bindgen_test]
async fn native_host_places_a_foreign_element() {
    let canvas = foreign_canvas();
    let sizes = Rc::new(RefCell::new(Vec::new()));
    let attached = Rc::new(RefCell::new(Vec::new()));
    let mut kept = None;
    with_ui(|ui| {
        let host = ui.native_host()?;
        host.set_sizing(Sizing::fixed(120.0, 80.0));
        assert!(host.backend_set(&canvas));
        host.on_resize({
            let sizes = sizes.clone();
            move |size| sizes.borrow_mut().push(size)
        });
        host.on_attach({
            let attached = attached.clone();
            move |value| attached.borrow_mut().push(value)
        });
        assert!(!host.is_attached());
        kept = Some(host);
        Ok(())
    });
    let host = kept.expect("受け皿");
    let mounted = Mounted::new(&host);
    assert!(host.is_attached());
    next_frames().await;

    assert_eq!(*attached.borrow(), vec![true], "ページへ載ったら伝える");
    assert_eq!(host.size(), (120.0, 80.0), "指定した大きさになること");
    let rect = canvas.get_bounding_client_rect();
    assert_eq!(
        (rect.width(), rect.height()),
        (120.0, 80.0),
        "置いた要素が受け皿いっぱいに広がること"
    );
    let ratio = web_sys::window().expect("window").device_pixel_ratio();
    assert_eq!(host.scale_factor(), ratio);
    assert_eq!(
        sizes.borrow().last().copied(),
        Some(naui_core::HostSize::new(120.0, 80.0, ratio)),
        "大きさと倍率を伝える: {:?}",
        sizes.borrow()
    );
    assert_eq!(
        sizes.borrow().first().copied(),
        Some(naui_core::HostSize::new(120.0, 80.0, ratio)),
        "レイアウト前の 0 x 0 は伝えない"
    );

    host.set_sizing(Sizing::fixed(150.0, 90.0));
    next_frames().await;
    assert_eq!(
        sizes.borrow().last().copied(),
        Some(naui_core::HostSize::new(150.0, 90.0, ratio)),
        "大きさの変化を伝える"
    );

    drop(mounted);
    next_frames().await;
    assert_eq!(
        *attached.borrow(),
        vec![true, false],
        "ページから外れたら伝える"
    );
    assert!(!host.is_attached());
}

#[wasm_bindgen_test]
async fn native_host_follows_a_natural_size() {
    let canvas = foreign_canvas();
    canvas.set_attribute("width", "200").expect("width");
    canvas.set_attribute("height", "100").expect("height");
    let button = web_sys::window()
        .and_then(|w| w.document())
        .expect("document")
        .create_element("button")
        .expect("button");
    button.set_text_content(Some("Native button"));
    let mut kept = None;
    with_ui(|ui| {
        let stack = ui.stack(Orientation::Vertical)?;
        let sized = ui.native_host()?;
        sized.backend_set(&canvas);
        let control = ui.native_host()?;
        control.backend_set(&button);
        // `Fill` の受け皿は、中身 (既定 300 x 150 の <canvas>) で親を押し広げない。
        let filled = ui.native_host()?;
        filled.set_sizing(Sizing::fill());
        filled.backend_set(&foreign_canvas());
        let frame = ui.stack(Orientation::Vertical)?;
        frame.set_sizing(Sizing::fixed(160.0, 90.0));
        frame.append(&filled);
        stack.append(&sized);
        stack.append(&control);
        stack.append(&frame);
        kept = Some((stack, sized, control, filled));
        Ok(())
    });
    let (stack, sized, control, filled) = kept.expect("受け皿");
    let _mounted = Mounted::new(&stack);
    next_frames().await;
    assert_eq!(
        sized.size(),
        (200.0, 100.0),
        "<canvas> の画素の大きさになること"
    );
    let natural = button.get_bounding_client_rect();
    assert_eq!(
        control.size(),
        (natural.width(), natural.height()),
        "ボタンの自然な大きさになること"
    );
    assert!(natural.width() > 0.0);
    assert_eq!(filled.size(), (160.0, 90.0), "Fill は親の大きさに従うこと");
}

#[wasm_bindgen_test]
fn native_host_lets_go_of_elements() {
    with_ui(|ui| {
        let host = ui.native_host()?;
        let frame = host.native_element();
        let first = foreign_canvas();
        assert!(host.backend_set(&first));
        let style = |element: &Element| {
            element
                .unchecked_ref::<HtmlElement>()
                .style()
                .get_property_value("place-self")
                .expect("style")
        };
        assert_eq!(style(&first), "stretch");

        // ほかの要素に入っている要素は、appendChild と同じく移ってくる。
        let elsewhere = foreign_canvas();
        let second = foreign_canvas();
        elsewhere.append_child(&second).expect("追加");
        assert!(host.backend_set(&second));
        assert_eq!(second.parent_element(), Some(frame.clone()));
        assert_eq!(elsewhere.child_element_count(), 0);
        assert!(first.parent_element().is_none(), "差し替えた前の要素は外す");
        assert_eq!(style(&first), "", "外した要素から naui が書いたものを消す");

        // 同じものを渡し直しても何も変わらない。
        assert!(host.backend_set(&second));
        assert_eq!(frame.child_element_count(), 1);

        assert!(host.set_hosted_element(None));
        assert!(second.parent_element().is_none(), "空にすると外す");
        assert!(host.hosted_element().is_none());

        host.backend_set(&second);
        drop(host);
        assert!(second.parent_element().is_none(), "受け皿を落とすと外す");
        Ok(())
    });
}

/// Puts an element into a host. Shorthand for the tests above.
trait HostElement {
    fn backend_set(&self, element: &Element) -> bool;
}

impl HostElement for naui_web::NativeHost {
    fn backend_set(&self, element: &Element) -> bool {
        self.set_hosted_element(Some(element))
    }
}

/// Clipping, rotation, gradients, images and text measurement, replayed with the 2D
/// context's `clip`, `transform`, gradients and `drawImage`.
///
/// Pixels are drawn at once, while a file is decoded by the browser in the
/// background: it is missing from the first draw, and the surface is drawn again
/// once it has loaded.
#[wasm_bindgen_test]
async fn canvas_draws_the_broader_vocabulary() {
    let red = Color::rgb(0xff, 0x00, 0x00);
    let blue = Color::rgb(0x00, 0x00, 0xff);
    let rgba = two_bands();
    let pixels = Bitmap::from_pixels(4, 4, &rgba).expect("画素の画像");
    let png = Bitmap::from_bytes(&naui_core::media::encode_png(4, 4, &rgba).expect("PNG"))
        .expect("PNG の画像");
    let widths = Rc::new(Cell::new((0.0, 0.0)));
    let draws = Rc::new(Cell::new(0));
    let mut kept = None;
    with_ui(|ui| {
        let canvas = ui.canvas()?;
        canvas.set_sizing(
            Sizing::new()
                .width(Length::Fixed(120.0))
                .height(Length::Fixed(80.0)),
        );
        canvas.on_draw({
            let widths = widths.clone();
            let draws = draws.clone();
            move |painter| {
                draws.set(draws.get() + 1);
                widths.set((
                    painter.text_width("WWWW", 12.0),
                    painter.text_width("iiii", 12.0),
                ));
                painter.fill_rect(painter.bounds(), Color::WHITE);
                // 左上: 左半分だけを残して切り抜く。
                painter.save();
                painter.clip_rect(Rect::new(0.0, 0.0, 20.0, 40.0));
                painter.fill_rect(Rect::new(0.0, 0.0, 40.0, 40.0), red);
                painter.restore();
                // 上の中: 右へ伸びる棒を 90° 回すと下へ伸びる。
                painter.save();
                painter.translate(60.0, 10.0);
                painter.rotate(std::f64::consts::FRAC_PI_2);
                painter.fill_rect(Rect::new(0.0, -3.0, 25.0, 6.0), blue);
                painter.restore();
                // 右上: 左から右へ赤から青。
                painter.fill_rect(
                    Rect::new(80.0, 0.0, 40.0, 40.0),
                    Gradient::linear(Point::new(80.0, 0.0), Point::new(120.0, 0.0))
                        .stop(0.0, red)
                        .stop(1.0, blue),
                );
                // 左下: 上の 2 行だけを引き伸ばす。中下: PNG の全体を引き伸ばす。
                painter.draw_image_region(
                    &pixels,
                    Rect::new(0.0, 0.0, 4.0, 2.0),
                    Rect::new(0.0, 40.0, 40.0, 40.0),
                );
                painter.draw_image(&png, Rect::new(40.0, 40.0, 40.0, 40.0));
                // 右下: 中心の赤から半径 15 の青へ。外側は青のまま続く。
                painter.fill_rect(
                    Rect::new(80.0, 40.0, 40.0, 40.0),
                    Gradient::radial(Point::new(100.0, 60.0), 15.0)
                        .stop(0.0, red)
                        .stop(1.0, blue),
                );
                // 閉じ忘れた save と、その中の切り抜きは次の描画へ残らない。
                painter.save();
                painter.clip_rect(Rect::new(0.0, 0.0, 1.0, 1.0));
            }
        });
        let mounted = Mounted::new(&canvas);
        kept = Some((canvas, mounted));
        Ok(())
    });
    let (canvas, _mounted) = kept.expect("描画面");
    canvas.draw_for_test();

    let native = canvas.native_canvas();
    let ratio = web_sys::window().expect("window").device_pixel_ratio();
    let context: CanvasRenderingContext2d = native
        .get_context("2d")
        .expect("2D コンテキスト")
        .expect("2D コンテキスト")
        .unchecked_into();
    let read = |x: f64, y: f64| -> Color {
        let data = context
            .get_image_data((x * ratio).floor(), (y * ratio).floor(), 1.0, 1.0)
            .expect("画素の読み出し")
            .data();
        Color::rgb(data[0], data[1], data[2])
    };
    let is_red = |c: Color| c.r > 200 && c.g < 60 && c.b < 60;
    let is_blue = |c: Color| c.b > 200 && c.r < 60 && c.g < 60;
    let is_white = |c: Color| c.r > 240 && c.g > 240 && c.b > 240;
    assert!(
        is_white(read(60.0, 50.0)),
        "ファイルは読み込みが済むまで描かない: {}",
        read(60.0, 50.0)
    );

    // 読み込みが済むと描き直される。
    let first = draws.get();
    for _ in 0..100 {
        if is_red(read(60.0, 50.0)) {
            break;
        }
        next_frames().await;
    }
    assert!(draws.get() > first, "読み込みが済んだら描き直すこと");

    let check = |name: &str, x: f64, y: f64, ok: &dyn Fn(Color) -> bool| {
        let c = read(x, y);
        assert!(ok(c), "{name} ({x}, {y}): {c}");
    };
    check("切り抜きの中", 10.0, 20.0, &is_red);
    check("切り抜きの外", 30.0, 20.0, &is_white);
    check("回した棒", 60.0, 30.0, &is_blue);
    check("回す前の向きには無い", 75.0, 10.0, &is_white);
    check("グラデーションの始め", 81.0, 20.0, &is_red);
    check("グラデーションの終わり", 119.0, 20.0, &is_blue);
    let middle = read(100.0, 20.0);
    assert!(
        middle.r > 60 && middle.b > 60,
        "グラデーションの中ほどは混ざる: {middle}"
    );
    check("画像の一部 (上の 2 行)", 20.0, 70.0, &is_red);
    check("PNG の上半分", 60.0, 50.0, &is_red);
    check("PNG の下半分", 60.0, 70.0, &is_blue);
    check("放射の中心", 100.0, 60.0, &is_red);
    check("放射の外", 118.0, 78.0, &is_blue);

    let (wide, narrow) = widths.get();
    assert!(
        wide > narrow * 1.5 && narrow > 0.0,
        "文字幅は字形で測る (WWWW {wide}, iiii {narrow})"
    );
}

/// Color roles are read from the element's computed style at each draw, and
/// setting the theme draws the surface again on the next frame without `redraw`.
/// The left half is filled with the text color's role and the right half with a
/// fixed red.
#[wasm_bindgen_test]
async fn canvas_follows_light_and_dark() {
    type Seen = (bool, (Color, f64), (Color, f64), (Color, f64));
    let seen: Rc<RefCell<Vec<Seen>>> = Rc::new(RefCell::new(Vec::new()));
    let mut kept = None;
    with_ui(|ui| {
        ui.set_theme(Theme::Light)?;
        let canvas = ui.canvas()?;
        canvas.set_sizing(
            Sizing::new()
                .width(Length::Fixed(60.0))
                .height(Length::Fixed(40.0)),
        );
        canvas.on_draw({
            let seen = seen.clone();
            move |painter| {
                seen.borrow_mut().push((
                    painter.is_dark(),
                    painter.role_color(TextColor::Default),
                    painter.role_color(TextColor::Secondary),
                    painter.role_color(TextColor::Danger),
                ));
                painter.fill_rect(Rect::new(0.0, 0.0, 30.0, 40.0), TextColor::Default);
                painter.fill_rect(Rect::new(30.0, 0.0, 30.0, 40.0), Color::rgb(0xff, 0, 0));
            }
        });
        let mounted = Mounted::new(&canvas);
        kept = Some((ui.clone(), canvas, mounted));
        Ok(())
    });
    let (ui, canvas, _mounted) = kept.expect("描画面");
    canvas.draw_for_test();

    let native = canvas.native_canvas();
    let ratio = web_sys::window().expect("window").device_pixel_ratio();
    let context: CanvasRenderingContext2d = native
        .get_context("2d")
        .expect("2D コンテキスト")
        .expect("2D コンテキスト")
        .unchecked_into();
    let read = |x: f64, y: f64| -> (u8, u8, u8, u8) {
        let data = context
            .get_image_data((x * ratio).floor(), (y * ratio).floor(), 1.0, 1.0)
            .expect("画素の読み出し")
            .data();
        (data[0], data[1], data[2], data[3])
    };
    let brightness = |c: Color| u32::from(c.r) + u32::from(c.g) + u32::from(c.b);
    // 危険の色はどの環境でも赤系 (アクセントは灰色にもなるので見ない)。
    let reddish = |c: Color| c.r > c.g.saturating_add(40) && c.r > c.b.saturating_add(40);
    let sum = |(r, g, b, _): (u8, u8, u8, u8)| u32::from(r) + u32::from(g) + u32::from(b);

    let light = *seen.borrow().last().expect("描くときに呼ばれること");
    assert!(
        reddish(light.3 .0),
        "明るい外観の危険の色は赤寄り: {light:?}"
    );
    assert!(!light.0, "明るいテーマでは is_dark が偽");
    assert!(
        brightness(light.1 .0) < 150,
        "明るいテーマの文字色は暗い: {light:?}"
    );
    assert_ne!(light.2, light.1, "副次の文字色は本文と違う: {light:?}");
    let left = read(15.0, 20.0);
    assert!(
        sum(left) < 150 && left.3 > 128,
        "明るいテーマでは役割の色が暗く塗られる: {left:?}"
    );
    let drawn = seen.borrow().len();

    // テーマを決めるだけで (redraw を呼ばずに) 次のフレームで描き直される。
    ui.set_theme(Theme::Dark).expect("テーマ");
    frames_until(|| seen.borrow().len() > drawn).await;
    let dark = seen.borrow().last().copied();
    let (left, right) = (read(15.0, 20.0), read(45.0, 20.0));
    // ページの見た目をテスト前へ戻す。システムに従うテーマでは
    // `prefers-color-scheme` の答えで決まる。
    let drawn_dark = seen.borrow().len();
    ui.set_theme(Theme::System).expect("テーマ");
    frames_until(|| seen.borrow().len() > drawn_dark).await;
    let system = seen.borrow().last().map(|seen| seen.0);
    let prefers_dark = web_sys::window()
        .and_then(|window| window.match_media("(prefers-color-scheme: dark)").ok())
        .flatten()
        .is_some_and(|list| list.matches());
    assert_eq!(
        system,
        Some(prefers_dark),
        "システムに従うテーマではメディアクエリの答えに従う"
    );
    assert!(
        seen.borrow().len() > drawn,
        "テーマが変わると描き直されること"
    );
    let dark = dark.unwrap();
    assert!(reddish(dark.3 .0), "暗い外観の危険の色は赤寄り: {dark:?}");
    assert!(dark.0, "暗いテーマでは is_dark が真");
    assert!(
        brightness(dark.1 .0) > 600,
        "暗いテーマの文字色は明るい: {dark:?}"
    );
    assert!(
        sum(left) > 600,
        "暗いテーマでは役割の色が明るく塗られる: {left:?}"
    );
    assert_eq!(right, (255, 0, 0, 255), "固定の色はテーマで変わらない");
}

/// Pointer presses, moves and releases arrive with positions relative to the
/// surface's top left.
#[wasm_bindgen_test]
fn canvas_reports_pointer_events() {
    with_ui(|ui| {
        let canvas = ui.canvas()?;
        canvas.set_sizing(
            Sizing::new()
                .width(Length::Fixed(100.0))
                .height(Length::Fixed(60.0)),
        );
        let seen = Rc::new(RefCell::new(Vec::new()));
        canvas.on_pointer({
            let seen = seen.clone();
            move |event| seen.borrow_mut().push(event)
        });
        let _mounted = Mounted::new(&canvas);

        let element = canvas.native_element();
        let rect = element.get_bounding_client_rect();
        // `button` は変わったボタン (動きだけなら -1)、`buttons` はいま押している組。
        let send_with =
            |kind: &str, x: f64, y: f64, button: i16, buttons: u16, modifiers: Modifiers| {
                let init = PointerEventInit::new();
                init.set_bubbles(true);
                init.set_cancelable(true);
                init.set_client_x((rect.left() + x) as i32);
                init.set_client_y((rect.top() + y) as i32);
                init.set_pointer_id(1);
                init.set_button(button);
                init.set_buttons(buttons);
                init.set_shift_key(modifiers.shift);
                init.set_ctrl_key(modifiers.control);
                init.set_alt_key(modifiers.alt);
                init.set_meta_key(modifiers.meta);
                let event = PointerEvent::new_with_event_init_dict(kind, &init)
                    .expect("ポインターイベントの生成");
                element.dispatch_event(&event).expect("イベントの配送");
            };
        let send = |kind: &str, x: f64, y: f64, button: i16, buttons: u16| {
            send_with(kind, x, y, button, buttons, Modifiers::default())
        };
        send("pointerdown", 30.0, 20.0, 0, 1);
        send("pointermove", 50.0, 40.0, -1, 1);
        send("pointerup", 50.0, 40.0, 0, 0);

        {
            let seen = seen.borrow();
            assert_eq!(seen.len(), 3);
            assert_eq!(seen[0].phase, PointerPhase::Down);
            assert_eq!(seen[1].phase, PointerPhase::Move);
            assert_eq!(seen[2].phase, PointerPhase::Up);
            let near = |a: Point, x: f64, y: f64| (a.x - x).abs() <= 1.0 && (a.y - y).abs() <= 1.0;
            assert!(near(seen[0].point, 30.0, 20.0), "{:?}", seen[0]);
            assert!(near(seen[2].point, 50.0, 40.0), "{:?}", seen[2]);
            let buttons: Vec<_> = seen.iter().map(|e| e.button).collect();
            assert_eq!(
                buttons,
                vec![
                    Some(PointerButton::Primary),
                    None,
                    Some(PointerButton::Primary)
                ]
            );
        }

        // 右ボタン (`button` は 2)。左を押したまま中ボタンを押すと、ブラウザは
        // `pointerdown` ではなく `pointermove` で知らせる (中は `button` が 1、
        // `buttons` のビットは 4)。
        seen.borrow_mut().clear();
        send("pointerdown", 10.0, 10.0, 2, 2);
        send("pointerup", 10.0, 10.0, 2, 0);
        send("pointerdown", 10.0, 10.0, 0, 1);
        send("pointermove", 10.0, 10.0, 1, 1 | 4);
        send("pointermove", 10.0, 10.0, 1, 1);
        send("pointerup", 10.0, 10.0, 0, 0);
        let events: Vec<_> = seen.borrow().iter().map(|e| (e.phase, e.button)).collect();
        assert_eq!(
            events,
            vec![
                (PointerPhase::Down, Some(PointerButton::Secondary)),
                (PointerPhase::Up, Some(PointerButton::Secondary)),
                (PointerPhase::Down, Some(PointerButton::Primary)),
                (PointerPhase::Down, Some(PointerButton::Middle)),
                (PointerPhase::Up, Some(PointerButton::Middle)),
                (PointerPhase::Up, Some(PointerButton::Primary)),
            ]
        );
        assert!(
            seen.borrow().iter().all(|e| e.modifiers.is_empty()),
            "修飾キーを押していなければ空: {:?}",
            seen.borrow()
        );

        // 修飾キーは押下・移動・解放のどれにも、その時点の状態で付く。
        // `pointermove` から読み替えた押下と解放にも付く。
        seen.borrow_mut().clear();
        let mods = |shift, control, alt, meta| Modifiers {
            shift,
            control,
            alt,
            meta,
        };
        send_with(
            "pointermove",
            5.0,
            5.0,
            -1,
            0,
            mods(false, false, true, false),
        );
        send_with(
            "pointerdown",
            30.0,
            20.0,
            0,
            1,
            mods(true, false, false, false),
        );
        send_with(
            "pointermove",
            40.0,
            30.0,
            -1,
            1,
            mods(true, true, false, false),
        );
        send_with(
            "pointermove",
            40.0,
            30.0,
            1,
            1 | 4,
            mods(false, false, false, true),
        );
        send_with(
            "pointermove",
            40.0,
            30.0,
            1,
            1,
            mods(false, true, false, false),
        );
        send_with("pointerup", 40.0, 30.0, 0, 0, mods(true, true, true, true));
        let events: Vec<_> = seen
            .borrow()
            .iter()
            .map(|e| (e.phase, e.modifiers))
            .collect();
        assert_eq!(
            events,
            vec![
                (PointerPhase::Move, mods(false, false, true, false)),
                (PointerPhase::Down, mods(true, false, false, false)),
                (PointerPhase::Move, mods(true, true, false, false)),
                (PointerPhase::Down, mods(false, false, false, true)),
                (PointerPhase::Up, mods(false, true, false, false)),
                (PointerPhase::Up, mods(true, true, true, true)),
            ]
        );
        // Web では Ctrl も ⌘ も主の修飾キーに数える (キー入力と同じ)。
        let primary: Vec<_> = seen
            .borrow()
            .iter()
            .map(|e| e.modifiers.primary())
            .collect();
        assert_eq!(primary, vec![false, false, true, true, true, true]);

        // 右クリックでブラウザのコンテキストメニューを出さない。
        let init = web_sys::MouseEventInit::new();
        init.set_bubbles(true);
        init.set_cancelable(true);
        init.set_button(2);
        let menu = web_sys::MouseEvent::new_with_mouse_event_init_dict("contextmenu", &init)
            .expect("contextmenu の生成");
        element.dispatch_event(&menu).expect("イベントの配送");
        assert!(menu.default_prevented(), "既定のメニューを止めること");
        Ok(())
    });
}

/// The wheel arrives in logical pixels with `deltaMode` normalized, and stops page
/// scrolling only for `Handled`. It does not reach `on_pointer`.
#[wasm_bindgen_test]
fn canvas_reports_wheel() {
    with_ui(|ui| {
        let canvas = ui.canvas()?;
        canvas.set_sizing(
            Sizing::new()
                .width(Length::Fixed(100.0))
                .height(Length::Fixed(60.0)),
        );
        let seen = Rc::new(RefCell::new(Vec::new()));
        let response = Rc::new(Cell::new(EventResponse::Continue));
        canvas.on_wheel({
            let seen = seen.clone();
            let response = response.clone();
            move |event| {
                seen.borrow_mut().push(event);
                response.get()
            }
        });
        let pointer = Rc::new(Cell::new(0));
        canvas.on_pointer({
            let pointer = pointer.clone();
            move |_| pointer.set(pointer.get() + 1)
        });
        let _mounted = Mounted::new(&canvas);

        let element = canvas.native_element();
        let rect = element.get_bounding_client_rect();
        let send_with = |x: f64, y: f64, dx: f64, dy: f64, mode: u32, modifiers: Modifiers| {
            let init = WheelEventInit::new();
            init.set_bubbles(true);
            init.set_cancelable(true);
            init.set_client_x((rect.left() + x) as i32);
            init.set_client_y((rect.top() + y) as i32);
            init.set_delta_x(dx);
            init.set_delta_y(dy);
            init.set_delta_mode(mode);
            init.set_shift_key(modifiers.shift);
            init.set_ctrl_key(modifiers.control);
            init.set_alt_key(modifiers.alt);
            init.set_meta_key(modifiers.meta);
            let event = WheelEvent::new_with_event_init_dict("wheel", &init).expect("wheel の生成");
            element.dispatch_event(&event).expect("イベントの配送");
            event.default_prevented()
        };
        let send = |x: f64, y: f64, dx: f64, dy: f64, mode: u32| {
            send_with(x, y, dx, dy, mode, Modifiers::default())
        };

        // ピクセルはそのまま。Continue ならページのスクロールを止めない。
        assert!(!send(30.0, 20.0, 0.0, 12.5, WheelEvent::DOM_DELTA_PIXEL));
        // 行は 1 行を WHEEL_STEP の 1/3 に、ページは面の大きさに直す。
        response.set(EventResponse::Handled);
        assert!(
            send(30.0, 20.0, 0.0, -3.0, WheelEvent::DOM_DELTA_LINE),
            "Handled ならページのスクロールを止めること"
        );
        assert!(send(30.0, 20.0, 1.0, 0.0, WheelEvent::DOM_DELTA_PAGE));
        // Ctrl を押しながらのホイール (トラックパッドのピンチもこの形で届く) は
        // 修飾キー付きで届く。
        let control = Modifiers {
            control: true,
            ..Modifiers::default()
        };
        assert!(send_with(
            30.0,
            20.0,
            0.0,
            4.0,
            WheelEvent::DOM_DELTA_PIXEL,
            control
        ));

        let seen = seen.borrow();
        assert_eq!(seen.len(), 4);
        assert!(seen[..3].iter().all(|e| e.modifiers.is_empty()), "{seen:?}");
        assert_eq!(seen[3].modifiers, control);
        assert!(seen[3].modifiers.primary());
        let seen = &seen[..3];
        assert!(seen
            .iter()
            .all(|e| e.phase == PointerPhase::Wheel && e.button.is_none()));
        let near = |a: Point, x: f64, y: f64| (a.x - x).abs() <= 1.0 && (a.y - y).abs() <= 1.0;
        assert!(near(seen[0].point, 30.0, 20.0), "{:?}", seen[0]);
        let amounts: Vec<_> = seen.iter().map(|e| (e.wheel_x, e.wheel_y)).collect();
        assert_eq!(
            amounts,
            vec![(0.0, 12.5), (0.0, -naui_core::WHEEL_STEP), (100.0, 0.0)]
        );
        assert_eq!(pointer.get(), 0, "ホイールは on_pointer へは届かないこと");
        Ok(())
    });
}

// -------------------------------------------------------- NumberInput

/// A value that rounds to the one shown does not rewrite the field. An app that
/// sets every value on every update (as naui-app's `render` does) may hold a finer
/// value than the field shows, and rewriting would move the caret mid-edit.
#[wasm_bindgen_test]
fn number_input_skips_values_equal_after_rounding() {
    with_ui(|ui| {
        let number = ui.number_input(0.0)?;
        number.set_step(0.1);
        number.set_decimals(1);
        number.set_value(12.34);
        assert_eq!(number.value(), 12.3);

        // 書き直されたかどうかを見分けるため、通知を出さずに表示だけを変えておく。
        let input = number.native_input();
        input.set_value("12.30");
        number.set_value(12.34);
        assert_eq!(input.value(), "12.30", "丸めた値が同じなら書き直さないこと");
        number.set_value(12.36);
        assert_eq!(number.value(), 12.4);
        assert_eq!(input.value(), "12.4");
        Ok(())
    });
}

#[wasm_bindgen_test]
fn number_input_clamps_to_its_range() {
    with_ui(|ui| {
        let number = ui.number_input(3.0)?;
        assert_eq!(number.value(), 3.0);

        number.set_range(Some(0.0), Some(10.0));
        number.set_value(42.0);
        assert_eq!(number.value(), 10.0);
        number.set_value(-1.0);
        assert_eq!(number.value(), 0.0);
        Ok(())
    });
}

#[wasm_bindgen_test]
fn number_input_notifies_what_was_typed() {
    with_ui(|ui| {
        let seen = Rc::new(Cell::new(None));
        let number = ui.number_input(0.0)?;
        number.on_change({
            let seen = seen.clone();
            move |value| seen.set(Some(value))
        });
        let _mounted = Mounted::new(&number);

        let native = number.native_input();
        native.set_value("7");
        dispatch(native.as_ref(), "input");
        assert_eq!(seen.get(), Some(7.0));
        assert_eq!(number.value(), 7.0);
        Ok(())
    });
}

// -------------------------------------------------- Stack (レイアウト)

#[wasm_bindgen_test]
fn stack_places_children_in_a_row() {
    with_ui(|ui| {
        let stack = ui.stack(Orientation::Horizontal)?;
        let left = ui.button("左")?;
        let right = ui.button("右")?;
        stack.append(&left);
        stack.append(&right);
        assert_eq!(stack.len(), 2);
        let _mounted = Mounted::new(&stack);

        let l = left.native_element().get_bounding_client_rect();
        let r = right.native_element().get_bounding_client_rect();
        assert!(
            r.left() >= l.right(),
            "横並びになっていません (左 {} / 右 {})",
            l.right(),
            r.left()
        );
        assert!(
            (l.top() - r.top()).abs() < 1.0,
            "上端がそろっていません ({} / {})",
            l.top(),
            r.top()
        );
        Ok(())
    });
}

#[wasm_bindgen_test]
fn stack_places_children_in_a_column() {
    with_ui(|ui| {
        let stack = ui.stack(Orientation::Vertical)?;
        let top = ui.button("上")?;
        let bottom = ui.button("下")?;
        stack.append(&top);
        stack.append(&bottom);
        let _mounted = Mounted::new(&stack);

        let t = top.native_element().get_bounding_client_rect();
        let b = bottom.native_element().get_bounding_client_rect();
        assert!(
            b.top() >= t.bottom(),
            "縦並びになっていません (上 {} / 下 {})",
            t.bottom(),
            b.top()
        );
        Ok(())
    });
}

#[wasm_bindgen_test]
fn stack_spacing_separates_children() {
    with_ui(|ui| {
        let stack = ui.stack(Orientation::Horizontal)?;
        let left = ui.button("左")?;
        let right = ui.button("右")?;
        stack.append(&left);
        stack.append(&right);
        stack.set_spacing(24.0);
        let _mounted = Mounted::new(&stack);

        let gap = right.native_element().get_bounding_client_rect().left()
            - left.native_element().get_bounding_client_rect().right();
        assert!(
            (gap - 24.0).abs() < 0.5,
            "指定した間隔になっていません ({gap})"
        );
        Ok(())
    });
}

#[wasm_bindgen_test]
fn stack_padding_insets_its_children() {
    with_ui(|ui| {
        let stack = ui.stack(Orientation::Vertical)?;
        let child = ui.button("中身")?;
        stack.append(&child);
        stack.set_padding(Padding::all(16.0));
        let _mounted = Mounted::new(&stack);

        let outer = stack.native_element().get_bounding_client_rect();
        let inner = child.native_element().get_bounding_client_rect();
        assert!(
            (inner.top() - outer.top() - 16.0).abs() < 0.5,
            "上の余白が入っていません ({} / {})",
            outer.top(),
            inner.top()
        );
        Ok(())
    });
}

/// `Settings::icon` becomes the page's `<link rel="icon">`, unless the page has one.
#[wasm_bindgen_test]
fn app_icon_becomes_the_page_icon() {
    let document = web_sys::window()
        .and_then(|w| w.document())
        .expect("document");
    let icons = || {
        document
            .query_selector_all("link[rel~='icon']")
            .expect("link")
    };
    let icon = |value: u8| {
        let png = naui_core::media::encode_png(2, 2, &[value; 2 * 2 * 4]).expect("PNG");
        naui_core::AppIcon::from_png(&png).expect("アイコン")
    };
    assert_eq!(icons().length(), 0, "テストのページはアイコンを持たない");

    // ページのアイコンには触れない。rel は大文字でも書ける。
    let own = document.create_element("link").expect("link");
    own.set_attribute("rel", "Shortcut Icon").expect("rel");
    own.set_attribute("href", "data:,own").expect("href");
    document
        .head()
        .expect("head")
        .append_child(&own)
        .expect("置く");
    naui_web::apply_icon(&icon(1));
    let kept = own.get_attribute("href");
    let added = document
        .query_selector("link[data-naui-app-icon]")
        .expect("link");
    own.remove();
    assert_eq!(kept.as_deref(), Some("data:,own"));
    assert!(added.is_none());

    naui_web::apply_icon(&icon(200));
    let link = document
        .query_selector("link[rel~='icon']")
        .expect("link")
        .expect("アイコンが付く");
    let href = link.get_attribute("href").expect("href");
    // もう一度渡すと、増やさずに差し替える。
    naui_web::apply_icon(&icon(100));
    let (count, replaced) = (icons().length(), link.get_attribute("href"));
    link.remove();
    assert_eq!(link.get_attribute("type").as_deref(), Some("image/png"));
    // PNG の先頭 6 バイトの base64。
    assert!(href.starts_with("data:image/png;base64,iVBORw0K"), "{href}");
    assert_eq!(count, 1);
    assert_ne!(replaced, Some(href));
}

/// The app's language becomes `lang` on `<html>`, which decides the glyphs and the
/// screen reader's voice for the whole page.
#[wasm_bindgen_test]
fn app_language_becomes_the_page_lang() {
    let root = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.document_element())
        .expect("html");
    let before = root.get_attribute("lang");
    naui_web::apply_language(Some("ja-JP"));
    assert_eq!(root.get_attribute("lang").as_deref(), Some("ja-JP"));
    naui_web::apply_language(None);
    assert_eq!(
        root.get_attribute("lang").as_deref(),
        Some("ja-JP"),
        "None はページの lang に触れない"
    );
    match before {
        Some(lang) => root.set_attribute("lang", &lang).expect("lang"),
        None => root.remove_attribute("lang").expect("lang"),
    }
}

/// Puts `dir` on `<html>` back as it was when dropped, so that a failed check does
/// not leave the tests after it mirrored.
struct PageDirection(Option<String>);

impl Drop for PageDirection {
    fn drop(&mut self) {
        let root = web_sys::window()
            .and_then(|w| w.document())
            .and_then(|d| d.document_element())
            .expect("html");
        let _ = match &self.0 {
            Some(dir) => root.set_attribute("dir", dir),
            None => root.remove_attribute("dir"),
        };
    }
}

/// The computed `direction` of an element.
fn direction_of(element: &Element) -> String {
    web_sys::window()
        .and_then(|w| w.get_computed_style(element).ok().flatten())
        .and_then(|style| style.get_property_value("direction").ok())
        .unwrap_or_default()
}

/// A right-to-left layout becomes `dir="rtl"` on `<html>`: rows and padding are
/// mirrored, while the number in a `NumberInput`, the playback bar and `Canvas`
/// stay left to right.
#[wasm_bindgen_test]
fn right_to_left_layout_is_mirrored() {
    let root = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.document_element())
        .expect("html");
    let _restore = PageDirection(root.get_attribute("dir"));
    naui_web::apply_layout_direction(None);
    assert_eq!(
        root.get_attribute("dir"),
        _restore.0,
        "None はページの dir に触れない"
    );
    naui_web::apply_layout_direction(Some(LayoutDirection::Rtl));
    assert_eq!(root.get_attribute("dir").as_deref(), Some("rtl"));

    with_ui(|ui| {
        assert_eq!(ui.layout_direction(), LayoutDirection::Rtl);

        // 横の Stack は最初の子を右に置く。
        let stack = ui.stack(Orientation::Horizontal)?;
        let first = ui.button("一")?;
        let second = ui.button("二")?;
        stack.append(&first);
        stack.append(&second);
        let _stack = Mounted::new(&stack);
        let first_x = first.native_element().get_bounding_client_rect().left();
        let second_x = second.native_element().get_bounding_client_rect().left();
        assert!(first_x > second_x, "最初の子が右: {first_x} / {second_x}");

        // Group の余白の start は先頭側 (右) に付く。
        let group = ui.group("")?;
        let content = ui.label("中身")?;
        group.set_child(&content);
        group.set_padding(Padding {
            top: 2.0,
            bottom: 2.0,
            start: 4.0,
            end: 20.0,
        });
        let _group = Mounted::new(&group);
        let outer = group.native_element().get_bounding_client_rect();
        let inner = content.native_element().get_bounding_client_rect();
        let border = 1.0;
        assert!(
            (outer.right() - inner.right() - 4.0 - border).abs() < 0.5,
            "start の余白は右: {} / {}",
            outer.right(),
            inner.right()
        );
        assert!(
            (inner.left() - outer.left() - 20.0 - border).abs() < 0.5,
            "end の余白は左: {} / {}",
            outer.left(),
            inner.left()
        );

        // 数値入力・再生バー・描画面は左から右のまま。
        let number = ui.number_input(-5.0)?;
        let _number = Mounted::new(&number);
        assert_eq!(direction_of(&number.native_input()), "ltr");
        let time = ui.time_picker()?;
        let _time = Mounted::new(&time);
        let time_input = time
            .native_element()
            .query_selector("input")
            .ok()
            .flatten()
            .unwrap_or_else(|| time.native_element());
        assert_eq!(direction_of(&time_input), "ltr", "時刻の欄は左から右");
        let date = ui.date_picker(naui_core::DatePickerMode::Date)?;
        let _date = Mounted::new(&date);
        let date_input = date
            .native_element()
            .query_selector("input")
            .ok()
            .flatten()
            .unwrap_or_else(|| date.native_element());
        assert_eq!(direction_of(&date_input), "ltr", "日付の欄は左から右");
        let video = ui.video("")?;
        let _video = Mounted::new(&video);
        let media = video
            .native_element()
            .query_selector("video")
            .ok()
            .flatten()
            .unwrap_or_else(|| video.native_element());
        assert_eq!(direction_of(&media), "ltr");
        let canvas = ui.canvas()?;
        let _canvas = Mounted::new(&canvas);
        let element = canvas
            .native_element()
            .query_selector("canvas")
            .ok()
            .flatten()
            .unwrap_or_else(|| canvas.native_element());
        assert_eq!(direction_of(&element), "ltr");
        Ok(())
    });
}

/// Setting the text a field already shows does nothing: the caret and selection
/// stay where the user left them.
#[wasm_bindgen_test]
fn set_text_with_the_same_text_keeps_the_caret() {
    with_ui(|ui| {
        let field = ui.text_input("あいう")?;
        let area = ui.text_area("えお")?;
        let _first = Mounted::new(&field);
        let _second = Mounted::new(&area);

        let input: HtmlInputElement = field.native_element().unchecked_into();
        input.focus().expect("focus");
        input.set_selection_range(1, 2).expect("選択");
        field.set_text(&field.text());
        assert_eq!(input.selection_start().ok().flatten(), Some(1));
        assert_eq!(input.selection_end().ok().flatten(), Some(2));

        let element: web_sys::HtmlTextAreaElement = area.native_element().unchecked_into();
        element.focus().expect("focus");
        element.set_selection_range(1, 1).expect("カーソル");
        area.set_text(&area.text());
        assert_eq!(element.selection_start().ok().flatten(), Some(1));

        // value は改行を \n にそろえて返す。\r\n で渡しても同じ文字列として扱う。
        area.set_text("え\r\nお");
        element.set_selection_range(1, 1).expect("カーソル");
        area.set_text("え\r\nお");
        assert_eq!(element.selection_start().ok().flatten(), Some(1));
        Ok(())
    });
}

#[wasm_bindgen_test]
fn separator_is_a_one_pixel_line_across_the_stack() {
    with_ui(|ui| {
        let stack = ui.stack(Orientation::Vertical)?;
        stack.set_sizing(Sizing::fixed(300.0, 200.0));
        let above = ui.label("上")?;
        let line = ui.separator(Orientation::Horizontal)?;
        let below = ui.label("下")?;
        stack.append(&above);
        stack.append(&line);
        stack.append(&below);
        let _mounted = Mounted::new(&stack);

        let element = line.native_element();
        assert_eq!(element.tag_name(), "HR");
        let rect = element.get_bounding_client_rect();
        assert!(
            (rect.width() - 300.0).abs() < 0.5,
            "横線はスタックの幅いっぱいに伸びること: {}",
            rect.width()
        );
        assert!(
            (rect.height() - 1.0).abs() < 0.5,
            "太さは 1px であること: {}",
            rect.height()
        );
        // `<hr>` の既定の上下の余白は消してある。
        let above_bottom = above.native_element().get_bounding_client_rect().bottom();
        assert!((rect.top() - above_bottom).abs() < 0.5);
        Ok(())
    });
}

#[wasm_bindgen_test]
fn vertical_separator_fills_the_row_height() {
    with_ui(|ui| {
        let row = ui.stack(Orientation::Horizontal)?;
        row.set_sizing(Sizing::fixed(300.0, 80.0));
        let line = ui.separator(Orientation::Vertical)?;
        row.append(&ui.label("左")?);
        row.append(&line);
        row.append(&ui.label("右")?);
        let _mounted = Mounted::new(&row);

        let element = line.native_element();
        assert_eq!(
            element.get_attribute("aria-orientation").as_deref(),
            Some("vertical")
        );
        let rect = element.get_bounding_client_rect();
        assert!(
            (rect.height() - 80.0).abs() < 0.5,
            "縦線は行の高さいっぱいに伸びること: {}",
            rect.height()
        );
        assert!(
            (rect.width() - 1.0).abs() < 0.5,
            "幅は 1px: {}",
            rect.width()
        );
        Ok(())
    });
}

#[wasm_bindgen_test]
fn group_is_a_fieldset_named_by_its_legend() {
    with_ui(|ui| {
        let group = ui.group("表示")?;
        let content = ui.button("中身")?;
        group.set_child(&content);
        let _mounted = Mounted::new(&group);

        let element = group.native_element();
        assert_eq!(element.tag_name(), "FIELDSET");
        let legend = element.first_element_child().expect("legend");
        assert_eq!(legend.tag_name(), "LEGEND");
        assert_eq!(legend.text_content().as_deref(), Some("表示"));
        assert_eq!(group.text(), "表示");
        assert!(
            content.native_element().parent_element().as_ref() == Some(&element),
            "中身が fieldset の中に入ること"
        );

        // 中身は枠の内側いっぱいに広がり、既定の余白だけ内側に入る。
        let outer = element.get_bounding_client_rect();
        let inner = content.native_element().get_bounding_client_rect();
        let padding = naui_core::DEFAULT_GROUP_PADDING;
        let border = 1.0;
        assert!(
            (inner.left() - outer.left() - padding.start - border).abs() < 0.5,
            "左の余白: {} / {}",
            outer.left(),
            inner.left()
        );
        assert!(
            (outer.right() - inner.right() - padding.end - border).abs() < 0.5,
            "中身は右の余白まで伸びること: {} / {}",
            outer.right(),
            inner.right()
        );

        // 空の見出しは legend ごと外し、枠に切れ目を残さない。
        group.set_text("");
        assert_eq!(group.text(), "");
        assert!(legend.parent_node().is_none());
        group.set_text("再び");
        assert_eq!(
            element.first_element_child().as_ref(),
            Some(&legend),
            "legend は先頭に戻ること"
        );
        Ok(())
    });
}

#[wasm_bindgen_test]
fn group_padding_and_child_replacement() {
    with_ui(|ui| {
        let group = ui.group("")?;
        let first = ui.label("一つめ")?;
        let second = ui.label("二つめ")?;
        group.set_child(&first);
        group.set_child(&second);
        group.set_padding(Padding::all(0.0));
        let _mounted = Mounted::new(&group);

        let element = group.native_element();
        assert!(first.native_element().parent_element().is_none());
        assert_eq!(element.child_element_count(), 1, "legend も前の中身も無い");
        let outer = element.get_bounding_client_rect();
        let inner = second.native_element().get_bounding_client_rect();
        assert!((inner.left() - outer.left() - 1.0).abs() < 0.5);
        Ok(())
    });
}

#[wasm_bindgen_test]
fn stack_align_moves_children_to_the_end() {
    with_ui(|ui| {
        let stack = ui.stack(Orientation::Vertical)?;
        let child = ui.button("端")?;
        stack.append(&child);
        stack.set_align(Align::End);
        let _mounted = Mounted::new(&stack);

        let element: HtmlElement = stack.native_element().unchecked_into();
        element
            .style()
            .set_property("width", "400px")
            .expect("幅の指定");

        let outer = stack.native_element().get_bounding_client_rect();
        let inner = child.native_element().get_bounding_client_rect();
        assert!(
            (outer.right() - inner.right()).abs() < 1.0,
            "右端に寄っていません ({} / {})",
            outer.right(),
            inner.right()
        );
        Ok(())
    });
}

// -------------------------------------------------------------- Label

#[wasm_bindgen_test]
fn label_wraps_only_when_asked() {
    with_ui(|ui| {
        let stack = ui.stack(Orientation::Vertical)?;
        let label =
            ui.label("折り返しの様子を確かめるための、じゅうぶんに長い日本語の文字列です。")?;
        stack.append(&label);
        let _mounted = Mounted::new(&stack);

        let element: HtmlElement = label.native_element().unchecked_into();
        element
            .style()
            .set_property("width", "80px")
            .expect("幅の指定");

        // `<span>` の既定は折り返す。naui は他の 3 環境にそろえて、
        // 既定では 1 行に収めている。
        let single = element.get_bounding_client_rect().height();
        label.set_wrap(true);
        let wrapped = element.get_bounding_client_rect().height();
        assert!(
            wrapped > single * 1.5,
            "折り返していません (1 行 {single} / 折り返し {wrapped})"
        );

        label.set_wrap(false);
        assert!(
            (element.get_bounding_client_rect().height() - single).abs() < 0.5,
            "1 行へ戻っていません"
        );
        Ok(())
    });
}

/// `set_role` only marks the button with `data-naui-role`. Browsers have no look for
/// the roles, so the drawn background stays that of an ordinary button.
#[wasm_bindgen_test]
fn button_role_only_marks_the_button() {
    with_ui(|ui| {
        let button = ui.button("保存")?;
        let _mounted = Mounted::new(&button);
        let element: HtmlElement = button.native_element().unchecked_into();
        let role = || element.get_attribute("data-naui-role");
        let background = || {
            web_sys::window()
                .and_then(|w| w.get_computed_style(&element).ok().flatten())
                .and_then(|s| s.get_property_value("background-color").ok())
                .unwrap_or_default()
        };
        assert_eq!(role(), None, "既定では属性を書かないこと");
        let normal = background();

        button.set_role(ButtonRole::Primary);
        assert_eq!(role().as_deref(), Some("primary"));
        assert_eq!(background(), normal, "見た目は変えないこと");
        button.set_role(ButtonRole::Destructive);
        assert_eq!(role().as_deref(), Some("destructive"));
        assert_eq!(background(), normal, "見た目は変えないこと");
        button.set_role(ButtonRole::Normal);
        assert_eq!(role(), None, "既定へ戻すと属性が消えること");
        Ok(())
    });
}

/// `set_style` / `set_color` change the size and color of the text actually drawn.
///
/// Only the Web has no heading levels, so naui matches the other platforms
/// with CSS. This looks at the values after the browser has resolved them, not at
/// the specified values.
#[wasm_bindgen_test]
fn label_style_and_color_change_the_rendered_text() {
    with_ui(|ui| {
        let label = ui.label("見出し")?;
        let _mounted = Mounted::new(&label);
        let element: HtmlElement = label.native_element().unchecked_into();
        let resolved = |property: &str| {
            web_sys::window()
                .and_then(|w| w.get_computed_style(&element).ok().flatten())
                .and_then(|style| style.get_property_value(property).ok())
                .unwrap_or_default()
        };
        let font_size = || {
            resolved("font-size")
                .trim_end_matches("px")
                .parse::<f64>()
                .expect("font-size が px で返ること")
        };

        // 大きい段階ほど大きく描かれる。
        let ramp = [
            TextStyle::Caption,
            TextStyle::Body,
            TextStyle::Subtitle,
            TextStyle::Title,
            TextStyle::LargeTitle,
        ];
        let mut sizes: Vec<(TextStyle, f64)> = Vec::new();
        for style in ramp {
            label.set_style(style);
            sizes.push((style, font_size()));
        }
        for pair in sizes.windows(2) {
            assert!(
                pair[1].1 > pair[0].1,
                "段階が上がるほど大きくなること: {:?} {} / {:?} {}",
                pair[0].0,
                pair[0].1,
                pair[1].0,
                pair[1].1
            );
        }

        // `Heading` は本文と同じ大きさで、太さだけが違う。
        label.set_style(TextStyle::Body);
        let body_size = font_size();
        let body_weight = resolved("font-weight");
        label.set_style(TextStyle::Heading);
        assert!(
            (font_size() - body_size).abs() < 0.5,
            "見出しは本文と同じ大きさであること: {body_size} / {}",
            font_size()
        );
        assert_ne!(
            resolved("font-weight"),
            body_weight,
            "見出しは本文と違う太さであること"
        );

        // 本文へ戻すと naui の指定は消え、ブラウザ既定へ返る。
        label.set_style(TextStyle::Body);
        let style = element.style();
        assert_eq!(
            style.get_property_value("font-size").unwrap_or_default(),
            ""
        );
        assert_eq!(
            style.get_property_value("font-weight").unwrap_or_default(),
            ""
        );

        // どの役割も、ブラウザが解釈できる色として書かれる (指定を捨てられない)。
        for color in TextColor::ALL {
            label.set_color(color);
            assert_eq!(
                element
                    .style()
                    .get_property_value("color")
                    .unwrap_or_default()
                    .is_empty(),
                color == TextColor::Default,
                "{color:?} の指定がブラウザに受け取られること"
            );
            assert!(
                !resolved("color").is_empty(),
                "{color:?} の色が解決できていない"
            );
        }

        // `light-dark()` で決めている 3 つは、互いに違う色として解決される。
        // システム色に任せている `Secondary` と `Accent` は**ブラウザ次第**で、
        // Chromium はアクセントカラーを出さずに灰色を返す。
        let mut seen: Vec<String> = Vec::new();
        for color in [TextColor::Success, TextColor::Warning, TextColor::Danger] {
            label.set_color(color);
            let current = resolved("color");
            assert!(
                !seen.contains(&current),
                "{color:?} が別の役割と同じ色になっている: {current} \
                 (light-dark() が効いていない可能性)"
            );
            seen.push(current);
        }

        label.set_color(TextColor::Default);
        assert_eq!(
            element
                .style()
                .get_property_value("color")
                .unwrap_or_default(),
            "",
            "既定へ戻すと色の指定が消えること"
        );
        Ok(())
    });
}

/// `set_color` of the headings and labels colors the text alone, and it stays when the
/// text is written again.
#[wasm_bindgen_test]
fn text_colors_reach_headings_and_labels() {
    with_ui(|ui| {
        let expander = ui.expander("Details")?;
        let body = ui.label("Body")?;
        expander.set_child(&body);
        let group = ui.group("Group")?;
        let inside = ui.label("Inside")?;
        group.set_child(&inside);
        let checkbox = ui.checkbox("Check")?;
        let toggle = ui.toggle("Switch")?;
        let radio = ui.radio_group()?;
        radio.set_items(&["One", "Two"]);
        let stack = ui.stack(Orientation::Vertical)?;
        let widgets: [&dyn Widget; 5] = [&expander, &group, &checkbox, &toggle, &radio];
        for widget in widgets {
            stack.append(widget);
        }
        let _mounted = Mounted::new(&stack);
        let root = stack.native_element();
        let plain = computed(&root, "color");
        // 既定と違う色で描かれる要素の文字。入れ物が染まれば中身の文字も混ざる。
        let colored = || {
            let all = root.query_selector_all("*").expect("要素の一覧");
            (0..all.length())
                .filter_map(|index| all.item(index)?.dyn_into::<Element>().ok())
                .filter(|element| element.tag_name() != "INPUT")
                .filter(|element| computed(element, "color") != plain)
                .map(|element| element.text_content().unwrap_or_default())
                .collect::<Vec<_>>()
        };
        let set_color = |color| {
            expander.set_color(color);
            group.set_color(color);
            checkbox.set_color(color);
            toggle.set_color(color);
            radio.set_color(color);
        };

        assert!(colored().is_empty(), "既定では色が付かないこと");
        set_color(TextColor::Danger);
        assert_eq!(
            colored(),
            ["Details", "Group", "Check", "Switch", "One", "Two"],
            "文字だけが染まること"
        );
        let summary = root
            .query_selector("summary")
            .expect("検索")
            .expect("summary");
        assert_eq!(computed(&summary, "color"), plain, "三角は染めないこと");

        expander.set_text("Other");
        assert_eq!(expander.text(), "Other");
        assert_eq!(summary.text_content().as_deref(), Some("Other"));
        group.set_text("Named");
        radio.set_items(&["Three"]);
        for enabled in [false, true] {
            expander.set_enabled(enabled);
            checkbox.set_enabled(enabled);
        }
        assert_eq!(
            colored(),
            ["Other", "Named", "Check", "Switch", "Three"],
            "書き直しても残ること"
        );

        set_color(TextColor::Default);
        assert!(colored().is_empty(), "既定へ戻ること");
        Ok(())
    });
}

#[wasm_bindgen_test]
fn label_text_round_trips() {
    with_ui(|ui| {
        let label = ui.label("はじめ")?;
        assert_eq!(label.text(), "はじめ");
        label.set_text("あと");
        assert_eq!(label.text(), "あと");
        Ok(())
    });
}

fn sample_rich_text() -> RichText {
    RichText::new()
        .text("a ")
        .bold("b ")
        .colored("c ", TextColor::Danger)
        .link("d", "https://example.com/d")
}

#[wasm_bindgen_test]
fn rich_text_maps_to_elements() {
    with_ui(|ui| {
        let label = ui.label("")?;
        label.set_rich_text(&sample_rich_text());
        assert_eq!(label.text(), "a b c d");

        let element = label.native_element();
        let bold = element.query_selector("b").unwrap().expect("<b>");
        assert_eq!(bold.text_content().as_deref(), Some("b "));
        let colored: web_sys::HtmlElement = element
            .query_selector("span")
            .unwrap()
            .expect("<span>")
            .unchecked_into();
        assert_eq!(colored.text_content().as_deref(), Some("c "));
        assert!(
            !colored
                .style()
                .get_property_value("color")
                .unwrap()
                .is_empty(),
            "役割の色が当たること"
        );
        let link = element.query_selector("a").unwrap().expect("<a>");
        assert_eq!(link.text_content().as_deref(), Some("d"));
        assert_eq!(
            link.get_attribute("href").as_deref(),
            Some("https://example.com/d")
        );
        assert_eq!(link.get_attribute("target").as_deref(), Some("_blank"));

        // アプリの文字は HTML として読まれない。
        label.set_rich_text(&RichText::new().bold("<i>&</i>"));
        assert_eq!(label.text(), "<i>&</i>");
        assert!(element.query_selector("i").unwrap().is_none());
        Ok(())
    });
}

/// `render` sets the same content every time, so the elements, which hold the
/// selection and the keyboard focus, must stay the same.
#[wasm_bindgen_test]
fn rich_text_same_content_keeps_the_elements() {
    with_ui(|ui| {
        let label = ui.label("")?;
        label.set_rich_text(&sample_rich_text());
        let element = label.native_element();
        let link = element.query_selector("a").unwrap().expect("<a>");

        // 作り方が違っても、見せるものが同じなら同じ内容。
        label.set_rich_text(
            &RichText::new()
                .text("a")
                .text(" ")
                .bold("b ")
                .colored("c ", TextColor::Danger)
                .link("d", "https://example.com/d"),
        );
        assert!(element.contains(Some(&link)), "同じ要素のままであること");

        label.set_rich_text(&RichText::new().bold("a b c d"));
        assert!(!element.contains(Some(&link)), "内容が変われば書き換わる");
        assert_eq!(element.child_element_count(), 1);
        Ok(())
    });
}

#[wasm_bindgen_test]
fn rich_text_goes_back_to_plain_text() {
    with_ui(|ui| {
        let label = ui.label("")?;
        let element = label.native_element();

        // 文字が同じでも、飾りは外れる。
        label.set_rich_text(&RichText::new().bold("abc").link("d", "x:y"));
        label.set_text("abcd");
        assert_eq!(label.text(), "abcd");
        assert_eq!(element.child_element_count(), 0);

        // 飾りの無い RichText は set_text と同じ。
        label.set_rich_text(&RichText::new().bold("a"));
        label.set_rich_text(&RichText::new().text("a<b"));
        assert_eq!(label.text(), "a<b");
        assert_eq!(element.child_element_count(), 0);

        label.set_rich_text(&RichText::new());
        assert_eq!(label.text(), "");
        Ok(())
    });
}

#[wasm_bindgen_test]
fn rich_text_link_click_reaches_on_link() {
    with_ui(|ui| {
        let label = ui.label("")?;
        let element = label.native_element();
        label.set_rich_text(
            &RichText::new()
                .text("open ")
                .run(TextRun::new("here").bold().link("app:first")),
        );

        let seen = Rc::new(RefCell::new(Vec::<String>::new()));
        {
            let seen = seen.clone();
            let again = label.clone();
            label.on_link(move |href| {
                seen.borrow_mut().push(href.to_string());
                // 通知の中で中身を変えられる (`render` はここから走る)。
                again.set_rich_text(&RichText::new().link("there", "app:second"));
                EventResponse::Handled
            });
        }
        // リンクの中の `<b>` を押しても、`<a>` の href が届く。
        let inner: web_sys::HtmlElement = element
            .query_selector("a b")
            .unwrap()
            .expect("リンクの中の太字")
            .unchecked_into();
        inner.click();
        assert_eq!(*seen.borrow(), ["app:first"]);
        assert_eq!(label.text(), "there");

        // リンクの外を押しても通知しない。
        label.set_rich_text(&RichText::new().bold("plain").link("there", "app:second"));
        let outside: web_sys::HtmlElement = element
            .query_selector("b")
            .unwrap()
            .expect("太字")
            .unchecked_into();
        outside.click();
        assert_eq!(seen.borrow().len(), 1);

        // Handled はブラウザに辿らせない。
        let link = element.query_selector("a").unwrap().expect("<a>");
        let event = web_sys::MouseEvent::new_with_mouse_event_init_dict("click", &{
            let init = web_sys::MouseEventInit::new();
            init.set_bubbles(true);
            init.set_cancelable(true);
            init
        })
        .unwrap();
        link.dispatch_event(&event).unwrap();
        assert!(event.default_prevented());
        Ok(())
    });
}

// ------------------------------------------------------ Stack / Grid / Tabs

/// Takes out the text of the children laid out in a `<div>`, in order.
fn child_texts(widget: &dyn Widget) -> Vec<String> {
    let element = widget.native_element();
    let children = element.children();
    (0..children.length())
        .filter_map(|index| children.item(index))
        .map(|child| child.text_content().unwrap_or_default())
        .collect()
}

/// A `Stack` can insert, remove and clear children later.
/// `set_sizing` after appending reaches the stack's layout, on both axes.
#[wasm_bindgen_test]
fn sizing_after_append_reaches_the_stack() {
    with_ui(|ui| {
        let column = ui.stack(Orientation::Vertical)?;
        column.set_sizing(Sizing::fixed(400.0, 100.0));
        let wide = ui.button("広がる")?;
        column.append(&wide);
        let row = ui.stack(Orientation::Horizontal)?;
        row.set_sizing(Sizing::fixed(400.0, 40.0));
        let grow = ui.button("伸びる")?;
        row.append(&grow);
        row.append(&ui.button("固定")?);
        let _column = Mounted::new(&column);
        let _row = Mounted::new(&row);

        wide.set_sizing(Sizing::fill_width());
        grow.set_sizing(Sizing::fill_width());
        let wide_width = wide.native_element().get_bounding_client_rect().width();
        let grow_width = grow.native_element().get_bounding_client_rect().width();
        assert!(
            (wide_width - 400.0).abs() < 0.5,
            "あとからの交差軸の Fill がスタックの幅になること: {wide_width}"
        );
        assert!(
            grow_width > 250.0,
            "あとからの主軸の Fill が余りを受け取ること: {grow_width}"
        );

        wide.set_sizing(Sizing::AUTO);
        let restored = wide.native_element().get_bounding_client_rect().width();
        assert!(
            restored < 200.0,
            "指定を戻せば中身の幅へ戻ること: {restored}"
        );
        Ok(())
    });
}

/// `set_sizing` after attaching reaches the placement within the grid cell.
#[wasm_bindgen_test]
fn sizing_after_attach_reaches_the_grid() {
    with_ui(|ui| {
        let grid = ui.grid()?;
        grid.set_column_track(0, naui_core::Track::FILL);
        grid.set_sizing(Sizing::fixed(400.0, 100.0));
        let button = ui.button("広がる")?;
        grid.attach(&button, GridCell::new(0, 0));
        let _mounted = Mounted::new(&grid);

        let before = button.native_element().get_bounding_client_rect().width();
        assert!(before < 200.0, "指定前は中身の幅であること: {before}");
        button.set_sizing(Sizing::fill_width());
        let filled = button.native_element().get_bounding_client_rect().width();
        assert!(
            (filled - 400.0).abs() < 0.5,
            "あとから指定してもマスいっぱいに広がること: {filled}"
        );
        button.set_sizing(Sizing::AUTO);
        let restored = button.native_element().get_bounding_client_rect().width();
        assert!(
            (restored - before).abs() < 0.5,
            "指定を戻せば中身の幅へ戻ること: {before} / {restored}"
        );
        Ok(())
    });
}

/// A `Stack` with a breakpoint lays its children out side by side once it is at least
/// that wide (its padding included) and one above the other below it, before the page
/// is painted at the new width. Going back takes a few pixels less, a field being typed
/// into keeps its focus, and the browser reports no `ResizeObserver` loop.
#[wasm_bindgen_test]
async fn stack_breakpoint_follows_its_width() {
    let errors = Rc::new(RefCell::new(Vec::<String>::new()));
    let on_error = wasm_bindgen::closure::Closure::<dyn FnMut(JsValue)>::new({
        let errors = errors.clone();
        move |event: JsValue| {
            let message = js_sys::Reflect::get(&event, &JsValue::from_str("message"))
                .ok()
                .and_then(|message| message.as_string())
                .unwrap_or_default();
            errors.borrow_mut().push(message);
        }
    });
    let window = web_sys::window().expect("window");
    window
        .add_event_listener_with_callback("error", on_error.as_ref().unchecked_ref())
        .expect("error の購読");

    let mut kept = None;
    with_ui(|ui| {
        let outer = ui.stack(Orientation::Vertical)?;
        outer.set_sizing(Sizing::fixed(700.0, 300.0));
        let form = ui.stack(Orientation::Vertical)?;
        form.set_sizing(Sizing::fill_width());
        form.set_padding(Padding::all(10.0));
        let field = ui.text_input("")?;
        let first = ui.button("前")?;
        let last = ui.button("後")?;
        form.append(&field);
        form.append(&first);
        form.append(&last);
        outer.append(&form);
        form.set_breakpoint(Some(naui_core::Breakpoint::new(
            500.0,
            Orientation::Horizontal,
        )));
        assert_eq!(
            form.current_orientation(),
            Orientation::Vertical,
            "並ぶ前は自分の向きのままであること"
        );
        let mounted = Mounted::new(&outer);
        kept = Some((mounted, outer, form, field, first, last));
        Ok(())
    });
    let (_mounted, outer, form, field, first, last) = kept.expect("組み立て");
    frames_until(|| form.current_orientation() == Orientation::Horizontal).await;
    assert_eq!(
        form.current_orientation(),
        Orientation::Horizontal,
        "しきい値より広ければ横に並ぶこと"
    );
    assert_eq!(form.orientation(), Orientation::Vertical);
    assert_eq!(computed(&form.native_element(), "flex-direction"), "row");
    let (a, b) = (
        first.native_element().get_bounding_client_rect(),
        last.native_element().get_bounding_client_rect(),
    );
    assert!(
        (a.top() - b.top()).abs() < 1.0 && b.left() >= a.right() - 0.5,
        "子が 1 行に並ぶこと: {} / {}",
        a.right(),
        b.left()
    );

    let input: HtmlElement = field.native_element().unchecked_into();
    input.focus().expect("フォーカス");
    let resize = |width: f64| outer.set_sizing(Sizing::fixed(width, 300.0));
    let check = |width: f64, expected: Orientation, message: &str| {
        assert_eq!(
            form.current_orientation(),
            expected,
            "{message} (幅 {width})"
        );
    };
    for (width, expected, message) in [
        (480.0, Orientation::Vertical, "しきい値より狭ければ縦に積む"),
        (496.0, Orientation::Vertical, "しきい値に届くまでは縦のまま"),
        (500.0, Orientation::Horizontal, "ちょうどしきい値で横に並ぶ"),
        (
            494.0,
            Orientation::Horizontal,
            "しきい値のすぐ下では戻らない",
        ),
        (490.0, Orientation::Vertical, "遊びを越えて狭まれば縦に戻る"),
    ] {
        resize(width);
        frames_until(|| form.current_orientation() == expected).await;
        // 変わらないはずの所では、監視を付け直したあとの報告まで待ってから見る。
        next_frames().await;
        check(width, expected, message);
    }
    let document = window.document().expect("document");
    assert!(
        document
            .active_element()
            .is_some_and(|active| active == *input.as_ref()),
        "向きが切り替わっても入力欄のフォーカスが外れないこと"
    );

    // 描く前に切り替える。あとから作った ResizeObserver は同じフレームの中で
    // naui の後に呼ばれるので、そこではもう横に並んでいる。
    let painted = Rc::new(RefCell::new(Vec::new()));
    let watch = wasm_bindgen::closure::Closure::<dyn FnMut(JsValue)>::new({
        let painted = painted.clone();
        let element = form.native_element();
        move |_: JsValue| {
            let width = element.get_bounding_client_rect().width();
            painted
                .borrow_mut()
                .push((width, computed(&element, "flex-direction")));
        }
    });
    let observer =
        web_sys::ResizeObserver::new(watch.as_ref().unchecked_ref()).expect("ResizeObserver");
    observer.observe(&outer.native_element());
    next_frames().await;
    painted.borrow_mut().clear();
    resize(700.0);
    next_frames().await;
    observer.disconnect();
    assert_eq!(
        painted
            .borrow()
            .first()
            .map(|(_, direction)| direction.as_str()),
        Some("row"),
        "広がった幅の最初の報告で、もう横に並んでいること: {:?}",
        painted.borrow()
    );

    form.set_breakpoint(None);
    assert_eq!(
        computed(&form.native_element(), "flex-direction"),
        "column",
        "しきい値を外すと自分の向きへすぐ戻ること"
    );
    // しきい値の向きの側にいる間に自分の向きを変えても、並びはしきい値の向きのまま。
    form.set_breakpoint(Some(naui_core::Breakpoint::new(
        400.0,
        Orientation::Vertical,
    )));
    form.set_orientation(Orientation::Horizontal);
    assert_eq!(form.orientation(), Orientation::Horizontal);
    assert_eq!(form.current_orientation(), Orientation::Vertical);
    resize(380.0);
    frames_until(|| form.current_orientation() == Orientation::Horizontal).await;
    check(
        380.0,
        Orientation::Horizontal,
        "狭まれば新しい自分の向きになる",
    );

    window
        .remove_event_listener_with_callback("error", on_error.as_ref().unchecked_ref())
        .expect("error の購読の解除");
    let loops: Vec<_> = errors
        .borrow()
        .iter()
        .filter(|message| message.contains("ResizeObserver"))
        .cloned()
        .collect();
    assert!(
        loops.is_empty(),
        "ResizeObserver のループが報告されないこと: {loops:?}"
    );
}

/// Collects the messages of the page's `error` events while it is alive.
struct PageErrors {
    messages: Rc<RefCell<Vec<String>>>,
    listener: wasm_bindgen::closure::Closure<dyn FnMut(JsValue)>,
}

impl PageErrors {
    fn listen() -> Self {
        let messages = Rc::new(RefCell::new(Vec::new()));
        let listener = wasm_bindgen::closure::Closure::<dyn FnMut(JsValue)>::new({
            let messages = messages.clone();
            move |event: JsValue| {
                let message = js_sys::Reflect::get(&event, &JsValue::from_str("message"))
                    .ok()
                    .and_then(|message| message.as_string())
                    .unwrap_or_default();
                messages.borrow_mut().push(message);
            }
        });
        web_sys::window()
            .expect("window")
            .add_event_listener_with_callback("error", listener.as_ref().unchecked_ref())
            .expect("error の購読");
        Self { messages, listener }
    }

    /// The `ResizeObserver` loop reports seen so far.
    fn resize_loops(&self) -> Vec<String> {
        self.messages
            .borrow()
            .iter()
            .filter(|message| message.contains("ResizeObserver"))
            .cloned()
            .collect()
    }
}

impl Drop for PageErrors {
    fn drop(&mut self) {
        if let Some(window) = web_sys::window() {
            let _ = window.remove_event_listener_with_callback(
                "error",
                self.listener.as_ref().unchecked_ref(),
            );
        }
    }
}

/// A stack switching inside other stacks with breakpoints resizes them in the same
/// frame: a parent with an `Auto` height gets shorter, and a sibling in a row gets
/// another width. Neither is reported as a `ResizeObserver` loop.
#[wasm_bindgen_test]
async fn nested_stack_breakpoints_do_not_loop() {
    let errors = PageErrors::listen();
    let mut kept = None;
    with_ui(|ui| {
        let outer = ui.stack(Orientation::Vertical)?;
        outer.set_sizing(Sizing::fixed(700.0, 400.0));
        // 親は 700 では切り替わらないが、子が横に並ぶと背が縮む。
        let parent = ui.stack(Orientation::Vertical)?;
        parent.set_sizing(Sizing::fill_width());
        parent.set_breakpoint(Some(naui_core::Breakpoint::new(
            1000.0,
            Orientation::Horizontal,
        )));
        let child = ui.stack(Orientation::Vertical)?;
        child.set_sizing(Sizing::fill_width());
        for title in ["一", "二", "三"] {
            child.append(&ui.button(title)?);
        }
        child.set_breakpoint(Some(naui_core::Breakpoint::new(
            500.0,
            Orientation::Horizontal,
        )));
        parent.append(&child);
        // 横の並びで両方が余りを分け合うと、片方が向きを変えて中身の幅が
        // 変わるだけで、隣の幅も変わる。
        let row = ui.stack(Orientation::Horizontal)?;
        row.set_sizing(Sizing::fill_width());
        let left = ui.stack(Orientation::Vertical)?;
        left.set_sizing(Sizing::fill_width());
        for title in ["左の一つ目", "左の二つ目"] {
            left.append(&ui.button(title)?);
        }
        left.set_breakpoint(Some(naui_core::Breakpoint::new(
            250.0,
            Orientation::Horizontal,
        )));
        let right = ui.stack(Orientation::Vertical)?;
        right.set_sizing(Sizing::fill_width());
        right.append(&ui.button("右")?);
        right.set_breakpoint(Some(naui_core::Breakpoint::new(
            2000.0,
            Orientation::Horizontal,
        )));
        row.append(&left);
        row.append(&right);
        parent.append(&row);
        outer.append(&parent);
        let mounted = Mounted::new(&outer);
        kept = Some((mounted, outer, parent, child, left));
        Ok(())
    });
    let (_mounted, _outer, parent, child, left) = kept.expect("組み立て");
    frames_until(|| {
        child.current_orientation() == Orientation::Horizontal
            && left.current_orientation() == Orientation::Horizontal
    })
    .await;
    next_frames().await;
    assert_eq!(child.current_orientation(), Orientation::Horizontal);
    assert_eq!(left.current_orientation(), Orientation::Horizontal);
    assert_eq!(parent.current_orientation(), Orientation::Vertical);
    let loops = errors.resize_loops();
    assert!(
        loops.is_empty(),
        "ResizeObserver のループが報告されないこと: {loops:?}"
    );
}

/// `AdaptivePanes` shows the list (at its fixed width) and the detail side by side
/// while at least the breakpoint wide and one at a time below it, before the page
/// is painted at the new width. While only the detail is shown, the back button
/// returns to the list, notifies, and takes the focus out of the hidden detail.
#[wasm_bindgen_test]
async fn adaptive_panes_follow_their_width() {
    let mut kept = None;
    with_ui(|ui| {
        let outer = ui.stack(Orientation::Vertical)?;
        outer.set_sizing(Sizing::fixed(800.0, 300.0));
        let panes = ui.adaptive_panes()?;
        panes.set_sizing(Sizing::fill());
        let list = ui.button("一覧")?;
        let field = ui.text_input("詳細")?;
        panes.set_list(&list);
        panes.set_detail(&field);
        outer.append(&panes);
        assert!(!panes.is_collapsed(), "並ぶ前は 2 区画であること");
        let mounted = Mounted::new(&outer);
        kept = Some((mounted, outer, panes, list, field));
        Ok(())
    });
    let (_mounted, outer, panes, list, field) = kept.expect("組み立て");
    let backs = Rc::new(Cell::new(0));
    panes.on_back({
        let backs = backs.clone();
        move || backs.set(backs.get() + 1)
    });
    next_frames().await;
    let shown = |widget: &dyn Widget| {
        let rect = widget.native_element().get_bounding_client_rect();
        rect.width() > 0.0 && rect.height() > 0.0
    };
    let back = panes.native_back_button();
    assert!(!panes.is_collapsed());
    assert!(shown(&list) && shown(&field) && back.hidden());
    let (l, d) = (
        list.native_element().get_bounding_client_rect(),
        field.native_element().get_bounding_client_rect(),
    );
    assert!(
        (l.width() - naui_core::DEFAULT_LIST_PANE_WIDTH).abs() < 0.5 && d.left() >= l.right(),
        "一覧が決まった幅で左に、詳細がその右に並ぶこと: {} / {}",
        l.width(),
        d.left()
    );

    panes.show(Pane::Detail);
    assert!(
        shown(&list) && back.hidden(),
        "2 区画のときは戻るボタンを出さない"
    );

    let resize = |width: f64| outer.set_sizing(Sizing::fixed(width, 300.0));
    resize(500.0);
    frames_until(|| panes.is_collapsed()).await;
    assert!(
        panes.is_collapsed(),
        "しきい値より狭ければ 1 区画になること"
    );
    assert!(
        !shown(&list) && shown(&field) && !back.hidden(),
        "広いときに選んだ詳細が戻るボタン付きで出ること"
    );
    assert!(
        back.text_content()
            .is_some_and(|text| text.contains(naui_core::ui_strings().back)),
        "戻るボタンに naui の文字列が付くこと"
    );

    let input: HtmlElement = field.native_element().unchecked_into();
    input.focus().expect("フォーカス");
    back.click();
    assert_eq!(backs.get(), 1, "戻るボタンで on_back が呼ばれること");
    assert_eq!(panes.visible_pane(), Pane::List);
    assert!(shown(&list) && !shown(&field) && back.hidden());
    let document = web_sys::window()
        .and_then(|window| window.document())
        .expect("document");
    assert!(
        document
            .active_element()
            .is_some_and(|active| active == list.native_element()),
        "隠れた詳細からフォーカスが一覧へ移ること"
    );
    panes.show(Pane::Detail);
    panes.show(Pane::List);
    assert_eq!(backs.get(), 1, "show では on_back を呼ばないこと");

    for (width, collapsed, message) in [
        (636.0, true, "しきい値に届くまでは 1 区画のまま"),
        (640.0, false, "ちょうどしきい値で 2 区画になる"),
        (634.0, false, "しきい値のすぐ下では 1 区画に戻らない"),
        (630.0, true, "遊びを越えて狭まれば 1 区画に戻る"),
    ] {
        resize(width);
        frames_until(|| panes.is_collapsed() == collapsed).await;
        next_frames().await;
        assert_eq!(panes.is_collapsed(), collapsed, "{message} (幅 {width})");
    }

    panes.set_breakpoint(400.0);
    assert!(
        !panes.is_collapsed(),
        "しきい値を変えるといまの幅ですぐ決め直すこと"
    );
    panes.set_list_width(200.0);
    let l = list.native_element().get_bounding_client_rect();
    assert!(
        (l.width() - 200.0).abs() < 0.5,
        "一覧の幅を変えられること: {}",
        l.width()
    );
}

/// When the focus leaves a hidden pane, a detail with nothing focusable hands it to
/// the back button, and the pane's widgets may be replaced from the focus
/// notification that moving it sends.
#[wasm_bindgen_test]
async fn adaptive_panes_keep_a_place_for_the_focus() {
    let mut kept = None;
    with_ui(|ui| {
        let outer = ui.stack(Orientation::Vertical)?;
        outer.set_sizing(Sizing::fixed(500.0, 300.0));
        let panes = ui.adaptive_panes()?;
        panes.set_sizing(Sizing::fill());
        let field = ui.text_input("一覧")?;
        let replacement = ui.button("差し替えた一覧")?;
        panes.set_list(&field);
        panes.set_detail(&ui.label("ラベルだけの詳細")?);
        outer.append(&panes);
        let mounted = Mounted::new(&outer);
        kept = Some((mounted, outer, panes, field, replacement));
        Ok(())
    });
    let (_mounted, _outer, panes, field, replacement) = kept.expect("組み立て");
    frames_until(|| panes.is_collapsed()).await;
    assert!(
        panes.is_collapsed(),
        "しきい値より狭いので 1 区画であること"
    );
    let document = web_sys::window()
        .and_then(|window| window.document())
        .expect("document");
    let back = panes.native_back_button();

    assert!(field.request_focus());
    panes.show(Pane::Detail);
    assert!(
        document
            .active_element()
            .is_some_and(|active| active == *back.as_ref()),
        "フォーカスを受けない詳細の代わりに、戻るボタンへ移ること"
    );

    // 一覧へ戻すと入力欄がフォーカスを受け、その通知の中で一覧を差し替える。
    let replaced = Rc::new(Cell::new(false));
    field.on_focus_change({
        let panes = panes.downgrade();
        let replacement = replacement.clone();
        let replaced = replaced.clone();
        move |focused| {
            if let (true, Some(panes)) = (focused && !replaced.get(), panes.upgrade()) {
                replaced.set(true);
                panes.set_list(&replacement);
            }
        }
    });
    back.click();
    assert!(
        replaced.get(),
        "一覧へ戻ったときに入力欄がフォーカスを受けること"
    );
    assert!(
        replacement.native_element().is_connected(),
        "フォーカスの通知の中から一覧を差し替えられること"
    );
}

/// The breakpoint is measured on the stack's border box, so growing only its
/// padding (the content keeps its width) still crosses it.
#[wasm_bindgen_test]
async fn stack_breakpoint_follows_its_padding() {
    let mut kept = None;
    with_ui(|ui| {
        // 横の Stack の子は中身の幅になるので、パディングの分だけ外幅が変わる。
        let outer = ui.stack(Orientation::Horizontal)?;
        let form = ui.stack(Orientation::Vertical)?;
        form.set_padding(Padding::all(10.0));
        let item = ui.button("項目")?;
        item.set_sizing(Sizing::fixed(480.0, 30.0));
        form.append(&item);
        outer.append(&form);
        form.set_breakpoint(Some(naui_core::Breakpoint::new(
            510.0,
            Orientation::Horizontal,
        )));
        let mounted = Mounted::new(&outer);
        kept = Some((mounted, outer, form, item));
        Ok(())
    });
    let (_mounted, _outer, form, _item) = kept.expect("組み立て");
    next_frames().await;
    let width = form.native_element().get_bounding_client_rect().width();
    assert!(
        (width - 500.0).abs() < 0.5,
        "外幅は中身とパディング: {width}"
    );
    assert_eq!(form.current_orientation(), Orientation::Vertical);

    form.set_padding(Padding::all(20.0));
    frames_until(|| form.current_orientation() == Orientation::Horizontal).await;
    assert_eq!(
        form.current_orientation(),
        Orientation::Horizontal,
        "パディングだけで外幅がしきい値を越えても横に並ぶこと"
    );
}

/// Switching a `Stack`'s orientation rewrites `flex-direction` and what each child
/// set for the previous main axis: `Fill` on the width stretches a child across a
/// column and hands it the leftover width of a row. Later `set_sizing` calls follow
/// the new direction.
#[wasm_bindgen_test]
fn stack_switches_orientation() {
    with_ui(|ui| {
        let stack = ui.stack(Orientation::Vertical)?;
        stack.set_sizing(Sizing::fixed(400.0, 200.0));
        stack.set_spacing(8.0);
        let first = ui.button("前")?;
        let wide = ui.button("広がる")?;
        wide.set_sizing(Sizing::fill_width());
        stack.append(&first);
        stack.append(&wide);
        let _mounted = Mounted::new(&stack);
        let rect = |widget: &dyn Widget| widget.native_element().get_bounding_client_rect();
        let style = |widget: &dyn Widget| {
            widget
                .native_element()
                .unchecked_into::<HtmlElement>()
                .style()
        };
        let outer = rect(&stack);
        assert!(
            (rect(&wide).width() - 400.0).abs() < 0.5,
            "縦並びでは幅の Fill がスタックの幅になること"
        );

        stack.set_orientation(Orientation::Horizontal);
        assert_eq!(stack.orientation(), Orientation::Horizontal);
        let (a, b) = (rect(&first), rect(&wide));
        assert!(
            (b.left() - a.right() - 8.0).abs() < 0.5 && (a.top() - b.top()).abs() < 1.0,
            "間隔を空けて横に並ぶこと: {} / {}",
            a.right(),
            b.left()
        );
        assert!(
            (b.right() - outer.right()).abs() < 0.5,
            "幅の Fill が横の余りを受け取ること: {} / {}",
            b.right(),
            outer.right()
        );
        assert_eq!(
            style(&wide)
                .get_property_value("align-self")
                .ok()
                .as_deref(),
            Some(""),
            "前の交差軸のための stretch を持ち越さないこと"
        );
        first.set_sizing(Sizing::fill_height());
        let tall = rect(&first).height();
        assert!(
            (tall - 200.0).abs() < 0.5,
            "向きを変えたあとの set_sizing が新しい交差軸に効くこと: {tall}"
        );
        first.set_sizing(Sizing::AUTO);

        stack.set_orientation(Orientation::Vertical);
        let (a, b) = (rect(&first), rect(&wide));
        assert!(
            (b.top() - a.bottom() - 8.0).abs() < 0.5,
            "縦へ戻すと間隔を空けて縦に並ぶこと: {} / {}",
            a.bottom(),
            b.top()
        );
        assert!(
            (b.width() - 400.0).abs() < 0.5,
            "縦へ戻すと幅の Fill がスタックの幅へ戻ること: {}",
            b.width()
        );
        assert_eq!(
            style(&wide).get_property_value("flex-grow").ok().as_deref(),
            Some(""),
            "前の主軸のための flex-grow を持ち越さないこと"
        );
        Ok(())
    });
}

/// A child moved from a `Grid` into a `Stack` follows the stack, with nothing left
/// over from the grid cell.
#[wasm_bindgen_test]
fn moved_child_follows_the_new_parent() {
    with_ui(|ui| {
        let grid = ui.grid()?;
        let child = ui.button("移る")?;
        child.set_sizing(Sizing::fill().max_height(30.0));
        grid.attach(&child, GridCell::new(0, 0));
        grid.remove(GridCell::new(0, 0));

        let stack = ui.stack(Orientation::Vertical)?;
        stack.set_sizing(Sizing::fixed(300.0, 200.0));
        stack.append(&child);
        stack.append(&ui.button("下")?);
        let _mounted = Mounted::new(&stack);

        let style = child
            .native_element()
            .unchecked_into::<HtmlElement>()
            .style();
        for property in ["justify-self", "height"] {
            assert_eq!(
                style.get_property_value(property).ok().as_deref(),
                Some(""),
                "グリッドのための {property} を持ち越さないこと"
            );
        }
        let rect = child.native_element().get_bounding_client_rect();
        assert!(
            (rect.width() - 300.0).abs() < 0.5,
            "新しい親の幅になること: {}",
            rect.width()
        );
        Ok(())
    });
}

/// Inserting into or removing from a `Stack` does not move the focus out of a field
/// that has it.
#[wasm_bindgen_test]
fn stack_insert_keeps_focus() {
    with_ui(|ui| {
        let stack = ui.stack(Orientation::Vertical)?;
        let input = ui.text_input("")?;
        stack.append(&input);
        let _mounted = Mounted::new(&stack);
        assert!(input.request_focus());

        stack.insert(0, &ui.label("見出し")?);
        stack.append(&ui.label("末尾")?);
        stack.remove(0);
        let active = active_element().expect("activeElement");
        assert!(
            input.native_element().contains(Some(&active)),
            "ほかの子を出し入れしても入力欄がフォーカスを持つこと"
        );
        stack.set_orientation(Orientation::Horizontal);
        let active = active_element().expect("activeElement");
        assert!(
            input.native_element().contains(Some(&active)),
            "向きを変えても入力欄がフォーカスを持つこと"
        );
        Ok(())
    });
}

/// A widget moved to another container keeps the scroll position of the `Scroll`s
/// inside, as on the other platforms (the browser alone would show them from the
/// top again), while the focus leaves it.
#[wasm_bindgen_test]
fn moved_widget_keeps_its_scroll_position() {
    with_ui(|ui| {
        let root = ui.stack(Orientation::Vertical)?;
        let first = ui.stack(Orientation::Vertical)?;
        let second = ui.stack(Orientation::Vertical)?;
        root.append(&first);
        root.append(&second);
        let field = ui.text_input("")?;
        first.append(&field);
        let scroll = ui.scroll()?;
        scroll.set_sizing(Sizing::fixed(200.0, 80.0));
        let tall = ui.stack(Orientation::Vertical)?;
        for index in 0..30 {
            tall.append(&ui.label(&format!("行 {index}"))?);
        }
        scroll.set_child(&tall);
        let pane = ui.stack(Orientation::Vertical)?;
        pane.append(&scroll);
        first.append(&pane);
        let _mounted = Mounted::new(&root);
        assert!(field.request_focus());
        scroll.scroll_to(0.0, 200.0);
        assert_eq!(scroll.metrics().y, 200.0);

        // Scroll そのものと、Scroll を含む入れ物の両方を移す。
        first.remove(1);
        first.remove(0);
        second.append(&field);
        second.append(&pane);
        assert_eq!(
            scroll.metrics().y,
            200.0,
            "入れ物ごと移してもスクロール位置が残ること"
        );
        pane.remove(0);
        second.append(&scroll);
        assert_eq!(
            scroll.metrics().y,
            200.0,
            "Scroll そのものを移してもスクロール位置が残ること"
        );
        // 文書に載っていない入れ物を経由しても、載った時点で位置が戻る。
        // 大きさは移す前と同じなので、ResizeObserver は呼ばれない。
        second.remove(1);
        let detached = ui.stack(Orientation::Vertical)?;
        detached.append(&scroll);
        second.append(&detached);
        assert_eq!(
            scroll.metrics().y,
            200.0,
            "載っていない入れ物を経由して戻してもスクロール位置が残ること"
        );
        let focused =
            active_element().is_some_and(|active| field.native_element().contains(Some(&active)));
        assert!(!focused, "移した入力欄からはフォーカスが外れること");
        Ok(())
    });
}

/// A pane moved into a tab keeps the scroll position of the `Scroll` inside. The
/// tab's area is put into the document after the pane is placed in it, so the
/// position has to be restored once the tab is in the document; with the same size
/// before and after, `ResizeObserver` does not report anything.
#[wasm_bindgen_test]
fn moved_into_a_tab_keeps_its_scroll_position() {
    with_ui(|ui| {
        let root = ui.stack(Orientation::Vertical)?;
        let pane = ui.stack(Orientation::Vertical)?;
        let (scroll, _content) = tall_scroll(ui, 40)?;
        pane.append(&scroll);
        root.append(&pane);
        let tabs = ui.tabs()?;
        let _root = Mounted::new(&root);
        let _tabs = Mounted::new(&tabs);
        scroll.scroll_to(0.0, 200.0);
        assert_eq!(scroll.metrics().y, 200.0);

        root.remove(0);
        tabs.add_tab("移した", &pane);
        assert_eq!(
            scroll.metrics().y,
            200.0,
            "タブへ移してもスクロール位置が残ること"
        );
        Ok(())
    });
}

#[wasm_bindgen_test]
fn stack_inserts_and_removes_children() {
    with_ui(|ui| {
        let stack = ui.stack(Orientation::Vertical)?;
        let first = ui.label("A")?;
        stack.append(&first);
        stack.append(&ui.label("C")?);
        stack.insert(1, &ui.label("B")?);
        let _mounted = Mounted::new(&stack);

        assert_eq!(stack.len(), 3);
        assert_eq!(child_texts(&stack), ["A", "B", "C"]);

        // 範囲外の index は末尾へ足す。
        stack.insert(99, &ui.label("D")?);
        assert_eq!(child_texts(&stack), ["A", "B", "C", "D"]);

        stack.remove(1);
        assert_eq!(stack.len(), 3);
        assert_eq!(child_texts(&stack), ["A", "C", "D"]);

        // 範囲外の index は何もしない。
        stack.remove(9);
        assert_eq!(stack.len(), 3);

        stack.clear();
        assert!(stack.is_empty());
        assert!(child_texts(&stack).is_empty());
        assert!(
            first.native_element().parent_element().is_none(),
            "外した子は DOM からも抜けること"
        );

        // 空にした後もふつうに積める。
        stack.append(&ui.label("F")?);
        assert_eq!(child_texts(&stack), ["F"]);
        Ok(())
    });
}

/// Children of a `Grid` that fit their content stay at the start of the cell, and
/// only `Fill` children stretch to the cell's width.
///
/// CSS Grid stretches children by default (`justify-items: stretch`), which on the
/// Web alone would widen buttons and drop-downs to the whole cell. A `Fill` child
/// must also stretch when the browser's own stylesheet gives it a width
/// (`<progress>`).
#[wasm_bindgen_test]
fn grid_keeps_auto_children_at_the_start() {
    with_ui(|ui| {
        let grid = ui.grid()?;
        grid.set_column_track(0, naui_core::Track::Auto);
        grid.set_column_track(1, naui_core::Track::FILL);
        grid.set_column_track(2, naui_core::Track::Auto);
        grid.set_spacing(16.0, 8.0);
        grid.set_sizing(Sizing::fixed(600.0, 200.0));

        let name = ui.label("Button")?;
        let button = ui.button("Click")?;
        grid.attach(&name, GridCell::new(0, 0));
        grid.attach(&button, GridCell::new(1, 0).span(2, 1));

        let progress = ui.progress_bar()?;
        progress.set_sizing(Sizing::fill_width());
        let value = ui.label("40%")?;
        grid.attach(&ui.label("ProgressBar")?, GridCell::new(0, 1));
        grid.attach(&progress, GridCell::new(1, 1));
        grid.attach(&value, GridCell::new(2, 1));

        let combo = ui.combo_box()?;
        combo.set_items(&["System", "Light", "Dark"]);
        grid.attach(&combo, GridCell::new(1, 2));
        let _mounted = Mounted::new(&grid);

        let grid_rect = grid.native_element().get_bounding_client_rect();
        let button_rect = button.native_element().get_bounding_client_rect();
        let progress_rect = progress.native_element().get_bounding_client_rect();
        let value_rect = value.native_element().get_bounding_client_rect();
        let combo_rect = combo.native_element().get_bounding_client_rect();

        assert!(
            button_rect.width() < 200.0,
            "中身に合わせるボタンがマスの幅まで伸びないこと: {}",
            button_rect.width()
        );
        assert!(
            combo_rect.width() < 300.0,
            "中身に合わせる選択欄がマスの幅まで伸びないこと: {}",
            combo_rect.width()
        );
        assert!(
            (button_rect.left() - progress_rect.left()).abs() < 1.0,
            "伸びない子もマスの先頭に置かれること: {} / {}",
            button_rect.left(),
            progress_rect.left()
        );
        // Fill の子は、名前と値の列を除いた残りを受け取る。
        assert!(
            progress_rect.width() > 300.0,
            "Fill の子がマスの幅まで伸びること: {}",
            progress_rect.width()
        );
        assert!(
            progress_rect.right() <= value_rect.left() + 0.5
                && value_rect.right() <= grid_rect.right() + 0.5,
            "Fill の子が値の列と重ならないこと: {} / {}",
            progress_rect.right(),
            value_rect.left()
        );
        Ok(())
    });
}

/// A `Grid` can remove children by cell.
/// A `Fill` child with a maximum grows up to it and sits in the middle of a taller
/// cell vertically, as on GTK, WinUI and macOS. A `stretch` stopped by `max-height`
/// would sit at the top. Horizontally it stays at the start, as on the others.
#[wasm_bindgen_test]
fn grid_places_a_capped_fill_child_in_the_middle() {
    with_ui(|ui| {
        let grid = ui.grid()?;
        grid.set_column_track(0, naui_core::Track::FILL);
        grid.set_row_track(0, naui_core::Track::FILL);
        grid.set_sizing(Sizing::fixed(400.0, 300.0));
        let capped = ui.stack(Orientation::Vertical)?;
        capped.set_sizing(Sizing::fill().max_width(200.0).max_height(100.0));
        grid.attach(&capped, GridCell::new(0, 0));
        let _mounted = Mounted::new(&grid);

        let grid_rect = grid.native_element().get_bounding_client_rect();
        let rect = capped.native_element().get_bounding_client_rect();
        assert_eq!(
            (rect.width(), rect.height()),
            (200.0, 100.0),
            "上限まで広がる"
        );
        assert_eq!(rect.left(), grid_rect.left(), "横はマスの先頭");
        assert_eq!(rect.top() - grid_rect.top(), 100.0, "縦はマスの中央");

        // マスが上限より低ければ、マスに合わせて縮む。
        grid.set_sizing(Sizing::fixed(400.0, 60.0));
        let rect = capped.native_element().get_bounding_client_rect();
        assert_eq!(rect.height(), 60.0, "マスより大きくならない");
        Ok(())
    });
}

/// A `Flow` wraps its children onto new lines as `flex-wrap` does, and its height
/// follows its width. A `Fill` child takes the room left in its line and stretches
/// to the line's height; the alignment places a line without one, and `Fill` as an
/// alignment is the same as `Start`.
#[wasm_bindgen_test]
fn flow_wraps_onto_new_lines() {
    with_ui(|ui| {
        let flow = ui.flow()?;
        flow.set_spacing(10.0, 5.0);
        flow.set_sizing(Sizing::fixed(250.0, 0.0).height(naui_core::Length::Auto));
        let boxes = (0..3)
            .map(|_| {
                let child = ui.stack(Orientation::Vertical)?;
                child.set_sizing(Sizing::fixed(100.0, 20.0));
                flow.append(&child);
                Ok(child)
            })
            .collect::<Result<Vec<_>>>()?;
        let _mounted = Mounted::new(&flow);
        let rect = |widget: &dyn Widget| {
            let origin = flow.native_element().get_bounding_client_rect();
            let rect = widget.native_element().get_bounding_client_rect();
            (
                rect.left() - origin.left(),
                rect.top() - origin.top(),
                rect.width(),
                rect.height(),
            )
        };
        let height = || flow.native_element().get_bounding_client_rect().height();

        assert_eq!(height(), 45.0, "2 行");
        assert_eq!(rect(&boxes[1]), (110.0, 0.0, 100.0, 20.0));
        assert_eq!(rect(&boxes[2]), (0.0, 25.0, 100.0, 20.0));
        flow.set_sizing(Sizing::fixed(400.0, 0.0).height(naui_core::Length::Auto));
        assert_eq!(height(), 20.0, "広げると 1 行");
        assert_eq!(rect(&boxes[2]).0, 220.0);

        flow.set_align(Align::End);
        assert_eq!(rect(&boxes[0]).0, 80.0, "右寄せ");
        flow.set_align(Align::Center);
        assert_eq!(rect(&boxes[0]).0, 40.0, "中央");
        flow.set_align(Align::Fill);
        assert_eq!(
            rect(&boxes[0]),
            (0.0, 0.0, 100.0, 20.0),
            "Fill は Start と同じ"
        );

        flow.set_align(Align::End);
        boxes[1].set_sizing(Sizing::fill());
        assert_eq!(rect(&boxes[0]).0, 0.0, "Fill の子があれば揃えは効かない");
        assert_eq!(
            rect(&boxes[1]),
            (110.0, 0.0, 180.0, 20.0),
            "Fill の子が行の残りと行の高さを受け取る"
        );

        // 隠した子は場所も間隔も取らない。
        flow.set_align(Align::Start);
        boxes[1].set_visible(false);
        assert_eq!(rect(&boxes[2]).0, 110.0);
        Ok(())
    });
}

#[wasm_bindgen_test]
fn flow_inserts_and_removes_children() {
    with_ui(|ui| {
        let flow = ui.flow()?;
        let first = ui.label("一")?;
        let second = ui.label("二")?;
        let third = ui.label("三")?;
        flow.append(&first);
        flow.append(&third);
        flow.insert(1, &second);
        let _mounted = Mounted::new(&flow);
        assert_eq!(flow.len(), 3);
        assert_eq!(
            flow.native_element().text_content().unwrap_or_default(),
            "一二三"
        );
        flow.remove(0);
        assert!(first.native_element().parent_element().is_none());
        flow.remove(5);
        assert_eq!(flow.len(), 2);
        // 外さずにほかへ入れた子は、新しい親から取り上げない。
        let stack = ui.stack(Orientation::Vertical)?;
        stack.append(&second);
        flow.clear();
        assert!(flow.is_empty());
        assert!(third.native_element().parent_element().is_none());
        assert_eq!(
            second.native_element().parent_element(),
            Some(stack.native_element()),
            "Stack に移った子はそのまま"
        );
        Ok(())
    });
}

#[wasm_bindgen_test]
fn grid_removes_children_by_cell() {
    with_ui(|ui| {
        let grid = ui.grid()?;
        let name = ui.label("名前")?;
        let field = ui.text_input("")?;
        grid.attach(&name, GridCell::new(0, 0));
        grid.attach(&field, GridCell::new(1, 0));
        let _mounted = Mounted::new(&grid);
        assert_eq!(grid.len(), 2);

        grid.remove(GridCell::new(0, 0));
        assert_eq!(grid.len(), 1);
        assert!(name.native_element().parent_element().is_none());
        assert!(field.native_element().parent_element().is_some());

        // 何も無いマスを指定しても何も起きない。
        grid.remove(GridCell::new(0, 0));
        assert_eq!(grid.len(), 1);

        // replace は「そのマスだけ」差し替える。
        grid.attach(&ui.label("表示名")?, GridCell::new(0, 0));
        grid.replace(&ui.label("別名")?, GridCell::new(0, 0));
        assert_eq!(grid.len(), 2, "replace は他のマスの子を外さないこと");

        grid.clear();
        assert!(grid.is_empty());
        assert!(field.native_element().parent_element().is_none());
        Ok(())
    });
}

/// Removing tabs does not shift the indices reported when the remaining tabs are
/// clicked.
#[wasm_bindgen_test]
fn tabs_remove_and_clear() {
    with_ui(|ui| {
        let tabs = ui.tabs()?;
        let first = ui.label("1 枚目")?;
        tabs.add_tab("A", &first);
        tabs.add_tab("B", &ui.label("2 枚目")?);
        tabs.add_tab("C", &ui.label("3 枚目")?);
        let _mounted = Mounted::new(&tabs);
        assert_eq!(tabs.len(), 3);

        let seen = Rc::new(RefCell::new(Vec::new()));
        tabs.on_select({
            let seen = seen.clone();
            move |index| seen.borrow_mut().push(index)
        });

        tabs.set_selected(2);
        assert_eq!(tabs.selected(), Some(2));

        // 選択より前のタブを外すと、選択は同じタブへ付いていく。
        tabs.remove_tab(0);
        assert_eq!(tabs.len(), 2);
        assert_eq!(tabs.selected(), Some(1));
        assert!(seen.borrow().is_empty(), "外したことは通知しないこと");
        assert!(
            !first.native_element().is_connected(),
            "外したタブの中身は (囲みの <div> ごと) ページから抜けること"
        );

        // 残ったタブ (もとの B) をブラウザから押すと、詰めた後の位置が届く。
        let tablist = tabs.native_element().children().item(0).expect("tablist");
        let head: HtmlElement = tablist
            .children()
            .item(0)
            .expect("1 枚目のタブ")
            .unchecked_into();
        head.click();
        assert_eq!(*seen.borrow(), vec![0]);
        assert_eq!(tabs.selected(), Some(0));

        tabs.clear();
        assert!(tabs.is_empty());
        assert_eq!(tabs.selected(), None);
        assert_eq!(tablist.children().length(), 0);

        // 空にした後もふつうに足せる。
        tabs.add_tab("D", &ui.label("新しい 1 枚目")?);
        assert_eq!(tabs.len(), 1);
        assert_eq!(tabs.selected(), Some(0));
        Ok(())
    });
}

// ---------------------------------------------------------------- List

/// `ListItem::detail` appears small and dim on a second line.
///
/// Row contents are built from naui's `Stack` and `Label`, so their smallness and
/// dimness are decided by [`TextStyle::Caption`] and [`TextColor::Secondary`]. This
/// checks, with the values after the browser has resolved them, that those take
/// effect.
#[wasm_bindgen_test]
fn list_detail_makes_a_second_line() {
    with_ui(|ui| {
        let list = ui.list()?;
        list.set_items(&[
            ListItem::new("東京"),
            ListItem::new("大阪").detail("2,750,000 人"),
        ]);
        let _mounted = Mounted::new(&list);

        // `detail` がある行が 1 つでもあれば、一覧は `<ul role="listbox">` になる。
        let listbox = list
            .native_element()
            .children()
            .item(0)
            .expect("listbox の枠");
        assert_eq!(listbox.tag_name(), "UL");
        let rows = list_rows(&list);
        let plain: Element = rows[0].clone().into();
        let detailed: Element = rows[1].clone().into();

        let texts = |row: &Element| -> Vec<HtmlElement> {
            let found = row.get_elements_by_tag_name("span");
            (0..found.length())
                .filter_map(|i| found.item(i))
                .map(|element| element.unchecked_into())
                .collect()
        };
        let plain_texts = texts(&plain);
        let detailed_texts = texts(&detailed);
        assert_eq!(plain_texts.len(), 1, "detail が無い行は文字 1 本");
        assert_eq!(detailed_texts.len(), 2, "detail がある行は文字 2 本");
        assert_eq!(
            detailed_texts[1].text_content().unwrap_or_default(),
            "2,750,000 人"
        );

        let resolved = |element: &HtmlElement, property: &str| {
            web_sys::window()
                .and_then(|w| w.get_computed_style(element).ok().flatten())
                .and_then(|style| style.get_property_value(property).ok())
                .unwrap_or_default()
        };
        let size = |element: &HtmlElement| {
            resolved(element, "font-size")
                .trim_end_matches("px")
                .parse::<f64>()
                .expect("font-size が px で返ること")
        };
        assert!(
            size(&detailed_texts[1]) < size(&detailed_texts[0]),
            "補助の文字のほうが小さいこと: {} / {}",
            size(&detailed_texts[0]),
            size(&detailed_texts[1])
        );
        assert_ne!(
            resolved(&detailed_texts[1], "color"),
            resolved(&detailed_texts[0], "color"),
            "補助の文字のほうが淡いこと"
        );
        Ok(())
    });
}

/// Fires a mouse event (`dblclick` / `contextmenu`) at the element's center. **The
/// return value is whether the default action was prevented.**
fn mouse_at_center(target: &Element, kind: &str, button: i16) -> bool {
    let rect = target.get_bounding_client_rect();
    mouse_at(
        target,
        kind,
        button,
        rect.left() + rect.width() / 2.0,
        rect.top() + rect.height() / 2.0,
    )
}

/// Fires a mouse event at viewport `(x, y)`. **The return value is whether the
/// default action was prevented.**
fn mouse_at(target: &Element, kind: &str, button: i16, x: f64, y: f64) -> bool {
    let init = MouseEventInit::new();
    init.set_bubbles(true);
    init.set_cancelable(true);
    init.set_button(button);
    init.set_client_x(x as i32);
    init.set_client_y(y as i32);
    let event =
        MouseEvent::new_with_mouse_event_init_dict(kind, &init).expect("マウスイベントの生成");
    !target.dispatch_event(&event).expect("イベントの配送")
}

/// `target`'s center, in coordinates from `list`'s top left.
fn center_within(list: &Element, target: &Element) -> (f64, f64) {
    let outer = list.get_bounding_client_rect();
    let rect = target.get_bounding_client_rect();
    (
        (rect.left() + rect.width() / 2.0).trunc() - outer.left(),
        (rect.top() + rect.height() / 2.0).trunc() - outer.top(),
    )
}

/// With text-only rows (`<select size>`), double-clicks and Enter become row
/// activations, and right-clicks pass the row and position. Not called for rows
/// that cannot be selected.
#[wasm_bindgen_test]
fn list_select_row_activate_and_context_menu() {
    with_ui(|ui| {
        let list = ui.list()?;
        list.set_items(&[
            ListItem::new("札幌"),
            ListItem::new("仙台"),
            ListItem::new("東京"),
            ListItem::new("大阪").enabled(false),
        ]);
        let _mounted = Mounted::new(&list);
        let activated = Rc::new(RefCell::new(Vec::new()));
        list.on_row_activate({
            let activated = activated.clone();
            move |index| activated.borrow_mut().push(index)
        });
        let menus: Rc<RefCell<Vec<(usize, Point)>>> = Rc::new(RefCell::new(Vec::new()));
        list.on_context_menu({
            let menus = menus.clone();
            move |index, at| menus.borrow_mut().push((index, at))
        });

        let select = list.native_select().expect("文字だけなら <select>");
        let option =
            |index: u32| -> Element { select.options().item(index).expect("行").unchecked_into() };

        mouse_at_center(&option(2), "dblclick", 0);
        assert_eq!(
            *activated.borrow(),
            vec![2],
            "ダブルクリックした行が届くこと"
        );
        mouse_at_center(&option(3), "dblclick", 0);
        assert_eq!(*activated.borrow(), vec![2], "選べない行では起動しないこと");

        list.set_selected(1);
        press_enter(select.as_ref(), false);
        assert_eq!(
            *activated.borrow(),
            vec![2, 1],
            "Enter で選ばれている行が届くこと"
        );
        press_enter(select.as_ref(), true);
        assert_eq!(activated.borrow().len(), 2, "変換中の Enter は数えないこと");

        // WebKit は `<option>` に矩形を持たせない (0 になる) ので、押す位置は
        // `<select>` の左上から決める。
        let rect = select.get_bounding_client_rect();
        let (client_x, client_y) = (rect.left().trunc() + 12.0, rect.top().trunc() + 6.0);
        let prevented = mouse_at(&option(0), "contextmenu", 2, client_x, client_y);
        assert!(prevented, "行の上ではブラウザ既定のメニューを抑止すること");
        {
            let menus = menus.borrow();
            assert_eq!(menus.len(), 1);
            assert_eq!(menus[0].0, 0, "右クリックした行のインデックスが届くこと");
            let outer = list.native_element().get_bounding_client_rect();
            let (x, y) = (client_x - outer.left(), client_y - outer.top());
            assert!(
                (menus[0].1.x - x).abs() < 1.0 && (menus[0].1.y - y).abs() < 1.0,
                "位置がリストの左上からの座標であること: {:?} / ({x}, {y})",
                menus[0].1
            );
        }
        assert_eq!(
            list.selection(),
            vec![1],
            "右クリックでは選択が変わらないこと"
        );
        Ok(())
    });
}

/// The composed list (`<ul role="listbox">`) receives them the same way, and
/// double-clicks over a control inside a row do not activate the row.
#[wasm_bindgen_test]
fn list_listbox_row_activate_and_context_menu() {
    with_ui(|ui| {
        let content = ui.stack(Orientation::Horizontal)?;
        content.append(&ui.label("Wi-Fi")?);
        let button = ui.button("設定…")?;
        content.append(&button);
        let list = ui.list()?;
        list.set_rows(&[
            ListRow::new(&ui.label("札幌")?),
            ListRow::new(&content),
            ListRow::new(&ui.label("東京")?),
        ]);
        let _mounted = Mounted::new(&list);
        let activated = Rc::new(RefCell::new(Vec::new()));
        list.on_row_activate({
            let activated = activated.clone();
            move |index| activated.borrow_mut().push(index)
        });
        let menus: Rc<RefCell<Vec<(usize, Point)>>> = Rc::new(RefCell::new(Vec::new()));
        list.on_context_menu({
            let menus = menus.clone();
            move |index, at| menus.borrow_mut().push((index, at))
        });

        let listbox = list
            .native_element()
            .children()
            .item(0)
            .expect("listbox の枠");
        assert_eq!(listbox.tag_name(), "UL");
        let row = |index: usize| -> Element { list_rows(&list)[index].clone().into() };

        mouse_at_center(&row(2), "dblclick", 0);
        assert_eq!(
            *activated.borrow(),
            vec![2],
            "ダブルクリックした行が届くこと"
        );
        mouse_at_center(&button.native_element(), "dblclick", 0);
        assert_eq!(
            *activated.borrow(),
            vec![2],
            "行内のボタンのダブルクリックでは起動しないこと"
        );

        // クリックで指した行を、Enter で起動する。
        row(0).unchecked_ref::<HtmlElement>().click();
        press_enter(listbox.as_ref(), false);
        assert_eq!(
            *activated.borrow(),
            vec![2, 0],
            "Enter で指している行が届くこと"
        );

        // 行内のボタンの上の右クリックも、その行の文脈メニューになる。
        let prevented = mouse_at_center(&button.native_element(), "contextmenu", 2);
        assert!(prevented, "行の上ではブラウザ既定のメニューを抑止すること");
        {
            let menus = menus.borrow();
            assert_eq!(menus.len(), 1);
            assert_eq!(menus[0].0, 1, "ボタンを含む行のインデックスが届くこと");
            let (x, y) = center_within(&list.native_element(), &button.native_element());
            assert!(
                (menus[0].1.x - x).abs() < 1.0 && (menus[0].1.y - y).abs() < 1.0,
                "位置がリストの左上からの座標であること: {:?} / ({x}, {y})",
                menus[0].1
            );
        }

        // 余白 (行の外) では通知せず、ブラウザ既定のメニューも止めない。
        let prevented = mouse_at_center(&listbox, "contextmenu", 2);
        assert!(
            !prevented,
            "行の無いところではブラウザ既定のメニューを残すこと"
        );
        assert_eq!(menus.borrow().len(), 1, "行の無いところでは通知しないこと");
        Ok(())
    });
}

/// A row's text spreads to the full width of the row, and overflow is cut off with
/// an ellipsis.
///
/// `Label` is `nowrap` + `ellipsis` by default, but **it cannot be cut without a
/// decided width**. At the content's width, a long label would stick out of the row
/// horizontally.
#[wasm_bindgen_test]
fn list_long_text_stays_inside_the_row() {
    with_ui(|ui| {
        let list = ui.list()?;
        let long = "これは行の幅にはとても収まらない、ずいぶん長いラベルの文字列です";
        list.set_items(&[ListItem::new(long).detail(long)]);
        let element: HtmlElement = list.native_element().unchecked_into();
        let _mounted = Mounted::new(&list);
        // 一覧の幅を決める。行の幅はここから決まる。
        let _ = element.style().set_property("width", "200px");

        let row = list_rows(&list).remove(0);
        let row_width = row.get_bounding_client_rect().width();
        assert!(row_width > 0.0, "行に幅が配られていること");

        let found = row.get_elements_by_tag_name("span");
        assert_eq!(found.length(), 2, "文字が 2 本あること");
        for index in 0..found.length() {
            let text: HtmlElement = found.item(index).expect("行の中の文字").unchecked_into();
            let width = text.get_bounding_client_rect().width();
            assert!(
                width <= row_width,
                "{index} 本目の文字が行からはみ出している: 文字 {width} / 行 {row_width}"
            );
        }
        Ok(())
    });
}

/// `Ui` can be cloned, so widgets can be created even inside callbacks.
///
/// A screen that adds a row on each click builds the row's content inside the
/// notification and passes it to `set_rows`.
#[wasm_bindgen_test]
fn ui_clone_builds_rows_from_a_callback() {
    with_ui(|ui| {
        let list = ui.list()?;
        // 行は積み上げていくので、アプリ側で並びを持つ。
        let rows: Rc<RefCell<Vec<ListRow>>> = Rc::new(RefCell::new(Vec::new()));
        let add = ui.button("行を足す")?;
        add.on_click({
            // コールバックへ持ち込むのは clone した `Ui`。中身は同じ。
            let ui = ui.clone();
            let list = list.clone();
            let rows = rows.clone();
            move || {
                let index = rows.borrow().len() + 1;
                let content = ui.stack(Orientation::Horizontal).expect("行の中身");
                content.append(&ui.label(&format!("行 {index}")).expect("行のラベル"));
                rows.borrow_mut().push(ListRow::new(&content));
                list.set_rows(&rows.borrow());
            }
        });
        let stack = ui.stack(Orientation::Vertical)?;
        stack.append(&add);
        stack.append(&list);
        let _mounted = Mounted::new(&stack);

        assert_eq!(list.len(), 0);
        add.click();
        add.click();
        assert_eq!(list.len(), 2, "コールバックの中で作った行が載ること");

        // 任意内容の行は `<ul role="listbox">` の合成になる。
        let element = list.native_element();
        let listbox = element.children().item(0).expect("listbox の枠");
        assert_eq!(listbox.tag_name(), "UL");
        assert_eq!(
            list_rows(&list).len(),
            2,
            "後から足した行が DOM にも出ること"
        );
        assert!(
            listbox.text_content().unwrap_or_default().contains("行 2"),
            "後から作ったラベルが行の中に入ること"
        );
        Ok(())
    });
}

// -------------------------------------------------------------- Dialog

// ------------------------------------------------------------- Table

/// The rows in the table's `<tbody>` that are not spacers.
fn table_rows(table: &dyn Widget) -> Vec<HtmlElement> {
    let body = table
        .native_element()
        .query_selector("tbody")
        .expect("tbody の検索")
        .expect("tbody");
    let rows = body
        .query_selector_all("tr[aria-rowindex]")
        .expect("行の検索");
    (0..rows.length())
        .filter_map(|i| rows.get(i))
        .map(|node| node.unchecked_into::<HtmlElement>())
        .collect()
}

/// The row's index (`aria-rowindex` is offset by the headings).
fn table_row_index(row: &HtmlElement) -> usize {
    row.get_attribute("aria-rowindex")
        .expect("aria-rowindex")
        .parse::<usize>()
        .expect("数値")
        - 2
}

/// In a table with many rows, `<tr>`s are created only for the rows on screen. The
/// scrollable height still covers all rows, and scrolling swaps the contents.
#[wasm_bindgen_test]
fn table_builds_only_the_visible_rows() {
    with_ui(|ui| {
        const ROWS: usize = 20_000;
        let table = ui.table()?;
        table.set_columns(&TableColumn::list(["番号", "名前"]));
        table.set_sizing(
            Sizing::new()
                .width(Length::Fill)
                .height(Length::Fixed(200.0)),
        );
        let mounted = Mounted::new(&table);

        table.set_rows(
            &(0..ROWS)
                .map(|i| TableRow::new([i.to_string(), format!("行 {i}")]))
                .collect::<Vec<_>>(),
        );
        assert_eq!(table.len(), ROWS);

        let realized = table_rows(&table);
        assert!(
            !realized.is_empty() && realized.len() < 200,
            "見えている分だけを作ること: {} 行",
            realized.len()
        );
        assert_eq!(table_row_index(&realized[0]), 0, "はじめは先頭から");
        assert_eq!(
            mounted.0.get_attribute("aria-rowcount").as_deref(),
            None,
            "行数は <table> 側に書く"
        );
        let native: HtmlElement = table
            .native_element()
            .query_selector("table")
            .expect("table の検索")
            .expect("table")
            .unchecked_into();
        assert_eq!(
            native.get_attribute("aria-rowcount").as_deref(),
            Some("20001"),
            "読み上げには全行数を伝えること"
        );

        // 詰め物のぶん、スクロールできる高さは全行分ある。
        let height = table.row_height();
        assert!(height > 0.0, "行の高さを測れていること: {height}");
        let scroll_height = mounted.0.scroll_height() as f64;
        let expected = ROWS as f64 * height;
        assert!(
            (scroll_height - expected).abs() < expected * 0.05,
            "全行分の高さがあること: {scroll_height} / {expected}"
        );

        // 途中までスクロールすると、その辺りの行に入れ替わる。
        let root: HtmlElement = mounted.0.clone().unchecked_into();
        root.set_scroll_top((10_000.0 * height) as i32);
        dispatch(root.as_ref(), "scroll");
        let realized = table_rows(&table);
        let first = table_row_index(&realized[0]);
        assert!(
            (9_900..=10_000).contains(&first),
            "スクロール先の行を作ること: {first} 行目から"
        );
        assert!(realized.len() < 200, "作る量は増えないこと");
        let text = realized[0].text_content().unwrap_or_default();
        assert!(
            text.contains(&first.to_string()),
            "中身も入れ替わること: {text}"
        );
        Ok(())
    });
}

/// Even when a row outside the window is selected, the selection is remembered, and
/// the row looks selected when scrolled back into view.
/// A table given its rows before it is placed in the document has no sizes yet. It
/// measures and narrows its rows once it gets a size.
#[wasm_bindgen_test]
async fn table_filled_before_it_is_placed_narrows_its_rows() {
    const ROWS: usize = 20_000;
    let mut kept = None;
    with_ui(|ui| {
        let table = ui.table()?;
        table.set_columns(&TableColumn::list(["番号"]));
        table.set_sizing(Sizing::fixed(240.0, 200.0));
        table.set_rows(
            &(0..ROWS)
                .map(|index| TableRow::new([index.to_string()]))
                .collect::<Vec<_>>(),
        );
        assert_eq!(
            table_rows(&table).len(),
            ROW_WINDOW_THRESHOLD,
            "大きさが分かるまでは先頭だけを組み立てる"
        );
        kept = Some(table);
        Ok(())
    });
    let table = kept.expect("表");
    let _mounted = Mounted::new(&table);
    next_frames().await;
    let rows = table_rows(&table).len();
    assert!(rows < 100, "大きさが分かったら絞り直すこと: {rows} 行");
    let height = table.row_height();
    assert!(height > 0.0, "行の高さを測ること");
    let scroller = table.native_element();
    assert!(
        f64::from(scroller.scroll_height()) >= height * ROWS as f64,
        "全行分の高さになること: {} (行の高さ {height})",
        scroller.scroll_height()
    );

    // スクロールの通知で窓が動く。
    scroller.set_scroll_top((height * 10_000.0) as i32);
    next_frames().await;
    assert!(
        table_rows(&table)
            .iter()
            .any(|row| table_row_index(row) == 10_000),
        "スクロールした先の行が組み立てられること"
    );

    // 大きさが変わっても引き直す。
    let before = table_rows(&table).len();
    table.set_sizing(Sizing::fixed(240.0, 600.0));
    next_frames().await;
    let after = table_rows(&table).len();
    assert!(
        after > before,
        "広がった分の行も組み立てること: {before} → {after}"
    );
}

#[wasm_bindgen_test]
fn table_keeps_the_selection_outside_the_window() {
    with_ui(|ui| {
        let table = ui.table()?;
        table.set_columns(&TableColumn::list(["番号"]));
        table.set_sizing(
            Sizing::new()
                .width(Length::Fill)
                .height(Length::Fixed(200.0)),
        );
        let mounted = Mounted::new(&table);
        table.set_rows(
            &(0..5_000)
                .map(|i| TableRow::new([i.to_string()]))
                .collect::<Vec<_>>(),
        );

        table.set_selection(&[4_000]);
        assert_eq!(table.selection(), vec![4_000]);
        assert!(
            table_rows(&table)
                .iter()
                .all(|row| row.get_attribute("aria-selected").as_deref() == Some("false")),
            "まだ画面の外なので、選ばれた行は出ていない"
        );

        let root: HtmlElement = mounted.0.clone().unchecked_into();
        root.set_scroll_top((4_000.0 * table.row_height()) as i32);
        dispatch(root.as_ref(), "scroll");
        let selected: Vec<usize> = table_rows(&table)
            .iter()
            .filter(|row| row.get_attribute("aria-selected").as_deref() == Some("true"))
            .map(table_row_index)
            .collect();
        assert_eq!(
            selected,
            vec![4_000],
            "戻ってきたら選ばれた見た目になること"
        );
        Ok(())
    });
}

/// `aria-activedescendant` names an element in the document, so it follows the row the
/// keyboard is on only while that row is built, and the keys carry on from that row.
#[wasm_bindgen_test]
fn table_active_descendant_only_names_rows_that_exist() {
    with_ui(|ui| {
        const ROWS: usize = 5_000;
        let table = ui.table()?;
        table.set_columns(&TableColumn::list(["名前"]));
        table.set_sizing(
            Sizing::new()
                .width(Length::Fill)
                .height(Length::Fixed(200.0)),
        );
        let _mounted = Mounted::new(&table);
        table.set_rows(
            &(0..ROWS)
                .map(|index| TableRow::new([format!("行 {index}")]))
                .collect::<Vec<_>>(),
        );
        let grid = table.native_table();
        let press = |key: &str| press_shortcut(grid.as_ref(), key, false, false, false);
        let named = || {
            grid.get_attribute("aria-activedescendant").map(|id| {
                web_sys::window()
                    .expect("window")
                    .document()
                    .expect("document")
                    .get_element_by_id(&id)
                    .and_then(|row| row.text_content())
                    .unwrap_or_else(|| format!("文書に無い行 {id}"))
            })
        };

        assert_eq!(named(), None, "まだキーで動かしていないこと");
        press("ArrowDown");
        press("ArrowDown");
        assert_eq!(named().as_deref(), Some("行 1"));

        // 遠くへ送ると、その行は組み立てられなくなるので指さない。
        table.scroll_to_row(4_000);
        assert_eq!(named(), None, "文書に無い行を指さないこと");

        // 行が戻ると、また指す。
        table.scroll_to_row(1);
        assert_eq!(named().as_deref(), Some("行 1"));

        // 離れていても、キーはその行から続く。窓の端の先の行も指せる。
        table.scroll_to_row(4_000);
        press("ArrowDown");
        assert_eq!(table.selection(), vec![2]);
        assert_eq!(named().as_deref(), Some("行 2"));
        press("End");
        assert_eq!(named().as_deref(), Some("行 4999"));
        Ok(())
    });
}

/// Even in a table with many rows, sorting by clicking a heading still works.
///
/// Sorting is the app's job, so this checks that what is passed again with
/// `set_rows` after the notification is reflected in the rows on screen.
#[wasm_bindgen_test]
fn table_sorting_works_while_windowed() {
    with_ui(|ui| {
        const ROWS: usize = 10_000;
        let table = ui.table()?;
        table.set_columns(&[
            TableColumn::new("番号").sortable(true),
            TableColumn::new("名前"),
        ]);
        table.set_sizing(
            Sizing::new()
                .width(Length::Fill)
                .height(Length::Fixed(200.0)),
        );
        let mounted = Mounted::new(&table);

        let rows: Vec<TableRow> = (0..ROWS)
            .map(|i| TableRow::new([i.to_string(), format!("項目 {i}")]))
            .collect();
        table.set_rows(&rows);

        let seen: Rc<RefCell<Vec<(usize, bool)>>> = Rc::new(RefCell::new(Vec::new()));
        table.on_sort({
            let seen = seen.clone();
            let table = table.clone();
            let rows = rows.clone();
            move |column, order| {
                seen.borrow_mut().push((column, order.is_ascending()));
                let sorted: Vec<TableRow> = match order.is_ascending() {
                    true => rows.clone(),
                    false => rows.iter().rev().cloned().collect(),
                };
                table.set_rows(&sorted);
            }
        });

        let first_cell = || {
            table_rows(&table)
                .first()
                .and_then(|row| row.query_selector("td").ok().flatten())
                .and_then(|cell| cell.text_content())
                .unwrap_or_default()
        };
        assert_eq!(first_cell(), "0");

        // 見出しの `<button>` を押す (利用者の操作と同じ経路)。
        let header: HtmlElement = mounted
            .0
            .query_selector("thead th button")
            .expect("見出しの検索")
            .expect("押せる見出し")
            .unchecked_into();
        header.click();
        assert_eq!(*seen.borrow(), vec![(0, true)]);
        header.click();
        assert_eq!(*seen.borrow(), vec![(0, true), (0, false)]);
        assert_eq!(
            first_cell(),
            (ROWS - 1).to_string(),
            "並べ替えた結果が画面の行に出ること"
        );

        // 指標は見出しに出る (読み上げ向けの aria-sort と、目に見える矢印)。
        let cell: HtmlElement = mounted
            .0
            .query_selector("thead th")
            .expect("見出しの検索")
            .expect("見出し")
            .unchecked_into();
        assert_eq!(
            cell.get_attribute("aria-sort").as_deref(),
            Some("descending")
        );
        assert!(
            cell.text_content().unwrap_or_default().contains('▼'),
            "向きの矢印が出ること"
        );
        Ok(())
    });
}

/// The headings stay when scrolling, and the rows' contents do not show through.
///
/// With collapsed borders (`border-collapse: collapse`), the table rather than the
/// cells draws the borders, so the borders do not follow sticky headings. Some
/// browsers do not draw the background either, letting the rows show through.
/// Buttons and fields in rows create their own stacking layers, so the headings need
/// a layer (`z-index`) too.
#[wasm_bindgen_test]
fn table_header_stays_above_the_rows() {
    with_ui(|ui| {
        let table = ui.table()?;
        table.set_columns(&TableColumn::list(["番号", "操作"]));
        table.set_sizing(
            Sizing::new()
                .width(Length::Fill)
                .height(Length::Fixed(120.0)),
        );
        let mounted = Mounted::new(&table);
        // セルにウィジェットを置いた行で確かめる (透けたのはこの形)。
        table.set_row_builder(50, {
            let ui = ui.clone();
            move |index| {
                let open = ui.button("開く")?;
                Ok(TableCells::new().text(index.to_string()).cell(&open))
            }
        });

        let native: Element = mounted
            .0
            .query_selector("table")
            .expect("table の検索")
            .expect("table");
        assert_ne!(
            computed(&native, "border-collapse"),
            "collapse",
            "枠を重ねると、留めた見出しに枠が付いてこない"
        );
        let header: Element = mounted
            .0
            .query_selector("thead th")
            .expect("見出しの検索")
            .expect("見出し");
        assert_eq!(computed(&header, "position"), "sticky");
        assert_ne!(
            computed(&header, "z-index"),
            "auto",
            "行の中のコントロールより上に置くこと"
        );
        // 地色は**不透明**でなければならない。行がこの下を流れるため。
        // Safari (WebKit) の暗い配色では入力欄の地色 `Field` が半透明なので、
        // 不透明な下地を敷いた上へ重ねている。
        let background = computed(&header, "background-color");
        let opaque = !background.contains("rgba(") || background.ends_with(", 1)");
        assert!(opaque, "見出しの地色が透けないこと: {background}");
        assert_ne!(
            computed(&header, "background-image"),
            "none",
            "表の地色を下地の上へ重ねること"
        );

        // スクロールしても見出しは動かない (`top: 0` に留まる)。
        let root: HtmlElement = mounted.0.clone().unchecked_into();
        let before = header.get_bounding_client_rect().y() - root.get_bounding_client_rect().y();
        root.set_scroll_top(60);
        let after = header.get_bounding_client_rect().y() - root.get_bounding_client_rect().y();
        assert!(
            (before - after).abs() < 1.0,
            "見出しが枠の上端に留まること: {before} → {after}"
        );

        Ok(())
    });
}

/// Even with built rows, whether a row can be selected is answered without creating
/// it.
#[wasm_bindgen_test]
fn table_row_selectable_answers_without_building() {
    with_ui(|ui| {
        const ROWS: usize = 10_000;
        const LOCKED: usize = 5_000;
        let built = Rc::new(Cell::new(0usize));

        let table = ui.table()?;
        table.set_columns(&TableColumn::list(["番号"]));
        table.set_sizing(
            Sizing::new()
                .width(Length::Fill)
                .height(Length::Fixed(120.0)),
        );
        let _mounted = Mounted::new(&table);
        table.set_row_builder(ROWS, {
            let built = built.clone();
            move |index| {
                built.set(built.get() + 1);
                Ok(TableCells::new()
                    .text(index.to_string())
                    .selectable(index != LOCKED))
            }
        });
        // 画面に出る分はここまでで組み立てられている。以降は増えないはず。
        let realized = built.get();

        // 述語が無いと、まだ作っていない行は選べる扱いになる。
        table.set_selection(&[LOCKED]);
        assert_eq!(table.selection(), vec![LOCKED], "述語が無ければ選べる扱い");

        // 述語を渡すと、行を組み立てずに落とせる。
        table.clear_selection();
        table.set_row_selectable(|index| index != LOCKED);
        table.set_selection(&[LOCKED]);
        assert!(table.selection().is_empty(), "選べない行は取り除かれること");
        table.set_selection(&[LOCKED - 1]);
        assert_eq!(table.selection(), vec![LOCKED - 1]);
        assert_eq!(
            built.get(),
            realized,
            "選択のために行を組み立て直さないこと"
        );
        Ok(())
    });
}

/// Even with built rows (`TableCells`), only the visible rows are created when
/// there are many, and sorting by heading still works.
#[wasm_bindgen_test]
fn table_builder_rows_scale_and_sort() {
    with_ui(|ui| {
        const ROWS: usize = 20_000;
        let built = Rc::new(Cell::new(0usize));
        let descending = Rc::new(Cell::new(false));

        let table = ui.table()?;
        table.set_columns(&[
            TableColumn::new("番号").sortable(true),
            TableColumn::new("操作"),
        ]);
        table.set_sizing(
            Sizing::new()
                .width(Length::Fill)
                .height(Length::Fixed(200.0)),
        );
        let mounted = Mounted::new(&table);

        table.set_row_builder(ROWS, {
            let ui = ui.clone();
            let built = built.clone();
            let descending = descending.clone();
            move |index| {
                built.set(built.get() + 1);
                // 並べ替えはアプリの仕事。ここでは向きを反転するだけ。
                let value = match descending.get() {
                    true => ROWS - 1 - index,
                    false => index,
                };
                let open = ui.button("開く")?;
                Ok(TableCells::new().text(value.to_string()).cell(&open))
            }
        });

        let realized = table_rows(&table).len();
        assert!(
            realized > 0 && realized < 200,
            "見えている分だけを組み立てること: {realized} 行"
        );
        assert!(
            built.get() < 400,
            "組み立てを呼ぶのも見えている行の分だけであること: {} 回",
            built.get()
        );
        assert!(
            table_rows(&table)[0]
                .query_selector("button")
                .expect("検索")
                .is_some(),
            "セルの中がボタンであること"
        );

        // 見出しを押すと、組み立てる中身のほうが入れ替わる。
        table.on_sort({
            let table = table.clone();
            let descending = descending.clone();
            move |_column, order| {
                descending.set(!order.is_ascending());
                // 行数は変わらないので `refresh` で組み立て直す。
                table.refresh();
            }
        });
        let header: HtmlElement = mounted
            .0
            .query_selector("thead th button")
            .expect("見出しの検索")
            .expect("押せる見出し")
            .unchecked_into();
        header.click();
        header.click();

        let first = table_rows(&table)
            .first()
            .and_then(|row| row.query_selector("td").ok().flatten())
            .and_then(|cell| cell.text_content())
            .unwrap_or_default();
        assert_eq!(first, (ROWS - 1).to_string(), "並べ替えた結果が出ること");
        assert!(
            built.get() < 800,
            "並べ替えでも作り直すのは見えている行だけであること: {} 回",
            built.get()
        );
        Ok(())
    });
}

/// Widgets can be placed in cells. Clicking a row becomes an activation, and
/// clicking a button in a cell does not become the row's activation.
#[wasm_bindgen_test]
fn table_widget_cells_separate_the_row_and_its_controls() {
    with_ui(|ui| {
        let activated: Rc<RefCell<Vec<usize>>> = Rc::new(RefCell::new(Vec::new()));
        let pressed = Rc::new(Cell::new(0));

        let table = ui.table()?;
        table.set_columns(&TableColumn::list(["都市", "操作"]));
        let mounted = Mounted::new(&table);
        {
            let ui = ui.clone();
            let activated = activated.clone();
            let pressed = pressed.clone();
            table.set_row_builder(3, move |index| {
                let button = ui.button("開く")?;
                button.on_click({
                    let pressed = pressed.clone();
                    move || pressed.set(pressed.get() + 1)
                });
                let cells = TableCells::new()
                    .cell(&ui.label(&format!("都市 {index}"))?)
                    .cell(&button)
                    .selectable(index != 1);
                cells.on_activate({
                    let activated = activated.clone();
                    move || activated.borrow_mut().push(index)
                });
                Ok(cells)
            });
        }

        let rows = table_rows(&table);
        assert_eq!(rows.len(), 3);
        assert!(!rows[1].has_attribute("aria-disabled"));
        let label_color = |index: usize| {
            computed(
                &rows[index].query_selector("span").unwrap().unwrap(),
                "color",
            )
        };
        let normal_color = label_color(0);
        assert_eq!(
            label_color(1),
            normal_color,
            "選択不可でも通常の文字色を使うこと"
        );
        assert!(
            rows[0].query_selector("button").expect("検索").is_some(),
            "セルの中がボタンになっていること"
        );

        // 行そのものを押すと activation と選択が起きる。
        rows[0].click();
        assert_eq!(*activated.borrow(), vec![0]);
        assert_eq!(table.selection(), vec![0]);

        // セルの中のボタンを押しても、行の activation にはならない。
        let button: HtmlElement = rows[2]
            .query_selector("button")
            .expect("検索")
            .expect("ボタン")
            .unchecked_into();
        button.click();
        assert_eq!(pressed.get(), 1, "ボタン自身は押せること");
        assert_eq!(
            *activated.borrow(),
            vec![0],
            "行の activation は起きないこと"
        );

        // 選べない行は、選択だけが起きない (activation は起きる)。
        rows[1].click();
        assert_eq!(*activated.borrow(), vec![0, 1]);
        assert_eq!(table.selection(), vec![0], "選べない行は選ばれないこと");
        assert_eq!(
            label_color(1),
            normal_color,
            "選択の再描画でも文字色を保つこと"
        );
        drop(mounted);
        Ok(())
    });
}

/// Fixing the row height redraws the spacers at that height too.
#[wasm_bindgen_test]
fn table_row_height_can_be_fixed() {
    with_ui(|ui| {
        let table = ui.table()?;
        table.set_columns(&TableColumn::list(["番号"]));
        table.set_sizing(
            Sizing::new()
                .width(Length::Fill)
                .height(Length::Fixed(200.0)),
        );
        let mounted = Mounted::new(&table);
        table.set_rows(
            &(0..1_000)
                .map(|i| TableRow::new([i.to_string()]))
                .collect::<Vec<_>>(),
        );

        table.set_row_height(40.0);
        assert_eq!(table.row_height(), 40.0);
        let rows = table_rows(&table);
        let height = rows[0].get_bounding_client_rect().height();
        assert!(
            (height - 40.0).abs() < 1.0,
            "指定した高さになること: {height}"
        );
        let scroll_height = mounted.0.scroll_height() as f64;
        assert!(
            (scroll_height - 1_000.0 * 40.0).abs() < 200.0,
            "全行分の高さになること: {scroll_height}"
        );
        Ok(())
    });
}

// ------------------------------------------------------------- Popover

/// A button with room on every side to open popovers from, and a popover holding a
/// label. Counts `on_close` calls.
fn popover_fixture(
    ui: &Ui,
) -> Result<(
    naui_web::Stack,
    naui_web::Button,
    naui_web::Popover,
    Rc<Cell<usize>>,
)> {
    let root = ui.stack(Orientation::Vertical)?;
    root.set_padding(Padding::all(160.0));
    root.set_align(Align::Start);
    let button = ui.button("設定")?;
    root.append(&button);
    let popover = ui.popover()?;
    popover.set_child(&ui.label("中身")?);
    let closed = Rc::new(Cell::new(0));
    popover.on_close({
        let closed = closed.clone();
        move || closed.set(closed.get() + 1)
    });
    Ok((root, button, popover, closed))
}

/// Places the widget on the page, pinned to the top left of the window.
///
/// Elements earlier tests left in `<body>` make the document scroll, and WebKit
/// chooses the popover's side as if it had not scrolled (a widget scrolled into the
/// middle of the window still gets its popover above). A naui window does not scroll
/// the document, so the widget is placed the same way.
fn mount_in_view(widget: &dyn Widget) -> Mounted {
    let mounted = Mounted::new(widget);
    let style = mounted.0.unchecked_ref::<HtmlElement>().style();
    for (property, value) in [("position", "fixed"), ("top", "0"), ("left", "0")] {
        style.set_property(property, value).expect("位置の指定");
    }
    mounted
}

/// The names in the element's `anchor-name`.
fn anchor_names(element: &Element) -> Vec<String> {
    element
        .unchecked_ref::<HtmlElement>()
        .style()
        .get_property_value("anchor-name")
        .unwrap_or_default()
        .split(',')
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
        .collect()
}

/// The `position-anchor` the popover points at.
fn popover_anchor(popover: &naui_web::Popover) -> String {
    popover
        .native_element()
        .unchecked_ref::<HtmlElement>()
        .style()
        .get_property_value("position-anchor")
        .unwrap_or_default()
}

/// Whether the browser places elements with CSS anchor positioning.
fn supports_anchor_positioning() -> bool {
    web_sys::window()
        .and_then(|window| js_sys::Reflect::get(&window, &JsValue::from_str("CSS")).ok())
        .and_then(|css| {
            let supports = js_sys::Reflect::get(&css, &JsValue::from_str("supports")).ok()?;
            let supports: &js_sys::Function = supports.dyn_ref()?;
            supports
                .call1(&css, &JsValue::from_str("position-area: bottom"))
                .ok()
        })
        .is_some_and(|value| value.is_truthy())
}

#[wasm_bindgen_test]
async fn popover_opens_beside_the_widget_and_closes_quietly() {
    let mut kept = None;
    with_ui(|ui| {
        kept = Some(popover_fixture(ui)?);
        Ok(())
    });
    let (root, button, popover, closed) = kept.expect("組み立て");
    let _mounted = mount_in_view(&root);
    assert!(!popover.is_open(), "作っただけでは閉じていること");
    let element = popover.native_element();
    assert_eq!(
        element.get_attribute("popover").as_deref(),
        Some("auto"),
        "外側を押すと閉じる種類のポップオーバーであること"
    );

    popover.open(&button);
    assert!(popover.is_open());
    assert!(element.matches(":popover-open").unwrap_or(false));
    // アンカー配置の無いブラウザは `anchor-name` などを読み捨てる。
    if supports_anchor_positioning() {
        let name = popover_anchor(&popover);
        assert!(name.starts_with("--"), "アンカーの名前があること: {name}");
        assert_eq!(
            anchor_names(&button.native_element()),
            vec![name.clone()],
            "押したウィジェットがアンカーになること"
        );
    }
    assert!(
        element.text_content().unwrap_or_default().contains("中身"),
        "中身がポップオーバーの中に入ること"
    );

    if supports_anchor_positioning() {
        next_frames().await;
        let anchor = button.native_element().get_bounding_client_rect();
        let rect = element.get_bounding_client_rect();
        assert!(
            rect.top() >= anchor.bottom() - 0.5,
            "ウィジェットの下に出ること: {} / {}",
            rect.top(),
            anchor.bottom()
        );
        let center = |r: &web_sys::DomRect| r.left() + r.width() / 2.0;
        assert!(
            (center(&rect) - center(&anchor)).abs() < 1.0,
            "ウィジェットの中央にそろうこと: {} / {}",
            center(&rect),
            center(&anchor)
        );
    }

    popover.close();
    assert!(!popover.is_open());
    next_frames().await;
    assert_eq!(closed.get(), 0, "アプリが閉じたときは通知しないこと");
    assert!(
        anchor_names(&button.native_element()).is_empty(),
        "閉じたらアンカーの名前を外すこと"
    );
    element.remove();
}

#[wasm_bindgen_test]
async fn popover_dismissed_by_the_user_notifies() {
    let mut kept = None;
    with_ui(|ui| {
        kept = Some(popover_fixture(ui)?);
        Ok(())
    });
    let (root, button, popover, closed) = kept.expect("組み立て");
    let _mounted = Mounted::new(&root);

    popover.open(&button);
    popover.dismiss();
    assert!(!popover.is_open(), "閉じてすぐ閉じた扱いになること");
    next_frames().await;
    assert_eq!(closed.get(), 1, "利用者が閉じたら 1 度だけ通知すること");

    // 閉じてすぐ開き直しても、閉じた知らせで外れないこと。
    popover.open(&button);
    popover.close();
    popover.open(&button);
    next_frames().await;
    assert!(popover.is_open());
    assert_eq!(closed.get(), 1);
    if supports_anchor_positioning() {
        assert_eq!(anchor_names(&button.native_element()).len(), 1);
    }
    popover.close();
    popover.native_element().remove();
}

#[wasm_bindgen_test]
async fn popover_follows_the_position() {
    if !supports_anchor_positioning() {
        return;
    }
    let mut kept = None;
    with_ui(|ui| {
        kept = Some(popover_fixture(ui)?);
        Ok(())
    });
    let (root, button, popover, _closed) = kept.expect("組み立て");
    let _mounted = mount_in_view(&root);
    let anchor = button.native_element().get_bounding_client_rect();
    let element = popover.native_element();

    popover.open(&button);
    for position in [
        naui_core::PopoverPosition::Top,
        naui_core::PopoverPosition::Left,
        naui_core::PopoverPosition::Right,
        naui_core::PopoverPosition::Bottom,
    ] {
        // 開いたまま変えても置き直されること。
        popover.set_position(position);
        assert_eq!(popover.position(), position);
        next_frames().await;
        let rect = element.get_bounding_client_rect();
        let placed = match position {
            naui_core::PopoverPosition::Top => rect.bottom() <= anchor.top() + 0.5,
            naui_core::PopoverPosition::Bottom => rect.top() >= anchor.bottom() - 0.5,
            naui_core::PopoverPosition::Left => rect.right() <= anchor.left() + 0.5,
            naui_core::PopoverPosition::Right => rect.left() >= anchor.right() - 0.5,
        };
        assert!(
            placed,
            "{position:?} の側に出ること: ({}, {}, {}, {}) / ({}, {}, {}, {})",
            rect.left(),
            rect.top(),
            rect.right(),
            rect.bottom(),
            anchor.left(),
            anchor.top(),
            anchor.right(),
            anchor.bottom()
        );
    }
    popover.close();
    element.remove();
}

#[wasm_bindgen_test]
fn popover_needs_a_widget_in_the_document() {
    with_ui(|ui| {
        let popover = ui.popover()?;
        let loose = ui.button("どこにもない")?;
        popover.open(&loose);
        assert!(!popover.is_open(), "文書に無いウィジェットには開かないこと");
        assert!(anchor_names(&loose.native_element()).is_empty());
        popover.native_element().remove();
        Ok(())
    });
}

#[wasm_bindgen_test]
fn popovers_share_an_anchor_and_move_between_widgets() {
    if !supports_anchor_positioning() {
        return;
    }
    with_ui(|ui| {
        let (root, first, popover, closed) = popover_fixture(ui)?;
        let second = ui.button("表示")?;
        root.append(&second);
        let other = ui.popover()?;
        let _mounted = Mounted::new(&root);

        popover.open(&first);
        let name = popover_anchor(&popover);
        // `auto` のポップオーバーは、別のものを開くと閉じる (ブラウザの決まり)。
        // 名前の付け外しだけを見るため、もう一方は手で付ける。
        other.open(&first);
        let both = anchor_names(&first.native_element());
        assert_eq!(both.len(), 2, "2 つの名前が並ぶこと: {both:?}");

        popover.open(&second);
        assert!(popover.is_open(), "開いたまま移せること");
        assert_eq!(anchor_names(&second.native_element()), vec![name.clone()]);
        assert!(
            !anchor_names(&first.native_element()).contains(&name),
            "前のウィジェットから名前を外すこと"
        );
        assert_eq!(closed.get(), 0);

        popover.close();
        other.close();
        popover.native_element().remove();
        other.native_element().remove();
        Ok(())
    });
}

#[wasm_bindgen_test]
async fn popover_stays_inside_the_window() {
    let mut kept = None;
    with_ui(|ui| {
        kept = Some(popover_fixture(ui)?);
        Ok(())
    });
    let (root, button, popover, _closed) = kept.expect("組み立て");
    let _mounted = mount_in_view(&root);
    let element = popover.native_element();
    let inset = element
        .unchecked_ref::<HtmlElement>()
        .style()
        .get_property_value("inset")
        .unwrap_or_default();
    // アンカー配置が無いと、中央に置く既定を外すだけになるので残すこと。
    if supports_anchor_positioning() {
        assert_eq!(inset, "auto");
    } else {
        assert_eq!(
            inset, "",
            "アンカー配置が無いときは既定の中央のままにすること"
        );
    }

    popover.open(&button);
    next_frames().await;
    let window = web_sys::window().expect("window");
    let width = window
        .inner_width()
        .ok()
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0);
    let height = window
        .inner_height()
        .ok()
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0);
    let rect = element.get_bounding_client_rect();
    assert!(
        rect.left() >= 0.0 && rect.top() >= 0.0 && rect.right() <= width && rect.bottom() <= height,
        "画面の中に出ること: ({}, {}, {}, {}) / {width}x{height}",
        rect.left(),
        rect.top(),
        rect.right(),
        rect.bottom()
    );
    popover.close();
    element.remove();
}

#[wasm_bindgen_test]
fn popover_needs_a_shown_window() {
    with_ui(|ui| {
        let window = ui.window("ポップオーバー", 400.0, 300.0)?;
        let button = ui.button("設定")?;
        window.set_child(&button);
        let popover = ui.popover()?;
        popover.set_child(&ui.label("中身")?);

        popover.open(&button);
        assert!(popover.is_open(), "出ているウィンドウでは開くこと");
        popover.close();

        // 閉じたウィンドウは文書に残るが、そこからは開かないこと。
        window.close();
        popover.open(&button);
        assert!(!popover.is_open(), "閉じたウィンドウからは開かないこと");
        assert!(anchor_names(&button.native_element()).is_empty());

        window.show();
        popover.open(&button);
        assert!(popover.is_open(), "出し直したウィンドウでは開くこと");
        popover.close();
        window.close();
        popover.native_element().remove();
        Ok(())
    });
}

#[wasm_bindgen_test]
async fn popover_escape_in_a_dialog_closes_only_the_popover() {
    let mut kept = None;
    with_ui(|ui| {
        let popover = ui.popover()?;
        let field = ui.text_input("")?;
        popover.set_child(&field);
        let dialog = ui.dialog("確認")?;
        let inside = ui.button("詳細")?;
        dialog.set_child(&inside);
        let closed = Rc::new(Cell::new(0));
        popover.on_close({
            let closed = closed.clone();
            move || closed.set(closed.get() + 1)
        });
        let responses = Rc::new(RefCell::new(Vec::new()));
        dialog.on_response({
            let responses = responses.clone();
            move |response| responses.borrow_mut().push(response)
        });
        kept = Some((popover, field, dialog, inside, closed, responses));
        Ok(())
    });
    let (popover, field, dialog, inside, closed, responses) = kept.expect("組み立て");

    dialog.open();
    popover.open(&inside);
    let prevented = press_escape(field.native_element().as_ref(), false);
    assert!(prevented, "Esc の既定動作を止めていること");
    assert!(
        !popover.is_open(),
        "ポップオーバーの中の Esc でそれが閉じること"
    );
    assert!(dialog.is_open(), "親のダイアログは閉じないこと");
    next_frames().await;
    assert_eq!(closed.get(), 1, "利用者が閉じたものとして知らせること");
    assert!(responses.borrow().is_empty());

    // ダイアログのほかの場所の Esc でも、先にポップオーバーを閉じること。
    popover.open(&inside);
    press_escape(inside.native_element().as_ref(), false);
    assert!(!popover.is_open());
    assert!(dialog.is_open());

    // ポップオーバーが無ければ、ダイアログが閉じること。
    press_escape(inside.native_element().as_ref(), false);
    assert!(!dialog.is_open());
    assert_eq!(*responses.borrow(), vec![DialogResponse::Cancel]);
    popover.native_element().remove();
    dialog.native_element().remove();
}

#[wasm_bindgen_test]
async fn popover_opened_from_another_keeps_both_open() {
    let mut kept = None;
    with_ui(|ui| {
        let (root, button, parent, parent_closed) = popover_fixture(ui)?;
        let inner = ui.button("詳細")?;
        parent.set_child(&inner);
        let child = ui.popover()?;
        child.set_child(&ui.label("子")?);
        let child_closed = Rc::new(Cell::new(0));
        child.on_close({
            let closed = child_closed.clone();
            move || closed.set(closed.get() + 1)
        });
        kept = Some((
            root,
            button,
            parent,
            parent_closed,
            inner,
            child,
            child_closed,
        ));
        Ok(())
    });
    let (root, button, parent, parent_closed, inner, child, child_closed) = kept.expect("組み立て");
    let _mounted = mount_in_view(&root);
    let element = child.native_element();

    parent.open(&button);
    child.open(&inner);
    assert!(child.is_open());
    assert!(parent.is_open(), "子を開いても親は閉じないこと");
    assert_eq!(
        element.parent_element().as_ref(),
        Some(&parent.native_element()),
        "子は親の中に置くこと (ブラウザが入れ子と分かるように)"
    );
    next_frames().await;
    assert!(parent.is_open() && child.is_open());
    assert_eq!((parent_closed.get(), child_closed.get()), (0, 0));
    if supports_anchor_positioning() {
        let anchor = inner.native_element().get_bounding_client_rect();
        let rect = element.get_bounding_client_rect();
        assert!(
            anchor.height() > 0.0 && rect.top() >= anchor.bottom() - 0.5,
            "子は親の中のウィジェットの下に出ること: {} / {}",
            rect.top(),
            anchor.bottom()
        );
    }

    // 子だけ閉じると、子は `<body>` へ戻り、親は残ること。
    child.close();
    assert!(parent.is_open());
    assert_eq!(
        element.parent_element().as_ref(),
        Some(&body().unchecked_into())
    );

    // 親の中身を替えても、中で開いている子の要素は消さないこと。
    child.open(&inner);
    with_ui(|ui| {
        parent.set_child(&ui.label("別の中身")?);
        Ok(())
    });
    assert!(element.is_connected());
    child.close();

    // 親を閉じると、子もブラウザが一緒に閉じること。
    parent.set_child(&inner);
    child.open(&inner);
    parent.close();
    assert!(!parent.is_open() && !child.is_open());
    next_frames().await;
    assert_eq!(parent_closed.get(), 0, "アプリが閉じた親は知らせないこと");
    assert_eq!(
        element.parent_element().as_ref(),
        Some(&body().unchecked_into()),
        "閉じた子は `<body>` へ戻ること"
    );
    parent.native_element().remove();
    element.remove();
}

#[wasm_bindgen_test]
async fn popover_moving_a_parent_closes_its_children() {
    let mut kept = None;
    with_ui(|ui| {
        let (root, outside, parent, parent_closed) = popover_fixture(ui)?;
        let dialog = ui.dialog("確認")?;
        let opener = ui.button("設定")?;
        dialog.set_child(&opener);
        let inner = ui.button("詳細")?;
        parent.set_child(&inner);
        let child = ui.popover()?;
        child.set_child(&ui.label("子")?);
        let child_closed = Rc::new(Cell::new(0));
        child.on_close({
            let closed = child_closed.clone();
            move || closed.set(closed.get() + 1)
        });
        kept = Some((
            root,
            outside,
            parent,
            parent_closed,
            dialog,
            opener,
            inner,
            child,
            child_closed,
        ));
        Ok(())
    });
    let (root, outside, parent, parent_closed, dialog, opener, inner, child, child_closed) =
        kept.expect("組み立て");
    let _mounted = Mounted::new(&root);

    dialog.open();
    parent.open(&opener);
    child.open(&inner);
    assert!(parent.is_open() && child.is_open());

    // 親をダイアログの外のウィジェットへ移すと、要素が動くので中の子も閉じる。
    parent.open(&outside);
    assert!(parent.is_open(), "親は移った先で開いていること");
    assert!(!child.is_open(), "中の子は閉じること");
    next_frames().await;
    assert_eq!(child_closed.get(), 1, "子が閉じたことを知らせること");
    assert_eq!(parent_closed.get(), 0, "移しただけの親は知らせないこと");
    assert!(
        anchor_names(&inner.native_element()).is_empty(),
        "子のアンカーの名前を外すこと"
    );
    assert_eq!(
        child.native_element().parent_element().as_ref(),
        Some(&body().unchecked_into()),
        "閉じた子は `<body>` へ戻ること"
    );

    // 子はまた開けること。
    child.open(&inner);
    assert!(child.is_open() && parent.is_open());

    child.close();
    parent.close();
    dialog.close();
    next_frames().await;
    parent.native_element().remove();
    child.native_element().remove();
    dialog.native_element().remove();
}

#[wasm_bindgen_test]
async fn popover_escape_in_a_dialog_closes_the_topmost_first() {
    let mut kept = None;
    with_ui(|ui| {
        let dialog = ui.dialog("確認")?;
        let opener = ui.button("設定")?;
        dialog.set_child(&opener);
        let parent = ui.popover()?;
        let inner = ui.button("詳細")?;
        parent.set_child(&inner);
        let child = ui.popover()?;
        let field = ui.text_input("")?;
        child.set_child(&field);
        kept = Some((dialog, opener, parent, inner, child, field));
        Ok(())
    });
    let (dialog, opener, parent, inner, child, field) = kept.expect("組み立て");

    dialog.open();
    parent.open(&opener);
    child.open(&inner);
    assert!(parent.is_open() && child.is_open());

    press_escape(field.native_element().as_ref(), false);
    assert!(!child.is_open(), "いちばん上の子が閉じること");
    assert!(parent.is_open(), "親は残ること");
    assert!(dialog.is_open());

    press_escape(inner.native_element().as_ref(), false);
    assert!(!parent.is_open());
    assert!(dialog.is_open());

    press_escape(opener.native_element().as_ref(), false);
    assert!(!dialog.is_open());
    next_frames().await;
    parent.native_element().remove();
    child.native_element().remove();
    dialog.native_element().remove();
}

#[wasm_bindgen_test]
async fn popover_closes_with_its_window_or_dialog() {
    let mut kept = None;
    with_ui(|ui| {
        let window = ui.window("ポップオーバー", 400.0, 300.0)?;
        let button = ui.button("設定")?;
        window.set_child(&button);
        let dialog = ui.dialog("確認")?;
        let inside = ui.button("詳細")?;
        dialog.set_child(&inside);
        let popover = ui.popover()?;
        popover.set_child(&ui.label("中身")?);
        let closed = Rc::new(Cell::new(0));
        popover.on_close({
            let closed = closed.clone();
            move || closed.set(closed.get() + 1)
        });
        kept = Some((window, button, dialog, inside, popover, closed));
        Ok(())
    });
    let (window, button, dialog, inside, popover, closed) = kept.expect("組み立て");

    popover.open(&button);
    assert!(popover.is_open());
    window.close();
    assert!(!popover.is_open(), "ウィンドウを閉じたら一緒に閉じること");
    next_frames().await;
    assert_eq!(closed.get(), 1, "外側を押したときと同じく知らせること");

    // 別のウィンドウのものは閉じないこと。
    dialog.open();
    popover.open(&inside);
    window.close();
    assert!(popover.is_open(), "ほかのウィンドウを閉じても残ること");

    dialog.close();
    assert!(!popover.is_open(), "ダイアログを閉じたら一緒に閉じること");
    // WebKit は `position-try-fallbacks` を持つ要素を中に残したままモーダルを
    // 閉じると描画が止まるので、閉じる前に `<body>` へ戻っていること。
    assert_eq!(
        popover.native_element().parent_element().as_ref(),
        Some(&body().unchecked_into())
    );
    next_frames().await;
    assert_eq!(closed.get(), 2);
    popover.native_element().remove();
    dialog.native_element().remove();
}

#[wasm_bindgen_test]
async fn popover_in_a_modal_dialog_can_be_used() {
    let mut kept = None;
    with_ui(|ui| {
        let (root, outside, popover, closed) = popover_fixture(ui)?;
        let field = ui.text_input("")?;
        popover.set_child(&field);
        let dialog = ui.dialog("確認")?;
        let inside = ui.button("詳細")?;
        dialog.set_child(&inside);
        kept = Some((root, outside, popover, closed, field, dialog, inside));
        Ok(())
    });
    let (root, outside, popover, closed, field, dialog, inside) = kept.expect("組み立て");
    let _mounted = Mounted::new(&root);
    let element = popover.native_element();

    dialog.open();
    popover.open(&inside);
    assert!(popover.is_open());
    assert_eq!(
        element.parent_element().as_ref(),
        Some(&dialog.native_element()),
        "ウィジェットと同じダイアログの中に置くこと"
    );
    // モーダルの外 (inert) に置かれていると、フォーカスを受け取れない。
    let input = field.native_element();
    input
        .unchecked_ref::<HtmlElement>()
        .focus()
        .expect("フォーカス");
    assert_eq!(
        body().owner_document().and_then(|doc| doc.active_element()),
        Some(input.clone()),
        "ダイアログの中のポップオーバーを操作できること"
    );

    // ダイアログの外のウィジェットへ開いたまま移しても、閉じた知らせは出ないこと。
    popover.open(&outside);
    assert!(popover.is_open(), "開いたまま移せること");
    assert_eq!(
        element.parent_element().as_ref(),
        Some(&body().unchecked_into())
    );
    next_frames().await;
    assert!(popover.is_open());
    assert_eq!(closed.get(), 0, "移しただけで通知しないこと");

    popover.close();
    dialog.close();
    element.remove();
    dialog.native_element().remove();
}

#[wasm_bindgen_test]
fn dialog_escape_closes_and_stops_the_browser_default() {
    with_ui(|ui| {
        let dialog = ui.dialog("確認")?;
        let seen = Rc::new(RefCell::new(Vec::new()));
        dialog.on_response({
            let seen = seen.clone();
            move |response| seen.borrow_mut().push(response)
        });

        dialog.open();
        assert!(dialog.is_open(), "open() でモーダルが出ること");

        let prevented = press_escape(dialog.native_element().as_ref(), false);
        assert!(!dialog.is_open(), "Esc で閉じること");
        assert_eq!(*seen.borrow(), vec![DialogResponse::Cancel]);
        // 既定動作を残すと、Safari は全画面のとき Esc をまず全画面の解除に
        // 使ってしまい、ダイアログを閉じるのに 2 回押すことになる。
        assert!(prevented, "Esc の既定動作を止めていること");

        dialog.native_element().remove();
        Ok(())
    });
}

#[wasm_bindgen_test]
fn dialog_leaves_escape_to_the_ime_while_composing() {
    with_ui(|ui| {
        let dialog = ui.dialog("確認")?;
        dialog.open();

        let prevented = press_escape(dialog.native_element().as_ref(), true);
        assert!(dialog.is_open(), "変換中の Esc では閉じないこと");
        assert!(!prevented, "変換中の Esc は IME へ渡すこと");

        dialog.close();
        dialog.native_element().remove();
        Ok(())
    });
}

// --------------------------------------------------------------- Toast

/// The toast's action buttons, in order.
fn toast_buttons(toast: &naui_web::Toast) -> Vec<HtmlElement> {
    let list = toast
        .native_element()
        .query_selector_all("button")
        .expect("ボタンを探せること");
    (0..list.length())
        .filter_map(|i| list.item(i))
        .filter_map(|node| node.dyn_into::<HtmlElement>().ok())
        .collect()
}

/// The labels of the toast's action buttons, in order.
fn toast_button_labels(toast: &naui_web::Toast) -> Vec<String> {
    toast_buttons(toast)
        .iter()
        .map(|b| b.text_content().unwrap_or_default())
        .collect()
}

/// Whether the toast's element is laid out (not `display: none`).
fn toast_is_displayed(toast: &naui_web::Toast) -> bool {
    web_sys::window()
        .and_then(|w| w.get_computed_style(&toast.native_element()).ok().flatten())
        .and_then(|style| style.get_property_value("display").ok())
        .is_some_and(|display| display != "none")
}

/// A toast shown while another is up waits its turn and comes up once the other is
/// dismissed; `High` comes up at once and puts the current one back at the front.
/// None of this is notified.
#[wasm_bindgen_test]
fn toast_waits_its_turn_and_high_comes_up_at_once() {
    with_ui(|ui| {
        let dismissed = Rc::new(Cell::new(0));
        let make = |message: &str| -> Result<_> {
            let toast = ui.toast(message)?;
            toast.set_timeout(0.0);
            toast.on_dismiss({
                let dismissed = dismissed.clone();
                move || dismissed.set(dismissed.get() + 1)
            });
            Ok(toast)
        };
        let first = make("1 つめ")?;
        let second = make("2 つめ")?;
        let urgent = make("急ぎ")?;
        urgent.set_priority(ToastPriority::High);

        first.show();
        second.show();
        assert!(first.is_visible() && toast_is_displayed(&first));
        assert!(second.is_queued() && !second.is_visible(), "後のものは並ぶ");
        assert!(!toast_is_displayed(&second), "並んでいる間は見えない");

        urgent.show();
        assert!(
            urgent.is_visible() && toast_is_displayed(&urgent),
            "すぐ出る"
        );
        assert!(first.is_queued() && !toast_is_displayed(&first), "列へ戻る");

        urgent.dismiss();
        assert!(first.is_visible(), "割り込まれたものが先に戻る");
        first.dismiss();
        assert!(second.is_visible() && toast_is_displayed(&second));
        second.dismiss();
        assert!(!toast_is_displayed(&second));
        assert_eq!(dismissed.get(), 0, "アプリ自身の操作は通知しない");

        for toast in [first, second, urgent] {
            toast.native_element().remove();
        }
        Ok(())
    });
}

/// Clicking an action button reports its index, then `on_dismiss`; by then the next
/// toast is up, and replacing the buttons from inside `on_action` is fine.
#[wasm_bindgen_test]
fn toast_action_buttons_report_their_index() {
    with_ui(|ui| {
        let toast = ui.toast("削除しました")?;
        toast.set_timeout(0.0);
        toast.set_actions(&["元に戻す", "開く"]);
        assert_eq!(toast.actions(), ["元に戻す", "開く"]);
        assert_eq!(toast_button_labels(&toast), ["元に戻す", "開く"]);
        let next = ui.toast("次")?;
        next.set_timeout(0.0);

        let seen = Rc::new(RefCell::new(Vec::new()));
        toast.on_action({
            let (seen, toast) = (seen.clone(), toast.clone());
            move |index| {
                seen.borrow_mut().push(format!("action {index}"));
                // 押された通知の中でボタンを差し替えても、走っている購読は消えない。
                toast.set_actions(&["やり直す"]);
            }
        });
        toast.on_dismiss({
            let (seen, next) = (seen.clone(), next.clone());
            move || {
                seen.borrow_mut()
                    .push(format!("dismiss (次: {})", next.is_visible()))
            }
        });

        toast.show();
        next.show();
        toast_buttons(&toast)[1].click();
        assert_eq!(
            *seen.borrow(),
            ["action 1", "dismiss (次: true)"],
            "番号が届き、消えた通知の時点で次が出ていること"
        );
        assert!(!toast.is_visible());
        assert_eq!(toast_button_labels(&toast), ["やり直す"]);

        next.dismiss();
        seen.borrow_mut().clear();
        toast.show();
        toast_buttons(&toast)[0].click();
        assert_eq!(*seen.borrow(), ["action 0", "dismiss (次: false)"]);

        toast.set_actions::<&str>(&[]);
        assert!(toast_buttons(&toast).is_empty(), "空の列でボタンが消える");
        toast.native_element().remove();
        next.native_element().remove();
        Ok(())
    });
}

/// Each position puts the toast 24 px from that edge of the viewport, and the start
/// and end sides swap in a right-to-left page.
#[wasm_bindgen_test]
fn toast_positions_follow_the_edges_and_sides() {
    let root = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.document_element())
        .expect("html");
    let _restore = PageDirection(root.get_attribute("dir"));
    let (width, height) = (
        f64::from(root.client_width()),
        f64::from(root.client_height()),
    );
    if width < 200.0 || height < 200.0 {
        // ペインが隠れたブラウザなどでは大きさが 0 になり、位置を確かめられない。
        return;
    }

    with_ui(|ui| {
        let toast = ui.toast("ここ")?;
        toast.set_timeout(0.0);
        for dir in ["ltr", "rtl"] {
            root.set_attribute("dir", dir).expect("dir");
            for position in ToastPosition::ALL {
                toast.set_position(position);
                assert_eq!(toast.position(), position);
                toast.show();
                let rect = toast.native_element().get_bounding_client_rect();
                if position.is_top() {
                    assert!((rect.top() - 24.0).abs() < 1.0, "{dir} {position:?} 上端");
                } else {
                    assert!(
                        (height - rect.bottom() - 24.0).abs() < 1.0,
                        "{dir} {position:?} 下端"
                    );
                }
                let from_left = rect.left();
                let from_right = width - rect.right();
                let (start, end) = if dir == "rtl" {
                    (from_right, from_left)
                } else {
                    (from_left, from_right)
                };
                match position.align() {
                    Align::Start => assert!((start - 24.0).abs() < 1.0, "{dir} {position:?}"),
                    Align::End => assert!((end - 24.0).abs() < 1.0, "{dir} {position:?}"),
                    _ => assert!(
                        (from_left - from_right).abs() < 1.0,
                        "{dir} {position:?} 中央: {from_left} / {from_right}"
                    ),
                }
                toast.dismiss();
            }
        }
        toast.native_element().remove();
        Ok(())
    });
}

// --------------------------------------------------------------- Sheet

/// The labels of a sheet's buttons, from the left.
fn sheet_button_labels(sheet: &naui_web::Sheet) -> Vec<String> {
    sheet_button_elements(sheet)
        .iter()
        .map(|button| button.text_content().unwrap_or_default())
        .collect()
}

fn sheet_button_elements(sheet: &naui_web::Sheet) -> Vec<HtmlElement> {
    let list = sheet
        .native_element()
        .query_selector_all("button")
        .expect("ボタンの検索");
    (0..list.length())
        .filter_map(|i| list.get(i))
        .map(|node| node.unchecked_into::<HtmlElement>())
        .collect()
}

#[wasm_bindgen_test]
fn sheet_lays_out_title_content_and_buttons() {
    with_ui(|ui| {
        let sheet = ui.sheet("新しいフォルダ")?;
        let field = ui.text_input("名称未設定")?;
        sheet.set_child(&field);
        sheet.set_buttons(
            DialogButtons::new()
                .primary("作成")
                .secondary("あとで")
                .cancel("キャンセル"),
        );
        let element = sheet.native_element();
        assert_eq!(element.tag_name(), "DIALOG");
        let heading = element
            .query_selector("h2")
            .expect("見出しの検索")
            .expect("見出し");
        assert_eq!(heading.text_content().as_deref(), Some("新しいフォルダ"));
        assert!(
            element.contains(Some(&field.native_element())),
            "中身が <dialog> の中に入ること"
        );
        let message: HtmlElement = element
            .query_selector("p")
            .expect("本文の検索")
            .expect("本文")
            .unchecked_into();
        assert!(message.hidden(), "本文は出さないこと");
        assert_eq!(
            sheet_button_labels(&sheet),
            ["あとで", "キャンセル", "作成"]
        );
        let buttons = sheet_button_elements(&sheet);
        assert_eq!(
            buttons[2].get_attribute("data-naui-role").as_deref(),
            Some("primary"),
            "主ボタンに Button::set_role と同じ印"
        );
        assert_eq!(buttons[1].get_attribute("data-naui-role"), None);
        let min_width = element
            .unchecked_ref::<HtmlElement>()
            .style()
            .get_property_value("min-width")
            .unwrap_or_default();
        assert!(
            min_width.contains("320px"),
            "最小の幅を持つこと: {min_width}"
        );

        sheet.set_title("");
        assert!(
            heading.unchecked_ref::<HtmlElement>().hidden(),
            "空の見出しは出さない"
        );

        sheet.open();
        assert!(sheet.is_open());
        sheet.close();
        assert!(!sheet.is_open());
        element.remove();
        Ok(())
    });
}

#[wasm_bindgen_test]
fn sheet_buttons_respond_and_can_be_disabled() {
    with_ui(|ui| {
        let sheet = ui.sheet("確認")?;
        sheet.set_buttons(DialogButtons::new().primary("作成").cancel("やめる"));
        let seen = Rc::new(RefCell::new(Vec::new()));
        sheet.on_response({
            let seen = seen.clone();
            move |response| seen.borrow_mut().push(response)
        });

        sheet.set_button_enabled(DialogResponse::Primary, false);
        sheet.set_button_enabled(DialogResponse::Cancel, false);
        assert!(!sheet.is_button_enabled(DialogResponse::Primary));
        assert!(sheet.is_button_enabled(DialogResponse::Cancel));
        let disabled = |sheet: &naui_web::Sheet| -> Vec<bool> {
            sheet_button_elements(sheet)
                .iter()
                .map(|button| button.has_attribute("disabled"))
                .collect()
        };
        assert_eq!(disabled(&sheet), [false, true]);
        sheet.set_buttons(DialogButtons::new().primary("保存").cancel("やめる"));
        assert_eq!(disabled(&sheet), [false, true], "差し替えても残ること");
        sheet.set_button_enabled(DialogResponse::Primary, true);
        assert_eq!(disabled(&sheet), [false, false]);

        sheet.open();
        sheet_button_elements(&sheet)[1].click();
        assert_eq!(*seen.borrow(), [DialogResponse::Primary]);
        assert!(!sheet.is_open(), "押したら閉じること");
        sheet.native_element().remove();
        Ok(())
    });
}

#[wasm_bindgen_test]
fn sheet_enter_in_a_text_field_presses_the_default_button() {
    with_ui(|ui| {
        let sheet = ui.sheet("名前")?;
        let column = ui.stack(Orientation::Vertical)?;
        let field = ui.text_input("")?;
        let check = ui.checkbox("あとで開く")?;
        column.append(&field);
        column.append(&check);
        sheet.set_child(&column);
        sheet.set_buttons(DialogButtons::new().primary("作成").cancel("やめる"));
        let seen = Rc::new(RefCell::new(Vec::new()));
        sheet.on_response({
            let seen = seen.clone();
            move |response| seen.borrow_mut().push(response)
        });
        sheet.open();
        let input = field.native_element();

        assert!(
            !press_enter(input.as_ref(), true),
            "変換中は IME へ渡すこと"
        );
        assert!(sheet.is_open());
        // Safari は変換を確定する Enter を isComposing なし・keyCode 229 で送る。
        assert!(
            !key_down(input.as_ref(), "Enter", false, false, 229),
            "Safari の変換確定の Enter も IME へ渡すこと"
        );
        assert!(sheet.is_open(), "変換確定の Enter では押さないこと");
        assert!(
            !key_down(input.as_ref(), "Escape", false, false, 229),
            "Safari の変換取り消しの Esc も IME へ渡すこと"
        );
        assert!(sheet.is_open(), "変換取り消しの Esc では閉じないこと");
        assert!(seen.borrow().is_empty());

        let checkbox = check
            .native_element()
            .query_selector("input")
            .expect("チェックボックスの検索")
            .unwrap_or_else(|| check.native_element());
        press_enter(checkbox.as_ref(), false);
        assert!(sheet.is_open(), "チェックボックスの Enter では押さないこと");

        sheet.set_button_enabled(DialogResponse::Primary, false);
        assert!(!press_enter(input.as_ref(), false));
        assert!(sheet.is_open(), "無効な主ボタンは Enter でも押せないこと");

        sheet.set_button_enabled(DialogResponse::Primary, true);
        assert!(press_enter(input.as_ref(), false), "既定の動作を止めること");
        assert_eq!(*seen.borrow(), [DialogResponse::Primary]);
        assert!(!sheet.is_open());

        // 主ボタンが無ければ、OK (取り消し) が既定のボタン。
        sheet.set_buttons(DialogButtons::new());
        sheet.open();
        press_enter(input.as_ref(), false);
        assert_eq!(
            *seen.borrow(),
            [DialogResponse::Primary, DialogResponse::Cancel]
        );

        // Esc は取り消し。
        sheet.open();
        press_escape(input.as_ref(), false);
        assert_eq!(seen.borrow().last(), Some(&DialogResponse::Cancel));
        assert!(!sheet.is_open());
        sheet.native_element().remove();
        Ok(())
    });
}

// ----------------------------------------------------------- PopupMenu

#[wasm_bindgen_test]
fn popup_menu_escape_closes_and_stops_the_browser_default() {
    with_ui(|ui| {
        let menu = ui.popup_menu()?;
        menu.set_items(&[PopupItem::new("先頭を選択")]);
        let anchor = ui.label("ここを右クリック")?;
        let _mounted = Mounted::new(&anchor);

        menu.open_at(&anchor, 10.0, 10.0);
        let element = menu.native_element();
        assert_ne!(computed(&element, "display"), "none", "メニューが出ること");

        // 購読しているのは document なので、`<body>` から上がってくる。
        let prevented = press_escape(body().as_ref(), false);
        assert_eq!(computed(&element, "display"), "none", "Esc で閉じること");
        assert!(prevented, "Esc の既定動作を止めていること");
        Ok(())
    });
}

/// A popup's submenu opens beside its heading, and a check item flips before the
/// notification.
#[wasm_bindgen_test]
fn popup_menu_submenus_and_checks() {
    with_ui(|ui| {
        let menu = ui.popup_menu()?;
        menu.set_items(&[
            PopupItem::new("折り返す").checked(true),
            PopupItem::separator(),
            PopupItem::submenu("並べ替え", [PopupItem::new("名前"), PopupItem::new("日付")]),
        ]);
        assert_eq!(menu.len(), 3);
        let anchor = ui.label("ここを右クリック")?;
        let _mounted = Mounted::new(&anchor);

        let seen = Rc::new(RefCell::new(Vec::new()));
        menu.on_select({
            let seen = seen.clone();
            let menu = menu.clone();
            move |path| {
                seen.borrow_mut()
                    .push((path.to_vec(), menu.is_item_checked(path)))
            }
        });

        menu.open_at(&anchor, 10.0, 10.0);
        let sort = menu.native_item(&[2]).expect("サブメニューの見出し");
        let submenu = menu.native_submenu(&[2]).expect("サブメニュー");
        assert_eq!(computed(&submenu, "display"), "none");
        hover(&sort);
        assert_ne!(computed(&submenu, "display"), "none", "乗ると開く");
        menu.native_item(&[2, 1]).expect("日付").click();
        assert_eq!(*seen.borrow(), vec![(vec![2, 1], false)]);
        assert_eq!(
            computed(&menu.native_element(), "display"),
            "none",
            "選ぶと閉じる"
        );
        assert_eq!(computed(&submenu, "display"), "none");

        menu.select(&[0]);
        menu.select(&[2]);
        assert_eq!(
            *seen.borrow(),
            vec![(vec![2, 1], false), (vec![0], false)],
            "印は通知の前に反転し、見出しは選べない"
        );
        let wrap = menu.native_item(&[0]).expect("項目");
        assert_eq!(wrap.get_attribute("aria-checked").as_deref(), Some("false"));
        Ok(())
    });
}

// ------------------------------------------------------------- MenuBar

#[wasm_bindgen_test]
fn menu_bar_builds_aria_roles_for_each_menu() {
    with_ui(|ui| {
        let menu_bar = ui.menu_bar()?;
        assert!(menu_bar.is_empty());

        menu_bar.set_menus(&[
            MenuSpec::new(
                "ファイル",
                [
                    MenuItem::new("新規").shortcut(Shortcut::new('n')),
                    MenuItem::separator(),
                    MenuItem::new("保存").enabled(false),
                ],
            ),
            MenuSpec::new("表示", ["拡大", "縮小"]),
        ]);

        assert_eq!(menu_bar.len(), 2);
        assert_eq!(menu_bar.menu_len(0), 3, "区切り線も 1 項目として数える");
        assert_eq!(menu_bar.menu_len(9), 0, "範囲外は 0");

        let bar = menu_bar.native_element();
        assert_eq!(bar.get_attribute("role").as_deref(), Some("menubar"));

        let title = menu_bar.native_title(0).expect("見出し");
        assert_eq!(title.get_attribute("role").as_deref(), Some("menuitem"));
        assert_eq!(
            title.get_attribute("aria-haspopup").as_deref(),
            Some("true")
        );
        assert_eq!(title.text_content().as_deref(), Some("ファイル"));

        let menu = menu_bar.native_menu(0).expect("メニュー");
        assert_eq!(menu.get_attribute("role").as_deref(), Some("menu"));

        let first = menu_bar.native_item(&[0, 0]).expect("先頭は項目");
        assert_eq!(first.get_attribute("role").as_deref(), Some("menuitem"));
        assert_eq!(
            first.get_attribute("aria-keyshortcuts").as_deref(),
            Some("Control+N"),
            "ショートカットは読み上げへも伝える"
        );
        assert!(
            first.text_content().unwrap_or_default().contains("Ctrl+N"),
            "ブラウザは右端の表示を持たないので naui が添える"
        );
        assert!(
            menu_bar.native_item(&[0, 1]).is_none(),
            "区切り線にボタンは無い"
        );
        assert!(menu_bar
            .native_item(&[0, 2])
            .expect("3 番目は項目")
            .has_attribute("disabled"));
        assert!(menu_bar.native_item(&[9, 0]).is_none(), "範囲外は None");

        assert!(menu_bar.is_item_enabled(&[0, 0]));
        assert!(!menu_bar.is_item_enabled(&[0, 1]), "区切り線は押せない");
        assert!(!menu_bar.is_item_enabled(&[0, 2]));

        // 項目ごとの指定と全体の指定は AND を取る。
        menu_bar.set_item_enabled(&[0, 2], true);
        assert!(!menu_bar
            .native_item(&[0, 2])
            .expect("項目")
            .has_attribute("disabled"));
        menu_bar.set_enabled(false);
        assert!(!menu_bar.is_item_enabled(&[0, 0]));
        assert!(menu_bar
            .native_title(0)
            .expect("見出し")
            .has_attribute("disabled"));
        menu_bar.set_enabled(true);
        assert!(
            menu_bar.is_item_enabled(&[0, 2]),
            "全体を戻すと項目ごとの指定が残る"
        );

        // 区切り線への set_item_enabled は無視する。
        menu_bar.set_item_enabled(&[0, 1], true);
        assert!(!menu_bar.is_item_enabled(&[0, 1]));

        menu_bar.set_menus(&[]);
        assert!(menu_bar.is_empty());
        assert!(menu_bar.native_title(0).is_none());
        Ok(())
    });
}

#[wasm_bindgen_test]
fn menu_bar_opens_on_the_title_and_closes_after_choosing() {
    with_ui(|ui| {
        let window = ui.window("メニューバー", 400.0, 300.0)?;
        let menu_bar = ui.menu_bar()?;
        menu_bar.set_menus(&[MenuSpec::new("ファイル", ["新規", "開く"])]);
        window.set_menu_bar(&menu_bar);

        let seen = Rc::new(RefCell::new(Vec::new()));
        menu_bar.on_activate({
            let seen = seen.clone();
            move |path| seen.borrow_mut().push(path.to_vec())
        });

        let title = menu_bar.native_title(0).expect("見出し");
        let menu = menu_bar.native_menu(0).expect("メニュー");
        assert_eq!(computed(&menu, "display"), "none", "はじめは閉じている");

        title.click();
        assert_ne!(computed(&menu, "display"), "none", "見出しを押すと開く");
        assert_eq!(
            title.get_attribute("aria-expanded").as_deref(),
            Some("true")
        );

        // 項目を押すと通知が届き、メニューは閉じる。
        menu_bar.native_item(&[0, 1]).expect("項目").click();
        assert_eq!(*seen.borrow(), vec![vec![0, 1]]);
        assert_eq!(computed(&menu, "display"), "none");
        assert_eq!(
            title.get_attribute("aria-expanded").as_deref(),
            Some("false")
        );

        // もう一度開いて、Esc で閉じる (購読しているのは document)。
        title.click();
        assert_ne!(computed(&menu, "display"), "none");
        let prevented = press_escape(body().as_ref(), false);
        assert_eq!(computed(&menu, "display"), "none", "Esc で閉じること");
        assert!(prevented, "Esc の既定動作を止めていること");

        window.clear_menu_bar();
        window.close();
        Ok(())
    });
}

#[wasm_bindgen_test]
fn menu_bar_shortcuts_reach_the_closure() {
    with_ui(|ui| {
        let menu_bar = ui.menu_bar()?;
        menu_bar.set_menus(&[MenuSpec::new(
            "ファイル",
            [
                MenuItem::new("保存").shortcut(Shortcut::new('s')),
                MenuItem::new("別名で保存").shortcut(Shortcut::new('s').shift(true)),
                MenuItem::new("閉じる")
                    .shortcut(Shortcut::new('w'))
                    .enabled(false),
            ],
        )]);
        let window = ui.window("メニューバー", 400.0, 300.0)?;
        window.set_menu_bar(&menu_bar);

        let seen = Rc::new(RefCell::new(Vec::new()));
        menu_bar.on_activate({
            let seen = seen.clone();
            move |path| seen.borrow_mut().push(path.to_vec())
        });

        let prevented = press_shortcut(body().as_ref(), "s", true, false, false);
        assert_eq!(*seen.borrow(), vec![vec![0, 0]]);
        assert!(prevented, "ブラウザの既定のショートカットは起こさない");

        // ⇧ の有無で別の項目になる。
        press_shortcut(body().as_ref(), "S", true, true, false);
        assert_eq!(*seen.borrow(), vec![vec![0, 0], vec![0, 1]]);

        // 修飾キーが足りない・余っているときは合わない。
        press_shortcut(body().as_ref(), "s", false, false, false);
        press_shortcut(body().as_ref(), "s", true, false, true);
        // 押せない項目のショートカットは効かない。
        press_shortcut(body().as_ref(), "w", true, false, false);
        assert_eq!(*seen.borrow(), vec![vec![0, 0], vec![0, 1]]);

        menu_bar.set_item_enabled(&[0, 2], true);
        press_shortcut(body().as_ref(), "w", true, false, false);
        assert_eq!(*seen.borrow(), vec![vec![0, 0], vec![0, 1], vec![0, 2]]);

        menu_bar.set_enabled(false);
        press_shortcut(body().as_ref(), "s", true, false, false);
        assert_eq!(
            *seen.borrow(),
            vec![vec![0, 0], vec![0, 1], vec![0, 2]],
            "無効なメニューバーは通知しない"
        );

        window.clear_menu_bar();
        window.close();
        Ok(())
    });
}

/// Shortcuts work only while the menu bar is attached to a window that is on screen.
#[wasm_bindgen_test]
fn menu_bar_shortcuts_follow_the_attachment() {
    with_ui(|ui| {
        let menu_bar = ui.menu_bar()?;
        menu_bar.set_menus(&[MenuSpec::new(
            "ファイル",
            [MenuItem::new("保存").shortcut(Shortcut::new('s'))],
        )]);
        let seen = Rc::new(Cell::new(0));
        menu_bar.on_activate({
            let seen = seen.clone();
            move |_path| seen.set(seen.get() + 1)
        });

        // 取り付ける前は、キーを見張っていない。
        let prevented = press_shortcut(body().as_ref(), "s", true, false, false);
        assert_eq!(seen.get(), 0, "取り付ける前は反応しない");
        assert!(!prevented, "ブラウザの既定動作も止めない");

        let window = ui.window("メニューバー", 400.0, 300.0)?;
        window.set_menu_bar(&menu_bar);
        press_shortcut(body().as_ref(), "s", true, false, false);
        assert_eq!(seen.get(), 1, "取り付けると効く");

        // 閉じた (隠した) ウィンドウのメニューバーは反応しない。
        window.close();
        let prevented = press_shortcut(body().as_ref(), "s", true, false, false);
        assert_eq!(seen.get(), 1, "閉じたウィンドウでは反応しない");
        assert!(!prevented);
        window.show();
        press_shortcut(body().as_ref(), "s", true, false, false);
        assert_eq!(seen.get(), 2, "出し直すとまた効く");

        // 外したメニューバーは、もう反応しない。
        window.clear_menu_bar();
        let prevented = press_shortcut(body().as_ref(), "s", true, false, false);
        assert_eq!(seen.get(), 2, "外したあとは反応しない");
        assert!(!prevented);

        // 付け直せば、また効く。
        window.set_menu_bar(&menu_bar);
        press_shortcut(body().as_ref(), "s", true, false, false);
        assert_eq!(seen.get(), 3);

        window.clear_menu_bar();
        window.close();
        Ok(())
    });
}

/// Menu bars of hidden windows or other windows do not prevent Escape's default
/// action (they are not the ones whose open menu should close).
#[wasm_bindgen_test]
fn menu_bar_escape_is_left_alone_when_it_is_not_ours() {
    with_ui(|ui| {
        let window = ui.window("メニューバー", 400.0, 300.0)?;
        let menu_bar = ui.menu_bar()?;
        menu_bar.set_menus(&[MenuSpec::new("ファイル", ["新規"])]);
        window.set_menu_bar(&menu_bar);
        let title = menu_bar.native_title(0).expect("見出し");
        let menu = menu_bar.native_menu(0).expect("メニュー");

        // 閉じたウィンドウでは、開いていたメニューも一緒に閉じ、Esc は拾わない。
        title.click();
        assert_ne!(computed(&menu, "display"), "none");
        window.close();
        assert_eq!(
            title.get_attribute("aria-expanded").as_deref(),
            Some("false"),
            "ウィンドウを閉じるとメニューも閉じる"
        );
        let prevented = press_escape(body().as_ref(), false);
        assert!(!prevented, "隠れたウィンドウは Esc の既定動作を止めない");

        // 別のウィンドウの中から上がってきた Esc も拾わない。
        window.show();
        let other = ui.window("別のウィンドウ", 400.0, 300.0)?;
        let input = ui.text_input("")?;
        other.set_child(&input);
        title.click();
        assert_ne!(computed(&menu, "display"), "none");
        let prevented = press_escape(input.native_element().as_ref(), false);
        assert!(!prevented, "別のウィンドウの Esc の既定動作は止めない");
        assert_ne!(computed(&menu, "display"), "none", "メニューは開いたまま");

        // 自分のウィンドウ (や、どのウィンドウにも属さないところ) からなら閉じる。
        let prevented = press_escape(body().as_ref(), false);
        assert!(prevented);
        assert_eq!(computed(&menu, "display"), "none");

        window.clear_menu_bar();
        window.close();
        other.close();
        Ok(())
    });
}

/// Even with two windows having the same shortcut, it notifies only once.
#[wasm_bindgen_test]
fn menu_bar_shortcuts_reach_only_one_window() {
    with_ui(|ui| {
        let spec = [MenuSpec::new(
            "ファイル",
            [MenuItem::new("保存").shortcut(Shortcut::new('s'))],
        )];

        let first_window = ui.window("1 つ目", 400.0, 300.0)?;
        let first_input = ui.text_input("")?;
        first_window.set_child(&first_input);
        let first = ui.menu_bar()?;
        first.set_menus(&spec);
        first_window.set_menu_bar(&first);

        let second_window = ui.window("2 つ目", 400.0, 300.0)?;
        let second_input = ui.text_input("")?;
        second_window.set_child(&second_input);
        let second = ui.menu_bar()?;
        second.set_menus(&spec);
        second_window.set_menu_bar(&second);

        let seen = Rc::new(RefCell::new(Vec::new()));
        first.on_activate({
            let seen = seen.clone();
            move |_path| seen.borrow_mut().push(1)
        });
        second.on_activate({
            let seen = seen.clone();
            move |_path| seen.borrow_mut().push(2)
        });

        // キーが上がってきたウィンドウのメニューバーだけが受け取る。
        press_shortcut(
            second_input.native_element().as_ref(),
            "s",
            true,
            false,
            false,
        );
        assert_eq!(*seen.borrow(), vec![2], "2 つ目のウィンドウの中から");
        press_shortcut(
            first_input.native_element().as_ref(),
            "s",
            true,
            false,
            false,
        );
        assert_eq!(*seen.borrow(), vec![2, 1], "1 つ目のウィンドウの中から");

        // どのウィンドウにも属さないところからのキーは、1 つだけが受け取る。
        press_shortcut(body().as_ref(), "s", true, false, false);
        assert_eq!(seen.borrow().len(), 3, "二重に通知しない");

        first_window.clear_menu_bar();
        second_window.clear_menu_bar();
        first_window.close();
        second_window.close();
        Ok(())
    });
}

/// Fires `pointerenter` on an element (the pointer moving onto it).
fn hover(element: &HtmlElement) {
    let event = PointerEvent::new("pointerenter").expect("ポインタイベントの生成");
    element.dispatch_event(&event).expect("イベントの配送");
}

/// A check item becomes `menuitemcheckbox` with a visible ✓, and a submenu opens
/// beside its heading on click or hover.
#[wasm_bindgen_test]
fn menu_bar_submenus_and_checks() {
    with_ui(|ui| {
        let window = ui.window("メニューバー", 400.0, 300.0)?;
        let menu_bar = ui.menu_bar()?;
        menu_bar.set_menus(&[MenuSpec::new(
            "表示",
            [
                MenuItem::new("サイドバー").checked(true),
                MenuItem::submenu(
                    "拡大",
                    [MenuItem::new("拡大"), MenuItem::submenu("深い", ["さらに"])],
                ),
                MenuItem::new("全画面"),
                MenuItem::submenu("閉じた", ["中"]).enabled(false),
            ],
        )]);
        window.set_menu_bar(&menu_bar);

        let sidebar = menu_bar.native_item(&[0, 0]).expect("項目");
        assert_eq!(
            sidebar.get_attribute("role").as_deref(),
            Some("menuitemcheckbox")
        );
        assert_eq!(
            sidebar.get_attribute("aria-checked").as_deref(),
            Some("true")
        );
        assert!(sidebar.text_content().unwrap_or_default().starts_with('✓'));
        let full = menu_bar.native_item(&[0, 2]).expect("項目");
        assert_eq!(full.get_attribute("role").as_deref(), Some("menuitem"));
        assert_eq!(
            full.first_element_child()
                .and_then(|m| m.text_content())
                .as_deref(),
            Some(""),
            "印の無い項目にも印の列を空けて、文字の頭をそろえる"
        );

        let zoom = menu_bar.native_item(&[0, 1]).expect("サブメニューの見出し");
        assert_eq!(zoom.get_attribute("aria-haspopup").as_deref(), Some("menu"));
        let submenu = menu_bar.native_submenu(&[0, 1]).expect("サブメニュー");
        assert_eq!(submenu.get_attribute("role").as_deref(), Some("menu"));
        let deep = menu_bar.native_submenu(&[0, 1, 1]).expect("3 段目");
        assert!(menu_bar.native_submenu(&[0, 0]).is_none());

        let seen = Rc::new(RefCell::new(Vec::new()));
        menu_bar.on_activate({
            let seen = seen.clone();
            let menu_bar = menu_bar.clone();
            move |path| {
                seen.borrow_mut()
                    .push((path.to_vec(), menu_bar.is_item_checked(path)))
            }
        });

        let title = menu_bar.native_title(0).expect("見出し");
        title.click();
        assert_eq!(
            computed(&submenu, "display"),
            "none",
            "開いた直後は閉じている"
        );
        zoom.click();
        assert_ne!(computed(&submenu, "display"), "none", "見出しを押すと開く");
        assert_eq!(zoom.get_attribute("aria-expanded").as_deref(), Some("true"));
        let zoom_rect = zoom.get_bounding_client_rect();
        let submenu_rect = submenu.get_bounding_client_rect();
        assert!(
            submenu_rect.left() >= zoom_rect.right() - 1.0
                || submenu_rect.right() <= zoom_rect.left() + 1.0,
            "見出しの横に出る"
        );
        hover(&menu_bar.native_item(&[0, 1, 1]).expect("深い"));
        assert_ne!(computed(&deep, "display"), "none", "乗るだけでも開く");

        // 兄弟の普通の項目に乗ると、サブメニューは閉じる。
        hover(&full);
        assert_eq!(computed(&submenu, "display"), "none");
        assert_eq!(computed(&deep, "display"), "none");
        assert_eq!(
            zoom.get_attribute("aria-expanded").as_deref(),
            Some("false")
        );
        // 押せないサブメニューは開かない。
        hover(&menu_bar.native_item(&[0, 3]).expect("閉じた"));
        let closed = menu_bar.native_submenu(&[0, 3]).expect("サブメニュー");
        assert_eq!(computed(&closed, "display"), "none");
        assert!(menu_bar
            .native_item(&[0, 3, 0])
            .expect("中")
            .has_attribute("disabled"));

        // 奥の項目を押すと、経路で届き、メニューは全部閉じる。
        zoom.click();
        hover(&menu_bar.native_item(&[0, 1, 1]).expect("深い"));
        menu_bar.native_item(&[0, 1, 1, 0]).expect("さらに").click();
        assert_eq!(*seen.borrow(), vec![(vec![0, 1, 1, 0], false)]);
        assert_eq!(
            computed(&menu_bar.native_menu(0).expect("メニュー"), "display"),
            "none"
        );
        assert_eq!(computed(&submenu, "display"), "none");
        assert_eq!(computed(&deep, "display"), "none");

        // 印のある項目を押すと、通知の前に反転する。
        title.click();
        sidebar.click();
        assert_eq!(seen.borrow()[1], (vec![0, 0], false));
        assert_eq!(
            sidebar.get_attribute("aria-checked").as_deref(),
            Some("false")
        );
        assert!(!sidebar.text_content().unwrap_or_default().contains('✓'));
        menu_bar.set_item_checked(&[0, 0], true);
        assert_eq!(
            sidebar.get_attribute("aria-checked").as_deref(),
            Some("true")
        );
        assert_eq!(seen.borrow().len(), 2, "set_item_checked は通知しない");

        // サブメニューを止めると中も止まる。
        menu_bar.set_item_enabled(&[0, 1], false);
        assert!(zoom.has_attribute("disabled"));
        assert!(menu_bar
            .native_item(&[0, 1, 1, 0])
            .expect("さらに")
            .has_attribute("disabled"));

        window.clear_menu_bar();
        window.close();
        Ok(())
    });
}

/// Function keys work on their own, inside submenus too, and show their names.
#[wasm_bindgen_test]
fn menu_bar_function_keys_reach_the_closure() {
    with_ui(|ui| {
        let menu_bar = ui.menu_bar()?;
        menu_bar.set_menus(&[MenuSpec::new(
            "表示",
            [
                MenuItem::new("再読み込み").shortcut(Shortcut::function(5)),
                MenuItem::submenu(
                    "開発",
                    [MenuItem::new("調べる")
                        .shortcut(Shortcut::function(12).primary(true).shift(true))],
                ),
                MenuItem::new("記号").shortcut(Shortcut::new('/')),
            ],
        )]);
        let window = ui.window("メニューバー", 400.0, 300.0)?;
        window.set_menu_bar(&menu_bar);

        let reload = menu_bar.native_item(&[0, 0]).expect("項目");
        assert_eq!(
            reload.get_attribute("aria-keyshortcuts").as_deref(),
            Some("F5")
        );
        assert!(reload.text_content().unwrap_or_default().contains("F5"));
        assert_eq!(
            menu_bar
                .native_item(&[0, 1, 0])
                .expect("項目")
                .get_attribute("aria-keyshortcuts")
                .as_deref(),
            Some("Control+Shift+F12")
        );
        let symbol = menu_bar.native_item(&[0, 2]).expect("項目");
        assert!(
            !symbol.has_attribute("aria-keyshortcuts"),
            "記号のショートカットはどの環境でも登録しない"
        );

        let seen = Rc::new(RefCell::new(Vec::new()));
        menu_bar.on_activate({
            let seen = seen.clone();
            move |path| seen.borrow_mut().push(path.to_vec())
        });

        let prevented = press_shortcut(body().as_ref(), "F5", false, false, false);
        assert_eq!(*seen.borrow(), vec![vec![0, 0]]);
        assert!(prevented, "F5 の再読み込みは起こさない");
        // 主修飾キーが余っていれば合わない。
        let prevented = press_shortcut(body().as_ref(), "F5", true, false, false);
        assert!(!prevented);
        press_shortcut(body().as_ref(), "F12", true, true, false);
        assert_eq!(*seen.borrow(), vec![vec![0, 0], vec![0, 1, 0]]);
        press_shortcut(body().as_ref(), "/", true, false, false);
        assert_eq!(seen.borrow().len(), 2);

        window.clear_menu_bar();
        window.close();
        Ok(())
    });
}

#[wasm_bindgen_test]
fn menu_bar_attaches_to_the_top_of_the_window() {
    with_ui(|ui| {
        let window = ui.window("メニューバー", 400.0, 300.0)?;
        let content = ui.label("中身")?;
        window.set_child(&content);

        let menu_bar = ui.menu_bar()?;
        menu_bar.set_menus(&[MenuSpec::new("ファイル", ["新規"])]);
        window.set_menu_bar(&menu_bar);

        let bar = menu_bar.native_element();
        let parent = bar.parent_element().expect("親要素");
        assert_eq!(
            parent.first_element_child().as_ref(),
            Some(&bar),
            "ウィンドウの先頭に入る"
        );

        // 中身を差し替えても先頭に残る。
        let other = ui.label("別の中身")?;
        window.set_child(&other);
        assert_eq!(
            bar.parent_element()
                .and_then(|p| p.first_element_child())
                .as_ref(),
            Some(&bar),
            "中身を入れ替えても付いたまま"
        );

        window.clear_menu_bar();
        assert!(bar.parent_element().is_none(), "外すとページから消える");
        window.close();
        Ok(())
    });
}

#[wasm_bindgen_test]
fn menu_bar_callback_is_reentrant_and_replaceable() {
    with_ui(|ui| {
        let menu_bar = ui.menu_bar()?;
        menu_bar.set_menus(&[MenuSpec::new("ファイル", ["新規", "開く"])]);

        let seen = Rc::new(RefCell::new(Vec::new()));
        menu_bar.on_activate({
            let seen = seen.clone();
            let menu_bar = menu_bar.clone();
            move |path| {
                seen.borrow_mut().push(path.to_vec());
                // 通知の中でメニューを組み替え、コールバックも差し替える。
                menu_bar.set_menus(&[MenuSpec::new("編集", ["元に戻す"])]);
                menu_bar.on_activate({
                    let seen = seen.clone();
                    move |path| {
                        seen.borrow_mut()
                            .push(path.iter().map(|i| i + 10).collect())
                    }
                });
            }
        });

        menu_bar.activate(&[0, 1]);
        assert_eq!(*seen.borrow(), vec![vec![0, 1]]);
        assert_eq!(menu_bar.len(), 1);

        menu_bar.activate(&[0, 0]);
        assert_eq!(
            *seen.borrow(),
            vec![vec![0, 1], vec![10, 10]],
            "差し替えたコールバックが呼ばれる"
        );
        Ok(())
    });
}

// --------------------------------------------------------------- Theme

#[wasm_bindgen_test]
fn theme_switches_the_documents_color_scheme() {
    with_ui(|ui| {
        let root: Element = web_sys::window()
            .and_then(|w| w.document())
            .and_then(|d| d.document_element())
            .expect("html 要素");

        ui.set_theme(Theme::Dark)?;
        assert_eq!(ui.theme(), Theme::Dark);
        assert_eq!(computed(&root, "color-scheme"), "dark");

        ui.set_theme(Theme::Light)?;
        assert_eq!(computed(&root, "color-scheme"), "light");

        // ページの見た目をテスト前へ戻す。
        ui.set_theme(Theme::System)?;
        assert_eq!(computed(&root, "color-scheme"), "light dark");
        Ok(())
    });
}

// ------------------------------------------------------- Window / 構造

#[wasm_bindgen_test]
fn checkbox_is_a_label_around_a_native_input() {
    with_ui(|ui| {
        let checkbox = ui.checkbox("印")?;
        let _mounted = Mounted::new(&checkbox);
        let element = checkbox.native_element();
        assert_eq!(element.tag_name(), "LABEL");

        // 見た目を作り込まず、ブラウザ標準のチェックボックスを使っている。
        let input = first_input(&element);
        assert_eq!(input.type_(), "checkbox");
        assert_eq!(computed(&element, "display"), "inline-flex");
        Ok(())
    });
}

// --------------------------------------------------------- Breadcrumbs

/// Takes out the breadcrumbs' `<a>`s in order.
fn crumb_links(nav: &Element) -> Vec<HtmlElement> {
    let links = nav.query_selector_all("a").expect("a の検索");
    (0..links.length())
        .filter_map(|index| links.item(index))
        .map(|node| node.unchecked_into())
        .collect()
}

/// Only ancestors are links (`href`); the current position and items that cannot be
/// selected are plain text. The separator is `›`, and item text is not interpreted
/// as HTML.
#[wasm_bindgen_test]
fn breadcrumbs_link_only_the_ancestors() {
    with_ui(|ui| {
        let breadcrumbs = ui.breadcrumbs()?;
        let mut items = NavItem::list(["<b>&</b>", "書類", "2026"]);
        items[1].enabled = false;
        breadcrumbs.set_items(&items);
        let _mounted = Mounted::new(&breadcrumbs);
        let nav = breadcrumbs.native_element();

        let items = nav.query_selector_all("li").expect("li の検索");
        let texts: Vec<String> = (0..items.length())
            .filter_map(|index| items.item(index))
            .map(|li| li.text_content().unwrap_or_default())
            .collect();
        assert_eq!(texts, ["<b>&</b>", "›書類", "›2026"]);

        let links = crumb_links(&nav);
        assert!(links[0].query_selector("b").expect("b の検索").is_none());
        assert!(links[0].has_attribute("href"), "祖先はリンク");
        assert!(
            !links[1].has_attribute("href"),
            "選べない項目はリンクにしない"
        );
        assert!(!links[2].has_attribute("href"), "現在地はリンクにしない");
        assert_eq!(
            links[2].get_attribute("aria-current").as_deref(),
            Some("page")
        );
        assert_eq!(links[0].get_attribute("aria-current"), None);
        Ok(())
    });
}

/// Clicking an ancestor notifies; clicking the current position or an item that
/// cannot be selected does not. Even when the current position moves, each item's
/// width does not change (it is not made bold).
#[wasm_bindgen_test]
fn breadcrumbs_click_moves_the_current_place() {
    with_ui(|ui| {
        let breadcrumbs = ui.breadcrumbs()?;
        let mut items = NavItem::list(["ホーム", "書類", "2026"]);
        items[1].enabled = false;
        breadcrumbs.set_items(&items);
        let log = Rc::new(RefCell::new(Vec::new()));
        breadcrumbs.on_select({
            let log = log.clone();
            move |index| log.borrow_mut().push(index)
        });
        let _mounted = Mounted::new(&breadcrumbs);
        let links = crumb_links(&breadcrumbs.native_element());
        let widths = || -> Vec<f64> {
            links
                .iter()
                .map(|link| link.get_bounding_client_rect().width())
                .collect()
        };
        let before = widths();

        links[2].click();
        links[1].click();
        assert!(log.borrow().is_empty(), "現在地と選べない項目は通知しない");
        assert_eq!(breadcrumbs.selected(), Some(2));

        links[0].click();
        assert_eq!(log.borrow().as_slice(), [0]);
        assert_eq!(breadcrumbs.selected(), Some(0));
        assert!(
            !links[0].has_attribute("href"),
            "新しい現在地はリンクでなくなる"
        );
        assert!(links[2].has_attribute("href"), "前の現在地はリンクに戻る");
        assert_eq!(widths(), before, "現在地が移っても幅は変わらない");
        Ok(())
    });
}

// ------------------------------------------------------------- サイドバー

fn sidebar_fixture() -> Vec<SidebarSection> {
    vec![
        SidebarSection::untitled([
            SidebarItem::new("一般").icon(ToolbarIcon::Settings),
            SidebarItem::new("検索"),
        ]),
        SidebarSection::new(
            "場所",
            [
                SidebarItem::new("書類").icon(ToolbarIcon::Open),
                SidebarItem::new("共有").enabled(false),
            ],
        ),
    ]
}

/// The sidebar's item buttons (in running-number order).
fn sidebar_buttons(aside: &Element) -> Vec<HtmlElement> {
    let found = aside
        .query_selector_all("li > button")
        .expect("ボタンの検索");
    (0..found.length())
        .filter_map(|i| found.item(i))
        .map(|node| node.unchecked_into::<HtmlElement>())
        .collect()
}

/// The preferred languages are `navigator.languages`, and `languagechange` reads
/// them again. Only a real change reaches the closure, and naui's own strings stay
/// as chosen at startup.
#[wasm_bindgen_test]
fn preferred_languages_follow_languagechange() {
    with_ui(|ui| {
        let window = web_sys::window().expect("window");
        let navigator = window.navigator();
        let read = || -> Vec<String> {
            let languages: Vec<String> = navigator
                .languages()
                .iter()
                .filter_map(|tag| tag.as_string())
                .collect();
            if languages.is_empty() {
                navigator.language().into_iter().collect()
            } else {
                languages
            }
        };
        let browser = read();
        assert_eq!(ui.preferred_languages(), browser);
        let strings = naui_core::ui_strings();

        let seen = Rc::new(RefCell::new(Vec::<Vec<String>>::new()));
        let sink = seen.clone();
        ui.on_preferred_languages_change(move |tags| sink.borrow_mut().push(tags.to_vec()));
        let fire = || {
            let event = web_sys::Event::new("languagechange").unwrap();
            window.dispatch_event(&event).unwrap();
        };

        fire();
        assert!(seen.borrow().is_empty(), "変わっていなければ呼ばれない");

        // `navigator.languages` は書き換えられないので、インスタンスに同名の
        // 値を置いて原型のゲッターを隠す。
        let changed = ["fr-FR", "ja-JP"];
        let array: js_sys::Array = changed.iter().map(|tag| JsValue::from_str(tag)).collect();
        let descriptor = js_sys::Object::new();
        js_sys::Reflect::set(&descriptor, &"value".into(), &array).unwrap();
        js_sys::Reflect::set(&descriptor, &"configurable".into(), &JsValue::TRUE).unwrap();
        js_sys::Object::define_property(&navigator, &"languages".into(), &descriptor);
        fire();
        let restored = js_sys::Reflect::delete_property(&navigator, &"languages".into());
        assert_eq!(*seen.borrow(), [changed.map(String::from).to_vec()]);
        assert_eq!(ui.preferred_languages(), changed);
        assert!(
            std::ptr::eq(naui_core::ui_strings(), strings),
            "naui の文字列は起動時の言語のまま"
        );

        assert_eq!(restored, Ok(true));
        fire();
        assert_eq!(seen.borrow().last(), Some(&browser));
        assert_eq!(ui.preferred_languages(), browser);
        Ok(())
    });
}

/// The labels naui chooses itself come from the table for `navigator.languages`.
#[wasm_bindgen_test]
fn own_labels_follow_the_browser_language() {
    with_ui(|ui| {
        let navigator = web_sys::window().expect("window").navigator();
        let preferred: Vec<String> = navigator
            .languages()
            .iter()
            .filter_map(|tag| tag.as_string())
            .collect();
        let text = naui_core::UiStrings::for_languages(&preferred);
        assert_eq!(
            naui_core::ui_strings(),
            text,
            "起動時にブラウザの言語 {preferred:?} から表を選んでいること"
        );

        let label = |element: &web_sys::Element| element.get_attribute("aria-label");
        let breadcrumbs = ui.breadcrumbs()?;
        assert_eq!(
            label(&breadcrumbs.native_element()).as_deref(),
            Some(text.breadcrumbs)
        );
        let pagination = ui.pagination(3)?;
        assert_eq!(
            label(&pagination.native_element()).as_deref(),
            Some(text.pagination)
        );
        let sidebar = ui.sidebar()?;
        let nav = sidebar
            .native_element()
            .query_selector("nav")
            .ok()
            .flatten()
            .expect("<nav>");
        assert_eq!(label(&nav).as_deref(), Some(text.sidebar));
        Ok(())
    });
}

#[wasm_bindgen_test]
fn sidebar_builds_a_nav_with_headed_lists() {
    with_ui(|ui| {
        let sidebar = ui.sidebar()?;
        assert!(sidebar.is_empty());
        sidebar.set_sections(&sidebar_fixture());
        assert_eq!(sidebar.len(), 4);

        let aside = sidebar.native_element();
        assert_eq!(aside.tag_name(), "ASIDE");
        let nav = aside.query_selector("nav").ok().flatten().expect("<nav>");
        assert!(nav.get_attribute("aria-label").is_some(), "読み上げの名前");

        let lists = nav.query_selector_all("ul").expect("一覧の検索");
        assert_eq!(lists.length(), 2, "まとまりごとに <ul>");
        let heading = nav
            .query_selector("[role=heading]")
            .ok()
            .flatten()
            .expect("見出し");
        assert_eq!(heading.text_content().as_deref(), Some("場所"));
        let second: Element = lists.item(1).expect("2 つ目の一覧").unchecked_into();
        assert_eq!(
            second.get_attribute("aria-labelledby"),
            heading.get_attribute("id"),
            "見出しが一覧の名前になる"
        );

        let buttons = sidebar_buttons(&aside);
        let labels: Vec<String> = buttons
            .iter()
            .map(|b| b.text_content().unwrap_or_default())
            .collect();
        assert_eq!(labels, ["一般", "検索", "書類", "共有"]);
        assert!(buttons[0].query_selector("svg").ok().flatten().is_some());
        assert!(buttons[1].query_selector("svg").ok().flatten().is_none());
        assert!(buttons[3].has_attribute("disabled"), "選べない項目は無効");
        let _mounted = Mounted::new_element(&aside);
        let label = buttons[0]
            .query_selector("span")
            .ok()
            .flatten()
            .expect("文字");
        assert_eq!(
            computed(&label, "text-overflow"),
            "ellipsis",
            "入りきらない文字は末尾を省略記号にする"
        );
        assert_eq!(computed(&label, "white-space"), "nowrap", "折り返さない");
        Ok(())
    });
}

#[wasm_bindgen_test]
fn sidebar_click_selects_and_notifies() {
    with_ui(|ui| {
        let sidebar = ui.sidebar()?;
        sidebar.set_sections(&sidebar_fixture());
        let seen = Rc::new(RefCell::new(Vec::new()));
        sidebar.on_select({
            let seen = seen.clone();
            move |index| seen.borrow_mut().push(index)
        });
        let aside = sidebar.native_element();
        let _mounted = Mounted::new_element(&aside);
        let buttons = sidebar_buttons(&aside);

        buttons[2].click();
        assert_eq!(sidebar.selected(), Some(2));
        assert_eq!(*seen.borrow(), [2]);
        assert_eq!(
            buttons[2].get_attribute("aria-current").as_deref(),
            Some("page")
        );
        buttons[3].click();
        assert_eq!(sidebar.selected(), Some(2), "無効な項目は押せない");

        sidebar.set_selected(0);
        assert_eq!(sidebar.selected(), Some(0));
        assert!(!buttons[2].has_attribute("aria-current"));
        assert_eq!(seen.borrow().len(), 1, "set_selected は通知しない");
        sidebar.set_selected(3);
        sidebar.set_selected(9);
        assert_eq!(sidebar.selected(), Some(0), "選べない・範囲外は無視");

        sidebar.select(1);
        assert_eq!(*seen.borrow(), [2, 1], "select は通知する");

        sidebar.set_sections(&sidebar_fixture());
        assert_eq!(sidebar.selected(), Some(1), "同じ番号が選べれば残る");
        sidebar.set_items(&SidebarItem::list(["ひとつ"]));
        assert_eq!(sidebar.selected(), None);
        sidebar.set_selected(0);
        sidebar.clear_selection();
        assert_eq!(sidebar.selected(), None);
        assert_eq!(seen.borrow().len(), 2, "差し替えと解除は通知しない");
        Ok(())
    });
}

/// An item's `detail` is a second line under the label, and its `menu` replaces
/// the browser's context menu on that item only. A choice arrives with the item's
/// running number and the entry's path.
#[wasm_bindgen_test]
fn sidebar_items_have_a_second_line_and_a_menu() {
    with_ui(|ui| {
        let sidebar = ui.sidebar()?;
        sidebar.set_items(&[
            SidebarItem::new("旅行")
                .detail("昨日")
                .menu(vec![PopupItem::new("名前を変える"), PopupItem::new("削除")]),
            SidebarItem::new("メニューなし"),
            SidebarItem::new("無効")
                .menu(vec![PopupItem::new("削除")])
                .enabled(false),
        ]);
        let chosen = Rc::new(RefCell::new(Vec::new()));
        sidebar.on_menu_select({
            let chosen = chosen.clone();
            move |index, path: &[usize]| chosen.borrow_mut().push((index, path.to_vec()))
        });
        let aside = sidebar.native_element();
        let _mounted = Mounted::new_element(&aside);
        let buttons = sidebar_buttons(&aside);
        assert_eq!(buttons[0].text_content().as_deref(), Some("旅行昨日"));
        assert_eq!(buttons[1].text_content().as_deref(), Some("メニューなし"));

        let prevented = mouse_at_center(&buttons[1], "contextmenu", 2);
        assert!(
            !prevented,
            "メニューの無い項目ではブラウザのメニューを残すこと"
        );
        let prevented = mouse_at_center(&buttons[0], "contextmenu", 2);
        assert!(
            prevented,
            "メニューのある項目ではブラウザのメニューを止めること"
        );
        let entries = body()
            .query_selector_all("[role=menuitem]")
            .expect("メニューの項目の検索");
        let entry = (0..entries.length())
            .filter_map(|i| entries.item(i))
            .map(|node| node.unchecked_into::<HtmlElement>())
            .find(|entry| entry.text_content().as_deref() == Some("削除"))
            .expect("項目のメニューが開くこと");
        entry.click();
        assert_eq!(*chosen.borrow(), [(0, vec![1])]);
        assert_eq!(sidebar.selected(), None, "メニューでは選択を変えないこと");

        sidebar.select_menu_item(0, &[0]);
        sidebar.select_menu_item(0, &[5]);
        sidebar.select_menu_item(1, &[0]);
        sidebar.select_menu_item(2, &[0]);
        assert_eq!(
            *chosen.borrow(),
            [(0, vec![1]), (0, vec![0])],
            "範囲外・メニューの無い項目・無効な項目は無視すること"
        );
        Ok(())
    });
}

#[wasm_bindgen_test]
fn sidebar_attaches_to_the_left_of_the_window() {
    with_ui(|ui| {
        let window = ui.window("サイドバー", 600.0, 300.0)?;
        let content = ui.label("中身")?;
        window.set_child(&content);
        let menu_bar = ui.menu_bar()?;
        menu_bar.set_menus(&[MenuSpec::new("ファイル", ["新規"])]);
        window.set_menu_bar(&menu_bar);

        let sidebar = ui.sidebar()?;
        sidebar.set_items(&SidebarItem::list(["一般"]));
        window.set_sidebar(&sidebar);

        let root = window.native_element();
        let aside = sidebar.native_element();
        assert!(root.contains(Some(&aside)), "ウィンドウの中に入る");
        // サイドバーと中身は SplitView の start と end に入り、間が仕切り。
        let start = aside.parent_element().expect("start 側の区画");
        let divider: Element = sidebar.native_divider().unchecked_into();
        assert_eq!(start.next_element_sibling(), Some(divider.clone()));
        assert_eq!(divider.get_attribute("role").as_deref(), Some("separator"));
        let end = divider.next_element_sibling().expect("end 側の区画");
        let element = content.native_element();
        assert!(
            end.contains(Some(&element)),
            "子はサイドバーの右の中身の側へ移る"
        );
        // 開閉ボタンはツールバーの行の先頭 (メニューバーの直下)。
        let row = sidebar
            .native_toggle_button()
            .parent_element()
            .expect("ツールバーの行");
        assert_eq!(row.parent_element().as_ref(), Some(&root));
        assert_eq!(
            menu_bar.native_element().next_element_sibling(),
            Some(row.clone()),
            "ツールバーの行はメニューバーの直下"
        );
        assert_eq!(
            row.first_element_child(),
            Some(sidebar.native_toggle_button())
        );
        assert_eq!(
            root.first_element_child(),
            Some(menu_bar.native_element()),
            "メニューバーは先頭に残る"
        );

        // 表示枠の幅はランナーによって 0 になることがあるので、実際の幅では
        // なく、区画へ書いた幅と、余りを受け取る指定を見る。
        let start_html: &HtmlElement = start.unchecked_ref();
        let width_of =
            |pane: &HtmlElement| pane.style().get_property_value("width").unwrap_or_default();
        assert_eq!(
            width_of(start_html),
            format!("{DEFAULT_SIDEBAR_WIDTH}px"),
            "既定の幅"
        );
        assert_eq!(computed(&end, "flex-grow"), "1", "中身が残りの幅を受け取る");

        sidebar.set_width(160.0);
        assert_eq!(width_of(start_html), "160px");
        assert_eq!(sidebar.width(), 160.0);
        sidebar.set_width(40.0);
        assert_eq!(
            sidebar.width(),
            naui_core::SIDEBAR_MIN_WIDTH,
            "下限より狭くはならない"
        );
        sidebar.set_width(160.0);
        sidebar.set_collapsed(true);
        assert!(sidebar.is_collapsed());
        assert!(start_html.hidden(), "閉じるとサイドバーの区画が隠れる");
        // 属性だけでなく、実際に描かれなくなっていること (インラインの
        // `display` が `[hidden]` より強いので、属性だけでは消えない)。
        assert_eq!(computed(&start, "display"), "none", "区画が実際に消える");
        assert_eq!(
            computed(&divider, "display"),
            "none",
            "仕切りも実際に消える"
        );
        assert!(
            divider.unchecked_ref::<HtmlElement>().hidden(),
            "仕切りも隠れる"
        );
        assert_eq!(sidebar.width(), 160.0, "閉じても幅は覚えている");
        sidebar.set_collapsed(false);
        assert!(!start_html.hidden());
        assert_eq!(
            computed(&start, "display"),
            "flex",
            "開き直すと元の並びに戻る"
        );

        // 付けたまま子を差し替えても中身の側に入る。
        let other = ui.label("別の中身")?;
        window.set_child(&other);
        assert!(end.contains(Some(&other.native_element())));

        window.clear_sidebar();
        assert!(!root.contains(Some(&aside)), "外すとページから消える");
        assert_eq!(
            other.native_element().parent_element().as_ref(),
            Some(&root),
            "子はウィンドウの直下へ戻る"
        );
        window.clear_menu_bar();
        window.close();
        Ok(())
    });
}

#[wasm_bindgen_test]
fn sidebar_callback_is_reentrant_and_replaceable() {
    with_ui(|ui| {
        let sidebar = ui.sidebar()?;
        sidebar.set_items(&SidebarItem::list(["春", "夏"]));
        let seen = Rc::new(RefCell::new(Vec::new()));
        sidebar.on_select({
            let sidebar = sidebar.clone();
            let seen = seen.clone();
            move |index| {
                seen.borrow_mut().push(index);
                sidebar.set_items(&SidebarItem::list(["冬"]));
                let seen = seen.clone();
                sidebar.on_select(move |index| seen.borrow_mut().push(100 + index));
            }
        });
        sidebar.select(1);
        assert_eq!(sidebar.len(), 1);
        sidebar.select(0);
        assert_eq!(*seen.borrow(), [1, 100]);
        Ok(())
    });
}

#[wasm_bindgen_test]
fn sidebar_toggle_button_collapses_and_notifies() {
    with_ui(|ui| {
        let window = ui.window("サイドバーの開閉", 600.0, 300.0)?;
        let content = ui.label("中身")?;
        window.set_child(&content);
        let menu_bar = ui.menu_bar()?;
        menu_bar.set_menus(&[MenuSpec::new("ファイル", ["新規"])]);
        window.set_menu_bar(&menu_bar);
        let toolbar = ui.toolbar()?;
        toolbar.set_items(&[ToolbarItem::new(ToolbarIcon::New, "新規")]);
        window.set_toolbar(&toolbar);

        let sidebar = ui.sidebar()?;
        sidebar.set_items(&SidebarItem::list(["一般"]));
        let seen = Rc::new(RefCell::new(Vec::new()));
        sidebar.on_collapse({
            let seen = seen.clone();
            move |collapsed| seen.borrow_mut().push(collapsed)
        });
        window.set_sidebar(&sidebar);

        let aside = sidebar.native_element();
        let toggle: HtmlElement = sidebar.native_toggle_button().unchecked_into();
        assert_eq!(
            toggle.get_attribute("aria-controls"),
            aside.get_attribute("id"),
            "ボタンがどの区画を開閉するかを読み上げに伝える"
        );
        assert_eq!(
            toggle.get_attribute("aria-expanded").as_deref(),
            Some("true")
        );
        // ツールバーの行に [開閉ボタン][ツールバー] の順で並ぶ (macOS と同じ)。
        let row = toggle.parent_element().expect("ツールバーの行");
        assert_eq!(
            toggle.next_element_sibling(),
            Some(toolbar.native_element()),
            "開閉ボタンの右隣がツールバー"
        );

        let start = aside.parent_element().expect("start 側の区画");
        let element = content.native_element();
        let before_toggle = toggle.get_bounding_client_rect();
        let before_content = element.get_bounding_client_rect().top();
        toggle.click();
        assert!(sidebar.is_collapsed());
        assert_eq!(computed(&start, "display"), "none", "ボタンで実際に消える");
        assert_eq!(
            toggle.parent_element(),
            Some(row.clone()),
            "ボタンは動かない"
        );
        let after_toggle = toggle.get_bounding_client_rect();
        assert_eq!(
            (after_toggle.top(), after_toggle.left()),
            (before_toggle.top(), before_toggle.left()),
            "開閉してもボタンの位置は変わらない"
        );
        assert_eq!(
            element.get_bounding_client_rect().top(),
            before_content,
            "開閉しても中身が上下しない"
        );
        assert_eq!(
            toggle.get_attribute("aria-expanded").as_deref(),
            Some("false")
        );
        assert_eq!(*seen.borrow(), [true]);
        toggle.click();
        assert!(!sidebar.is_collapsed());
        assert_eq!(*seen.borrow(), [true, false]);

        sidebar.set_collapsed(true);
        assert_eq!(
            toggle.get_attribute("aria-expanded").as_deref(),
            Some("false")
        );
        sidebar.set_collapsed(false);
        assert_eq!(seen.borrow().len(), 2, "set_collapsed では通知しない");

        // ツールバーを外してもボタンだけの行が残り、サイドバーを外すと消える。
        window.clear_toolbar();
        assert_eq!(toggle.parent_element(), Some(row.clone()));
        assert_eq!(
            menu_bar.native_element().next_element_sibling(),
            Some(row.clone()),
            "組み直してもメニューバーの直下"
        );
        window.clear_sidebar();
        assert!(toggle.parent_element().is_none(), "外すとボタンも消える");
        assert!(row.parent_element().is_none(), "空の行は置かない");
        window.clear_menu_bar();
        window.close();
        Ok(())
    });
}

/// Solid icons (the media controls and a filled star) are filled with the text
/// color, and the others stay line drawings.
#[wasm_bindgen_test]
fn toolbar_fills_only_solid_icons() {
    with_ui(|ui| {
        let toolbar = ui.toolbar()?;
        toolbar.set_items(&[
            ToolbarItem::new(ToolbarIcon::Play, "再生"),
            ToolbarItem::new(ToolbarIcon::StarFilled, "お気に入り"),
            ToolbarItem::new(ToolbarIcon::Star, "お気に入りでない"),
        ]);
        let svgs = toolbar
            .native_element()
            .query_selector_all("svg")
            .expect("svg を探す");
        let fills: Vec<_> = (0..svgs.length())
            .map(|i| {
                svgs.item(i)
                    .expect("svg")
                    .unchecked_into::<web_sys::Element>()
                    .get_attribute("fill")
            })
            .collect();
        assert_eq!(
            fills,
            [
                Some("currentColor".to_owned()),
                Some("currentColor".to_owned()),
                Some("none".to_owned()),
            ]
        );
        Ok(())
    });
}

/// The computed `transform` of an element (`none` when there is none).
fn transform_of(element: &Element) -> String {
    web_sys::window()
        .and_then(|w| w.get_computed_style(element).ok().flatten())
        .and_then(|style| style.get_property_value("transform").ok())
        .unwrap_or_default()
}

/// In a right-to-left layout the icons that point along the reading direction
/// (back, forward, undo) are mirrored, in the toolbar, on a button and on the back
/// button of `AdaptivePanes`, while the others (search, play, a check mark) keep
/// their shape. A part of the page set back to `dir="ltr"` keeps them as they are,
/// and a left-to-right page mirrors nothing.
#[wasm_bindgen_test]
fn direction_icons_turn_in_a_right_to_left_layout() {
    const MIRRORED: &str = "matrix(-1, 0, 0, 1, 0, 0)";
    let root = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.document_element())
        .expect("html");
    let _restore = PageDirection(root.get_attribute("dir"));

    with_ui(|ui| {
        let icons = [
            (ToolbarIcon::Back, true),
            (ToolbarIcon::Forward, true),
            (ToolbarIcon::Undo, true),
            (ToolbarIcon::Search, false),
            (ToolbarIcon::Play, false),
            (ToolbarIcon::Done, false),
        ];
        let toolbar = ui.toolbar()?;
        toolbar.set_items(
            &icons
                .iter()
                .map(|&(icon, _)| ToolbarItem::new(icon, format!("{icon:?}")))
                .collect::<Vec<_>>(),
        );
        let _toolbar = Mounted::new_element(&toolbar.native_element());
        let toolbar_svgs = || -> Vec<Element> {
            let svgs = toolbar
                .native_element()
                .query_selector_all("svg")
                .expect("svg を探す");
            (0..svgs.length())
                .map(|i| svgs.item(i).expect("svg").unchecked_into())
                .collect()
        };
        assert_eq!(toolbar_svgs().len(), icons.len());

        let back = ui.button("戻る")?;
        back.set_icon(Some(ToolbarIcon::Back));
        let search = ui.button("検索")?;
        search.set_icon(Some(ToolbarIcon::Search));
        let _back = Mounted::new(&back);
        let _search = Mounted::new(&search);
        let button_svg = |button: &naui_web::Button| -> Element {
            button
                .native_element()
                .query_selector("svg")
                .ok()
                .flatten()
                .expect("ボタンの絵")
        };

        let panes = ui.adaptive_panes()?;
        let _panes = Mounted::new(&panes);
        let panes_svg = panes
            .native_back_button()
            .query_selector("svg")
            .ok()
            .flatten()
            .expect("戻るボタンの矢印 (文字の「←」ではなく線画)");

        // 右から左では、向きのあるものだけが裏返る。
        naui_web::apply_layout_direction(Some(LayoutDirection::Rtl));
        for ((icon, mirrored), svg) in icons.iter().zip(toolbar_svgs()) {
            let expected = if *mirrored { MIRRORED } else { "none" };
            assert_eq!(transform_of(&svg), expected, "ツールバーの {icon:?}");
        }
        assert_eq!(transform_of(&button_svg(&back)), MIRRORED, "ボタンの戻る");
        assert_eq!(transform_of(&button_svg(&search)), "none", "ボタンの検索");
        // 戻るボタンは 2 区画のあいだ display: none で箱を持たないので、計算後の
        // transform ではなく、裏返す規則に当たるかで見る。
        let turned = |svg: &Element| {
            svg.matches("[data-naui-mirror]:dir(rtl)")
                .expect("セレクタ")
        };
        assert!(turned(&panes_svg), "一覧と詳細の戻るボタン");

        // ページの一部を左から右に戻すと、そこでは裏返らない。
        let _ = back.native_element().set_attribute("dir", "ltr");
        assert_eq!(
            transform_of(&button_svg(&back)),
            "none",
            "dir=\"ltr\" の中では裏返らない"
        );
        let _ = back.native_element().remove_attribute("dir");

        // 左から右では何も裏返らない。
        naui_web::apply_layout_direction(Some(LayoutDirection::Ltr));
        for ((icon, _), svg) in icons.iter().zip(toolbar_svgs()) {
            assert_eq!(
                transform_of(&svg),
                "none",
                "左から右のツールバーの {icon:?}"
            );
        }
        assert_eq!(transform_of(&button_svg(&back)), "none");
        assert!(!turned(&panes_svg));
        Ok(())
    });
}

/// When the window gets too narrow for the sidebar and
/// `SIDEBAR_COLLAPSE_CONTENT_WIDTH` of content, the sidebar collapses before the
/// paint and expands again when it widens. What the user chose is kept.
#[wasm_bindgen_test]
async fn sidebar_collapses_when_the_window_narrows() {
    let mut kept = None;
    with_ui(|ui| {
        let window = ui.window("サイドバーの自動の開閉", 760.0, 300.0)?;
        window.set_child(&ui.label("中身")?);
        let sidebar = ui.sidebar()?;
        sidebar.set_items(&SidebarItem::list(["一般"]));
        assert!(sidebar.auto_collapse(), "既定で自動で畳む");
        let seen = Rc::new(RefCell::new(Vec::new()));
        sidebar.on_collapse({
            let seen = seen.clone();
            move |collapsed| seen.borrow_mut().push(collapsed)
        });
        window.set_sidebar(&sidebar);
        window.show();
        kept = Some((window, sidebar, seen));
        Ok(())
    });
    let (window, sidebar, seen) = kept.expect("window");
    next_frames().await;
    assert!(!sidebar.is_collapsed(), "広いうちは開いている");
    assert!(seen.borrow().is_empty());
    let toggle: HtmlElement = sidebar.native_toggle_button().unchecked_into();
    let narrow = DEFAULT_SIDEBAR_WIDTH + naui_core::SIDEBAR_COLLAPSE_CONTENT_WIDTH - 60.0;

    window.set_size(narrow, 300.0);
    frames_until(|| !seen.borrow().is_empty()).await;
    assert!(sidebar.is_collapsed(), "狭めると畳まれる");
    assert_eq!(*seen.borrow(), [true], "畳んだことが届く");
    assert_eq!(
        toggle.get_attribute("aria-expanded").as_deref(),
        Some("false"),
        "ボタンも閉じた側"
    );

    window.set_size(760.0, 300.0);
    frames_until(|| seen.borrow().len() >= 2).await;
    assert!(!sidebar.is_collapsed(), "広げると開き直す");
    assert_eq!(*seen.borrow(), [true, false]);
    assert_eq!(sidebar.width(), DEFAULT_SIDEBAR_WIDTH, "幅は変わらない");

    // 狭いうちに利用者が開いたら開いたまま。
    window.set_size(narrow, 300.0);
    frames_until(|| seen.borrow().len() >= 3).await;
    toggle.click();
    assert!(!sidebar.is_collapsed());
    window.set_size(narrow - 20.0, 300.0);
    next_frames().await;
    assert!(!sidebar.is_collapsed(), "狭いまま動かしても閉じない");

    // 利用者が閉じたものは、狭めて広げても開かない。
    window.set_size(760.0, 300.0);
    next_frames().await;
    toggle.click();
    window.set_size(narrow, 300.0);
    next_frames().await;
    window.set_size(760.0, 300.0);
    next_frames().await;
    assert!(sidebar.is_collapsed(), "利用者が閉じたまま");
    assert_eq!(*seen.borrow(), [true, false, true, false, true]);

    // 切ると畳まない。
    sidebar.set_collapsed(false);
    sidebar.set_auto_collapse(false);
    assert!(!sidebar.auto_collapse());
    window.set_size(narrow, 300.0);
    next_frames().await;
    assert!(!sidebar.is_collapsed(), "切っていれば畳まない");
    assert_eq!(seen.borrow().len(), 5);
    window.close();
}

#[wasm_bindgen_test]
fn sidebar_divider_resizes_and_notifies() {
    with_ui(|ui| {
        let sidebar = ui.sidebar()?;
        sidebar.set_items(&SidebarItem::list(["一般"]));
        let seen = Rc::new(RefCell::new(Vec::new()));
        sidebar.on_resize({
            let seen = seen.clone();
            move |width| seen.borrow_mut().push(width)
        });
        sidebar.set_width(200.0);
        assert!(seen.borrow().is_empty(), "set_width では通知しない");

        // 仕切りは SplitView と同じく矢印キーでも動く (10 px ずつ)。
        let divider = sidebar.native_divider();
        let key = |name: &str| {
            let init = KeyboardEventInit::new();
            init.set_key(name);
            init.set_bubbles(true);
            let event = KeyboardEvent::new_with_keyboard_event_init_dict("keydown", &init)
                .expect("キーイベント");
            divider.dispatch_event(&event).expect("配送");
        };
        key("ArrowRight");
        assert_eq!(sidebar.width(), 210.0);
        assert_eq!(*seen.borrow(), [210.0], "利用者が動かしたら通知する");
        for _ in 0..20 {
            key("ArrowLeft");
        }
        assert_eq!(
            sidebar.width(),
            naui_core::SIDEBAR_MIN_WIDTH,
            "下限で止まる"
        );

        // 閉じている間に置いた幅が、開き直したときに反映され、その後の操作も
        // 通知される。
        sidebar.set_collapsed(true);
        sidebar.set_width(300.0);
        sidebar.set_collapsed(false);
        let start: HtmlElement = sidebar
            .native_element()
            .parent_element()
            .expect("start 側の区画")
            .unchecked_into();
        assert_eq!(
            start
                .style()
                .get_property_value("width")
                .unwrap_or_default(),
            "300px",
            "開き直すと閉じている間に置いた幅"
        );
        let count = seen.borrow().len();
        key("ArrowRight");
        assert_eq!(sidebar.width(), 310.0);
        assert_eq!(
            seen.borrow().len(),
            count + 1,
            "開き直したあとの操作も通知する"
        );
        Ok(())
    });
}

// ------------------------------------------------------------- Scroll

/// A scroll view 100 high holding tall content.
fn tall_scroll(ui: &Ui, rows: usize) -> Result<(naui_web::Scroll, naui_web::Stack)> {
    let pane = ui.stack(Orientation::Vertical)?;
    for i in 0..rows {
        pane.append(&ui.label(&format!("行 {i}"))?);
    }
    let scroll = ui.scroll()?;
    scroll.set_child(&pane);
    scroll.set_sizing(Sizing::fixed(200.0, 100.0));
    Ok((scroll, pane))
}

#[wasm_bindgen_test]
fn scroll_measures_and_moves() {
    with_ui(|ui| {
        let (scroll, _pane) = tall_scroll(ui, 40)?;
        let _mounted = Mounted::new(&scroll);

        let m = scroll.metrics();
        assert_eq!((m.x, m.y), (0.0, 0.0), "最初は先頭: {m:?}");
        assert_eq!(m.viewport_height, 100.0, "{m:?}");
        assert!(
            m.content_height > m.viewport_height,
            "はみ出している: {m:?}"
        );

        scroll.scroll_to(0.0, 30.0);
        assert_eq!(scroll.metrics().y, 30.0);

        scroll.scroll_to_end();
        let end = scroll.metrics();
        assert_eq!(end.y, end.max_y(), "末尾へ: {end:?}");
        assert_eq!(end.distance_to_end(), 0.0);

        scroll.scroll_to(-50.0, 1e9);
        let clamped = scroll.metrics();
        assert_eq!((clamped.x, clamped.y), (0.0, clamped.max_y()));
        Ok(())
    });
}

/// Short content still covers the visible area, so a `Fill` child takes the
/// leftover; tall content grows past it and scrolls. Matches GtkViewport, WinUI's
/// ScrollViewer and the clip-view constraints on macOS.
#[wasm_bindgen_test]
fn scroll_content_covers_the_viewport() {
    with_ui(|ui| {
        let pane = ui.stack(Orientation::Vertical)?;
        pane.append(&ui.label("見出し")?);
        let filler = ui.stack(Orientation::Vertical)?;
        filler.set_sizing(Sizing::fill());
        pane.append(&filler);
        let scroll = ui.scroll()?;
        scroll.set_child(&pane);
        scroll.set_sizing(Sizing::fixed(200.0, 300.0));
        let _mounted = Mounted::new(&scroll);

        let height =
            |widget: &dyn Widget| widget.native_element().get_bounding_client_rect().height();
        assert_eq!(height(&pane), 300.0, "短い中身も表示領域の高さになる");
        assert!(
            height(&filler) > 250.0,
            "Fill の子が余りを受け取る: {}",
            height(&filler)
        );
        let m = scroll.metrics();
        assert_eq!(m.max_y(), 0.0, "はみ出さないので送れない: {m:?}");

        for i in 0..40 {
            pane.append(&ui.label(&format!("行 {i}"))?);
        }
        assert!(height(&pane) > 300.0, "長い中身は表示領域を越えて伸びる");
        let m = scroll.metrics();
        assert!(m.max_y() > 0.0, "はみ出した分を送れる: {m:?}");
        Ok(())
    });
}

/// A `Fill` image asks for no size and fits into what it is given, so a large one
/// does not push a vertical `Scroll` out. Asking for its pixel size, it pushed the
/// content (and the rows after it) to the image's height.
#[wasm_bindgen_test]
async fn fill_image_does_not_push_a_scroll() {
    // 3000x2000 の PNG。SVG だと自然な大きさが画素の大きさにならない (WebKit)。
    let canvas: web_sys::HtmlCanvasElement = web_sys::window()
        .and_then(|window| window.document())
        .expect("document")
        .create_element("canvas")
        .expect("canvas の生成")
        .unchecked_into();
    canvas.set_width(3000);
    canvas.set_height(2000);
    let source = canvas.to_data_url().expect("PNG への書き出し");
    let mut kept = None;
    with_ui(|ui| {
        let pane = ui.stack(Orientation::Vertical)?;
        pane.append(&ui.label("見出し")?);
        let image = ui.image(&source)?;
        image.set_sizing(Sizing::fill());
        pane.append(&image);
        pane.append(&ui.label("下端")?);
        let scroll = ui.scroll()?;
        scroll.set_child(&pane);
        scroll.set_sizing(Sizing::fixed(200.0, 300.0));
        kept = Some((scroll, pane, image));
        Ok(())
    });
    let (scroll, _pane, image) = kept.expect("組み立て");
    let _mounted = Mounted::new(&scroll);
    let frame = image.native_element();
    let element: web_sys::HtmlImageElement = picture_of(&frame);
    assert_eq!(computed(&frame, "contain"), "size", "枠を封じ込める");
    assert_eq!(
        computed(element.as_ref(), "contain"),
        "none",
        "画像そのものは封じ込めない (WebKit は object-fit で歪める)"
    );
    for _ in 0..40 {
        if element.complete() && element.natural_height() > 0 {
            break;
        }
        wait_millis(50).await;
    }
    next_frames().await;
    assert_eq!(element.natural_height(), 2000, "画像が読み込まれていること");
    let m = scroll.metrics();
    assert_eq!(
        m.content_height, m.viewport_height,
        "中身は表示領域に収まる: {m:?}"
    );
    let height = element.get_bounding_client_rect().height();
    assert!(
        height > 100.0 && height < 300.0,
        "画像は余りを受け取る: {height}"
    );

    // `Auto` の軸が残るときは、縦横比から大きさを決めるので封じ込めない。
    image.set_sizing(Sizing::fill_width());
    assert_eq!(computed(&frame, "contain"), "none");
}

/// The `<img>` / `<video>` in an image's or a video's frame.
fn picture_of<T: JsCast>(frame: &web_sys::Element) -> T {
    frame
        .first_element_child()
        .expect("枠の中の画像")
        .unchecked_into()
}

/// Waits until the `<img>` has finished loading (successfully or not).
async fn wait_for_image(element: &web_sys::HtmlImageElement) {
    for _ in 0..40 {
        if element.complete() {
            break;
        }
        wait_millis(50).await;
    }
}

const RED_SVG: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" width="24" height="16" viewBox="0 0 24 16">
  <rect width="24" height="16" fill="#ff0000"/>
</svg>"##;

/// Bytes and pixels are shown through `blob:` URLs, decoded by the browser, and the
/// URL shown before is let go.
#[wasm_bindgen_test]
async fn image_shows_bytes_and_pixels() {
    let mut kept = None;
    with_ui(|ui| {
        kept = Some(ui.image("")?);
        Ok(())
    });
    let image = kept.expect("組み立て");
    let _mounted = Mounted::new(&image);
    let element: web_sys::HtmlImageElement = picture_of(&image.native_element());

    image.set_accessible_label(Some("赤い札"));
    assert_eq!(
        element.get_attribute("aria-label").as_deref(),
        Some("赤い札"),
        "名前は枠の <div> でなく <img> に付ける"
    );
    image.set_accessible_label(None);
    assert!(element.get_attribute("aria-label").is_none());

    image.set_bytes(RED_SVG.as_bytes());
    assert!(element.src().starts_with("blob:"), "blob: の URL で出す");
    assert_eq!(image.source(), "");
    wait_for_image(&element).await;
    assert!(image.is_loaded(), "SVG のバイト列が読み込まれる");
    assert_eq!(
        (element.natural_width(), element.natural_height()),
        (24, 16)
    );
    let first = element.src();

    image
        .set_pixels(3, 2, &[0, 128, 255, 255].repeat(6))
        .expect("画素");
    assert_ne!(element.src(), first, "新しい URL に替わる");
    wait_for_image(&element).await;
    assert!(image.is_loaded(), "画素が PNG として読み込まれる");
    assert_eq!((element.natural_width(), element.natural_height()), (3, 2));

    // 読み込んだ画素を描き戻して、色とアルファがそのまま渡ったかを見る。
    image.set_pixels(1, 1, &[255, 0, 0, 128]).expect("画素");
    wait_for_image(&element).await;
    let canvas: web_sys::HtmlCanvasElement = web_sys::window()
        .and_then(|w| w.document())
        .expect("document")
        .create_element("canvas")
        .expect("canvas")
        .unchecked_into();
    canvas.set_width(1);
    canvas.set_height(1);
    let context: CanvasRenderingContext2d = canvas
        .get_context("2d")
        .expect("2d")
        .expect("2d")
        .unchecked_into();
    context
        .draw_image_with_html_image_element(&element, 0.0, 0.0)
        .expect("drawImage");
    let data = context
        .get_image_data(0.0, 0.0, 1.0, 1.0)
        .expect("画素")
        .data();
    assert_eq!(data.0[3], 128, "アルファがそのまま渡る");
    assert!(data.0[0] >= 250 && data.0[1] == 0, "赤のまま: {:?}", data.0);

    assert!(image.set_pixels(2, 2, &[0; 4]).is_err(), "大きさと合わない");

    image.set_bytes(b"not an image");
    wait_for_image(&element).await;
    assert!(!image.is_loaded(), "読めないバイト列は読み込まれない");

    image.set_source("");
    assert!(element.get_attribute("src").is_none());
}

/// A `Fill` video does not ask for the height its width and aspect ratio give,
/// the same as an image, so it fits into the leftover space of a vertical `Scroll`.
#[wasm_bindgen_test]
fn fill_video_does_not_ask_for_its_size() {
    with_ui(|ui| {
        let video = ui.video("")?;
        let element = video.native_element();
        let _mounted = Mounted::new(&video);
        assert_eq!(
            computed(&element, "contain"),
            "none",
            "Auto は大きさを求める"
        );

        video.set_sizing(Sizing::fill());
        assert_eq!(
            computed(&element, "contain"),
            "size",
            "Fill は大きさを求めない"
        );
        let picture: web_sys::Element = picture_of(&element);
        assert_eq!(picture.tag_name(), "VIDEO");
        assert_eq!(
            computed(&picture, "contain"),
            "none",
            "封じ込めるのは枠で、動画そのものではない"
        );

        // `Auto` の軸が残るときは、縦横比から大きさを決めるので封じ込めない。
        video.set_sizing(Sizing::fill_width());
        assert_eq!(computed(&element, "contain"), "none");
        Ok(())
    });
}

/// A `Fill` image with a maximum keeps a size in an `Auto` row even when a `Fill`
/// row takes the rest: its pixel size, held to the maximum. With its natural size
/// contained to zero, it collapsed there and could not be seen (in Firefox even
/// when the maximum was given with `contain-intrinsic-height`).
///
/// In a `Fill` row it grows up to the maximum in the middle of the cell, and in a
/// cell lower than the maximum it shrinks to the cell. A height fixed at the maximum
/// would keep the row from shrinking.
#[wasm_bindgen_test]
async fn capped_fill_image_asks_for_its_maximum() {
    let canvas: web_sys::HtmlCanvasElement = web_sys::window()
        .and_then(|window| window.document())
        .expect("document")
        .create_element("canvas")
        .expect("canvas の生成")
        .unchecked_into();
    // 画素の大きさが上限を超える画像。Auto の行では上限で抑えた高さになる。
    canvas.set_width(400);
    canvas.set_height(300);
    let source = canvas.to_data_url().expect("PNG への書き出し");
    let mut kept = None;
    with_ui(|ui| {
        let image = ui.image(&source)?;
        image.set_sizing(Sizing::fill().max_height(100.0));
        let rest = ui.stack(Orientation::Vertical)?;
        rest.set_sizing(Sizing::fill());
        let grid = ui.grid()?;
        grid.set_column_track(0, naui_core::Track::FILL);
        grid.set_row_track(0, naui_core::Track::Auto);
        grid.set_row_track(1, naui_core::Track::FILL);
        grid.attach(&image, GridCell::new(0, 0));
        grid.attach(&rest, GridCell::new(0, 1));
        grid.set_sizing(Sizing::fixed(300.0, 300.0));
        kept = Some((grid, image, rest));
        Ok(())
    });
    let (grid, image, rest) = kept.expect("組み立て");
    let _mounted = Mounted::new(&grid);
    let frame = image.native_element();
    let element: web_sys::HtmlImageElement = picture_of(&frame);
    for _ in 0..40 {
        if element.complete() && element.natural_height() > 0 {
            break;
        }
        wait_millis(50).await;
    }
    next_frames().await;
    assert_eq!(
        computed(&frame, "contain"),
        "none",
        "上限が自然な大きさを抑えるので封じ込めない"
    );
    let height = element.get_bounding_client_rect().height();
    assert_eq!(height, 100.0, "Auto 行でも上限の高さを保つ");
    let rest_height = rest.native_element().get_bounding_client_rect().height();
    assert_eq!(rest_height, 200.0, "残りは Fill の行が受け取る");

    // Fill の行に置けば、上限まで広がってマスの縦中央に来る。
    grid.set_row_track(0, naui_core::Track::FILL);
    grid.set_row_track(1, naui_core::Track::Auto);
    grid.remove(GridCell::new(0, 1));
    next_frames().await;
    let grid_rect = grid.native_element().get_bounding_client_rect();
    let rect = element.get_bounding_client_rect();
    assert_eq!(rect.height(), 100.0, "上限まで広がる");
    assert_eq!(rect.top() - grid_rect.top(), 100.0, "縦はマスの中央");

    // マスが上限より低ければ、マスに合わせて縮む。
    grid.set_sizing(Sizing::fixed(300.0, 60.0));
    next_frames().await;
    assert_eq!(
        element.get_bounding_client_rect().height(),
        60.0,
        "マスより大きくならない"
    );
    assert_eq!(
        grid.native_element().get_bounding_client_rect().height(),
        60.0,
        "行もマスの高さに収まる"
    );
}

/// Calls "append, then scroll to the end", as in a chat, back to back.
#[wasm_bindgen_test]
fn scroll_to_end_after_appending() {
    with_ui(|ui| {
        let (scroll, pane) = tall_scroll(ui, 20)?;
        let _mounted = Mounted::new(&scroll);
        scroll.scroll_to_end();
        let before = scroll.metrics();
        for i in 0..20 {
            pane.append(&ui.label(&format!("追加 {i}"))?);
        }
        scroll.scroll_to_end();
        let after = scroll.metrics();
        assert!(
            after.content_height > before.content_height,
            "中身が伸びている: {before:?} → {after:?}"
        );
        assert_eq!(after.distance_to_end(), 0.0, "{after:?}");
        Ok(())
    });
}

/// A scroll-to-end requested before being placed in the document takes effect once
/// it is placed and has a size.
#[wasm_bindgen_test]
async fn scroll_to_end_before_mounted() {
    let mut kept = None;
    with_ui(|ui| {
        let (scroll, pane) = tall_scroll(ui, 40)?;
        scroll.scroll_to_end();
        kept = Some((scroll, pane));
        Ok(())
    });
    let (scroll, _pane) = kept.expect("組み立て");
    let _mounted = Mounted::new(&scroll);
    next_frames().await;
    let m = scroll.metrics();
    assert!(m.max_y() > 0.0, "{m:?}");
    assert_eq!(m.distance_to_end(), 0.0, "載った後に末尾にいる: {m:?}");
}

/// Switching tabs keeps the scroll position of a `Scroll` in a tab, as on the other
/// platforms. The browser forgets the position of a hidden (`display: none`)
/// element.
#[wasm_bindgen_test]
async fn hidden_tab_keeps_its_scroll_position() {
    let mut kept = None;
    with_ui(|ui| {
        let (scroll, _pane) = tall_scroll(ui, 40)?;
        // タブの中身はタブいっぱいに広がるので、Scroll の大きさは入れ物の中で保つ。
        let page = ui.stack(Orientation::Vertical)?;
        page.append(&scroll);
        let tabs = ui.tabs()?;
        tabs.add_tab("一覧", &page);
        tabs.add_tab("別", &ui.label("別のタブ")?);
        kept = Some((scroll, page, tabs));
        Ok(())
    });
    let (scroll, _pane, tabs) = kept.expect("組み立て");
    let _mounted = Mounted::new(&tabs);
    next_frames().await;
    scroll.scroll_to(0.0, 120.0);
    assert_eq!(scroll.metrics().y, 120.0);

    tabs.set_selected(1);
    next_frames().await;
    tabs.set_selected(0);
    frames_until(|| scroll.metrics().y == 120.0).await;
    assert_eq!(
        scroll.metrics().y,
        120.0,
        "タブを切り替えて戻ってもスクロール位置が残ること"
    );
}

#[wasm_bindgen_test]
fn scroll_notifies_only_moves() {
    with_ui(|ui| {
        let (scroll, _pane) = tall_scroll(ui, 40)?;
        let mounted = Mounted::new(&scroll);
        let seen = Rc::new(RefCell::new(Vec::new()));
        scroll.on_scroll({
            let seen = seen.clone();
            move |m: ScrollMetrics| seen.borrow_mut().push(m.y)
        });

        // ブラウザの `scroll` イベントは非同期なので、ここでは自分で起こす。
        let root: HtmlElement = mounted.0.clone().unchecked_into();
        scroll.scroll_to(0.0, 25.0);
        dispatch(root.as_ref(), "scroll");
        dispatch(root.as_ref(), "scroll"); // 位置が同じなら届かない
        assert_eq!(*seen.borrow(), vec![25.0]);

        // 利用者の操作 (ブラウザ側での移動) でも届く。
        root.set_scroll_top(40);
        dispatch(root.as_ref(), "scroll");
        assert_eq!(*seen.borrow(), vec![25.0, 40.0]);
        Ok(())
    });
}

// ------------------------------------------------- 表示・フォーカス・ツールチップ

fn height_of(element: &Element) -> f64 {
    element.get_bounding_client_rect().height()
}

fn active_element() -> Option<Element> {
    web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.active_element())
}

#[wasm_bindgen_test]
fn hidden_widget_leaves_the_stack_layout() {
    with_ui(|ui| {
        let stack = ui.stack(Orientation::Vertical)?;
        let middle = ui.button("真ん中")?;
        // インラインの `display` を書くウィジェットでも隠れること。
        let switch = ui.toggle("スイッチ")?;
        stack.append(&ui.label("1 行目")?);
        stack.append(&middle);
        stack.append(&switch);
        stack.append(&ui.label("3 行目")?);
        let mounted = Mounted::new(&stack);
        let shown = height_of(&mounted.0);
        assert!(middle.is_visible(), "既定は表示");

        middle.set_visible(false);
        switch.set_visible(false);
        assert!(!middle.is_visible());
        assert_eq!(computed(&middle.native_element(), "display"), "none");
        assert_eq!(computed(&switch.native_element(), "display"), "none");
        let hidden = height_of(&mounted.0);
        assert!(
            hidden + 10.0 < shown,
            "隠すと場所を空けない: {shown} -> {hidden}"
        );

        middle.set_visible(true);
        switch.set_visible(true);
        assert!(middle.is_visible());
        assert_ne!(computed(&switch.native_element(), "display"), "none");
        assert_eq!(height_of(&mounted.0), shown, "戻すと元の高さ");
        Ok(())
    });
}

#[wasm_bindgen_test]
fn request_focus_reaches_the_editor() {
    with_ui(|ui| {
        let root = ui.stack(Orientation::Vertical)?;
        let label = ui.label("見出し")?;
        let input = ui.text_input("")?;
        let area = ui.text_area("")?;
        let inner = ui.stack(Orientation::Vertical)?;
        let nested = ui.text_input("")?;
        inner.append(&ui.label("中")?);
        inner.append(&nested);
        root.append(&label);
        root.append(&input);
        root.append(&area);
        root.append(&inner);

        assert!(!input.request_focus(), "文書に載る前は移せない");
        let _mounted = Mounted::new(&root);

        assert!(!label.request_focus(), "ラベルは受け取らない");

        assert!(input.request_focus());
        let active = active_element().expect("activeElement");
        assert!(
            input.native_element().contains(Some(&active)),
            "入力欄が受け取る"
        );

        assert!(area.request_focus());
        let active = active_element().expect("activeElement");
        assert_eq!(active.tag_name(), "TEXTAREA");

        assert!(inner.request_focus(), "コンテナは中の最初の入力欄へ");
        let active = active_element().expect("activeElement");
        assert!(nested.native_element().contains(Some(&active)));

        // 隠した直後 (スタイルの計算を挟まない) でも移せないこと。
        input.set_visible(false);
        assert!(!input.request_focus(), "隠れていると移せない");
        Ok(())
    });
}

#[wasm_bindgen_test]
fn move_focus_follows_the_tab_order() {
    with_ui(|ui| {
        let window = ui.window("フォーカスの移動", 320.0, 320.0)?;
        let root = ui.stack(Orientation::Vertical)?;
        let first = ui.text_input("")?;
        let choice = ui.radio_group()?;
        choice.set_items(&["a", "b", "c"]);
        let off = ui.text_input("")?;
        off.set_enabled(false);
        let last = ui.text_input("")?;
        root.append(&ui.label("見出し")?);
        root.append(&first);
        root.append(&choice);
        root.append(&off);
        root.append(&last);
        window.set_child(&root);
        window.show();

        let focused = |widget: &dyn Widget| {
            active_element().is_some_and(|active| widget.native_element().contains(Some(&active)))
        };
        // どれも選ばれていないグループも、止まるのは 1 回だけ。
        assert_eq!(choice.selected(), None);
        assert!(first.request_focus());
        assert!(window.focus_next());
        assert!(focused(&choice));
        assert!(window.focus_next());
        assert!(focused(&last));

        // 選ばれていれば、その項目に止まる。
        choice.set_selected(1);
        assert!(first.request_focus());
        assert!(window.focus_next());
        assert!(focused(&choice));
        let radio: web_sys::HtmlInputElement =
            active_element().expect("activeElement").unchecked_into();
        assert!(radio.checked(), "選ばれている項目に止まる");
        assert!(window.focus_next());
        assert!(focused(&last), "無効な欄と、同じグループの残りは飛ばす");
        assert!(window.focus_next(), "最後の次は最初");
        assert!(focused(&first));
        assert!(window.focus_previous(), "最初の前は最後");
        assert!(focused(&last));

        // 移った先の通知でアプリが戻したら、その先の欄までは行かない。
        first.on_focus_change({
            let first = first.downgrade();
            move |focused| {
                if let Some(first) = first.upgrade().filter(|_| !focused) {
                    first.request_focus();
                }
            }
        });
        assert!(first.request_focus());
        assert!(!window.focus_next(), "戻されたので移っていない");
        assert!(focused(&first));
        first.on_focus_change(|_| {});

        // ポップオーバーとシートの中では、その中を巡る。
        let popover = ui.popover()?;
        let inside = ui.stack(Orientation::Vertical)?;
        let one = ui.text_input("")?;
        let two = ui.text_input("")?;
        inside.append(&one);
        inside.append(&two);
        popover.set_child(&inside);
        popover.open(&first);
        assert!(one.request_focus());
        assert!(window.focus_next());
        assert!(focused(&two));
        assert!(window.focus_next());
        assert!(focused(&one), "ポップオーバーの中で回り込む");
        popover.close();

        let sheet = ui.sheet("シート")?;
        let content = ui.stack(Orientation::Vertical)?;
        let three = ui.text_input("")?;
        content.append(&three);
        sheet.set_child(&content);
        sheet.open();
        for _ in 0..4 {
            window.focus_next();
            assert!(!focused(&root), "シートの下へは出ない");
        }
        sheet.close();

        window.close();
        assert!(!window.focus_next(), "閉じた窓では動かない");
        Ok(())
    });
}

#[wasm_bindgen_test]
fn tooltip_becomes_the_title() {
    with_ui(|ui| {
        let button = ui.button("保存")?;
        button.set_tooltip(Some("変更を保存します"));
        assert_eq!(
            button.native_element().get_attribute("title").as_deref(),
            Some("変更を保存します")
        );
        button.set_tooltip(None);
        assert_eq!(button.native_element().get_attribute("title"), None);
        Ok(())
    });
}

// ------------------------------------------------------------- on_key_down

/// Fires a `keydown`. **The return value is whether the default action was
/// prevented.**
fn key_down(target: &EventTarget, key: &str, shift: bool, composing: bool, key_code: u32) -> bool {
    let init = KeyboardEventInit::new();
    init.set_key(key);
    init.set_bubbles(true);
    init.set_cancelable(true);
    init.set_shift_key(shift);
    init.set_is_composing(composing);
    init.set_key_code(key_code);
    let event = KeyboardEvent::new_with_keyboard_event_init_dict("keydown", &init)
        .expect("キーイベントの生成");
    !target.dispatch_event(&event).expect("イベントの配送")
}

/// Focus entering and leaving arrives only when the owning widget changes.
#[wasm_bindgen_test]
fn focus_change_follows_the_owner() {
    with_ui(|ui| {
        let root = ui.stack(Orientation::Vertical)?;
        let name = ui.text_input("")?;
        let memo = ui.text_area("")?;
        let count = ui.number_input(1.0)?;
        let other = ui.text_input("")?;
        root.append(&name);
        root.append(&memo);
        root.append(&count);
        root.append(&other);
        let _mounted = Mounted::new(&root);

        // 通知先を置く前からフォーカスがある欄も、そこから出たことは伝わる。
        assert!(name.request_focus());
        let log = Rc::new(RefCell::new(Vec::new()));
        let record = |label: &'static str| {
            let log = log.clone();
            move |focused: bool| log.borrow_mut().push(format!("{label}:{focused}"))
        };
        name.on_focus_change(record("名前"));
        memo.on_focus_change(record("メモ"));
        count.on_focus_change(record("個数"));
        assert!(log.borrow().is_empty(), "置いただけでは通知しない");

        assert!(memo.request_focus());
        assert!(count.request_focus());
        assert_eq!(
            *log.borrow(),
            ["名前:false", "メモ:true", "メモ:false", "個数:true"]
        );

        // 通知先の無い欄へ移れば、出たことだけが伝わる。
        assert!(other.request_focus());
        assert_eq!(log.borrow()[4..], ["個数:false"]);

        // 同じ欄へ移し直しても、持ち主は変わらない。
        assert!(name.request_focus());
        assert!(name.request_focus());
        assert_eq!(log.borrow()[5..], ["名前:true"]);

        // どこにもフォーカスが無くなっても、出たことが伝わる。
        name.native_element()
            .dyn_into::<HtmlElement>()
            .expect("入力欄は HTML の要素")
            .blur()
            .expect("blur");
        assert_eq!(log.borrow()[6..], ["名前:false"]);
        Ok(())
    });
}

/// Focus is moved back during validation on leaving. `focus()` synchronously fires
/// the next `focusin`, so even when the document subscription is called
/// re-entrantly, no notification is lost.
#[wasm_bindgen_test]
fn focus_change_may_move_the_focus_back() {
    with_ui(|ui| {
        let root = ui.stack(Orientation::Vertical)?;
        let mail = ui.text_input("")?;
        let other = ui.text_input("")?;
        root.append(&mail);
        root.append(&other);
        let _mounted = Mounted::new(&root);

        let log = Rc::new(RefCell::new(Vec::new()));
        let record = |label: &'static str| {
            let log = log.clone();
            move |focused: bool| log.borrow_mut().push(format!("{label}:{focused}"))
        };
        other.on_focus_change(record("ほか"));
        mail.on_focus_change({
            let mail = mail.downgrade();
            let record = record("メール");
            let returned = Cell::new(false);
            move |focused| {
                record(focused);
                // 1 度だけ欄へ戻す。
                if !focused && !returned.replace(true) {
                    if let Some(mail) = mail.upgrade() {
                        assert!(mail.request_focus());
                    }
                }
            }
        });

        assert!(mail.request_focus());
        assert!(!other.request_focus(), "通知の中で戻されたので移っていない");
        assert_eq!(
            *log.borrow(),
            [
                "メール:true",
                "メール:false",
                "ほか:true",
                "ほか:false",
                "メール:true"
            ]
        );
        let active = web_sys::window()
            .and_then(|w| w.document())
            .and_then(|d| d.active_element());
        assert_eq!(active.as_ref(), Some(&mail.native_element()));

        // 持ち主も戻っているので、次に出たときも伝わる。
        assert!(other.request_focus());
        assert_eq!(log.borrow()[5..], ["メール:false", "ほか:true"]);
        Ok(())
    });
}

/// Neither the handler nor the element of a discarded field remains in the
/// registry.
#[wasm_bindgen_test]
fn focus_change_entry_is_freed_with_the_widget() {
    with_ui(|ui| {
        let root = ui.stack(Orientation::Vertical)?;
        let kept = ui.text_input("")?;
        root.append(&kept);
        let _mounted = Mounted::new(&root);
        let before = naui_web::registered_focus_elements();

        // 通知先が捕まえている状態。解放されれば数が 1 へ戻る。
        let state = Rc::new(());
        let capture = || {
            let state = state.clone();
            move |_: bool| {
                let _ = &state;
            }
        };

        // 表示中の木へ入れてフォーカスを持たせてから外す。
        let input = ui.text_input("")?;
        root.append(&input);
        input.on_focus_change(capture());
        // 差し替えても、前の通知先は残らず、表にも 1 つしか載らない。
        input.on_focus_change(capture());
        assert!(input.request_focus());
        assert_eq!(Rc::strong_count(&state), 2);
        assert_eq!(naui_web::registered_focus_elements(), before + 1);
        assert!(kept.request_focus());
        root.remove(1);
        drop(input);
        assert_eq!(Rc::strong_count(&state), 1, "外して捨てた欄の通知先");
        assert_eq!(
            naui_web::registered_focus_elements(),
            before,
            "外して捨てた欄の要素"
        );

        // 木へ入れないまま捨てる。
        let area = ui.text_area("")?;
        area.on_focus_change(capture());
        drop(area);
        assert_eq!(Rc::strong_count(&state), 1, "木へ入れていない欄の通知先");
        assert_eq!(
            naui_web::registered_focus_elements(),
            before,
            "木へ入れていない欄の要素"
        );
        Ok(())
    });
}

/// Uses only Enter without Shift for sending, as in a chat input.
#[wasm_bindgen_test]
fn text_area_key_down_can_take_enter() {
    with_ui(|ui| {
        let area = ui.text_area("")?;
        let mounted = Mounted::new(&area);
        let seen = Rc::new(RefCell::new(Vec::new()));
        area.on_key_down({
            let seen = seen.clone();
            move |event: &KeyEvent| {
                seen.borrow_mut().push((event.key, event.modifiers.shift));
                if event.key == Key::Enter && !event.modifiers.shift {
                    EventResponse::Handled
                } else {
                    EventResponse::Continue
                }
            }
        });
        let target: &EventTarget = mounted.0.as_ref();

        assert!(
            key_down(target, "Enter", false, false, 13),
            "Enter は止める"
        );
        assert!(
            !key_down(target, "Enter", true, false, 13),
            "Shift+Enter は改行させる"
        );
        // 修飾キーを単独で押しても届かない。
        assert!(!key_down(target, "Shift", true, false, 16));
        assert!(!key_down(target, "A", true, false, 65));
        assert_eq!(
            *seen.borrow(),
            vec![
                (Key::Enter, false),
                (Key::Enter, true),
                (Key::Character('a'), true)
            ]
        );

        // 変換中のキーは IME のものなので届かない。
        assert!(!key_down(target, "Enter", false, true, 13));
        assert!(!key_down(target, "Process", false, false, 229));
        assert_eq!(seen.borrow().len(), 3, "変換中のキーは数えない");
        Ok(())
    });
}

/// Returning `Handled` also prevents naui's own Enter handling (confirming the
/// search).
#[wasm_bindgen_test]
fn handled_key_stops_the_search() {
    with_ui(|ui| {
        let search = ui.search_input()?;
        let mounted = Mounted::new(&search);
        let searched = Rc::new(Cell::new(0));
        search.on_search({
            let searched = searched.clone();
            move |_| searched.set(searched.get() + 1)
        });
        let handle = Rc::new(Cell::new(true));
        search.on_key_down({
            let handle = handle.clone();
            move |_| {
                if handle.get() {
                    EventResponse::Handled
                } else {
                    EventResponse::Continue
                }
            }
        });
        let input: &EventTarget = mounted.0.as_ref();
        key_down(input, "Enter", false, false, 13);
        assert_eq!(searched.get(), 0, "Handled なら検索しない");
        handle.set(false);
        key_down(input, "Enter", false, false, 13);
        assert_eq!(searched.get(), 1, "Continue なら検索する");
        Ok(())
    });
}

/// Single-line input and password input report confirmation on Enter. Enters that
/// confirm a conversion, and those while read-only, do not count.
#[wasm_bindgen_test]
fn text_inputs_submit_on_enter() {
    with_ui(|ui| {
        let input = ui.text_input("ねこ")?;
        let password = ui.password_input()?;
        let _input = Mounted::new(&input);
        let _password = Mounted::new(&password);
        let submitted = Rc::new(RefCell::new(Vec::new()));
        input.on_submit({
            let submitted = submitted.clone();
            move |text| submitted.borrow_mut().push(format!("入力:{text}"))
        });
        password.on_submit({
            let submitted = submitted.clone();
            move |text| submitted.borrow_mut().push(format!("伏せ字:{text}"))
        });
        password.set_text("ひみつ");

        let input_target: EventTarget = input.native_element().into();
        let password_target: EventTarget = password.native_element().into();
        key_down(&input_target, "a", false, false, 65);
        assert!(submitted.borrow().is_empty(), "Enter 以外では確定しない");
        key_down(&input_target, "Enter", false, true, 13);
        key_down(&input_target, "Process", false, false, 229);
        key_down(&input_target, "Enter", false, false, 229);
        assert!(submitted.borrow().is_empty(), "変換の確定は数えない");

        key_down(&input_target, "Enter", false, false, 13);
        key_down(&password_target, "Enter", false, false, 13);
        assert_eq!(*submitted.borrow(), vec!["入力:ねこ", "伏せ字:ひみつ"]);

        input.set_read_only(true);
        key_down(&input_target, "Enter", false, false, 13);
        assert_eq!(submitted.borrow().len(), 2, "読み取り専用なら確定しない");
        Ok(())
    });
}

/// Returning `Handled` also prevents Enter's confirmation.
#[wasm_bindgen_test]
fn handled_key_stops_the_submit() {
    with_ui(|ui| {
        let input = ui.text_input("")?;
        let _mounted = Mounted::new(&input);
        let submitted = Rc::new(Cell::new(0));
        input.on_submit({
            let submitted = submitted.clone();
            move |_| submitted.set(submitted.get() + 1)
        });
        input.on_key_down(|_| EventResponse::Handled);
        let target: EventTarget = input.native_element().into();
        key_down(&target, "Enter", false, false, 13);
        assert_eq!(submitted.get(), 0, "Handled なら確定しない");
        Ok(())
    });
}

/// Enter in number input reads what has been typed into the value first, then
/// reports it.
#[wasm_bindgen_test]
fn number_input_commits_before_submitting() {
    with_ui(|ui| {
        let number = ui.number_input(5.0)?;
        number.set_range(None, Some(100.0));
        let _mounted = Mounted::new(&number);
        let input = number.native_input();
        let log = Rc::new(RefCell::new(Vec::new()));
        number.on_change({
            let log = log.clone();
            move |value| log.borrow_mut().push(format!("変更:{value}"))
        });
        number.on_submit({
            let log = log.clone();
            move |value| log.borrow_mut().push(format!("確定:{value}"))
        });
        let target: EventTarget = input.clone().into();

        // `input` を起こさずに表示だけ変えても、Enter で値になる。
        input.set_value("999");
        key_down(&target, "Enter", false, false, 13);
        assert_eq!(*log.borrow(), vec!["変更:100", "確定:100"]);
        assert_eq!(input.value(), "100", "範囲の端へ寄せた表示に直す");

        // 読めない表示は元の値へ戻してから知らせる。
        input.set_value("");
        key_down(&target, "Enter", false, false, 13);
        assert_eq!(log.borrow()[2..], ["確定:100"]);
        assert_eq!(input.value(), "100");
        Ok(())
    });
}

/// Only keys for which the widget returned `Continue` reach the window.
#[wasm_bindgen_test]
fn window_key_down_gets_what_the_widget_left() {
    with_ui(|ui| {
        let window = ui.window("キー", 400.0, 300.0)?;
        let input = ui.text_input("")?;
        window.set_child(&input);
        window.show();
        input.on_key_down(|event: &KeyEvent| {
            if event.key == Key::Enter {
                EventResponse::Handled
            } else {
                EventResponse::Continue
            }
        });
        let seen = Rc::new(RefCell::new(Vec::new()));
        window.on_key_down({
            let seen = seen.clone();
            move |event: &KeyEvent| {
                seen.borrow_mut().push(event.key);
                EventResponse::Continue
            }
        });
        let target: EventTarget = input.native_element().into();
        key_down(&target, "x", false, false, 88);
        key_down(&target, "Enter", false, false, 13);
        key_down(&target, "Escape", false, false, 27);
        assert_eq!(*seen.borrow(), vec![Key::Character('x'), Key::Escape]);

        // どのウィンドウにも属さないところ (<body>) からのキーも受ける。
        key_down(body().as_ref(), "F5", false, false, 116);
        assert_eq!(seen.borrow().last(), Some(&Key::F(5)));
        window.close();
        Ok(())
    });
}

/// Shortcuts go from the focus outward, then to the window and the menu bar, and a
/// shortcut that fires takes the key before the control's own listeners.
#[wasm_bindgen_test]
fn shortcuts_go_from_the_focus_to_the_menu_bar() {
    with_ui(|ui| {
        let window = ui.window("ショートカット", 400.0, 300.0)?;
        let column = ui.stack(Orientation::Vertical)?;
        let group = ui.stack(Orientation::Vertical)?;
        let input = ui.text_input("")?;
        let search = ui.search_input()?;
        group.append(&input);
        column.append(&group);
        column.append(&search);
        window.set_child(&column);
        let menu_bar = ui.menu_bar()?;
        menu_bar.set_menus(&[MenuSpec::new(
            "編集",
            [MenuItem::new("印").shortcut(Shortcut::new('k'))],
        )]);
        let log = Rc::new(RefCell::new(Vec::<&str>::new()));
        menu_bar.on_activate({
            let log = log.clone();
            move |_| log.borrow_mut().push("menu")
        });
        window.set_menu_bar(&menu_bar);
        window.show();
        let note = |name: &'static str| {
            let log = log.clone();
            move || log.borrow_mut().push(name)
        };
        let take = || std::mem::take(&mut *log.borrow_mut());

        let ctrl_k = Shortcut::new('k');
        input.on_shortcut(ctrl_k, note("input"));
        group.on_shortcut(ctrl_k, note("group"));
        window.on_shortcut(ctrl_k, note("window"));
        let field: EventTarget = input.native_element().into();
        assert!(
            press_shortcut(&field, "k", true, false, false),
            "ブラウザの既定のショートカットは起こさない"
        );
        assert_eq!(take(), ["input"]);
        input.remove_shortcut(ctrl_k);
        press_shortcut(&field, "K", true, false, false);
        assert_eq!(take(), ["group"]);
        group.remove_shortcut(ctrl_k);
        window.on_key_down({
            let log = log.clone();
            move |_| {
                log.borrow_mut().push("window key_down");
                EventResponse::Continue
            }
        });
        press_shortcut(&field, "k", true, false, false);
        assert_eq!(take(), ["window key_down", "window"], "メニューバーより先");
        window.remove_shortcut(ctrl_k);
        press_shortcut(&field, "k", true, false, false);
        assert_eq!(take(), ["window key_down", "menu"]);
        window.on_key_down(|_| EventResponse::Continue);

        // 窓のショートカットは、検索欄が自分で拾う Enter より先に受け取る。
        let searched = Rc::new(Cell::new(0));
        search.on_search({
            let searched = searched.clone();
            move |_| searched.set(searched.get() + 1)
        });
        let enter = Shortcut::from_key(Key::Enter);
        window.on_shortcut(enter, note("enter"));
        let search_field: EventTarget = search.native_element().into();
        key_down(&search_field, "Enter", false, false, 13);
        assert_eq!(take(), ["enter"]);
        assert_eq!(searched.get(), 0, "ショートカットがキーを取る");
        window.remove_shortcut(enter);
        key_down(&search_field, "Enter", false, false, 13);
        assert_eq!(searched.get(), 1, "外せば検索欄へ届く");

        // どの窓にも属さないところ (<body>) からのキーも窓のショートカットへ届く。
        window.on_shortcut(Shortcut::function(6), note("F6"));
        key_down(body().as_ref(), "F6", false, false, 117);
        assert_eq!(take(), ["F6"]);
        // 変換中のキーは届かない。
        key_down(body().as_ref(), "F6", false, true, 229);
        assert!(take().is_empty());

        // send_key も同じ順に届け、メニューバーまで行く。
        let primary = Modifiers {
            control: true,
            ..Modifiers::default()
        };
        assert_eq!(
            window.send_key(&KeyEvent::new(Key::Character('k'), primary)),
            EventResponse::Handled
        );
        assert_eq!(take(), ["menu"]);
        window.clear_menu_bar();
        window.close();
        Ok(())
    });
}

/// Keys pressed in a sheet reach the widgets in it but not the window.
#[wasm_bindgen_test]
fn keys_in_a_sheet_do_not_reach_the_window() {
    with_ui(|ui| {
        let window = ui.window("シート", 400.0, 300.0)?;
        window.show();
        let log = Rc::new(RefCell::new(Vec::<&str>::new()));
        let note = |name: &'static str| {
            let log = log.clone();
            move || log.borrow_mut().push(name)
        };
        let f2 = Shortcut::function(2);
        window.on_shortcut(f2, note("window"));
        window.on_shortcut(Shortcut::function(3), note("window F3"));
        let sheet = ui.sheet("確認")?;
        let field = ui.text_input("")?;
        field.on_shortcut(f2, note("field"));
        sheet.set_child(&field);
        sheet.open();
        assert!(field.native_element().is_connected());
        let target: EventTarget = field.native_element().into();
        key_down(&target, "F2", false, false, 113);
        key_down(&target, "F3", false, false, 114);
        assert_eq!(*log.borrow(), ["field"]);
        sheet.close();
        window.close();
        Ok(())
    });
}

// --------------------------------------------- 打ち込みとダイアログへの応答

/// Records every string a text notification passes.
fn text_recorder() -> (Rc<RefCell<Vec<String>>>, impl FnMut(&str) + 'static) {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = {
        let seen = seen.clone();
        move |text: &str| seen.borrow_mut().push(text.to_string())
    };
    (seen, sink)
}

/// Records every value a notification passes.
fn value_recorder<T: 'static>() -> (Rc<RefCell<Vec<T>>>, impl FnMut(T) + 'static) {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = {
        let seen = seen.clone();
        move |value: T| seen.borrow_mut().push(value)
    };
    (seen, sink)
}

/// `enter_text` replaces the text and notifies once, as typing does (`input`), and
/// `submit` / `search` confirm as Enter does. Neither does anything while disabled
/// or read-only, and both work before the field is placed in the page.
#[wasm_bindgen_test]
fn typing_notifies_like_the_user() {
    with_ui(|ui| {
        let field = ui.text_input("前の文字")?;
        let (changes, sink) = text_recorder();
        field.on_change(sink);
        let (submits, sink) = text_recorder();
        field.on_submit(sink);
        let (keys, mut sink) = text_recorder();
        field.on_key_down(move |key| {
            sink(&format!("{:?}", key.key));
            EventResponse::Continue
        });
        field.enter_text("Ada");
        assert_eq!(field.text(), "Ada");
        assert_eq!(
            *changes.borrow(),
            ["Ada"],
            "1 度だけ新しい中身で通知すること"
        );
        field.submit();
        assert_eq!(*submits.borrow(), ["Ada"]);
        assert!(keys.borrow().is_empty(), "キーの通知は出さない");
        field.set_read_only(true);
        field.enter_text("Grace");
        field.submit();
        assert_eq!(field.text(), "Ada", "読み取り専用の欄には打てない");
        assert_eq!(submits.borrow().len(), 1, "読み取り専用の欄は確定しない");
        field.set_read_only(false);
        field.set_enabled(false);
        field.enter_text("Grace");
        field.submit();
        assert_eq!(field.text(), "Ada", "無効な欄には打てない");
        assert_eq!(changes.borrow().len(), 1);
        assert_eq!(submits.borrow().len(), 1);

        let password = ui.password_input()?;
        let (changes, sink) = text_recorder();
        password.on_change(sink);
        let (submits, sink) = text_recorder();
        password.on_submit(sink);
        password.enter_text("secret");
        password.submit();
        assert_eq!(password.text(), "secret");
        assert_eq!(*changes.borrow(), ["secret"]);
        assert_eq!(*submits.borrow(), ["secret"]);

        let search = ui.search_input()?;
        let (changes, sink) = text_recorder();
        search.on_change(sink);
        let (searches, sink) = text_recorder();
        search.on_search(sink);
        search.enter_text("naui");
        search.search();
        assert_eq!(*changes.borrow(), ["naui"]);
        assert_eq!(*searches.borrow(), ["naui"]);
        search.set_enabled(false);
        search.enter_text("other");
        search.search();
        assert_eq!(search.text(), "naui");
        assert_eq!(searches.borrow().len(), 1, "無効な検索欄は確定しない");

        let area = ui.text_area("1 行目")?;
        let (changes, sink) = text_recorder();
        area.on_change(sink);
        area.enter_text("一\n二");
        assert_eq!(area.text(), "一\n二");
        assert_eq!(*changes.borrow(), ["一\n二"]);
        area.set_read_only(true);
        area.enter_text("三");
        assert_eq!(area.text(), "一\n二", "読み取り専用の欄には打てない");
        area.set_read_only(false);
        area.set_enabled(false);
        area.enter_text("三");
        assert_eq!(area.text(), "一\n二", "無効な欄には打てない");
        assert_eq!(changes.borrow().len(), 1);

        let number = ui.number_input(1.0)?;
        number.set_range(Some(0.0), Some(10.0));
        let (values, sink) = value_recorder::<f64>();
        number.on_change(sink);
        let (submits, sink) = value_recorder::<f64>();
        number.on_submit(sink);
        number.enter_text("4");
        assert_eq!(number.value(), 4.0, "読める数はすぐ値になる");
        assert_eq!(*values.borrow(), [4.0]);
        number.submit();
        assert_eq!(*submits.borrow(), [4.0]);
        number.enter_text("-");
        assert_eq!(values.borrow().len(), 1, "読めない文字は確定まで待つ");
        number.submit();
        assert_eq!(number.value(), 4.0, "確定で読めない文字は元へ戻る");
        assert_eq!(*submits.borrow(), [4.0, 4.0]);
        number.set_enabled(false);
        number.enter_text("7");
        number.submit();
        assert_eq!(number.value(), 4.0, "無効な欄には打てない");
        assert_eq!(submits.borrow().len(), 2);

        let combo = ui.editable_combo_box()?;
        combo.set_items(&["Apple", "Banana"]);
        let (changes, sink) = text_recorder();
        combo.on_change(sink);
        combo.enter_text("Ap");
        assert_eq!(combo.text(), "Ap", "候補で補わない");
        assert_eq!(*changes.borrow(), ["Ap"]);
        combo.enter_text("Banana");
        assert_eq!(combo.selected(), Some(1), "候補と同じ文字なら選ばれる");
        combo.set_enabled(false);
        combo.enter_text("Cherry");
        assert_eq!(combo.text(), "Banana", "無効な欄には打てない");
        assert_eq!(*changes.borrow(), ["Ap", "Banana"]);
        Ok(())
    });
}

/// `respond` clicks the dialog's or sheet's button for the role. Given before it
/// opens, it is kept and given a moment after it opens.
#[wasm_bindgen_test]
async fn respond_answers_like_the_user() {
    let mut kept = None;
    with_ui(|ui| {
        let dialog = ui.dialog("消しますか")?;
        dialog.set_buttons(
            DialogButtons::new()
                .primary("消す")
                .secondary("あとで")
                .cancel("やめる"),
        );
        let sheet = ui.sheet("新しいフォルダ")?;
        sheet.set_child(&ui.text_input("")?);
        sheet.set_buttons(DialogButtons::new().primary("作成").cancel("キャンセル"));
        let opener = ui.button("消す…")?;
        opener.on_click({
            let dialog = dialog.clone();
            move || dialog.open()
        });
        kept = Some((dialog, sheet, opener));
        Ok(())
    });
    let (dialog, sheet, opener) = kept.expect("組み立て");
    let (responses, sink) = value_recorder::<DialogResponse>();
    dialog.on_response(sink);
    for response in [
        DialogResponse::Primary,
        DialogResponse::Secondary,
        DialogResponse::Cancel,
    ] {
        dialog.respond(response);
        opener.click();
        assert!(dialog.is_open(), "{response:?}: 開いてから答える");
        wait_millis(50).await;
        assert!(!dialog.is_open(), "{response:?}: 答えて閉じること");
    }
    assert_eq!(
        *responses.borrow(),
        [
            DialogResponse::Primary,
            DialogResponse::Secondary,
            DialogResponse::Cancel
        ]
    );
    // 開いている間に答えれば、その場で閉じる。
    dialog.open();
    dialog.respond(DialogResponse::Primary);
    assert!(!dialog.is_open());
    assert_eq!(responses.borrow().len(), 4);

    let (responses, sink) = value_recorder::<DialogResponse>();
    sheet.on_response(sink);
    sheet.respond(DialogResponse::Primary);
    sheet.open();
    wait_millis(50).await;
    assert_eq!(*responses.borrow(), [DialogResponse::Primary]);

    // 無効なボタンは押せず、開いたまま。ないボタンも同じ。
    sheet.set_button_enabled(DialogResponse::Primary, false);
    sheet.open();
    sheet.respond(DialogResponse::Primary);
    sheet.respond(DialogResponse::Secondary);
    assert!(sheet.is_open(), "無効なボタンとないボタンは押せない");
    sheet.respond(DialogResponse::Cancel);
    assert!(!sheet.is_open());
    assert_eq!(
        *responses.borrow(),
        [DialogResponse::Primary, DialogResponse::Cancel]
    );
}

// ------------------------------------------------- アプリ向けの基本機能

/// Waits `millis` (the browser's `setTimeout`).
async fn wait_millis(millis: i32) {
    let promise = js_sys::Promise::new(&mut |resolve, _reject| {
        web_sys::window()
            .expect("window")
            .set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, millis)
            .expect("setTimeout");
    });
    wasm_bindgen_futures::JsFuture::from(promise)
        .await
        .expect("待ち");
}

#[wasm_bindgen_test]
async fn timers_fire_after_the_delay() {
    use std::time::Duration;
    let mut kept = None;
    with_ui(|ui| {
        kept = Some(ui.tasks());
        Ok(())
    });
    let tasks = kept.expect("tasks");
    let once = Rc::new(Cell::new(0));
    tasks.after(Duration::from_millis(20), {
        let once = once.clone();
        move || once.set(once.get() + 1)
    });
    let ticks = Rc::new(Cell::new(0));
    let timer = tasks.every(Duration::from_millis(10), {
        let ticks = ticks.clone();
        move || ticks.set(ticks.get() + 1)
    });
    let cancelled = Rc::new(Cell::new(false));
    tasks
        .after(Duration::from_millis(10), {
            let cancelled = cancelled.clone();
            move || cancelled.set(true)
        })
        .cancel();
    assert_eq!(once.get(), 0, "その場では呼ばない");
    wait_millis(120).await;
    assert_eq!(once.get(), 1);
    assert!(ticks.get() >= 3, "繰り返し呼ばれる: {}", ticks.get());
    timer.cancel();
    let stopped_at = ticks.get();
    wait_millis(50).await;
    assert_eq!(ticks.get(), stopped_at, "止めた後は呼ばれない");
    assert!(!cancelled.get());
}

#[wasm_bindgen_test]
fn progress_bar_switches_to_indeterminate() {
    with_ui(|ui| {
        let progress = ui.progress_bar()?;
        let _mounted = Mounted::new(&progress);
        progress.set_value(0.4);
        progress.set_indeterminate(true);
        let element = progress.native_element();
        assert!(element.matches(":indeterminate").expect("matches"));
        progress.set_value(0.7);
        progress.set_indeterminate(false);
        assert!(!element.matches(":indeterminate").expect("matches"));
        assert_eq!(progress.value(), 0.7, "不確定の間に置いた値が出る");
        Ok(())
    });
}

#[wasm_bindgen_test]
fn spinner_is_an_indeterminate_progress() {
    with_ui(|ui| {
        let spinner = ui.spinner()?;
        let _mounted = Mounted::new(&spinner);
        assert!(spinner.is_spinning(), "作った時点で回っている");
        let element = spinner.native_element();
        assert_eq!(element.tag_name(), "PROGRESS");
        assert!(element.matches(":indeterminate").expect("matches"));
        let width = element.get_bounding_client_rect().width();
        assert!(width > 0.0);

        spinner.set_spinning(false);
        assert!(!spinner.is_spinning());
        assert_eq!(
            computed(&element, "visibility"),
            "hidden",
            "止めたら描かない"
        );
        assert_eq!(
            element.get_bounding_client_rect().width(),
            width,
            "場所は残る"
        );
        spinner.set_spinning(true);
        assert_eq!(computed(&element, "visibility"), "visible");
        Ok(())
    });
}

#[wasm_bindgen_test]
fn label_is_not_selectable_until_asked() {
    with_ui(|ui| {
        let label = ui.label("コピーできる文字")?;
        let mounted = Mounted::new(&label);
        assert!(!label.is_selectable(), "他の環境と同じく既定は選べない");
        let user_select = |element: &Element| {
            let value = computed(element, "user-select");
            if value.is_empty() {
                computed(element, "-webkit-user-select")
            } else {
                value
            }
        };
        assert_eq!(user_select(&mounted.0), "none");
        label.set_selectable(true);
        assert!(label.is_selectable());
        assert_ne!(user_select(&mounted.0), "none");
        Ok(())
    });
}

/// Permission prompts can leave a real read pending indefinitely. Use a resolved
/// promise to check callback timing without reading the user's clipboard.
#[wasm_bindgen_test]
async fn clipboard_read_calls_back_later() {
    clipboard_read_with_response(
        "return Promise.resolve('naui のテスト')",
        Some("naui のテスト"),
    )
    .await;
}

#[wasm_bindgen_test]
async fn clipboard_read_reports_a_refusal() {
    clipboard_read_with_response(
        "return Promise.reject(new DOMException('断りました', 'NotAllowedError'))",
        None,
    )
    .await;
}

#[wasm_bindgen_test]
async fn clipboard_read_empty_text_is_none() {
    clipboard_read_with_response("return Promise.resolve('')", None).await;
}

async fn clipboard_read_with_response(body: &str, expected: Option<&str>) {
    let mut kept = None;
    with_ui(|ui| {
        kept = Some(ui.clipboard());
        Ok(())
    });
    let clipboard = kept.expect("clipboard");
    let native: wasm_bindgen::JsValue = web_sys::window()
        .expect("window")
        .navigator()
        .clipboard()
        .into();
    let response = js_sys::Function::new_no_args(body);
    js_sys::Reflect::set(&native, &"readText".into(), &response).expect("差し替え");
    let seen = Rc::new(RefCell::new(None));
    clipboard.read_text({
        let seen = seen.clone();
        move |text| *seen.borrow_mut() = Some(text)
    });
    assert!(seen.borrow().is_none(), "その場では呼ばない");
    for _ in 0..50 {
        if seen.borrow().is_some() {
            break;
        }
        wait_millis(20).await;
    }
    js_sys::Reflect::delete_property(native.unchecked_ref::<js_sys::Object>(), &"readText".into())
        .expect("元に戻す");
    let text = seen.borrow_mut().take().expect("コールバックが呼ばれる");
    assert_eq!(text.as_deref(), expected);
}

/// When writing is refused, `Err` arrives. So as not to wipe the user's clipboard
/// when run locally, `writeText` is replaced with a fake that refuses.
#[wasm_bindgen_test]
async fn clipboard_write_reports_a_refusal() {
    let mut kept = None;
    with_ui(|ui| {
        kept = Some(ui.clipboard());
        Ok(())
    });
    let clipboard = kept.expect("clipboard");
    let native: wasm_bindgen::JsValue = web_sys::window()
        .expect("window")
        .navigator()
        .clipboard()
        .into();
    let refuse = js_sys::Function::new_no_args(
        "return Promise.reject(new DOMException('断りました', 'NotAllowedError'))",
    );
    js_sys::Reflect::set(&native, &"writeText".into(), &refuse).expect("差し替え");

    let written = Rc::new(RefCell::new(None));
    clipboard.set_text("naui のテスト ✂", {
        let written = written.clone();
        move |result| *written.borrow_mut() = Some(result)
    });
    assert!(written.borrow().is_none(), "その場では呼ばない");
    for _ in 0..50 {
        if written.borrow().is_some() {
            break;
        }
        wait_millis(20).await;
    }
    js_sys::Reflect::delete_property(
        native.unchecked_ref::<js_sys::Object>(),
        &"writeText".into(),
    )
    .expect("元に戻す");
    let result = written.borrow_mut().take().expect("コールバックが呼ばれる");
    let error = result.expect_err("断られたら Err");
    assert!(error.to_string().contains("断りました"), "{error}");
}

/// Replaces `navigator.clipboard[name]` with `fake` while `body` runs, so as not to
/// touch the user's clipboard (and not to wait for a permission prompt).
async fn with_fake_clipboard<F: std::future::Future<Output = ()>>(
    name: &str,
    fake: &JsValue,
    body: impl FnOnce(naui_web::Clipboard) -> F,
) {
    let mut kept = None;
    with_ui(|ui| {
        kept = Some(ui.clipboard());
        Ok(())
    });
    let native: JsValue = web_sys::window()
        .expect("window")
        .navigator()
        .clipboard()
        .into();
    js_sys::Reflect::set(&native, &name.into(), fake).expect("差し替え");
    body(kept.expect("clipboard")).await;
    js_sys::Reflect::delete_property(native.unchecked_ref::<js_sys::Object>(), &name.into())
        .expect("元に戻す");
}

/// Waits up to a second for the slot to be filled, then takes what is in it.
async fn take_when_filled<T>(slot: &Rc<RefCell<Option<T>>>) -> T {
    for _ in 0..50 {
        if slot.borrow().is_some() {
            break;
        }
        wait_millis(20).await;
    }
    let value = slot.borrow_mut().take();
    value.expect("コールバックが呼ばれる")
}

/// The bytes of the `image/png` in the item handed to the fake `write`.
async fn written_png(items: &JsValue) -> Vec<u8> {
    let item = js_sys::Array::from(items).get(0);
    let types: js_sys::Array = js_sys::Reflect::get(&item, &"types".into())
        .expect("types")
        .into();
    assert_eq!(
        types.to_vec(),
        [JsValue::from("image/png")],
        "PNG だけを置く"
    );
    let get_type: js_sys::Function = js_sys::Reflect::get(&item, &"getType".into())
        .expect("getType")
        .into();
    let promise: js_sys::Promise = get_type
        .call1(&item, &"image/png".into())
        .expect("getType を呼べる")
        .into();
    let blob = wasm_bindgen_futures::JsFuture::from(promise)
        .await
        .expect("PNG の Blob");
    assert_eq!(
        js_sys::Reflect::get(&blob, &"type".into()).expect("type"),
        JsValue::from("image/png")
    );
    let array_buffer: js_sys::Function = js_sys::Reflect::get(&blob, &"arrayBuffer".into())
        .expect("arrayBuffer")
        .into();
    let buffer = wasm_bindgen_futures::JsFuture::from(js_sys::Promise::from(
        array_buffer.call0(&blob).expect("arrayBuffer を呼べる"),
    ))
    .await
    .expect("中身");
    js_sys::Uint8Array::new(&buffer).to_vec()
}

/// A fake `write` that keeps what it was given and resolves.
fn keeping_write(kept: &Rc<RefCell<Option<JsValue>>>) -> JsValue {
    let kept = kept.clone();
    wasm_bindgen::closure::Closure::<dyn FnMut(JsValue) -> js_sys::Promise>::new(
        move |items: JsValue| {
            *kept.borrow_mut() = Some(items);
            js_sys::Promise::resolve(&JsValue::UNDEFINED)
        },
    )
    .into_js_value()
}

#[wasm_bindgen_test]
async fn clipboard_writes_pixels_as_png() {
    let kept = Rc::new(RefCell::new(None));
    with_fake_clipboard("write", &keeping_write(&kept), |clipboard| async move {
        let rgba = [255, 0, 0, 255, 0, 0, 255, 128];
        let image = Bitmap::from_pixels(2, 1, &rgba).expect("画素");
        let written = Rc::new(RefCell::new(None));
        clipboard.set_image(&image, {
            let written = written.clone();
            move |result| *written.borrow_mut() = Some(result)
        });
        assert!(written.borrow().is_none(), "その場では呼ばない");
        take_when_filled(&written).await.expect("書き込めた");
        let items = kept.borrow_mut().take().expect("write が呼ばれた");
        let png = written_png(&items).await;
        assert_eq!(png, naui_core::media::encode_png(2, 1, &rgba).expect("PNG"));
    })
    .await;
}

/// A 1 x 1 GIF of one red pixel.
const RED_GIF: &[u8] = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\xff\x00\x00\x00\x00\x00,\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02D\x01\x00;";

#[wasm_bindgen_test]
async fn clipboard_writes_a_gif_as_png() {
    let kept = Rc::new(RefCell::new(None));
    with_fake_clipboard("write", &keeping_write(&kept), |clipboard| async move {
        let image = Bitmap::from_bytes(RED_GIF).expect("GIF");
        let written = Rc::new(RefCell::new(None));
        clipboard.set_image(&image, {
            let written = written.clone();
            move |result| *written.borrow_mut() = Some(result)
        });
        take_when_filled(&written).await.expect("書き込めた");
        let items = kept.borrow_mut().take().expect("write が呼ばれた");
        let png = written_png(&items).await;
        let info = naui_core::media::raster_info(&png).expect("読める");
        assert_eq!(
            (info.mime, info.width, info.height),
            ("image/png", 1, 1),
            "ブラウザが PNG に直す"
        );
    })
    .await;
}

#[wasm_bindgen_test]
async fn clipboard_image_write_reports_a_refusal() {
    let refuse = js_sys::Function::new_no_args(
        "return Promise.reject(new DOMException('断りました', 'NotAllowedError'))",
    );
    with_fake_clipboard("write", &refuse, |clipboard| async move {
        let image = Bitmap::from_pixels(1, 1, &[0, 0, 0, 255]).expect("画素");
        let written = Rc::new(RefCell::new(None));
        clipboard.set_image(&image, {
            let written = written.clone();
            move |result| *written.borrow_mut() = Some(result)
        });
        let error = take_when_filled(&written)
            .await
            .expect_err("断られたら Err");
        assert!(error.to_string().contains("断りました"), "{error}");
    })
    .await;
}

/// A fake `read` resolving to one item with `types`, whose `getType` gives a `Blob`
/// of `bytes`.
fn fake_read(types: &[&str], bytes: &[u8]) -> JsValue {
    let parts = js_sys::Array::of1(&js_sys::Uint8Array::from(bytes));
    let options = web_sys::BlobPropertyBag::new();
    options.set_type("image/png");
    let blob =
        web_sys::Blob::new_with_u8_array_sequence_and_options(&parts, &options).expect("Blob");
    let item = js_sys::Object::new();
    let kinds: js_sys::Array = types.iter().map(|kind| JsValue::from(*kind)).collect();
    js_sys::Reflect::set(&item, &"types".into(), &kinds).expect("types");
    let get_type = wasm_bindgen::closure::Closure::<dyn FnMut(JsValue) -> js_sys::Promise>::new(
        move |_kind: JsValue| js_sys::Promise::resolve(blob.unchecked_ref::<JsValue>()),
    )
    .into_js_value();
    js_sys::Reflect::set(&item, &"getType".into(), &get_type).expect("getType");
    let items = js_sys::Array::of1(&item);
    wasm_bindgen::closure::Closure::<dyn FnMut() -> js_sys::Promise>::new(move || {
        js_sys::Promise::resolve(items.unchecked_ref::<JsValue>())
    })
    .into_js_value()
}

async fn read_image_with(fake: &JsValue) -> Option<Bitmap> {
    let mut image = None;
    with_fake_clipboard("read", fake, |clipboard| {
        let read = Rc::new(RefCell::new(None));
        clipboard.read_image({
            let read = read.clone();
            move |image| *read.borrow_mut() = Some(image)
        });
        assert!(read.borrow().is_none(), "その場では呼ばない");
        let image = &mut image;
        async move {
            *image = take_when_filled(&read).await;
        }
    })
    .await;
    image
}

#[wasm_bindgen_test]
async fn clipboard_reads_a_png_image() {
    let png = naui_core::media::encode_png(3, 2, &[7; 3 * 2 * 4]).expect("PNG");
    let fake = fake_read(&["text/plain", "image/png"], &png);
    let image = read_image_with(&fake).await.expect("PNG を読める");
    assert_eq!(image.size(), (3, 2));
    assert!(matches!(image.data(), naui_core::BitmapData::Encoded(bytes) if bytes == png));
}

#[wasm_bindgen_test]
async fn clipboard_without_a_png_reads_none() {
    let fake = fake_read(&["text/plain"], b"text");
    assert!(read_image_with(&fake).await.is_none());
}

#[wasm_bindgen_test]
async fn clipboard_image_read_reports_a_refusal_as_none() {
    let refuse = js_sys::Function::new_no_args(
        "return Promise.reject(new DOMException('断りました', 'NotAllowedError'))",
    );
    assert!(read_image_with(&refuse).await.is_none());
}

#[wasm_bindgen_test]
async fn window_reports_its_size() {
    let mut kept = None;
    with_ui(|ui| {
        let window = ui.window("大きさ", 400.0, 300.0)?;
        window.set_child(&ui.label("中身")?);
        window.show();
        kept = Some(window);
        Ok(())
    });
    let window = kept.expect("window");
    let seen = Rc::new(RefCell::new(Vec::new()));
    window.on_resize({
        let seen = seen.clone();
        move |size| seen.borrow_mut().push(size)
    });
    next_frames().await;
    let (width, height) = window.size();
    assert!(width > 0.0 && height > 0.0, "{width} x {height}");
    assert_eq!(
        seen.borrow().last(),
        Some(&(width, height)),
        "載った直後にも届く"
    );
    // Web では閉じる確認は呼ばれないが、受け付けはする。
    window.on_close_request(|| naui_core::CloseResponse::KeepOpen);
    window.close();
}

/// Web windows have no position, and the only state is fullscreen.
///
/// Ordinary browsers allow fullscreen only inside a user action, so
/// `set_state(Fullscreen)` from a test is refused and the state does not change.
/// Some automated browsers allow it (Playwright's WebKit), in which case the round
/// trip and notification are checked. Neither case throws.
///
/// Playwright's WebKit allows it **only the first time per page** and refuses from
/// the second on. So entering fullscreen is done once in this test, and the cleanup
/// when another state is requested while entering is checked in that same once.
#[wasm_bindgen_test]
async fn window_state_is_only_fullscreen() {
    let mut kept = None;
    with_ui(|ui| {
        let window = ui.window("状態", 400.0, 300.0)?;
        window.set_child(&ui.label("中身")?);
        window.show();
        kept = Some(window);
        Ok(())
    });
    let window = kept.expect("window");
    let document = web_sys::window()
        .and_then(|w| w.document())
        .expect("document");
    let seen = Rc::new(RefCell::new(Vec::new()));
    window.on_state_change({
        let seen = seen.clone();
        let document = document.clone();
        move |state| {
            let page = document.document_element();
            let page_is_fullscreen = page.is_some() && document.fullscreen_element() == page;
            seen.borrow_mut().push((state, page_is_fullscreen));
        }
    });

    assert_eq!(window.position(), None);
    window.set_position(120.0, 140.0);
    assert_eq!(window.position(), None, "動かしても取れないまま");

    // 全画面でなければ、最大化と最小化は何もしない。
    assert_eq!(window.state(), WindowState::Normal);
    window.set_state(WindowState::Maximized);
    window.set_state(WindowState::Minimized);
    next_frames().await;
    assert_eq!(window.state(), WindowState::Normal);
    assert!(document.fullscreen_element().is_none());

    // 入る途中に最大化を頼む。`fullscreenElement` は入り終わるまで空なので、
    // その場では判断できない。入り終わってから、最後の頼みどおり全画面を出る
    // (Web の最大化は全画面を出るだけ)。
    window.set_state(WindowState::Fullscreen);
    assert!(
        document.fullscreen_element().is_none(),
        "全画面に入るのは非同期"
    );
    window.set_state(WindowState::Maximized);
    for _ in 0..10 {
        next_frames().await;
    }
    frames_until(|| seen.borrow().len() >= 2).await;
    if seen.borrow().is_empty() {
        // 断られた。状態は変わらず、知らせもしない。
        assert!(document.fullscreen_element().is_none());
        assert_eq!(window.state(), WindowState::Normal);
    } else {
        // 許された。いったん全画面に入り (ページ全体)、続けて出る。
        assert_eq!(
            seen.borrow().as_slice(),
            [
                (WindowState::Fullscreen, true),
                (WindowState::Normal, false)
            ],
            "(状態, ページ全体が全画面か)"
        );
        assert!(
            document.fullscreen_element().is_none(),
            "最後の頼みどおり全画面を出ている"
        );
        assert_eq!(window.state(), WindowState::Normal);
    }

    // 全画面の出入り (`fullscreenchange`) で状態を読み直すが、変わって
    // いなければ知らせない。
    let before = seen.borrow().len();
    let event = web_sys::Event::new("fullscreenchange").expect("イベント");
    document.dispatch_event(&event).expect("dispatchEvent");
    assert_eq!(seen.borrow().len(), before, "{:?}", seen.borrow());

    // 大きさを変えられるかどうかは、効かないが値は往復する。
    assert!(window.is_resizable());
    window.set_resizable(false);
    assert!(!window.is_resizable());
    window.close();
}

/// `placement` keeps the requested size rather than the measured one, and never a
/// position. Fullscreen is left out: Playwright's WebKit allows it only once per
/// page, and `window_state_is_only_fullscreen` uses that once.
#[wasm_bindgen_test]
async fn window_placement_keeps_the_requested_size() {
    let mut kept = None;
    with_ui(|ui| {
        let window = ui.window("保存する枠", 100_000.0, 300.0)?;
        window.set_child(&ui.label("中身")?);
        window.show();
        kept = Some(window);
        Ok(())
    });
    let window = kept.expect("window");
    next_frames().await;
    assert!(window.size().0 < 100_000.0, "ブラウザの幅に収まる");
    assert_eq!(
        window.placement(),
        WindowPlacement {
            size: (100_000.0, 300.0),
            position: None,
            state: WindowState::Normal,
        }
    );
    let saved =
        WindowPlacement::parse("size=640x480 position=150,170 state=normal").expect("読める");
    window.set_placement(&saved);
    next_frames().await;
    assert_eq!(
        window.placement(),
        WindowPlacement {
            position: None,
            ..saved
        }
    );
    assert_eq!(window.position(), None);
    window.close();
}

/// Advances frames until the condition is met (giving up after 30 rounds of two
/// frames).
async fn frames_until(mut ready: impl FnMut() -> bool) {
    for _ in 0..30 {
        if ready() {
            return;
        }
        next_frames().await;
    }
}

/// The content size excludes the menu bar and toolbar rows, as on the other
/// platforms. The window's height follows the browser's visible area (the browser
/// window plays the part of the window the user resizes), and the width given to
/// `ui.window` and `set_size` is its maximum. The rows are added to the minimum
/// height given to `set_min_size`.
#[wasm_bindgen_test]
async fn window_size_excludes_the_menu_bar() {
    let mut kept = None;
    with_ui(|ui| {
        let window = ui.window("大きさ", 400.0, 300.0)?;
        window.set_child(&ui.label("中身")?);
        let menu_bar = ui.menu_bar()?;
        menu_bar.set_menus(&[MenuSpec::new("ファイル", ["新規"])]);
        window.set_menu_bar(&menu_bar);
        window.show();
        kept = Some((window, menu_bar));
        Ok(())
    });
    let (window, menu_bar) = kept.expect("window");
    next_frames().await;
    let bar = menu_bar.native_element().unchecked_into::<HtmlElement>();
    let bar_height = f64::from(bar.offset_height());
    assert!(bar_height > 0.0, "メニューバーの行に高さが付く");
    let element = window.native_element();
    let (width, height) = window.size();
    assert_eq!(
        height,
        f64::from(element.client_height()) - bar_height,
        "size はメニューバーの行を除く"
    );
    let viewport = web_sys::window()
        .and_then(|window| window.inner_height().ok())
        .and_then(|height| height.as_f64())
        .expect("表示領域の高さ");
    assert_eq!(
        f64::from(element.client_height()),
        viewport - page_inset(),
        "ウィンドウの高さはブラウザの表示領域 (ページの余白を除く) に合わせる"
    );
    assert!(width <= 400.0, "中身の幅は 400 まで: {width}");

    window.set_size(360.0, 200.0);
    next_frames().await;
    let style = window_element_style(&window);
    assert!(style.contains("max-width: 360px"), "{style}");
    assert!(
        style.contains("height: 100dvh") || style.contains("height: calc(100dvh - "),
        "高さは表示領域: {style}"
    );
    assert!(
        !style.contains("min-height"),
        "高さの指定は下限にしない: {style}"
    );

    window.set_min_size(240.0, 120.0);
    next_frames().await;
    let style = window_element_style(&window);
    assert!(
        style.contains(&format!("min-height: {}px", 120.0 + bar_height)),
        "高さの下限に行の高さを足す: {style}"
    );
    window.close();
}

/// The window's height follows the browser, so content taller than it scrolls in
/// the `Scroll` under the root instead of stretching the window. The root (a `Fill`
/// given by the window) may become smaller than its content; with the Flexbox
/// default minimum it stayed as tall as the `Scroll`'s content and was cut off.
#[wasm_bindgen_test]
async fn window_root_scroll_fits_the_window() {
    let mut kept = None;
    with_ui(|ui| {
        let window = ui.window("中で送る", 400.0, 300.0)?;
        let pane = ui.stack(Orientation::Vertical)?;
        for i in 0..200 {
            pane.append(&ui.label(&format!("行 {i}"))?);
        }
        let scroll = ui.scroll()?;
        scroll.set_child(&pane);
        scroll.set_sizing(Sizing::fill());
        let root = ui.grid()?;
        root.set_column_track(0, naui_core::Track::FILL);
        root.set_row_track(1, naui_core::Track::FILL);
        root.attach(&ui.label("見出し")?, GridCell::new(0, 0));
        root.attach(&scroll, GridCell::new(0, 1));
        window.set_child(&root);
        window.show();
        kept = Some((window, scroll));
        Ok(())
    });
    let (window, scroll) = kept.expect("window");
    next_frames().await;
    let viewport = web_sys::window()
        .and_then(|window| window.inner_height().ok())
        .and_then(|height| height.as_f64())
        .expect("表示領域の高さ");
    let element = window.native_element();
    assert_eq!(
        f64::from(element.client_height()),
        viewport - page_inset(),
        "ウィンドウは表示領域の高さ (ページの余白を除く) のまま"
    );
    let m = scroll.metrics();
    assert!(
        m.viewport_height < viewport && m.max_y() > 0.0,
        "中身は Scroll の中で送れる: {m:?}"
    );
    window.close();
}

/// The vertical margins, borders and padding of `<html>` and `<body>`.
fn page_inset() -> f64 {
    let document = web_sys::window()
        .and_then(|window| window.document())
        .expect("document");
    [
        document.document_element(),
        document.body().map(|body| body.unchecked_into::<Element>()),
    ]
    .into_iter()
    .flatten()
    .map(|element| {
        [
            "margin-top",
            "margin-bottom",
            "border-top-width",
            "border-bottom-width",
            "padding-top",
            "padding-bottom",
        ]
        .iter()
        .map(|property| {
            computed(&element, property)
                .trim_end_matches("px")
                .parse::<f64>()
                .unwrap_or(0.0)
        })
        .sum::<f64>()
    })
    .sum()
}

/// A page that keeps the browser's 8 px margin on `<body>` (one without a style
/// sheet) does not make the window stick out at the bottom: its height is the
/// visible area less the page's margins. Otherwise the whole page would scroll even
/// when the content fits in the window.
#[wasm_bindgen_test]
async fn window_leaves_room_for_the_page_margin() {
    let body = web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| document.body())
        .expect("body");
    let saved = body
        .style()
        .get_property_value("margin")
        .unwrap_or_default();
    let _ = body.style().set_property("margin", "8px");
    let mut kept = None;
    with_ui(|ui| {
        let window = ui.window("余白", 400.0, 300.0)?;
        window.set_child(&ui.label("中身")?);
        window.show();
        kept = Some(window);
        Ok(())
    });
    let window = kept.expect("window");
    next_frames().await;
    let viewport = web_sys::window()
        .and_then(|window| window.inner_height().ok())
        .and_then(|height| height.as_f64())
        .expect("表示領域の高さ");
    let inset = page_inset();
    let height = f64::from(window.native_element().client_height());
    window.close();
    let _ = body.style().set_property("margin", &saved);
    assert!(inset >= 16.0, "body の上下の余白を数える: {inset}");
    assert_eq!(height, viewport - inset, "ページの余白の分だけ低くなる");
}

#[wasm_bindgen_test]
fn accessible_label_read_only_and_min_size() {
    with_ui(|ui| {
        let button = ui.button("⚙")?;
        button.set_accessible_label(Some("設定"));
        assert_eq!(
            button
                .native_element()
                .get_attribute("aria-label")
                .as_deref(),
            Some("設定")
        );
        button.set_accessible_label(None);
        assert_eq!(button.native_element().get_attribute("aria-label"), None);

        let input = ui.text_input("ログ")?;
        input.set_read_only(true);
        assert!(input.is_read_only());
        assert!(input.native_element().has_attribute("readonly"));
        let area = ui.text_area("ログ")?;
        area.set_read_only(true);
        assert!(area.native_element().has_attribute("readonly"));

        let window = ui.window("最小", 320.0, 200.0)?;
        window.set_min_size(240.0, 120.0);
        let style = window_element_style(&window);
        assert!(style.contains("min-width: 240px"), "{style}");
        window.close();
        Ok(())
    });
}

/// The window element's inline style.
fn window_element_style(window: &naui_web::Window) -> String {
    window
        .native_element()
        .get_attribute("style")
        .unwrap_or_default()
}

// ------------------------------------------------------------- 行へ送る

/// Whether `row` is within `container`'s visible range.
fn is_within(container: &Element, row: &Element) -> bool {
    let view = container.get_bounding_client_rect();
    let rect = row.get_bounding_client_rect();
    rect.top() >= view.top() - 1.0 && rect.bottom() <= view.bottom() + 1.0
}

/// The `<li>` of the rows built now, in order (the spacers are not rows).
fn list_rows(list: &dyn Widget) -> Vec<HtmlElement> {
    let rows = list
        .native_element()
        .query_selector_all("[role=option]")
        .expect("行の検索");
    (0..rows.length())
        .filter_map(|i| rows.get(i))
        .map(|node| node.unchecked_into::<HtmlElement>())
        .collect()
}

/// The element of a list that scrolls.
fn list_scroller(list: &dyn Widget) -> HtmlElement {
    list.native_element()
        .query_selector("select, [role=listbox]")
        .expect("検索")
        .expect("スクロールする要素")
        .unchecked_into()
}

/// A list placed on the page with a fixed height.
fn mounted_list(ui: &Ui) -> Result<(naui_web::List, Mounted)> {
    let list = ui.list()?;
    list.set_sizing(Sizing::fixed(240.0, 200.0));
    let mounted = Mounted::new(&list);
    Ok((list, mounted))
}

/// The text of each built row of a list.
fn list_texts(list: &dyn Widget) -> Vec<String> {
    list_rows(list)
        .iter()
        .map(|row| row.text_content().unwrap_or_default())
        .collect()
}

/// `drag_rows` moves the rows like the user's drop: the rows and the selection move,
/// `on_reorder` is told, `on_select` is not. A reorderable list is composed, since an
/// `<option>` cannot be dragged.
#[wasm_bindgen_test]
fn list_drag_rows_moves_rows_and_selection() {
    with_ui(|ui| {
        use naui_core::RowMove;

        let (list, _mounted) = mounted_list(ui)?;
        list.set_items(&[
            ListItem::new("東京"),
            ListItem::new("大阪"),
            ListItem::new("札幌"),
            ListItem::new("那覇").enabled(false),
            ListItem::new("福岡"),
        ]);
        list.set_selection_mode(SelectionMode::Multiple);
        let moves: Rc<RefCell<Vec<RowMove>>> = Rc::default();
        list.on_reorder({
            let moves = moves.clone();
            move |moved| moves.borrow_mut().push(moved.clone())
        });
        let selections = Rc::new(Cell::new(0));
        list.on_select({
            let selections = selections.clone();
            move |_| selections.set(selections.get() + 1)
        });

        // 並べ替えを許すまでは、ドラッグは何もしない。
        assert!(!list.is_reorderable());
        assert!(list.native_select().is_some(), "文字だけの行は <select>");
        list.drag_rows(&[0], 3);
        assert!(moves.borrow().is_empty());

        list.set_selection(&[0, 2]);
        list.set_reorderable(true);
        assert!(list.is_reorderable());
        assert!(
            list.native_select().is_none(),
            "並べ替えるリストは組み立てる"
        );
        assert_eq!(list.selection(), vec![0, 2], "組み立て直しても選択は残る");
        list.drag_rows(&[0, 2], 5);
        assert_eq!(list_texts(&list), ["大阪", "那覇", "福岡", "東京", "札幌"]);
        assert_eq!(*moves.borrow(), vec![RowMove::new([0, 2], 5)]);
        assert_eq!(list.selection(), vec![3, 4], "選択は動いた行についていく");
        let marked: Vec<bool> = list_rows(&list)
            .iter()
            .map(|row| row.get_attribute("aria-selected").as_deref() == Some("true"))
            .collect();
        assert_eq!(marked, [false, false, false, true, true]);
        assert_eq!(
            selections.get(),
            0,
            "選ばれている行は同じなので on_select は来ない"
        );

        // 選べない行はつかめない。ほかの行といっしょでも、その行だけ残る。
        list.drag_rows(&[1], 0);
        assert_eq!(moves.borrow().len(), 1, "選べない行だけなら何も起きない");
        list.drag_rows(&[1, 4], 0);
        assert_eq!(list_texts(&list), ["札幌", "大阪", "那覇", "福岡", "東京"]);
        assert_eq!(moves.borrow()[1], RowMove::new([4], 0));
        assert_eq!(list.selection(), vec![0, 4]);

        // 自分の場所へ落としても通知しない。
        list.drag_rows(&[1], 2);
        assert_eq!(moves.borrow().len(), 2);

        // move_rows は通知せず、並べ替えを許していなくても動かす。
        list.set_reorderable(false);
        assert!(
            list.native_select().is_some(),
            "許さなくなれば <select> に戻る"
        );
        list.move_rows(&RowMove::new([0], 5));
        assert_eq!(list.selection(), vec![3, 4]);
        let select = list.native_select().expect("<select>");
        let options = select.options();
        let texts: Vec<String> = (0..options.length())
            .filter_map(|i| options.get_with_index(i))
            .map(|option| option.text_content().unwrap_or_default())
            .collect();
        assert_eq!(texts, ["大阪", "那覇", "福岡", "東京", "札幌"]);
        assert_eq!(moves.borrow().len(), 2);
        assert_eq!(selections.get(), 0);
        Ok(())
    });
}

/// A new `DataTransfer`, shared by the events of one synthesized drag.
fn new_data_transfer() -> JsValue {
    js_sys::Function::new_no_args("return new DataTransfer();")
        .call0(&JsValue::NULL)
        .expect("DataTransfer の生成")
}

/// Fires a drag event carrying `data` at `client_y`. **The return value is whether
/// the default action was prevented**, which for `dragover` means the drop is taken.
fn fire_row_drag(target: &EventTarget, kind: &str, data: &JsValue, client_y: f64) -> bool {
    let make = js_sys::Function::new_with_args(
        "kind, data, y",
        "return new DragEvent(kind, { dataTransfer: data, bubbles: true, cancelable: true, clientY: y });",
    );
    let event: web_sys::Event = make
        .call3(
            &JsValue::NULL,
            &JsValue::from_str(kind),
            data,
            &JsValue::from_f64(client_y),
        )
        .expect("ドラッグのイベントの生成")
        .unchecked_into();
    !target.dispatch_event(&event).expect("イベントの配送")
}

/// A drag of rows goes through HTML drag and drop: selectable rows are `draggable`,
/// `dragstart` marks the drag, `dragover` takes only this list's own rows and draws
/// the line where they land, and `drop` moves them.
#[wasm_bindgen_test]
fn list_reorder_goes_through_html_drag_and_drop() {
    with_ui(|ui| {
        use naui_core::RowMove;

        let (list, _mounted) = mounted_list(ui)?;
        list.set_items(&[
            ListItem::new("札幌"),
            ListItem::new("仙台"),
            ListItem::new("東京"),
            ListItem::new("大阪").enabled(false),
        ]);
        let moves: Rc<RefCell<Vec<RowMove>>> = Rc::default();
        list.on_reorder({
            let moves = moves.clone();
            move |moved| moves.borrow_mut().push(moved.clone())
        });
        list.set_reorderable(true);
        let row = |index: usize| list_rows(&list)[index].clone();
        assert!(row(0).draggable(), "選べる行はつかめる");
        assert!(!row(3).draggable(), "選べない行はつかめない");
        let middle = |index: usize| {
            let rect = row(index).get_bounding_client_rect();
            (rect.top(), rect.top() + rect.height() / 2.0, rect.bottom())
        };

        // 行から始まったのではないドラッグ (よそから持ち込んだ文字) は受けない。
        let foreign = new_data_transfer();
        let (_, center, _) = middle(1);
        assert!(!fire_row_drag(&row(1), "dragover", &foreign, center));

        // 3 行目をつかみ、2 行目の上半分へ: 2 行目の前へ入り、線は 2 行目の上に出る。
        let data = new_data_transfer();
        fire_row_drag(&row(2), "dragstart", &data, middle(2).1);
        let types: js_sys::Array = js_sys::Reflect::get(&data, &JsValue::from_str("types"))
            .expect("types")
            .unchecked_into();
        assert!(
            types.includes(&JsValue::from_str("application/x-naui-list-rows"), 0),
            "行のドラッグの印が付く"
        );
        let (top, center, bottom) = middle(1);
        let upper = (top + center) / 2.0;
        assert!(
            fire_row_drag(&row(1), "dragover", &data, upper),
            "自分の行は受ける"
        );
        assert!(
            row(1)
                .style()
                .get_property_value("box-shadow")
                .unwrap_or_default()
                .contains("inset"),
            "線は入る先の行の上に出る"
        );
        // 最後の行の下半分では、最後の行の下に出る。
        let shadow = |index: usize| {
            row(index)
                .style()
                .get_property_value("box-shadow")
                .unwrap_or_default()
        };
        let (_, center, last_bottom) = middle(3);
        assert!(fire_row_drag(
            &row(3),
            "dragover",
            &data,
            (center + last_bottom) / 2.0
        ));
        assert!(shadow(1).is_empty(), "前の線は消える");
        assert!(shadow(3).contains("-2px"), "{}", shadow(3));
        let _ = bottom;

        assert!(fire_row_drag(&row(1), "drop", &data, upper));
        assert_eq!(list_texts(&list), ["札幌", "東京", "仙台", "大阪"]);
        assert_eq!(*moves.borrow(), vec![RowMove::new([2], 1)]);
        assert!(
            list_rows(&list).iter().all(|row| row
                .style()
                .get_property_value("box-shadow")
                .unwrap_or_default()
                .is_empty()),
            "落としたら線は消える"
        );
        assert!(
            !fire_row_drag(&row(1), "dragover", &data, upper),
            "落としたあとは同じドラッグをもう受けない"
        );

        // ほかのリストの行は受けない。
        let other = ui.list()?;
        other.set_items(&ListItem::list(["よそ"]));
        other.set_reorderable(true);
        let _other_mounted = Mounted::new(&other);
        let elsewhere = new_data_transfer();
        fire_row_drag(&list_rows(&other)[0], "dragstart", &elsewhere, 0.0);
        assert!(!fire_row_drag(&row(1), "dragover", &elsewhere, upper));
        assert!(!fire_row_drag(&row(1), "drop", &elsewhere, upper));
        assert_eq!(moves.borrow().len(), 1);

        // 選ばれている行をつかむと、選択ごと動く。
        list.set_selection_mode(SelectionMode::Multiple);
        list.set_selection(&[0, 1]);
        let data = new_data_transfer();
        fire_row_drag(&row(1), "dragstart", &data, middle(1).1);
        let (_, center, last_bottom) = middle(3);
        assert!(fire_row_drag(
            &row(3),
            "drop",
            &data,
            (center + last_bottom) / 2.0
        ));
        assert_eq!(list_texts(&list), ["仙台", "大阪", "札幌", "東京"]);
        assert_eq!(moves.borrow()[1], RowMove::new([0, 1], 4));
        assert_eq!(list.selection(), vec![2, 3]);
        Ok(())
    });
}

/// Rows from a builder move too, with only the rows on screen built: the app moves its
/// data in `on_reorder`, and the rows built afterwards read it.
#[wasm_bindgen_test]
fn list_reorder_with_row_builder() {
    with_ui(|ui| {
        const ROWS: usize = 1000;
        let data: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(
            (0..ROWS).map(|index| format!("行 {index}")).collect(),
        ));
        let (list, _mounted) = mounted_list(ui)?;
        list.set_row_builder(ROWS, {
            let data = data.clone();
            let ui = ui.clone();
            move |index| Ok(ListRow::new(&ui.label(&data.borrow()[index])?))
        });
        list.on_reorder({
            let data = data.clone();
            move |moved| moved.apply(&mut data.borrow_mut())
        });
        list.set_reorderable(true);
        assert!(
            list_rows(&list).len() < ROWS,
            "画面に出ている行だけを組み立てる"
        );
        list.set_selected(0);
        list.drag_rows(&[0], 2);
        assert_eq!(data.borrow()[..3], ["行 1", "行 0", "行 2"]);
        assert_eq!(list_texts(&list)[..3], ["行 1", "行 0", "行 2"]);
        assert_eq!(list.selection(), vec![1], "選択は動いた行についていく");

        // 窓の外へ動かしても、選択は覚えている。
        list.drag_rows(&[1], ROWS);
        assert_eq!(data.borrow()[ROWS - 1], "行 0");
        assert_eq!(list.selection(), vec![ROWS - 1]);
        assert_eq!(list_texts(&list)[..2], ["行 1", "行 2"]);
        Ok(())
    });
}

/// Fires a drag event over the middle (`fraction` 0.5), top (0) or bottom (1) of `row`,
/// `x` pixels right of its left edge. Whether it was taken, as `fire_row_drag`.
fn fire_drag_on(row: &HtmlElement, kind: &str, data: &JsValue, x: f64, fraction: f64) -> bool {
    let rect = row.get_bounding_client_rect();
    let make = js_sys::Function::new_with_args(
        "kind, data, x, y",
        "return new DragEvent(kind, { dataTransfer: data, bubbles: true, cancelable: true, clientX: x, clientY: y });",
    );
    let event: web_sys::Event = make
        .apply(
            &JsValue::NULL,
            &js_sys::Array::of4(
                &JsValue::from_str(kind),
                data,
                &JsValue::from_f64(rect.left() + x),
                &JsValue::from_f64(rect.top() + rect.height() * fraction),
            ),
        )
        .expect("ドラッグのイベントの生成")
        .unchecked_into();
    !row.dispatch_event(&event).expect("イベントの配送")
}

/// The text a drag hands to other applications.
fn plain_text(data: &JsValue) -> String {
    data.unchecked_ref::<web_sys::DataTransfer>()
        .get_data("text/plain")
        .unwrap_or_default()
}

/// Rows with data go to another list, which decides where it takes them and is told the
/// gap. naui moves nothing itself.
#[wasm_bindgen_test]
fn list_rows_are_dropped_on_another_list() {
    with_ui(|ui| {
        use naui_core::DragData;

        let (from, _from) = mounted_list(ui)?;
        let (to, _to) = mounted_list(ui)?;
        from.set_items(&[
            ListItem::new("東京"),
            ListItem::new("大阪"),
            ListItem::new("那覇").enabled(false),
        ]);
        to.set_items(&ListItem::list(["札幌", "仙台"]));
        from.set_selection_mode(SelectionMode::Multiple);
        assert!(from.native_select().is_some());
        from.set_row_drag(|rows| {
            (rows != [1]).then(|| DragData::new().text("行").value(rows.to_vec()))
        });
        assert!(from.native_select().is_none(), "<option> はつかめない");
        assert!(list_rows(&from)[0].draggable());
        assert!(!list_rows(&from)[2].draggable(), "選べない行はつかめない");

        type Drops = Rc<RefCell<Vec<(Vec<usize>, usize)>>>;
        let drops: Drops = Rc::default();
        to.on_row_drop(|data, gap| data.get::<Vec<usize>>().is_some() && gap > 0, {
            let drops = drops.clone();
            move |data, gap| {
                let rows = data.get::<Vec<usize>>().cloned().unwrap_or_default();
                drops.borrow_mut().push((rows, gap));
            }
        });
        assert!(!list_rows(&to)[0].draggable(), "受けるだけなら、つかめない");

        // 選択に含まれる行をつかむと、選択ごと運ぶ。
        from.set_selection(&[0, 1]);
        let data = new_data_transfer();
        fire_drag_on(&list_rows(&from)[1], "dragstart", &data, 5.0, 0.5);
        assert_eq!(plain_text(&data), "行", "ほかのアプリへは文字を渡す");
        let target = list_rows(&to);
        assert!(
            !fire_drag_on(&target[0], "dragover", &data, 5.0, 0.1),
            "先頭は断る"
        );
        assert!(fire_drag_on(&target[0], "dragover", &data, 5.0, 0.9));
        assert!(!fire_drag_on(
            &list_rows(&from)[0],
            "dragover",
            &data,
            5.0,
            0.9
        ));
        assert!(fire_drag_on(&target[1], "drop", &data, 5.0, 0.9));
        assert_eq!(*drops.borrow(), [(vec![0, 1], 2)]);
        assert_eq!(list_texts(&from).len(), 3, "行を動かすのはアプリの仕事");
        assert!(
            !fire_drag_on(&target[1], "drop", &data, 5.0, 0.9),
            "一度だけ"
        );

        // None の行は運べない (ドラッグそのものを始めさせない)。
        from.set_selection(&[]);
        let data = new_data_transfer();
        assert!(fire_drag_on(
            &list_rows(&from)[1],
            "dragstart",
            &data,
            5.0,
            0.5
        ));
        assert!(!fire_drag_on(&target[1], "dragover", &data, 5.0, 0.9));

        // 途中でやめたドラッグは、もう受けない。
        let data = new_data_transfer();
        fire_drag_on(&list_rows(&from)[0], "dragstart", &data, 5.0, 0.5);
        assert!(fire_drag_on(&target[1], "dragover", &data, 5.0, 0.9));
        fire_drag_on(&list_rows(&from)[0], "dragend", &data, 5.0, 0.5);
        assert!(!fire_drag_on(&target[1], "dragover", &data, 5.0, 0.9));

        // コードからの入口も同じ判断を通る。
        let data = from.row_drag_data(&[2, 0]).expect("データ");
        assert_eq!(data.get::<Vec<usize>>(), Some(&vec![0]));
        assert!(from.row_drag_data(&[2]).is_none());
        assert!(!to.drop_data_at(&data, 0));
        assert!(to.drop_data_at(&data, 99));
        assert_eq!(drops.borrow().last(), Some(&(vec![0], 2)));
        Ok(())
    });
}

/// `on_drop` of any widget: the innermost one that accepts the data takes it, and a text
/// field keeps the drop to itself.
#[wasm_bindgen_test]
fn dragged_rows_are_dropped_on_any_widget() {
    with_ui(|ui| {
        use naui_core::DragData;

        let outer = ui.stack(Orientation::Vertical)?;
        let label = ui.label("ごみ箱")?;
        let input = ui.text_input("")?;
        let (list, _list) = mounted_list(ui)?;
        outer.append(&label);
        outer.append(&input);
        let _outer = Mounted::new(&outer);
        let log: Rc<RefCell<Vec<&str>>> = Rc::default();
        let record = |name: &'static str| {
            let log = log.clone();
            move |_: &DragData| log.borrow_mut().push(name)
        };
        outer.on_drop(|_| true, record("外"));
        label.on_drop(|data| data.get::<u32>().is_some(), record("内"));
        let take = || log.borrow_mut().split_off(0);

        assert!(label.drop_data(&DragData::new().value(1_u32)));
        assert_eq!(take(), ["内"]);
        assert!(label.drop_data(&DragData::new().text("a")));
        assert_eq!(take(), ["外"], "内側が断れば外側が受ける");
        assert!(!input.drop_data(&DragData::new().text("a")));
        assert!(!list.drop_data(&DragData::new()), "受け取り手が無い");
        assert!(take().is_empty());

        list.set_items(&ListItem::list(["東京"]));
        list.set_row_drag(|_| Some(DragData::new().text("東京").value(1_u32)));
        let data = new_data_transfer();
        fire_drag_on(&list_rows(&list)[0], "dragstart", &data, 5.0, 0.5);
        let (on_label, on_input): (HtmlElement, HtmlElement) = (
            label.native_element().unchecked_into(),
            input.native_element().unchecked_into(),
        );
        assert!(fire_drag_on(&on_label, "dragover", &data, 1.0, 0.5));
        assert!(
            !fire_drag_on(&on_input, "dragover", &data, 1.0, 0.5),
            "入力欄はブラウザに任せる"
        );
        assert!(fire_drag_on(&on_label, "drop", &data, 1.0, 0.5));
        assert_eq!(take(), ["内"]);

        // 並べ替えだけのドラッグは何も運ばない。
        let (plain, _plain) = mounted_list(ui)?;
        plain.set_items(&ListItem::list(["a", "b"]));
        plain.set_reorderable(true);
        let data = new_data_transfer();
        fire_drag_on(&list_rows(&plain)[0], "dragstart", &data, 5.0, 0.5);
        assert!(!fire_drag_on(&on_label, "dragover", &data, 1.0, 0.5));
        Ok(())
    });
}

/// src(main.rs, lib.rs), docs(README), empty
fn drag_tree(ui: &Ui) -> Result<(naui_web::Tree, Mounted)> {
    let tree = ui.tree()?;
    tree.set_sizing(Sizing::fixed(240.0, 200.0));
    tree.set_items(&[
        TreeItem::new("src")
            .expanded(true)
            .children(TreeItem::list(["main.rs", "lib.rs"])),
        TreeItem::new("docs").child("README"),
        TreeItem::new("empty"),
    ]);
    let mounted = Mounted::new(&tree);
    Ok((tree, mounted))
}

fn tree_labels(tree: &naui_web::Tree) -> Vec<String> {
    let rows = tree
        .native_element()
        .query_selector_all("[role=treeitem] > div")
        .expect("検索");
    (0..rows.length())
        .filter_map(|index| rows.get(index))
        .map(|row| {
            let text = row.text_content().unwrap_or_default();
            text.trim_start_matches(['▾', '▸']).to_owned()
        })
        .collect()
}

/// `drag_items` moves the items like the user's drop: what is below them, the selection
/// and the expansion go along, and `on_reorder` is told.
#[wasm_bindgen_test]
fn tree_drag_items_moves_items_and_their_state() {
    with_ui(|ui| {
        use naui_core::{TreeMove, TreePosition};

        let (tree, _mounted) = drag_tree(ui)?;
        let moves: Rc<RefCell<Vec<TreeMove>>> = Rc::default();
        tree.on_reorder({
            let moves = moves.clone();
            move |moved| moves.borrow_mut().push(moved.clone())
        });
        tree.on_select(|_| panic!("選ばれている項目は同じなので来ない"));
        tree.set_selected(&[0, 1]);
        let to_docs = TreePosition::new([1], 1);
        tree.drag_items(&[vec![0]], &to_docs);
        assert!(moves.borrow().is_empty(), "許すまでは何もしない");

        tree.set_reorderable(true);
        tree.drag_items(&[vec![0]], &TreePosition::new([0, 1], 0));
        assert!(moves.borrow().is_empty(), "自分の子孫へは移せない");
        tree.drag_items(&[vec![0]], &to_docs);
        assert_eq!(*moves.borrow(), [TreeMove::new([[0]], to_docs.clone())]);
        assert_eq!(tree_labels(&tree), ["docs", "empty"], "閉じた枝の中へ入る");
        assert_eq!(tree.selection(), [vec![0, 1, 1]]);
        assert!(tree.is_expanded(&[0, 1]), "開いたまま移る");
        tree.set_expanded(&[0], true);
        assert_eq!(
            tree_labels(&tree),
            ["docs", "README", "src", "main.rs", "lib.rs", "empty"]
        );

        // アプリが断った移動はできない。コードからの移動は聞かない。
        tree.set_reorder_filter(|moved| moved.to.parent != [1]);
        let into_empty = TreePosition::new([1], 0);
        tree.drag_items(&[vec![0, 0]], &into_empty);
        assert_eq!(moves.borrow().len(), 1);
        tree.move_items(&TreeMove::new([[0, 0]], into_empty));
        assert_eq!(moves.borrow().len(), 1, "move_items は通知しない");
        tree.expand(&[1]);
        assert_eq!(
            tree_labels(&tree),
            ["docs", "src", "main.rs", "lib.rs", "empty", "README"],
            "葉も受け入れて枝になる"
        );
        Ok(())
    });
}

/// The pointer's place in a row decides between beside it and into it, its indentation
/// between the levels a gap stands for, and the marker shows which.
#[wasm_bindgen_test]
fn tree_reorder_goes_through_html_drag_and_drop() {
    with_ui(|ui| {
        use naui_core::{TreeMove, TreePosition};

        let (tree, _mounted) = drag_tree(ui)?;
        let moves: Rc<RefCell<Vec<TreeMove>>> = Rc::default();
        tree.on_reorder({
            let moves = moves.clone();
            move |moved| moves.borrow_mut().push(moved.clone())
        });
        let root = tree.native_tree();
        let line = |label: &str| tree_row(&root, label).unchecked_into::<HtmlElement>();
        assert!(!line("docs").draggable());
        tree.set_reorderable(true);
        assert!(line("docs").draggable());
        let marker = || {
            root.query_selector(":scope > [aria-hidden=true][role=presentation][style*=absolute]")
                .expect("検索")
        };

        // 自分の中へは落とせない。
        let data = new_data_transfer();
        fire_drag_on(&line("src"), "dragstart", &data, 5.0, 0.5);
        assert!(!fire_drag_on(&line("src"), "dragover", &data, 5.0, 0.5));
        assert!(!fire_drag_on(&line("main.rs"), "dragover", &data, 5.0, 0.5));
        assert!(marker().is_none());

        // docs の中央なら中へ、下端なら後ろへ。
        assert!(fire_drag_on(&line("docs"), "dragover", &data, 5.0, 0.5));
        let frame = marker().expect("行を囲む枠").get_bounding_client_rect();
        assert!((frame.height() - line("docs").get_bounding_client_rect().height()).abs() < 1.0);
        assert!(fire_drag_on(&line("docs"), "dragover", &data, 5.0, 0.95));
        assert!(marker().expect("線").get_bounding_client_rect().height() <= 3.0);
        assert!(fire_drag_on(&line("docs"), "drop", &data, 5.0, 0.95));
        assert!(marker().is_none(), "落としたら消える");
        assert_eq!(
            moves.borrow()[0],
            TreeMove::new([[0]], TreePosition::new([], 2))
        );
        assert_eq!(
            tree_labels(&tree),
            ["docs", "src", "main.rs", "lib.rs", "empty"]
        );

        // lib.rs の下端は、字下げで src の中か後ろかを選ぶ。
        for (x, expected) in [(5.0, vec![]), (80.0, vec![1])] {
            let data = new_data_transfer();
            fire_drag_on(&line("docs"), "dragstart", &data, 5.0, 0.5);
            assert!(fire_drag_on(&line("lib.rs"), "dragover", &data, x, 0.95));
            fire_drag_on(&line("docs"), "dragend", &data, 5.0, 0.5);
            assert!(marker().is_none(), "やめたら消える");
            assert!(!fire_drag_on(&line("lib.rs"), "drop", &data, x, 0.95));

            let data = new_data_transfer();
            fire_drag_on(&line("docs"), "dragstart", &data, 5.0, 0.5);
            assert!(fire_drag_on(&line("lib.rs"), "drop", &data, x, 0.95));
            let moved = moves.borrow().last().cloned().expect("移動");
            assert_eq!(moved.to.parent, expected);
            // 元へ戻す。
            let back = moved.new_path(&[0]);
            tree.move_items(&TreeMove::new([back], TreePosition::new([], 0)));
            assert_eq!(tree_labels(&tree)[0], "docs");
        }
        Ok(())
    });
}

/// Selected items are dragged together, their data goes to other widgets, and a tree
/// takes data from others at a place of its own.
#[wasm_bindgen_test]
fn tree_items_carry_data() {
    with_ui(|ui| {
        use naui_core::{DragData, TreePosition};

        let (from, _from) = drag_tree(ui)?;
        let (to, _to) = drag_tree(ui)?;
        from.set_selection_mode(SelectionMode::Multiple);
        from.set_selection(&[vec![0], vec![0, 1], vec![2]]);
        from.set_item_drag(|paths| Some(DragData::new().value(paths.to_vec())));
        type Drops = Rc<RefCell<Vec<(Vec<Vec<usize>>, TreePosition)>>>;
        let drops: Drops = Rc::default();
        to.on_item_drop(|_, at| at.parent != [2], {
            let drops = drops.clone();
            move |data, at| {
                let paths = data.get::<Vec<Vec<usize>>>().cloned().unwrap_or_default();
                drops.borrow_mut().push((paths, at.clone()));
            }
        });
        let line = |tree: &naui_web::Tree, label: &str| {
            tree_row(&tree.native_tree(), label).unchecked_into::<HtmlElement>()
        };
        let data = new_data_transfer();
        fire_drag_on(&line(&from, "empty"), "dragstart", &data, 5.0, 0.5);
        assert!(!fire_drag_on(
            &line(&from, "docs"),
            "dragover",
            &data,
            5.0,
            0.5
        ));
        assert!(fire_drag_on(&line(&to, "docs"), "drop", &data, 5.0, 0.5));
        assert_eq!(
            *drops.borrow(),
            [(vec![vec![0], vec![2]], TreePosition::new([1], 1))],
            "祖先といっしょに選ばれた項目は、祖先に含める"
        );

        let data = from.item_drag_data(&[vec![1, 0]]).expect("データ");
        assert!(
            !to.drop_data_at(&data, &TreePosition::new([2], 0)),
            "アプリが断る"
        );
        assert!(
            !to.drop_data_at(&data, &TreePosition::new([9], 0)),
            "無い場所"
        );
        assert!(to.drop_data_at(&data, &TreePosition::new([], 99)));
        assert_eq!(
            drops.borrow().last(),
            Some(&(vec![vec![1, 0]], TreePosition::new([], 3)))
        );
        Ok(())
    });
}

/// A collapsed branch expands while a drag rests on it, and notifies as when the user
/// expands it. Leaving it in time leaves it collapsed.
#[wasm_bindgen_test]
async fn tree_branches_expand_under_a_resting_drag() {
    let mut made = None;
    with_ui(|ui| {
        made = Some(drag_tree(ui)?);
        Ok(())
    });
    let (tree, _mounted) = made.expect("ツリー");
    let expanded: Rc<RefCell<Vec<Vec<usize>>>> = Rc::default();
    tree.on_expand({
        let expanded = expanded.clone();
        move |path, _| expanded.borrow_mut().push(path.to_vec())
    });
    tree.set_reorderable(true);
    let line = |label: &str| tree_row(&tree.native_tree(), label).unchecked_into::<HtmlElement>();
    let data = new_data_transfer();
    fire_drag_on(&line("empty"), "dragstart", &data, 5.0, 0.5);
    fire_drag_on(&line("docs"), "dragover", &data, 5.0, 0.5);
    fire_drag_on(&line("empty"), "dragover", &data, 5.0, 0.5);
    wait_millis(900).await;
    assert!(expanded.borrow().is_empty(), "離れたら開かない");
    fire_drag_on(&line("docs"), "dragover", &data, 5.0, 0.5);
    wait_millis(300).await;
    fire_drag_on(&line("docs"), "dragover", &data, 5.0, 0.6);
    wait_millis(600).await;
    assert_eq!(*expanded.borrow(), [vec![1]]);
    assert!(tree_labels(&tree).contains(&"README".to_owned()));
    fire_drag_on(&line("empty"), "dragend", &data, 5.0, 0.5);
}

/// Rows from a builder move too, with only the rows on screen built.
#[wasm_bindgen_test]
fn tree_reorder_with_row_builder() {
    with_ui(|ui| {
        use naui_core::TreePosition;

        const FILES: usize = 1000;
        let data: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(
            (0..FILES)
                .map(|index| format!("ファイル {index}"))
                .collect(),
        ));
        let tree = ui.tree()?;
        tree.set_sizing(Sizing::fixed(240.0, 200.0));
        let _mounted = Mounted::new(&tree);
        tree.set_row_builder(&vec![TreeItem::new(""); FILES], {
            let (ui, data) = (ui.clone(), data.clone());
            move |path| Ok(TreeRow::new(&ui.label(&data.borrow()[path[0]])?))
        });
        tree.on_reorder({
            let data = data.clone();
            // 平らな木なので、親は無い。
            move |moved| {
                let mut nodes: Vec<TreeItem> = data.borrow().iter().map(TreeItem::new).collect();
                moved.apply(&mut nodes, |item| &mut item.children);
                *data.borrow_mut() = nodes.into_iter().map(|item| item.label).collect();
            }
        });
        tree.set_reorderable(true);
        tree.set_selected(&[0]);
        tree.drag_items(&[vec![0]], &TreePosition::new([], FILES));
        assert_eq!(data.borrow()[FILES - 1], "ファイル 0");
        assert_eq!(tree_labels(&tree)[..2], ["ファイル 1", "ファイル 2"]);
        assert_eq!(
            tree.selection(),
            [vec![FILES - 1]],
            "組み立てていない行でも覚えている"
        );
        Ok(())
    });
}

/// A `<select>` has no place for spacers and makes every `<option>`, so a list with more
/// rows than the threshold is composed. At or below it, the standard control stays.
#[wasm_bindgen_test]
fn list_with_many_rows_leaves_the_select() {
    with_ui(|ui| {
        let (list, _mounted) = mounted_list(ui)?;
        let items = |count: usize| ListItem::list((0..count).map(|index| format!("行 {index}")));
        list.set_items(&items(ROW_WINDOW_THRESHOLD));
        assert!(list.native_select().is_some(), "しきい値までは <select>");

        const ROWS: usize = 100_000;
        list.set_items(&items(ROWS));
        assert!(list.native_select().is_none(), "超えたら <ul role=listbox>");
        assert_eq!(list.len(), ROWS);
        let rows = list_rows(&list);
        assert!(
            rows.len() > 2 && rows.len() < 200,
            "見えている分だけを組み立てること: {} 行",
            rows.len()
        );
        // 読み上げには全体の行数を伝える。
        assert_eq!(
            rows[1].get_attribute("aria-setsize").as_deref(),
            Some("100000")
        );
        assert_eq!(rows[1].get_attribute("aria-posinset").as_deref(), Some("2"));

        // スクロールの範囲は全行分。
        let height = list.row_height();
        assert!(height > 0.0, "行の高さが測られていること");
        let scroller = list_scroller(&list);
        let expected = height * ROWS as f64;
        assert!(
            (f64::from(scroller.scroll_height()) - expected).abs() < 2.0,
            "全行分の高さであること: {} / {expected}",
            scroller.scroll_height()
        );

        // 行数が戻れば、また <select> になる。
        list.set_items(&items(3));
        assert!(list.native_select().is_some());
        Ok(())
    });
}

/// Replacing the rows from inside the function that builds a row leaves only the new
/// rows, in the body and window they need, however far the build had got.
#[wasm_bindgen_test]
fn list_builder_can_replace_the_rows() {
    /// What the old builder does when it reaches the row it was waiting for.
    type Replace = Rc<dyn Fn(&naui_web::List)>;

    with_ui(|ui| {
        const ROWS: usize = 1_000;
        let (list, _mounted) = mounted_list(ui)?;
        let slot = Rc::new(RefCell::new(None::<Replace>));
        let fill = |list: &naui_web::List| {
            let weak = list.downgrade();
            let ui = ui.clone();
            let slot = slot.clone();
            list.set_row_builder(ROWS, move |index| {
                // 窓の途中の行で差し替える。
                if index % 7 == 3 {
                    let replace = slot.borrow_mut().take();
                    if let (Some(replace), Some(list)) = (replace, weak.upgrade()) {
                        replace(&list);
                    }
                }
                Ok(ListRow::new(&ui.label(&format!("古い {index}"))?))
            });
        };
        let texts = |list: &naui_web::List| -> Vec<String> {
            list_rows(list)
                .iter()
                .filter_map(|row| row.text_content())
                .collect()
        };
        fill(&list);

        // 別の組み立て関数へ。
        let new_built = Rc::new(RefCell::new(Vec::new()));
        *slot.borrow_mut() = Some(Rc::new({
            let ui = ui.clone();
            let new_built = new_built.clone();
            move |list: &naui_web::List| {
                let ui = ui.clone();
                let new_built = new_built.clone();
                list.set_row_builder(2_000, move |index| {
                    new_built.borrow_mut().push(index);
                    Ok(ListRow::new(&ui.label(&format!("新しい {index}"))?))
                });
            }
        }));
        list.refresh();
        assert_eq!(list.len(), 2_000);
        let shown = texts(&list);
        assert!(
            !shown.is_empty() && shown.iter().all(|text| text.starts_with("新しい ")),
            "古い行が残らないこと: {shown:?}"
        );
        assert_eq!(shown[0], "新しい 0");
        assert_eq!(
            *new_built.borrow(),
            (0..shown.len()).collect::<Vec<_>>(),
            "新しい関数は新しい窓の行だけを、1 回ずつ組み立てること"
        );
        assert!(
            list_scroller(&list).is_connected(),
            "新しいリストが文書にあること"
        );

        // スクロールで窓が動く途中に、`<select>` で足りる行へ。
        fill(&list);
        list.set_selection(&[1]);
        *slot.borrow_mut() = Some(Rc::new(|list: &naui_web::List| {
            list.set_items(&ListItem::list(["東京", "大阪", "京都"]));
        }));
        list.scroll_to_row(800);
        assert_eq!(list.len(), 3);
        let select = list.native_select().expect("<select> に戻ること");
        assert_eq!(select.length(), 3);
        assert_eq!(
            select
                .item(2)
                .and_then(|option| option.text_content())
                .as_deref(),
            Some("京都")
        );
        assert!(list.selection().is_empty(), "選択は外れること");

        // 窓が動く途中に、行の多い固定の行へ。
        fill(&list);
        *slot.borrow_mut() = Some(Rc::new(|list: &naui_web::List| {
            list.set_items(&ListItem::list(
                (0..500).map(|index| format!("固定 {index}")),
            ));
        }));
        list.scroll_to_row(800);
        assert_eq!(list.len(), 500);
        let shown = texts(&list);
        assert!(
            !shown.is_empty() && shown.iter().all(|text| text.starts_with("固定 ")),
            "古い行が残らないこと: {shown:?}"
        );
        assert!(
            shown.len() < 200,
            "窓に絞られていること: {} 行",
            shown.len()
        );
        // 差し替えてもスクロール位置は保つので、先頭の行とは限らない。
        let first: usize = shown[0]
            .trim_start_matches("固定 ")
            .parse()
            .expect("行の番号");
        list.set_selection(&[first]);
        assert_eq!(
            list_rows(&list)[0]
                .get_attribute("aria-selected")
                .as_deref(),
            Some("true"),
            "選択が新しい行に写ること"
        );

        // 組み立てるたびに差し替える関数でも止まること。
        fn keep_replacing(list: &naui_web::List, ui: &Ui) {
            let weak = list.downgrade();
            let ui = ui.clone();
            list.set_row_builder(1_000, move |index| {
                if let Some(list) = weak.upgrade() {
                    keep_replacing(&list, &ui);
                }
                Ok(ListRow::new(&ui.label(&index.to_string())?))
            });
        }
        keep_replacing(&list, ui);
        assert_eq!(list.len(), 1_000);
        Ok(())
    });
}

/// Rows of widgets are built when they become visible, and every notification carries
/// the row's place in the whole list.
#[wasm_bindgen_test]
fn list_builder_rows_scale() {
    with_ui(|ui| {
        const ROWS: usize = 20_000;
        const TARGET: usize = 15_000;
        let built = Rc::new(Cell::new(0usize));
        let row_clicks = Rc::new(RefCell::new(Vec::new()));
        let activated = Rc::new(RefCell::new(Vec::new()));
        let selected = Rc::new(RefCell::new(Vec::new()));

        let (list, _mounted) = mounted_list(ui)?;
        list.on_row_activate({
            let activated = activated.clone();
            move |index| activated.borrow_mut().push(index)
        });
        list.on_select({
            let selected = selected.clone();
            move |indices| selected.borrow_mut().push(indices.to_vec())
        });
        list.set_row_builder(ROWS, {
            let ui = ui.clone();
            let built = built.clone();
            let row_clicks = row_clicks.clone();
            move |index| {
                built.set(built.get() + 1);
                let row = ListRow::new(&ui.label(&format!("行 {index}"))?);
                row.on_activate({
                    let row_clicks = row_clicks.clone();
                    move || row_clicks.borrow_mut().push(index)
                });
                Ok(row)
            }
        });
        assert!(
            built.get() < 400,
            "組み立てを呼ぶのも見えている行の分だけであること: {} 回",
            built.get()
        );

        list.scroll_to_row(TARGET);
        let rows = list_rows(&list);
        assert!(rows.len() < 200, "送っても絞られていること: {}", rows.len());
        let target = rows
            .iter()
            .find(|row| row.text_content().as_deref() == Some("行 15000"))
            .expect("指定した行が組み立てられていること");
        assert!(
            is_within(&list_scroller(&list), target),
            "指定した行が見えていること"
        );

        target.click();
        assert_eq!(*row_clicks.borrow(), vec![TARGET], "全体の番号で届くこと");
        assert_eq!(*selected.borrow(), vec![vec![TARGET]]);
        mouse_at_center(target, "dblclick", 0);
        assert_eq!(*activated.borrow(), vec![TARGET]);

        // 中身が変わったら `refresh` で組み立て直す。選択と位置は残る。
        let before = built.get();
        list.refresh();
        assert!(built.get() > before, "`refresh` は組み立て直すこと");
        assert_eq!(list.selection(), vec![TARGET]);
        let target = list_rows(&list)
            .into_iter()
            .find(|row| row.text_content().as_deref() == Some("行 15000"))
            .expect("同じ行が残っていること");
        assert_eq!(
            target.get_attribute("aria-selected").as_deref(),
            Some("true")
        );
        Ok(())
    });
}

/// With many rows, every row built has the same height even when only some have
/// `detail`, so the scroll bar does not drift as the window moves.
#[wasm_bindgen_test]
fn list_with_many_rows_has_uniform_heights() {
    with_ui(|ui| {
        const ROWS: usize = 5_000;
        let items: Vec<ListItem> = (0..ROWS)
            .map(|index| match index % 2 {
                0 => ListItem::new(format!("行 {index}")),
                _ => ListItem::new(format!("行 {index}")).detail("補助の文字"),
            })
            .collect();
        let (list, _mounted) = mounted_list(ui)?;
        list.set_items(&items);
        let height = list.row_height();
        for row in list_rows(&list) {
            let measured = row.get_bounding_client_rect().height();
            assert!(
                (measured - height).abs() < 0.5,
                "どの行も同じ高さになること: {measured} / {height}"
            );
        }
        let scroller = list_scroller(&list);
        let expected = height * ROWS as f64;
        list.scroll_to_row(ROWS / 2);
        assert!(
            (f64::from(scroller.scroll_height()) - expected).abs() < 2.0,
            "送っても全行分のままであること: {} / {expected}",
            scroller.scroll_height()
        );
        Ok(())
    });
}

/// The selection is held by naui, so it covers rows outside the window: ⌘ / Ctrl adds
/// to it, a plain click replaces it, and Shift selects across rows not built.
#[wasm_bindgen_test]
fn list_selection_covers_rows_outside_the_window() {
    with_ui(|ui| {
        const ROWS: usize = 5_000;
        let (list, _mounted) = mounted_list(ui)?;
        list.set_selection_mode(SelectionMode::Multiple);
        list.set_items(&ListItem::list(
            (0..ROWS).map(|index| format!("行 {index}")),
        ));
        let seen = Rc::new(RefCell::new(Vec::new()));
        list.on_select({
            let seen = seen.clone();
            move |indices| seen.borrow_mut().push(indices.to_vec())
        });
        let click = |index: usize, ctrl: bool, shift: bool| {
            let row = list_rows(&list)
                .into_iter()
                .find(|row| row.text_content().as_deref() == Some(&format!("行 {index}")))
                .expect("行が組み立てられていること");
            let init = MouseEventInit::new();
            init.set_bubbles(true);
            init.set_ctrl_key(ctrl);
            init.set_shift_key(shift);
            let event =
                MouseEvent::new_with_mouse_event_init_dict("click", &init).expect("イベント");
            row.dispatch_event(&event).expect("配送");
        };

        // まだ組み立てていない行も選べる。
        list.set_selection(&[1, 4_000]);
        assert_eq!(list.selection(), vec![1, 4_000]);
        assert!(seen.borrow().is_empty(), "通知しない経路であること");

        // 組み立て直しても、窓に入った行が選ばれて見える。
        list.scroll_to_row(4_000);
        assert_eq!(list.selection(), vec![1, 4_000]);
        let selected: Vec<_> = list_rows(&list)
            .into_iter()
            .filter(|row| row.get_attribute("aria-selected").as_deref() == Some("true"))
            .map(|row| row.text_content().unwrap_or_default())
            .collect();
        assert_eq!(selected, vec!["行 4000".to_owned()]);

        // Ctrl で足すと、画面の外の選択は残る。
        click(4_001, true, false);
        assert_eq!(list.selection(), vec![1, 4_000, 4_001]);
        // ふつうのクリックは選び直し。
        click(4_002, false, false);
        assert_eq!(list.selection(), vec![4_002]);

        // Shift は組み立てていない行もまたいで選ぶ。
        list.scroll_to_row(100);
        click(100, false, true);
        assert_eq!(list.selection().len(), 4_002 - 100 + 1);
        assert_eq!(list.selection().first(), Some(&100));
        assert_eq!(list.selection().last(), Some(&4_002));
        Ok(())
    });
}

/// Moving with the keys builds the rows it reaches, all the way to the last row.
#[wasm_bindgen_test]
fn list_keys_reach_rows_not_built_yet() {
    with_ui(|ui| {
        const ROWS: usize = 5_000;
        let (list, _mounted) = mounted_list(ui)?;
        list.set_items(&ListItem::list(
            (0..ROWS).map(|index| format!("行 {index}")),
        ));
        let scroller = list_scroller(&list);
        let press = |key: &str| press_shortcut(scroller.as_ref(), key, false, false, false);

        assert!(press("End"), "処理したキーは既定の動作を止める");
        assert_eq!(list.selection(), vec![ROWS - 1]);
        let last = list_rows(&list).pop().expect("行");
        assert_eq!(last.text_content().as_deref(), Some("行 4999"));
        assert!(is_within(&scroller, &last), "最後の行が見えること");

        press("ArrowUp");
        assert_eq!(list.selection(), vec![ROWS - 2]);

        assert!(press("Home"));
        assert_eq!(list.selection(), vec![0]);
        let first = list_rows(&list).first().cloned().expect("行");
        assert_eq!(first.text_content().as_deref(), Some("行 0"));
        assert!(is_within(&scroller, &first), "先頭の行が見えること");

        // 矢印で窓の端を越えていける。
        for _ in 0..200 {
            press("ArrowDown");
        }
        assert_eq!(list.selection(), vec![200]);
        let current = list_rows(&list)
            .into_iter()
            .find(|row| row.text_content().as_deref() == Some("行 200"))
            .expect("指している行が組み立てられていること");
        assert!(is_within(&scroller, &current), "指している行が見えること");
        Ok(())
    });
}

/// `aria-activedescendant` names an element in the document, so it follows the row the
/// keyboard is on only while that row is built, and the keys carry on from that row.
#[wasm_bindgen_test]
fn list_active_descendant_only_names_rows_that_exist() {
    with_ui(|ui| {
        const ROWS: usize = 5_000;
        let (list, _mounted) = mounted_list(ui)?;
        list.set_items(&ListItem::list(
            (0..ROWS).map(|index| format!("行 {index}")),
        ));
        let scroller = list_scroller(&list);
        let press = |key: &str| press_shortcut(scroller.as_ref(), key, false, false, false);
        let named = || {
            scroller.get_attribute("aria-activedescendant").map(|id| {
                web_sys::window()
                    .expect("window")
                    .document()
                    .expect("document")
                    .get_element_by_id(&id)
                    .and_then(|row| row.text_content())
                    .unwrap_or_else(|| format!("文書に無い行 {id}"))
            })
        };

        assert_eq!(named(), None, "まだキーで動かしていないこと");
        press("ArrowDown");
        press("ArrowDown");
        assert_eq!(named().as_deref(), Some("行 1"));

        // 遠くへ送ると、その行は組み立てられなくなるので指さない。
        list.scroll_to_row(4_000);
        assert_eq!(named(), None, "文書に無い行を指さないこと");

        // 行が戻ると、また指す。
        list.scroll_to_row(1);
        assert_eq!(named().as_deref(), Some("行 1"));

        // 離れていても、キーはその行から続く。窓の端の先の行も指せる。
        list.scroll_to_row(4_000);
        press("ArrowDown");
        assert_eq!(list.selection(), vec![2]);
        assert_eq!(named().as_deref(), Some("行 2"));
        press("End");
        assert_eq!(named().as_deref(), Some("行 4999"));
        Ok(())
    });
}

/// Even with built rows, whether a row can be selected is answered without creating
/// it.
#[wasm_bindgen_test]
fn list_row_selectable_answers_without_building() {
    with_ui(|ui| {
        const ROWS: usize = 10_000;
        const LOCKED: usize = 5_000;
        let built = Rc::new(Cell::new(0usize));
        let (list, _mounted) = mounted_list(ui)?;
        list.set_row_builder(ROWS, {
            let ui = ui.clone();
            let built = built.clone();
            move |index| {
                built.set(built.get() + 1);
                let row = ListRow::new(&ui.label(&index.to_string())?);
                Ok(row.selectable(index != LOCKED))
            }
        });
        let realized = built.get();

        list.set_selection(&[LOCKED]);
        assert_eq!(list.selection(), vec![LOCKED], "述語が無ければ選べる扱い");

        list.clear_selection();
        list.set_row_selectable(|index| index != LOCKED);
        list.set_selection(&[LOCKED]);
        assert!(list.selection().is_empty(), "選べない行は取り除かれること");
        list.set_selection(&[LOCKED - 1]);
        assert_eq!(list.selection(), vec![LOCKED - 1]);
        assert_eq!(built.get(), realized, "選択のために組み立て直さないこと");
        Ok(())
    });
}

/// The row height can be set. A `<select>`'s `<option>`s cannot have one, so the list
/// becomes composed; passing 0 or less returns to the standard control.
#[wasm_bindgen_test]
fn list_row_height_follows_the_setting() {
    with_ui(|ui| {
        let (list, _mounted) = mounted_list(ui)?;
        list.set_items(&ListItem::list(["東京", "大阪", "札幌"]));
        list.set_selected(1);
        assert!(list.native_select().is_some());

        list.set_row_height(64.0);
        assert_eq!(list.row_height(), 64.0);
        assert!(list.native_select().is_none(), "高さの指定で組み立てになる");
        let rows = list_rows(&list);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].get_bounding_client_rect().height(), 64.0);
        assert_eq!(list.selection(), vec![1], "選択は残ること");
        assert_eq!(
            rows[1].get_attribute("aria-selected").as_deref(),
            Some("true")
        );

        list.set_row_height(0.0);
        assert!(
            list.native_select().is_some(),
            "指定を外すと <select> へ戻る"
        );
        assert_eq!(list.selection(), vec![1], "選択は残ること");
        Ok(())
    });
}

/// Moving the window leaves the rows in both ranges alone: the builder is not called for
/// them, and a control inside one keeps the keyboard focus. The rows stay in order
/// whichever way the window moves.
#[wasm_bindgen_test]
fn list_keeps_rows_that_stay_in_the_window() {
    with_ui(|ui| {
        const ROWS: usize = 5_000;
        const TARGET: usize = 100;
        let (list, _mounted) = mounted_list(ui)?;
        let inputs: Rc<RefCell<HashMap<usize, naui_web::TextInput>>> = Rc::default();
        let builds: Rc<RefCell<HashMap<usize, usize>>> = Rc::default();
        {
            let ui = ui.clone();
            let inputs = inputs.clone();
            let builds = builds.clone();
            list.set_row_builder(ROWS, move |index| {
                *builds.borrow_mut().entry(index).or_default() += 1;
                let row = ui.stack(Orientation::Vertical)?;
                row.append(&ui.label(&format!("行 {index}"))?);
                let input = ui.text_input("")?;
                row.append(&input);
                inputs.borrow_mut().insert(index, input);
                Ok(ListRow::new(&row))
            });
        }
        let in_order = |context: &str| {
            let shown: Vec<usize> = list_rows(&list)
                .iter()
                .map(|row| {
                    row.text_content()
                        .expect("行の文字")
                        .strip_prefix("行 ")
                        .expect("行の文字")
                        .parse()
                        .expect("行の番号")
                })
                .collect();
            let first = shown[0];
            let expected: Vec<usize> = (first..first + shown.len()).collect();
            assert_eq!(shown, expected, "{context}: 行が順に並ぶこと");
            first
        };

        list.scroll_to_row(TARGET);
        let before = in_order("送った先");
        let input = inputs.borrow()[&TARGET].clone();
        assert!(input.request_focus(), "入力欄にフォーカスを置けること");
        let element = input.native_element();
        let focused_in_input = || {
            let active = element
                .owner_document()
                .and_then(|doc| doc.active_element());
            element.contains(active.as_ref().map(|active| active.as_ref()))
        };
        assert!(focused_in_input());
        let built = builds.borrow()[&TARGET];

        // 窓が先へ動いても、入力欄の行は窓の中に残っている。
        list.scroll_to_row(TARGET + ROW_WINDOW_OVERSCAN);
        let after = in_order("先へ動かしたあと");
        assert!(after > before, "窓が動いていること: {before} -> {after}");
        assert!(after <= TARGET, "行が窓に残っていること");
        assert!(
            focused_in_input(),
            "先へ動いても入力欄にフォーカスが残ること"
        );
        assert_eq!(
            builds.borrow()[&TARGET],
            built,
            "残る行は組み立て直さないこと"
        );

        // 手前へ戻しても同じ。
        list.scroll_to_row(before + 1);
        let back = in_order("手前へ戻したあと");
        assert!(back < after, "窓が戻っていること: {after} -> {back}");
        assert!(
            focused_in_input(),
            "手前へ動いても入力欄にフォーカスが残ること"
        );
        assert_eq!(
            builds.borrow()[&TARGET],
            built,
            "残る行は組み立て直さないこと"
        );

        // 残る行の押した場所は、窓が動いても同じ行を指す。
        list_rows(&list)
            .iter()
            .find(|row| row.text_content().as_deref() == Some(format!("行 {TARGET}").as_str()))
            .expect("残った行")
            .click();
        assert_eq!(list.selection(), vec![TARGET], "押した行が選ばれること");

        // 組み立て直しの指示では、残る行も新しくする。
        list.refresh();
        assert_eq!(
            builds.borrow()[&TARGET],
            built + 1,
            "`refresh` は作り直すこと"
        );
        Ok(())
    });
}

/// Going to or from a height set replaces the `<ul>`, whose scroll position starts at 0.
/// The rows mean the same as before, so the position carries over and its rows are built.
#[wasm_bindgen_test]
fn list_row_height_keeps_the_scroll_position() {
    with_ui(|ui| {
        const ROWS: usize = 5_000;
        const TOP: i32 = 3_000;
        let (list, _mounted) = mounted_list(ui)?;
        list.set_items(&ListItem::list(
            (0..ROWS).map(|index| format!("行 {index}")),
        ));
        list_scroller(&list).set_scroll_top(TOP);

        list.set_row_height(40.0);
        let top = list_scroller(&list).scroll_top();
        assert!((top - TOP).abs() <= 1, "位置を引き継ぐこと: {top}");
        // 3,000 / 40 で 75 行目が見えている。
        let shown = list_rows(&list)
            .iter()
            .any(|row| row.text_content().as_deref() == Some("行 75"));
        assert!(shown, "その位置の行が組み立てられること");

        list.set_row_height(0.0);
        let top = list_scroller(&list).scroll_top();
        assert!((top - TOP).abs() <= 1, "指定を外しても引き継ぐこと: {top}");
        Ok(())
    });
}

/// An `Auto` height is as tall as all the rows, so every row is built at its own height.
/// Only a height the app limited makes the list build what is on screen.
#[wasm_bindgen_test]
fn list_auto_height_builds_every_row() {
    with_ui(|ui| {
        const ROWS: usize = 300;
        let items: Vec<ListItem> = (0..ROWS)
            .map(|index| match index % 2 {
                0 => ListItem::new(format!("行 {index}")),
                _ => ListItem::new(format!("行 {index}")).detail("補助の文字"),
            })
            .collect();
        let list = ui.list()?;
        let _mounted = Mounted::new(&list);
        list.set_items(&items);
        let rows = list_rows(&list);
        assert_eq!(rows.len(), ROWS, "Auto の高さでは全行を組み立てること");
        let height = |row: &Element| row.get_bounding_client_rect().height();
        assert!(
            height(&rows[1]) > height(&rows[0]),
            "行ごとの高さのままであること: {} / {}",
            height(&rows[0]),
            height(&rows[1])
        );

        // 指定を付けると絞り、外すと全行へ戻る。
        list.set_sizing(Sizing::fixed(240.0, 200.0));
        let built = list_rows(&list).len();
        assert!(built < 100, "絞られること: {built} 行");
        list.set_sizing(Sizing::AUTO);
        assert_eq!(list_rows(&list).len(), ROWS, "指定を外すと全行へ戻ること");
        Ok(())
    });
}

/// A list placed after it was filled learns its size only then. An `Auto` height goes from
/// the first rows to every row, and a height given before placing never builds them all.
#[wasm_bindgen_test]
async fn list_auto_height_filled_before_it_is_placed_builds_every_row() {
    const ROWS: usize = 300;
    let mut kept = None;
    with_ui(|ui| {
        let list = ui.list()?;
        list.set_items(&ListItem::list(
            (0..ROWS).map(|index| format!("行 {index}")),
        ));
        assert_eq!(
            list_rows(&list).len(),
            ROW_WINDOW_THRESHOLD,
            "大きさが分かるまでは先頭だけを組み立てる"
        );
        kept = Some(list);
        Ok(())
    });
    let list = kept.expect("リスト");
    let _mounted = Mounted::new(&list);
    next_frames().await;
    assert_eq!(list_rows(&list).len(), ROWS, "全行を組み立てること");
}

/// A row that cannot be built leaves the rows already there in the list's hands: they
/// still answer clicks, and the next build does not line them up twice.
#[wasm_bindgen_test]
async fn list_keeps_its_rows_when_a_row_fails_to_build() {
    const ROWS: usize = 5_000;
    const BREAK: &str = "const create = document.createElement;
         document.createElement = function (tag, ...rest) {
           if (tag === 'li') throw new Error('li を作れない');
           return create.call(this, tag, ...rest);
         };";
    const REPAIR: &str = "delete document.createElement;";
    let run = |code: &str| {
        js_sys::Function::new_no_args(code)
            .call0(&wasm_bindgen::JsValue::NULL)
            .expect("スクリプトの実行");
    };
    let mut kept = None;
    with_ui(|ui| {
        let list = ui.list()?;
        list.set_sizing(Sizing::fixed(240.0, 200.0));
        list.set_items(&ListItem::list(
            (0..ROWS).map(|index| format!("行 {index}")),
        ));
        kept = Some(list);
        Ok(())
    });
    let list = kept.expect("リスト");
    let _mounted = Mounted::new(&list);
    next_frames().await;
    let height = list.row_height();
    let scroll_to = |row: f64| list_scroller(&list).set_scroll_top((row * height) as i32);

    // 窓を動かす間だけ `<li>` を作れなくする。前の窓と重なる行は残る。
    run(BREAK);
    scroll_to(15.0);
    next_frames().await;
    run(REPAIR);

    let row = list_rows(&list)
        .into_iter()
        .find(|row| row.text_content().as_deref() == Some("行 10"))
        .expect("窓に残る行");
    row.click();
    assert_eq!(list.selection(), vec![10], "残った行のクリックが届くこと");

    let numbers = || -> Vec<usize> {
        list_rows(&list)
            .iter()
            .map(|row| {
                let text = row.text_content().expect("行の文字");
                text.trim_start_matches("行 ").parse().expect("行の番号")
            })
            .collect()
    };
    scroll_to(30.0);
    next_frames().await;
    let built = numbers();
    assert!(built.contains(&30), "次の窓を組み立てること: {built:?}");
    assert!(
        built.windows(2).all(|pair| pair[0] + 1 == pair[1]),
        "行が二重に並ばないこと: {built:?}"
    );

    // 窓が動かなくても、次の機会に欠けた行を組み立てる。
    run(BREAK);
    scroll_to(45.0);
    next_frames().await;
    run(REPAIR);
    let built = numbers();
    let missing = built.last().expect("残った行") + 1;
    assert!(built.contains(&45), "前の窓と重なる行は残ること: {built:?}");
    let scroller = list_scroller(&list);
    scroller.set_scroll_top(scroller.scroll_top() + 1);
    next_frames().await;
    let built = numbers();
    assert!(
        built.contains(&missing),
        "欠けた行を組み立てること: {built:?}"
    );
    assert!(
        built.windows(2).all(|pair| pair[0] + 1 == pair[1]),
        "行が並ぶこと: {built:?}"
    );
}

/// A `<ul>` has to do what a `<select>` gives for free: paging, selecting everything, and
/// jumping to a row by typing.
#[wasm_bindgen_test]
fn list_with_many_rows_keeps_the_keys_of_a_select() {
    with_ui(|ui| {
        const ROWS: usize = 5_000;
        let (list, _mounted) = mounted_list(ui)?;
        list.set_selection_mode(SelectionMode::Multiple);
        let mut names: Vec<String> = (0..ROWS).map(|index| format!("行 {index}")).collect();
        names[3_000] = "Apple".to_string();
        names[4_000] = "Apricot".to_string();
        list.set_items(&ListItem::list(names));
        let scroller = list_scroller(&list);
        let press = |key: &str| press_shortcut(scroller.as_ref(), key, false, false, false);

        assert!(press("PageDown"), "処理したキーは既定の動作を止める");
        let start = list.selection()[0];
        assert!(press("PageDown"));
        let page = list.selection()[0] - start;
        assert!(page > 1, "1 ページ分動くこと: {page}");
        assert_eq!(list.selection(), vec![start + page]);
        assert!(press("PageUp"));
        assert_eq!(list.selection(), vec![start]);
        // Shift で範囲が伸びる。
        assert!(press_shortcut(
            scroller.as_ref(),
            "PageDown",
            false,
            true,
            false
        ));
        assert_eq!(list.selection().len(), page + 1);
        // 端で止まる。
        press("End");
        press("PageDown");
        assert_eq!(list.selection(), vec![ROWS - 1]);

        // 修飾キーが付いたらブラウザの操作 (タブの切り替えなど) なので、奪わない。
        for key in ["PageDown", "PageUp"] {
            assert!(
                !press_shortcut(scroller.as_ref(), key, true, false, false),
                "Ctrl"
            );
            assert!(
                !press_shortcut(scroller.as_ref(), key, false, false, true),
                "Alt"
            );
            let init = KeyboardEventInit::new();
            init.set_key(key);
            init.set_bubbles(true);
            init.set_cancelable(true);
            init.set_meta_key(true);
            let event = KeyboardEvent::new_with_keyboard_event_init_dict("keydown", &init)
                .expect("キーイベントの生成");
            assert!(
                scroller.dispatch_event(&event).expect("イベントの配送"),
                "Meta"
            );
        }
        assert_eq!(list.selection(), vec![ROWS - 1], "選択も動かさない");

        // 全選択は窓の外まで届き、位置は動かさない。
        let top = scroller.scroll_top();
        assert!(press_shortcut(scroller.as_ref(), "a", true, false, false));
        assert_eq!(list.selection().len(), ROWS);
        assert_eq!(scroller.scroll_top(), top);

        // 文字で飛ぶ。
        press("Home");
        assert!(press("a"));
        assert_eq!(list.selection(), vec![3_000], "打った文字で始まる行へ");
        assert!(press("p"));
        assert_eq!(list.selection(), vec![3_000], "続けて打つと今の行のまま");
        assert!(press("r"));
        assert_eq!(list.selection(), vec![4_000], "打ち足すと絞られる");
        assert!(!press("z"), "当たらなければ何もしない");
        assert_eq!(list.selection(), vec![4_000]);
        Ok(())
    });
}

/// Ctrl (⌘) moves only the row the keyboard points at, as on the other platforms, so rows
/// can be picked one by one with Space.
#[wasm_bindgen_test]
fn list_ctrl_moves_only_the_current_row() {
    with_ui(|ui| {
        const ROWS: usize = 5_000;
        let (list, _mounted) = mounted_list(ui)?;
        list.set_selection_mode(SelectionMode::Multiple);
        list.set_rows(
            &(0..ROWS)
                .map(|index| {
                    let row = ListRow::new(&ui.label(&format!("行 {index}"))?);
                    Ok(row.selectable(index != 12))
                })
                .collect::<Result<Vec<_>>>()?,
        );
        let scroller = list_scroller(&list);
        let press = |key: &str| press_shortcut(scroller.as_ref(), key, false, false, false);
        let ctrl = |key: &str| press_shortcut(scroller.as_ref(), key, true, false, false);
        let current = || {
            let id = scroller
                .get_attribute("aria-activedescendant")
                .expect("いまの行");
            web_sys::window()
                .expect("window")
                .document()
                .expect("document")
                .get_element_by_id(&id)
                .expect("いまの行の要素")
                .text_content()
                .expect("行の文字")
        };
        let notified = Rc::new(Cell::new(0));
        list.on_select({
            let notified = notified.clone();
            move |_| notified.set(notified.get() + 1)
        });

        press("Home");
        press("ArrowDown");
        assert_eq!(list.selection(), vec![1]);
        notified.set(0);

        assert!(ctrl("ArrowDown"), "処理したキーは既定の動作を止める");
        assert_eq!(list.selection(), vec![1], "選択は変わらない");
        assert_eq!(current(), "行 2", "いまの行だけが動く");
        let rows = list_rows(&list);
        let outline = |row: usize| {
            web_sys::window()
                .expect("window")
                .get_computed_style(&rows[row])
                .expect("スタイル")
                .expect("スタイル")
                .get_property_value("outline-style")
                .expect("outline-style")
        };
        assert_ne!(outline(2), "none", "いまの行が見えること");
        assert_eq!(outline(1), "none", "前の行には残らないこと");
        assert_eq!(notified.get(), 0, "通知しない");

        // Space で足せる。
        press(" ");
        assert_eq!(list.selection(), vec![1, 2]);
        ctrl("ArrowUp");
        ctrl("ArrowUp");
        assert_eq!(current(), "行 0");
        assert_eq!(list.selection(), vec![1, 2]);

        // 選べない行にも止まる。その上の Space は何もしない。
        for _ in 0..12 {
            ctrl("ArrowDown");
        }
        assert_eq!(current(), "行 12");
        notified.set(0);
        press(" ");
        assert_eq!(list.selection(), vec![1, 2], "選べない行は足さない");
        assert_eq!(notified.get(), 0);
        // 次の矢印は、そこから選べる行へ。
        press("ArrowDown");
        assert_eq!(list.selection(), vec![13]);

        // 窓の外の端まで動いても、選択はそのまま。
        ctrl("End");
        assert_eq!(current(), "行 4999");
        assert!(is_within(&scroller, &list_rows(&list).pop().expect("行")));
        assert_eq!(list.selection(), vec![13]);
        ctrl("Home");
        assert_eq!(current(), "行 0");
        assert_eq!(list.selection(), vec![13]);

        // Shift もいっしょなら範囲を選ぶ。
        press("Home");
        assert!(press_shortcut(
            scroller.as_ref(),
            "ArrowDown",
            true,
            true,
            false
        ));
        assert_eq!(list.selection(), vec![0, 1]);

        // 単一選択には足す手段が無いので、これまでどおり選択が動く。
        list.set_selection_mode(SelectionMode::Single);
        press("Home");
        ctrl("ArrowDown");
        assert_eq!(list.selection(), vec![1]);
        Ok(())
    });
}

/// Rows of plain text leave the `<select>` past the threshold, and Ctrl keeps the selection
/// there too.
#[wasm_bindgen_test]
fn list_ctrl_keeps_the_selection_of_plain_text_rows() {
    with_ui(|ui| {
        let (list, _mounted) = mounted_list(ui)?;
        list.set_selection_mode(SelectionMode::Multiple);
        list.set_items(&ListItem::list(
            (0..=ROW_WINDOW_THRESHOLD).map(|index| format!("行 {index}")),
        ));
        assert!(list.native_select().is_none(), "<ul> になっていること");
        list.set_selection(&[1, 3, 150]);
        let scroller = list_scroller(&list);
        for key in ["ArrowDown", "ArrowUp", "Home", "End"] {
            assert!(press_shortcut(scroller.as_ref(), key, true, false, false));
            assert_eq!(list.selection(), vec![1, 3, 150], "Ctrl + {key}");
        }
        Ok(())
    });
}

/// What has been typed is about the rows it was typed on.
#[wasm_bindgen_test]
fn list_forgets_what_was_typed_when_the_rows_change() {
    with_ui(|ui| {
        let (list, _mounted) = mounted_list(ui)?;
        let many = |first: &str| {
            let mut names: Vec<String> = (0..1_000).map(|index| format!("行 {index}")).collect();
            names[500] = first.to_string();
            ListItem::list(names)
        };
        list.set_items(&many("Apple"));
        let scroller = list_scroller(&list);
        assert!(press_shortcut(scroller.as_ref(), "a", false, false, false));
        assert_eq!(list.selection(), vec![500]);

        list.set_items(&many("Banana"));
        let scroller = list_scroller(&list);
        assert!(
            press_shortcut(scroller.as_ref(), "b", false, false, false),
            "新しい行を探すこと"
        );
        assert_eq!(list.selection(), vec![500]);
        Ok(())
    });
}

/// When a row with the focus inside leaves the window, the focus goes to the list, so the
/// keys still reach something.
#[wasm_bindgen_test]
async fn list_takes_the_focus_of_a_row_that_leaves_the_window() {
    let mut kept = None;
    with_ui(|ui| {
        let list = ui.list()?;
        list.set_sizing(Sizing::fixed(240.0, 200.0));
        let ui = ui.clone();
        list.set_row_builder(5_000, move |_| Ok(ListRow::new(&ui.text_input("")?)));
        kept = Some(list);
        Ok(())
    });
    let list = kept.expect("リスト");
    let _mounted = Mounted::new(&list);
    next_frames().await;
    let document = web_sys::window()
        .expect("window")
        .document()
        .expect("document");
    let input: HtmlElement = list_rows(&list)[1]
        .query_selector("input")
        .expect("検索")
        .expect("行の入力欄")
        .unchecked_into();
    input.focus().expect("フォーカス");
    let element: Element = input.clone().into();
    assert_eq!(document.active_element(), Some(element));

    // WebKit はフォーカスした要素を見える位置へ送る処理を遅らせるので、終わるのを待つ。
    next_frames().await;
    let scroller = list_scroller(&list);
    scroller.set_scroll_top((2_000.0 * list.row_height()) as i32);
    next_frames().await;
    assert!(!input.is_connected(), "入力欄の行が窓から出ていること");
    let element: Element = scroller.clone().into();
    assert_eq!(document.active_element(), Some(element), "リストへ移ること");
}

/// A row is discarded when it leaves the window, and what it said goes on counting.
#[wasm_bindgen_test]
async fn list_remembers_rows_that_cannot_be_selected() {
    const ROWS: usize = 5_000;
    const HEADING: usize = 2;
    let mut kept = None;
    with_ui(|ui| {
        let list = ui.list()?;
        list.set_sizing(Sizing::fixed(240.0, 200.0));
        list.set_selection_mode(SelectionMode::Multiple);
        let ui = ui.clone();
        list.set_row_builder(ROWS, move |index| {
            let row = ListRow::new(&ui.label(&index.to_string())?);
            Ok(row.selectable(index != HEADING))
        });
        kept = Some(list);
        Ok(())
    });
    let list = kept.expect("リスト");
    let _mounted = Mounted::new(&list);
    next_frames().await;
    list_scroller(&list).set_scroll_top((2_000.0 * list.row_height()) as i32);
    next_frames().await;
    assert!(
        !list_rows(&list)
            .iter()
            .any(|row| row.text_content().as_deref() == Some("2")),
        "見出しの行が窓から出ていること"
    );

    list.set_selection(&[HEADING, HEADING + 1]);
    assert_eq!(list.selection(), vec![HEADING + 1], "窓の外でも選べない");

    list.refresh();
    list.set_selection(&[HEADING]);
    assert_eq!(
        list.selection(),
        vec![HEADING],
        "refresh で答えを忘れること"
    );
}

/// A `refresh` from inside the builder makes the build under way start over, so no row keeps
/// the old contents, and the list stays where it was.
#[wasm_bindgen_test]
async fn list_refresh_inside_the_builder_starts_over() {
    let version = Rc::new(Cell::new(1));
    let refresh_once = Rc::new(Cell::new(false));
    let mut kept = None;
    with_ui(|ui| {
        let list = ui.list()?;
        list.set_sizing(Sizing::fixed(240.0, 200.0));
        let inside = list.downgrade();
        let version = version.clone();
        let refresh_once = refresh_once.clone();
        let ui = ui.clone();
        list.set_row_builder(1_000, move |index| {
            let built_from = version.get();
            if refresh_once.replace(false) {
                version.set(2);
                inside.upgrade().expect("リスト").refresh();
            }
            Ok(ListRow::new(&ui.label(&format!("{built_from}:{index}"))?))
        });
        kept = Some(list);
        Ok(())
    });
    let list = kept.expect("リスト");
    let _mounted = Mounted::new(&list);
    next_frames().await;
    list_scroller(&list).set_scroll_top(1_000);
    next_frames().await;

    refresh_once.set(true);
    list.refresh();
    let top = list_scroller(&list).scroll_top();
    assert!((top - 1_000).abs() <= 1, "位置を保つこと: {top}");
    let rows = list_rows(&list);
    assert!(!rows.is_empty(), "行があること");
    for row in rows {
        let text = row.text_content().unwrap_or_default();
        assert!(text.starts_with("2:"), "古い内容の行が残らないこと: {text}");
    }
}

/// Replacing the rows keeps the scroll position, as on the other platforms: the elements are
/// new, but the list is not.
#[wasm_bindgen_test]
fn list_replacing_the_rows_keeps_the_scroll_position() {
    with_ui(|ui| {
        const TOP: i32 = 3_000;
        let (list, _mounted) = mounted_list(ui)?;
        let items = |word: &str| ListItem::list((0..5_000).map(|index| format!("{word} {index}")));
        list.set_items(&items("行"));
        list_scroller(&list).set_scroll_top(TOP);

        list.set_items(&items("新"));
        let top = list_scroller(&list).scroll_top();
        assert!((top - TOP).abs() <= 1, "set_items で位置を保つこと: {top}");
        let number = TOP as f64 / list.row_height();
        let row = format!("新 {}", number.floor() as usize);
        assert!(
            list_rows(&list)
                .iter()
                .any(|built| built.text_content().as_deref() == Some(row.as_str())),
            "その位置の行を組み立てること: {row}"
        );

        let ui = ui.clone();
        list.set_row_builder(5_000, move |index| {
            Ok(ListRow::new(&ui.label(&index.to_string())?))
        });
        let top = list_scroller(&list).scroll_top();
        assert!(
            (top - TOP).abs() <= 1,
            "set_row_builder で位置を保つこと: {top}"
        );

        // 行が減れば、ブラウザが範囲の中へ収める。
        list.set_items(&items("短")[..300]);
        let scroller = list_scroller(&list);
        assert!(scroller.scroll_top() <= scroller.scroll_height());
        assert!(!list_rows(&list).is_empty(), "行があること");
        Ok(())
    });
}

/// A hidden list cannot scroll, and it has not measured its rows: it goes there once it can.
#[wasm_bindgen_test]
async fn list_scroll_to_row_waits_until_it_can_scroll() {
    let mut kept = None;
    with_ui(|ui| {
        let list = ui.list()?;
        list.set_sizing(Sizing::fixed(240.0, 200.0));
        list.set_items(&ListItem::list(
            (0..5_000).map(|index| format!("行 {index}")),
        ));
        list.scroll_to_row(1_000);
        kept = Some(list);
        Ok(())
    });
    let list = kept.expect("リスト");
    let _mounted = Mounted::new(&list);
    next_frames().await;
    let row = list_rows(&list)
        .into_iter()
        .find(|row| row.text_content().as_deref() == Some("行 1000"))
        .expect("指した行が組み立てられること");
    assert!(
        is_within(&list_scroller(&list), &row),
        "指した行が見えること"
    );
}

/// With no rows there is no height, whatever the last rows measured.
#[wasm_bindgen_test]
fn list_without_rows_has_no_row_height() {
    with_ui(|ui| {
        let (list, _mounted) = mounted_list(ui)?;
        list.set_items(&ListItem::list(
            (0..1_000).map(|index| format!("行 {index}")),
        ));
        assert!(list.row_height() > 0.0);
        list.set_items(&[]);
        assert_eq!(list.row_height(), 0.0);
        list.set_row_height(30.0);
        assert_eq!(list.row_height(), 30.0, "指定はそのまま返すこと");
        Ok(())
    });
}

/// The height set is a minimum. A row that needs more grows, so the spacers and scrolling
/// must use the real height rather than the one set.
#[wasm_bindgen_test]
fn list_rows_taller_than_the_height_set_keep_the_window_right() {
    with_ui(|ui| {
        const ROWS: usize = 5_000;
        let items: Vec<ListItem> = (0..ROWS)
            .map(|index| ListItem::new(format!("行 {index}")).detail("補助の文字"))
            .collect();
        let (list, _mounted) = mounted_list(ui)?;
        list.set_row_height(10.0);
        list.set_items(&items);
        let height = list.row_height();
        assert!(height > 10.0, "中身に合わせて伸びること: {height}");
        for row in list_rows(&list) {
            let measured = row.get_bounding_client_rect().height();
            assert!(
                (measured - height).abs() < 0.5,
                "どの行も同じ高さになること: {measured} / {height}"
            );
        }
        let scroller = list_scroller(&list);
        let expected = height * ROWS as f64;
        assert!(
            (f64::from(scroller.scroll_height()) - expected).abs() < 2.0,
            "スクロールの範囲が実際の高さの全行分であること: {} / {expected}",
            scroller.scroll_height()
        );

        list.scroll_to_row(4_000);
        let target = list_rows(&list)
            .into_iter()
            .find(|row| {
                row.text_content()
                    .is_some_and(|text| text.starts_with("行 4000"))
            })
            .expect("指定した行が組み立てられていること");
        assert!(is_within(&scroller, &target), "指定した行が見えること");

        // 指定より低い行だけなら、指定のとおり。
        list.set_row_height(100.0);
        assert_eq!(list.row_height(), 100.0);
        Ok(())
    });
}

/// Changing the row height moves where every row is, so the window must follow even when
/// the scroll position stays the same. Otherwise only spacer is left on screen.
#[wasm_bindgen_test]
fn list_row_height_change_keeps_rows_on_screen() {
    with_ui(|ui| {
        const ROWS: usize = 5_000;
        let (list, _mounted) = mounted_list(ui)?;
        list.set_items(&ListItem::list(
            (0..ROWS).map(|index| format!("行 {index}")),
        ));
        list.set_row_height(40.0);
        list.scroll_to_row(3_000);
        let scroller = list_scroller(&list);
        let rows_on_screen = || {
            let view = scroller.get_bounding_client_rect();
            list_rows(&list)
                .iter()
                .filter(|row| {
                    let rect = row.get_bounding_client_rect();
                    rect.bottom() > view.top() && rect.top() < view.bottom()
                })
                .count()
        };
        assert!(rows_on_screen() > 0, "送った先に行があること");
        for height in [90.0, 120.0, 60.0] {
            list.set_row_height(height);
            assert!(
                rows_on_screen() > 0,
                "高さ {height} にしても画面に行があること (位置 {})",
                scroller.scroll_top()
            );
        }
        Ok(())
    });
}

/// A list given its rows before it is placed in the document has no sizes yet. It
/// measures and narrows its rows once it gets a size.
#[wasm_bindgen_test]
async fn list_filled_before_it_is_placed_narrows_its_rows() {
    const ROWS: usize = 20_000;
    let mut kept = None;
    with_ui(|ui| {
        let list = ui.list()?;
        list.set_sizing(Sizing::fixed(240.0, 200.0));
        list.set_items(&ListItem::list(
            (0..ROWS).map(|index| format!("行 {index}")),
        ));
        assert_eq!(
            list_rows(&list).len(),
            ROW_WINDOW_THRESHOLD,
            "大きさが分かるまでは先頭だけを組み立てる"
        );
        kept = Some(list);
        Ok(())
    });
    let list = kept.expect("リスト");
    let _mounted = Mounted::new(&list);
    next_frames().await;
    let rows = list_rows(&list).len();
    assert!(rows < 100, "大きさが分かったら絞り直すこと: {rows} 行");
    let height = list.row_height();
    assert!(height > 0.0);
    let scroller = list_scroller(&list);
    assert!(
        (f64::from(scroller.scroll_height()) - height * ROWS as f64).abs() < 2.0,
        "全行分の高さになること"
    );

    // スクロールの通知で窓が動く。
    scroller.set_scroll_top((height * 10_000.0) as i32);
    next_frames().await;
    let shown = list_rows(&list)
        .iter()
        .any(|row| row.text_content().as_deref() == Some("行 10000"));
    assert!(shown, "スクロールした先の行が組み立てられること");
}

#[wasm_bindgen_test]
fn list_scrolls_a_row_into_view() {
    with_ui(|ui| {
        let labels: Vec<String> = (0..100).map(|i| format!("行 {i}")).collect();
        // 文字だけなら `<select size>`、ウィジェットの行なら `role="listbox"`。
        for widget_rows in [false, true] {
            let list = ui.list()?;
            list.set_sizing(Sizing::fixed(160.0, 200.0));
            if widget_rows {
                let rows: Vec<ListRow> = labels
                    .iter()
                    .map(|label| ui.label(label).map(|l| ListRow::new(&l)))
                    .collect::<Result<_>>()?;
                list.set_rows(&rows);
            } else {
                list.set_items(&ListItem::list(labels.iter().map(String::as_str)));
            }
            let mounted = Mounted::new(&list);
            let scroller = mounted
                .0
                .query_selector("select, [role=listbox]")
                .expect("検索")
                .expect("スクロールする要素");
            let row = |index: usize| -> Element {
                scroller
                    .query_selector_all("option, [role=option]")
                    .expect("行")
                    .item(index as u32)
                    .expect("行がある")
                    .unchecked_into()
            };
            list.scroll_to_row(80);
            assert!(
                is_within(&scroller, &row(80)),
                "80 行目が見える (widget_rows={widget_rows})"
            );
            let top = scroller.scroll_top();
            list.scroll_to_row(79);
            assert_eq!(scroller.scroll_top(), top, "見えていれば動かさない");
            assert!(list.selected().is_none(), "選択は変わらない");
        }
        Ok(())
    });
}

#[wasm_bindgen_test]
fn table_scrolls_to_a_row_it_has_not_built_yet() {
    with_ui(|ui| {
        let table = ui.table()?;
        table.set_columns(&[TableColumn::new("番号")]);
        let rows: Vec<String> = (0..20_000).map(|i| i.to_string()).collect();
        table.set_rows(&TableRow::list(rows.iter().map(|r| [r.as_str()])));
        table.set_sizing(Sizing::fixed(200.0, 240.0));
        let mounted = Mounted::new(&table);
        table.scroll_to_row(15_000);
        let built: Vec<usize> = table_rows(&table).iter().map(table_row_index).collect();
        assert!(
            built.contains(&15_000),
            "送った先の行を組み立てる: {built:?}"
        );
        let _ = mounted;
        Ok(())
    });
}

#[wasm_bindgen_test]
fn tree_opens_ancestors_and_scrolls_to_an_item() {
    with_ui(|ui| {
        let tree = ui.tree()?;
        let labels: Vec<String> = (0..100).map(|i| format!("項目 {i}")).collect();
        tree.set_items(&[naui_core::TreeItem::new("上")
            .children(naui_core::TreeItem::list(labels.iter().map(String::as_str)))]);
        tree.set_sizing(Sizing::fixed(200.0, 200.0));
        let mounted = Mounted::new(&tree);
        let expanded = Rc::new(Cell::new(0));
        tree.on_expand({
            let expanded = expanded.clone();
            move |_, _| expanded.set(expanded.get() + 1)
        });
        tree.scroll_to_item(&[0, 70]);
        assert!(tree.is_expanded(&[0]), "祖先を開く");
        assert_eq!(expanded.get(), 0, "開閉は通知しない");
        let item = mounted
            .0
            .query_selector_all("[role=treeitem]")
            .expect("項目")
            .item(71)
            .expect("71 番目の項目")
            .unchecked_into::<Element>();
        assert!(is_within(&mounted.0, &item), "項目が見える");
        Ok(())
    });
}

/// The tree used by the multiple selection tests: src (two leaves), docs (guide >
/// intro.md) and a disabled target (debug).
fn multi_tree() -> Vec<naui_core::TreeItem> {
    use naui_core::TreeItem;
    vec![
        TreeItem::new("src")
            .expanded(true)
            .children([TreeItem::new("main.rs"), TreeItem::new("lib.rs")]),
        TreeItem::new("docs")
            .expanded(true)
            .child(TreeItem::new("guide").child(TreeItem::new("intro.md"))),
        TreeItem::new("target")
            .enabled(false)
            .child(TreeItem::new("debug")),
    ]
}

/// The row (the clickable line) of the tree item whose label is `label`.
fn tree_row(root: &Element, label: &str) -> Element {
    let items = root.query_selector_all("[role=treeitem]").expect("項目");
    (0..items.length())
        .filter_map(|i| items.item(i))
        .map(|node| node.unchecked_into::<Element>())
        .filter_map(|item| item.first_element_child())
        .find(|row| row.text_content().is_some_and(|text| text.ends_with(label)))
        .unwrap_or_else(|| panic!("「{label}」の行"))
}

/// Clicks a tree row with ⌘ / Ctrl or Shift held, as the user does.
fn click_tree_row(root: &Element, label: &str, ctrl: bool, shift: bool) {
    let init = MouseEventInit::new();
    init.set_bubbles(true);
    init.set_ctrl_key(ctrl);
    init.set_shift_key(shift);
    let event = MouseEvent::new_with_mouse_event_init_dict("click", &init).expect("イベント");
    tree_row(root, label).dispatch_event(&event).expect("配送");
}

/// The labels of the items marked `aria-selected="true"`, in the order of the tree.
fn tree_selected_labels(root: &Element) -> Vec<String> {
    let items = root
        .query_selector_all("[role=treeitem][aria-selected=true]")
        .expect("項目");
    (0..items.length())
        .filter_map(|i| items.item(i))
        .map(|node| node.unchecked_into::<Element>())
        .filter_map(|item| {
            item.first_element_child()?
                .last_element_child()?
                .text_content()
        })
        .collect()
}

#[wasm_bindgen_test]
fn tree_selects_several_items_with_modifier_clicks() {
    with_ui(|ui| {
        let tree = ui.tree()?;
        tree.set_items(&multi_tree());
        let mounted = Mounted::new(&tree);
        let root = &mounted.0;
        assert_eq!(
            tree.selection_mode(),
            SelectionMode::Single,
            "既定は単一選択"
        );
        assert_eq!(root.get_attribute("aria-multiselectable"), None);

        tree.set_selection_mode(SelectionMode::Multiple);
        assert_eq!(
            root.get_attribute("aria-multiselectable").as_deref(),
            Some("true")
        );
        let seen = Rc::new(RefCell::new(Vec::<Vec<usize>>::new()));
        tree.on_select({
            let seen = seen.clone();
            move |path| seen.borrow_mut().push(path.to_vec())
        });

        // ふつうのクリックは 1 つだけ選ぶ。Ctrl で足し、Shift で範囲を選ぶ。
        click_tree_row(root, "main.rs", false, false);
        click_tree_row(root, "docs", true, false);
        assert_eq!(tree.selection(), vec![vec![0, 0], vec![1]]);
        click_tree_row(root, "guide", false, true);
        assert_eq!(
            tree.selection(),
            vec![vec![1], vec![1, 0]],
            "Shift は起点 (最後に Ctrl で押した docs) から、見えている項目を選ぶ"
        );
        assert_eq!(tree_selected_labels(root), vec!["docs", "guide"]);
        // 通知は先頭の 1 つ。
        assert_eq!(*seen.borrow(), vec![vec![0, 0], vec![0, 0], vec![1]]);

        // 枝を選んでも、子は選ばれない。Ctrl で外せる。
        click_tree_row(root, "src", true, false);
        assert_eq!(tree.selection(), vec![vec![0], vec![1], vec![1, 0]]);
        click_tree_row(root, "docs", true, false);
        assert_eq!(tree.selection(), vec![vec![0], vec![1, 0]]);
        assert_eq!(tree.selected(), Some(vec![0]));

        // 閉じた枝の中の選択は覚えていて、Ctrl で足しても残る。
        tree.collapse(&[1]);
        assert_eq!(tree.selection(), vec![vec![0], vec![1, 0]]);
        click_tree_row(root, "main.rs", true, false);
        assert_eq!(tree.selection(), vec![vec![0], vec![0, 0], vec![1, 0]]);
        tree.expand(&[1]);
        assert_eq!(tree_selected_labels(root), vec!["src", "main.rs", "guide"]);
        // ふつうのクリックは、隠れた選択も含めて置き換える。
        tree.collapse(&[1]);
        click_tree_row(root, "lib.rs", false, false);
        assert_eq!(tree.selection(), vec![vec![0, 1]]);

        // 選べない枝は、クリックしても選ばれない。
        click_tree_row(root, "target", true, false);
        assert_eq!(tree.selection(), vec![vec![0, 1]]);

        // 単一選択へ戻すと選択は外れ、通知しない。
        let notified = seen.borrow().len();
        tree.set_selection_mode(SelectionMode::Single);
        assert!(tree.selection().is_empty());
        assert_eq!(seen.borrow().len(), notified);
        click_tree_row(root, "main.rs", false, false);
        click_tree_row(root, "lib.rs", true, false);
        assert_eq!(
            tree.selection(),
            vec![vec![0, 1]],
            "単一選択では Ctrl も置き換える"
        );
        Ok(())
    });
}

#[wasm_bindgen_test]
fn tree_selection_from_code_is_normalized() {
    with_ui(|ui| {
        let tree = ui.tree()?;
        tree.set_items(&multi_tree());
        tree.collapse_all();
        let mounted = Mounted::new(&tree);
        let seen = Rc::new(RefCell::new(Vec::<Vec<usize>>::new()));
        tree.on_select({
            let seen = seen.clone();
            move |path| seen.borrow_mut().push(path.to_vec())
        });

        // 単一選択では、木に並ぶ順で最初の 1 つだけ。
        tree.set_selection(&[vec![1, 0, 0], vec![0, 1]]);
        assert_eq!(tree.selection(), vec![vec![0, 1]]);

        tree.set_selection_mode(SelectionMode::Multiple);
        tree.set_selection(&[vec![1, 0, 0], vec![2, 0], vec![0, 1], vec![9], vec![0, 1]]);
        assert_eq!(
            tree.selection(),
            vec![vec![0, 1], vec![1, 0, 0]],
            "選べない項目と無いパスを落とし、木に並ぶ順にそろえる"
        );
        assert!(
            tree.is_expanded(&[0]) && tree.is_expanded(&[1, 0]),
            "祖先を開く"
        );
        assert_eq!(tree_selected_labels(&mounted.0), vec!["lib.rs", "intro.md"]);
        assert!(seen.borrow().is_empty(), "set_selection は通知しない");

        tree.select_many(&[vec![1], vec![0]]);
        assert_eq!(tree.selection(), vec![vec![0], vec![1]]);
        assert_eq!(*seen.borrow(), vec![vec![0]], "select_many は 1 回通知する");
        tree.select(&[1, 0]);
        assert_eq!(
            tree.selection(),
            vec![vec![1, 0]],
            "select は 1 つに置き換える"
        );

        // 作り直すと外れる。
        tree.set_items(&multi_tree());
        assert!(tree.selection().is_empty());
        Ok(())
    });
}

#[wasm_bindgen_test]
fn tree_extends_the_selection_with_keys() {
    with_ui(|ui| {
        let tree = ui.tree()?;
        tree.set_items(&multi_tree());
        tree.set_selection_mode(SelectionMode::Multiple);
        let mounted = Mounted::new(&tree);
        let root = &mounted.0;

        click_tree_row(root, "src", false, false);
        // Shift + ↓ は範囲を広げる。
        press_shortcut(root, "ArrowDown", false, true, false);
        press_shortcut(root, "ArrowDown", false, true, false);
        assert_eq!(tree.selection(), vec![vec![0], vec![0, 0], vec![0, 1]]);
        // Ctrl + ↓ は指す項目だけを動かし、Space で足す。
        press_shortcut(root, "ArrowDown", true, false, false);
        press_shortcut(root, "ArrowDown", true, false, false);
        assert_eq!(tree.selection(), vec![vec![0], vec![0, 0], vec![0, 1]]);
        press_shortcut(root, " ", false, false, false);
        assert_eq!(
            tree.selection(),
            vec![vec![0], vec![0, 0], vec![0, 1], vec![1, 0]]
        );
        press_shortcut(root, " ", false, false, false);
        assert_eq!(tree.selection(), vec![vec![0], vec![0, 0], vec![0, 1]]);
        // 矢印だけなら 1 つに戻る。
        press_shortcut(root, "ArrowUp", false, false, false);
        assert_eq!(tree.selection(), vec![vec![1]]);

        // Ctrl + A は見えている選べる項目を足す。閉じた枝の中の選択は残る。
        tree.set_selection(&[vec![1, 0, 0]]);
        tree.collapse(&[1, 0]);
        assert!(press_shortcut(root, "a", true, false, false));
        assert_eq!(
            tree.selection(),
            vec![
                vec![0],
                vec![0, 0],
                vec![0, 1],
                vec![1],
                vec![1, 0],
                vec![1, 0, 0]
            ]
        );
        Ok(())
    });
}

#[wasm_bindgen_test]
fn tree_keeps_a_single_selection_inside_a_collapsed_branch() {
    with_ui(|ui| {
        let tree = ui.tree()?;
        tree.set_items(&multi_tree());
        let mounted = Mounted::new(&tree);
        let seen = Rc::new(Cell::new(0));
        tree.on_select({
            let seen = seen.clone();
            move |_| seen.set(seen.get() + 1)
        });
        click_tree_row(&mounted.0, "lib.rs", false, false);
        tree.collapse(&[0]);
        assert_eq!(tree.selected(), Some(vec![0, 1]), "隠れても選んだまま");
        tree.expand(&[0]);
        assert_eq!(tree_selected_labels(&mounted.0), vec!["lib.rs"]);
        assert_eq!(seen.get(), 1, "開閉で選択の通知は起きない");
        Ok(())
    });
}

/// The `role="treeitem"` that holds the widget.
fn tree_item_of(widget: &dyn Widget) -> Element {
    widget
        .native_element()
        .closest("[role=treeitem]")
        .expect("検索")
        .expect("項目の中にあること")
}

/// The line (expander mark and content) of the tree item that holds the widget.
fn tree_line_of(widget: &dyn Widget) -> HtmlElement {
    tree_item_of(widget)
        .first_element_child()
        .expect("項目の行")
        .unchecked_into()
}

/// Items made from widgets (`TreeRow`) put the widget in the item, count, select and
/// expand as text items do, keep `selectable(false)` items undimmed with working
/// controls, and `set_items` turns them back into text.
#[wasm_bindgen_test]
fn tree_rows_hold_widgets() {
    with_ui(|ui| {
        let tree = ui.tree()?;
        let folder = ui.stack(Orientation::Vertical)?;
        let folder_name = ui.label("src")?;
        folder.append(&folder_name);
        folder.append(&ui.label("3 ファイル")?);
        let main_rs = ui.checkbox("main.rs")?;
        let lib_rs = ui.label("lib.rs")?;
        let locked = ui.button("ロック")?;
        let pressed = Rc::new(Cell::new(0));
        locked.on_click({
            let pressed = pressed.clone();
            move || pressed.set(pressed.get() + 1)
        });
        let inside_locked = ui.label("中身")?;
        tree.set_rows(&[
            TreeRow::new(&folder)
                .expanded(true)
                .children([TreeRow::new(&main_rs), TreeRow::new(&lib_rs)]),
            TreeRow::new(&locked)
                .selectable(false)
                .child(TreeRow::new(&inside_locked)),
        ]);
        tree.set_sizing(Sizing::fixed(260.0, 300.0));
        let mounted = Mounted::new(&tree);
        let root = &mounted.0;

        assert_eq!(tree.len(), 5, "子孫まで数えること");
        assert_eq!(
            root.query_selector_all("[role=treeitem]")
                .expect("項目")
                .length(),
            4,
            "閉じた枝の中の項目には要素を作らないこと"
        );
        assert!(
            tree.is_expanded(&[0]),
            "TreeRow::expanded のとおりに開くこと"
        );
        assert!(!tree.is_expanded(&[1]));
        for (widget, what) in [
            (&folder as &dyn Widget, "枝"),
            (&main_rs, "葉"),
            (&locked, "選べない枝"),
        ] {
            assert!(
                root.contains(Some(widget.native_element().as_ref())),
                "{what}の中身が項目に入ること"
            );
        }
        assert!(
            !root.contains(Some(inside_locked.native_element().as_ref())),
            "閉じた枝の中身は、開くまで入らないこと"
        );
        for (widget, level, position, siblings) in [
            (&folder as &dyn Widget, "1", "1", "2"),
            (&lib_rs, "2", "2", "2"),
            (&locked, "1", "2", "2"),
        ] {
            let item = tree_item_of(widget);
            let read = |name: &str| item.get_attribute(name).unwrap_or_default();
            assert_eq!(read("aria-level"), level, "深さを伝えること");
            assert_eq!(
                read("aria-posinset"),
                position,
                "兄弟の中の位置を伝えること"
            );
            assert_eq!(read("aria-setsize"), siblings, "兄弟の数を伝えること");
        }
        // 段付けは文字の項目と同じ。高さは中身に合わせる。
        let indent = |widget: &dyn Widget| computed(&tree_line_of(widget), "padding-left");
        assert_ne!(indent(&main_rs), indent(&folder), "子は段を下げること");
        let height = |widget: &dyn Widget| tree_line_of(widget).get_bounding_client_rect().height();
        assert!(
            height(&folder) > height(&lib_rs),
            "2 行の中身の行のほうが高いこと: {} / {}",
            height(&folder),
            height(&lib_rs)
        );
        assert!(
            height(&folder) >= folder.native_element().get_bounding_client_rect().height(),
            "中身が収まる高さであること"
        );

        // 選択と開閉は文字の項目と同じ。中身のラベルの上を押しても選べる。
        let seen = Rc::new(RefCell::new(Vec::<Vec<usize>>::new()));
        tree.on_select({
            let seen = seen.clone();
            move |path| seen.borrow_mut().push(path.to_vec())
        });
        lib_rs
            .native_element()
            .unchecked_into::<HtmlElement>()
            .click();
        assert_eq!(tree.selected(), Some(vec![0, 1]), "ラベルを押すと選ぶこと");
        assert_eq!(
            tree_item_of(&lib_rs)
                .get_attribute("aria-selected")
                .as_deref(),
            Some("true")
        );
        folder_name
            .native_element()
            .unchecked_into::<HtmlElement>()
            .click();
        assert_eq!(tree.selected(), Some(vec![0]));
        assert_eq!(*seen.borrow(), vec![vec![0, 1], vec![0]]);
        tree.collapse(&[0]);
        assert!(!tree.is_expanded(&[0]));
        assert_eq!(
            tree_item_of(&folder)
                .get_attribute("aria-expanded")
                .as_deref(),
            Some("false")
        );
        assert!(
            main_rs.native_element().get_bounding_client_rect().height() == 0.0,
            "閉じた枝の中身は見えないこと"
        );
        tree.expand(&[0]);
        assert!(tree.is_expanded(&[0]));

        // selectable(false) の項目とその子は選べない。
        tree.select(&[1]);
        assert_eq!(
            tree.selected(),
            None,
            "selectable(false) の項目は選べないこと"
        );
        tree.set_selected(&[1, 0]);
        assert_eq!(tree.selected(), None, "選べない項目の子も選べないこと");
        tree_line_of(&locked).click();
        assert_eq!(tree.selected(), None, "行を押しても選ばれないこと");
        // 淡くせず、中のコントロールは動く。
        let locked_item = tree_item_of(&locked);
        assert!(
            !locked_item.has_attribute("aria-disabled"),
            "無効と伝えないこと"
        );
        assert!(
            !locked_item.outer_html().contains("GrayText"),
            "淡い文字色を当てないこと"
        );
        assert!(
            !locked.native_element().has_attribute("disabled"),
            "中のボタンは有効なままであること"
        );
        locked
            .native_element()
            .unchecked_into::<HtmlElement>()
            .click();
        assert_eq!(pressed.get(), 1, "中のボタンは押せること");
        tree.expand(&[1]);
        assert!(tree.is_expanded(&[1]), "選べない枝も開けること");
        assert!(!tree_item_of(&inside_locked).has_attribute("aria-disabled"));

        // set_items で文字の項目に戻る。中身は木から外れる。
        tree.set_items(&[naui_core::TreeItem::new("文字")
            .expanded(true)
            .child(naui_core::TreeItem::new("子"))]);
        assert_eq!(tree.len(), 2);
        assert!(tree.selection().is_empty());
        for widget in [&folder as &dyn Widget, &main_rs, &locked] {
            assert!(
                !root.contains(Some(widget.native_element().as_ref())),
                "set_items のあとは中身が残らないこと"
            );
        }
        click_tree_row(root, "子", false, false);
        assert_eq!(tree.selected(), Some(vec![0, 0]));
        Ok(())
    });
}

/// A shape of `branches` branches holding `leaves` items each, all collapsed.
fn wide_tree(branches: usize, leaves: usize) -> Vec<naui_core::TreeItem> {
    (0..branches)
        .map(|branch| {
            naui_core::TreeItem::new(format!("枝 {branch}")).children(
                (0..leaves).map(|leaf| naui_core::TreeItem::new(format!("葉 {branch}-{leaf}"))),
            )
        })
        .collect()
}

fn page() -> web_sys::Document {
    web_sys::window()
        .and_then(|window| window.document())
        .expect("文書")
}

fn tree_items_built(root: &Element) -> u32 {
    root.query_selector_all("[role=treeitem]")
        .expect("項目")
        .length()
}

/// The item `aria-activedescendant` points at, which must be in the document.
fn tree_active_text(root: &Element) -> Option<String> {
    let id = root.get_attribute("aria-activedescendant")?;
    let item = page()
        .get_element_by_id(&id)
        .expect("指す項目が文書にあること");
    item.text_content()
}

/// `set_row_builder` is asked only for the rows on screen, and an item whose row was
/// never built can still be selected, scrolled to and expanded by its path.
#[wasm_bindgen_test]
fn tree_builds_only_the_rows_on_screen() {
    with_ui(|ui| {
        // Firefox の要素の高さは約 1,789 万 px までで、それを超える行へは送れない。
        // 全部開いてもそこに収まる行数にする。
        const BRANCHES: usize = 500;
        const LEAVES: usize = 1_000;
        let tree = ui.tree()?;
        tree.set_sizing(Sizing::fixed(300.0, 240.0));
        let asked = Rc::new(RefCell::new(Vec::<Vec<usize>>::new()));
        let ui2 = ui.clone();
        tree.set_row_builder(&wide_tree(BRANCHES, LEAVES), {
            let asked = asked.clone();
            move |path| {
                asked.borrow_mut().push(path.to_vec());
                Ok(TreeRow::new(&ui2.label(&format!("行 {path:?}"))?))
            }
        });
        let mounted = Mounted::new(&tree);
        let root = &mounted.0;
        assert_eq!(tree.len(), BRANCHES * (LEAVES + 1));
        assert!(
            asked.borrow().len() < 400,
            "見える分だけ組み立てること: {}",
            asked.borrow().len()
        );
        assert!(
            asked.borrow().iter().all(|path| path.len() == 1),
            "閉じた枝の中は組み立てないこと"
        );

        // 一度も組み立てていない項目を選ぶ。祖先が開き、そこまで送られる。
        asked.borrow_mut().clear();
        tree.set_selected(&[300, 900]);
        assert_eq!(tree.selected(), Some(vec![300, 900]));
        assert!(tree.is_expanded(&[300]));
        assert_eq!(tree_selected_labels(root), vec!["行 [300, 900]"]);
        assert!(is_within(root, &tree_row(root, "行 [300, 900]")));
        assert!(
            asked.borrow().len() < 200,
            "途中の行は組み立てないこと: {}",
            asked.borrow().len()
        );
        assert!(tree_items_built(root) < 100);

        // 別の場所へ送ると選択の行は無くなるが、選択は残る。戻れば見える。
        tree.scroll_to_item(&[3]);
        assert!(is_within(root, &tree_row(root, "行 [3]")));
        assert!(tree_selected_labels(root).is_empty());
        assert_eq!(tree.selected(), Some(vec![300, 900]));
        assert_eq!(
            root.get_attribute("aria-activedescendant"),
            None,
            "文書に無い項目は指さないこと"
        );
        tree.scroll_to_item(&[300, 900]);
        assert_eq!(tree_selected_labels(root), vec!["行 [300, 900]"]);
        assert_eq!(tree_active_text(root).as_deref(), Some("行 [300, 900]"));

        // 全部開いても、組み立てるのは見える分だけ。
        asked.borrow_mut().clear();
        tree.expand_all();
        tree.scroll_to_item(&[499, 999]);
        assert!(is_within(root, &tree_row(root, "行 [499, 999]")));
        assert!(asked.borrow().len() < 400, "{}", asked.borrow().len());
        tree.collapse_all();
        assert!(!tree.is_expanded(&[300]));
        assert_eq!(tree.selected(), Some(vec![300, 900]), "隠れても選んだまま");
        Ok(())
    });
}

/// Text items are limited to the rows on screen too, with the scroll range of all rows.
#[wasm_bindgen_test]
fn tree_items_are_limited_to_the_screen() {
    with_ui(|ui| {
        let tree = ui.tree()?;
        tree.set_items(&wide_tree(5_000, 2));
        let mounted = Mounted::new(&tree);
        tree.set_sizing(Sizing::fixed(300.0, 240.0));
        let root = &mounted.0;
        assert!(tree_items_built(root) < 100, "{}", tree_items_built(root));
        let height = tree_row(root, "枝 0").get_bounding_client_rect().height();
        let range = f64::from(root.scroll_height());
        assert!(
            (range - height * 5_000.0).abs() < 5_000.0,
            "スクロールの範囲は全項目ぶん: {range} / {height}"
        );

        // 開いた分だけ範囲が伸び、押した行は動かない。
        tree.scroll_to_item(&[2_500]);
        let before = tree_row(root, "枝 2500").get_bounding_client_rect().top();
        tree.expand(&[2_500]);
        assert_eq!(
            tree_row(root, "枝 2500").get_bounding_client_rect().top(),
            before,
            "開いた枝の行が動かないこと"
        );
        tree.scroll_to_item(&[2_500, 1]);
        assert!(is_within(root, &tree_row(root, "葉 2500-1")));
        assert!(f64::from(root.scroll_height()) > range);

        // 開いた枝より上を閉じても、残りの行は並んだまま。
        tree.collapse_all();
        assert!((f64::from(root.scroll_height()) - range).abs() < 2.0);

        // 項目が減ると、窓は残りの範囲へ収まる。
        tree.set_items(&wide_tree(3, 1));
        assert_eq!(tree_items_built(root), 3);
        assert_eq!(root.scroll_top(), 0);
        Ok(())
    });
}

/// The user opens a branch whose inside has not been built, with its mark and with →.
#[wasm_bindgen_test]
fn tree_opens_a_branch_not_built() {
    with_ui(|ui| {
        let tree = ui.tree()?;
        tree.set_sizing(Sizing::fixed(300.0, 240.0));
        let asked = Rc::new(RefCell::new(Vec::<Vec<usize>>::new()));
        let ui2 = ui.clone();
        tree.set_row_builder(&wide_tree(300, 2), {
            let asked = asked.clone();
            move |path| {
                asked.borrow_mut().push(path.to_vec());
                Ok(TreeRow::new(&ui2.label(&format!("行 {path:?}"))?))
            }
        });
        let opened = Rc::new(RefCell::new(Vec::new()));
        tree.on_expand({
            let opened = opened.clone();
            move |path, expanded| opened.borrow_mut().push((path.to_vec(), expanded))
        });
        let mounted = Mounted::new(&tree);
        let root = &mounted.0;
        assert!(asked.borrow().iter().all(|path| path.len() == 1));

        let twisty: HtmlElement = tree_row(root, "行 [1]")
            .query_selector("span[aria-hidden=true]")
            .expect("検索")
            .expect("開閉の印")
            .unchecked_into();
        twisty.click();
        assert!(tree.is_expanded(&[1]));
        assert!(asked.borrow().contains(&vec![1, 0]));
        assert!(!asked.borrow().contains(&vec![0, 0]));

        tree.set_selected(&[0]);
        press_shortcut(root, "ArrowRight", false, false, false);
        assert!(tree.is_expanded(&[0]));
        assert!(asked.borrow().contains(&vec![0, 1]));
        assert_eq!(*opened.borrow(), vec![(vec![1], true), (vec![0], true)]);
        Ok(())
    });
}

/// Keys reach items that have no row yet: the ends, the parent, a range and everything.
#[wasm_bindgen_test]
fn tree_keys_reach_items_not_built() {
    with_ui(|ui| {
        let tree = ui.tree()?;
        tree.set_items(&wide_tree(2, 3_000));
        tree.set_selection_mode(SelectionMode::Multiple);
        tree.set_sizing(Sizing::fixed(300.0, 240.0));
        let mounted = Mounted::new(&tree);
        let root = &mounted.0;
        tree.set_expanded(&[0], true);

        press_shortcut(root, "End", false, false, false);
        assert_eq!(tree.selection(), vec![vec![1]]);
        assert_eq!(tree_active_text(root).as_deref(), Some("▸枝 1"));
        press_shortcut(root, "ArrowUp", false, false, false);
        assert_eq!(tree.selection(), vec![vec![0, 2_999]]);
        assert!(is_within(root, &tree_row(root, "葉 0-2999")));
        // ← は、もう行の無い親へ移る。
        press_shortcut(root, "ArrowLeft", false, false, false);
        assert_eq!(tree.selection(), vec![vec![0]]);
        assert!(is_within(root, &tree_row(root, "枝 0")));
        press_shortcut(root, "ArrowRight", false, false, false);
        assert_eq!(tree.selection(), vec![vec![0, 0]], "最初の子へ移ること");

        // 起点の行が無くなっても、Shift は起点から選ぶ。
        press_shortcut(root, "End", false, true, false);
        assert_eq!(tree.selection().len(), 3_001);
        // Ctrl で足すと、行の無い選択も残る。
        click_tree_row(root, "葉 0-2998", true, false);
        assert_eq!(tree.selection().len(), 3_000);
        // Ctrl + A は、行の無いものまで選ぶ。
        press_shortcut(root, "a", true, false, false);
        assert_eq!(tree.selection().len(), 3_002);
        click_tree_row(root, "葉 0-2998", false, false);
        assert_eq!(tree.selection(), vec![vec![0, 2_998]]);

        // 矢印を続けて押しても、窓の境目で抜けない。
        press_shortcut(root, "Home", false, false, false);
        for _ in 0..100 {
            press_shortcut(root, "ArrowDown", false, false, false);
        }
        assert_eq!(tree.selection(), vec![vec![0, 99]]);
        assert!(is_within(root, &tree_row(root, "葉 0-99")));
        Ok(())
    });
}

/// Expanding a branch leaves the rows already there as they are, and a control that goes
/// off screen with the focus hands it to the tree.
#[wasm_bindgen_test]
fn tree_keeps_the_rows_that_stay() {
    with_ui(|ui| {
        let tree = ui.tree()?;
        tree.set_sizing(Sizing::fixed(300.0, 240.0));
        let ui2 = ui.clone();
        tree.set_row_builder(&wide_tree(1_000, 3), move |path| {
            let field = ui2.text_input("")?;
            field.set_placeholder(&format!("{path:?}"));
            Ok(TreeRow::new(&field))
        });
        let mounted = Mounted::new(&tree);
        let root = &mounted.0;
        let field = |path: &str| -> HtmlInputElement {
            root.query_selector(&format!("input[placeholder='{path}']"))
                .expect("検索")
                .unwrap_or_else(|| panic!("{path} の欄"))
                .unchecked_into()
        };
        let first = field("[1]");
        first.focus().expect("フォーカス");
        first.set_value("入力中");
        tree.expand(&[0]);
        assert!(field("[0, 2]").is_connected());
        assert_eq!(field("[1]").value(), "入力中", "残る行を作り直さないこと");
        assert_eq!(
            page().active_element().as_ref(),
            Some(field("[1]").as_ref()),
            "開閉で欄のフォーカスが残ること"
        );
        tree.collapse(&[0]);
        assert_eq!(field("[1]").value(), "入力中");

        tree.scroll_to_item(&[900]);
        assert!(!first.is_connected());
        assert_eq!(
            page().active_element().as_ref(),
            Some(root),
            "行が無くなったら木がフォーカスを受け取ること"
        );

        // refresh は組み立て直すが、開閉と選択と位置は残る。
        tree.set_selected(&[900, 1]);
        let top = root.scroll_top();
        let before = field("[900, 1]");
        tree.refresh();
        assert!(!before.is_connected(), "組み立て直すこと");
        assert!(field("[900, 1]").is_connected());
        assert_eq!(root.scroll_top(), top);
        assert_eq!(tree.selected(), Some(vec![900, 1]));
        assert!(tree.is_expanded(&[900]));
        Ok(())
    });
}

/// The builder is the app's code: it can fail, replace the items, or hand over a widget
/// it keeps.
#[wasm_bindgen_test]
fn tree_row_builder_can_do_anything() {
    with_ui(|ui| {
        let shape = |count: usize| -> Vec<naui_core::TreeItem> {
            (0..count).map(|_| naui_core::TreeItem::new("")).collect()
        };
        let tree = ui.tree()?;
        tree.set_sizing(Sizing::fixed(300.0, 240.0));
        let mounted = Mounted::new(&tree);
        let root = &mounted.0;

        // 失敗した行は空になり、選べる。
        let ui2 = ui.clone();
        tree.set_row_builder(&shape(3), move |path| match path {
            [1] => Err(naui_core::Error::new("build", "失敗")),
            _ => Ok(TreeRow::new(&ui2.label(&format!("行 {path:?}"))?)),
        });
        assert_eq!(tree_items_built(root), 3);
        tree.select(&[1]);
        assert_eq!(tree.selected(), Some(vec![1]));

        // 中から差し替えると、新しい項目だけが残る。
        let ui2 = ui.clone();
        let this = tree.clone();
        tree.set_row_builder(&shape(1_000), move |_| {
            this.set_items(&multi_tree());
            Ok(TreeRow::new(&ui2.label("古い")?))
        });
        assert_eq!(tree.len(), 8);
        assert_eq!(tree_items_built(root), 6);
        assert!(!root.text_content().unwrap_or_default().contains("古い"));

        // 中から開閉しても、開いたとおりに並ぶ。
        let ui2 = ui.clone();
        let this = tree.clone();
        tree.set_row_builder(&wide_tree(2, 2), move |path| {
            this.set_expanded(&[1], true);
            Ok(TreeRow::new(&ui2.label(&format!("行 {path:?}"))?))
        });
        assert_eq!(tree_items_built(root), 4);

        // 手元に持つウィジェットは、渡し直すまで取り返さない。
        let held = ui.label("持ち続ける")?;
        let ui2 = ui.clone();
        tree.set_row_builder(&shape(2_000), {
            let held = held.clone();
            move |path| match path {
                [0] => Ok(TreeRow::new(&held)),
                _ => Ok(TreeRow::new(&ui2.label("ほか")?)),
            }
        });
        let inside = || root.contains(Some(held.native_element().as_ref()));
        assert!(inside());
        tree.scroll_to_item(&[1_500]);
        assert!(!inside());
        tree.scroll_to_item(&[0]);
        assert!(inside(), "戻ってきたら同じ行に入ること");
        let stack = ui.stack(Orientation::Vertical)?;
        stack.append(&held);
        tree.scroll_to_item(&[1_500]);
        tree.scroll_to_item(&[0]);
        assert!(!inside(), "ほかへ移したものは取り返さないこと");
        tree.refresh();
        assert!(inside(), "refresh は渡し直しと同じ");
        Ok(())
    });
}

/// Controls inside an item take their own clicks and keys: pressing them or typing
/// in them neither selects the item nor expands it, and the tree does not prevent
/// the keys' default action. The rest of the row still selects.
#[wasm_bindgen_test]
fn tree_row_controls_do_not_select() {
    with_ui(|ui| {
        let tree = ui.tree()?;
        let line = ui.stack(Orientation::Horizontal)?;
        let name = ui.label("名前")?;
        let field = ui.text_input("メモ")?;
        let button = ui.button("開く")?;
        let check = ui.checkbox("済み")?;
        line.append(&name);
        line.append(&field);
        line.append(&button);
        line.append(&check);
        let pressed = Rc::new(Cell::new(0));
        button.on_click({
            let pressed = pressed.clone();
            move || pressed.set(pressed.get() + 1)
        });
        tree.set_rows(&[
            TreeRow::new(&line).child(TreeRow::new(&ui.label("子")?)),
            TreeRow::new(&ui.label("隣")?),
        ]);
        tree.set_selection_mode(SelectionMode::Multiple);
        tree.set_sizing(Sizing::fixed(400.0, 200.0));
        let mounted = Mounted::new(&tree);
        let root = &mounted.0;
        let expanded = Rc::new(Cell::new(0));
        tree.on_expand({
            let expanded = expanded.clone();
            move |_, _| expanded.set(expanded.get() + 1)
        });

        // ボタンとチェックボックスは押せて、項目は選ばれない。
        button
            .native_element()
            .unchecked_into::<HtmlElement>()
            .click();
        assert_eq!(pressed.get(), 1, "ボタン自身は押せること");
        first_input(&check.native_element()).click();
        assert!(check.is_checked(), "チェックボックス自身は押せること");
        field
            .native_element()
            .unchecked_into::<HtmlInputElement>()
            .click();
        assert!(
            tree.selection().is_empty(),
            "中のコントロールを押しても選ばれないこと"
        );
        assert_eq!(expanded.get(), 0, "開閉もしないこと");

        // 入力欄で打つキーは、ツリーが食わない。
        let input = field.native_element().unchecked_into::<HtmlInputElement>();
        for key in [
            "ArrowRight",
            "ArrowDown",
            "ArrowLeft",
            "Home",
            " ",
            "Enter",
            "x",
        ] {
            assert!(
                !press_shortcut(&input, key, false, false, false),
                "入力欄の {key:?} の既定動作を止めないこと"
            );
        }
        assert!(
            !press_shortcut(&input, "a", true, false, false),
            "入力欄の Ctrl + A は全文選択に任せること"
        );
        let check_input = first_input(&check.native_element());
        assert!(
            !press_shortcut(&check_input, " ", false, false, false),
            "チェックボックスの Space を止めないこと"
        );
        assert!(tree.selection().is_empty(), "キーでも選ばれないこと");
        assert!(!tree.is_expanded(&[0]), "キーで開かないこと");
        assert_eq!(expanded.get(), 0);

        // 同じ行でも、コントロールの外を押せば選ぶ。その後のキーはツリーのもの。
        name.native_element()
            .unchecked_into::<HtmlElement>()
            .click();
        assert_eq!(tree.selection(), vec![vec![0]], "ラベルを押すと選ぶこと");
        assert!(
            !press_shortcut(&input, "ArrowDown", false, false, false),
            "選んだあとも入力欄のキーは止めないこと"
        );
        assert_eq!(
            tree.selection(),
            vec![vec![0]],
            "入力欄の ↓ で選択は動かないこと"
        );
        assert!(
            press_shortcut(root, "ArrowRight", false, false, false),
            "ツリーへ送ったキーは処理すること"
        );
        assert!(tree.is_expanded(&[0]), "ツリーへ送った → で開くこと");
        assert_eq!(expanded.get(), 1);
        Ok(())
    });
}

// ------------------------------------------------------------- WebWidgetExt

#[wasm_bindgen_test]
fn web_ext_adds_classes_and_attributes() {
    with_ui(|ui| {
        let button = ui.button("保存")?;
        button.add_class("primary");
        button.add_class("wide");
        assert!(button.has_class("primary"));
        button.remove_class("wide");
        assert!(!button.has_class("wide"));
        assert_eq!(
            button.native_element().get_attribute("class").as_deref(),
            Some("primary")
        );

        assert!(button.set_attribute("data-testid", "save"));
        assert_eq!(button.attribute("data-testid").as_deref(), Some("save"));
        assert!(button.remove_attribute("data-testid"));
        assert_eq!(button.attribute("data-testid"), None);

        // naui が使う属性は書き換えない。
        button.set_sizing(Sizing::fixed(120.0, 32.0));
        let style = button.attribute("style");
        assert!(!button.set_attribute("style", "width: 1px"));
        assert!(!button.remove_attribute("STYLE"));
        assert!(!button.set_attribute("data-naui-hidden", ""));
        assert_eq!(button.attribute("style"), style, "大きさの指定は残る");
        button.set_visible(false);
        assert!(!button.remove_attribute("data-naui-hidden"));
        assert!(!button.is_visible(), "隠したものは隠れたまま");

        // `title` は `set_tooltip` と同じ属性で、後から書いたほうが残る。
        button.set_tooltip(Some("変更を保存します"));
        assert_eq!(
            button.attribute("title").as_deref(),
            Some("変更を保存します")
        );
        assert!(button.set_attribute("title", "保存"));
        assert_eq!(button.attribute("title").as_deref(), Some("保存"));

        // コンテナにも使える。
        let stack = ui.stack(Orientation::Vertical)?;
        stack.add_class("toolbar");
        assert!(stack.has_class("toolbar"));
        Ok(())
    });
}

// ------------------------------------------------------------- ファイルの受け取り

/// Makes the drag event the browser fires when files from the OS are dragged in.
/// `files` is a list of names; each file holds its own name as its contents. With
/// no names, it is a drag of selected text instead.
fn file_drag_event(kind: &str, files: &[&str]) -> web_sys::Event {
    let make = js_sys::Function::new_with_args(
        "kind, names",
        "const data = new DataTransfer();
         if (names.length === 0) data.setData('text/plain', '文字');
         for (const name of names) data.items.add(new File([name], name, { type: 'text/plain' }));
         return new DragEvent(kind, { dataTransfer: data, bubbles: true, cancelable: true });",
    );
    let names: js_sys::Array = files.iter().map(|name| JsValue::from_str(name)).collect();
    make.call2(&JsValue::NULL, &JsValue::from_str(kind), &names)
        .expect("ドラッグのイベントの生成")
        .unchecked_into()
}

/// Fires a drag event. **The return value is whether the default action was
/// prevented**, which for `dragover` means the element accepts the drop.
fn fire_drag(target: &EventTarget, kind: &str, files: &[&str]) -> bool {
    !target
        .dispatch_event(&file_drag_event(kind, files))
        .expect("イベントの配送")
}

/// Files dropped from the OS go to the innermost widget with `on_file_drop`, and
/// otherwise to the window's. The browser hands over contents, so they arrive as
/// `blob:` URLs without paths.
#[wasm_bindgen_test]
async fn file_drop_reaches_the_innermost_target() {
    let mut kept = None;
    with_ui(|ui| {
        let window = ui.window("ファイルの受け取り", 400.0, 300.0)?;
        let stack = ui.stack(Orientation::Vertical)?;
        let outer = ui.stack(Orientation::Vertical)?;
        let target = ui.label("ここへ落とす")?;
        let plain = ui.button("受け取らない")?;
        outer.append(&target);
        stack.append(&outer);
        stack.append(&plain);
        window.set_child(&stack);
        window.show();
        kept = Some((window, outer, target, plain));
        Ok(())
    });
    let (window, outer, target, plain) = kept.expect("widgets");

    let to_target = Rc::new(RefCell::new(Vec::new()));
    let to_outer = Rc::new(Cell::new(0));
    target.on_file_drop({
        let seen = to_target.clone();
        move |files| seen.borrow_mut().extend(files.iter().cloned())
    });
    outer.on_file_drop({
        let seen = to_outer.clone();
        move |_| seen.set(seen.get() + 1)
    });

    let on_target = target.native_element();
    let on_plain = plain.native_element();
    assert!(
        fire_drag(&on_target, "dragover", &["メモ.txt"]),
        "受け取るウィジェットの上では落とせる"
    );
    assert!(
        !fire_drag(&on_target, "dragover", &[]),
        "ファイルでないドラッグには応えない"
    );
    assert!(
        fire_drag(&on_plain, "dragover", &["メモ.txt"]),
        "受け取り手のいない所では、文書が既定の動作 (ファイルを開く) を止める"
    );

    assert!(fire_drag(&on_target, "drop", &["メモ.txt", "写真.png"]));
    let names: Vec<String> = to_target
        .borrow()
        .iter()
        .map(|f| f.name().to_string())
        .collect();
    assert_eq!(names, ["メモ.txt", "写真.png"]);
    let first = to_target.borrow()[0].clone();
    assert_eq!(first.path(), None, "ブラウザはパスを渡さない");
    let url = first.source().expect("中身を指す URL").to_string();
    assert!(url.starts_with("blob:"), "{url}");
    assert_eq!(to_outer.get(), 0, "内側が受け取ったら外側へは届かない");

    // 渡した URL から中身を読める。
    assert_eq!(read_blob(&url).await.as_deref(), Some("メモ.txt"));

    // 受け取り手のいない所へ落としたものは、窓へ届く。
    let to_window = Rc::new(RefCell::new(Vec::new()));
    window.on_file_drop({
        let seen = to_window.clone();
        move |files| {
            seen.borrow_mut()
                .extend(files.iter().map(|f| f.name().to_string()))
        }
    });
    assert!(fire_drag(&on_plain, "drop", &["別.txt"]));
    assert_eq!(*to_window.borrow(), ["別.txt"]);
    assert_eq!(
        to_target.borrow().len(),
        2,
        "ほかのウィジェットへは届かない"
    );

    // 設定し直すと前のクロージャは外れる。
    let replaced = Rc::new(Cell::new(0));
    target.on_file_drop({
        let replaced = replaced.clone();
        move |_| replaced.set(replaced.get() + 1)
    });
    assert!(fire_drag(&on_target, "drop", &["メモ.txt"]));
    assert_eq!(replaced.get(), 1);
    assert_eq!(to_target.borrow().len(), 2, "前のクロージャは呼ばれない");
    assert_eq!(
        read_blob(&url).await,
        None,
        "設定し直しても、前のクロージャへ渡した URL は次のドロップで取り消す"
    );
    window.close();
}

/// Drops onto text fields do not reach `on_file_drop`, even the parent's, as on the
/// other platforms. The document refuses them instead.
#[wasm_bindgen_test]
fn file_drop_skips_text_fields() {
    let mut kept = None;
    with_ui(|ui| {
        let window = ui.window("入力欄へのドロップ", 400.0, 300.0)?;
        let outer = ui.stack(Orientation::Vertical)?;
        let input = ui.text_input("")?;
        let area = ui.text_area("")?;
        let plain = ui.label("受け取る")?;
        outer.append(&input);
        outer.append(&area);
        outer.append(&plain);
        window.set_child(&outer);
        window.show();
        kept = Some((window, outer, input, area, plain));
        Ok(())
    });
    let (window, outer, input, area, plain) = kept.expect("widgets");
    let dropped = Rc::new(Cell::new(0));
    outer.on_file_drop({
        let dropped = dropped.clone();
        move |_| dropped.set(dropped.get() + 1)
    });
    // 入力欄自身に設定しても、入力欄へのドロップは届かない。
    input.on_file_drop({
        let dropped = dropped.clone();
        move |_| dropped.set(dropped.get() + 1)
    });

    let area_element = area
        .native_element()
        .query_selector("textarea")
        .expect("検索")
        .unwrap_or_else(|| area.native_element());
    for field in [input.native_element(), area_element] {
        assert!(
            fire_drag(&field, "drop", &["メモ.txt"]),
            "ブラウザがファイルを開かないよう、文書が断る"
        );
    }
    assert_eq!(dropped.get(), 0, "入力欄へのドロップは親へも届かない");

    assert!(fire_drag(&plain.native_element(), "drop", &["メモ.txt"]));
    assert_eq!(dropped.get(), 1, "入力欄の外なら親が受け取る");
    window.close();
}

/// The URLs handed out are revoked when the widget that received them goes away,
/// not only on the next drop.
#[wasm_bindgen_test]
async fn file_drop_revokes_urls_when_the_widget_goes_away() {
    let mut kept = None;
    with_ui(|ui| {
        let window = ui.window("受け口の破棄", 400.0, 300.0)?;
        let stack = ui.stack(Orientation::Vertical)?;
        let target = ui.label("ここへ落とす")?;
        stack.append(&target);
        window.set_child(&stack);
        window.show();
        kept = Some((window, stack, target));
        Ok(())
    });
    let (window, stack, target) = kept.expect("widgets");
    let urls = Rc::new(RefCell::new(Vec::new()));
    target.on_file_drop({
        let urls = urls.clone();
        move |files| {
            urls.borrow_mut()
                .extend(files.iter().filter_map(|f| f.source()).map(str::to_string))
        }
    });
    let element = target.native_element();
    assert!(fire_drag(&element, "drop", &["メモ.txt"]));
    let url = urls.borrow()[0].clone();
    assert_eq!(read_blob(&url).await.as_deref(), Some("メモ.txt"));

    stack.clear();
    drop(target);
    assert_eq!(
        read_blob(&url).await,
        None,
        "ウィジェットが無くなったら、最後に渡した URL も取り消す"
    );
    window.close();
}

/// Reads the text behind a `blob:` URL. `None` once the URL has been revoked.
async fn read_blob(url: &str) -> Option<String> {
    let response: web_sys::Response = wasm_bindgen_futures::JsFuture::from(
        web_sys::window().expect("window").fetch_with_str(url),
    )
    .await
    .ok()?
    .unchecked_into();
    let text = wasm_bindgen_futures::JsFuture::from(response.text().ok()?)
        .await
        .ok()?;
    text.as_string()
}

// ------------------------------------------------- 外さずに別の親へ入れた子

/// Where a widget is and the inline style naui writes on it.
#[derive(Debug, Clone, PartialEq)]
struct Placed {
    parent: Option<web_sys::Node>,
    style: String,
}

fn placed(widget: &dyn Widget) -> Placed {
    let element = widget.native_element();
    let style = element.get_attribute("style").unwrap_or_default();
    Placed {
        parent: element.parent_node(),
        style,
    }
}

/// Collects what went wrong, so that one run lists every broken case.
#[derive(Default)]
struct Violations(Vec<String>);

impl Violations {
    fn check(&mut self, ok: bool, what: impl FnOnce() -> String) {
        if !ok {
            self.0.push(what());
        }
    }

    /// The widget is still where it was, with nothing rewritten on it.
    fn unchanged(&mut self, child: &dyn Widget, before: &Placed, what: &str) {
        let now = placed(child);
        self.check(now == *before, || {
            format!("{what}: 子が動いたか書き換わった\n  前 {before:?}\n  後 {now:?}")
        });
    }

    fn assert_none(self) {
        assert!(
            self.0.is_empty(),
            "{} 件:\n{}",
            self.0.len(),
            self.0.join("\n")
        );
    }
}

/// Hands a child to a container.
type Put = Box<dyn Fn(&dyn Widget)>;

thread_local! {
    /// What a holder's `exercise` found wrong with the container itself.
    static EXERCISE_PROBLEMS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// A container that holds a child, seen through one of its entry points.
struct Holder {
    name: &'static str,
    /// Hands `child` over through the entry point being checked.
    put: Put,
    /// The element the child is inside of while this holds it.
    native: Box<dyn Fn() -> Element>,
    /// Every operation of the container that does not hand a child over again:
    /// settings that go through the children, rebuilding, opening and closing,
    /// replacing and removing.
    exercise: Box<dyn Fn()>,
    /// Builders take a widget again with `refresh` (the app hands the rows over again).
    takes_on_refresh: Option<Box<dyn Fn()>>,
}

impl Holder {
    fn holds(&self, child: &dyn Widget) -> bool {
        (self.native)().contains(Some(child.native_element().as_ref()))
    }
}

/// One holder per entry point that takes a `&dyn Widget` child.
fn holders(ui: &Ui, anchor: &naui_web::Button) -> Result<Vec<Holder>> {
    let mut all = Vec::new();
    let label = {
        let ui = ui.clone();
        move |text: &str| ui.label(text).expect("ラベル")
    };

    for insert in [false, true] {
        let stack = ui.stack(Orientation::Vertical)?;
        stack.append(&ui.label("前")?);
        let label = label.clone();
        all.push(Holder {
            name: if insert {
                "Stack::insert"
            } else {
                "Stack::append"
            },
            put: Box::new({
                let stack = stack.clone();
                move |child| match insert {
                    true => stack.insert(1, child),
                    false => stack.append(child),
                }
            }),
            native: Box::new({
                let stack = stack.clone();
                move || stack.native_element()
            }),
            exercise: Box::new({
                let stack = stack.clone();
                move || {
                    stack.set_spacing(12.0);
                    stack.set_padding(Padding::all(4.0));
                    stack.set_align(Align::End);
                    stack.set_orientation(Orientation::Horizontal);
                    stack.set_orientation(Orientation::Vertical);
                    // 移っていった子 (記録の 1 番目) の前へ入れても、ちゃんと入る。
                    let inserted = label("挿入");
                    stack.insert(1, &inserted);
                    if inserted.native_element().parent_node().as_ref()
                        != Some(stack.native_element().as_ref())
                    {
                        EXERCISE_PROBLEMS.with(|problems| {
                            problems
                                .borrow_mut()
                                .push("移っていった子の前へ入れたものが Stack に入らない".into())
                        });
                    }
                    stack.remove(2);
                    stack.clear();
                }
            }),
            takes_on_refresh: None,
        });
    }
    for replace in [false, true] {
        let grid = ui.grid()?;
        grid.attach(&ui.label("前")?, GridCell::new(0, 0));
        let label = label.clone();
        all.push(Holder {
            name: if replace {
                "Grid::replace"
            } else {
                "Grid::attach"
            },
            put: Box::new({
                let grid = grid.clone();
                move |child| match replace {
                    true => grid.replace(child, GridCell::new(1, 1)),
                    false => grid.attach(child, GridCell::new(1, 1)),
                }
            }),
            native: Box::new({
                let grid = grid.clone();
                move || grid.native_element()
            }),
            exercise: Box::new({
                let grid = grid.clone();
                move || {
                    grid.set_spacing(6.0, 6.0);
                    grid.set_padding(Padding::all(4.0));
                    grid.set_column_track(1, naui_core::Track::FILL);
                    grid.set_row_track(1, naui_core::Track::Fixed(30.0));
                    grid.attach(&label("隣"), GridCell::new(2, 0));
                    grid.remove(GridCell::new(1, 1));
                    grid.clear();
                }
            }),
            takes_on_refresh: None,
        });
    }
    let scroll = ui.scroll()?;
    scroll.set_child(&ui.label("前")?);
    all.push(Holder {
        name: "Scroll::set_child",
        put: Box::new({
            let scroll = scroll.clone();
            move |child| scroll.set_child(child)
        }),
        native: Box::new({
            let scroll = scroll.clone();
            move || scroll.native_element()
        }),
        exercise: Box::new({
            let scroll = scroll.clone();
            let label = label.clone();
            move || {
                scroll.set_policy(
                    naui_core::ScrollPolicy::Auto,
                    naui_core::ScrollPolicy::Never,
                );
                scroll.scroll_to(0.0, 10.0);
                scroll.set_child(&label("次"));
            }
        }),
        takes_on_refresh: None,
    });
    let group = ui.group("枠")?;
    group.set_child(&ui.label("前")?);
    all.push(Holder {
        name: "Group::set_child",
        put: Box::new({
            let group = group.clone();
            move |child| group.set_child(child)
        }),
        native: Box::new({
            let group = group.clone();
            move || group.native_element()
        }),
        exercise: Box::new({
            let group = group.clone();
            let label = label.clone();
            move || {
                group.set_padding(Padding::all(20.0));
                group.set_child(&label("次"));
            }
        }),
        takes_on_refresh: None,
    });
    let expander = ui.expander("たたむ")?;
    expander.set_child(&ui.label("前")?);
    expander.set_expanded(true);
    all.push(Holder {
        name: "Expander::set_child",
        put: Box::new({
            let expander = expander.clone();
            move |child| expander.set_child(child)
        }),
        native: Box::new({
            let expander = expander.clone();
            move || expander.native_element()
        }),
        exercise: Box::new({
            let expander = expander.clone();
            let label = label.clone();
            move || {
                expander.set_expanded(false);
                expander.set_expanded(true);
                expander.set_child(&label("次"));
            }
        }),
        takes_on_refresh: None,
    });
    for detail in [false, true] {
        let panes = ui.adaptive_panes()?;
        let list_button = ui.button("前の一覧")?;
        let detail_button = ui.button("前の詳細")?;
        panes.set_list(&list_button);
        panes.set_detail(&detail_button);
        let label = label.clone();
        all.push(Holder {
            name: if detail {
                "AdaptivePanes::set_detail"
            } else {
                "AdaptivePanes::set_list"
            },
            put: Box::new({
                let panes = panes.clone();
                move |child| match detail {
                    true => panes.set_detail(child),
                    false => panes.set_list(child),
                }
            }),
            native: Box::new({
                let panes = panes.clone();
                move || panes.native_element()
            }),
            exercise: Box::new({
                let panes = panes.clone();
                move || {
                    // 1 区画ずつの表示で、フォーカスのある区画を隠すと、もう一方の
                    // 区画の中身へフォーカスを移す。
                    panes.set_breakpoint(5000.0);
                    if detail {
                        list_button.request_focus();
                        panes.show(Pane::Detail);
                    } else {
                        panes.show(Pane::Detail);
                        detail_button.request_focus();
                        panes.go_back();
                    }
                    panes.set_breakpoint(10.0);
                    match detail {
                        true => panes.set_detail(&label("次")),
                        false => panes.set_list(&label("次")),
                    }
                }
            }),
            takes_on_refresh: None,
        });
    }
    for end in [false, true] {
        let split = ui.split_view(Orientation::Horizontal)?;
        split.set_start(&ui.label("前の始端")?);
        split.set_end(&ui.label("前の終端")?);
        let label = label.clone();
        all.push(Holder {
            name: if end {
                "SplitView::set_end"
            } else {
                "SplitView::set_start"
            },
            put: Box::new({
                let split = split.clone();
                move |child| match end {
                    true => split.set_end(child),
                    false => split.set_start(child),
                }
            }),
            native: Box::new({
                let split = split.clone();
                move || split.native_element()
            }),
            exercise: Box::new({
                let split = split.clone();
                move || {
                    split.set_position(40.0);
                    match end {
                        true => split.set_end(&label("次")),
                        false => split.set_start(&label("次")),
                    }
                }
            }),
            takes_on_refresh: None,
        });
    }
    let tabs = ui.tabs()?;
    tabs.add_tab("前", &ui.label("前")?);
    all.push(Holder {
        name: "Tabs::add_tab",
        put: Box::new({
            let tabs = tabs.clone();
            move |child| tabs.add_tab("子", child)
        }),
        native: Box::new({
            let tabs = tabs.clone();
            move || tabs.native_element()
        }),
        exercise: Box::new({
            let tabs = tabs.clone();
            let label = label.clone();
            move || {
                tabs.add_tab("後ろ", &label("後ろ"));
                tabs.select(1);
                tabs.set_selected(0);
                tabs.remove_tab(1);
                tabs.clear();
            }
        }),
        takes_on_refresh: None,
    });
    let popover = ui.popover()?;
    popover.set_child(&ui.label("前")?);
    all.push(Holder {
        name: "Popover::set_child",
        put: Box::new({
            let popover = popover.clone();
            move |child| popover.set_child(child)
        }),
        native: Box::new({
            let popover = popover.clone();
            move || popover.native_element()
        }),
        exercise: Box::new({
            let popover = popover.clone();
            let anchor = anchor.clone();
            let label = label.clone();
            move || {
                popover.open(&anchor);
                popover.close();
                popover.set_child(&label("次"));
            }
        }),
        takes_on_refresh: None,
    });
    let window = ui.window("中身", 200.0, 150.0)?;
    window.set_child(&ui.label("前")?);
    all.push(Holder {
        name: "Window::set_child",
        put: Box::new({
            let window = window.clone();
            move |child| window.set_child(child)
        }),
        native: Box::new({
            let window = window.clone();
            move || window.native_element()
        }),
        exercise: Box::new({
            let window = window.clone();
            let ui = ui.clone();
            let label = label.clone();
            move || {
                window.set_sidebar(&ui.sidebar().expect("サイドバー"));
                window.set_sidebar(&ui.sidebar().expect("サイドバー"));
                window.clear_sidebar();
                window.set_toolbar(&ui.toolbar().expect("ツールバー"));
                window.clear_toolbar();
                window.set_child(&label("次"));
            }
        }),
        takes_on_refresh: None,
    });
    let dialog = ui.dialog("ダイアログ")?;
    dialog.set_child(&ui.label("前")?);
    all.push(Holder {
        name: "Dialog::set_child",
        put: Box::new({
            let dialog = dialog.clone();
            move |child| dialog.set_child(child)
        }),
        native: Box::new({
            let dialog = dialog.clone();
            move || dialog.native_element()
        }),
        exercise: Box::new({
            let dialog = dialog.clone();
            let label = label.clone();
            move || {
                dialog.open();
                dialog.close();
                dialog.open();
                dialog.set_child(&label("次"));
                dialog.close();
            }
        }),
        takes_on_refresh: None,
    });
    let sheet = ui.sheet("シート")?;
    sheet.set_child(&ui.label("前")?);
    all.push(Holder {
        name: "Sheet::set_child",
        put: Box::new({
            let sheet = sheet.clone();
            move |child| sheet.set_child(child)
        }),
        native: Box::new({
            let sheet = sheet.clone();
            move || sheet.native_element()
        }),
        exercise: Box::new({
            let sheet = sheet.clone();
            let label = label.clone();
            move || {
                sheet.open();
                sheet.close();
                sheet.open();
                sheet.set_child(&label("次"));
                sheet.close();
            }
        }),
        takes_on_refresh: None,
    });
    let tree = ui.tree()?;
    tree.set_sizing(Sizing::fixed(200.0, 120.0));
    all.push(Holder {
        name: "Tree::set_rows",
        put: Box::new({
            let tree = tree.clone();
            let label = label.clone();
            move |child| {
                tree.set_rows(&[TreeRow::new(&label("枝"))
                    .expanded(true)
                    .children([TreeRow::new(child), TreeRow::new(&label("隣"))])])
            }
        }),
        native: Box::new({
            let tree = tree.clone();
            move || tree.native_element()
        }),
        exercise: Box::new({
            let tree = tree.clone();
            let label = label.clone();
            move || {
                tree.collapse(&[0]);
                tree.expand(&[0]);
                tree.collapse_all();
                tree.expand_all();
                tree.set_selection_mode(SelectionMode::Multiple);
                tree.set_selection(&[vec![0], vec![0, 0]]);
                tree.set_selection_mode(SelectionMode::Single);
                tree.scroll_to_item(&[0, 0]);
                tree.select(&[0, 1]);
                // 移った子を含まない行や文字の項目で出し直しても、取り返さない。
                tree.set_rows(&[TreeRow::new(&label("別の枝")).child(TreeRow::new(&label("葉")))]);
                tree.set_items(&[naui_core::TreeItem::new("文字")]);
            }
        }),
        takes_on_refresh: None,
    });
    let list = ui.list()?;
    list.set_sizing(Sizing::fixed(200.0, 120.0));
    all.push(Holder {
        name: "List::set_rows",
        put: Box::new({
            let list = list.clone();
            let label = label.clone();
            move |child| list.set_rows(&[ListRow::new(child), ListRow::new(&label("隣"))])
        }),
        native: Box::new({
            let list = list.clone();
            move || list.native_element()
        }),
        exercise: Box::new({
            let list = list.clone();
            move || {
                list.refresh();
                list.set_row_height(40.0);
                list.set_row_height(0.0);
                list.set_selection(&[1]);
            }
        }),
        takes_on_refresh: None,
    });
    let list = ui.list()?;
    list.set_sizing(Sizing::fixed(200.0, 120.0));
    all.push(Holder {
        name: "List::set_row_builder",
        put: Box::new({
            let list = list.clone();
            let label = label.clone();
            move |child| {
                let child = Rc::new(child.boxed_clone());
                let label = label.clone();
                list.set_row_builder(2, move |index| match index {
                    0 => Ok(ListRow::new(child.as_ref().as_ref())),
                    _ => Ok(ListRow::new(&label("隣"))),
                });
            }
        }),
        native: Box::new({
            let list = list.clone();
            move || list.native_element()
        }),
        exercise: Box::new({
            let list = list.clone();
            move || {
                list.set_row_height(40.0);
                list.set_row_height(0.0);
                list.set_selection(&[1]);
            }
        }),
        takes_on_refresh: Some(Box::new({
            let list = list.clone();
            move || list.refresh()
        })),
    });
    let table = ui.table()?;
    table.set_columns(&TableColumn::list(["中身", "名前"]));
    all.push(Holder {
        name: "Table::set_row_builder (TableCells::cell)",
        put: Box::new({
            let table = table.clone();
            move |child| {
                let child = Rc::new(child.boxed_clone());
                table.set_row_builder(2, move |index| match index {
                    0 => Ok(TableCells::new().cell(child.as_ref().as_ref()).text("0")),
                    _ => Ok(TableCells::new().text("-").text("1")),
                });
            }
        }),
        native: Box::new({
            let table = table.clone();
            move || table.native_element()
        }),
        exercise: Box::new({
            let table = table.clone();
            move || {
                table.set_row_height(40.0);
                table.set_row_height(0.0);
                table.set_columns(&TableColumn::list(["中身", "名前", "追加"]));
                table.set_selection(&[1]);
            }
        }),
        takes_on_refresh: Some(Box::new({
            let table = table.clone();
            move || table.refresh()
        })),
    });
    Ok(all)
}

/// A `Stack` or a `Grid`, placed on the page, as the other parent.
enum Other {
    Stack(naui_web::Stack),
    Grid(naui_web::Grid),
}

impl Other {
    fn new(ui: &Ui, grid: bool) -> Result<Self> {
        Ok(if grid {
            let grid = ui.grid()?;
            grid.attach(&ui.label("先客")?, GridCell::new(0, 0));
            Other::Grid(grid)
        } else {
            let stack = ui.stack(Orientation::Vertical)?;
            stack.append(&ui.label("先客")?);
            Other::Stack(stack)
        })
    }

    fn name(&self) -> &'static str {
        match self {
            Other::Stack(_) => "Stack",
            Other::Grid(_) => "Grid",
        }
    }

    fn add(&self, child: &dyn Widget) {
        match self {
            Other::Stack(stack) => stack.append(child),
            Other::Grid(grid) => grid.attach(child, GridCell::new(1, 0)),
        }
    }

    /// Every operation that goes through the children, then taking them all out.
    fn exercise_and_clear(&self, ui: &Ui) {
        match self {
            Other::Stack(stack) => {
                stack.set_align(Align::End);
                stack.set_orientation(Orientation::Horizontal);
                stack.set_spacing(8.0);
                stack.set_padding(Padding::all(3.0));
                stack.insert(1, &ui.label("挿入").expect("ラベル"));
                stack.remove(2);
                stack.clear();
            }
            Other::Grid(grid) => {
                grid.set_column_track(1, naui_core::Track::FILL);
                grid.set_row_track(0, naui_core::Track::Fixed(25.0));
                grid.set_spacing(4.0, 4.0);
                grid.remove(GridCell::new(1, 0));
                grid.clear();
            }
        }
    }

    fn native(&self) -> Element {
        match self {
            Other::Stack(stack) => stack.native_element(),
            Other::Grid(grid) => grid.native_element(),
        }
    }
}

fn focused_in(element: &Element) -> bool {
    let active = element
        .owner_document()
        .and_then(|doc| doc.active_element());
    element.contains(active.as_ref().map(|active| active.as_ref()))
}

/// A widget added to another container without being removed from the one it is in
/// moves (the DOM moves it), and the previous container still counts it. Whatever is
/// done to that container afterwards leaves the widget where it went: nothing takes
/// it back, rewrites its layout or moves the focus into it.
#[wasm_bindgen_test]
fn containers_leave_a_child_moved_without_removal_alone() {
    with_ui(|ui| {
        let anchor = ui.button("基準")?;
        let _anchor = Mounted::new(&anchor);
        let mut violations = Violations::default();
        for grid in [false, true] {
            // 1. 入口から入れた子を、外さずに Stack / Grid へ移す。
            for holder in holders(ui, &anchor)? {
                let other = Other::new(ui, grid)?;
                let _mounted = Mounted::new_element(&other.native());
                let _holder_mounted = Mounted::new_element(&(holder.native)());
                let what = format!("{} に入った子を {} へ", holder.name, other.name());
                let child = ui.text_input("子")?;
                // Fill の子には、親の並べ方に合わせた指定が付く。
                child.set_sizing(Sizing::fill_width());
                (holder.put)(&child);
                violations.check(holder.holds(&child), || format!("{what}: 最初に入らない"));
                other.add(&child);
                let before = placed(&child);
                violations.check(
                    before.parent.as_ref() == Some(other.native().as_ref()),
                    || format!("{what}: 移らない"),
                );
                (holder.exercise)();
                for problem in EXERCISE_PROBLEMS.with(|problems| problems.take()) {
                    violations.check(false, || format!("{what}: {problem}"));
                }
                violations.unchanged(
                    &child,
                    &before,
                    &format!("{what}: 元のコンテナを操作したあと"),
                );
                violations.check(!focused_in(&child.native_element()), || {
                    format!("{what}: 元のコンテナが移った子へフォーカスを入れた")
                });
                if let Some(refresh) = &holder.takes_on_refresh {
                    refresh();
                    violations.check(holder.holds(&child), || {
                        format!("{what}: refresh で渡し直しても行へ戻らない")
                    });
                }
            }

            // 2. Stack / Grid の中の子を、外さずに入口へ移す。
            for holder in holders(ui, &anchor)? {
                let other = Other::new(ui, grid)?;
                let _mounted = Mounted::new_element(&other.native());
                let _holder_mounted = Mounted::new_element(&(holder.native)());
                let what = format!("{} の中の子を {} へ", other.name(), holder.name);
                let child = ui.text_input("子")?;
                child.set_sizing(Sizing::fill_width());
                other.add(&child);
                (holder.put)(&child);
                violations.check(holder.holds(&child), || format!("{what}: 移らない"));
                let before = placed(&child);
                other.exercise_and_clear(ui);
                violations.unchanged(
                    &child,
                    &before,
                    &format!("{what}: 元の {} を操作したあと", other.name()),
                );
            }
        }
        violations.assert_none();
        Ok(())
    });
}

/// The same for a list's rows when the row holding the widget is out of the window:
/// it is not taken back when the row is built again, and a widget handed to another
/// list or table is not taken back by the previous one.
#[wasm_bindgen_test]
fn rows_leave_a_child_moved_without_removal_alone() {
    with_ui(|ui| {
        const ROWS: usize = ROW_WINDOW_THRESHOLD + 300;
        let mut violations = Violations::default();
        for grid in [false, true] {
            for builder in [false, true] {
                let other = Other::new(ui, grid)?;
                let _mounted = Mounted::new_element(&other.native());
                let what = format!(
                    "List ({}) の画面外の行から {} へ",
                    if builder { "組み立て" } else { "set_rows" },
                    other.name()
                );
                let child = ui.text_input("子")?;
                let (list, _list_mounted) = mounted_list(ui)?;
                let rows_child = Rc::new(child.boxed_clone());
                if builder {
                    let ui = ui.clone();
                    list.set_row_builder(ROWS, move |index| match index {
                        0 => Ok(ListRow::new(rows_child.as_ref().as_ref())),
                        _ => Ok(ListRow::new(&ui.label(&format!("行 {index}"))?)),
                    });
                } else {
                    let mut rows = vec![ListRow::new(&child)];
                    for index in 1..ROWS {
                        rows.push(ListRow::new(&ui.label(&format!("行 {index}"))?));
                    }
                    list.set_rows(&rows);
                }
                let in_list = || {
                    list.native_element()
                        .contains(Some(child.native_element().as_ref()))
                };
                violations.check(in_list(), || format!("{what}: 最初の行に入らない"));
                list.scroll_to_row(ROWS - 1);
                violations.check(!in_list(), || format!("{what}: 画面外へ出ても行が残る"));
                list.scroll_to_row(0);
                violations.check(in_list(), || format!("{what}: 戻っても行に戻らない"));
                list.scroll_to_row(ROWS - 1);
                other.add(&child);
                let before = placed(&child);
                list.scroll_to_row(0);
                violations.unchanged(&child, &before, &format!("{what}: 行が戻ったとき"));
                list.set_row_height(40.0);
                violations.unchanged(&child, &before, &format!("{what}: set_row_height"));
                if !builder {
                    list.refresh();
                    violations.unchanged(&child, &before, &format!("{what}: refresh"));
                }
            }

            let other = Other::new(ui, grid)?;
            let _mounted = Mounted::new_element(&other.native());
            let what = format!("Table の画面外の行から {} へ", other.name());
            let child = ui.text_input("子")?;
            let table = ui.table()?;
            table.set_columns(&TableColumn::list(["中身", "番号"]));
            table.set_sizing(Sizing::fixed(240.0, 200.0));
            let _table_mounted = Mounted::new(&table);
            let cells_child = Rc::new(child.boxed_clone());
            table.set_row_builder(ROWS, move |index| match index {
                0 => Ok(TableCells::new()
                    .cell(cells_child.as_ref().as_ref())
                    .text("0")),
                _ => Ok(TableCells::new().text("-").text(index.to_string())),
            });
            let in_table = || {
                table
                    .native_element()
                    .contains(Some(child.native_element().as_ref()))
            };
            violations.check(in_table(), || format!("{what}: 最初の行に入らない"));
            table.scroll_to_row(ROWS - 1);
            table.scroll_to_row(0);
            violations.check(in_table(), || format!("{what}: 戻っても行に戻らない"));
            table.scroll_to_row(ROWS - 1);
            other.add(&child);
            let before = placed(&child);
            table.scroll_to_row(0);
            violations.unchanged(&child, &before, &format!("{what}: 行が戻ったとき"));
            table.set_columns(&TableColumn::list(["中身", "番号", "追加"]));
            violations.unchanged(&child, &before, &format!("{what}: set_columns"));
        }

        // 置くのが後になるもの同士の受け渡し。前の持ち主は取り返さない。
        let child = ui.text_input("子")?;
        let (first, _first_mounted) = mounted_list(ui)?;
        first.set_rows(&[ListRow::new(&child)]);
        let second = ui.list()?;
        // まだ文書に無い一覧へ渡す (行はまだ置かれていない)。
        second.set_rows(&[ListRow::new(&child)]);
        first.refresh();
        first.set_row_height(36.0);
        violations.check(
            !first
                .native_element()
                .contains(Some(child.native_element().as_ref())),
            || "List → List: 前の一覧が取り返す".to_string(),
        );
        let _second_mounted = Mounted::new(&second);
        second.set_row_height(30.0);
        violations.check(
            second
                .native_element()
                .contains(Some(child.native_element().as_ref())),
            || "List → List: 後の一覧に入らない".to_string(),
        );

        let child = ui.text_input("子")?;
        let table = ui.table()?;
        table.set_columns(&TableColumn::list(["中身"]));
        let _table_mounted = Mounted::new(&table);
        let cells_child = Rc::new(child.boxed_clone());
        table.set_row_builder(1, move |_| {
            Ok(TableCells::new().cell(cells_child.as_ref().as_ref()))
        });
        let (list, _list_mounted) = mounted_list(ui)?;
        list.set_rows(&[ListRow::new(&child)]);
        table.set_row_height(30.0);
        table.set_columns(&TableColumn::list(["中身", "追加"]));
        violations.check(
            list.native_element()
                .contains(Some(child.native_element().as_ref())),
            || "Table → List: 表が取り返す".to_string(),
        );

        let child = ui.text_input("子")?;
        let (list, _list_mounted) = mounted_list(ui)?;
        list.set_rows(&[ListRow::new(&child)]);
        let dialog = ui.dialog("ダイアログ")?;
        dialog.set_child(&child);
        list.refresh();
        list.set_row_height(30.0);
        violations.check(
            dialog
                .native_element()
                .contains(Some(child.native_element().as_ref())),
            || "List → Dialog: 一覧が取り返す".to_string(),
        );

        // Tree の行の受け渡し。前の持ち主は取り返さない。
        let holds = |widget: &dyn Widget, child: &dyn Widget| {
            widget
                .native_element()
                .contains(Some(child.native_element().as_ref()))
        };
        let shake = |tree: &naui_web::Tree| {
            tree.collapse_all();
            tree.expand_all();
            tree.set_selection_mode(SelectionMode::Multiple);
            tree.select_many(&[vec![0], vec![0, 0]]);
            tree.set_selection_mode(SelectionMode::Single);
        };
        let child = ui.text_input("子")?;
        let first = ui.tree()?;
        let _first_mounted = Mounted::new(&first);
        first.set_rows(&[TreeRow::new(&ui.label("枝")?)
            .expanded(true)
            .child(TreeRow::new(&child))]);
        violations.check(holds(&first, &child), || {
            "Tree: 最初の行に入らない".to_string()
        });
        let second = ui.tree()?;
        // まだ文書に無いツリーへ渡す。
        second.set_rows(&[TreeRow::new(&child)]);
        shake(&first);
        violations.check(!holds(&first, &child), || {
            "Tree → Tree: 前のツリーが取り返す".to_string()
        });
        let _second_mounted = Mounted::new(&second);
        shake(&second);
        violations.check(holds(&second, &child), || {
            "Tree → Tree: 後のツリーに入らない".to_string()
        });

        let (list, _list_mounted) = mounted_list(ui)?;
        list.set_rows(&[ListRow::new(&child)]);
        shake(&second);
        violations.check(holds(&list, &child), || {
            "Tree → List: ツリーが取り返す".to_string()
        });
        second.set_rows(&[TreeRow::new(&child)]);
        list.refresh();
        list.set_row_height(30.0);
        violations.check(holds(&second, &child), || {
            "List → Tree: 一覧が取り返す".to_string()
        });

        // 外さずに Stack へ移したあとは残り、set_rows で渡し直すと行へ戻る。
        let stack = ui.stack(Orientation::Vertical)?;
        let _stack_mounted = Mounted::new(&stack);
        stack.append(&child);
        let before = placed(&child);
        shake(&second);
        violations.unchanged(&child, &before, "Tree → Stack: ツリーを操作したあと");
        second.set_rows(&[TreeRow::new(&child)]);
        violations.check(holds(&second, &child), || {
            "Tree: set_rows で渡し直しても行へ戻らない".to_string()
        });
        violations.assert_none();
        Ok(())
    });
}

// ------------------------------------- トースト・ファイル・描画面への利用者の操作

/// `click_action` clicks the button the way the user does: `on_action` with the
/// index, then `on_dismiss`. Nothing happens while the toast is not on screen or
/// for an index without a button.
#[wasm_bindgen_test]
fn toast_click_action_like_the_user() {
    with_ui(|ui| {
        let toast = ui.toast("削除しました")?;
        toast.set_timeout(0.0);
        toast.set_actions(&["元に戻す", "開く"]);
        let seen = Rc::new(RefCell::new(Vec::new()));
        toast.on_action({
            let seen = seen.clone();
            move |index| seen.borrow_mut().push(format!("action {index}"))
        });
        toast.on_dismiss({
            let seen = seen.clone();
            move || seen.borrow_mut().push("dismiss".to_string())
        });

        toast.click_action(0);
        assert!(seen.borrow().is_empty(), "出ていないトーストは押せない");

        toast.show();
        toast.click_action(2);
        assert!(seen.borrow().is_empty(), "無い番号のボタンは押せない");
        assert!(toast.is_visible(), "無い番号では消えない");

        toast.click_action(1);
        assert_eq!(
            *seen.borrow(),
            ["action 1", "dismiss"],
            "番号が届き、消えて on_dismiss が続くこと"
        );
        assert!(!toast.is_visible() && !toast_is_displayed(&toast));

        toast.click_action(0);
        assert_eq!(seen.borrow().len(), 2, "消えたあとは押せない");

        toast.dismiss();
        toast.native_element().remove();
        Ok(())
    });
}

/// `drop_files` goes where a real drop goes: to the widget's own `on_file_drop`,
/// or else the nearest enclosing widget's, or else the window's. The files arrive
/// as the browser delivers them: an empty file per name, with a `blob:` URL and no
/// path.
#[wasm_bindgen_test]
async fn drop_files_go_where_a_real_drop_goes_like_the_user() {
    use naui_core::FileEntry;

    let mut kept = None;
    with_ui(|ui| {
        let window = ui.window("ファイルを落とす", 400.0, 300.0)?;
        let stack = ui.stack(Orientation::Vertical)?;
        let outer = ui.stack(Orientation::Vertical)?;
        let target = ui.label("受け取る")?;
        let inside = ui.label("受け口の無い子")?;
        let field = ui.text_input("")?;
        let plain = ui.button("受け取らない")?;
        outer.append(&target);
        outer.append(&inside);
        outer.append(&field);
        stack.append(&outer);
        stack.append(&plain);
        window.set_child(&stack);
        window.show();
        kept = Some((window, outer, target, inside, field, plain));
        Ok(())
    });
    let (window, outer, target, inside, field, plain) = kept.expect("widgets");

    let names = |files: &[FileEntry]| -> Vec<String> {
        files.iter().map(|f| f.name().to_string()).collect()
    };
    let to_target: Rc<RefCell<Vec<FileEntry>>> = Rc::default();
    let to_outer: Rc<RefCell<Vec<String>>> = Rc::default();
    let to_window: Rc<RefCell<Vec<String>>> = Rc::default();
    target.on_file_drop({
        let seen = to_target.clone();
        move |files| seen.borrow_mut().extend(files.iter().cloned())
    });
    outer.on_file_drop({
        let seen = to_outer.clone();
        move |files| seen.borrow_mut().extend(names(files))
    });
    window.on_file_drop({
        let seen = to_window.clone();
        move |files| seen.borrow_mut().extend(names(files))
    });

    // 自分に受け口があれば自分へ。パスで渡しても、届くのは名前と blob: URL。
    target.drop_files(&[
        FileEntry::from_name("メモ.txt"),
        FileEntry::from_path("/tmp/写真.png"),
    ]);
    assert_eq!(names(&to_target.borrow()), ["メモ.txt", "写真.png"]);
    let first = to_target.borrow()[0].clone();
    assert_eq!(first.path(), None, "ブラウザはパスを渡さない");
    let url = first.source().expect("中身を指す URL").to_string();
    assert!(url.starts_with("blob:"), "{url}");
    assert_eq!(read_blob(&url).await.as_deref(), Some(""), "中身は空");
    assert!(to_outer.borrow().is_empty() && to_window.borrow().is_empty());

    // 受け口の無い子からは、受け口のある祖先へ。
    inside.drop_files(&[FileEntry::from_name("祖先へ.txt")]);
    assert_eq!(*to_outer.borrow(), ["祖先へ.txt"]);
    assert!(to_window.borrow().is_empty());

    // どこにも受け口が無ければ窓へ。
    plain.drop_files(&[FileEntry::from_name("窓へ.txt")]);
    assert_eq!(*to_window.borrow(), ["窓へ.txt"]);

    // 窓へ直接落とすと、ウィジェットへは行かない。
    window.drop_files(&[FileEntry::from_name("直接.txt")]);
    assert_eq!(*to_window.borrow(), ["窓へ.txt", "直接.txt"]);
    assert_eq!(to_target.borrow().len(), 2);
    assert_eq!(to_outer.borrow().len(), 1);

    // 空なら何もしない。
    target.drop_files(&[]);
    window.drop_files(&[]);
    assert_eq!(to_target.borrow().len(), 2);
    assert_eq!(to_window.borrow().len(), 2);

    // 入力欄への落としは、本物と同じくどこにも届かない。
    field.drop_files(&[FileEntry::from_name("入力欄.txt")]);
    assert_eq!(
        to_outer.borrow().len(),
        1,
        "入力欄へのドロップは親へも届かない"
    );
    assert_eq!(to_window.borrow().len(), 2, "窓へも届かない");
    window.close();
}

/// `FilePicker::choose` goes through the `<input type="file">` as a real pick does,
/// so each entry arrives as an empty file with a `blob:` URL and no path. An empty
/// list is a cancel, a disabled picker ignores it, and the folder mode delivers one
/// folder with only its name.
#[wasm_bindgen_test]
async fn file_picker_choose_like_the_user() {
    use naui_core::{FileEntry, FilePickerMode};

    let mut kept = None;
    with_ui(|ui| {
        kept = Some(ui.file_picker("開く…")?);
        Ok(())
    });
    let picker = kept.expect("picker");
    let picks: Rc<RefCell<Vec<Vec<FileEntry>>>> = Rc::default();
    picker.on_select({
        let picks = picks.clone();
        move |files| picks.borrow_mut().push(files.to_vec())
    });
    let names = |files: &[FileEntry]| -> Vec<String> {
        files.iter().map(|f| f.name().to_string()).collect()
    };

    picker.choose(&[]);
    assert!(picks.borrow().is_empty(), "空は取り消し");
    assert!(picker.selection().is_empty());

    picker.set_mode(FilePickerMode::Files);
    picker.choose(&[
        FileEntry::from_path("/tmp/a.txt"),
        FileEntry::from_name("b.txt"),
    ]);
    assert_eq!(picks.borrow().len(), 1, "1 度だけ通知する");
    assert_eq!(names(&picks.borrow()[0]), ["a.txt", "b.txt"]);
    let selection = picker.selection();
    assert_eq!(names(&selection), ["a.txt", "b.txt"]);
    assert_eq!(selection[0].path(), None, "ブラウザはパスを渡さない");
    let url = selection[0].source().expect("blob: URL").to_string();
    assert!(url.starts_with("blob:"), "{url}");
    assert_eq!(read_blob(&url).await.as_deref(), Some(""), "中身は空");

    // 選び直すと前の URL は取り消す (本物の選択と同じ)。
    picker.choose(&[FileEntry::from_name("c.txt")]);
    assert_eq!(names(&picker.selection()), ["c.txt"]);
    assert_eq!(read_blob(&url).await, None, "前の URL は取り消される");

    picker.set_enabled(false);
    picker.choose(&[FileEntry::from_name("d.txt")]);
    assert_eq!(picks.borrow().len(), 2, "無効な間は選べない");
    assert_eq!(names(&picker.selection()), ["c.txt"]);
    picker.set_enabled(true);

    picker.set_mode(FilePickerMode::Folder);
    picker.choose(&[FileEntry::from_path("/tmp/写真")]);
    let selection = picker.selection();
    assert_eq!(names(&selection), ["写真"], "フォルダーは名前だけの 1 件");
    assert_eq!(selection[0].source(), None);
    assert_eq!(picks.borrow().len(), 3);
}

/// `FileSaver::choose` writes nothing and starts no download; `on_save` gets an
/// entry with only the destination's name, as after a download. A disabled saver
/// ignores it.
#[wasm_bindgen_test]
fn file_saver_choose_like_the_user() {
    use naui_core::{FileEntry, FileFilter};
    use wasm_bindgen::closure::Closure;

    with_ui(|ui| {
        let saver = ui.file_saver("保存…")?;
        saver.set_contents(b"hello");
        saver.set_file_name("既定");
        saver.set_filters(&[FileFilter::new("テキスト", ["txt"])]);
        let saved: Rc<RefCell<Vec<FileEntry>>> = Rc::default();
        saver.on_save({
            let saved = saved.clone();
            move |entry| saved.borrow_mut().push(entry.clone())
        });
        let errors = Rc::new(Cell::new(0));
        saver.on_error({
            let errors = errors.clone();
            move |_| errors.set(errors.get() + 1)
        });
        // ダウンロードは `<a download>` のクリックで始まる。文書で見張る。
        let anchor_clicks = Rc::new(Cell::new(0));
        let watch = Closure::<dyn Fn(web_sys::Event)>::new({
            let anchor_clicks = anchor_clicks.clone();
            move |event: web_sys::Event| {
                let is_anchor = event
                    .target()
                    .and_then(|t| t.dyn_into::<Element>().ok())
                    .is_some_and(|e| e.tag_name().eq_ignore_ascii_case("a"));
                if is_anchor {
                    anchor_clicks.set(anchor_clicks.get() + 1);
                }
            }
        });
        let document = body().owner_document().expect("document");
        document
            .add_event_listener_with_callback_and_bool(
                "click",
                watch.as_ref().unchecked_ref(),
                true,
            )
            .expect("見張りの登録");

        saver.choose(&FileEntry::from_path("/tmp/out/報告.md"));
        assert_eq!(saved.borrow().len(), 1);
        let entry = saved.borrow()[0].clone();
        assert_eq!(entry.name(), "報告.md", "名前はそのまま (拡張子を足さない)");
        assert_eq!(entry.path(), None, "パスは持たない");
        assert_eq!(entry.source(), None);
        assert_eq!(saver.destination(), Some(entry));
        assert_eq!(anchor_clicks.get(), 0, "ダウンロードを始めない");
        assert_eq!(errors.get(), 0);

        saver.set_enabled(false);
        saver.choose(&FileEntry::from_name("無効.txt"));
        assert_eq!(saved.borrow().len(), 1, "無効な間は保存しない");

        document
            .remove_event_listener_with_callback_and_bool(
                "click",
                watch.as_ref().unchecked_ref(),
                true,
            )
            .expect("見張りの解除");
        Ok(())
    });
}

/// On the Web the user cannot close a window inside the page, so `request_close`
/// does nothing: `on_close_request` is not asked and the window stays open.
#[wasm_bindgen_test]
fn window_request_close_does_nothing_like_the_user() {
    with_ui(|ui| {
        let window = ui.window("閉じない", 300.0, 200.0)?;
        window.set_child(&ui.label("中身")?);
        let asked = Rc::new(Cell::new(0));
        window.on_close_request({
            let asked = asked.clone();
            move || {
                asked.set(asked.get() + 1);
                naui_core::CloseResponse::Close
            }
        });
        window.show();
        window.request_close();
        assert_eq!(asked.get(), 0, "on_close_request は呼ばれない");
        assert!(window.is_visible(), "開いたまま");
        assert!(window.native_element().is_connected(), "文書に残る");
        window.close();
        Ok(())
    });
}

/// `set_cursor` writes the shape's name to the `<canvas>`'s CSS `cursor`, which the
/// browser resolves as given, and `Arrow` removes it.
#[wasm_bindgen_test]
fn canvas_cursor_sets_the_css_cursor() {
    with_ui(|ui| {
        use naui_core::CursorShape;

        let canvas = ui.canvas()?;
        let element = canvas.native_canvas();
        let _mounted = Mounted::new(&canvas);
        let computed = || {
            web_sys::window()
                .unwrap()
                .get_computed_style(&element)
                .unwrap()
                .unwrap()
                .get_property_value("cursor")
                .unwrap()
        };
        assert_eq!(canvas.cursor(), CursorShape::Arrow);
        assert_eq!(computed(), "auto", "最初は何も置かない");
        for shape in CursorShape::ALL {
            canvas.set_cursor(shape);
            assert_eq!(canvas.cursor(), shape);
            if shape == CursorShape::Arrow {
                assert_eq!(element.style().get_property_value("cursor").unwrap(), "");
            } else {
                // ブラウザが名前を知っていれば、計算値にそのまま出る。
                assert_eq!(computed(), shape.css_name(), "{shape:?}");
            }
        }
        canvas.set_cursor(CursorShape::Grab);
        canvas.set_cursor(CursorShape::Arrow);
        assert_eq!(computed(), "auto", "Arrow は外す");
        Ok(())
    });
}

/// `send_pointer` and `send_wheel` hand the event to the closures as given, with no
/// DOM event in between; a wheel event sent with `send_pointer` goes to `on_wheel`.
#[wasm_bindgen_test]
fn canvas_send_pointer_like_the_user() {
    with_ui(|ui| {
        let canvas = ui.canvas()?;
        let pointers: Rc<RefCell<Vec<naui_core::PointerEvent>>> = Rc::default();
        let wheels: Rc<RefCell<Vec<naui_core::PointerEvent>>> = Rc::default();
        canvas.on_pointer({
            let pointers = pointers.clone();
            move |event| pointers.borrow_mut().push(event)
        });
        assert_eq!(
            canvas.send_wheel(naui_core::PointerEvent::wheel(
                Point::new(1.0, 1.0),
                0.0,
                3.0
            )),
            EventResponse::Continue,
            "on_wheel が無ければ Continue"
        );
        canvas.on_wheel({
            let wheels = wheels.clone();
            move |event| {
                wheels.borrow_mut().push(event);
                if event.modifiers.control {
                    EventResponse::Handled
                } else {
                    EventResponse::Continue
                }
            }
        });

        // 面の外や半端な座標も、そのまま届く。
        let down = naui_core::PointerEvent::new(PointerPhase::Down, Point::new(-3.25, 1000.5))
            .button(Some(PointerButton::Secondary))
            .modifiers(Modifiers {
                shift: true,
                ..Modifiers::default()
            });
        canvas.send_pointer(down);
        let moved = naui_core::PointerEvent::new(PointerPhase::Move, Point::new(4.0, 5.0));
        canvas.send_pointer(moved);
        assert_eq!(*pointers.borrow(), [down, moved]);
        assert!(wheels.borrow().is_empty());

        let ctrl = Modifiers {
            control: true,
            ..Modifiers::default()
        };
        let zoom = naui_core::PointerEvent::wheel(Point::new(2.0, 3.0), 0.5, -7.0).modifiers(ctrl);
        assert_eq!(canvas.send_wheel(zoom), EventResponse::Handled);
        let scroll = naui_core::PointerEvent::wheel(Point::new(2.0, 3.0), 0.0, 12.0);
        assert_eq!(canvas.send_wheel(scroll), EventResponse::Continue);
        canvas.send_pointer(zoom);
        assert_eq!(
            *wheels.borrow(),
            [zoom, scroll, zoom],
            "Wheel は on_wheel へ"
        );
        assert_eq!(pointers.borrow().len(), 2, "on_pointer へは行かない");
        Ok(())
    });
}

/// `check_url` reads a URL as `window.open` does, relative to the document, without
/// opening anything.
#[wasm_bindgen_test]
fn ui_check_url_like_the_user() {
    with_ui(|ui| {
        for url in [
            "https://example.com/help",
            "mailto:someone@example.com",
            "relative/page.html",
            "/rooted",
            "",
        ] {
            assert!(ui.check_url(url).is_ok(), "読める: {url:?}");
        }
        // ホストの空白は、WebKit は断るが Chrome は読めてしまう。どこでも断るものだけ。
        for url in ["http://[", "https://[::1"] {
            assert!(ui.check_url(url).is_err(), "読めない: {url:?}");
        }
        Ok(())
    });
}

/// Replaces `window.Notification` with a fake that records what it is given, so
/// the test neither asks the browser for permission nor puts notifications on the
/// desktop. Returns the list of fakes made, and a function that puts the real one
/// back.
fn fake_notifications(permission: &str) -> (js_sys::Array, js_sys::Function) {
    let install = js_sys::Function::new_with_args(
        "permission",
        "const real = window.Notification;
         const made = [];
         class Fake extends EventTarget {
             constructor(title, options) {
                 super();
                 this.title = title;
                 this.body = (options && options.body) || '';
                 this.tag = (options && options.tag) || '';
                 this.closed = false;
                 made.push(this);
             }
             close() {
                 if (this.closed) return;
                 this.closed = true;
                 this.dispatchEvent(new Event('close'));
             }
         }
         Fake.permission = permission;
         Fake.requestPermission = () => { Fake.permission = 'granted'; return Promise.resolve('granted'); };
         window.Notification = Fake;
         return [made, () => { if (real === undefined) { delete window.Notification; } else { window.Notification = real; } }];",
    );
    let pair: js_sys::Array = install
        .call1(&wasm_bindgen::JsValue::NULL, &permission.into())
        .expect("偽物を入れる")
        .unchecked_into();
    (pair.get(0).unchecked_into(), pair.get(1).unchecked_into())
}

fn property(object: &wasm_bindgen::JsValue, name: &str) -> wasm_bindgen::JsValue {
    js_sys::Reflect::get(object, &name.into()).expect("読める")
}

/// A desktop notification goes to `new Notification(title, { body, tag })`, a
/// click on it reaches `on_activate` and closes it, and `withdraw` closes it.
/// Without permission, `send` fails before making one.
#[wasm_bindgen_test]
async fn desktop_notifications_go_through_the_notification_api() {
    use naui_core::{DesktopNotification, NotificationPermission};

    let (made, restore) = fake_notifications("default");
    let mut kept = None;
    with_ui(|ui| {
        kept = Some(ui.desktop_notifications());
        Ok(())
    });
    let notifications = kept.expect("notifications");
    let results: Rc<RefCell<Vec<String>>> = Rc::default();
    let record = |results: &Rc<RefCell<Vec<String>>>| {
        let results = results.clone();
        move |result: Result<NotificationPermission>| {
            results
                .borrow_mut()
                .push(format!("{:?}", result.map_err(drop)))
        }
    };
    let wait_for = |results: Rc<RefCell<Vec<String>>>, count: usize| async move {
        for _ in 0..50 {
            if results.borrow().len() >= count {
                break;
            }
            wait_millis(20).await;
        }
    };

    notifications.permission(record(&results));
    assert!(results.borrow().is_empty(), "その場では呼ばない");
    wait_for(results.clone(), 1).await;
    assert_eq!(results.borrow()[0], "Ok(NotAsked)");

    let sent: Rc<RefCell<Vec<bool>>> = Rc::default();
    let send = |notification: &DesktopNotification| {
        let sent = sent.clone();
        notifications.send(notification, move |result| {
            sent.borrow_mut().push(result.is_ok())
        });
    };
    send(&DesktopNotification::new("a", "まだ許されていない"));
    for _ in 0..50 {
        if !sent.borrow().is_empty() {
            break;
        }
        wait_millis(20).await;
    }
    assert_eq!(*sent.borrow(), [false]);
    assert_eq!(made.length(), 0, "許されるまでは作らない");

    notifications.request_permission(record(&results));
    wait_for(results.clone(), 2).await;
    assert_eq!(results.borrow()[1], "Ok(Granted)");

    let clicked: Rc<RefCell<Vec<String>>> = Rc::default();
    notifications.on_activate({
        let clicked = clicked.clone();
        move |id| clicked.borrow_mut().push(id.to_string())
    });
    send(&DesktopNotification::new("a", "題").with_body("本文"));
    send(&DesktopNotification::new("b", "取り下げるもの"));
    for _ in 0..50 {
        if sent.borrow().len() == 3 {
            break;
        }
        wait_millis(20).await;
    }
    assert_eq!(*sent.borrow(), [false, true, true]);
    assert_eq!(made.length(), 2);
    let first = made.get(0);
    assert_eq!(property(&first, "title").as_string().as_deref(), Some("題"));
    assert_eq!(
        property(&first, "body").as_string().as_deref(),
        Some("本文")
    );
    assert_eq!(property(&first, "tag").as_string().as_deref(), Some("a"));

    dispatch(first.unchecked_ref::<EventTarget>(), "click");
    for _ in 0..50 {
        if !clicked.borrow().is_empty() {
            break;
        }
        wait_millis(20).await;
    }
    assert_eq!(*clicked.borrow(), ["a"]);
    assert_eq!(
        property(&first, "closed").as_bool(),
        Some(true),
        "押したら閉じる"
    );

    notifications.withdraw("b");
    assert_eq!(property(&made.get(1), "closed").as_bool(), Some(true));

    notifications.on_activate(|_| {});
    restore
        .call0(&wasm_bindgen::JsValue::NULL)
        .expect("元に戻す");
}

/// `is_active` follows the browser's own answer, `on_active_change` comes in a task of
/// its own and only for changes, and closing the window ends the activity.
#[wasm_bindgen_test]
async fn window_activity_follows_the_page() {
    let mut kept = None;
    with_ui(|ui| {
        kept = Some(ui.window("アクティブ", 400.0, 300.0)?);
        Ok(())
    });
    let window = kept.expect("window");
    let page = web_sys::window().expect("window");
    let document = page.document().expect("document");
    let focused = document.has_focus().unwrap_or(false) && !document.hidden();
    let seen = Rc::new(RefCell::new(Vec::new()));
    window.on_active_change({
        let seen = seen.clone();
        move |active| seen.borrow_mut().push(active)
    });
    assert_eq!(window.is_active(), focused);
    frames_until(|| !seen.borrow().is_empty() || !focused).await;
    assert_eq!(seen.borrow().len(), usize::from(focused));

    // 状態の変わらない合図では知らせない。
    for event in ["blur", "focus"] {
        let event = web_sys::Event::new(event).expect("Event");
        page.dispatch_event(&event).expect("dispatch");
    }
    next_frames().await;
    assert_eq!(seen.borrow().len(), usize::from(focused));

    window.simulate_active(true);
    frames_until(|| seen.borrow().last() == Some(&true)).await;
    window.close();
    assert!(!window.is_active());
    frames_until(|| seen.borrow().last() == Some(&false)).await;
    window.show();
    frames_until(|| seen.borrow().last() == Some(&true)).await;
    assert_eq!(*seen.borrow(), [true, false, true]);
    window.close();
}

/// Moving the focus into an `<iframe>` raises `blur` on the page's window, but the
/// window stays active. Checked where the browser gives the page the focus.
#[wasm_bindgen_test]
async fn window_stays_active_while_an_iframe_has_the_focus() {
    let mut kept = None;
    with_ui(|ui| {
        kept = Some(ui.window("iframe", 400.0, 300.0)?);
        Ok(())
    });
    let window = kept.expect("window");
    let page = web_sys::window().expect("window");
    let document = page.document().expect("document");
    if !document.has_focus().unwrap_or(false) || document.hidden() {
        window.close();
        return;
    }
    let seen = Rc::new(RefCell::new(Vec::new()));
    window.on_active_change({
        let seen = seen.clone();
        move |active| seen.borrow_mut().push(active)
    });
    // 作ったときの通知は、混んだブラウザでは数フレーム遅れる。届いてから始める。
    frames_until(|| !seen.borrow().is_empty()).await;
    assert_eq!(*seen.borrow(), [true]);
    seen.borrow_mut().clear();
    let blurred = Rc::new(Cell::new(false));
    let on_blur = wasm_bindgen::closure::Closure::<dyn FnMut()>::new({
        let blurred = blurred.clone();
        move || blurred.set(true)
    });
    page.add_event_listener_with_callback("blur", on_blur.as_ref().unchecked_ref())
        .expect("addEventListener");

    let frame: HtmlElement = document
        .create_element("iframe")
        .expect("iframe")
        .unchecked_into();
    frame.set_attribute("srcdoc", "<input>").expect("srcdoc");
    document
        .body()
        .expect("body")
        .append_child(&frame)
        .expect("append");
    next_frames().await;
    frame.focus().expect("focus");
    frames_until(|| blurred.get()).await;
    next_frames().await;
    // `blur` を出さないブラウザでも、アクティブのままなのは同じ。
    assert!(window.is_active());
    assert!(seen.borrow().is_empty(), "{:?}", seen.borrow());

    page.remove_event_listener_with_callback("blur", on_blur.as_ref().unchecked_ref())
        .expect("removeEventListener");
    frame.remove();
    window.close();
}
