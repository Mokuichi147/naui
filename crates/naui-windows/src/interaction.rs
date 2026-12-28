//! Operations every widget has (show/hide / focus / tooltip).
//!
//! The target is the element placed in the parent
//! ([`Widget::native_element`](crate::Widget::native_element)). Even for widgets that
//! wrap their content in another element, the visual tree is walked so that focus
//! reaches the inner field.

use naui_winui3::Microsoft::UI::Xaml::Controls::ToolTipService;
use naui_winui3::Microsoft::UI::Xaml::Input::{
    FindNextElementOptions, FocusManager, FocusNavigationDirection,
};
use naui_winui3::Microsoft::UI::Xaml::Media::VisualTreeHelper;
use naui_winui3::Microsoft::UI::Xaml::{
    DependencyObject, FocusState, FrameworkElement, UIElement, Visibility,
};
use windows::Foundation::PropertyValue;
use windows_core::{IInspectable, Interface, HSTRING};

use crate::keys::same;

/// Whether it is shown. An element set to `Collapsed` takes no space in layout.
pub(crate) fn set_visible(element: &UIElement, visible: bool) {
    let _ = element.SetVisibility(if visible {
        Visibility::Visible
    } else {
        Visibility::Collapsed
    });
    // Stack は隠れた子に行 (列) を持たせないので、並べ直す。
    if let Ok(framework) = element.cast::<FrameworkElement>() {
        crate::layout::rearrange_parent_stack(&framework);
    }
}

pub(crate) fn is_visible(element: &UIElement) -> bool {
    element
        .Visibility()
        .map_or(true, |v| v == Visibility::Visible)
}

/// Moves keyboard focus here. `true` if it moved.
///
/// If the widget itself cannot take focus, focus moves to the first descendant that
/// can. `UIElement.Focus` refuses before it is on screen, while hidden, or while
/// disabled.
pub(crate) fn request_focus(element: &UIElement) -> bool {
    // ビジュアルツリーに載っていない要素は `XamlRoot` を持たない。
    if element.XamlRoot().is_err() {
        return false;
    }
    element
        .cast::<DependencyObject>()
        .is_ok_and(|object| focus_first(&object))
}

fn focus_first(object: &DependencyObject) -> bool {
    if let Ok(element) = object.cast::<UIElement>() {
        if !is_visible(&element) {
            return false;
        }
        if element.Focus(FocusState::Programmatic).unwrap_or(false) {
            return true;
        }
    }
    let count = VisualTreeHelper::GetChildrenCount(object).unwrap_or(0);
    (0..count)
        .filter_map(|index| VisualTreeHelper::GetChild(object, index).ok())
        .any(|child| focus_first(&child))
}

/// Moves the focus to the next or previous control in the Tab order of the window
/// `root` is in. `true` if it moved to another control.
///
/// An open `ContentDialog` or `Flyout` keeps the focus inside.
pub(crate) fn move_focus(root: &UIElement, forward: bool) -> bool {
    let Ok(xaml_root) = root.XamlRoot() else {
        return false;
    };
    // デスクトップアプリでは探す範囲を渡さないと失敗し、`Next` / `Previous` は
    // `XamlRoot.Content` そのものを渡したときだけ通る (ほかの要素は E_INVALIDARG)。
    let Ok(content) = xaml_root
        .Content()
        .and_then(|content| content.cast::<DependencyObject>())
    else {
        return false;
    };
    let focused = || {
        FocusManager::GetFocusedElementWithRoot(&xaml_root)
            .and_then(|element| element.cast::<DependencyObject>())
            .ok()
    };
    let before = focused();
    let moved = || match (&before, focused()) {
        (_, None) => false,
        (None, Some(_)) => true,
        (Some(before), Some(after)) => !same(before, &after),
    };

    let direction = if forward {
        FocusNavigationDirection::Next
    } else {
        FocusNavigationDirection::Previous
    };
    let _ = FindNextElementOptions::new().and_then(|options| {
        options.SetSearchRoot(&content)?;
        FocusManager::TryMoveFocusWithOptions(direction, &options)
    });
    if moved() {
        return true;
    }
    // 端では、XAML はフォーカスをウィンドウの側へ返そうとして動かさないことがある。
    // 反対の端へ回り込ませる。ダイアログなどの中からは、外へ出さない。
    if before
        .as_ref()
        .is_some_and(|before| !is_within(before, &content))
    {
        return false;
    }
    let edge = if forward {
        FocusManager::FindFirstFocusableElement(&content)
    } else {
        FocusManager::FindLastFocusableElement(&content)
    };
    if let Ok(edge) = edge.and_then(|edge| edge.cast::<UIElement>()) {
        let _ = edge.Focus(FocusState::Programmatic);
    }
    moved()
}

/// Whether `object` is `ancestor` or in the visual tree under it. Popups are not under
/// the window's content.
fn is_within(object: &DependencyObject, ancestor: &DependencyObject) -> bool {
    let mut current = Some(object.clone());
    while let Some(object) = current {
        if same(&object, ancestor) {
            return true;
        }
        current = VisualTreeHelper::GetParent(&object).ok();
    }
    false
}

/// The description shown when the pointer hovers over it. `None` removes it.
pub(crate) fn set_tooltip(element: &UIElement, text: Option<&str>) {
    let Ok(object) = element.cast::<DependencyObject>() else {
        return;
    };
    match text.map(|text| PropertyValue::CreateString(&HSTRING::from(text))) {
        Some(Ok(tip)) => {
            let _ = ToolTipService::SetToolTip(&object, &tip);
        }
        Some(Err(_)) => {}
        None => {
            let _ = ToolTipService::SetToolTip(&object, None::<&IInspectable>);
        }
    }
}

/// The name reported to screen readers (`AutomationProperties.Name`). `None` removes
/// it.
pub(crate) fn set_accessible_label(element: &UIElement, text: Option<&str>) {
    use naui_winui3::Microsoft::UI::Xaml::Automation::AutomationProperties;
    use naui_winui3::Microsoft::UI::Xaml::DependencyObject;
    use windows_core::{Interface, HSTRING};
    let Ok(object) = element.cast::<DependencyObject>() else {
        return;
    };
    let _ = AutomationProperties::SetName(&object, &HSTRING::from(text.unwrap_or("")));
}
