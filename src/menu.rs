//! The right-click menu's contents and what each choice does.

use crate::model::*;
use crate::popup::{self, Icon, Item};
use crate::settings::{autostart_enabled, set_autostart, Settings};
use crate::widget::with_app;
use crate::win;
use windows::Win32::Foundation::*;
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

fn items(settings: Settings, autostart: bool) -> Vec<Item> {
    let styles = Style::ALL
        .into_iter()
        .enumerate()
        .map(|(i, st)| Item::command(st.menu_name(), Icon::Style(st), settings.style == st, ID_STYLE + i as u32))
        .collect();
    let colors = BarColor::ALL
        .into_iter()
        .enumerate()
        .map(|(i, c)| {
            let swatch = if c == BarColor::Blue { BLUE } else { WHITE };
            Item::command(c.name(), Icon::Swatch(swatch), settings.color == c, ID_COLOR + i as u32)
        })
        .collect();
    let weights = TextWeight::MENU_ORDER
        .into_iter()
        .enumerate()
        .map(|(i, wt)| Item::command(wt.name(), Icon::Weight(wt), settings.weight == wt, ID_WEIGHT + i as u32))
        .collect();
    vec![
        Item::submenu("Style", Icon::Glyph(GLYPH_STYLE), styles),
        Item::submenu("Color", Icon::Glyph(GLYPH_COLOR), colors),
        Item::submenu("Text weight", Icon::Glyph(GLYPH_WEIGHT), weights),
        Item::command("Start with Windows", Icon::Glyph(GLYPH_AUTOSTART), autostart, ID_AUTOSTART),
        Item::separator(),
        Item::command("Exit", Icon::Glyph(GLYPH_EXIT), false, ID_EXIT),
    ]
}

pub fn show(hwnd: HWND) {
    let Some((settings, scale)) = with_app(|app| {
        app.hide_tip();
        app.menu_open = true;
        (app.settings, app.scale)
    }) else {
        return;
    };
    let active_before = unsafe { GetForegroundWindow() };
    unsafe {
        let _ = SetForegroundWindow(hwnd); // so the menu gets the keyboard and closes when clicking elsewhere
    }
    let picked = popup::track(hwnd, items(settings, autostart_enabled()), scale, win::system_dark());

    // If the menu closed without another window being clicked, give "active" back to the window that
    // had it. Otherwise Windows hands it to the taskbar, which then jumps in front of the widget.
    unsafe {
        let now = GetForegroundWindow();
        if (now == hwnd || now.is_invalid()) && !active_before.is_invalid() && active_before != hwnd {
            let _ = SetForegroundWindow(active_before);
        }
    }
    match picked {
        Some(ID_EXIT) => unsafe {
            let _ = DestroyWindow(hwnd);
            return;
        },
        Some(ID_AUTOSTART) => set_autostart(!autostart_enabled()),
        _ => {}
    }
    with_app(|app| {
        app.menu_open = false;
        let mut s = app.settings;
        match picked {
            Some(p) if (ID_STYLE..ID_STYLE + 4).contains(&p) => s.style = Style::ALL[(p - ID_STYLE) as usize],
            Some(p) if (ID_COLOR..ID_COLOR + 2).contains(&p) => s.color = BarColor::ALL[(p - ID_COLOR) as usize],
            Some(p) if (ID_WEIGHT..ID_WEIGHT + 3).contains(&p) => s.weight = TextWeight::MENU_ORDER[(p - ID_WEIGHT) as usize],
            _ => {}
        }
        if s != app.settings {
            app.change(s);
        }
        app.update_placement();
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::popup::Action;

    fn labels(items: &[Item]) -> Vec<&str> {
        items.iter().map(|i| i.label.as_str()).collect()
    }

    fn sub<'a>(items: &'a [Item], label: &str) -> &'a [Item] {
        match &items.iter().find(|i| i.label == label).unwrap().action {
            Action::Submenu(s) => s,
            _ => panic!("{label} is not a submenu"),
        }
    }

    #[test]
    fn layout_and_order() {
        let m = items(Settings::default(), false);
        assert_eq!(labels(&m), vec!["Style", "Color", "Text weight", "Start with Windows", "", "Exit"]);
        assert_eq!(labels(sub(&m, "Text weight")), vec!["Semibold", "Regular", "Bold"]);
        assert_eq!(labels(sub(&m, "Color")), vec!["Blue", "White"]);
        assert_eq!(sub(&m, "Style").len(), 4);
    }

    #[test]
    fn every_item_has_an_icon() {
        let m = items(Settings::default(), false);
        let all: Vec<&Item> = m.iter().chain(["Style", "Color", "Text weight"].iter().flat_map(|s| sub(&m, s).iter())).collect();
        for item in all {
            assert!(item.icon.is_some() || matches!(item.action, Action::Separator), "{}", item.label);
        }
    }

    #[test]
    fn current_choices_are_checked() {
        let s = Settings { color: BarColor::White, style: Style::Meters, weight: TextWeight::Bold };
        let m = items(s, true);
        let checked = |label: &str| -> Vec<String> { sub(&m, label).iter().filter(|i| i.checked).map(|i| i.label.clone()).collect() };
        assert_eq!(checked("Color"), vec!["White"]);
        assert_eq!(checked("Text weight"), vec!["Bold"]);
        assert_eq!(checked("Style"), vec!["Stacked meters"]);
        assert!(m.iter().find(|i| i.label == "Start with Windows").unwrap().checked);
    }
}
