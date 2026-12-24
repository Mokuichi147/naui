//! The icon of the app's windows (`WM_SETICON`), which the taskbar and Alt+Tab
//! show. The title bar has none: naui extends the content into it and places only the
//! title there.
//!
//! `AppWindow.SetIcon` takes the path of an `.ico` file, and naui has the PNG in
//! memory, so the `HICON`s are made here and sent to the window as Win32 apps do.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use naui_core::AppIcon;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Imaging::GUID_WICPixelFormat32bppRGBA;
use windows::Win32::UI::HiDpi::GetSystemMetricsForDpi;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconFromResourceEx, SendMessageW, HICON, ICON_BIG, ICON_SMALL, LR_DEFAULTCOLOR,
    SM_CXICON, SM_CXSMICON, WM_SETICON,
};

/// `Settings::icon`. The windows are made later, on XAML's thread.
static ICON: Mutex<Option<AppIcon>> = Mutex::new(None);

thread_local! {
    /// The decoded PNG (straight RGBA). `None` when it could not be read.
    static PIXELS: Option<Vec<u8>> = current().and_then(|icon| {
        crate::canvas::decode_file(icon.png(), &GUID_WICPixelFormat32bppRGBA)
            .map(|(_, _, pixels)| pixels)
            .map_err(|error| eprintln!("naui-windows: could not read the app icon: {error}"))
            .ok()
    });
    /// The icon in each size made so far. A window does not own the icons it is
    /// sent, and all of them share these, so they are kept until the process ends.
    static ICONS: RefCell<HashMap<i32, HICON>> = RefCell::new(HashMap::new());
}

/// Remembers the app's icon for the windows made later.
pub(crate) fn set(icon: Option<AppIcon>) {
    *ICON.lock().unwrap_or_else(PoisonError::into_inner) = icon;
}

fn current() -> Option<AppIcon> {
    ICON.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// Gives `window` the app's icon, in the sizes Windows uses at `dpi`. Does nothing
/// without one, which leaves the window as WinUI made it.
pub(crate) fn apply(window: HWND, dpi: u32) {
    let Some(icon) = current() else {
        return;
    };
    for (kind, metric) in [(ICON_SMALL, SM_CXSMICON), (ICON_BIG, SM_CXICON)] {
        // SAFETY: 決まった番号の大きさを尋ねるだけ。
        let size = unsafe { GetSystemMetricsForDpi(metric, dpi) };
        if let Some(handle) = handle(&icon, size) {
            // SAFETY: 生きている窓へ、プロセスの終わりまで残す HICON を渡す。
            unsafe {
                SendMessageW(
                    window,
                    WM_SETICON,
                    Some(WPARAM(kind as usize)),
                    Some(LPARAM(handle.0 as isize)),
                )
            };
        }
    }
}

/// The icon at `size` × `size` pixels, made on first use.
fn handle(icon: &AppIcon, size: i32) -> Option<HICON> {
    if let Some(handle) = ICONS.with(|icons| icons.borrow().get(&size).copied()) {
        return Some(handle);
    }
    let side = u32::try_from(size).ok()?;
    let made = PIXELS.with(|pixels| {
        let rgba = naui_core::scale_icon(pixels.as_ref()?, icon.size(), side).ok()?;
        let png = naui_core::media::encode_png(side, side, &rgba).ok()?;
        // 0x00030000 はアイコンの資源の形式の版で、これ以外は無い。PNG はそのまま読める。
        // SAFETY: 呼び出しの間だけ手元の PNG を読ませる。
        unsafe { CreateIconFromResourceEx(&png, true, 0x0003_0000, size, size, LR_DEFAULTCOLOR) }
            .map_err(|error| eprintln!("naui-windows: could not make the app icon: {error}"))
            .ok()
    })?;
    ICONS.with(|icons| icons.borrow_mut().insert(size, made));
    Some(made)
}
