//! The interface every widget has, and the basic controls.
//!
//! Every handle is an `Rc<Inner>`, and `Inner` holds the Retained native object and
//! its targets. Cloning a handle still leaves one native object.

use objc2::rc::Retained;
use objc2_ui_kit::UIView;

/// The common interface implemented by naui's widgets.
pub trait Widget: 'static {
    /// The corresponding UIKit view. Public as a backend-specific escape hatch.
    fn native_view(&self) -> Retained<UIView>;

    #[doc(hidden)]
    fn boxed_clone(&self) -> Box<dyn Widget>;
}

/// Implements [`Widget`] for a handle whose `Inner` has a field `native`, a `Retained`
/// `UIView` or subclass of it.
macro_rules! impl_widget {
    ($t:ty) => {
        impl crate::widgets::Widget for $t {
            fn native_view(&self) -> objc2::rc::Retained<objc2_ui_kit::UIView> {
                let view: &objc2_ui_kit::UIView = self.0.native.as_ref();
                objc2::Message::retain(view)
            }
            fn boxed_clone(&self) -> Box<dyn crate::widgets::Widget> {
                Box::new(self.clone())
            }
        }

        crate::widgets::impl_sizing!($t);
    };
}

/// Operations every widget has (show/hide / focus / tooltip).
macro_rules! impl_interaction {
    ($t:ty) => {
        impl $t {
            /// Whether it is shown. Shown by default.
            ///
            /// A hidden widget takes no space in a `Stack`. In a `Grid`, its cell remains.
            pub fn set_visible(&self, visible: bool) {
                crate::interaction::set_visible(
                    &<$t as crate::widgets::Widget>::native_view(self),
                    visible,
                );
            }

            /// The visibility set with [`set_visible`](Self::set_visible). Stays `true` even
            /// if a parent is hidden.
            pub fn is_visible(&self) -> bool {
                crate::interaction::is_visible(&<$t as crate::widgets::Widget>::native_view(self))
            }

            /// Moves keyboard focus here. `true` if it moved.
            ///
            /// If the widget itself cannot take focus (containers, for example), focus moves to
            /// the first thing inside that can. `false` before it is shown, while hidden, or
            /// while disabled.
            pub fn request_focus(&self) -> bool {
                crate::interaction::request_focus(&<$t as crate::widgets::Widget>::native_view(
                    self,
                ))
            }

            /// The description shown when a trackpad's or mouse's pointer hovers over it. `None`
            /// removes it.
            pub fn set_tooltip(&self, text: Option<&str>) {
                crate::interaction::set_tooltip(
                    &<$t as crate::widgets::Widget>::native_view(self),
                    text,
                );
            }

            /// The name reported to screen readers. `None` removes it (the visible text is
            /// used).
            ///
            /// Set it when there is no visible text, or the text does not fully convey the
            /// meaning, as with icon-only buttons.
            pub fn set_accessible_label(&self, text: Option<&str>) {
                crate::interaction::set_accessible_label(
                    &<$t as crate::widgets::Widget>::native_view(self),
                    text,
                );
            }

            /// Called with the files dropped onto this widget from another app.
            ///
            /// When widgets with this closure are nested, the innermost one under the
            /// finger takes the drop, and the window's
            /// [`on_file_drop`](crate::Window::on_file_drop) gets only drops no widget
            /// takes. The files are copies in the app's temporary directory. Setting it
            /// again replaces the previous closure.
            pub fn on_file_drop(&self, f: impl FnMut(&[naui_core::FileEntry]) + 'static) {
                crate::file_drop::set_handler(
                    &<$t as crate::widgets::Widget>::native_view(self),
                    f,
                );
            }

            /// Drops `files` onto this widget, handing them to whoever a real drop
            /// here would reach: this widget's `on_file_drop`, the nearest enclosing
            /// widget's, or the window's. The same search as a real drop,
            /// started from this widget's view instead of the point under the finger. For tests and automation.
            pub fn drop_files(&self, files: &[naui_core::FileEntry]) {
                crate::file_drop::drop_onto_view(
                    &<$t as crate::widgets::Widget>::native_view(self),
                    files,
                );
            }

            /// Lets data dragged from the rows of a `List` (`set_row_drag`) or the items
            /// of a `Tree` (`set_item_drag`) of this app be dropped onto this widget.
            ///
            /// `accepts` is asked when the drag comes over the widget and decides whether
            /// it can be dropped; `f` runs when it is. Moving the app's own data is up to
            /// `f`: naui moves no rows between widgets. When widgets with this closure are
            /// nested, the innermost one under the finger that accepts the data takes it.
            /// Setting it again replaces the previous closures. A drop onto a text field
            /// inserts the text of the data instead, and drags from other apps do not
            /// arrive.
            pub fn on_drop(
                &self,
                accepts: impl Fn(&naui_core::DragData) -> bool + 'static,
                f: impl FnMut(&naui_core::DragData) + 'static,
            ) {
                crate::drag::set_handler(
                    &<$t as crate::widgets::Widget>::native_view(self),
                    accepts,
                    f,
                );
            }

            /// Drops `data` onto this widget the way the user drops rows (for tests and
            /// automation): this widget's `on_drop`, or else the nearest enclosing
            /// widget's that accepts it, is called before this returns. `false` if none
            /// takes it. A drop onto a text field
            /// arrives nowhere.
            pub fn drop_data(&self, data: &naui_core::DragData) -> bool {
                crate::drag::drop_data(&<$t as crate::widgets::Widget>::native_view(self), data)
            }

            /// Runs `f` when `shortcut` is pressed while keyboard focus is inside this
            /// widget (on it or on anything it contains). Giving the same shortcut again
            /// replaces the closure.
            ///
            /// The focused widget's `on_key_down` comes first, then the shortcuts of the
            /// widgets around the focus from the inside out, then the window's
            /// `on_key_down` and shortcuts, then the menu bar. A shortcut that fires
            /// takes the key, so the focused control does not get it. Invalid shortcuts
            /// never fire.
            pub fn on_shortcut(&self, shortcut: naui_core::Shortcut, f: impl FnMut() + 'static) {
                crate::keys::set_view_shortcut(
                    &<$t as crate::widgets::Widget>::native_view(self),
                    shortcut,
                    f,
                );
            }

            /// Removes a shortcut given with [`on_shortcut`](Self::on_shortcut). Nothing
            /// happens if it was not given.
            pub fn remove_shortcut(&self, shortcut: naui_core::Shortcut) {
                crate::keys::remove_view_shortcut(
                    &<$t as crate::widgets::Widget>::native_view(self),
                    shortcut,
                );
            }

            /// Creates a weak reference. Capture it when touching this widget from its own
            /// notification closures (capturing a `clone()` creates a cycle and it is never
            /// freed).
            pub fn downgrade(&self) -> naui_core::WeakWidget<Self> {
                let weak = std::rc::Rc::downgrade(&self.0);
                naui_core::WeakWidget::new(move || weak.upgrade().map(Self))
            }
        }
    };
}

/// Adds only size specification to types that implement `Widget` by hand.
macro_rules! impl_sizing {
    ($t:ty) => {
        crate::widgets::impl_interaction!($t);

        impl $t {
            /// Sets the size. Each call discards the previous setting.
            ///
            /// It can be called before or after putting the widget into a container; the
            /// parent is laid out again.
            pub fn set_sizing(&self, sizing: naui_core::Sizing) {
                let view = <$t as crate::widgets::Widget>::native_view(self);
                crate::layout::apply_sizing(&view, sizing);
            }
        }
    };
}

pub(crate) use {impl_interaction, impl_sizing, impl_widget};
