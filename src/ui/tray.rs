//! The icon in the taskbar's notification area. Windows 11 puts a new icon under "Show hidden icons";
//! a click opens the settings, a right-click the same menu as the widget.

use crate::system::win::wide;
use std::sync::atomic::{AtomicU32, Ordering};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{LoadIconMetric, LIM_SMALL};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// The message the icon sends the widget's window.
pub const WM_TRAY: u32 = WM_APP + 3;
const ID: u32 = 1;
const NIN_SELECT: u32 = WM_USER;
const NIN_KEYSELECT: u32 = WM_USER + 1;
const WM_CONTEXTMENU: u32 = 0x007B;

#[derive(Debug, PartialEq, Eq)]
pub enum Click {
    Settings,
    Menu,
}

/// What a WM_TRAY message asks for.
pub fn click(lparam: isize) -> Option<Click> {
    match (lparam & 0xFFFF) as u32 {
        NIN_SELECT | NIN_KEYSELECT => Some(Click::Settings),
        WM_CONTEXTMENU => Some(Click::Menu),
        _ => None,
    }
}

/// The message Explorer sends when the taskbar comes back (after Explorer restarts): the icon is gone then.
pub fn taskbar_created() -> u32 {
    static MSG: AtomicU32 = AtomicU32::new(0);
    match MSG.load(Ordering::Relaxed) {
        0 => {
            let m = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
            MSG.store(m, Ordering::Relaxed);
            m
        }
        m => m,
    }
}

fn data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: ID, ..Default::default() }
}

/// Adds the icon; adding it again (after Explorer restarts) is fine.
pub fn add(hwnd: HWND) {
    unsafe {
        let instance = GetModuleHandleW(None).unwrap_or_default();
        let icon = LoadIconMetric(instance, PCWSTR(1 as _), LIM_SMALL).or_else(|_| LoadIconW(None, IDI_APPLICATION)).unwrap_or_default();
        let mut nid = data(hwnd);
        nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
        nid.uCallbackMessage = WM_TRAY;
        nid.hIcon = icon;
        let tip = wide("WireView Taskbar");
        nid.szTip[..tip.len()].copy_from_slice(&tip);
        nid.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
        if Shell_NotifyIconW(NIM_ADD, &nid).as_bool() {
            let _ = Shell_NotifyIconW(NIM_SETVERSION, &nid);
        }
    }
}

pub fn remove(hwnd: HWND) {
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &data(hwnd));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_opens_the_settings_and_a_right_click_the_menu() {
        // With NOTIFYICON_VERSION_4 the event is in the low word of lParam, the icon id in the high word.
        assert_eq!(click(0x0001_0400), Some(Click::Settings)); // NIN_SELECT
        assert_eq!(click(0x0001_0401), Some(Click::Settings)); // NIN_KEYSELECT (Enter or space)
        assert_eq!(click(0x0001_007B), Some(Click::Menu)); // WM_CONTEXTMENU
        assert_eq!(click(0x0001_0200), None); // WM_MOUSEMOVE
    }
}
