//! Desktop notifications through `GNotification` (`g_application_send_notification`).
//!
//! GLib hands the notification to whichever service it finds on the session bus:
//! the notification portal inside Flatpak and Snap, GNOME Shell's
//! `org.gtk.Notifications`, or `org.freedesktop.Notifications` elsewhere. None of
//! them reports back whether it showed the notification, so a notification sent
//! here can be dropped without a word, for example by GNOME Shell when no
//! `.desktop` file is installed under the app's ID (see
//! `docs/distribution/notifications.md`). What can be checked beforehand, that the
//! app is registered on the session bus, is.
//!
//! A click arrives as the app action [`ACTION`] with the notification's
//! identifier as its target. Without a default action, a click would emit the
//! application's `activate` signal instead, which naui uses to build the UI.

use gtk::gio;
use gtk::gio::prelude::*;
use gtk::glib;
use naui_core::{
    check_desktop_notification_id, DesktopNotification, Error, NotificationActivations,
    NotificationPermission, Result, Tasks,
};

/// The app action a click on a notification activates.
const ACTION: &str = "naui-desktop-notification";

thread_local! {
    /// The app's `on_activate`. There is one `GtkApplication` per process, so this
    /// is one per process too.
    static ACTIVATIONS: NotificationActivations = NotificationActivations::new();
}

/// Adds the action a click activates to `app`. Adding it again replaces the
/// earlier one, so every `Ui` made for the same app may call it.
pub(crate) fn install_action(app: &impl IsA<gio::ActionMap>) {
    let action = gio::SimpleAction::new(ACTION, Some(glib::VariantTy::STRING));
    action.connect_activate(|_, target| {
        let Some(id) = target.and_then(|target| target.str()) else {
            return;
        };
        let id = id.to_string();
        ACTIVATIONS.with(|activations| activations.activate(&id));
    });
    app.add_action(&action);
}

/// Desktop notifications (`GNotification`). Get it with
/// [`Ui::desktop_notifications`](crate::Ui::desktop_notifications).
#[derive(Clone)]
pub struct DesktopNotifications {
    app: gio::Application,
    tasks: Tasks,
}

impl DesktopNotifications {
    pub(crate) fn new(app: gio::Application, tasks: Tasks) -> Self {
        Self { app, tasks }
    }

    fn check_registered(&self) -> Result<()> {
        if self.app.is_registered() {
            Ok(())
        } else {
            Err(Error::new(
                "use desktop notifications",
                "the GtkApplication is not registered on the session bus",
            ))
        }
    }

    /// Passes [`NotificationPermission::Granted`]: GTK neither asks the user nor
    /// tells whether they turned the app's notifications off. `Err` if the app is
    /// not registered on the session bus.
    pub fn permission(&self, f: impl FnOnce(Result<NotificationPermission>) + 'static) {
        let result = self
            .check_registered()
            .map(|()| NotificationPermission::Granted);
        self.tasks.spawn(async move { f(result) });
    }

    /// The same as [`permission`](Self::permission): there is nothing to ask.
    pub fn request_permission(&self, f: impl FnOnce(Result<NotificationPermission>) + 'static) {
        self.permission(f)
    }

    /// Hands `notification` to the session's notification service, replacing one
    /// sent with the same identifier, and passes `Ok` once it has been handed over.
    ///
    /// The service does not report back, so `Ok` does not mean it was shown. `Err`
    /// if the app is not registered on the session bus.
    pub fn send(&self, notification: &DesktopNotification, f: impl FnOnce(Result<()>) + 'static) {
        let result = notification.check().and_then(|()| self.check_registered());
        if result.is_ok() {
            let native = gio::Notification::new(notification.title());
            if !notification.body().is_empty() {
                native.set_body(Some(notification.body()));
            }
            native.set_default_action_and_target_value(
                &format!("app.{ACTION}"),
                Some(&notification.id().to_variant()),
            );
            self.app.send_notification(Some(notification.id()), &native);
        }
        self.tasks.spawn(async move { f(result) });
    }

    /// Takes back the notification with identifier `id`
    /// (`g_application_withdraw_notification`). Nothing happens if there is none.
    pub fn withdraw(&self, id: &str) {
        if check_desktop_notification_id(id).is_err() || self.check_registered().is_err() {
            return;
        }
        self.app.withdraw_notification(id);
    }

    /// Called with a notification's identifier when the user clicks it. Setting it
    /// again replaces the previous closure.
    pub fn on_activate(&self, f: impl FnMut(&str) + 'static) {
        ACTIVATIONS.with(|activations| activations.set_handler(f));
    }

    /// Calls [`on_activate`](Self::on_activate) with `id`, as a click does. For
    /// tests and automation.
    pub fn activate(&self, id: &str) {
        ACTIVATIONS.with(|activations| activations.activate(id));
    }
}
