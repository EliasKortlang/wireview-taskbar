//! Being an installed app: the Start menu shortcut, the entry in Settings > Apps, and removing it all.
//! The setup program copies this exe into place and starts it with `--installed`; Settings > Apps
//! starts it with `--uninstall`. Everything is per user: no administrator rights.

use crate::settings::{set_autostart, Settings};
use std::path::PathBuf;
use windows::core::{w, Interface, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\WireViewTaskbar";
pub const NAME: &str = "WireView Taskbar";

/// %LOCALAPPDATA%\Programs\WireView Taskbar: where per-user apps go.
pub fn install_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("Programs").join(NAME))
}

/// Whether this process is the installed copy (and not one run from a download or build folder).
pub fn is_installed_copy() -> bool {
    match (std::env::current_exe(), install_dir()) {
        (Ok(exe), Some(dir)) => exe.parent().is_some_and(|p| p.eq(dir.as_path())),
        _ => false,
    }
}

fn shortcut_path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join(r"Microsoft\Windows\Start Menu\Programs").join(format!("{NAME}.lnk")))
}

/// After setup copied the exe: shortcut, Apps entry and autostart.
pub fn register(autostart: bool) {
    let Ok(exe) = std::env::current_exe() else { return };
    let _ = create_shortcut(&exe);
    let size_kb = std::fs::metadata(&exe).map(|m| (m.len() / 1024) as u32).unwrap_or(0);
    let exe_s = exe.display().to_string();
    let dir = exe.parent().map(|d| d.display().to_string()).unwrap_or_default();
    let uninstall = format!("\"{exe_s}\" --uninstall");
    set_string(UNINSTALL_KEY, "DisplayName", NAME);
    set_string(UNINSTALL_KEY, "DisplayVersion", env!("CARGO_PKG_VERSION"));
    set_string(UNINSTALL_KEY, "DisplayIcon", &exe_s);
    set_string(UNINSTALL_KEY, "InstallLocation", &dir);
    set_string(UNINSTALL_KEY, "UninstallString", &uninstall);
    set_string(UNINSTALL_KEY, "QuietUninstallString", &uninstall);
    set_dword(UNINSTALL_KEY, "NoModify", 1);
    set_dword(UNINSTALL_KEY, "NoRepair", 1);
    set_dword(UNINSTALL_KEY, "EstimatedSize", size_kb);
    set_autostart(autostart);
}

/// Settings > Apps > Uninstall: close the widget, remove everything it added, then the exe itself.
pub fn uninstall() {
    close_running_widget();
    set_autostart(false);
    if let Some(p) = shortcut_path() {
        let _ = std::fs::remove_file(p);
    }
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(UNINSTALL_KEY));
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(crate::wireview_app::KEY));
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(format!(r"Software\Classes\AppUserModelId\{}", crate::alarm::APP_ID)));
    }
    // Windows (search, antivirus) can hold the folder for a moment: delete the file, then the folder, retrying.
    if let Some(file) = Settings::path() {
        for _ in 0..10 {
            let _ = std::fs::remove_file(&file);
            match file.parent().map(std::fs::remove_dir) {
                Some(Ok(())) | None => break,
                Some(Err(_)) if !file.parent().is_some_and(|d| d.exists()) => break,
                Some(Err(_)) => std::thread::sleep(std::time::Duration::from_millis(200)),
            }
        }
    }
    // A running exe can't delete itself: a hidden command does it a moment after we exit. Only ever the
    // installed copy, and its folder only if it is then empty.
    let (Ok(exe), Some(dir)) = (std::env::current_exe(), install_dir()) else { return };
    if exe.parent() != Some(dir.as_path()) {
        return;
    }
    let _ = std::fs::remove_file(dir.join(crate::alarm::ICON_FILE));
    let command = format!(
        "cmd.exe /d /c ping -n 3 127.0.0.1 >nul & del /f /q \"{}\" & rd \"{}\"",
        exe.display(),
        dir.display()
    );
    let mut wide: Vec<u16> = command.encode_utf16().chain(std::iter::once(0)).collect();
    let startup = STARTUPINFOW { cb: std::mem::size_of::<STARTUPINFOW>() as u32, ..Default::default() };
    let mut info = PROCESS_INFORMATION::default();
    unsafe {
        if CreateProcessW(None, windows::core::PWSTR(wide.as_mut_ptr()), None, None, false, CREATE_NO_WINDOW, None, None, &startup, &mut info).is_ok() {
            let _ = CloseHandle(info.hProcess);
            let _ = CloseHandle(info.hThread);
        }
    }
}

/// Asks a running widget to close and waits until it has.
pub fn close_running_widget() {
    unsafe {
        let Ok(hwnd) = FindWindowW(w!("WireViewTaskbar"), PCWSTR::null()) else { return };
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == GetCurrentProcessId() {
            return;
        }
        let process = OpenProcess(PROCESS_SYNCHRONIZE, false, pid);
        let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
        if let Ok(p) = process {
            WaitForSingleObject(p, 5000);
            let _ = CloseHandle(p);
        }
    }
}

fn create_shortcut(exe: &std::path::Path) -> windows::core::Result<()> {
    let Some(path) = shortcut_path() else { return Ok(()) };
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(exe.as_os_str()))?;
        link.SetIconLocation(&HSTRING::from(exe.as_os_str()), 0)?;
        link.SetDescription(w!("Shows the per-wire current of a WireView Pro II on the taskbar"))?;
        if let Some(dir) = exe.parent() {
            link.SetWorkingDirectory(&HSTRING::from(dir.as_os_str()))?;
        }
        link.cast::<IPersistFile>()?.Save(&HSTRING::from(path.as_os_str()), true)
    }
}

pub fn set_string(key: &str, name: &str, value: &str) {
    let wide: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let _ = RegSetKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(name), REG_SZ.0, Some(wide.as_ptr() as *const _), (wide.len() * 2) as u32);
    }
}

fn set_dword(key: &str, name: &str, value: u32) {
    unsafe {
        let _ = RegSetKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(name), REG_DWORD.0, Some(&value as *const u32 as *const _), 4);
    }
}
