//! Files and URLs the OS asks the app to open, and the Dock's reopen.
//!
//! LaunchServices hands them to the app delegate (`application:openURLs:` and
//! `applicationShouldHandleReopen:hasVisibleWindows:`), which passes them on to
//! the `Ui`'s [`OpenRequests`](naui_core::OpenRequests) through here.

use naui_core::OpenTarget;
use objc2_foundation::{NSArray, NSURL};

use crate::Ui;

/// Reads the URLs LaunchServices handed over. File URLs become paths (a file
/// reference URL, `file:///.file/id=…`, is turned into its path first), and the
/// others stay URLs.
pub(crate) fn targets_from_urls(urls: &NSArray<NSURL>) -> Vec<OpenTarget> {
    urls.iter()
        .filter_map(|url| {
            if url.isFileURL() {
                let path = url.filePathURL().and_then(|url| url.path())?;
                return Some(OpenTarget::File(path.to_string().into()));
            }
            url.absoluteString()
                .map(|text| OpenTarget::Url(text.to_string()))
        })
        .collect()
}

/// `application:openURLs:`. Files given at launch come here before
/// `applicationDidFinishLaunching:`, so they wait for `Ui::on_open`.
pub(crate) fn open_urls(ui: &Ui, urls: &NSArray<NSURL>) {
    ui.0.open_requests.open(targets_from_urls(urls));
}

/// `applicationShouldHandleReopen:hasVisibleWindows:`: a click on the Dock icon,
/// or the app opened again from the Finder or `open` while it runs.
pub(crate) fn reopen(ui: &Ui) {
    ui.0.open_requests.reopen();
}
