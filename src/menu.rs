//! The right-click menu: Windows' own menu (the kind the taskbar uses), in the taskbar's light or dark
//! mode, with an icon on every item and a check mark on the current choices.

use crate::model::*;
use crate::render::{color, Align, Canvas, ICON_FONT, TEXT_FONT};
use crate::settings::{autostart_enabled, set_autostart, Settings};
use crate::widget::with_app;
use crate::win;
use windows::core::{PCSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Gdi::{DeleteObject, HBITMAP};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::UI::WindowsAndMessaging::*;

const ID_STYLE: u32 = 100;
const ID_COLOR: u32 = 200;
const ID_WEIGHT: u32 = 300;
const ID_AUTOSTART: u32 = 400;
const ID_EXIT: u32 = 500;

// Segoe Fluent Icons glyphs, the icon set Windows 11 uses.
const GLYPH_STYLE: &str = "\u{E8A9}";
const GLYPH_COLOR: &str = "\u{E790}";
const GLYPH_WEIGHT: &str = "\u{E8D2}";
const GLYPH_AUTOSTART: &str = "\u{E7E8}";
const GLYPH_EXIT: &str = "\u{E8BB}";

enum Icon {
    Glyph(&'static str),
    Swatch(Rgb),
    Weight(TextWeight),
    Style(Style),
}

pub fn show(hwnd: HWND) {
    let Some((settings, scale)) = with_app(|app| {
        app.hide_tip();
        app.menu_open = true;
        (app.settings, app.scale)
    }) else {
        return;
    };
    let dark = win::system_dark();
    use_dark_menus(dark);
    let Ok(mut canvas) = Canvas::new() else {
        with_app(|app| app.menu_open = false);
        return;
    };
    let ink = if dark { color(WHITE, 1.0) } else { color(Rgb(0, 0, 0), 0.9) };
    let size = px(16.0, scale);
    let mut bitmaps: Vec<HBITMAP> = Vec::new();
    let mut icon = |which: Icon| -> HBITMAP {
        let b = draw_icon(&mut canvas, which, size, scale, ink);
        bitmaps.push(b);
        b
    };

    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let styles = CreatePopupMenu().unwrap_or_default();
        for (i, st) in Style::ALL.into_iter().enumerate() {
            add(styles, ID_STYLE + i as u32, st.menu_name(), settings.style == st, icon(Icon::Style(st)), None);
        }
        let colors = CreatePopupMenu().unwrap_or_default();
        for (i, c) in BarColor::ALL.into_iter().enumerate() {
            let swatch = if c == BarColor::Blue { BLUE } else { WHITE };
            add(colors, ID_COLOR + i as u32, c.name(), settings.color == c, icon(Icon::Swatch(swatch)), None);
        }
        let weights = CreatePopupMenu().unwrap_or_default();
        for (i, wt) in TextWeight::MENU_ORDER.into_iter().enumerate() {
            add(weights, ID_WEIGHT + i as u32, wt.name(), settings.weight == wt, icon(Icon::Weight(wt)), None);
        }
        add(menu, 0, "Style", false, icon(Icon::Glyph(GLYPH_STYLE)), Some(styles));
        add(menu, 0, "Color", false, icon(Icon::Glyph(GLYPH_COLOR)), Some(colors));
        add(menu, 0, "Text weight", false, icon(Icon::Glyph(GLYPH_WEIGHT)), Some(weights));
        add(menu, ID_AUTOSTART, "Start with Windows", autostart_enabled(), icon(Icon::Glyph(GLYPH_AUTOSTART)), None);
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        add(menu, ID_EXIT, "Exit", false, icon(Icon::Glyph(GLYPH_EXIT)), None);

        let active_before = GetForegroundWindow();
        let _ = SetForegroundWindow(hwnd); // so the menu closes when clicking elsewhere
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let picked = TrackPopupMenuEx(menu, (TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN).0, pt.x, pt.y, hwnd, None).0 as u32;
        let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        for b in bitmaps {
            let _ = DeleteObject(b);
        }

        // If the menu closed without another window being clicked, give "active" back to the window that
        // had it. Otherwise Windows hands it to the taskbar, which then jumps in front of the widget.
        let now = GetForegroundWindow();
        if (now == hwnd || now.is_invalid()) && !active_before.is_invalid() && active_before != hwnd {
            let _ = SetForegroundWindow(active_before);
        }
        if picked == ID_EXIT {
            let _ = DestroyWindow(hwnd);
            return;
        }
        if picked == ID_AUTOSTART {
            set_autostart(!autostart_enabled());
        }
        with_app(|app| {
            app.menu_open = false;
            let mut s: Settings = app.settings;
            match picked {
                p if (ID_STYLE..ID_STYLE + 4).contains(&p) => s.style = Style::ALL[(p - ID_STYLE) as usize],
                p if (ID_COLOR..ID_COLOR + 2).contains(&p) => s.color = BarColor::ALL[(p - ID_COLOR) as usize],
                p if (ID_WEIGHT..ID_WEIGHT + 3).contains(&p) => s.weight = TextWeight::MENU_ORDER[(p - ID_WEIGHT) as usize],
                _ => {}
            }
            if s != app.settings {
                app.change(s);
            }
            app.update_placement();
        });
    }
}

unsafe fn add(menu: HMENU, id: u32, text: &str, checked: bool, bitmap: HBITMAP, submenu: Option<HMENU>) {
    let mut label = win::wide(text);
    let mut info = MENUITEMINFOW {
        cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
        fMask: MIIM_ID | MIIM_STRING | MIIM_STATE | MIIM_BITMAP | MIIM_FTYPE,
        fType: MFT_STRING,
        fState: if checked { MFS_CHECKED } else { MFS_UNCHECKED },
        wID: id,
        dwTypeData: PWSTR(label.as_mut_ptr()),
        hbmpItem: bitmap,
        ..Default::default()
    };
    if let Some(sub) = submenu {
        info.fMask |= MIIM_SUBMENU;
        info.hSubMenu = sub;
    }
    let count = GetMenuItemCount(menu).max(0) as u32;
    let _ = InsertMenuItemW(menu, count, true, &info);
}

/// Menus follow the app mode unless told otherwise; the widget lives on the taskbar, so use its mode.
/// These two uxtheme functions are only exported by number (the same ones Notepad and Explorer use).
fn use_dark_menus(dark: bool) {
    unsafe {
        let Ok(uxtheme) = LoadLibraryW(windows::core::w!("uxtheme.dll")) else { return };
        if let Some(set_mode) = GetProcAddress(uxtheme, PCSTR(135 as *const u8)) {
            let set_mode: extern "system" fn(i32) -> i32 = std::mem::transmute(set_mode);
            set_mode(if dark { 2 } else { 3 }); // force dark / force light
        }
        if let Some(flush) = GetProcAddress(uxtheme, PCSTR(136 as *const u8)) {
            let flush: extern "system" fn() = std::mem::transmute(flush);
            flush();
        }
    }
}

fn draw_icon(canvas: &mut Canvas, icon: Icon, size: i32, scale: f32, ink: D2D1_COLOR_F) -> HBITMAP {
    let clear = D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 };
    if canvas.begin(size, size, clear).is_err() {
        return HBITMAP::default();
    }
    let n = size as f32;
    let u = n / 16.0; // one unit of the 16 x 16 design grid
    match icon {
        Icon::Glyph(g) => canvas.text(g, ICON_FONT, 400, n, 0.0, 0.0, n, n, Align::Center, ink),
        Icon::Swatch(c) => {
            let edge = D2D1_COLOR_F { a: 0.35, ..ink };
            canvas.fill_circle(n / 2.0, n / 2.0, 6.0 * u, color(c, 1.0), edge, scale.max(1.0));
        }
        Icon::Weight(wt) => canvas.text("A", TEXT_FONT, wt.value(), 14.0 * u, 0.0, 0.0, n, n, Align::Center, ink),
        Icon::Style(st) => {
            let r = |x: f32, y: f32, w: f32, h: f32| (x * u, y * u, w * u, h * u);
            let bars = [(1.0, 7.0), (4.5, 11.0), (8.0, 5.0)];
            let mut shapes: Vec<(f32, f32, f32, f32)> = Vec::new();
            match st {
                Style::BarsHighest => {
                    shapes.extend(bars.iter().map(|(x, h)| r(*x, 14.0 - h, 2.0, *h)));
                    shapes.push(r(11.0, 7.0, 4.0, 2.0));
                }
                Style::Numbers => {
                    for row in 0..2 {
                        for col in 0..3 {
                            shapes.push(r(1.0 + col as f32 * 5.0, 5.0 + row as f32 * 5.0, 3.0, 2.0));
                        }
                    }
                }
                Style::Meters => {
                    for (i, len) in [7.0, 5.0, 8.0, 6.0].into_iter().enumerate() {
                        shapes.push(r(1.0, 2.0 + i as f32 * 3.5, len, 1.5));
                    }
                    shapes.push(r(11.0, 7.0, 4.0, 2.0));
                }
                Style::BarsHighestPower => {
                    shapes.extend(bars.iter().map(|(x, h)| r(*x, 14.0 - h, 2.0, *h)));
                    shapes.push(r(11.0, 4.5, 4.0, 2.0));
                    shapes.push(r(11.0, 9.5, 4.0, 2.0));
                }
            }
            for (x, y, w, h) in shapes {
                canvas.fill_round_rect(x, y, w, h, 0.0, ink);
            }
        }
    }
    if canvas.end().is_err() {
        return HBITMAP::default();
    }
    canvas.take_bitmap()
}
