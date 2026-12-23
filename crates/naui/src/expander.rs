use crate::sys;
use crate::AsWidget;
use naui_core::TextColor;

/// A container whose contents are shown and hidden by clicking its heading
/// (`GtkExpander`).
#[derive(Clone)]
pub struct Expander(pub(crate) sys::Expander);

impl_widget!(Expander);

impl Expander {
    /// The heading text.
    #[inline]
    pub fn text(&self) -> String {
        self.0.text()
    }

    #[inline]
    pub fn set_text(&self, text: &str) {
        self.0.set_text(text)
    }

    /// The heading's color role. The default is [`TextColor::Default`].
    ///
    /// The colors are those of [`Label::set_color`](crate::Label::set_color). Only the
    /// text takes the color, not the triangle or the content.
    #[inline]
    pub fn set_color(&self, color: TextColor) {
        self.0.set_color(color)
    }

    /// Whether it is expanded.
    #[inline]
    pub fn is_expanded(&self) -> bool {
        self.0.is_expanded()
    }

    /// Expands or collapses it from code. `on_toggle` is not called.
    #[inline]
    pub fn set_expanded(&self, expanded: bool) {
        self.0.set_expanded(expanded)
    }

    #[inline]
    pub fn set_enabled(&self, enabled: bool) {
        self.0.set_enabled(enabled)
    }

    /// The contents to collapse. Each call replaces them.
    #[inline]
    pub fn set_child(&self, child: &dyn AsWidget) {
        self.0.set_child(child.as_widget().as_backend())
    }

    /// Called with the new state every time the user expands or collapses it.
    #[inline]
    pub fn on_toggle(&self, f: impl FnMut(bool) + 'static) {
        self.0.on_toggle(f)
    }

    /// Clicks the heading the way the user does: it expands or collapses and
    /// [`on_toggle`](Self::on_toggle) is called with the new state. Does nothing
    /// while disabled.
    ///
    /// For tests and automation. The notification arrives before this returns. See
    /// [Testing apps](crate::guide#testing-apps).
    #[inline]
    pub fn click(&self) {
        self.0.click()
    }
}
