//! The app's icon while it runs (`NSApplication.applicationIconImage`).

use std::cell::RefCell;

use naui_core::AppIcon;
use objc2::rc::Retained;
use objc2::{AllocAnyThread, MainThreadMarker};
use objc2_app_kit::{NSApplication, NSImage};
use objc2_foundation::{ns_string, NSBundle, NSData};

thread_local! {
    /// The image given to the app by [`apply`].
    static CURRENT: RefCell<Option<Retained<NSImage>>> = const { RefCell::new(None) };
}

/// The app's icon, when it came from `Settings::icon`. An `NSAlert` has to be given
/// it: on macOS 27 an app without a bundle otherwise shows a folder there, whatever
/// `applicationIconImage` is.
pub(crate) fn current() -> Option<Retained<NSImage>> {
    CURRENT.with(|image| image.borrow().clone())
}

/// Whether the app's bundle declares an icon in its `Info.plist`: an `.icns` file
/// (`CFBundleIconFile`) or one in the asset catalog (`CFBundleIconName`).
///
/// The Dock then already shows it, in the shape and appearance macOS gives a
/// bundle's icon, so `Settings::icon` leaves it alone.
pub(crate) fn bundle_has_icon() -> bool {
    let bundle = NSBundle::mainBundle();
    [
        ns_string!("CFBundleIconFile"),
        ns_string!("CFBundleIconName"),
    ]
    .into_iter()
    .any(|key| bundle.objectForInfoDictionaryKey(key).is_some())
}

/// Shows `icon` in the Dock and naui's dialogs until the app ends. `None` goes back
/// to the app's own.
pub(crate) fn apply(mtm: MainThreadMarker, icon: Option<&AppIcon>) {
    let image = icon.and_then(|icon| {
        let image = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(icon.png()));
        if image.is_none() {
            eprintln!("naui-macos: could not read the app icon");
        }
        image
    });
    // SAFETY: メインスレッドから、作ったばかりの画像か nil (元へ戻す) を渡すだけ。
    unsafe { NSApplication::sharedApplication(mtm).setApplicationIconImage(image.as_deref()) };
    CURRENT.with(|slot| *slot.borrow_mut() = image);
}
