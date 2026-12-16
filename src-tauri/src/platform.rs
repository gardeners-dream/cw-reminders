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

/// The tray icon with a small red count in its bottom-right corner (1–9, then 9+). Unchanged for 0.
pub fn with_count(icon: tauri::image::Image<'static>, n: usize) -> tauri::image::Image<'static> {
    if n == 0 {
        return icon;
    }
    let (w, h) = (icon.width() as usize, icon.height() as usize);
    let mut px = icon.rgba().to_vec();
    let scale = (w / 16).max(1);
    let glyphs: Vec<usize> = if n > 9 { vec![9, 10] } else { vec![n] };
    let text_w = glyphs.len() * 3 * scale + (glyphs.len() - 1) * scale;
    let d = (text_w + 3 * scale).max(5 * scale + 4 * scale).min(w); // circle diameter
    let (cx, cy, r) = (w as f32 - d as f32 / 2.0, h as f32 - d as f32 / 2.0, d as f32 / 2.0);
    for y in h - d..h {
        for x in w - d..w {
            let dist = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
            let a = (r - dist + 0.5).clamp(0.0, 1.0);
            if a > 0.0 {
                let i = (y * w + x) * 4;
                for (k, c) in [0xe5u8, 0x48, 0x4d].iter().enumerate() {
                    px[i + k] = (*c as f32 * a + px[i + k] as f32 * (1.0 - a)) as u8;
                }
                px[i + 3] = px[i + 3].max((a * 255.0) as u8);
            }
        }
    }
    let (x0, y0) = (w - d + (d - text_w) / 2, h - d + (d - 5 * scale) / 2);
    for (k, g) in glyphs.iter().enumerate() {
        let gx = x0 + k * 4 * scale;
        for (row, bits) in DIGITS[*g].iter().enumerate() {
            for col in 0..3 {
                if bits >> (2 - col) & 1 == 1 {
                    for dy in 0..scale {
                        for dx in 0..scale {
                            let i = ((y0 + row * scale + dy) * w + gx + col * scale + dx) * 4;
                            px[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
                        }
                    }
                }
            }
        }
    }
    tauri::image::Image::new_owned(px, w as u32, h as u32)
}

/// 3×5 digits 0–9 and "+", one row per line, three bits per row (left to right).
const DIGITS: [[u8; 5]; 11] = [
    [7, 5, 5, 5, 7], [2, 6, 2, 2, 7], [7, 1, 7, 4, 7], [7, 1, 7, 1, 7], [5, 5, 7, 1, 1],
    [7, 4, 7, 1, 7], [7, 4, 7, 5, 7], [7, 1, 1, 2, 2], [7, 5, 7, 5, 7], [7, 5, 7, 1, 7],
    [0, 2, 7, 2, 0],
];

/// A red badge with a number in it (1–9, then 9+), for the taskbar button. `None` for 0.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn badge(n: usize) -> Option<tauri::image::Image<'static>> {
    if n == 0 {
        return None;
    }
    const FONT: [[u8; 5]; 11] = DIGITS;
    const S: usize = 32;
    let glyphs: Vec<usize> = if n > 9 { vec![9, 10] } else { vec![n] };
    let scale = if glyphs.len() == 1 { 4 } else { 3 };
    let gap = scale;
    let text_w = glyphs.len() * 3 * scale + (glyphs.len() - 1) * gap;
    let (x0, y0) = ((S - text_w) / 2, (S - 5 * scale) / 2);
    let mut px = vec![0u8; S * S * 4];
    let c = (S as f32 - 1.0) / 2.0;
    for y in 0..S {
        for x in 0..S {
            let d = ((x as f32 - c).powi(2) + (y as f32 - c).powi(2)).sqrt();
            let a = (c + 0.5 - d).clamp(0.0, 1.0); // soft edge
            let i = (y * S + x) * 4;
            px[i..i + 4].copy_from_slice(&[0xe5, 0x48, 0x4d, (a * 255.0) as u8]);
        }
    }
    for (k, g) in glyphs.iter().enumerate() {
        let gx = x0 + k * (3 * scale + gap);
        for (row, bits) in FONT[*g].iter().enumerate() {
            for col in 0..3 {
                if bits >> (2 - col) & 1 == 1 {
                    for dy in 0..scale {
                        for dx in 0..scale {
                            let i = ((y0 + row * scale + dy) * S + gx + col * scale + dx) * 4;
                            px[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
                        }
                    }
                }
            }
        }
    }
    Some(tauri::image::Image::new_owned(px, S as u32, S as u32))
}

#[cfg(test)]
mod tests {
    #[test]
    fn tray_count() {
        for size in [16u32, 24, 32, 48] {
            let icon = tauri::image::Image::new_owned(vec![0u8; (size * size * 4) as usize], size, size);
            let same = super::with_count(icon.clone(), 0);
            assert_eq!(same.rgba(), icon.rgba());
            for n in [1, 7, 12] {
                let c = super::with_count(icon.clone(), n);
                let px = c.rgba();
                let k = size * 3 / 4; let corner = (k * size + k) as usize * 4; // inside the red circle
                assert!(px[corner + 3] > 200, "badge drawn at {size}px for {n}");
                assert_eq!(px[3], 0, "top-left untouched at {size}px");
                assert!(px.chunks(4).any(|p| p == [255, 255, 255, 255]), "digits at {size}px for {n}");
            }
        }
    }

    #[test]
    fn badge() {
        assert!(super::badge(0).is_none());
        for n in [1, 7, 12, 300] {
            let b = super::badge(n).unwrap();
            assert_eq!((b.width(), b.height(), b.rgba().len()), (32, 32, 32 * 32 * 4));
            let white = b.rgba().chunks(4).filter(|p| p == &[255, 255, 255, 255]).count();
            assert!(white > 40, "{n}: {white}");
            if let Ok(dir) = std::env::var("BADGE_DIR") {
                // P7 PAM, viewable with most image tools
                let mut f = format!("P7\nWIDTH 32\nHEIGHT 32\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n").into_bytes();
                f.extend_from_slice(b.rgba());
                std::fs::write(format!("{dir}/badge-{n}.pam"), f).unwrap();
            }
        }
    }
}
