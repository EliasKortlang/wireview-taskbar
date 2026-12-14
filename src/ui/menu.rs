//! The right-click menu's contents and what each choice does.

use crate::ui::popup::{self, Item};
use crate::ui::widget::with_app;
use windows::Win32::Foundation::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const ID_SETTINGS: u32 = 100;
const ID_CHECK_UPDATES: u32 = 200;
const ID_EXIT: u32 = 500;

// Segoe Fluent Icons glyphs, the icon set Windows 11 uses.
const GLYPH_SETTINGS: &str = "\u{E713}";
const GLYPH_UPDATE: &str = "\u{E895}";
const GLYPH_EXIT: &str = "\u{E8BB}";

/// Short, like other apps' tray menus: everything else is in the settings window.
fn items() -> Vec<Item> {
    let t = crate::lang::t();
    vec![
        Item::command(t.menu_settings, GLYPH_SETTINGS, ID_SETTINGS),
        Item::command(t.menu_check_updates, GLYPH_UPDATE, ID_CHECK_UPDATES),
        Item::separator(),
        Item::command(t.menu_exit, GLYPH_EXIT, ID_EXIT),
    ]
}

pub fn show(hwnd: HWND) {
    let Some((scale, theme)) = with_app(|app| {
        app.hide_tip();
        app.menu_open = true;
        (app.scale, app.ui_theme())
    }) else {
        return;
    };
    let active_before = unsafe { GetForegroundWindow() };
    unsafe {
        let _ = SetForegroundWindow(hwnd); // so the menu gets the keyboard and closes when clicking elsewhere
    }
    let picked = popup::track(hwnd, items(), scale, theme.dark);

    // If the menu closed without another window being clicked, give "active" back to the window that
    // had it. Otherwise Windows hands it to the taskbar, which then jumps in front of the widget.
    unsafe {
        let now = GetForegroundWindow();
        if (now == hwnd || now.is_invalid()) && !active_before.is_invalid() && active_before != hwnd && picked != Some(ID_SETTINGS) {
            let _ = SetForegroundWindow(active_before);
        }
    }
    if picked == Some(ID_EXIT) {
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        return;
    }
    with_app(|app| {
        app.menu_open = false;
        app.update_placement();
        if picked == Some(ID_CHECK_UPDATES) {
            app.check_for_updates(crate::ui::widget::Asked::FromMenu);
        }
    });
    if picked == Some(ID_SETTINGS) {
        crate::ui::settings_window::open();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_like_other_apps() {
        let labels: Vec<String> = items().iter().map(|i| i.label.clone()).collect();
        assert_eq!(labels, vec!["Settings", "Check for updates", "", "Exit"]);
        assert!(items().iter().all(|i| i.icon.is_some() || i.label.is_empty()));
    }
}
