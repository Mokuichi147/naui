//! Operations every widget has (show/hide / focus / tooltip).
//!
//! The target is the element placed in the parent
//! ([`Widget::native_element`](crate::Widget::native_element)).

use std::cell::Cell;
use std::rc::Rc;

use wasm_bindgen::JsCast;
use web_sys::{Document, Element, HtmlElement, HtmlInputElement, Node};

use crate::widgets::Listener;

/// The marker on elements the app hid.
///
/// naui writes an inline `display` (`flex` and so on) per widget, so the `hidden`
/// attribute loses to it. A single rule applying `display: none` with `!important`
/// to this attribute is added to the document, making it stronger than the inline
/// setting. It also keeps it separate from the `hidden` attribute naui uses
/// internally (tab contents and so on).
const HIDDEN_ATTR: &str = "data-naui-hidden";
/// The id of the `<style>` holding that rule.
const STYLE_ID: &str = "naui-interaction-style";
const STYLE_RULES: &str = "[data-naui-hidden] { display: none !important; }";

/// Descendants that can take focus. Focus moves to the first one that accepts it.
const FOCUSABLE: &str = "input:not([type=hidden]), select, textarea, button, a[href], \
                         summary, [contenteditable=true], [tabindex]:not([tabindex='-1'])";

pub(crate) fn set_visible(element: &Element, visible: bool) {
    if visible {
        let _ = element.remove_attribute(HIDDEN_ATTR);
        return;
    }
    if let Some(document) = element.owner_document() {
        ensure_style(&document, STYLE_ID, STYLE_RULES);
    }
    let _ = element.set_attribute(HIDDEN_ATTR, "");
}

pub(crate) fn is_visible(element: &Element) -> bool {
    !element.has_attribute(HIDDEN_ATTR)
}

/// Adds a `<style>` holding `rules` to the document, once per `id`.
pub(crate) fn ensure_style(document: &Document, id: &str, rules: &str) {
    if document.get_element_by_id(id).is_some() {
        return;
    }
    let Ok(style) = document.create_element("style") else {
        return;
    };
    style.set_id(id);
    style.set_text_content(Some(rules));
    let parent: Option<Element> = document
        .head()
        .map(Into::into)
        .or_else(|| document.document_element());
    if let Some(parent) = parent {
        let _ = parent.append_child(&style);
    }
}

/// Moves keyboard focus here. `true` if it moved.
pub(crate) fn request_focus(element: &Element) -> bool {
    if !element.is_connected() {
        return false;
    }
    let Some(document) = element.owner_document() else {
        return false;
    };
    if try_focus(&document, element) {
        return true;
    }
    let Ok(candidates) = element.query_selector_all(FOCUSABLE) else {
        return false;
    };
    (0..candidates.length())
        .filter_map(|index| candidates.item(index))
        .filter_map(|node| node.dyn_into::<Element>().ok())
        .any(|candidate| try_focus(&document, &candidate))
}

/// The elements that make a focus scope of their own while shown.
const SCOPES: &str = "[popover], dialog[open]";

/// What Tab stops at besides [`FOCUSABLE`].
const FRAMES: &str = "iframe";

/// Moves the focus to the next or previous element in the Tab order. `true` if it
/// moved to another element.
///
/// Browsers have no call that presses Tab, so naui goes through the elements in
/// document order, which is the Tab order as long as no `tabindex` is positive (naui
/// sets none). It stays inside `window`, or inside the dialog or popover that has the
/// focus, and wraps around at the ends.
pub(crate) fn move_focus(window: &Element, forward: bool) -> bool {
    let Some(document) = window.owner_document() else {
        return false;
    };
    let before = document.active_element();
    let scope = focus_scope(&document, window, before.as_ref());
    let stops = tab_stops(&scope);
    let Some(order) = visiting_order(&stops, before.as_ref(), forward) else {
        return false;
    };
    // 移れない要素 (隠れている・無効) では何のイベントも出ない。出たのに移って
    // いなければ、通知を受けたアプリが別の場所へ動かしたので、そこで止める。
    let touched = Rc::new(Cell::new(false));
    let _listeners = ["focusin", "focusout"].map(|event| {
        let touched = touched.clone();
        Listener::attach_reentrant(&document, event, move |_| touched.set(true))
    });
    for index in order {
        if try_focus(&document, &stops[index]) || touched.get() {
            break;
        }
    }
    let after = document.active_element();
    after != before && after.is_some_and(|after| Some(&after) != document.body().as_deref())
}

/// Where the focus moves around: the dialog or popover it is in, a dialog that is open
/// (everything outside a modal one is inert), or the window.
fn focus_scope(document: &Document, window: &Element, active: Option<&Element>) -> Element {
    if let Some(Ok(Some(scope))) = active.map(|active| active.closest(SCOPES)) {
        return scope;
    }
    document
        .query_selector_all("dialog[open]")
        .ok()
        .and_then(|dialogs| dialogs.item(dialogs.length().checked_sub(1)?))
        .and_then(|dialog| dialog.dyn_into().ok())
        .unwrap_or_else(|| window.clone())
}

/// The elements in `scope` Tab can stop at, in document order. Whether they are shown
/// and enabled is left to the browser, which refuses the focus otherwise.
fn tab_stops(scope: &Element) -> Vec<Element> {
    let Ok(found) = scope.query_selector_all(&format!("{FOCUSABLE}, {FRAMES}")) else {
        return Vec::new();
    };
    (0..found.length())
        .filter_map(|index| found.item(index)?.dyn_into::<Element>().ok())
        .filter(|element| {
            element
                .dyn_ref::<HtmlElement>()
                .is_some_and(|html| html.tab_index() >= 0)
        })
        .filter(|element| {
            // 中のポップオーバーは、中にフォーカスがあるときだけ巡る。
            element.closest(SCOPES).ok().flatten() == scope.closest(SCOPES).ok().flatten()
        })
        .filter(|element| !is_passed_over_radio(scope, element))
        .collect()
}

/// A radio group is one stop: the option that is on, or any of them while none is.
fn is_passed_over_radio(scope: &Element, element: &Element) -> bool {
    let Some(radio) = element
        .dyn_ref::<HtmlInputElement>()
        .filter(|input| input.type_() == "radio" && !input.checked() && !input.name().is_empty())
    else {
        return false;
    };
    radios_of(scope, &radio.name()).any(|other| other.checked() && !other.disabled())
}

fn radios_of(scope: &Element, name: &str) -> impl Iterator<Item = HtmlInputElement> {
    let name = name.to_string();
    let radios = scope.query_selector_all("input[type=radio]").ok();
    let length = radios.as_ref().map_or(0, |radios| radios.length());
    (0..length)
        .filter_map(move |index| radios.as_ref()?.item(index)?.dyn_into().ok())
        .filter(move |radio: &HtmlInputElement| radio.name() == name)
}

/// The indices of `stops` in the order to try them, starting after (or before) `active`
/// and wrapping around, without `active` itself. `None` if there is nothing to try.
fn visiting_order(
    stops: &[Element],
    active: Option<&Element>,
    forward: bool,
) -> Option<Vec<usize>> {
    // `active` より前にある要素の数。どこにも無ければ、先頭 (末尾) から始まる。
    let before = active.map_or(0, |active| {
        stops
            .iter()
            .filter(|stop| {
                let position = active.compare_document_position(stop);
                position & Node::DOCUMENT_POSITION_PRECEDING != 0
            })
            .count()
    });
    // 同じグループのラジオからは、グループの外へ出る。
    let group = active
        .and_then(|active| active.dyn_ref::<HtmlInputElement>())
        .filter(|input| input.type_() == "radio" && !input.name().is_empty())
        .map(|input| input.name());
    let passed = |stop: &Element| {
        Some(stop) == active
            || group.as_ref().is_some_and(|group| {
                stop.dyn_ref::<HtmlInputElement>()
                    .is_some_and(|input| input.type_() == "radio" && input.name() == *group)
            })
    };
    let count = stops.len();
    let order: Vec<usize> = (0..count)
        .map(|step| {
            if forward {
                (before + step) % count
            } else {
                (before + count - 1 - step) % count
            }
        })
        .filter(|&index| !passed(&stops[index]))
        .collect();
    (!order.is_empty()).then_some(order)
}

/// Whether it moved is judged by whether the browser made that element the
/// `activeElement` (`focus()` on hidden or disabled elements does nothing).
fn try_focus(document: &Document, element: &Element) -> bool {
    let Some(html) = element.dyn_ref::<HtmlElement>() else {
        return false;
    };
    // WebKit は、隠すための `<style>` を入れた直後だと、まだ計算していない
    // スタイルで「表示されている」と判断してフォーカスを移してしまう。
    // 大きさを読んでスタイルとレイアウトを先に済ませる。
    let _ = html.offset_width();
    let _ = html.focus();
    document
        .active_element()
        .is_some_and(|active| &active == element)
}

pub(crate) fn set_tooltip(element: &Element, text: Option<&str>) {
    match text {
        Some(text) => {
            let _ = element.set_attribute("title", text);
        }
        None => {
            let _ = element.remove_attribute("title");
        }
    }
}

/// The name reported to screen readers (`aria-label`). `None` removes it.
pub(crate) fn set_accessible_label(element: &Element, text: Option<&str>) {
    // 画像と動画の枠は名前を持てない `<div>` なので、中の `<img>` / `<video>` に付ける。
    let inner = crate::layout::is_picture(element)
        .then(|| element.first_element_child())
        .flatten();
    let element = inner.as_ref().unwrap_or(element);
    match text {
        Some(text) => {
            let _ = element.set_attribute("aria-label", text);
        }
        None => {
            let _ = element.remove_attribute("aria-label");
        }
    }
}
