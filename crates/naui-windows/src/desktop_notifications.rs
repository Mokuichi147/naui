//! Desktop notifications through WinRT's `ToastNotificationManager`.
//!
//! Windows shows a notification under an app identity (an AppUserModelID): its
//! name and icon in the notification, and the switch the user turns it off with
//! in Settings. A packaged app (MSIX) has one from its package. An app that is not
//! packaged (`cargo run`, a plain exe, an MSI or setup installer) has to be
//! registered: naui writes the identity under the current user
//! (`HKCU\Software\Classes\AppUserModelId\<Settings::app_id>`, with
//! `DisplayName` set to `Settings::name`) the first time notifications are used,
//! in the place where Windows App SDK's `AppNotificationManager::Register` writes
//! its key for such apps (it also registers a COM activator, which naui does
//! not). The key stays after the app exits; an uninstaller removes it.
//!
//! A click comes in through the notification's `Activated` event, on a thread of
//! the notification platform's own, so only the identifier travels to the UI
//! thread, through a `Tasks` channel. There is no COM activator: a click after
//! the app has exited (from Notification Center) starts nothing.

use std::cell::RefCell;
use std::collections::VecDeque;

use naui_core::{
    check_desktop_notification_id, DesktopNotification, Error, NotificationActivations,
    NotificationPermission, Result, Sender, Tasks,
};
use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::Win32::Foundation::{APPMODEL_ERROR_NO_PACKAGE, ERROR_NOT_FOUND, ERROR_SUCCESS};
use windows::Win32::Storage::Packaging::Appx::GetCurrentPackageFullName;
use windows::Win32::System::Registry::{RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ};
use windows::UI::Notifications::{
    NotificationSetting, ToastNotification, ToastNotificationManager, ToastNotifier,
};
use windows_core::{IInspectable, Interface, HSTRING};

use crate::to_error;

/// The group every naui notification is put in, so that `withdraw` names it by
/// its tag (the identifier) in that group.
const GROUP: &str = "naui";

/// How many sent notifications are held so that their `Activated` event still
/// fires. Older ones are let go.
const MAX_HELD: usize = 32;

/// The app identity `run` was given.
struct Identity {
    app_id: String,
    name: String,
}

thread_local! {
    static IDENTITY: RefCell<Option<Identity>> = const { RefCell::new(None) };
    /// The app's `on_activate`.
    static ACTIVATIONS: NotificationActivations = NotificationActivations::new();
    /// Where `Activated` sends the identifier, made on first use on the UI thread.
    static CLICKS: RefCell<Option<Sender<String>>> = const { RefCell::new(None) };
    /// The notifications sent, newest last. A `ToastNotification` whose last
    /// reference is gone no longer raises `Activated`.
    static HELD: RefCell<VecDeque<(String, ToastNotification)>> =
        const { RefCell::new(VecDeque::new()) };
    /// The notifier, made (and the identity registered) on first use.
    static NOTIFIER: RefCell<Option<Notifier>> = const { RefCell::new(None) };
}

/// Remembers the identity from `Settings`. Called by `run`.
pub(crate) fn set_identity(app_id: &str, name: &str) {
    IDENTITY.with(|identity| {
        *identity.borrow_mut() = Some(Identity {
            app_id: app_id.to_string(),
            name: name.to_string(),
        })
    });
}

/// The identity to register: the one from `run`, or one made from the exe's name
/// (as `Settings::new` would) when `run` was not used (tests).
fn identity() -> (String, String) {
    IDENTITY.with(|identity| match identity.borrow().as_ref() {
        Some(identity) => (identity.app_id.clone(), identity.name.clone()),
        None => {
            let name = std::env::current_exe()
                .ok()
                .and_then(|exe| exe.file_stem().map(|s| s.to_string_lossy().into_owned()))
                .unwrap_or_else(|| "naui".to_string());
            let settings = naui_core::Settings::new(name.clone());
            (settings.app_id, name)
        }
    })
}

/// Whether the process runs with package identity (MSIX, or a sparse package).
fn is_packaged() -> bool {
    let mut length = 0u32;
    // SAFETY: 長さだけを問い合わせる (バッファは渡さない)。
    let status = unsafe { GetCurrentPackageFullName(&mut length, None) };
    status != APPMODEL_ERROR_NO_PACKAGE
}

/// Writes the identity of an app that is not packaged under the current user.
fn register(app_id: &str, name: &str) -> Result<()> {
    let key = HSTRING::from(format!(r"Software\Classes\AppUserModelId\{app_id}"));
    let value: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: 文字列は NUL 終端の UTF-16 で、長さはバイト数で渡す。
    let status = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &key,
            windows_core::w!("DisplayName"),
            REG_SZ.0,
            Some(value.as_ptr().cast()),
            (value.len() * 2) as u32,
        )
    };
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(Error::new(
            "register the app for desktop notifications",
            format!("RegSetKeyValueW failed ({})", status.0),
        ))
    }
}

/// The notifier, and the identity `History` needs for an app that is not
/// packaged.
#[derive(Clone)]
struct Notifier {
    notifier: ToastNotifier,
    /// `None` for a packaged app, whose identity comes from the package.
    app_id: Option<HSTRING>,
}

fn notifier() -> Result<Notifier> {
    if let Some(notifier) = NOTIFIER.with(|slot| slot.borrow().clone()) {
        return Ok(notifier);
    }
    let context = "use desktop notifications";
    let notifier = if is_packaged() {
        Notifier {
            notifier: ToastNotificationManager::CreateToastNotifier()
                .map_err(|e| to_error(context, e))?,
            app_id: None,
        }
    } else {
        let (app_id, name) = identity();
        register(&app_id, &name)?;
        let app_id = HSTRING::from(app_id);
        Notifier {
            notifier: ToastNotificationManager::CreateToastNotifierWithId(&app_id)
                .map_err(|e| to_error(context, e))?,
            app_id: Some(app_id),
        }
    };
    NOTIFIER.with(|slot| *slot.borrow_mut() = Some(notifier.clone()));
    Ok(notifier)
}

/// `ToastNotifier.Setting`, read as a permission.
///
/// For an app that is not packaged, Windows knows the identity only once a
/// notification has been shown under it, and fails with `ERROR_NOT_FOUND`
/// (`0x80070490`) until then. The user cannot have turned off an app Settings
/// does not list yet, so that is read as `Granted`.
fn setting(notifier: &Notifier) -> Result<NotificationPermission> {
    match notifier.notifier.Setting() {
        Ok(setting) => Ok(permission_of(setting)),
        Err(e) if e.code() == ERROR_NOT_FOUND.to_hresult() => Ok(NotificationPermission::Granted),
        Err(e) => Err(to_error("read whether desktop notifications are on", e)),
    }
}

fn permission_of(setting: NotificationSetting) -> NotificationPermission {
    if setting == NotificationSetting::Enabled {
        NotificationPermission::Granted
    } else {
        NotificationPermission::Denied
    }
}

/// The toast's XML, with the title and the body put in as text nodes (so that
/// nothing in them is read as markup).
fn content(notification: &DesktopNotification) -> windows_core::Result<XmlDocument> {
    let xml = XmlDocument::new()?;
    xml.LoadXml(&HSTRING::from(
        r#"<toast><visual><binding template="ToastGeneric"></binding></visual></toast>"#,
    ))?;
    let binding = xml
        .GetElementsByTagName(&HSTRING::from("binding"))?
        .Item(0)?;
    let lines = [notification.title(), notification.body()];
    for line in lines.into_iter().filter(|line| !line.is_empty()) {
        let text = xml.CreateElement(&HSTRING::from("text"))?;
        text.AppendChild(
            &xml.CreateTextNode(&HSTRING::from(line))?
                .cast::<windows::Data::Xml::Dom::IXmlNode>()?,
        )?;
        binding.AppendChild(&text.cast::<windows::Data::Xml::Dom::IXmlNode>()?)?;
    }
    Ok(xml)
}

/// The sender `Activated` uses, made on the UI thread on first use.
fn clicks(tasks: &Tasks) -> Sender<String> {
    CLICKS.with(|slot| {
        slot.borrow_mut()
            .get_or_insert_with(|| {
                tasks.channel(|id: String| {
                    ACTIVATIONS.with(|activations| activations.activate(&id));
                })
            })
            .clone()
    })
}

/// Desktop notifications (`ToastNotificationManager`). Get it with
/// [`Ui::desktop_notifications`](crate::Ui::desktop_notifications).
#[derive(Clone)]
pub struct DesktopNotifications {
    tasks: Tasks,
}

impl DesktopNotifications {
    pub(crate) fn new(tasks: Tasks) -> Self {
        Self { tasks }
    }

    /// Passes whether the app's notifications are on in Settings
    /// (`ToastNotifier.Setting`). Windows never asks, so this is either
    /// `Granted` or `Denied`. Registers the app's identity first if it is not
    /// packaged (see the module docs).
    pub fn permission(&self, f: impl FnOnce(Result<NotificationPermission>) + 'static) {
        let result = notifier().and_then(|notifier| setting(&notifier));
        self.tasks.spawn(async move { f(result) });
    }

    /// The same as [`permission`](Self::permission): Windows never asks.
    pub fn request_permission(&self, f: impl FnOnce(Result<NotificationPermission>) + 'static) {
        self.permission(f)
    }

    /// Shows `notification` (`ToastNotifier.Show`), replacing one shown with the
    /// same identifier, and passes whether Windows took it.
    ///
    /// `Err` when the user turned the app's notifications off in Settings, or the
    /// identity could not be registered.
    pub fn send(&self, notification: &DesktopNotification, f: impl FnOnce(Result<()>) + 'static) {
        let result = self.show(notification);
        self.tasks.spawn(async move { f(result) });
    }

    fn show(&self, notification: &DesktopNotification) -> Result<()> {
        let context = "send the desktop notification";
        notification.check()?;
        let notifier = notifier()?;
        if !setting(&notifier)?.is_granted() {
            return Err(Error::new(
                context,
                "the user turned notifications off for the app in Settings",
            ));
        }
        let toast = content(notification)
            .and_then(|xml| ToastNotification::CreateToastNotification(&xml))
            .map_err(|e| to_error(context, e))?;
        let id = HSTRING::from(notification.id());
        toast.SetTag(&id).map_err(|e| to_error(context, e))?;
        toast
            .SetGroup(&HSTRING::from(GROUP))
            .map_err(|e| to_error(context, e))?;
        let sender = clicks(&self.tasks);
        let owned_id = notification.id().to_string();
        toast
            .Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(
                move |_, _| {
                    let _ = sender.send(owned_id.clone());
                    Ok(())
                },
            ))
            .map_err(|e| to_error(context, e))?;
        notifier
            .notifier
            .Show(&toast)
            .map_err(|e| to_error(context, e))?;
        HELD.with(|held| {
            let mut held = held.borrow_mut();
            held.retain(|(held_id, _)| held_id != notification.id());
            if held.len() == MAX_HELD {
                held.pop_front();
            }
            held.push_back((notification.id().to_string(), toast));
        });
        Ok(())
    }

    /// Removes the notification with identifier `id` from the screen and from
    /// Notification Center (`ToastNotificationHistory.RemoveGroupedTag`). Nothing
    /// happens if there is none.
    pub fn withdraw(&self, id: &str) {
        if check_desktop_notification_id(id).is_err() {
            return;
        }
        HELD.with(|held| held.borrow_mut().retain(|(held_id, _)| held_id != id));
        let Ok(notifier) = notifier() else {
            return;
        };
        let Ok(history) = ToastNotificationManager::History() else {
            return;
        };
        let tag = HSTRING::from(id);
        let group = HSTRING::from(GROUP);
        let _ = match &notifier.app_id {
            Some(app_id) => history.RemoveGroupedTagWithId(&tag, &group, app_id),
            None => history.RemoveGroupedTag(&tag, &group),
        };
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
