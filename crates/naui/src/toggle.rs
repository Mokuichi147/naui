use crate::sys;
use naui_core::TextColor;

/// An on/off switch (`GtkSwitch`).
#[derive(Clone)]
pub struct Toggle(pub(crate) sys::Toggle);

impl_widget!(Toggle);

impl Toggle {
    /// Whether it is on.
    #[inline]
    pub fn is_on(&self) -> bool {
        self.0.is_on()
    }

    /// Switches it from code. `on_toggle` is not called.
    #[inline]
    pub fn set_on(&self, on: bool) {
        self.0.set_on(on)
    }

    /// The label's color role. The default is [`TextColor::Default`].
    ///
    /// The colors are those of [`Label::set_color`](crate::Label::set_color). Only the
    /// text takes the color, not the switch.
    #[inline]
    pub fn set_color(&self, color: TextColor) {
        self.0.set_color(color)
    }

    #[inline]
    pub fn set_enabled(&self, enabled: bool) {
        self.0.set_enabled(enabled)
    }

    /// Called with the new state every time the user switches it.
    #[inline]
    pub fn on_toggle(&self, f: impl FnMut(bool) + 'static) {
        self.0.on_toggle(f)
    }

    /// Clicks it the way the user does: it switches and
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
