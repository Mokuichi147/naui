//! Following whether a window is active (`Window::on_active_change`).
//!
//! `WM_ACTIVATE` tells a window that it was activated or deactivated, by another app
//! as well as by another window of this one. It is what `Window.Activated` is raised
//! from; naui's windows are subclassed for it because the projection does not include
//! that event. A `ContentDialog` is drawn within the window, and WinUI does not activate
//! the window it draws a menu or a drop-down in, so neither deactivates it; a file
//! dialog does.
//!
//! Reading the state and calling the app's closure are deferred through the
//! dispatcher, so neither runs inside the window procedure (a panic there would
//! abort, and the window could not be closed).

use std::cell::RefCell;

use naui_core::Sender;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{IsIconic, WM_ACTIVATE, WM_NCDESTROY};

/// Distinguishes this subclass from the others on the same window.
const SUBCLASS_ID: usize = 0x6163_7476; // "actv"

thread_local! {
    /// For each window, what has it report its activity once the UI thread is free.
    static REPORTS: RefCell<Vec<(isize, Sender<()>)>> = const { RefCell::new(Vec::new()) };
}

/// Sends to `report` each time `hwnd` is activated or deactivated.
pub(crate) fn watch_window(hwnd: HWND, report: Sender<()>) {
    REPORTS.with(|reports| reports.borrow_mut().push((hwnd.0 as isize, report)));
    // SAFETY: HWND は作ったばかりのウィンドウのもので、UI スレッドから呼んでいる。
    let _ = unsafe { SetWindowSubclass(hwnd, Some(subclass), SUBCLASS_ID, 0) };
}

/// Whether `hwnd` is the active window. A minimized window is not, even while it
/// still has the activation.
pub(crate) fn is_active(hwnd: HWND) -> bool {
    // SAFETY: 引数の無い問い合わせと、HWND を読むだけの問い合わせ。
    unsafe { GetActiveWindow() == hwnd && !IsIconic(hwnd).as_bool() }
}

unsafe extern "system" fn subclass(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    subclass_id: usize,
    _ref_data: usize,
) -> LRESULT {
    let id = hwnd.0 as isize;
    if message == WM_ACTIVATE {
        REPORTS.with(|reports| {
            for (_, report) in reports.borrow().iter().filter(|(of, _)| *of == id) {
                let _ = report.send(());
            }
        });
    }
    if message == WM_NCDESTROY {
        let result = DefSubclassProc(hwnd, message, wparam, lparam);
        let _ = RemoveWindowSubclass(hwnd, Some(subclass), subclass_id);
        // 送信側を捨てるのは、表を借りていない所で。
        let gone = REPORTS.with(|reports| {
            let mut reports = reports.borrow_mut();
            let index = reports.iter().position(|(of, _)| *of == id)?;
            Some(reports.swap_remove(index))
        });
        drop(gone);
        return result;
    }
    DefSubclassProc(hwnd, message, wparam, lparam)
}
