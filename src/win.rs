//! Small Windows helpers.

use crate::model::Rect;
use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Registry::HKEY_CURRENT_USER;
use windows::Win32::UI::WindowsAndMessaging::*;

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn find(class: &str) -> HWND {
    let c = wide(class);
    unsafe { FindWindowW(PCWSTR(c.as_ptr()), PCWSTR::null()).unwrap_or_default() }
}

pub fn find_child(parent: HWND, class: &str) -> HWND {
    let c = wide(class);
    unsafe { FindWindowExW(parent, None, PCWSTR(c.as_ptr()), PCWSTR::null()).unwrap_or_default() }
}

pub fn rect_of(hwnd: HWND) -> Option<Rect> {
    if hwnd.is_invalid() {
        return None;
    }
    let mut r = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut r).ok()? };
    Some(Rect { left: r.left, top: r.top, right: r.right, bottom: r.bottom })
}

pub fn monitor_of(hwnd: HWND) -> HMONITOR {
    unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) }
}

pub fn monitor_rect(monitor: HMONITOR, work_area: bool) -> Option<Rect> {
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe { GetMonitorInfoW(monitor, &mut info).ok().ok()? };
    let r = if work_area { info.rcWork } else { info.rcMonitor };
    Some(Rect { left: r.left, top: r.top, right: r.right, bottom: r.bottom })
}

pub fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// True when `other` is above `window` in the z-order.
pub fn is_above(other: HWND, window: HWND) -> bool {
    if other.is_invalid() {
        return false;
    }
    let mut h = unsafe { GetWindow(window, GW_HWNDPREV) }.unwrap_or_default();
    while !h.is_invalid() {
        if h == other {
            return true;
        }
        h = unsafe { GetWindow(h, GW_HWNDPREV) }.unwrap_or_default();
    }
    false
}

/// The taskbar's light/dark setting (it follows "Windows mode", not "app mode").
pub fn system_dark() -> bool {
    let mut value = 1u32;
    let mut size = 4u32;
    let path = wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let name = wide("SystemUsesLightTheme");
    let ok = unsafe {
        windows::Win32::System::Registry::RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(path.as_ptr()),
            PCWSTR(name.as_ptr()),
            windows::Win32::System::Registry::RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut _),
            Some(&mut size),
        )
    };
    ok.is_ok() && value == 0
}

/// Light or dark mode and the accent color, in the shades Windows itself uses for them: a lighter
/// accent on a dark taskbar, a darker one on a light taskbar.
pub fn theme() -> crate::model::Theme {
    theme_with(system_dark())
}

/// The accent shades for light or dark, whatever Windows itself is set to.
pub fn theme_with(dark: bool) -> crate::model::Theme {
    use crate::model::{Rgb, Theme};
    let mut palette = [0u8; 32];
    let mut size = palette.len() as u32;
    let path = wide(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent");
    let name = wide("AccentPalette");
    let ok = unsafe {
        windows::Win32::System::Registry::RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(path.as_ptr()),
            PCWSTR(name.as_ptr()),
            windows::Win32::System::Registry::RRF_RT_REG_BINARY,
            None,
            Some(palette.as_mut_ptr() as *mut _),
            Some(&mut size),
        )
    }
    .is_ok()
        && size == 32;
    // The palette is eight colors, lightest first; Windows uses the 2nd on dark and the 5th on light.
    let i = if dark { 1 } else { 4 } * 4;
    let accent = if ok {
        Rgb(palette[i], palette[i + 1], palette[i + 2])
    } else if dark {
        Rgb(76, 194, 255)
    } else {
        Rgb(0, 95, 184)
    };
    Theme { dark, accent }
}

/// The user's decimal separator ("," in Dutch).
pub fn decimal_separator() -> String {
    let mut buf = [0u16; 8];
    let n = unsafe {
        windows::Win32::Globalization::GetLocaleInfoEx(PCWSTR::null(), windows::Win32::Globalization::LOCALE_SDECIMAL, Some(&mut buf))
    };
    if n > 1 { String::from_utf16_lossy(&buf[..(n - 1) as usize]) } else { ".".into() }
}

/// Windows' own full-screen verdict (SHQueryUserNotificationState), if it gives one.
pub fn notification_state() -> Option<i32> {
    unsafe { windows::Win32::UI::Shell::SHQueryUserNotificationState().ok().map(|q| q.0) }
}
