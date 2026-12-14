//! Opening Thermal Grizzly's own WireView app on a double-click: brought to the front if it runs,
//! otherwise started. Where it is differs per PC, so it's found the way a person would look: the
//! running app, then shortcuts in the Start menu and on the desktop, then program folders, Downloads,
//! Desktop and Documents. Only if all that fails a file dialog asks; the settings can change it too.
//! The location is remembered in this user's registry, never in the program.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;
use windows::core::{w, Interface, HSTRING, PCWSTR, PWSTR};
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

/// Thermal Grizzly's page where their WireView app can be downloaded.
pub const DOWNLOAD_PAGE: &str = "https://www.thermal-grizzly.com/en/blog/new-software-and-first-firmware-update-for-wireview-pro-ii";

/// Opens the download page in the browser.
pub fn open_download_page() {
    unsafe {
        ShellExecuteW(None, w!("open"), &HSTRING::from(DOWNLOAD_PAGE), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
    }
}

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
    let Some(exe) = known().or_else(search).or_else(|| ask(owner)) else { return };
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

fn remember(path: &Path) {
    crate::system::install::set_string(KEY, VALUE, &path.to_string_lossy());
}

/// Where the app is, if it was found or chosen before and is still there.
pub fn known() -> Option<PathBuf> {
    crate::device::serial::read_string(HKEY_CURRENT_USER, KEY, VALUE).map(PathBuf::from).filter(|p| p.is_file())
}

/// Lets the user pick the app with a file dialog, and remembers it.
pub fn choose(owner: HWND) -> bool {
    match ask(owner) {
        Some(exe) => {
            remember(&exe);
            true
        }
        None => false,
    }
}

static SEARCHED: AtomicBool = AtomicBool::new(false);

/// Once per run, when the app isn't known yet: looks for it off the window's thread, then posts `msg`
/// to `window` so it can show what was found.
pub fn search_in_background(window: HWND, msg: u32) {
    if known().is_some() || SEARCHED.swap(true, Ordering::Relaxed) {
        return;
    }
    let target = window.0 as isize;
    std::thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        if search().is_some() {
            unsafe {
                let _ = PostMessageW(HWND(target as *mut _), msg, WPARAM(0), LPARAM(0));
            }
        }
    });
}

/// Looks in the usual places for the app and remembers the newest copy found.
fn search() -> Option<PathBuf> {
    let mut found = Vec::new();
    let mut budget = 20_000;
    // Shortcuts: an installer puts one in the Start menu, people put one on the desktop.
    for folder in [&FOLDERID_Programs, &FOLDERID_CommonPrograms, &FOLDERID_Desktop, &FOLDERID_PublicDesktop] {
        if let Some(dir) = known_folder(folder) {
            shortcuts_in(&dir, 2, &mut budget, &mut found);
        }
    }
    // Program folders, only into folders named after the app or its maker.
    let program_dirs = [known_folder(&FOLDERID_ProgramFiles), known_folder(&FOLDERID_ProgramFilesX86), known_folder(&FOLDERID_UserProgramFiles)];
    for dir in program_dirs.into_iter().flatten() {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if (name.contains("wireview") || name.contains("thermal grizzly")) && !name.contains("taskbar") {
                find_in(&entry.path(), 3, &mut budget, &mut found);
            }
        }
    }
    // Where a downloaded zip usually ends up.
    for folder in [&FOLDERID_Downloads, &FOLDERID_Desktop, &FOLDERID_Documents] {
        if let Some(dir) = known_folder(folder) {
            find_in(&dir, 3, &mut budget, &mut found);
        }
    }
    let dated = found.into_iter().filter_map(|p| Some((p.metadata().ok()?.modified().ok()?, p))).map(|(t, p)| (p, t)).collect();
    let best = pick_best(dated)?;
    remember(&best);
    Some(best)
}

/// The newest of the copies found.
fn pick_best(candidates: Vec<(PathBuf, SystemTime)>) -> Option<PathBuf> {
    candidates.into_iter().max_by_key(|c| c.1).map(|c| c.0)
}

/// The app's exe files in `dir` and up to `depth` folders below it. `budget` caps the entries read,
/// so a huge Downloads folder can't keep this busy.
fn find_in(dir: &Path, depth: u32, budget: &mut usize, found: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        if *budget == 0 {
            return;
        }
        *budget -= 1;
        let Ok(kind) = entry.file_type() else { continue };
        let path = entry.path();
        if kind.is_dir() && depth > 0 {
            find_in(&path, depth - 1, budget, found);
        } else if kind.is_file() && is_wireview_app(&entry.file_name().to_string_lossy()) {
            found.push(path);
        }
    }
}

/// The app's exe behind shortcuts named after it in `dir` and up to `depth` folders below.
fn shortcuts_in(dir: &Path, depth: u32, budget: &mut usize, found: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        if *budget == 0 {
            return;
        }
        *budget -= 1;
        let Ok(kind) = entry.file_type() else { continue };
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if kind.is_dir() && depth > 0 {
            shortcuts_in(&path, depth - 1, budget, found);
        } else if name.ends_with(".lnk") && name.starts_with("wireview") && !name.contains("taskbar") {
            if let Some(target) = shortcut_target(&path).filter(|t| t.is_file()) {
                if is_wireview_app(&target.file_name().unwrap_or_default().to_string_lossy()) {
                    found.push(target);
                }
            }
        }
    }
}

fn shortcut_target(lnk: &Path) -> Option<PathBuf> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        link.cast::<IPersistFile>().ok()?.Load(&HSTRING::from(lnk.as_os_str()), STGM_READ).ok()?;
        let mut buf = [0u16; 1024];
        link.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
        let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        (n > 0).then(|| PathBuf::from(String::from_utf16_lossy(&buf[..n])))
    }
}

fn known_folder(id: &windows::core::GUID) -> Option<PathBuf> {
    unsafe {
        let path = SHGetKnownFolderPath(id, KNOWN_FOLDER_FLAG(0), None).ok()?;
        let text = path.to_string().ok();
        CoTaskMemFree(Some(path.0 as *const _));
        text.map(PathBuf::from)
    }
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
        let t = crate::lang::t();
        let _ = dialog.SetTitle(&HSTRING::from(t.dialog_title));
        let (app, programs) = (HSTRING::from(t.filter_app), HSTRING::from(t.filter_programs));
        let filters = [
            COMDLG_FILTERSPEC { pszName: PCWSTR(app.as_ptr()), pszSpec: w!("WireView*.exe") },
            COMDLG_FILTERSPEC { pszName: PCWSTR(programs.as_ptr()), pszSpec: w!("*.exe") },
        ];
        let _ = dialog.SetFileTypes(&filters);
        // Start where the app is now, or else in Downloads, where a downloaded app usually is.
        let start = known().and_then(|p| p.parent().map(Path::to_path_buf)).or_else(|| known_folder(&FOLDERID_Downloads));
        if let Some(dir) = start {
            if let Ok(folder) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(dir.as_os_str()), None) {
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

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("wireview-app-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn finds_the_app_in_a_folder_but_not_too_deep() {
        let root = temp_dir("search");
        let make = |rel: &str| {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, b"MZ").unwrap();
            p
        };
        let app = make(r"WireView2 v1.4\WireView2.exe");
        make(r"WireViewTaskbar.exe");
        make(r"a\b\c\d\WireView2.exe"); // four folders down: not searched
        make(r"tools\notepad.exe");
        let mut found = Vec::new();
        let mut budget = 1000;
        find_in(&root, 3, &mut budget, &mut found);
        assert_eq!(found, vec![app]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_newest_copy_wins() {
        use std::time::{Duration, SystemTime};
        let t = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let old = (PathBuf::from(r"C:\old\WireView2.exe"), t);
        let new = (PathBuf::from(r"C:\new\WireView2.exe"), t + Duration::from_secs(60));
        assert_eq!(pick_best(vec![old.clone(), new.clone()]), Some(new.0.clone()));
        assert_eq!(pick_best(vec![new.clone(), old]), Some(new.0));
        assert_eq!(pick_best(Vec::new()), None);
    }
}
