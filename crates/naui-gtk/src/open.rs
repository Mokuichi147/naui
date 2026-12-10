//! Files and URLs the app is asked to open, and launches while it runs.
//!
//! `GApplication` gives both: a second launch finds the running process on the
//! session bus, and hands it what it was given, or another `activate` when it was
//! given nothing. naui reads the command line itself
//! ([`Settings::launch_targets`](naui_core::Settings)) instead of passing it to
//! `g_application_run`, whose option parsing would take `--help` and refuse
//! options it does not know.
//!
//! A later launch hands its files and URLs over with the app action
//! [`HAND_OVER_ACTION`], as they were given, and not with the `open` signal:
//! that carries them as `GFile`s, and GVfs rewrites URLs of schemes it does not
//! know on the way (`myapp://host` arrives as `myapp://host/`, `myapp:x` as
//! `myapp:///x`). The `open` signal still comes from launchers that use D-Bus
//! activation (`DBusActivatable=true`), and is handled too.

use std::ffi::OsString;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;

use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use naui_core::OpenTarget;

/// The app action a later launch hands its targets to the running process with.
/// Its parameter is [`targets_to_variant`]'s.
pub(crate) const HAND_OVER_ACTION: &str = "naui-open-targets";

/// The targets as the parameter of [`HAND_OVER_ACTION`]: for each, whether it is
/// a file, and the path's bytes or the URL as given (`a(bay)`).
fn targets_to_variant(targets: &[OpenTarget]) -> glib::Variant {
    targets
        .iter()
        .map(|target| match target {
            OpenTarget::File(path) => (true, path.as_os_str().as_bytes().to_vec()),
            OpenTarget::Url(url) => (false, url.as_bytes().to_vec()),
        })
        .collect::<Vec<_>>()
        .to_variant()
}

/// The type of [`HAND_OVER_ACTION`]'s parameter.
pub(crate) fn targets_variant_type() -> std::borrow::Cow<'static, glib::VariantTy> {
    <Vec<(bool, Vec<u8>)>>::static_variant_type()
}

/// The targets back from [`HAND_OVER_ACTION`]'s parameter. `None` for anything
/// else (an action activated by hand with the wrong parameter).
pub(crate) fn targets_from_variant(variant: &glib::Variant) -> Option<Vec<OpenTarget>> {
    variant
        .get::<Vec<(bool, Vec<u8>)>>()?
        .into_iter()
        .map(|(file, bytes)| {
            if file {
                Some(OpenTarget::File(PathBuf::from(OsString::from_vec(bytes))))
            } else {
                String::from_utf8(bytes).ok().map(OpenTarget::Url)
            }
        })
        .collect()
}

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

/// Hands this launch to the process that already runs, and waits until the
/// message has left (`g_application_run` does the same before it returns in a
/// second instance).
pub(crate) fn hand_over(app: &impl IsA<gio::Application>, targets: &[OpenTarget]) {
    let app = app.upcast_ref::<gio::Application>();
    if targets.is_empty() {
        app.activate();
    } else {
        app.activate_action(HAND_OVER_ACTION, Some(&targets_to_variant(targets)));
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
