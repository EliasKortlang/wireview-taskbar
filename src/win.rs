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

/// A taskbar: the main one, or one Windows shows on another display.
pub struct Taskbar {
    pub hwnd: HWND,
    /// Its display's number, as in Settings > Display (0 if unknown).
    pub display: u8,
    pub main: bool,
}

/// Every taskbar, the main one first.
pub fn taskbars() -> Vec<Taskbar> {
    let mut bars = Vec::new();
    let main = find("Shell_TrayWnd");
    if !main.is_invalid() {
        bars.push(Taskbar { hwnd: main, display: display_of(main), main: true });
    }
    let class = wide("Shell_SecondaryTrayWnd");
    let mut h = HWND::default();
    loop {
        h = unsafe { FindWindowExW(None, h, PCWSTR(class.as_ptr()), PCWSTR::null()) }.unwrap_or_default();
        if h.is_invalid() || bars.len() > 16 {
            break;
        }
        bars.push(Taskbar { hwnd: h, display: display_of(h), main: false });
    }
    bars
}

/// Each display's monitor name as Windows Settings shows it ("DELL U2723QE"), by display number.
/// Built-in screens often have no name.
pub fn display_names() -> Vec<(u8, String)> {
    use windows::Win32::Devices::Display::*;
    let mut names = Vec::new();
    unsafe {
        let (mut path_count, mut mode_count) = (0u32, 0u32);
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count) != ERROR_SUCCESS {
            return names;
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
        if QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut path_count, paths.as_mut_ptr(), &mut mode_count, modes.as_mut_ptr(), None) != ERROR_SUCCESS {
            return names;
        }
        let text = |w: &[u16]| String::from_utf16_lossy(&w[..w.iter().position(|&c| c == 0).unwrap_or(w.len())]);
        for path in &paths[..path_count as usize] {
            let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
            source.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
            source.header.size = std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
            source.header.adapterId = path.sourceInfo.adapterId;
            source.header.id = path.sourceInfo.id;
            let mut target = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
            target.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
            target.header.size = std::mem::size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
            target.header.adapterId = path.targetInfo.adapterId;
            target.header.id = path.targetInfo.id;
            if DisplayConfigGetDeviceInfo(&mut source.header) != 0 || DisplayConfigGetDeviceInfo(&mut target.header) != 0 {
                continue;
            }
            let name = text(&target.monitorFriendlyDeviceName);
            if let (Some(n), false) = (crate::model::display_number(&text(&source.viewGdiDeviceName)), name.trim().is_empty()) {
                names.push((n, name.trim().to_string()));
            }
        }
    }
    names
}

/// The number of the display a window is on.
fn display_of(hwnd: HWND) -> u8 {
    let mut info = MONITORINFOEXW { monitorInfo: MONITORINFO { cbSize: std::mem::size_of::<MONITORINFOEXW>() as u32, ..Default::default() }, ..Default::default() };
    if !unsafe { GetMonitorInfoW(monitor_of(hwnd), &mut info as *mut _ as *mut MONITORINFO) }.as_bool() {
        return 0;
    }
    let n = info.szDevice.iter().position(|&c| c == 0).unwrap_or(info.szDevice.len());
    crate::model::display_number(&String::from_utf16_lossy(&info.szDevice[..n])).unwrap_or(0)
}

/// Where the clock and tray icons start on a taskbar, asked of Windows' UI Automation: the taskbars on
/// other displays draw their clock without a window of its own. None if it has none.
pub fn tray_left(taskbar: HWND) -> Option<i32> {
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Accessibility::*;
    unsafe {
        let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
        let root = uia.ElementFromHandle(taskbar).ok()?;
        // One round trip to Explorer: every element with its class and position.
        let cache = uia.CreateCacheRequest().ok()?;
        cache.AddProperty(UIA_ClassNamePropertyId).ok()?;
        cache.AddProperty(UIA_BoundingRectanglePropertyId).ok()?;
        let all = root.FindAllBuildCache(TreeScope_Descendants, &uia.CreateTrueCondition().ok()?, &cache).ok()?;
        let mut left: Option<i32> = None;
        for i in 0..all.Length().ok()? {
            let Ok(e) = all.GetElement(i) else { continue };
            if e.CachedClassName().is_ok_and(|c| c.to_string().starts_with("SystemTray.")) {
                if let Ok(r) = e.CachedBoundingRectangle() {
                    if r.right > r.left {
                        left = Some(left.map_or(r.left, |l| l.min(r.left)));
                    }
                }
            }
        }
        left
    }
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
