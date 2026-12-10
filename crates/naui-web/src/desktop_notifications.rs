//! Desktop notifications through the browser's Notification API.
//!
//! The API is there only in a secure context (`https:`, or `http://localhost`)
//! and not in every browser (Safari on iOS has it only for a web app added to the
//! home screen; Chrome on Android throws from the constructor and wants a service
//! worker, which naui does not register). Where it is missing, every entry point
//! returns `Err`.
//!
//! A notification object lives only as long as the page: the browser forgets the
//! click handler once the page is closed or reloaded, so clicks on notifications
//! left over from an earlier visit do not reach the app.

use std::cell::RefCell;
use std::collections::HashMap;

use js_sys::futures::JsFuture;
use naui_core::{
    check_desktop_notification_id, DesktopNotification, Error, NotificationActivations,
    NotificationPermission, Result, Tasks,
};
use web_sys::{Notification, NotificationOptions};

use crate::to_error;
use crate::widgets::Listener;

/// A notification on screen, with the subscriptions that tell when it is clicked
/// or closed.
struct Shown {
    notification: Notification,
    _click: Option<Listener>,
    _close: Option<Listener>,
}

thread_local! {
    /// The app's `on_activate`.
    static ACTIVATIONS: NotificationActivations = NotificationActivations::new();
    /// The notifications this page has shown and not yet seen closed, by
    /// identifier. `withdraw` closes them through these.
    static SHOWN: RefCell<HashMap<String, Shown>> = RefCell::new(HashMap::new());
}

fn unavailable() -> Error {
    Error::new(
        "use desktop notifications",
        "this browser has no Notification API here (it needs a secure context: \
         https: or http://localhost)",
    )
}

/// Whether the Notification API is there. `Notification` is looked up on
/// `window`, because web-sys would throw on a missing constructor.
fn available() -> bool {
    let Some(window) = web_sys::window() else {
        return false;
    };
    window.is_secure_context()
        && js_sys::Reflect::has(&window, &"Notification".into()).unwrap_or(false)
}

fn permission_of(permission: web_sys::NotificationPermission) -> NotificationPermission {
    match permission {
        web_sys::NotificationPermission::Granted => NotificationPermission::Granted,
        web_sys::NotificationPermission::Denied => NotificationPermission::Denied,
        _ => NotificationPermission::NotAsked,
    }
}

fn permission_of_name(name: &str) -> NotificationPermission {
    match name {
        "granted" => NotificationPermission::Granted,
        "denied" => NotificationPermission::Denied,
        _ => NotificationPermission::NotAsked,
    }
}

/// Desktop notifications (the Notification API). Get it with
/// [`Ui::desktop_notifications`](crate::Ui::desktop_notifications).
#[derive(Clone)]
pub struct DesktopNotifications {
    tasks: Tasks,
}

impl DesktopNotifications {
    pub(crate) fn new(tasks: Tasks) -> Self {
        Self { tasks }
    }

    /// Passes `Notification.permission`, or `Err` where the API is missing.
    pub fn permission(&self, f: impl FnOnce(Result<NotificationPermission>) + 'static) {
        let result = if available() {
            Ok(permission_of(Notification::permission()))
        } else {
            Err(unavailable())
        };
        self.tasks.spawn(async move { f(result) });
    }

    /// Asks the user (`Notification.requestPermission()`) and passes the answer, or
    /// `Err` where the API is missing.
    ///
    /// Firefox and Safari ask only inside a user action, so call it from a
    /// button's `on_click` or similar; outside one they pass the earlier answer
    /// (`NotAsked` if there is none) without asking. Once the user has answered,
    /// browsers pass that answer without asking again.
    pub fn request_permission(&self, f: impl FnOnce(Result<NotificationPermission>) + 'static) {
        if !available() {
            let error = unavailable();
            self.tasks.spawn(async move { f(Err(error)) });
            return;
        }
        // Promise を返すのは利用者の操作の中で呼んだその場でなければならない
        // (Firefox と Safari は操作の外の呼び出しを断る) ので、ここで呼んでおく。
        let promise = Notification::request_permission();
        self.tasks.spawn(async move {
            let result = match promise {
                Ok(promise) => JsFuture::from(promise)
                    .await
                    .map(|answer| permission_of_name(&answer.as_string().unwrap_or_default()))
                    .map_err(|e| to_error("ask for permission to show desktop notifications", e)),
                Err(e) => Err(to_error(
                    "ask for permission to show desktop notifications",
                    e,
                )),
            };
            f(result);
        });
    }

    /// Shows `notification` (`new Notification(title, { body, tag })`), replacing
    /// one shown with the same identifier, and passes `Ok` once the browser took
    /// it.
    ///
    /// `Err` where the API is missing, when the user has not allowed
    /// notifications, or when the browser throws from the constructor (Chrome on
    /// Android).
    pub fn send(&self, notification: &DesktopNotification, f: impl FnOnce(Result<()>) + 'static) {
        let result = self.show(notification);
        self.tasks.spawn(async move { f(result) });
    }

    fn show(&self, notification: &DesktopNotification) -> Result<()> {
        let context = "send the desktop notification";
        notification.check()?;
        if !available() {
            return Err(unavailable());
        }
        let permission = permission_of(Notification::permission());
        if !permission.is_granted() {
            return Err(Error::new(
                context,
                format!("the user has not allowed notifications ({permission:?})"),
            ));
        }
        let options = NotificationOptions::new();
        if !notification.body().is_empty() {
            options.set_body(notification.body());
        }
        // 同じ tag の通知は、ブラウザが新しいほうへ差し替える。
        options.set_tag(notification.id());
        let native = Notification::new_with_options(notification.title(), &options)
            .map_err(|e| to_error(context, e))?;

        let id = notification.id().to_string();
        let click = {
            let id = id.clone();
            let tasks = self.tasks.clone();
            let target = native.clone();
            Listener::attach(native.as_ref(), "click", move || {
                // 既定ではブラウザはタブを前へ出さない。仕様の例と同じく、
                // ページへ戻してから通知を閉じる。
                if let Some(window) = web_sys::window() {
                    let _ = window.focus();
                }
                target.close();
                let id = id.clone();
                // 購読の閉包を、その閉包が呼ばれている最中に捨てないよう後へ回す。
                tasks.spawn(async move {
                    forget(&id);
                    ACTIVATIONS.with(|activations| activations.activate(&id));
                });
            })
            .ok()
        };
        let close = {
            let id = id.clone();
            let tasks = self.tasks.clone();
            let target = native.clone();
            Listener::attach(native.as_ref(), "close", move || {
                let id = id.clone();
                let target = target.clone();
                tasks.spawn(async move { forget_if(&id, &target) });
            })
            .ok()
        };
        let previous = SHOWN.with(|shown| {
            shown.borrow_mut().insert(
                id,
                Shown {
                    notification: native,
                    _click: click,
                    _close: close,
                },
            )
        });
        // 差し替えられた古い通知の購読は、ここで捨ててよい (呼ばれている最中ではない)。
        drop(previous);
        Ok(())
    }

    /// Closes the notification with identifier `id` that this page showed. Nothing
    /// happens if there is none.
    pub fn withdraw(&self, id: &str) {
        if check_desktop_notification_id(id).is_err() {
            return;
        }
        let shown = SHOWN.with(|shown| shown.borrow_mut().remove(id));
        if let Some(shown) = shown {
            shown.notification.close();
        }
    }

    /// Called with a notification's identifier when the user clicks it. Setting it
    /// again replaces the previous closure.
    ///
    /// Before calling it, naui brings the page back to the front
    /// (`window.focus()`) and closes the notification.
    pub fn on_activate(&self, f: impl FnMut(&str) + 'static) {
        ACTIVATIONS.with(|activations| activations.set_handler(f));
    }

    /// Calls [`on_activate`](Self::on_activate) with `id`, as a click does. For
    /// tests and automation.
    pub fn activate(&self, id: &str) {
        ACTIVATIONS.with(|activations| activations.activate(id));
    }
}

fn forget(id: &str) {
    let shown = SHOWN.with(|shown| shown.borrow_mut().remove(id));
    drop(shown);
}

/// Forgets `id` only if it still names `native`: a notification replaced by a
/// newer one with the same identifier closes after the newer one is stored.
fn forget_if(id: &str, native: &Notification) {
    let shown = SHOWN.with(|shown| {
        let mut shown = shown.borrow_mut();
        if shown
            .get(id)
            .is_some_and(|entry| &entry.notification == native)
        {
            shown.remove(id)
        } else {
            None
        }
    });
    drop(shown);
}
