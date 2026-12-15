//! The few things that need the operating system directly.

use crate::layout::Rect;
use std::path::Path;
use tauri::WebviewWindow;

/// Whether the mouse buttons are up right now. `None` where we can't tell.
pub fn mouse_buttons_up() -> Option<bool> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
        // The high bit is set while a button is held.
        Some(unsafe { GetAsyncKeyState(VK_LBUTTON as i32) >= 0 && GetAsyncKeyState(VK_RBUTTON as i32) >= 0 })
    }
    #[cfg(not(windows))]
    None
}

pub fn bounds(w: &WebviewWindow) -> Option<Rect> {
    let (p, s) = (w.outer_position().ok()?, w.outer_size().ok()?);
    Some(Rect { x: p.x, y: p.y, w: s.width as i32, h: s.height as i32 })
}

/// Move and resize in one step, so an animation frame never shows a half-applied change.
pub fn set_bounds(w: &WebviewWindow, r: Rect) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{SetWindowPos, SWP_NOACTIVATE, SWP_NOZORDER};
        if let Ok(h) = w.hwnd() {
            if unsafe { SetWindowPos(h.0 as _, std::ptr::null_mut(), r.x, r.y, r.w, r.h, SWP_NOZORDER | SWP_NOACTIVATE) } != 0 {
                return;
            }
        }
    }
    let _ = w.set_size(tauri::PhysicalSize::new(r.w.max(1) as u32, r.h.max(1) as u32));
    let _ = w.set_position(tauri::PhysicalPosition::new(r.x, r.y));
}

/// Show without taking the keyboard away from what the user is typing in.
pub fn show_inactive(w: &WebviewWindow) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_SHOWNOACTIVATE};
        if let Ok(h) = w.hwnd() {
            unsafe { ShowWindow(h.0 as _, SW_SHOWNOACTIVATE) };
            return;
        }
    }
    let _ = w.show();
}

fn spawn(program: &str, args: &[&std::ffi::OsStr]) {
    let _ = std::process::Command::new(program).args(args).spawn();
}

pub fn open_folder(dir: &Path) {
    let program = if cfg!(windows) { "explorer.exe" } else if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    spawn(program, &[dir.as_os_str()]);
}

/// Open a web page in the default browser. Only ever called with fixed addresses.
pub fn open_url(url: &str) {
    if cfg!(windows) {
        spawn("rundll32.exe", &["url.dll,FileProtocolHandler".as_ref(), url.as_ref()]);
    } else {
        spawn(if cfg!(target_os = "macos") { "open" } else { "xdg-open" }, &[url.as_ref()]);
    }
}

pub fn copy_text(text: &str) -> bool {
    arboard::Clipboard::new().and_then(|mut c| c.set_text(text)).is_ok()
}
