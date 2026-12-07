//! Desktop notifications through the Windows App SDK's `AppNotificationManager`.
//!
//! Windows shows a notification under an app identity (an AppUserModelID): its
//! name and icon in the notification, and the switch the user turns it off with
//! in Settings. A packaged app (MSIX) has one from its package. For an app that is
//! not packaged (`cargo run`, a plain exe, an MSI or setup installer),
//! `AppNotificationManager::Register` writes one under the current user the first
//! time notifications are used: the process's AppUserModelID is set to
//! `Settings::app_id` before `AppNotificationManager` is first touched (Windows App
//! SDK fixes where the notifications go at that point; set later, they go to an ID
//! made from the exe and are dropped), and Windows App SDK registers it under
//! `HKCU\Software\Classes\AppUserModelId\<app_id>` with `Settings::name` as its
//! display name and a COM activator (`HKCU\Software\Classes\CLSID\{...}`) that
//! starts the exe when a notification is clicked after the app has exited. No
//! Start menu shortcut is needed. The keys stay after the app exits; an
//! uninstaller removes them (see `docs/distribution/notifications.md`).
//!
//! A click while the app runs comes in through `NotificationInvoked`, on a thread
//! of the notification platform's own, so only the identifier travels to the UI
//! thread, through a `Tasks` channel. The handler is attached before `Register`:
//! the other way round, a click arriving in between would start a new process.
//! A click that starts the app (from Notification Center, after it exited) is read
//! at launch, before the app's `build` runs, and kept until the app sets
//! `on_activate` ([`take_launch`]).
//!
//! The identifier is the notification's `Tag` (in the group `naui`, so that
//! `withdraw` names it), and the toast's `launch` argument, which comes back with
//! the click.

use std::cell::RefCell;

use naui_core::{
    check_desktop_notification_id, DesktopNotification, Error, NotificationActivations,
    NotificationPermission, Result, Sender, Tasks,
};
use naui_winui3::Microsoft::Windows::AppLifecycle::{AppInstance, ExtendedActivationKind};
use naui_winui3::Microsoft::Windows::AppNotifications::{
    AppNotification, AppNotificationActivatedEventArgs, AppNotificationManager,
    AppNotificationSetting,
};
use windows::Data::Xml::Dom::{IXmlNode, XmlDocument};
use windows::Foundation::TypedEventHandler;
use windows::Win32::Foundation::{APPMODEL_ERROR_NO_PACKAGE, ERROR_NOT_FOUND};
use windows::Win32::Storage::Packaging::Appx::GetCurrentPackageFullName;
use windows::Win32::System::Registry::{RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ};
use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
use windows_core::{Interface, Ref, HSTRING};

use crate::to_error;

/// The group every naui notification is put in, so that `withdraw` names it by
/// its tag (the identifier) in that group.
const GROUP: &str = "naui";

/// The argument Windows App SDK registers for its COM activator: the exe is started
/// with it when a notification is clicked while no process of the app runs.
const LAUNCHED_BY_NOTIFICATION: &str = "----AppNotificationActivated:";

/// The app identity `run` was given.
struct Identity {
    app_id: String,
    name: String,
}

/// The registered manager, and the handler attached to it.
struct Registration {
    manager: AppNotificationManager,
    token: i64,
}

thread_local! {
    static IDENTITY: RefCell<Option<Identity>> = const { RefCell::new(None) };
    /// The app's `on_activate`.
    static ACTIVATIONS: NotificationActivations = NotificationActivations::new();
    /// The manager, registered on first use on the UI thread.
    static REGISTRATION: RefCell<Option<Registration>> = const { RefCell::new(None) };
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

/// Replaces the display name `Register` wrote for an app that is not packaged (the
/// exe's file name) with `Settings::name`.
fn set_display_name(app_id: &str, name: &str) -> windows_core::Result<()> {
    let key = HSTRING::from(format!(r"Software\Classes\AppUserModelId\{app_id}"));
    let value: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: 文字列は NUL 終端の UTF-16 で、長さはバイト数で渡す。
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &key,
            windows_core::w!("DisplayName"),
            REG_SZ.0,
            Some(value.as_ptr().cast()),
            (value.len() * 2) as u32,
        )
    }
    .ok()
}

/// The manager, registered (and the click handler attached) on first use.
fn manager(tasks: &Tasks) -> Result<AppNotificationManager> {
    if let Some(manager) =
        REGISTRATION.with(|slot| slot.borrow().as_ref().map(|r| r.manager.clone()))
    {
        return Ok(manager);
    }
    let context = "register the app for desktop notifications";
    let packaged = is_packaged();
    if !packaged {
        // Windows App SDK は、未パッケージのアプリの通知の宛先 (AUMID) を、管理オブジェクトに
        // 最初に触れた時点で決める。明示の AppUserModelID はそれより前に付ける。後だと、
        // Register は Settings::app_id で登録するのに、通知は exe から作った別の ID で出て、
        // 登録の無い宛先として黙って捨てられる。
        // SAFETY: NUL 終端の文字列を渡すだけ。
        unsafe { SetCurrentProcessExplicitAppUserModelID(&HSTRING::from(&identity().0)) }
            .map_err(|e| to_error(context, e))?;
    }
    let manager = AppNotificationManager::Default().map_err(|e| to_error(context, e))?;
    // 押されたときの受け口は Register より先に付ける。後だと、その間に届いた
    // クリックが新しいプロセスの起動になる。
    let sender: Sender<String> = tasks.channel(|id: String| {
        ACTIVATIONS.with(|activations| activations.activate(&id));
    });
    let token = manager
        .NotificationInvoked(&TypedEventHandler::<
            AppNotificationManager,
            AppNotificationActivatedEventArgs,
        >::new(
            move |_, args: Ref<'_, AppNotificationActivatedEventArgs>| {
                if let Some(args) = args.as_ref() {
                    let _ = sender.send(args.Argument()?.to_string());
                }
                Ok(())
            },
        ))
        .map_err(|e| to_error(context, e))?;
    let registered = if packaged {
        manager.Register()
    } else {
        let (app_id, name) = identity();
        // 表示名を渡せる `Register(displayName, iconUri)` は、実在するアイコンの
        // ファイルが無いと E_INVALIDARG で断る。naui はアイコンを持たないので、
        // 引数の無い版で登録し (表示名は exe の名前になる)、表示名だけ書き換える。
        manager
            .Register()
            .and_then(|()| set_display_name(&app_id, &name))
    };
    if let Err(e) = registered {
        let _ = manager.RemoveNotificationInvoked(token);
        return Err(to_error(context, e));
    }
    REGISTRATION.with(|slot| {
        *slot.borrow_mut() = Some(Registration {
            manager: manager.clone(),
            token,
        })
    });
    Ok(manager)
}

/// Reads the click that started the app, if it was started by one. Called by
/// `OnLaunched` before the app's `build`: the identifier is kept until the app sets
/// `on_activate`.
pub(crate) fn take_launch(tasks: &Tasks) {
    // 普通の起動なら何もしない (登録もしない)。通知から起動されたときだけ、
    // 登録して COM の起動を受けてから引数を読む。
    if !std::env::args().any(|arg| arg.starts_with(LAUNCHED_BY_NOTIFICATION)) {
        return;
    }
    if manager(tasks).is_err() {
        return;
    }
    let Ok(args) = AppInstance::GetCurrent().and_then(|app| app.GetActivatedEventArgs()) else {
        return;
    };
    if args.Kind().ok() != Some(ExtendedActivationKind::AppNotification) {
        return;
    }
    let id = args
        .Data()
        .and_then(|data| data.cast::<AppNotificationActivatedEventArgs>())
        .and_then(|args| args.Argument());
    if let Ok(id) = id {
        ACTIVATIONS.with(|activations| activations.activate(&id.to_string()));
    }
}

/// Lets go of the registration when the app ends (`AppNotificationManager.Unregister`),
/// so that a click after this starts a new process instead of reaching this one.
/// The registry keys stay (`UnregisterAll` removes them; it is for uninstallers).
pub(crate) fn unregister() {
    if let Some(registration) = REGISTRATION.with(|slot| slot.borrow_mut().take()) {
        let _ = registration
            .manager
            .RemoveNotificationInvoked(registration.token);
        let _ = registration.manager.Unregister();
    }
}

/// `AppNotificationManager.Setting`, read as a permission.
///
/// For an app that is not packaged, Windows may know the identity only once a
/// notification has been shown under it, and fail with `ERROR_NOT_FOUND`
/// (`0x80070490`) until then. The user cannot have turned off an app Settings
/// does not list yet, so that is read as `Granted`.
fn setting(manager: &AppNotificationManager) -> Result<NotificationPermission> {
    match manager.Setting() {
        Ok(setting) => Ok(permission_of(setting)),
        Err(e) if e.code() == ERROR_NOT_FOUND.to_hresult() => Ok(NotificationPermission::Granted),
        Err(e) => Err(to_error("read whether desktop notifications are on", e)),
    }
}

fn permission_of(setting: AppNotificationSetting) -> NotificationPermission {
    if setting == AppNotificationSetting::Enabled {
        NotificationPermission::Granted
    } else {
        NotificationPermission::Denied
    }
}

/// The toast's XML, with the identifier as its `launch` argument and the title and
/// the body put in as text nodes (so that nothing in them is read as markup).
fn content(notification: &DesktopNotification) -> windows_core::Result<HSTRING> {
    let xml = XmlDocument::new()?;
    xml.LoadXml(&HSTRING::from(
        r#"<toast><visual><binding template="ToastGeneric"></binding></visual></toast>"#,
    ))?;
    xml.DocumentElement()?
        .SetAttribute(&HSTRING::from("launch"), &HSTRING::from(notification.id()))?;
    let binding = xml
        .GetElementsByTagName(&HSTRING::from("binding"))?
        .Item(0)?;
    let lines = [notification.title(), notification.body()];
    for line in lines.into_iter().filter(|line| !line.is_empty()) {
        let text = xml.CreateElement(&HSTRING::from("text"))?;
        text.AppendChild(
            &xml.CreateTextNode(&HSTRING::from(line))?
                .cast::<IXmlNode>()?,
        )?;
        binding.AppendChild(&text.cast::<IXmlNode>()?)?;
    }
    xml.GetXml()
}

/// Desktop notifications (Windows App SDK's `AppNotificationManager`). Get it with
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
    /// (`AppNotificationManager.Setting`). Windows never asks, so this is either
    /// `Granted` or `Denied`. Registers the app first (see the module docs).
    pub fn permission(&self, f: impl FnOnce(Result<NotificationPermission>) + 'static) {
        let result = manager(&self.tasks).and_then(|manager| setting(&manager));
        self.tasks.spawn(async move { f(result) });
    }

    /// The same as [`permission`](Self::permission): Windows never asks.
    pub fn request_permission(&self, f: impl FnOnce(Result<NotificationPermission>) + 'static) {
        self.permission(f)
    }

    /// Shows `notification` (`AppNotificationManager.Show`), replacing one shown
    /// with the same identifier, and passes whether Windows took it.
    ///
    /// `Err` when the user turned the app's notifications off in Settings, or the
    /// app could not be registered (as when it runs as administrator).
    pub fn send(&self, notification: &DesktopNotification, f: impl FnOnce(Result<()>) + 'static) {
        let result = self.show(notification);
        self.tasks.spawn(async move { f(result) });
    }

    fn show(&self, notification: &DesktopNotification) -> Result<()> {
        let context = "send the desktop notification";
        notification.check()?;
        let manager = manager(&self.tasks)?;
        if !setting(&manager)?.is_granted() {
            return Err(Error::new(
                context,
                "the user turned notifications off for the app in Settings",
            ));
        }
        let toast = content(notification)
            .and_then(|xml| AppNotification::CreateInstance(&xml))
            .map_err(|e| to_error(context, e))?;
        toast
            .SetTag(&HSTRING::from(notification.id()))
            .map_err(|e| to_error(context, e))?;
        toast
            .SetGroup(&HSTRING::from(GROUP))
            .map_err(|e| to_error(context, e))?;
        manager.Show(&toast).map_err(|e| to_error(context, e))
    }

    /// Removes the notification with identifier `id` from the screen and from
    /// Notification Center (`AppNotificationManager.RemoveByTagAndGroupAsync`).
    /// Nothing happens if there is none.
    pub fn withdraw(&self, id: &str) {
        if check_desktop_notification_id(id).is_err() {
            return;
        }
        let Ok(manager) = manager(&self.tasks) else {
            return;
        };
        // 終わりを待たない。返り値を捨てても取り下げは進む。
        let _ = manager.RemoveByTagAndGroupAsync(&HSTRING::from(id), &HSTRING::from(GROUP));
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The identifier comes back with a click as the toast's `launch` argument, and
    /// the title and body are text, not markup.
    #[test]
    fn content_carries_the_identifier_and_escapes_the_text() {
        let notification = DesktopNotification::new("export-1", "<b>Done</b> & more")
            .with_body("report \"final\".pdf");
        let xml = content(&notification).expect("XML").to_string();
        assert!(xml.contains(r#"<toast launch="export-1">"#), "{xml}");
        assert!(
            xml.contains("<text>&lt;b&gt;Done&lt;/b&gt; &amp; more</text>"),
            "{xml}"
        );
        assert!(xml.contains("report \"final\".pdf"), "{xml}");
    }

    /// An empty body adds no second line.
    #[test]
    fn content_leaves_out_an_empty_body() {
        let xml = content(&DesktopNotification::new("a", "Title"))
            .expect("XML")
            .to_string();
        assert_eq!(xml.matches("<text>").count(), 1, "{xml}");
    }

    /// Only `Enabled` is a permission; every way of turning it off is `Denied`.
    #[test]
    fn only_enabled_is_granted() {
        assert_eq!(
            permission_of(AppNotificationSetting::Enabled),
            NotificationPermission::Granted
        );
        for setting in [
            AppNotificationSetting::DisabledForApplication,
            AppNotificationSetting::DisabledForUser,
            AppNotificationSetting::DisabledByGroupPolicy,
            AppNotificationSetting::DisabledByManifest,
            AppNotificationSetting::Unsupported,
        ] {
            assert_eq!(permission_of(setting), NotificationPermission::Denied);
        }
    }
}
