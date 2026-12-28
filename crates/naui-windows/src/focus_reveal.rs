//! Shows where the keys moved the focus, in the `Scroll` around a list that scrolls itself.
//!
//! A `List` or `Table` that scrolls itself turns `BringIntoViewOnFocusChange` off, because
//! XAML would also move its own rows (see `List::update_window`). That stops the request at
//! the list, and the `ScrollViewer`s around it never hear of the focus. So the request is
//! made again here **from the list's outermost element**: it starts outside the list's own
//! `ScrollViewer`, and only the ones around the list move.
//!
//! Only a move by the keys asks for it. A click is on what is already in view, and moving
//! under a pressed button would lose the click. The focus put back after rows are rebuilt,
//! or moved by XAML when its row goes away, is not the user's move either.

use std::cell::Cell;
use std::rc::Rc;

use naui_winui3::Microsoft::UI::Xaml::Controls::{ListView, ScrollViewer};
use naui_winui3::Microsoft::UI::Xaml::Input::{FocusNavigationDirection, GettingFocusEventArgs};
use naui_winui3::Microsoft::UI::Xaml::{
    BringIntoViewOptions, FocusState, FrameworkElement, UIElement,
};
use windows::Foundation::{IReference, PropertyValue, Rect, TypedEventHandler};
use windows_core::Interface;

use crate::ui_thread::UiThreadCell;

/// Whether the focus now coming into a list is moved by Tab (or another way of going to the
/// next control), read once its `GotFocus` arrives.
#[derive(Clone, Default)]
pub(crate) struct TabbedInto(Rc<Cell<bool>>);

impl TabbedInto {
    /// Starts watching the focus coming into `list_view` or moving within it.
    pub(crate) fn watch(&self, list_view: &ListView) -> windows_core::Result<()> {
        let state = UiThreadCell::new(self.0.clone());
        let getting = TypedEventHandler::<UIElement, GettingFocusEventArgs>::new(move |_, args| {
            if let Some(args) = args.as_ref() {
                // `Focus` での移動とクリックには向きが無い。`GotFocus` が届く前に行の組み立て
                // 直しが `Focus` で付け直すことがあるので、向きが無いだけでは取り消さない。
                let tabbed = args
                    .Direction()
                    .is_ok_and(|direction| direction != FocusNavigationDirection::None);
                let clicked = args.FocusState() == Ok(FocusState::Pointer);
                if tabbed || clicked {
                    let _ = state.try_with_mut(|flag| flag.set(tabbed));
                }
            }
            Ok(())
        });
        list_view.GettingFocus(&getting)?;
        Ok(())
    }

    /// Whether Tab moved the focus, asked once for each move.
    pub(crate) fn take(&self) -> bool {
        self.0.take()
    }
}

/// Asks the `ScrollViewer`s around a list to show `focused`, an element in the list.
///
/// `frame` is the list's outermost element and `scroll` its own `ScrollViewer`, which does
/// not move. The part of `focused` that it has out of view is left out of the request.
pub(crate) fn reveal_around(frame: &UIElement, scroll: &ScrollViewer, focused: &UIElement) {
    let _ = try_reveal_around(frame, scroll, focused);
}

fn try_reveal_around(
    frame: &UIElement,
    scroll: &ScrollViewer,
    focused: &UIElement,
) -> windows_core::Result<()> {
    let bounds = |element: &UIElement, width: f64, height: f64| {
        element.TransformToVisual(frame)?.TransformBounds(Rect {
            X: 0.0,
            Y: 0.0,
            Width: width as f32,
            Height: height as f32,
        })
    };
    let size = focused.cast::<FrameworkElement>()?;
    let target = bounds(focused, size.ActualWidth()?, size.ActualHeight()?)?;
    let view = bounds(
        &scroll.cast()?,
        scroll.ViewportWidth()?,
        scroll.ViewportHeight()?,
    )?;
    let Some(shown) = overlap(target, view) else {
        return Ok(());
    };
    let options = BringIntoViewOptions::new()?;
    options.SetTargetRect(&PropertyValue::CreateRect(shown)?.cast::<IReference<Rect>>()?)?;
    frame.StartBringIntoViewWithOptions(&options)
}

/// The part two rectangles share. `None` if there is none.
fn overlap(a: Rect, b: Rect) -> Option<Rect> {
    let left = a.X.max(b.X);
    let top = a.Y.max(b.Y);
    let width = (a.X + a.Width).min(b.X + b.Width) - left;
    let height = (a.Y + a.Height).min(b.Y + b.Height) - top;
    (width > 0.0 && height > 0.0).then_some(Rect {
        X: left,
        Y: top,
        Width: width,
        Height: height,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, y: f32, width: f32, height: f32) -> Rect {
        Rect {
            X: x,
            Y: y,
            Width: width,
            Height: height,
        }
    }

    #[test]
    fn 見えている部分だけを頼む() {
        let view = rect(0.0, 30.0, 200.0, 100.0);
        // 中に収まる行はそのまま。
        assert_eq!(
            overlap(rect(0.0, 50.0, 200.0, 20.0), view),
            Some(rect(0.0, 50.0, 200.0, 20.0))
        );
        // 上の端で切れた行は、見えている下側だけ。
        assert_eq!(
            overlap(rect(0.0, 20.0, 200.0, 20.0), view),
            Some(rect(0.0, 30.0, 200.0, 10.0))
        );
        // 見えない行は頼まない。
        assert_eq!(overlap(rect(0.0, 130.0, 200.0, 20.0), view), None);
    }
}
