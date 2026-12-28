use crate::sys;
use crate::AsWidget;
use crate::{MenuBar, Sidebar, Toolbar};
use naui_core::{
    CloseResponse, EventResponse, FileEntry, KeyEvent, PrintJob, Result, Shortcut, Theme,
    WindowPlacement, WindowState,
};

/// A weak reference for referring to a window from event handlers without holding
/// it strongly.
#[derive(Clone)]
pub struct WeakWindow(pub(crate) sys::WeakWindow);

impl_backend!(WeakWindow);

impl WeakWindow {
    #[inline]
    pub fn upgrade(&self) -> Option<Window> {
        self.0.upgrade().map(Window)
    }
}

/// A top-level window.
///
/// Create it inside the callback passed to `run`. The framework (`GtkApplication`)
/// keeps a reference to it, so dropping the return value does not close it.
#[derive(Clone)]
pub struct Window(pub(crate) sys::Window);

impl_backend!(Window);

impl Window {
    /// Confirmation when the user tries to close the window.
    ///
    /// Returning [`CloseResponse::KeepOpen`] keeps it open (to ask for confirmation
    /// when there are unsaved changes, for example). Not called for
    /// [`close`](Self::close) from code.
    #[inline]
    pub fn on_close_request(&self, f: impl FnMut() -> CloseResponse + 'static) {
        self.0.on_close_request(f)
    }

    /// Tries to close it the way the user does with its close button:
    /// [`on_close_request`](Self::on_close_request) is asked first, and it closes
    /// unless the answer is [`CloseResponse::KeepOpen`]. Without `on_close_request`
    /// it closes.
    ///
    /// **It does nothing on the Web**, where the user has no way to close a window
    /// inside the page and `on_close_request` is never called.
    ///
    /// For tests and automation. See [Testing apps](crate::guide#testing-apps).
    #[inline]
    pub fn request_close(&self) {
        self.0.request_close()
    }

    /// The size of the content area (width, height) in logical pixels, excluding the
    /// header bar and menu bar. With a sidebar attached, it includes the sidebar's
    /// width, as on the other platforms.
    ///
    /// Before it is on screen, this is the size given to `ui.window` or
    /// [`set_size`](Self::set_size).
    #[inline]
    pub fn size(&self) -> (f64, f64) {
        self.0.size()
    }

    /// The position of the window's top-left corner. **It cannot be obtained on Linux,
    /// so this is always `None`.**
    ///
    /// GTK4 has no API to read or move a window's position. On Wayland there is no
    /// mechanism at all for an app to know its window's position (the compositor
    /// decides placement), and GTK4 dropped it on X11 too to match.
    #[inline]
    pub fn position(&self) -> Option<(f64, f64)> {
        self.0.position()
    }

    /// Moves the window. **Does nothing on Linux** (see [`position`](Self::position)).
    #[inline]
    pub fn set_position(&self, x: f64, y: f64) {
        self.0.set_position(x, y)
    }

    /// The current display state.
    ///
    /// Reads the surface state delivered by the compositor (`GdkToplevelState`).
    /// Before it is shown, and after showing until the compositor's first state
    /// arrives, it is the state requested with [`set_state`](Self::set_state) (the
    /// default is [`WindowState::Normal`]).
    ///
    /// **Wayland has no way to know about minimization**, so minimizing does not make
    /// it [`WindowState::Minimized`] (it returns the state from before it was put
    /// away).
    #[inline]
    pub fn state(&self) -> WindowState {
        self.0.state()
    }

    /// Changes the display state. When called before it is shown, it is applied when
    /// shown.
    ///
    /// | Requested state | GTK4 |
    /// | --- | --- |
    /// | `Normal` | `unfullscreen` / `unmaximize` / `unminimize` and `present` |
    /// | `Maximized` | `maximize` |
    /// | `Minimized` | `minimize` |
    /// | `Fullscreen` | `fullscreen` |
    ///
    /// All of these are requests to the compositor, and `state` changes only after the
    /// compositor responds ([`on_state_change`](Self::on_state_change) is called when
    /// it changes). When moving from fullscreen to another state, it is applied after
    /// leaving fullscreen has finished. When restoring from minimized, `present` is
    /// requested in addition to `unminimize` to bring it to the front (X11 window
    /// managers sometimes do not restore it with `unminimize` alone). **On Wayland,
    /// restoring from minimized is not guaranteed** (there is no mechanism for it, and
    /// whether `present` is honored is up to the compositor).
    ///
    /// If you request again before the compositor responds, the unanswered request is
    /// withdrawn before the next one, so you end up in the last state requested.
    ///
    /// Minimizing before showing is the one exception: window managers ignore it when
    /// requested before showing, so it is applied after the window is shown and the
    /// compositor's first state arrives (it appears on screen for a moment).
    #[inline]
    pub fn set_state(&self, state: WindowState) {
        self.0.set_state(state)
    }

    /// Notified when the display state changes. Receives the new
    /// [`state`](Self::state).
    ///
    /// Called both for user actions (header bar buttons, snapping to a screen edge and
    /// so on) and for [`set_state`](Self::set_state).
    #[inline]
    pub fn on_state_change(&self, f: impl FnMut(WindowState) + 'static) {
        self.0.on_state_change(f)
    }

    /// Whether this is the window the user is working in: shown, and in front of the
    /// app's other windows and of other apps.
    ///
    /// A [`Dialog`](crate::Dialog), a [`Sheet`](crate::Sheet), a
    /// [`Popover`](crate::Popover) or a menu opened from the window leaves it active; a
    /// file dialog (on Linux, also the [`ColorPicker`](crate::ColorPicker)'s dialog)
    /// makes it inactive. A window the user can see beside another app's is
    /// inactive while that app is in use. On the Web every shown window is active while
    /// the page is. See
    /// [Active and inactive windows](crate::guide#active-and-inactive-windows).
    #[inline]
    pub fn is_active(&self) -> bool {
        self.0.is_active()
    }

    /// Notified when the window becomes active (`true`) or inactive (`false`): the user
    /// switched to another window or app and came back, or the window was shown,
    /// minimized or closed. Receives the new [`is_active`](Self::is_active).
    ///
    /// For pausing work nobody is looking at and refreshing on return. A window starts
    /// out inactive, so `true` arrives when it is shown and comes to the front. It
    /// arrives on the event loop's next turn and never twice in a row with the same
    /// value, and the window may be closed from inside it.
    #[inline]
    pub fn on_active_change(&self, f: impl FnMut(bool) + 'static) {
        self.0.on_active_change(f)
    }

    /// Makes the window active or inactive whatever the platform says, as if the user
    /// had come back to it or switched away, so that
    /// [`on_active_change`](Self::on_active_change) is called on the event loop's next
    /// turn if that changes [`is_active`](Self::is_active). The platform is not listened
    /// to any more for this window, and nothing moves on screen. A window that is not
    /// shown stays inactive.
    ///
    /// For tests and automation. See [Testing apps](crate::guide#testing-apps).
    #[inline]
    pub fn simulate_active(&self, active: bool) {
        self.0.simulate_active(active)
    }

    /// The size, position and state to save when the app quits, for
    /// [`set_placement`](Self::set_placement) the next time it starts.
    ///
    /// The size and position are those of the normal state: while maximized or in
    /// fullscreen, they are where the window returns to (the same as
    /// [`position`](Self::position)). On Windows the position is counted with the
    /// primary screen's scale instead of this window's, so it comes back to the same
    /// place across screens with different DPIs. A minimized window reports the
    /// state it returns to, never [`WindowState::Minimized`]. **On Linux and the Web the
    /// position is `None`.** On Linux, the size is the last one seen in the normal
    /// state (not while maximized, fullscreen or tiled to a screen edge). On the Web,
    /// it is the size requested with [`set_size`](Self::set_size), because the
    /// browser decides the actual size.
    ///
    /// See [Saving and restoring the window](crate::guide#saving-and-restoring-the-window).
    #[inline]
    pub fn placement(&self) -> WindowPlacement {
        self.0.placement()
    }

    /// Applies a saved [`placement`](Self::placement): the size, then the position,
    /// then the state. Call it before [`show`](Self::show) so the window appears
    /// where it was.
    ///
    /// The position is used only if the window's top edge would be on one of the
    /// screens connected now; a position on a screen that has been disconnected is
    /// skipped. **Linux and the Web restore only the size and state**, and browsers
    /// refuse fullscreen outside a user action, so on the Web only the size applies
    /// at startup.
    #[inline]
    pub fn set_placement(&self, placement: &WindowPlacement) {
        self.0.set_placement(placement)
    }

    /// Whether the user can resize the window by dragging its edges. `true` by default.
    #[inline]
    pub fn is_resizable(&self) -> bool {
        self.0.is_resizable()
    }

    /// Decides whether the user can resize the window.
    ///
    /// Uses `gtk_window_set_resizable`. Turning it off also removes the header bar's
    /// maximize button. [`set_size`](Self::set_size) works either way.
    #[inline]
    pub fn set_resizable(&self, resizable: bool) {
        self.0.set_resizable(resizable)
    }

    /// Notified when the size changes. Receives the new [`size`](Self::size).
    #[inline]
    pub fn on_resize(&self, f: impl FnMut((f64, f64)) + 'static) {
        self.0.on_resize(f)
    }

    /// Called with the files dropped onto the window from the OS (Finder, Explorer,
    /// a file manager).
    ///
    /// A widget under the pointer with its own `on_file_drop` takes the drop instead,
    /// so this gets only the drops no widget takes. Setting it again replaces the
    /// previous closure.
    ///
    /// On the Web the entries carry no path; [`FileEntry::source`] is a `blob:` URL
    /// that stays valid until the next drop onto the same window, or until the
    /// window is dropped. See
    /// [Receiving dropped files](crate::guide#receiving-dropped-files).
    #[inline]
    pub fn on_file_drop(&self, f: impl FnMut(&[FileEntry]) + 'static) {
        self.0.on_file_drop(f)
    }

    /// Drops `files` onto the window where no widget takes them, the way the user
    /// drops files from the OS, so [`on_file_drop`](Self::on_file_drop) is called
    /// with them. Nothing happens if `files` is empty or the window has no
    /// `on_file_drop`. To drop onto a widget, use the widget's `drop_files`.
    ///
    /// Natively the entries arrive as given. On the Web they arrive as the browser
    /// delivers dropped files: an empty file named after each entry, with a `blob:`
    /// URL and no path.
    ///
    /// For tests and automation. See [Testing apps](crate::guide#testing-apps).
    #[inline]
    pub fn drop_files(&self, files: &[FileEntry]) {
        self.0.drop_files(files)
    }

    #[inline]
    pub fn downgrade(&self) -> WeakWindow {
        WeakWindow(self.0.downgrade())
    }

    /// Notified of keys pressed inside this window.
    ///
    /// Keys for which the focused widget's `on_key_down` returned `Continue` arrive
    /// here. Returning `Handled` keeps the key from reaching the widget. Keys pressed
    /// while an IME is composing are not delivered.
    #[inline]
    pub fn on_key_down(&self, f: impl FnMut(&KeyEvent) -> EventResponse + 'static) {
        self.0.on_key_down(f)
    }

    /// Runs `f` when `shortcut` is pressed while this window has keyboard focus.
    /// Giving the same shortcut again replaces the closure;
    /// [`remove_shortcut`](Self::remove_shortcut) takes it away.
    ///
    /// The widgets around the focus (their `on_key_down` and
    /// [shortcuts](crate::Button::on_shortcut)) and this window's
    /// [`on_key_down`](Self::on_key_down) come first, and the [`MenuBar`]'s
    /// shortcuts come after. A shortcut that fires takes the key, so neither the
    /// focused control nor the menu bar gets it. Invalid shortcuts
    /// ([`Shortcut::is_valid`]) never fire. See
    /// [Keyboard shortcuts](crate::guide#keyboard-shortcuts).
    #[inline]
    pub fn on_shortcut(&self, shortcut: Shortcut, f: impl FnMut() + 'static) {
        self.0.on_shortcut(shortcut, f)
    }

    /// Removes a shortcut given with [`on_shortcut`](Self::on_shortcut). Nothing
    /// happens if it was not given.
    #[inline]
    pub fn remove_shortcut(&self, shortcut: Shortcut) {
        self.0.remove_shortcut(shortcut)
    }

    /// Delivers `event` as a key pressed in this window, starting from the widget
    /// that has keyboard focus (move it there with `request_focus`): the
    /// `on_key_down`s and shortcuts in naui's order, then the [`MenuBar`]'s
    /// shortcuts. Returns `Handled` if one of them took the key.
    ///
    /// The key does not reach the focused control itself, so no text is typed and a
    /// control's own keys (a list's arrow keys, a field's Enter) do nothing.
    ///
    /// For tests and automation. See [Testing apps](crate::guide#testing-apps).
    #[inline]
    pub fn send_key(&self, event: &KeyEvent) -> EventResponse {
        self.0.send_key(event)
    }

    /// Moves the focus to the next control in the Tab order, as Tab does. Returns `true`
    /// if it moved to another control.
    ///
    /// It starts from the control that has the focus, or from the first one if none
    /// has, and goes from the last one back to the first. While a
    /// [`Sheet`](crate::Sheet) or a [`Popover`](crate::Popover) opened from this window
    /// has the focus, it moves inside it. `false` when there is nowhere else to go, and
    /// before the window is shown (on the Web it is on the page from the start).
    ///
    /// The Tab order is the platform's: it follows the order of the children in each
    /// container or their position on screen, so add them in the order Tab should visit them. See
    /// [Moving to the next field](crate::guide#moving-to-the-next-field).
    #[inline]
    pub fn focus_next(&self) -> bool {
        self.0.focus_next()
    }

    /// Moves the focus to the previous control in the Tab order, as Shift + Tab does:
    /// [`focus_next`](Self::focus_next) in the other direction. Without a focus it
    /// starts from the last control.
    #[inline]
    pub fn focus_previous(&self) -> bool {
        self.0.focus_previous()
    }

    #[inline]
    pub fn set_title(&self, title: &str) {
        self.0.set_title(title)
    }

    #[inline]
    pub fn title(&self) -> String {
        self.0.title()
    }

    /// The minimum size the user can shrink it to (content width, height). The units
    /// are the same as [`set_size`](Self::set_size).
    ///
    /// Prevents the layout from breaking when it is made too small.
    ///
    /// A GTK4 window never shrinks below its content's minimum size, so the minimum is
    /// set on the content container (the header bar is added on top of that). While a
    /// sidebar is attached, the minimum width applies to the pane right of the sidebar
    /// (it stops at a width larger by the sidebar's width).
    #[inline]
    pub fn set_min_size(&self, width: f64, height: f64) {
        self.0.set_min_size(width, height)
    }

    /// Changes the size of the content area. The units and extent are the same as
    /// [`size`](Self::size), excluding the header bar and menu bar (the same as the
    /// other platforms).
    ///
    /// GTK4's `set_default_size` takes the size of the whole window, so the heights of
    /// the header bar and menu bar strips are added. When called before it is on
    /// screen, it is shown at this size.
    ///
    /// While maximized or in fullscreen (on Windows also while minimized), the window
    /// keeps its frame and this becomes the size it returns to, the same as
    /// [`set_position`](Self::set_position) does with the position. On the Web only
    /// the width is used, as the window's `max-width`.
    #[inline]
    pub fn set_size(&self, width: f64, height: f64) {
        self.0.set_size(width, height)
    }

    /// Replaces the window's content.
    #[inline]
    pub fn set_child(&self, child: &dyn AsWidget) {
        self.0.set_child(child.as_widget().as_backend())
    }

    /// The sidebar attached to the left of the window. Each call replaces it.
    ///
    /// The window's content is replaced with a `GtkPaned`, and the previous content
    /// (header bar, menu bar, child) moves to the pane on its right.
    #[inline]
    pub fn set_sidebar(&self, sidebar: &Sidebar) {
        self.0.set_sidebar(&sidebar.0)
    }

    /// Removes the attached sidebar. Does nothing if none is attached.
    ///
    /// The content of the right pane goes back to being the window's content.
    #[inline]
    pub fn clear_sidebar(&self) {
        self.0.clear_sidebar()
    }

    /// The toolbar attached to the top of the window. Each call replaces it.
    ///
    /// Following GNOME conventions, items are laid out on the left side of the header
    /// bar.
    #[inline]
    pub fn set_toolbar(&self, toolbar: &Toolbar) {
        self.0.set_toolbar(&toolbar.0)
    }

    /// Removes the attached toolbar. Does nothing if none is attached.
    #[inline]
    pub fn clear_toolbar(&self) {
        self.0.clear_toolbar()
    }

    /// The menu bar attached to the top of the window. Each call replaces it.
    ///
    /// The `GtkPopoverMenuBar` goes below the header bar. Item actions are added as a
    /// group of window actions, so accelerators (shortcuts) registered with the
    /// `GtkApplication` work without opening the menu.
    #[inline]
    pub fn set_menu_bar(&self, menu_bar: &MenuBar) {
        self.0.set_menu_bar(&menu_bar.0)
    }

    /// Removes the attached menu bar. Does nothing if none is attached.
    #[inline]
    pub fn clear_menu_bar(&self) {
        self.0.clear_menu_bar()
    }

    /// Shows it on screen and brings it to the front.
    ///
    /// On first show, the content is sized as given to `ui.window` (or to
    /// [`set_size`](Self::set_size) before showing), and the state requested with
    /// [`set_state`](Self::set_state) before showing is applied.
    #[inline]
    pub fn show(&self) {
        self.0.show()
    }

    #[inline]
    pub fn close(&self) {
        self.0.close()
    }

    #[inline]
    pub fn is_visible(&self) -> bool {
        self.0.is_visible()
    }

    /// Shows the platform's print dialog for `job` on this window.
    ///
    /// Returns at once. The user picks the printer, the paper, the copies and which
    /// pages in the dialog, and the job draws its pages for the paper they pick;
    /// [`PrintJob::on_finish`] is called when it is over.
    ///
    /// `Err` when the dialog cannot be shown, for example while another print is in
    /// progress or where the device cannot print. `on_finish` is not called then.
    ///
    /// ```no_run
    /// # fn build(ui: &naui::Ui) -> naui::Result<()> {
    /// use naui::{Point, PrintJob, PrintOutcome, TextColor};
    ///
    /// let window = ui.window("Report", 480.0, 320.0)?;
    /// let job = PrintJob::new("Report", |doc| {
    ///     let page = doc.add_page();
    ///     page.text("Monthly report", Point::new(0.0, 0.0), 24.0, TextColor::Default);
    /// });
    /// job.on_finish(|outcome| {
    ///     if let PrintOutcome::Failed(error) = outcome {
    ///         eprintln!("{error}");
    ///     }
    /// });
    /// window.print(&job)?;
    /// # Ok(())
    /// # }
    /// ```
    #[inline]
    pub fn print(&self, job: &PrintJob) -> Result<()> {
        self.0.print(job)
    }

    /// Applies a color theme to this window.
    ///
    /// libadwaita has one theme for the whole app, so in practice it applies to the
    /// whole app.
    #[inline]
    pub fn set_theme(&self, theme: Theme) -> Result<()> {
        self.0.set_theme(theme)
    }
}
