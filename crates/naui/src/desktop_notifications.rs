use crate::sys;
use naui_core::{DesktopNotification, NotificationPermission, Result, Tasks};

/// Notifications the OS shows outside the app's windows, in its notification
/// center. Get it with [`Ui::desktop_notifications`](crate::Ui::desktop_notifications).
///
/// | | Native | Permission |
/// | --- | --- | --- |
/// | macOS | `UNUserNotificationCenter` | Asked once, with [`request_permission`](Self::request_permission) |
/// | Linux | `GNotification` (`g_application_send_notification`) | Never asked |
/// | Windows | `AppNotificationManager` (Windows App SDK) | Never asked; the user turns them off in Settings |
/// | Web | The Notification API (`new Notification`) | Asked once, with [`request_permission`](Self::request_permission) |
///
/// **These are not [`Toast`](crate::Toast)s.** A toast is shown inside a window,
/// for something the user is looking at; a desktop notification reaches the user
/// while the app is in the background, and stays in the OS's list after it has
/// left the screen. (Windows calls its desktop notifications "toasts" too.)
///
/// **Whether they work depends on how the app is installed.** macOS shows them
/// only for an app started from an app bundle (`.app`), so under `cargo run` every
/// method returns or passes `Err`. GNOME shows them only for an app whose
/// `.desktop` file is installed under its [`Settings::app_id`](crate::Settings),
/// and drops the others without telling the app. Windows needs the app's
/// identity to be registered, which naui does for an app that is not packaged
/// (under the current user's registry key). The conditions for each way of
/// distributing an app are in `docs/distribution/notifications.md` in the
/// repository.
///
/// ```no_run
/// # fn build(ui: &naui::Ui, window: &naui::Window, button: &naui::Button) -> naui::Result<()> {
/// use naui::DesktopNotification;
///
/// let notifications = ui.desktop_notifications();
/// // Ask from a click: browsers ask only inside a user action.
/// button.on_click({
///     let notifications = notifications.clone();
///     move || notifications.request_permission(|_| {})
/// });
///
/// // Later, when a download finishes in the background:
/// notifications.send(
///     &DesktopNotification::new("download-42", "Download finished").with_body("report.pdf"),
///     |result| {
///         if let Err(error) = result {
///             eprintln!("{error}");
///         }
///     },
/// );
///
/// // Clicking it brings the window back.
/// let window = window.downgrade();
/// notifications.on_activate(move |id| {
///     if let Some(window) = window.upgrade() {
///         window.show();
///     }
///     println!("clicked {id}");
/// });
/// # Ok(())
/// # }
/// ```
///
/// Inside a test case run by [`test_cases!`](crate::test_cases) nothing reaches the
/// OS; see [`testing::desktop_notifications`](crate::testing::desktop_notifications).
#[derive(Clone)]
pub struct DesktopNotifications(pub(crate) sys::DesktopNotifications, pub(crate) Tasks);

impl_backend!(DesktopNotifications);

impl DesktopNotifications {
    /// Passes whether the user lets the app show notifications, without asking.
    /// Called on the UI thread after this has returned.
    ///
    /// Linux always passes [`NotificationPermission::Granted`]: GTK cannot read
    /// whether the user turned the app's notifications off. Windows reads the
    /// switch in Settings (`AppNotificationManager.Setting`). `Err` where
    /// notifications cannot be used at all (see the [type-level docs](Self)).
    #[inline]
    pub fn permission(&self, f: impl FnOnce(Result<NotificationPermission>) + 'static) {
        if crate::testing::recording_notifications() {
            // テストの中では OS へ尋ねず、許されているものとして答える。
            self.1
                .spawn(async move { f(Ok(NotificationPermission::Granted)) });
            return;
        }
        self.0.permission(f)
    }

    /// Asks the user for permission where the platform asks (macOS and the Web),
    /// and passes the answer. Called on the UI thread after this has returned.
    ///
    /// Each platform asks once: after the user has answered, this passes the same
    /// answer without showing anything, and only the OS's or the browser's settings
    /// can change it. Firefox and Safari ask only inside a user action, so call it
    /// from a button's `on_click` or similar. On Linux and Windows, which never
    /// ask, it passes the same as [`permission`](Self::permission).
    #[inline]
    pub fn request_permission(&self, f: impl FnOnce(Result<NotificationPermission>) + 'static) {
        if crate::testing::recording_notifications() {
            // テストの中では OS へ尋ねず、許されているものとして答える。
            self.1
                .spawn(async move { f(Ok(NotificationPermission::Granted)) });
            return;
        }
        self.0.request_permission(f)
    }

    /// Shows `notification`, replacing the one shown with the same identifier,
    /// and passes whether the OS took it. Called on the UI thread after this has
    /// returned.
    ///
    /// `Err` when [`DesktopNotification::check`] fails, where notifications cannot
    /// be used (see the [type-level docs](Self)), on Windows when the user turned
    /// them off, on the Web unless the permission is granted, and on macOS when
    /// macOS refuses the app. macOS takes a notification sent before the user has
    /// been asked (`Ok`) but shows it only once they allow notifications, so ask
    /// with [`request_permission`](Self::request_permission) first. Linux hands it
    /// to the desktop's notification service, which does not answer, so `Ok`
    /// there means only that it was handed over.
    ///
    /// The OS decides how it looks and how long it stays; it plays the OS's
    /// default sound where the platform has one.
    #[inline]
    pub fn send(&self, notification: &DesktopNotification, f: impl FnOnce(Result<()>) + 'static) {
        if crate::testing::recording_notifications() {
            let result = notification.check();
            if result.is_ok() {
                crate::testing::record_notification(notification);
            }
            self.1.spawn(async move { f(result) });
            return;
        }
        self.0.send(notification, f)
    }

    /// Takes the notification with identifier `id` off the screen and out of the
    /// OS's list. Nothing happens if there is none.
    ///
    /// On the Web only notifications this page showed can be withdrawn.
    #[inline]
    pub fn withdraw(&self, id: &str) {
        if crate::testing::recording_notifications() {
            crate::testing::forget_notification(id);
            return;
        }
        self.0.withdraw(id)
    }

    /// Called with a notification's identifier when the user clicks it. Setting it
    /// again replaces the previous closure.
    ///
    /// Clicks while the app is running arrive. On macOS and Windows a click that
    /// launches the app also arrives, once this is set. Whether the app comes
    /// to the front differs: macOS brings it forward, and on the Web naui calls
    /// `window.focus()` and closes the notification; on Linux and Windows nothing
    /// moves, so call [`Window::show`](crate::Window::show) here to bring a window
    /// back.
    #[inline]
    pub fn on_activate(&self, f: impl FnMut(&str) + 'static) {
        self.0.on_activate(f)
    }

    /// Calls [`on_activate`](Self::on_activate) with `id`, as a click on that
    /// notification does. Nothing is shown or closed.
    ///
    /// For tests and automation. See [Testing apps](crate::guide#testing-apps).
    #[inline]
    pub fn activate(&self, id: &str) {
        self.0.activate(id)
    }
}
