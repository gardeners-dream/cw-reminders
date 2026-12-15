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

/// The invisible border Windows keeps around a resizable window for grabbing its
/// edges: (left, top, right, bottom) in pixels. The window's rectangle includes it;
/// what the user sees does not. Zero on other systems.
#[cfg(windows)]
fn frame_insets(hwnd: windows_sys::Win32::Foundation::HWND) -> (i32, i32, i32, i32) {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
    use windows_sys::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowRect, IsIconic, IsWindowVisible, SM_CXPADDEDBORDER, SM_CXSIZEFRAME};
    unsafe {
        // Ask the compositor what is actually drawn, when it can tell us...
        if IsWindowVisible(hwnd) != 0 && IsIconic(hwnd) == 0 {
            let (mut seen, mut whole) = (std::mem::zeroed::<RECT>(), std::mem::zeroed::<RECT>());
            let ok = DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS as u32, &mut seen as *mut _ as *mut _, std::mem::size_of::<RECT>() as u32) == 0
                && GetWindowRect(hwnd, &mut whole) != 0;
            let i = (seen.left - whole.left, seen.top - whole.top, whole.right - seen.right, whole.bottom - seen.bottom);
            if ok && [i.0, i.1, i.2, i.3].iter().all(|v| (0..=64).contains(v)) {
                return i;
            }
        }
        // ...otherwise (the window isn't on screen yet) work it out the way Windows does.
        let dpi = GetDpiForWindow(hwnd).max(96);
        let b = GetSystemMetricsForDpi(SM_CXSIZEFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
        (b, 0, b, b)
    }
}

/// Where the window is, as the user sees it.
pub fn bounds(w: &WebviewWindow) -> Option<Rect> {
    let (p, s) = (w.outer_position().ok()?, w.outer_size().ok()?);
    let r = Rect { x: p.x, y: p.y, w: s.width as i32, h: s.height as i32 };
    #[cfg(windows)]
    if let Ok(h) = w.hwnd() {
        let (l, t, rt, b) = frame_insets(h.0 as _);
        return Some(Rect { x: r.x + l, y: r.y + t, w: r.w - l - rt, h: r.h - t - b });
    }
    Some(r)
}

/// Put the visible window exactly at `r`, moving and resizing in one step so an
/// animation frame never shows a half-applied change.
pub fn set_bounds(w: &WebviewWindow, r: Rect) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{SetWindowPos, SWP_NOACTIVATE, SWP_NOZORDER};
        if let Ok(h) = w.hwnd() {
            let (l, t, rt, b) = frame_insets(h.0 as _);
            if unsafe { SetWindowPos(h.0 as _, std::ptr::null_mut(), r.x - l, r.y - t, r.w + l + rt, r.h + t + b, SWP_NOZORDER | SWP_NOACTIVATE) } != 0 {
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

/// Waits for something to appear in a folder without polling it (Windows asks
/// the file system to say when; elsewhere this is a one-second sleep).
pub struct FolderWatch {
    #[cfg(windows)]
    handle: windows_sys::Win32::Foundation::HANDLE,
}

impl FolderWatch {
    pub fn new(dir: &Path) -> FolderWatch {
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStrExt;
            use windows_sys::Win32::Storage::FileSystem::{FindFirstChangeNotificationW, FILE_NOTIFY_CHANGE_FILE_NAME};
            let wide: Vec<u16> = dir.as_os_str().encode_wide().chain(Some(0)).collect();
            FolderWatch { handle: unsafe { FindFirstChangeNotificationW(wide.as_ptr(), 0, FILE_NOTIFY_CHANGE_FILE_NAME) } }
        }
        #[cfg(not(windows))]
        {
            let _ = dir;
            FolderWatch {}
        }
    }

    /// Returns when a file was added, renamed or removed (true), or after `timeout` (false).
    /// If watching isn't possible it behaves like the one-second sleep and says true.
    pub fn wait(&self, timeout: std::time::Duration) -> bool {
        #[cfg(windows)]
        {
            use windows_sys::Win32::Foundation::{INVALID_HANDLE_VALUE, WAIT_OBJECT_0};
            use windows_sys::Win32::Storage::FileSystem::FindNextChangeNotification;
            use windows_sys::Win32::System::Threading::WaitForSingleObject;
            if self.handle != INVALID_HANDLE_VALUE && !self.handle.is_null() {
                let changed = unsafe { WaitForSingleObject(self.handle, timeout.as_millis().min(60_000) as u32) } == WAIT_OBJECT_0;
                if changed && unsafe { FindNextChangeNotification(self.handle) } != 0 {
                    return true;
                }
                if !changed {
                    return false;
                }
            }
        }
        std::thread::sleep(timeout.min(std::time::Duration::from_secs(1)));
        true
    }
}
