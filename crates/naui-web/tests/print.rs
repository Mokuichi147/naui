//! 印刷 (`Window::print`) が文書へ置くページを、ブラウザの中で確かめる。
//!
//! **印刷ダイアログは開かない** (`window.print()` は呼ばないか、すり替える)。ページを
//! 置くところまでを同じコードで行い、ダイアログの前後の合図 (`beforeprint` /
//! `afterprint`) はここから送る。紙に出る大きさと枚数はここでは見ていない。

#![cfg(target_arch = "wasm32")]

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use naui_core::{
    Align, Bitmap, Color, Gradient, PageOrientation, PaperSize, Point, PrintJob, PrintOutcome,
    Rect, TextColor, Theme,
};
use naui_web::{prepare_print_for_test, run_for_test, Window};
use wasm_bindgen::prelude::Closure;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_test::{wasm_bindgen_test, wasm_bindgen_test_configure};
use web_sys::{Document, Element, Event};

wasm_bindgen_test_configure!(run_in_browser);

fn document() -> Document {
    web_sys::window().unwrap().document().unwrap()
}

fn with_window(test: impl FnOnce(&Window) + 'static) {
    run_for_test(|ui| {
        let window = ui.window("印刷", 300.0, 200.0)?;
        test(&window);
        window.native_element().remove();
        Ok(())
    })
    .expect("テスト用の UI");
    press_a_key();
}

/// ブラウザが送る合図の代わり。
fn fire(name: &str) {
    web_sys::window()
        .unwrap()
        .dispatch_event(&Event::new(name).unwrap())
        .unwrap();
}

/// 済んだ印刷のページは、次の操作で文書から消える。
fn press_a_key() {
    fire("keydown");
}

fn all(root: &Element, selector: &str) -> Vec<Element> {
    let found = root.query_selector_all(selector).unwrap();
    (0..found.length())
        .map(|i| found.item(i).unwrap().unchecked_into())
        .collect()
}

fn attribute(element: &Element, name: &str) -> String {
    element
        .get_attribute(name)
        .unwrap_or_else(|| panic!("{name} が無い: {}", element.outer_html()))
}

fn number(element: &Element, name: &str) -> f64 {
    attribute(element, name).parse().unwrap()
}

#[wasm_bindgen_test]
fn pages_are_svg_at_the_paper_size() {
    with_window(|window| {
        let job = PrintJob::new("report", |doc| {
            for number in 1..=3 {
                let page = doc.add_page();
                page.text(
                    &format!("page  {number}"),
                    Point::new(0.0, 0.0),
                    12.0,
                    Color::BLACK,
                );
            }
        });
        job.set_paper(PaperSize::Letter);
        job.set_orientation(PageOrientation::Landscape);
        let pages = prepare_print_for_test(window, &job).unwrap();
        let sheets = all(&pages, "div > svg");
        assert_eq!(sheets.len(), 3);
        assert_eq!(attribute(&sheets[0], "viewBox"), "0 0 792 612");
        assert_eq!(attribute(&sheets[0], "width"), "792pt");
        let style = all(&pages, "style")[0].text_content().unwrap();
        assert!(
            style.contains("@page { size: 792pt 612pt; margin: 0 }"),
            "{style}"
        );
        let text = &all(&sheets[1], "text")[0];
        assert_eq!(text.text_content().unwrap(), "page  2");
        // 画面では見えず、場所も取らない。
        let computed = web_sys::window()
            .unwrap()
            .get_computed_style(&pages)
            .unwrap()
            .unwrap();
        assert_eq!(computed.get_property_value("visibility").unwrap(), "hidden");
        assert_eq!(pages.get_bounding_client_rect().height(), 0.0);
        fire("beforeprint");
        fire("afterprint");
    });
}

#[wasm_bindgen_test]
fn drawing_becomes_shapes() {
    with_window(|window| {
        let picture = Bitmap::from_pixels(4, 2, &[128; 32]).unwrap();
        let job = PrintJob::new("shapes", move |doc| {
            let page = doc.add_page();
            let fade = Gradient::linear(Point::new(0.0, 0.0), Point::new(50.0, 0.0))
                .stop(0.0, Color::BLACK)
                .stop_with_opacity(1.0, Color::rgb(0xff, 0, 0), 0.5);
            page.fill_rect(Rect::new(0.0, 0.0, 50.0, 20.0), &fade);
            page.fill_rect(Rect::new(0.0, 30.0, 50.0, 20.0), &fade);
            page.set_dash(&[4.0, 2.0]);
            page.line(
                Point::new(0.0, 60.0),
                Point::new(50.0, 60.0),
                Color::BLACK,
                2.0,
            );
            page.save();
            page.translate(10.0, 0.0);
            page.draw_image_region(
                &picture,
                Rect::new(1.0, 0.0, 2.0, 2.0),
                Rect::new(0.0, 80.0, 20.0, 20.0),
            );
            page.draw_image(&picture, Rect::new(0.0, 110.0, 20.0, 20.0));
            page.restore();
            page.set_text_align(Align::End);
            page.text("right", Point::new(50.0, 140.0), 12.0, Color::BLACK);
        });
        job.set_paper(PaperSize::A4);
        job.set_margin(20.0);
        let pages = prepare_print_for_test(window, &job).unwrap();

        // 余白の内側へ動かしてから切り抜く。
        let moved = &all(&pages, "div > svg > g")[0];
        assert_eq!(attribute(moved, "transform"), "matrix(1 0 0 1 20 20)");
        let inside = &all(moved, ":scope > g[clip-path]")[0];

        // 塗りはそれぞれ自分の定義を指し、どの id も文書に 1 つ。
        let fills = all(inside, ":scope > path[fill^=url]");
        assert_eq!(fills.len(), 2);
        let mut ids: Vec<String> = all(&pages, "[id]").iter().map(Element::id).collect();
        assert_eq!(ids.len(), 3);
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), 3);
        for fill in &fills {
            let id = attribute(fill, "fill");
            let id = id.trim_start_matches("url(#").trim_end_matches(')');
            let gradient = document().get_element_by_id(id).expect("指す先");
            assert_eq!(gradient.tag_name(), "linearGradient");
            let stops = all(&gradient, "stop");
            assert_eq!(attribute(&stops[1], "stop-opacity"), "0.5");
        }
        let line = &all(inside, ":scope > path[stroke]")[0];
        assert_eq!(attribute(line, "stroke-dasharray"), "4 2");

        // 画像の一部は、その範囲だけが見える入れ子の svg になる。
        let views = all(inside, ":scope > g > svg");
        assert_eq!(attribute(&views[0], "viewBox"), "1 0 2 2");
        assert_eq!(number(&views[0], "y"), 80.0);
        let images = all(&pages, "image");
        assert_eq!(number(&images[0], "width"), 4.0);
        assert_eq!(
            attribute(&images[0], "href"),
            attribute(&images[1], "href"),
            "同じ画像は 1 度だけ持つ"
        );

        // `restore` の後は動かす前に戻り、右揃えは指した x で終わる。
        let text = &all(inside, ":scope > text")[0];
        assert_eq!(number(text, "x"), 50.0);
        assert!(attribute(text, "style").contains("text-anchor: end"));
        fire("beforeprint");
        fire("afterprint");
    });
}

#[wasm_bindgen_test]
fn roles_are_light_in_a_dark_page() {
    with_window(|window| {
        window.set_theme(Theme::Dark).unwrap();
        let seen = Rc::new(RefCell::new(Vec::new()));
        let colors = seen.clone();
        let job = PrintJob::new("colors", move |doc| {
            let page = doc.add_page();
            assert!(!page.is_dark());
            colors
                .borrow_mut()
                .extend(TextColor::ALL.map(|role| page.role_color(role).0));
        });
        let pages = prepare_print_for_test(window, &job);
        window.set_theme(Theme::System).unwrap();
        pages.unwrap();
        let seen = seen.borrow();
        for (role, color) in TextColor::ALL.into_iter().zip(seen.iter()) {
            let (r, g, b) = color.to_unit();
            let light = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            assert!(light < 0.6, "{role:?} が白い紙で読めること: {color:?}");
        }
        let (r, g, b) = seen[0].to_unit();
        assert!(r + g + b < 0.3, "本文は黒: {:?}", seen[0]);
        fire("beforeprint");
        fire("afterprint");
    });
}

#[wasm_bindgen_test]
fn a_print_ends_once_and_cleans_up() {
    with_window(|window| {
        let title = document().title();
        let outcomes = Rc::new(RefCell::new(Vec::new()));
        let job = PrintJob::new("報告書", |doc| {
            doc.add_page();
        });
        let ended = outcomes.clone();
        job.on_finish(move |outcome| ended.borrow_mut().push(outcome.clone()));

        let pages = prepare_print_for_test(window, &job).unwrap();
        assert_eq!(document().title(), "報告書", "保存するときの名前になる");
        assert!(
            prepare_print_for_test(window, &job).is_err(),
            "印刷の間は次を断る"
        );
        fire("beforeprint");
        assert!(pages.is_connected());
        assert!(outcomes.borrow().is_empty());
        fire("afterprint");
        assert!(matches!(outcomes.borrow()[..], [PrintOutcome::Unknown]));
        assert_eq!(document().title(), title);
        // 紙に写し終える前に合図を送るブラウザがあるので、まだ残っている。
        assert!(pages.is_connected());

        // ユーザーがページを印刷しようとしたら、もう混ざらない。
        fire("beforeprint");
        assert!(!pages.is_connected());
        fire("afterprint");
        assert_eq!(outcomes.borrow().len(), 1);

        // 済んだ後は続けて印刷でき、前のページは残らない。
        let first = prepare_print_for_test(window, &job).unwrap();
        fire("beforeprint");
        fire("afterprint");
        let second = prepare_print_for_test(window, &job).unwrap();
        assert!(!first.is_connected() && second.is_connected());

        // 何も起こさないブラウザでも、次の操作で終わりが伝わる。
        press_a_key();
        assert!(!second.is_connected());
        assert_eq!(outcomes.borrow().len(), 3);
        assert_eq!(document().title(), title);
    });
}

/// Firefox は `afterprint` をダイアログを開いたときに送り、`window.print()` は閉じて
/// から戻る。閉じる前に終わりを伝えないことを、すり替えた `window.print()` で確かめる。
#[wasm_bindgen_test]
async fn a_print_ends_when_the_dialog_closes() {
    let page = web_sys::window().unwrap();
    let ended = Rc::new(Cell::new(0));
    let during = Rc::new(Cell::new(None));
    let stub = Closure::<dyn FnMut()>::new({
        let (ended, during) = (ended.clone(), during.clone());
        move || {
            fire("beforeprint");
            fire("afterprint");
            during.set(Some((ended.get(), document().title())));
        }
    });
    let name = JsValue::from_str("print");
    let original = js_sys::Reflect::get(&page, &name).unwrap();
    js_sys::Reflect::set(&page, &name, stub.as_ref()).unwrap();

    let job = PrintJob::new("報告書", |doc| {
        doc.add_page();
    });
    let count = ended.clone();
    job.on_finish(move |_| count.set(count.get() + 1));
    let title = document().title();
    run_for_test(move |ui| {
        let window = ui.window("印刷", 300.0, 200.0)?;
        window.print(&job)?;
        window.native_element().remove();
        Ok(())
    })
    .expect("テスト用の UI");
    let waited = js_sys::Promise::new(&mut |resolve, _| {
        page.set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, 50)
            .unwrap();
    });
    wasm_bindgen_futures::JsFuture::from(waited).await.unwrap();
    js_sys::Reflect::set(&page, &name, &original).unwrap();

    assert_eq!(during.take(), Some((0, "報告書".to_string())));
    assert_eq!(ended.get(), 1);
    assert_eq!(document().title(), title);
    press_a_key();
}
