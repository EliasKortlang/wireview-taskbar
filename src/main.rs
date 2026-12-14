#![windows_subsystem = "windows"]

mod alarm;
mod color_picker;
mod device;
mod install;
mod lang;
mod menu;
mod model;
mod popup;
mod render;
mod serial;
mod settings;
mod settings_window;
mod setup;
mod tooltip;
mod update;
mod widget;
mod win;
mod wireview_app;

use device::{ReadResult, Reader};
use windows::core::w;
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--probe") {
        probe();
        return;
    }
    if setup::is_setup() && (args.len() == 1 || args.iter().any(|a| a == "--update")) {
        setup::run(args.iter().any(|a| a == "--update"));
        return;
    }
    if args.iter().any(|a| a == "--uninstall") {
        install::uninstall();
        return;
    }
    // Started by setup after copying this exe into place: register, then run as usual.
    if args.iter().any(|a| a == "--installed") {
        install::register(args.iter().any(|a| a == "--autostart"));
    }
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // One widget at a time.
        let _mutex = CreateMutexW(None, true, w!("Local\\WireViewTaskbar"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }
        widget::run(args.iter().any(|a| a == "--demo-imbalance"));
    }
}

/// `--probe`: print five readings to the console that started us.
fn probe() {
    unsafe {
        let _ = windows::Win32::System::Console::AttachConsole(windows::Win32::System::Console::ATTACH_PARENT_PROCESS);
    }
    let mut reader = Reader::new(serial::SystemPorts);
    for _ in 0..5 {
        match reader.read_once() {
            ReadResult::Ok(f) => println!("amps {:?}  total {:.1} W  fault 0x{:04X}", f.current_a, f.total_w, f.fault),
            other => println!("{other:?}"),
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
}
