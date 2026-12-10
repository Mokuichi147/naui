# Single instance, opening files and URLs

How an app gets the files and URLs it is asked to open, and what happens when it
is launched again while it runs, for each way of distributing it. The API is
small; most of what decides whether it works is outside the app, in what the
package declares to the OS.

```rust
let settings = naui::Settings::new("viewer")
    // The key of the single instance, and the ID the package declares.
    .app_id("com.example.Viewer");
naui::run(settings, |ui| {
    let window = ui.window("viewer", 640.0, 480.0)?;
    window.show();
    ui.on_open(|targets| {
        for target in targets {
            match target {
                naui::OpenTarget::File(path) => { /* open the document */ }
                naui::OpenTarget::Url(url) => { /* follow the link */ }
            }
        }
    });
    // The window has already been brought to the front.
    ui.on_reopen(|| {});
    Ok(())
})
```

- `Ui::on_open` gets the files and URLs: those on the command line, documents
  opened with the app in the file manager, links with a URL scheme the app
  claims, and, in an app that already runs, those of a later launch. Files come
  as absolute paths (`OpenTarget::File`), anything else as the URL
  (`OpenTarget::Url`). Those given at launch wait until `on_open` is set and
  arrive on the next turn of the event loop, after `build` has returned.
- `Ui::on_reopen` is called when the app is launched again with nothing to
  open (and on macOS, when its Dock icon is clicked).
- `Settings::single_instance` (default `true`) makes a later launch hand itself
  to the running app and end: `run` returns `Ok(())` in it without calling
  `build`. The app ID (`Settings::app_id`) is the key, so keep it the same as the
  one the package declares.
- `Settings::open_targets` names the files and URLs of this launch instead of
  reading the command line. By default every argument that does not start with
  `-` is one (after a lone `--`, every argument is), read with
  `open_targets_from_args`. An app with options that take values
  (`--config app.toml`) parses its command line itself and passes only the
  files.

The [example `opener`](../../examples/opener) lists what it is asked to open, and
carries the files below for macOS and Linux.

The ways of distributing an app are called as in
[Desktop notifications](notifications.md): `cargo run` (the bare executable), a
macOS `.app`, a plain Windows exe or an installer that is not MSIX, MSIX, a Linux
package (`.deb` and the like) that installs a `.desktop` file, Flatpak, and the Web.

## What each way of distributing provides

| | Single instance | Files and URLs on the command line | Opening a file type with the app | The app's URL scheme | Reopen |
| --- | --- | --- | --- | --- | --- |
| macOS, `cargo run` | No (each run is its own process) | Yes | No | No | Not verified (a click on the Dock icon of a running bare executable) |
| macOS `.app` | Always (LaunchServices), whatever `single_instance` says | Only when the executable inside is run directly | `CFBundleDocumentTypes` | `CFBundleURLTypes` | Dock icon, opening the app again from the Finder or with `open` |
| Linux, `cargo run` | Yes (session bus) | Yes | Needs a `.desktop` file installed in `~/.local/share/applications` | Same | A later launch without files |
| Linux package with a `.desktop` file | Yes | Yes (`Exec=app %U`) | `MimeType=` in the `.desktop` file | `MimeType=x-scheme-handler/<scheme>;` | Same |
| Flatpak | Yes (the app may own its own ID on the bus) | Yes, as paths in the document portal | `MimeType=` in the exported `.desktop` file | Same | Same |
| Windows, `cargo run` or a plain exe | Yes (`AppInstance`) | Yes | Registry (`"app.exe" "%1"`) | Registry (`URL Protocol`) | A later launch without files |
| Windows MSIX | Yes | Yes (with an app execution alias) | `windows.fileTypeAssociation` | `windows.protocol` | Same |
| Web | No (each tab runs on its own) | No | No | No | No |

The Windows rows are built on the Windows App SDK's documented behavior and have
not yet been checked on a real machine (see [Windows](#windows)).

## macOS

LaunchServices hands files and URLs to the app delegate
(`application:openURLs:`), and a running `.app` is always a single instance:
opening it again, or opening a document with it, goes to the process that runs.
Nothing in the app decides this, so `Settings::single_instance(false)` has no
effect on a `.app` (`open -n` starts another instance on purpose).

- **`cargo run`.** The bare executable is not registered with LaunchServices, so
  it has no file types or URL scheme, and each run is its own process. The
  command line is read as described above (AppKit itself does not treat
  arguments as files). This is also the case for the executable inside a `.app`
  run directly from a terminal.
- **`.app`.** The bundle's `Contents/Info.plist` declares what it opens:

  ```xml
  <key>CFBundleIdentifier</key>
  <string>com.example.Viewer</string>
  <key>CFBundleDocumentTypes</key>
  <array>
    <dict>
      <key>CFBundleTypeName</key>
      <string>Text</string>
      <key>CFBundleTypeRole</key>
      <string>Viewer</string>
      <key>LSHandlerRank</key>
      <string>Alternate</string>
      <key>LSItemContentTypes</key>
      <array><string>public.plain-text</string></array>
    </dict>
  </array>
  <key>CFBundleURLTypes</key>
  <array>
    <dict>
      <key>CFBundleURLName</key>
      <string>com.example.Viewer</string>
      <key>CFBundleURLSchemes</key>
      <array><string>viewer</string></array>
    </dict>
  </array>
  ```

  LaunchServices reads it when the app is copied into `/Applications` or first
  seen by the Finder. During development, `lsregister -f path/to/App.app`
  registers it at once (`lsregister -u` removes it); the tool is in
  `/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/`.
  A bundle in a temporary directory (`/tmp`) was not registered for its URL
  scheme even with `lsregister`; one under the home folder was.
  `examples/opener/macos/bundle.sh --register` builds and registers the example.
- Files given at launch arrive before `applicationDidFinishLaunching:`, so before
  `build` runs; naui keeps them for `on_open`.
- `on_reopen` is `applicationShouldHandleReopen:hasVisibleWindows:`: a click on
  the Dock icon, or the app opened again from the Finder or with `open` while it
  runs. AppKit has already made the app active, and then brings back a minimized
  window when none is visible.

## Linux

`GApplication` gives both: naui registers the app ID on the session bus before
building anything, and when another process already holds it, the launch is sent
there (its files and URLs as they were given, or another `activate` without any)
and `run` returns. The running app presents its most recently focused window with the
activation token of the new launch, so Wayland compositors let it come to the
front.

- **`cargo run`.** Single instance works as soon as there is a session bus. Files
  and URLs on the command line arrive in `on_open`. Without a session bus,
  GApplication carries on as if the app were not unique.
- **A `.desktop` file** names the types and schemes, and passes them on the
  command line with `%U`:

  ```ini
  [Desktop Entry]
  Type=Application
  Name=Viewer
  Exec=viewer %U
  MimeType=text/plain;x-scheme-handler/viewer;
  ```

  Name the file after the app ID (`com.example.Viewer.desktop`); desktops match
  windows to their launcher by it. Install it in `/usr/share/applications` from a
  package, or in `~/.local/share/applications` during development, then run
  `update-desktop-database` on that directory. `xdg-mime default
  com.example.Viewer.desktop x-scheme-handler/viewer` makes the app the default
  for its scheme. `examples/opener/linux/` has the example's file.
- `DBusActivatable=true` works too: the bus starts the app with
  `--gapplication-service`, which naui passes on to GApplication, and the files
  arrive over D-Bus. They arrive as `GFile`s there, and with GVfs (most GNOME
  desktops) a URL of the app's own scheme without a path gets one on the way
  (`viewer://open?x=1` arrives as `viewer://open/?x=1`, `viewer:x` as
  `viewer:///x`). Without `DBusActivatable`, URLs arrive as given: a later launch
  hands them to the running process as strings, not as `GFile`s.
- **Flatpak.** The Flatpak ID is the app ID. A sandboxed app may own its own ID on
  the session bus, so single instance needs no extra permission. Files opened
  from outside the sandbox arrive as paths in the document portal
  (`/run/user/<uid>/doc/…`), which the app can read and write. The `.desktop`
  file is exported from the Flatpak with its `MimeType=` line.
- `Settings::single_instance(false)` makes the app `G_APPLICATION_NON_UNIQUE`. It
  then has no name on the bus, which D-Bus activation reaches the app by. It can
  still send desktop notifications, but GNOME Shell and Flatpak's notification
  portal return a click on one to the app ID's bus name, so such an instance
  does not get the click (only `org.freedesktop.Notifications`, as on KDE,
  delivers it).

## Windows

naui uses the Windows App SDK's `Microsoft.Windows.AppLifecycle.AppInstance`,
which works with and without a package. Before XAML starts, the app ID is
registered as the instance's key (`FindOrRegisterForKey`); when another process
holds it, the activation is redirected there (`RedirectActivationToAsync`) and
`run` returns. The running app gets it on `AppInstance::Activated`, restores and
brings forward its last shown window (the new process passes on its right to the
foreground with `AllowSetForegroundWindow`), and calls `on_open` or `on_reopen`.

- **`cargo run` and a plain exe.** Single instance works as is. Windows passes
  files and URLs on the command line, as the registry entries say. An installer
  (or the app itself) writes them, per user under `HKEY_CURRENT_USER`:

  ```text
  HKCU\Software\Classes\.txt\OpenWithProgids        value "Viewer.Text" (empty)
  HKCU\Software\Classes\Viewer.Text\shell\open\command
      (default) = "C:\Program Files\Viewer\viewer.exe" "%1"
  HKCU\Software\Classes\viewer                      (default) = "URL:Viewer", "URL Protocol" = ""
  HKCU\Software\Classes\viewer\shell\open\command
      (default) = "C:\Program Files\Viewer\viewer.exe" "%1"
  ```

  The Windows App SDK can write the same entries
  (`ActivationRegistrationManager`); naui does not wrap it.
- **MSIX.** The package manifest declares them, and the files and URI arrive as a
  `File` or `Protocol` activation, not on the command line:

  ```xml
  <Extensions>
    <uap:Extension Category="windows.fileTypeAssociation">
      <uap:FileTypeAssociation Name="text">
        <uap:SupportedFileTypes>
          <uap:FileType>.txt</uap:FileType>
        </uap:SupportedFileTypes>
      </uap:FileTypeAssociation>
    </uap:Extension>
    <uap:Extension Category="windows.protocol">
      <uap:Protocol Name="viewer" />
    </uap:Extension>
  </Extensions>
  ```

- A later launch redirected to the running app as a plain launch carries its
  command line, which the running app reads with `open_targets_from_args`. So
  `Settings::open_targets` of the later launch does not reach it, and a relative
  path is resolved against the running app's working directory, not the later
  launch's. File associations always pass absolute paths.
- **Not yet checked on a real machine**: the redirection between two processes,
  the window coming to the front, registry associations and MSIX activations.
  The CI tests cover how a redirected activation crosses to the UI thread and
  reaches `on_open` and `on_reopen`.

## Web

A page is not opened with files or with a URL scheme of its own, and opening it
again opens another tab that runs on its own, so `on_open` and `on_reopen` are
never called and `single_instance` does nothing. Browsers have pieces of this
for installed web apps (`navigator.registerProtocolHandler`, and the File
Handling API's `launchQueue` in Chromium), which naui does not use.

## Not covered yet

Three features hang on the same registration, and were looked at with this but
left for later:

- **Recent documents.** macOS lists them in the Dock menu and an "Open Recent"
  menu once the app tells `NSDocumentController` (`noteNewRecentDocumentURL:`),
  for the types its `CFBundleDocumentTypes` declares. GTK writes them with
  `GtkRecentManager` (a Flatpak writes inside its sandbox unless given
  `--filesystem=xdg-data/recently-used.xbel`). Windows adds them with
  `SHAddToRecentDocs`, and they appear in the taskbar's jump list only for file
  types registered to the app. An "Open Recent" menu also needs `MenuBar` to
  carry a list the platform fills. Planned for [v0.23.0](../roadmap.md#v0230).
- **The Dock menu and the jump list.** macOS builds the Dock menu at run time
  (`applicationDockMenu:`) in any distribution. Windows's `JumpList` needs a
  package identity, and an unpackaged app goes through `ICustomDestinationList`
  with an AppUserModelID. Linux has only the static `Actions=` of a `.desktop`
  file, which GTK cannot change while the app runs, so what all three share is a
  fixed list of actions declared in the package. Which shape naui offers is to
  be decided first ([v0.23.0](../roadmap.md#v0230)).
- **Registering file types and schemes at run time** (`ActivationRegistrationManager`
  on Windows, `LSSetDefaultHandlerForURLScheme` on macOS, `xdg-mime` on Linux).
  Installers and packages do this today.
