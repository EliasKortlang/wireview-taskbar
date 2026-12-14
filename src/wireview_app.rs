//! Opening Thermal Grizzly's own WireView app on a double-click: brought to the front if it runs,
//! started if this widget knows where it is, otherwise looked for once with a file dialog.

use std::path::PathBuf;
use windows::core::{w, HSTRING, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Where the app's location is remembered (removed again on uninstall).
pub const KEY: &str = r"Software\WireViewTaskbar";
const VALUE: &str = "WireViewApp";

/// Thermal Grizzly's app (WireView2.exe and the like), not this widget or its setup.
pub fn is_wireview_app(exe_name: &str) -> bool {
    let name = exe_name.to_ascii_lowercase();
    name.starts_with("wireview") && name.ends_with(".exe") && !name.starts_with("wireviewtaskbar")
}

/// Brings the WireView app to the front, or starts it. `owner`: the widget, for the file dialog.
pub fn open(owner: HWND) {
    if let Some((pid, path)) = running() {
        remember(&path);
        if let Some(window) = main_window(pid) {
            bring_to_front(window);
            return;
        }
    }
    let known = crate::serial::read_string(HKEY_CURRENT_USER, KEY, VALUE).map(PathBuf::from).filter(|p| p.is_file());
    let Some(exe) = known.or_else(|| ask(owner)) else { return };
    remember(&exe);
    let mut start = std::process::Command::new(&exe);
    if let Some(dir) = exe.parent() {
        start.current_dir(dir);
    }
    let _ = start.spawn();
}

/// Windows only lets the window in front hand the focus on. The widget never takes the focus, so it
/// joins the input of the window that has it for a moment, which is allowed after the user's click.
fn bring_to_front(window: HWND) {
    unsafe {
        if IsIconic(window).as_bool() {
            let _ = ShowWindow(window, SW_RESTORE);
        }
        let front = GetForegroundWindow();
        let front_thread = GetWindowThreadProcessId(front, None);
        let me = GetCurrentThreadId();
        let joined = front_thread != 0 && front_thread != me && AttachThreadInput(me, front_thread, true).as_bool();
        let _ = BringWindowToTop(window);
        let _ = SetForegroundWindow(window);
        if joined {
            let _ = AttachThreadInput(me, front_thread, false);
        }
        // Still refused (Windows sometimes keeps the focus where it is): ask the way Alt+Tab does.
        if GetForegroundWindow() != window {
            SwitchToThisWindow(window, true);
        }
    }
}

fn remember(path: &std::path::Path) {
    crate::install::set_string(KEY, VALUE, &path.to_string_lossy());
}

/// The running app's process id and file.
fn running() -> Option<(u32, PathBuf)> {
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut entry = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut found = None;
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        while more {
            let n = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
            if is_wireview_app(&String::from_utf16_lossy(&entry.szExeFile[..n])) {
                if let Some(path) = process_path(entry.th32ProcessID) {
                    found = Some((entry.th32ProcessID, path));
                    break;
                }
            }
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
        found
    }
}

fn process_path(pid: u32) -> Option<PathBuf> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(process);
        ok.then(|| PathBuf::from(String::from_utf16_lossy(&buf[..len as usize])))
    }
}

/// The app's own visible top-level window.
fn main_window(pid: u32) -> Option<HWND> {
    unsafe extern "system" fn each(hwnd: HWND, data: LPARAM) -> BOOL {
        let (pid, found) = &mut *(data.0 as *mut (u32, HWND));
        let mut owner = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut owner));
        let top = GetWindow(hwnd, GW_OWNER).unwrap_or_default().is_invalid();
        if owner == *pid && top && IsWindowVisible(hwnd).as_bool() {
            *found = hwnd;
            return FALSE;
        }
        TRUE
    }
    let mut data = (pid, HWND::default());
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut data as *mut _ as isize));
    }
    (!data.1.is_invalid()).then_some(data.1)
}

/// Asks once where the app is.
fn ask(owner: HWND) -> Option<PathBuf> {
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let _ = dialog.SetTitle(w!("Where is the WireView app (WireView2.exe)?"));
        let filters = [
            COMDLG_FILTERSPEC { pszName: w!("WireView app"), pszSpec: w!("WireView*.exe") },
            COMDLG_FILTERSPEC { pszName: w!("Programs"), pszSpec: w!("*.exe") },
        ];
        let _ = dialog.SetFileTypes(&filters);
        if let Some(downloads) = std::env::var_os("USERPROFILE").map(|h| PathBuf::from(h).join("Downloads")) {
            if let Ok(folder) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(downloads.as_os_str()), None) {
                let _ = dialog.SetFolder(&folder);
            }
        }
        dialog.Show(owner).ok()?;
        let path = dialog.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let text = path.to_string().ok();
        CoTaskMemFree(Some(path.0 as *const _));
        text.map(PathBuf::from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_the_app_but_not_this_widget() {
        assert!(is_wireview_app("WireView2.exe"));
        assert!(is_wireview_app("wireview2.EXE"));
        assert!(is_wireview_app("WireView.exe"));
        assert!(!is_wireview_app("WireViewTaskbar.exe"));
        assert!(!is_wireview_app("WireViewTaskbar-Setup.exe"));
        assert!(!is_wireview_app("notepad.exe"));
        assert!(!is_wireview_app("WireView2.dll"));
    }
}
