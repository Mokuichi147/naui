//! Operations every widget has (show/hide / focus / tooltip).
//!
//! The target is the view placed in the parent
//! ([`Widget::native_view`](crate::Widget::native_view)).

use objc2::rc::Retained;
use objc2::runtime::NSObjectProtocol;
use objc2::{ClassType, MainThreadMarker, MainThreadOnly};
use objc2_foundation::NSString;
use objc2_ui_kit::{
    NSObjectUIAccessibility, UIAccessibilityContainerType, UIToolTipInteraction, UIView,
};

use crate::view_data;

fn sync(view: &UIView) {
    let hidden = view_data::existing(view)
        .is_some_and(|data| data.app_hidden.get() || data.container_hidden.get());
    if view.isHidden() != hidden {
        if hidden {
            // 隠れた欄にキーボードを残さない (AppKit は隠すとフォーカスを外す)。
            if let Some(focused) = crate::keys::first_responder_in(view) {
                focused.resignFirstResponder();
            }
        }
        view.setHidden(hidden);
        crate::layout::invalidate(view);
    }
}

/// Whether it is shown. When hidden, it is left out of the layout.
pub(crate) fn set_visible(view: &UIView, visible: bool) {
    view_data::of(view).app_hidden.set(!visible);
    sync(view);
}

pub(crate) fn is_visible(view: &UIView) -> bool {
    !view_data::existing(view).is_some_and(|data| data.app_hidden.get())
}

/// Hides / shows it for a container's reasons. Remembered separately from the
/// app's [`set_visible`].
pub(crate) fn set_hidden_by_container(view: &UIView, hidden: bool) {
    view_data::of(view).container_hidden.set(hidden);
    sync(view);
}

/// Whether the view and everything around it is shown.
pub(crate) fn is_shown(view: &UIView) -> bool {
    use crate::layout::RetainView;
    let mut current = Some(view.retain_view());
    while let Some(view) = current {
        if view.isHidden() {
            return false;
        }
        current = view.superview();
    }
    view.window().is_some()
}

/// Moves keyboard focus here. `true` if it moved.
///
/// If the widget itself cannot take focus, focus moves to the first descendant that
/// can. It cannot move while not in a window, hidden, or disabled.
pub(crate) fn request_focus(view: &UIView) -> bool {
    if !is_shown(view) {
        return false;
    }
    let Some(target) = focus_target(view) else {
        return false;
    };
    target.isFirstResponder() || target.becomeFirstResponder()
}

fn focus_target(view: &UIView) -> Option<Retained<UIView>> {
    use crate::layout::RetainView;
    if view.isHidden() || !view.isUserInteractionEnabled() {
        return None;
    }
    let disabled = view
        .downcast_ref::<objc2_ui_kit::UIControl>()
        .is_some_and(|control| !control.isEnabled());
    if view.canBecomeFirstResponder() && !disabled {
        return Some(view.retain_view());
    }
    view.subviews()
        .iter()
        .find_map(|child| focus_target(&child))
}

/// Moves the focus to the next or previous view under `root` that can take it, wrapping
/// around at the ends. `true` if it moved to another one.
pub(crate) fn move_focus(root: &UIView, forward: bool) -> bool {
    if !is_shown(root) {
        return false;
    }
    let mut stops = Vec::new();
    collect_stops(root, &mut stops);
    if !forward {
        stops.reverse();
    }
    // `UISearchBar` のように、中の欄が first responder になるものもある。
    let current = stops
        .iter()
        .position(|view| crate::keys::first_responder_in(view).is_some());
    let start = current.map_or(0, |index| index + 1);
    for step in 0..stops.len() {
        let index = (start + step) % stops.len();
        if Some(index) == current {
            return false;
        }
        let accepted = stops[index].becomeFirstResponder();
        // 断られていないのに移っていなければ、通知を受けたアプリが別の場所へ動かした。
        // 結果を見て決め、その先へは行かない。
        let left = current
            .is_none_or(|current| crate::keys::first_responder_in(&stops[current]).is_none());
        if accepted || (current.is_some() && left) {
            return left && crate::keys::first_responder_in(root).is_some();
        }
    }
    false
}

/// The views under `view` that can take the focus, in the order of the view tree. What
/// is inside such a view is part of it.
fn collect_stops(view: &UIView, stops: &mut Vec<Retained<UIView>>) {
    use crate::layout::RetainView;
    if view.isHidden() || !view.isUserInteractionEnabled() {
        return;
    }
    let disabled = view
        .downcast_ref::<objc2_ui_kit::UIControl>()
        .is_some_and(|control| !control.isEnabled());
    if disabled {
        return;
    }
    if view.canBecomeFirstResponder() {
        stops.push(view.retain_view());
        return;
    }
    view.subviews()
        .iter()
        .for_each(|child| collect_stops(&child, stops));
}

/// The description shown when the pointer of a trackpad or mouse hovers over it.
/// `None` removes it.
pub(crate) fn set_tooltip(view: &UIView, text: Option<&str>) {
    let data = view_data::of(view);
    let previous = data.tooltip.borrow_mut().take();
    if let Some(previous) = previous {
        view.removeInteraction(objc2::runtime::ProtocolObject::from_ref(&*previous));
    }
    let Some(text) = text.filter(|text| !text.is_empty()) else {
        return;
    };
    let mtm = MainThreadMarker::from(view);
    let interaction = UIToolTipInteraction::initWithDefaultToolTip(
        UIToolTipInteraction::alloc(mtm),
        &NSString::from_str(text),
    );
    view.addInteraction(objc2::runtime::ProtocolObject::from_ref(&*interaction));
    *data.tooltip.borrow_mut() = Some(interaction);
}

/// Has `part` stand for the whole widget `view` to screen readers: a container itself
/// is not read out.
pub(crate) fn set_accessible_target(view: &UIView, part: &UIView) {
    use crate::layout::RetainView;
    *view_data::of(view).accessible.borrow_mut() = Some(part.retain_view());
}

/// The name reported to screen readers (`accessibilityLabel`). `None` removes it.
pub(crate) fn set_accessible_label(view: &UIView, text: Option<&str>) {
    let mtm = MainThreadMarker::from(view);
    let part = view_data::existing(view).and_then(|data| data.accessible.borrow().clone());
    let text = text.map(NSString::from_str);
    if let Some(part) = part {
        part.setAccessibilityLabel(text.as_deref(), mtm);
        return;
    }
    if view.isKindOfClass(crate::layout::Container::class()) {
        // 並べるだけのビューは、まとまりの名前として読み上げさせる。
        // SAFETY: NSObject が持つ属性で、値は UIKit の列挙。
        let _: () = unsafe {
            objc2::msg_send![view, setAccessibilityContainerType: UIAccessibilityContainerType::SemanticGroup]
        };
    }
    view.setAccessibilityLabel(text.as_deref(), mtm);
}
