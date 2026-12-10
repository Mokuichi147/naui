//! Value types for desktop notifications: notifications the OS shows outside the
//! app's windows, in its notification center (macOS's Notification Center, GNOME's
//! and KDE's notification lists, Windows's Notification Center, the browser's).
//!
//! They are not toasts. A [`ToastSpec`](crate::ToastSpec) is shown inside a window
//! and goes away with it; a desktop notification reaches the user while the app's
//! windows are hidden or covered, and can stay in the OS's list after it has left
//! the screen. Windows calls these "toast notifications" too, which is why naui
//! names them after the desktop instead.

use std::cell::RefCell;
use std::collections::VecDeque;

use crate::{Error, Result, Slot};

/// What a desktop notification shows, and the identifier it is known by.
///
/// The identifier names the notification to the app: sending another notification
/// with the same identifier replaces the one shown (rather than adding a second
/// one), [`withdraw`](#withdrawing) takes it back out of the OS's list, and a click
/// on it reaches the app's `on_activate` with it. Use something that says what the
/// notification is about, such as `"download-42"`.
///
/// ```
/// # use naui_core::DesktopNotification;
/// let notification = DesktopNotification::new("download-42", "Download finished")
///     .with_body("report.pdf (2.4 MB)");
/// assert_eq!(notification.id(), "download-42");
/// assert_eq!(notification.title(), "Download finished");
/// assert_eq!(notification.body(), "report.pdf (2.4 MB)");
/// assert!(notification.check().is_ok());
/// ```
///
/// ## Withdrawing
///
/// A notification stays in the OS's list until the user clears it. `withdraw`
/// removes one the app no longer needs (the download it announced was opened
/// another way, say).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopNotification {
    id: String,
    title: String,
    body: String,
}

impl DesktopNotification {
    /// The longest identifier accepted, in UTF-16 code units.
    ///
    /// Windows keeps a notification's identifier in its `Tag`, which holds at most
    /// 64 characters. The other platforms take any length, but the same identifier
    /// has to work on all four.
    pub const MAX_ID_LEN: usize = 64;

    /// Creates one with its identifier and its title, the line shown in bold.
    pub fn new(id: &str, title: &str) -> Self {
        Self {
            id: id.to_string(),
            title: title.to_string(),
            body: String::new(),
        }
    }

    /// The same notification with `body` as the text under the title.
    pub fn with_body(mut self, body: &str) -> Self {
        self.body = body.to_string();
        self
    }

    /// The identifier. See the [type-level docs](Self).
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The title, the first line, shown in bold.
    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn set_title(&mut self, title: &str) {
        self.title = title.to_string();
    }

    /// The text under the title. Empty if there is none.
    pub fn body(&self) -> &str {
        &self.body
    }

    pub fn set_body(&mut self, body: &str) {
        self.body = body.to_string();
    }

    /// Whether it can be sent: `Err` when the identifier is empty, longer than
    /// [`MAX_ID_LEN`](Self::MAX_ID_LEN), or holds a control character, or when
    /// the title is empty (macOS and Windows show nothing for a notification
    /// without one).
    ///
    /// Every backend checks this before sending, so the same notification is
    /// refused on all four.
    ///
    /// ```
    /// # use naui_core::DesktopNotification;
    /// assert!(DesktopNotification::new("", "Title").check().is_err());
    /// assert!(DesktopNotification::new("id", "").check().is_err());
    /// assert!(DesktopNotification::new("line\nbreak", "Title").check().is_err());
    /// assert!(DesktopNotification::new(&"x".repeat(65), "Title").check().is_err());
    /// assert!(DesktopNotification::new(&"x".repeat(64), "Title").check().is_ok());
    /// ```
    pub fn check(&self) -> Result<()> {
        check_id(&self.id)?;
        if self.title.trim().is_empty() {
            return Err(Error::new(
                "send the desktop notification",
                "the title is empty",
            ));
        }
        Ok(())
    }
}

/// Checks an identifier as [`DesktopNotification::check`] does. Also used for the
/// identifier passed to `withdraw`.
pub fn check_desktop_notification_id(id: &str) -> Result<()> {
    check_id(id)
}

fn check_id(id: &str) -> Result<()> {
    let context = "send the desktop notification";
    if id.is_empty() {
        return Err(Error::new(context, "the identifier is empty"));
    }
    if id.encode_utf16().count() > DesktopNotification::MAX_ID_LEN {
        return Err(Error::new(
            context,
            format!(
                "the identifier is longer than {} characters: {id}",
                DesktopNotification::MAX_ID_LEN
            ),
        ));
    }
    if id.chars().any(char::is_control) {
        return Err(Error::new(
            context,
            format!("the identifier holds a control character: {id:?}"),
        ));
    }
    Ok(())
}

/// Whether the user lets the app show desktop notifications.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum NotificationPermission {
    /// The user has not been asked yet. Notifications are not shown until they
    /// allow them. Only macOS (`UNAuthorizationStatusNotDetermined`) and the Web
    /// (`"default"`) ask.
    NotAsked,
    /// Notifications are shown. On Linux, which never asks, this is always the
    /// answer: GTK has no way to read whether the user turned them off.
    Granted,
    /// The user turned them off, or declined when asked. Asking again shows
    /// nothing; the user has to turn them on in the OS's or the browser's settings.
    Denied,
}

impl NotificationPermission {
    /// Whether notifications are shown.
    pub fn is_granted(self) -> bool {
        matches!(self, NotificationPermission::Granted)
    }
}

type ActivateFn = dyn FnMut(&str);

/// How many clicks are kept while the app has no `on_activate` yet.
const MAX_PENDING: usize = 16;

/// The app's `on_activate` closure, and the clicks that came before it was set.
///
/// macOS hands the click that launched the app to the delegate before the app has
/// had a chance to set `on_activate`, so a click without a closure is kept and
/// passed on once one is set. Each backend holds one of these on the UI thread.
#[derive(Default)]
pub struct NotificationActivations {
    handler: RefCell<Slot<ActivateFn>>,
    pending: RefCell<VecDeque<String>>,
}

impl NotificationActivations {
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the closure, replacing the previous one, and passes it the clicks kept
    /// so far, oldest first.
    ///
    /// ```
    /// # use naui_core::NotificationActivations;
    /// # use std::{cell::RefCell, rc::Rc};
    /// let activations = NotificationActivations::new();
    /// activations.activate("early");
    /// let seen = Rc::new(RefCell::new(Vec::new()));
    /// let sink = seen.clone();
    /// activations.set_handler(move |id| sink.borrow_mut().push(id.to_string()));
    /// activations.activate("later");
    /// assert_eq!(*seen.borrow(), ["early", "later"]);
    /// ```
    pub fn set_handler(&self, f: impl FnMut(&str) + 'static) {
        *self.handler.borrow_mut() = Some(Box::new(f));
        loop {
            let Some(id) = self.pending.borrow_mut().pop_front() else {
                break;
            };
            self.activate(&id);
        }
    }

    /// Passes a click on the notification `id` to the closure, or keeps it until
    /// one is set. Only the latest 16 clicks are kept.
    pub fn activate(&self, id: &str) {
        // 閉包の中で on_activate を呼び直しても借用が重ならないよう、取り出して
        // から呼び、呼び出しの間に差し替えられていなければ戻す。
        let taken = self.handler.borrow_mut().take();
        let Some(mut f) = taken else {
            let mut pending = self.pending.borrow_mut();
            if pending.len() == MAX_PENDING {
                pending.pop_front();
            }
            pending.push_back(id.to_string());
            return;
        };
        f(id);
        let mut slot = self.handler.borrow_mut();
        if slot.is_none() {
            *slot = Some(f);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;

    #[test]
    fn ids_count_utf16_units() {
        // 「𠮷」はサロゲートペアで 2 単位。32 個で 64 単位。
        assert!(DesktopNotification::new(&"𠮷".repeat(32), "t")
            .check()
            .is_ok());
        assert!(DesktopNotification::new(&"𠮷".repeat(33), "t")
            .check()
            .is_err());
    }

    #[test]
    fn blank_titles_are_refused() {
        assert!(DesktopNotification::new("id", "  ").check().is_err());
    }

    #[test]
    fn a_handler_set_inside_the_handler_wins() {
        let activations = Rc::new(NotificationActivations::new());
        let seen = Rc::new(RefCell::new(Vec::new()));
        {
            let inner = activations.clone();
            let seen = seen.clone();
            activations.set_handler(move |id| {
                seen.borrow_mut().push(format!("first {id}"));
                let seen = seen.clone();
                inner.set_handler(move |id| seen.borrow_mut().push(format!("second {id}")));
            });
        }
        activations.activate("a");
        activations.activate("b");
        assert_eq!(*seen.borrow(), ["first a", "second b"]);
    }

    #[test]
    fn only_the_latest_clicks_are_kept() {
        let activations = NotificationActivations::new();
        for i in 0..(MAX_PENDING + 3) {
            activations.activate(&i.to_string());
        }
        let seen = Rc::new(RefCell::new(Vec::new()));
        let sink = seen.clone();
        activations.set_handler(move |id| sink.borrow_mut().push(id.to_string()));
        assert_eq!(seen.borrow().len(), MAX_PENDING);
        assert_eq!(seen.borrow()[0], "3");
    }
}
