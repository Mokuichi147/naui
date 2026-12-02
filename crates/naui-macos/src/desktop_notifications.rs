//! Desktop notifications through `UNUserNotificationCenter`.
//!
//! The notification center belongs to an app bundle: macOS looks the app up by
//! its bundle identifier to show its name and icon and to keep the user's
//! permission. A process started as a bare executable (`cargo run`, `cargo test`)
//! has no bundle, and touching `currentNotificationCenter` there raises an
//! Objective-C exception, so every entry point checks for the bundle first and
//! returns `Err` without touching it.
//!
//! The completion handlers are called on a queue of the framework's own, so the
//! app's closures stay on the UI thread and only the result travels, through a
//! `Tasks` channel.

use std::cell::OnceCell;
use std::ptr::NonNull;

use block2::RcBlock;
use dispatch2::DispatchQueue;
use naui_core::{
    check_desktop_notification_id, DesktopNotification, Error, NotificationActivations,
    NotificationPermission, Result, Sender, Tasks,
};
use objc2::rc::Retained;
use objc2::runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, AllocAnyThread};
use objc2_foundation::{NSArray, NSBundle, NSError, NSString};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNAuthorizationStatus, UNMutableNotificationContent, UNNotification,
    UNNotificationDefaultActionIdentifier, UNNotificationPresentationOptions,
    UNNotificationRequest, UNNotificationResponse, UNNotificationSettings, UNNotificationSound,
    UNUserNotificationCenter, UNUserNotificationCenterDelegate,
};

thread_local! {
    /// The app's `on_activate`. The notification center is one per process, so
    /// this is too.
    static ACTIVATIONS: NotificationActivations = NotificationActivations::new();
    /// The center's delegate. `UNUserNotificationCenter.delegate` is a weak
    /// property, so it is held here for the life of the process.
    static DELEGATE: OnceCell<Retained<NotificationDelegate>> = const { OnceCell::new() };
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "NauiNotificationDelegate"]
    struct NotificationDelegate;

    unsafe impl NSObjectProtocol for NotificationDelegate {}

    unsafe impl UNUserNotificationCenterDelegate for NotificationDelegate {
        /// Without this, macOS does not show a notification on screen while the app
        /// is in front; it goes straight to Notification Center.
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(
            &self,
            _center: &UNUserNotificationCenter,
            _notification: &UNNotification,
            completion: &block2::DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            completion.call((UNNotificationPresentationOptions::Banner
                | UNNotificationPresentationOptions::List
                | UNNotificationPresentationOptions::Sound,));
        }

        /// A click on the notification (the default action). Dismissing it from
        /// Notification Center is not reported: the app did not ask for
        /// `UNNotificationCategoryOptionCustomDismissAction`.
        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive(
            &self,
            _center: &UNUserNotificationCenter,
            response: &UNNotificationResponse,
            completion: &block2::DynBlock<dyn Fn()>,
        ) {
            // SAFETY: フレームワークが持つ定数の NSString。
            let default = unsafe { UNNotificationDefaultActionIdentifier };
            if response.actionIdentifier().isEqualToString(default) {
                let id = response.notification().request().identifier().to_string();
                // 呼ばれるスレッドは決まっていない。アプリの閉包は UI スレッドで呼ぶ。
                DispatchQueue::main().exec_async(move || {
                    ACTIVATIONS.with(|activations| activations.activate(&id));
                });
            }
            completion.call(());
        }
    }
);

impl NotificationDelegate {
    fn new() -> Retained<Self> {
        let this = Self::alloc().set_ivars(());
        // SAFETY: NSObject の init を呼ぶだけ。
        unsafe { msg_send![super(this), init] }
    }
}

/// Why this process cannot use the notification center, or `None` if it can.
///
/// The center looks the app up through Launch Services by the main bundle's URL,
/// so it needs a real `.app` bundle with a bundle identifier. A bare executable
/// has a main bundle too (its folder), without an identifier; one with an
/// `Info.plist` embedded in the binary (`__TEXT,__info_plist`) has an identifier
/// but still no `.app` for Launch Services, and raises the same exception, so
/// both are checked.
fn missing_bundle() -> Option<Error> {
    let bundle = NSBundle::mainBundle();
    let has_identifier = bundle.bundleIdentifier().is_some_and(|id| id.length() > 0);
    let is_app = bundle
        .bundlePath()
        .pathExtension()
        .to_string()
        .eq_ignore_ascii_case("app");
    if has_identifier && is_app {
        return None;
    }
    Some(Error::new(
        "use desktop notifications",
        "the app is not running from an app bundle (.app with a bundle identifier); \
         see docs/distribution/notifications.md",
    ))
}

fn center() -> Result<Retained<UNUserNotificationCenter>> {
    match missing_bundle() {
        Some(error) => Err(error),
        None => Ok(UNUserNotificationCenter::currentNotificationCenter()),
    }
}

/// Sets the center's delegate. Called by `run` before the app finishes launching,
/// which is when macOS hands over the click that launched it. Does nothing
/// outside a bundle.
pub(crate) fn install_delegate() {
    let Ok(center) = center() else {
        return;
    };
    DELEGATE.with(|slot| {
        let delegate = slot.get_or_init(NotificationDelegate::new);
        center.setDelegate(Some(ProtocolObject::from_ref(&**delegate)));
    });
}

/// A channel that calls `f` with the first value sent to it.
fn once<T: Send + 'static>(tasks: &Tasks, f: impl FnOnce(T) + 'static) -> Sender<T> {
    let mut f = Some(f);
    tasks.channel(move |value| {
        if let Some(f) = f.take() {
            f(value);
        }
    })
}

fn error_detail(error: *mut NSError) -> Option<String> {
    // SAFETY: 完了ハンドラに渡された NSError か NULL。
    unsafe { error.as_ref() }.map(|error| {
        format!(
            "{} ({} {})",
            error.localizedDescription(),
            error.domain(),
            error.code()
        )
    })
}

fn permission_of(status: UNAuthorizationStatus) -> NotificationPermission {
    match status {
        UNAuthorizationStatus::NotDetermined => NotificationPermission::NotAsked,
        UNAuthorizationStatus::Denied => NotificationPermission::Denied,
        // Provisional (静かに通知センターへだけ届く) と Ephemeral (App Clip) も
        // 出せる状態に数える。
        _ => NotificationPermission::Granted,
    }
}

/// Desktop notifications (`UNUserNotificationCenter`). Get it with
/// [`Ui::desktop_notifications`](crate::Ui::desktop_notifications).
#[derive(Clone)]
pub struct DesktopNotifications {
    tasks: Tasks,
}

impl DesktopNotifications {
    pub(crate) fn new(tasks: Tasks) -> Self {
        Self { tasks }
    }

    /// Passes whether the user lets the app show notifications
    /// (`getNotificationSettingsWithCompletionHandler:`), or `Err` outside an app
    /// bundle.
    pub fn permission(&self, f: impl FnOnce(Result<NotificationPermission>) + 'static) {
        let center = match center() {
            Ok(center) => center,
            Err(error) => return self.fail(error, f),
        };
        let sender = once(&self.tasks, f);
        let block = RcBlock::new(move |settings: NonNull<UNNotificationSettings>| {
            // SAFETY: 完了ハンドラに渡された設定は呼び出しの間は生きている。
            let status = unsafe { settings.as_ref() }.authorizationStatus();
            let _ = sender.send(Ok(permission_of(status)));
        });
        center.getNotificationSettingsWithCompletionHandler(&block);
    }

    /// Asks the user for permission (alerts and sounds) and passes the answer, or
    /// `Err` outside an app bundle or when macOS refuses the app
    /// (`UNErrorCodeNotificationsNotAllowed`).
    ///
    /// macOS asks only once; after that it passes the user's earlier answer
    /// without showing anything.
    pub fn request_permission(&self, f: impl FnOnce(Result<NotificationPermission>) + 'static) {
        let center = match center() {
            Ok(center) => center,
            Err(error) => return self.fail(error, f),
        };
        let sender = once(&self.tasks, f);
        let block = RcBlock::new(move |granted: Bool, error: *mut NSError| {
            let result = match error_detail(error) {
                Some(detail) => Err(Error::new(
                    "ask for permission to show desktop notifications",
                    detail,
                )),
                None if granted.as_bool() => Ok(NotificationPermission::Granted),
                None => Ok(NotificationPermission::Denied),
            };
            let _ = sender.send(result);
        });
        center.requestAuthorizationWithOptions_completionHandler(
            UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
            &block,
        );
    }

    /// Shows `notification` with the default sound, replacing one shown with the
    /// same identifier, and passes whether macOS took it
    /// (`addNotificationRequest:withCompletionHandler:`).
    ///
    /// `Err` outside an app bundle, or when macOS refuses the app
    /// (`UNErrorCodeNotificationsNotAllowed`). macOS takes a request sent before
    /// the user has been asked, and shows it only once they allow notifications.
    pub fn send(&self, notification: &DesktopNotification, f: impl FnOnce(Result<()>) + 'static) {
        if let Err(error) = notification.check() {
            return self.fail(error, f);
        }
        let center = match center() {
            Ok(center) => center,
            Err(error) => return self.fail(error, f),
        };
        let content = UNMutableNotificationContent::new();
        content.setTitle(&NSString::from_str(notification.title()));
        if !notification.body().is_empty() {
            content.setBody(&NSString::from_str(notification.body()));
        }
        content.setSound(Some(&UNNotificationSound::defaultSound()));
        let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
            &NSString::from_str(notification.id()),
            &content,
            None,
        );
        let sender = once(&self.tasks, f);
        let block = RcBlock::new(move |error: *mut NSError| {
            let result = match error_detail(error) {
                Some(detail) => Err(Error::new("send the desktop notification", detail)),
                None => Ok(()),
            };
            let _ = sender.send(result);
        });
        center.addNotificationRequest_withCompletionHandler(&request, Some(&block));
    }

    /// Removes the notification with identifier `id` from the screen and from
    /// Notification Center. Nothing happens if there is none, or outside an app
    /// bundle.
    pub fn withdraw(&self, id: &str) {
        if check_desktop_notification_id(id).is_err() {
            return;
        }
        let Ok(center) = center() else {
            return;
        };
        let ids = NSArray::from_retained_slice(&[NSString::from_str(id)]);
        center.removeDeliveredNotificationsWithIdentifiers(&ids);
        center.removePendingNotificationRequestsWithIdentifiers(&ids);
    }

    /// Called with a notification's identifier when the user clicks it. Setting it
    /// again replaces the previous closure.
    ///
    /// A click that launched the app arrives once this is set.
    pub fn on_activate(&self, f: impl FnMut(&str) + 'static) {
        ACTIVATIONS.with(|activations| activations.set_handler(f));
    }

    /// Calls [`on_activate`](Self::on_activate) with `id`, as a click does. For
    /// tests and automation.
    pub fn activate(&self, id: &str) {
        ACTIVATIONS.with(|activations| activations.activate(id));
    }

    fn fail<T: 'static>(&self, error: Error, f: impl FnOnce(Result<T>) + 'static) {
        self.tasks.spawn(async move { f(Err(error)) });
    }
}
