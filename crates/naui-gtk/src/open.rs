//! Files and URLs the app is asked to open, and launches while it runs.
//!
//! `GApplication` gives both: with `G_APPLICATION_HANDLES_OPEN`, a second launch
//! with files hands them to the running process as the `open` signal, and one
//! without files as another `activate`. naui reads the command line itself
//! ([`Settings::launch_targets`](naui_core::Settings)) instead of passing it to
//! `g_application_run`, whose option parsing would take `--help` and refuse
//! options it does not know.

use gtk::gio;
use gtk::prelude::*;
use naui_core::OpenTarget;

use crate::Ui;

/// The `GFile`s of the `open` signal as targets. Local files become paths, and
/// anything else (`myapp://…`, which GIO keeps as it was given) a URL.
pub(crate) fn targets_from_files(files: &[gio::File]) -> Vec<OpenTarget> {
    files
        .iter()
        .map(|file| match file.path() {
            Some(path) => OpenTarget::File(path),
            None => OpenTarget::from_url(&file.uri()),
        })
        .collect()
}

/// The targets as `GFile`s, for handing them to the running process.
pub(crate) fn files_from_targets(targets: &[OpenTarget]) -> Vec<gio::File> {
    targets
        .iter()
        .map(|target| match target {
            OpenTarget::File(path) => gio::File::for_path(path),
            OpenTarget::Url(url) => gio::File::for_uri(url),
        })
        .collect()
}

/// Hands this launch to the process that already runs, and waits until the
/// message has left (`g_application_run` does the same before it returns in a
/// second instance).
pub(crate) fn hand_over(app: &impl IsA<gio::Application>, targets: &[OpenTarget]) {
    if targets.is_empty() {
        app.activate();
    } else {
        app.open(&files_from_targets(targets), "");
    }
    if let Some(connection) = app.dbus_connection() {
        let _ = connection.flush_sync(gio::Cancellable::NONE);
    }
}

/// The running app was launched again, with or without files: its most recently
/// focused window comes to the front (with the launch's activation token, which
/// `GtkApplication` has put in place), and the targets go to `on_open`, or the
/// launch to `on_reopen` when there were none.
pub(crate) fn launched_again(ui: &Ui, targets: Vec<OpenTarget>) {
    if let Some(window) = ui.0.app.active_window() {
        window.present();
    }
    if targets.is_empty() {
        ui.0.open_requests.reopen();
    } else {
        ui.0.open_requests.open(targets);
    }
}
