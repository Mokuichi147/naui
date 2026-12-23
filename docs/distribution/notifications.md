# Desktop notifications and how an app is distributed

[`DesktopNotifications`](../../crates/naui/src/desktop_notifications.rs)
(`ui.desktop_notifications()`) hands notifications to the OS, which shows them
outside the app's windows and keeps them in its notification center. Unlike
widgets, whether they appear depends on how the app was installed: each OS shows
a notification under an app identity (its name and icon, and the switch the user
turns it off with), and where that identity comes from differs by platform and by
distribution method.

This page lists, for each distribution method, whether notifications work, what
the app has to provide, and what naui does when the condition is not met. For
opening files and URLs, and for single-instance behavior, see
[Opening files and URLs](opening-files-and-urls.md); for the icon, see
[The app icon](app-icon.md).

These are not [`Toast`](../widgets.md)s. A toast is drawn inside a window for
something the user is looking at; a desktop notification reaches the user while
the app is in the background. Windows calls its desktop notifications "toast
notifications", which is why naui names them after the desktop.

## At a glance

| Distribution method | Notifications | What the app provides | When the condition is not met |
| --- | --- | --- | --- |
| macOS, `cargo run` (a bare executable; one [wrapped in an `.app`](app-icon.md#cargo-run-in-an-app) counts as an `.app`) | No | — | Every method passes `Err` ("not running from an app bundle"); nothing is touched |
| macOS, `.app` | Yes, once the user allows them | `CFBundleIdentifier` in `Info.plist`; a code signature | A `.app` in a temporary folder (`/tmp`) is refused: `Err` from `request_permission` and `send` |
| Linux, `cargo run` on GNOME | No | — | Dropped by GNOME Shell without a word; `send` passes `Ok` |
| Linux, `cargo run` on KDE and others | Yes | — | — |
| Linux, a package that installs `<app_id>.desktop` (`.deb`, `.rpm`, AppImage with the desktop file installed) | Yes | A `.desktop` file named after `Settings::app_id` | See `cargo run` on GNOME |
| Linux, Flatpak | Yes (through the notification portal) | Nothing beyond what Flatpak requires | Turned off by the user: dropped without a word |
| Windows, `cargo run`, a plain exe, an MSI or setup installer | Yes | Nothing; naui registers the identity under the current user (through Windows App SDK) | Turned off by the user in Settings: `Err` from `send` |
| Windows, MSIX | Yes | Nothing beyond the package | As above |
| Web, `https:` or `http://localhost` | Yes, once the user allows them | Ask from a click | `Err` where the Notification API is missing (plain `http:`, iOS Safari outside a home-screen web app, Chrome on Android) |

On every platform, a click reaches `on_activate` while the app is running. On
macOS and Windows a click on a notification left after the app has exited
starts the app, and the click arrives once `on_activate` is set. Inside a test case run by `naui::test_cases!` nothing reaches the OS on
any platform (see `naui::testing::desktop_notifications`).

## macOS

naui uses `UNUserNotificationCenter`. It belongs to an app bundle: macOS looks the
app up through Launch Services by the main bundle's URL to show its name and icon
and to keep the user's answer.

| Distribution method | What happens |
| --- | --- |
| `cargo run`, `cargo test` | The process has no bundle. Touching the notification center there raises an Objective-C exception, so naui checks first and every method passes `Err`; `withdraw` does nothing. An `Info.plist` embedded in the executable (`__TEXT,__info_plist`) gives a bundle identifier but still no `.app`, so it is treated the same |
| `.app` under a temporary folder (`/tmp`, `/private/tmp`) | macOS refuses the app without asking: `request_permission` and `send` pass `Err` with `UNErrorDomain` 1 ("Notifications are not allowed for this application"), and `permission` passes `NotAsked`. Registering it with Launch Services (`lsregister -f`) does not change this |
| `.app` anywhere else (the build folder, `/Applications`, a `.dmg`) | Works once the user allows it. The first `request_permission` asks; the answer is kept per bundle identifier |

What the `.app` needs:

- `CFBundleIdentifier` in `Contents/Info.plist`. Nothing else in `Info.plist` is
  needed for local notifications. The name and icon shown come from the bundle
  (`CFBundleName`, `CFBundleIconFile`).
- A code signature. With an ad-hoc signature (`codesign --sign -`) and the `.app`
  in the build folder, macOS 27.0.1 accepted `send` and left `request_permission`
  waiting for the user's answer, rather than refusing as it does in `/tmp`; the
  question itself and a notification on screen have not been checked. Whether
  the user's answer survives rebuilding an ad-hoc signed app has not been
  checked either; a Developer ID signature keeps the app's identity across
  builds.
- [`examples/gallery/packaging/macos/build-dmg.sh`](../../examples/gallery/packaging/macos/build-dmg.sh)
  builds a `.app` that meets these.

How it behaves:

- `request_permission` asks for alerts and sounds. macOS asks once; after that it
  passes the earlier answer, and only System Settings can change it.
- `send` while the user has not been asked yet (`NotAsked`) passes `Ok` (macOS
  takes the request); macOS shows notifications only once the user has allowed
  them, so call `request_permission` before the first one. When macOS refuses
  the app, `send` passes `Err` (`UNErrorDomain` 1).
- Notifications are shown as banners, with the default sound, also while the app
  is in front (naui's delegate answers `willPresentNotification` with banner,
  list and sound).
- A click brings the app to the front (macOS does this) and reaches
  `on_activate`. The delegate is set before the app finishes launching, so a
  click that launched the app is kept and passed on once `on_activate` is set.

## Linux

naui uses `GNotification` (`g_application_send_notification`). GLib hands the
notification to whichever service it finds, in this order:

1. The notification portal (`org.freedesktop.portal.Notification`) inside Flatpak,
   and inside Snap when the `desktop` plug is connected.
2. GNOME Shell's `org.gtk.Notifications`.
3. `org.freedesktop.Notifications` (KDE Plasma, Xfce, notification daemons such as
   mako and dunst).

`GNOTIFICATION_BACKEND` (`portal`, `gtk` or `freedesktop`) forces one. None of
them tells the app whether the notification was shown, so `send` passes `Ok`
once it has been handed over, and `permission` and `request_permission` always
pass `Granted`: there is nothing to ask and nothing to read.

| Distribution method | What happens |
| --- | --- |
| `cargo run` on GNOME | GNOME Shell looks the app up by `<Settings::app_id>.desktop` and, when there is none, rejects the notification. GLib drops the rejection, so nothing is shown and the app is not told |
| `cargo run` on KDE and others | Shown: `org.freedesktop.Notifications` does not need a `.desktop` file (GLib passes the app ID as the `desktop-entry` hint) |
| A package that installs `<app_id>.desktop` | Shown on every desktop. The `.desktop` file is found in `~/.local/share/applications` or `/usr/share/applications` (any directory in `XDG_DATA_DIRS`) |
| Flatpak | Shown through the portal. The user can turn the app's notifications off in Settings; the portal then drops them without telling the app |

What the app needs:

- A `.desktop` file whose name is `Settings::app_id` followed by `.desktop`, for
  GNOME. While developing, copying one to `~/.local/share/applications/` is enough.
  [`examples/gallery/packaging/linux/org.naui.Gallery.desktop`](../../examples/gallery/packaging/linux/org.naui.Gallery.desktop)
  is the Gallery's, installed by its `.deb`.
- The app registered on the session bus, which `naui::run` does. `send` passes
  `Err` if the `GtkApplication` is not registered.

How a click comes back:

- Each notification names the app action `app.naui-desktop-notification`, with
  its identifier as the target, as its default action. On GNOME the click comes
  back over D-Bus to the bus name of the app ID (`org.freedesktop.Application`'s
  `ActivateAction`), so only the instance that owns that name receives it: an app
  started as not unique (`G_APPLICATION_NON_UNIQUE`) sends notifications but does
  not receive the clicks. The notification portal (Flatpak) returns clicks on an
  `app.` action the same way. Only `org.freedesktop.Notifications` delivers the
  click to the process that sent the notification.
- Because the notification has a default action, a click never emits the
  application's `activate` signal (which naui uses to build the UI).
- Nothing comes to the front. Call `Window::show` in `on_activate`.

## Windows

naui uses the Windows App SDK's `AppNotificationManager`
(`Microsoft.Windows.AppNotifications`), from the runtime naui already attaches for
WinUI 3. Windows shows a notification under an AppUserModelID.

| Distribution method | Identity | What happens |
| --- | --- | --- |
| MSIX | The package's | Works. naui calls `Register()` so that clicks come back to the app |
| `cargo run`, a plain exe, an MSI or setup installer, with or without the Windows App SDK runtime bundled (`self-contained`) | `Settings::app_id`, registered through Windows App SDK | Works without a Start menu shortcut. See below |

WinRT's own `ToastNotificationManager` is not used: Windows App SDK's
registration adds a COM activator to the identity, which is what lets a click
start the app after it has exited.

For an app that is not packaged, the first time notifications are used
(`permission`, `request_permission`, `send` or `withdraw`) naui sets the
process's AppUserModelID to `Settings::app_id`, then gets
`AppNotificationManager` and calls `Register`, which writes under the current
user:

```text
HKEY_CURRENT_USER\Software\Classes\AppUserModelId\<Settings::app_id>
    DisplayName = <Settings::name>      (naui replaces the exe name Windows App SDK writes)
    CustomActivator = {CLSID}
HKEY_CURRENT_USER\Software\Classes\CLSID\{CLSID}\LocalServer32
    (default) = "<path of the exe>" ----AppNotificationActivated:
```

- The order matters. Windows App SDK decides which AppUserModelID an unpackaged
  app's notifications go to when `AppNotificationManager` is first touched. If the
  process's AppUserModelID is set only after that, `Register` still writes the
  keys for `Settings::app_id`, but the notifications go to an ID Windows App SDK
  makes from the exe, which has no registration, and Windows drops them without a
  word while `send` passes `Ok`. An app that also uses `AppNotificationManager`
  directly must not touch it before naui's first call.
- When the app exits, naui calls `Unregister`, which only lets go of the running
  process, so that a later click starts the app again. The keys stay.
- The COM activator names the exe by its path.
- Changing `Settings::app_id` makes Windows treat the app as a new one (a new
  entry in Settings > System > Notifications).
- `Register(displayName, iconUri)` refuses to register without an icon file, and
  naui has the app's icon (`Settings::icon`) only in memory, so naui uses
  `Register()` and then writes `DisplayName` itself. Notifications show a generic
  icon.
- Setting the process's AppUserModelID can also change how the taskbar groups
  the app's windows (by `Settings::app_id` instead of the exe's path).

How it behaves:

- Windows never asks. `permission` and `request_permission` read the app's switch
  in Settings (`AppNotificationManager.Setting`): `Granted` when it is on, `Denied`
  when the user, a group policy or the manifest turned it off, or when Windows
  reports notifications as unsupported.
- `send` passes `Err` when the switch is off, and when the app cannot be
  registered. Windows App SDK does not support app notifications for an app run
  as administrator.
- Notifications have the identifier as their `Tag`, in the group `naui`, so one
  sent with the same identifier replaces the earlier one and `withdraw` removes it
  from the screen and from Notification Center (`RemoveByTagAndGroupAsync`). The
  identifier is also the toast's `launch` argument, which comes back with a click.
- A click while the app runs reaches `on_activate` through `NotificationInvoked`,
  from the popup and from Notification Center.
- A click after the app has exited starts the exe through the COM activator, with
  `----AppNotificationActivated:` on its command line. naui reads the click before
  the app's `build` runs (`AppInstance::GetActivatedEventArgs`) and passes it to
  `on_activate` once that is set. The app starts as it normally does, with its
  windows; nothing else comes to the front. Call `Window::show` in `on_activate`.

What an uninstaller removes (naui cannot run when the app is uninstalled). All of
it is under the current user, for each user who ran the app:

| Key | Written by |
| --- | --- |
| `HKCU\Software\Classes\AppUserModelId\<Settings::app_id>` | Windows App SDK's `Register` (naui rewrites `DisplayName`) |
| `HKCU\Software\Classes\CLSID\{CLSID}`, the CLSID being the `CustomActivator` above | Windows App SDK's `Register` |
| `HKCU\Software\Microsoft\Windows\CurrentVersion\Notifications\Settings\<Settings::app_id>` | Windows, once a notification has been shown (the user's switch and counters) |
| `HKCU\Software\Microsoft\Windows\CurrentVersion\PushNotifications\Backup\<Settings::app_id>` | Windows, likewise |

Running the app once with a call to `AppNotificationManager::UnregisterAll`
(after naui has registered it, so that it names the same AppUserModelID) removes
the first two; whether it also removes the two Windows writes has not been
checked.

Checked on Windows 11 10.0.26300, without a Start menu shortcut, with the app
started from Explorer: the popup on screen with `Settings::name`, a click on the
popup and on the entry in Notification Center while the app runs, a click in
Notification Center after the app has exited (which starts it), replacing by
identifier, `withdraw`, and `send` passing `Err` after the switch is turned off in
Settings. Not checked: an app run as administrator, and the icon (none is set, so
Windows shows a generic one).

When checking this yourself, start the app from Explorer or an ordinary terminal.
A process started from inside some packaged (MSIX) desktop apps, such as the
Claude desktop app, runs with `HKCU\Software\Classes` virtualized into that
package's private registry: the registration above is invisible to Windows, and
nothing is shown although `send` passes `Ok`.

## Web

naui uses the Notification API (`new Notification(title, { body, tag })`).

| Where the page runs | What happens |
| --- | --- |
| `https:`, or `http://localhost` / `http://127.0.0.1` | Works once the user allows it |
| Plain `http:` elsewhere | The API is missing outside a secure context: every method passes `Err` |
| Safari on iOS and iPadOS | Only a web app added to the home screen has the API, and even there it shows notifications only from a service worker, which naui does not register |
| Chrome on Android | `new Notification` throws (Android wants a service worker): `send` passes `Err` |

How it behaves:

- `request_permission` calls `Notification.requestPermission()`. Firefox and
  Safari ask only inside a user action, so call it from a button's `on_click`.
  Once the user has answered, browsers pass the same answer without asking.
- `send` passes `Err` unless the permission is `Granted`.
- The identifier is the notification's `tag`, so the browser replaces an earlier
  one with the same identifier.
- A click brings the page back (naui calls `window.focus()`), closes the
  notification and reaches `on_activate`. Clicks reach the page only while it is
  open; after a reload, notifications from before are no longer the page's, and
  `withdraw` cannot reach them either.
