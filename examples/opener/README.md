# opener

Lists the files and URLs it is asked to open, as a single instance: launching
it again while it runs adds that launch's files to the window that is already
open, and a launch with nothing to open counts as a reopen.

```sh
cargo run -p opener -- README.md opener-example://hello
```

Run the same command again from another terminal while the first one runs. On
Linux and Windows the second process hands its arguments to the first and ends;
on macOS a bare executable is not a single instance, so the files only reach the
first one through the `.app` below.

File associations and the `opener-example:` URL scheme need the app to be
installed in the form its platform reads:

- **macOS**: `macos/bundle.sh --register` builds `target/opener.app` from
  `macos/Info.plist` and registers it with LaunchServices. Then
  `open -a target/opener.app README.md` and `open opener-example://hello` reach
  the running app, and so does a click on its Dock icon (`on_reopen`).
- **Linux**: copy `linux/org.naui.Opener.desktop` to
  `~/.local/share/applications/`, put the `opener` binary on the `PATH`, and run
  `update-desktop-database ~/.local/share/applications`. Then
  `xdg-open opener-example://hello` and "Open With" on a text file reach it.
- **Windows**: see the registry entries and the MSIX manifest in
  [Single instance, opening files and URLs](../../docs/distribution/opening-files-and-urls.md#windows).

The app uses `Ui::on_open` and `Ui::on_reopen`; the conditions for each way of
distributing an app are in the document above.
