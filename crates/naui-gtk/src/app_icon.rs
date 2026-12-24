//! The icon of the app's windows (`gdk_toplevel_set_icon_list`).
//!
//! GTK 4 names a window's icon after an entry of the icon theme only, so an image
//! goes to the `GdkToplevel` directly. X11 passes it on as `_NET_WM_ICON`, and
//! Wayland (from GTK 4.20) through `xdg-toplevel-icon`, where the compositor has it.

use std::cell::RefCell;

use adw::prelude::*;
use gtk::{gdk, glib};
use naui_core::AppIcon;

/// The sizes handed over. GDK's X11 backend stops at the first one too large for
/// the X server, so the small ones come first.
const SIZES: [u32; 7] = [16, 24, 32, 48, 64, 128, 256];

thread_local! {
    /// The icon in each of [`SIZES`]. Empty while the app has none.
    static ICONS: RefCell<Vec<gdk::Texture>> = const { RefCell::new(Vec::new()) };
}

/// Gives `icon` to the app's windows, unless an icon named after the app ID is
/// installed in the icon theme: that one is the package's own, and is used instead.
pub(crate) fn apply(app: &adw::Application, icon: &AppIcon) {
    let installed = app.application_id().filter(|id| {
        gdk::Display::default()
            .is_some_and(|display| gtk::IconTheme::for_display(&display).has_icon(id))
    });
    match installed {
        Some(id) => gtk::Window::set_default_icon_name(&id),
        None => {
            set(Some(icon));
        }
    }
}

/// Keeps `icon` for the windows made from now on, and returns the sizes kept.
pub(crate) fn set(icon: Option<&AppIcon>) -> Vec<i32> {
    let icons = icon.map_or_else(Vec::new, |icon| {
        scaled(icon).unwrap_or_else(|error| {
            eprintln!("naui-gtk: could not read the app icon: {error}");
            Vec::new()
        })
    });
    let sizes = icons.iter().map(|icon| icon.width()).collect();
    ICONS.with(|slot| *slot.borrow_mut() = icons);
    sizes
}

/// Passes the icon to `window` whenever it gets its surface. `GtkWindow` sets the
/// list from the icon theme while it is realized, which clears it when the theme has
/// nothing, so this comes after.
pub(crate) fn install(window: &impl IsA<gtk::Window>) {
    window
        .upcast_ref::<gtk::Window>()
        .connect_realize(|window| {
            ICONS.with(|icons| {
                let icons = icons.borrow();
                if icons.is_empty() {
                    return;
                }
                if let Some(toplevel) = window.surface().and_downcast::<gdk::Toplevel>() {
                    toplevel.set_icon_list(&icons);
                }
            });
        });
}

/// The icon in each of [`SIZES`] up to its own, which is added when it is smaller
/// than the largest.
fn scaled(icon: &AppIcon) -> Result<Vec<gdk::Texture>, Box<dyn std::error::Error>> {
    let texture = gdk::Texture::from_bytes(&glib::Bytes::from(icon.png()))?;
    let mut downloader = gdk::TextureDownloader::new(&texture);
    downloader.set_format(gdk::MemoryFormat::R8g8b8a8);
    let (rgba, stride) = downloader.download_bytes();
    let own = icon.size();
    // 行の端に詰め物があれば落とす。
    let rgba: Vec<u8> = rgba
        .chunks(stride)
        .flat_map(|row| &row[..own as usize * 4])
        .copied()
        .collect();
    let mut sizes: Vec<u32> = SIZES.into_iter().filter(|size| *size <= own).collect();
    if own < SIZES[SIZES.len() - 1] && !sizes.contains(&own) {
        sizes.push(own);
    }
    sizes
        .into_iter()
        .map(|size| {
            let pixels = naui_core::scale_icon(&rgba, own, size)?;
            let side = i32::try_from(size)?;
            Ok(gdk::MemoryTexture::new(
                side,
                side,
                gdk::MemoryFormat::R8g8b8a8,
                &glib::Bytes::from_owned(pixels),
                size as usize * 4,
            )
            .upcast())
        })
        .collect()
}
