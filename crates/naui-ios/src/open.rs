//! Files and URLs the OS asks the app to open.

use naui_core::OpenTarget;
use objc2_foundation::{NSSet, NSURL};
use objc2_ui_kit::UIOpenURLContext;

use crate::Ui;

/// Reads a URL handed over by the system.
fn target_from_url(url: &NSURL) -> Option<OpenTarget> {
    if url.isFileURL() {
        // 他のアプリの場所にあるファイルは、使うと告げるまで読めない。
        // いつまで読むかは分からないので、終わりは告げない。
        unsafe { url.startAccessingSecurityScopedResource() };
        return url
            .path()
            .map(|path| OpenTarget::File(path.to_string().into()));
    }
    url.absoluteString()
        .map(|text| OpenTarget::Url(text.to_string()))
}

/// `scene:openURLContexts:`, and those a scene connected with.
pub(crate) fn open_contexts(ui: &Ui, contexts: &NSSet<UIOpenURLContext>) {
    let targets: Vec<OpenTarget> = contexts
        .iter()
        .filter_map(|context| target_from_url(&context.URL()))
        .collect();
    if !targets.is_empty() {
        ui.0.open_requests.open(targets);
    }
}

/// Hands over URLs as the system would. For tests.
pub(crate) fn open_urls(ui: &Ui, urls: &[&str]) {
    let targets = urls
        .iter()
        .filter_map(|url| NSURL::URLWithString(&objc2_foundation::NSString::from_str(url)))
        .filter_map(|url| target_from_url(&url))
        .collect();
    ui.0.open_requests.open(targets);
}
