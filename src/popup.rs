//! A popup menu drawn like Windows 11's own flyout menus (the ones on the taskbar and tray icons):
//! 14 px text, 32 px rows, 16 px icons, rounded corners, a soft shadow, rounded hover highlights,
//! submenus that open on hover, and arrow keys, Enter and Esc.

use crate::model::{px, Rect, Rgb, Style, TextWeight, WHITE};
use crate::render::{color, Align, Canvas, ICON_FONT, TEXT_FONT};
use crate::win;
use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone)]
pub enum Icon {
    Glyph(&'static str),
    Swatch(Rgb),
    Weight(TextWeight),
    Style(Style),
}

#[derive(Clone)]
pub enum Action {
    Command(u32),
    Submenu(Vec<Item>),
    Separator,
}

#[derive(Clone)]
pub struct Item {
    pub label: String,
    pub icon: Option<Icon>,
    pub checked: bool,
    pub action: Action,
}

impl Item {
    pub fn command(label: &str, icon: Icon, checked: bool, id: u32) -> Item {
        Item { label: label.into(), icon: Some(icon), checked, action: Action::Command(id) }
    }
    pub fn submenu(label: &str, icon: Icon, items: Vec<Item>) -> Item {
        Item { label: label.into(), icon: Some(icon), checked: false, action: Action::Submenu(items) }
    }
    pub fn separator() -> Item {
        Item { label: String::new(), icon: None, checked: false, action: Action::Separator }
    }
}

// Windows 11 flyout geometry, in logical pixels.
const PAD_V: f32 = 4.0; // above the first and below the last row
const INSET: f32 = 4.0; // rows (and their highlight) are inset from the menu's sides
const ROW: f32 = 30.0;
const ROW_GAP: f32 = 4.0;
const SEPARATOR: f32 = 9.0;
const SIDE: f32 = 11.0; // padding inside a row
const ICON: f32 = 16.0;
const ICON_GAP: f32 = 12.0;
const FONT: f32 = 14.0;
const CHEVRON: f32 = 12.0;
const MIN_WIDTH: f32 = 160.0;
const RADIUS: f32 = 8.0;
const HIGHLIGHT_RADIUS: f32 = 4.0;
const SHADOW: f32 = 14.0;

const GLYPH_CHECK: &str = "\u{E73E}";
const GLYPH_CHEVRON: &str = "\u{E76C}";

struct Colors {
    background: Rgb,
    border: Rgb,
    hover: Rgb,
    text: Rgb,
    separator: Rgb,
}

fn colors(dark: bool) -> Colors {
    if dark {
        Colors { background: Rgb(44, 44, 44), border: Rgb(66, 66, 66), hover: Rgb(57, 57, 57), text: WHITE, separator: Rgb(64, 64, 64) }
    } else {
        Colors {
            background: Rgb(249, 249, 249),
            border: Rgb(222, 222, 222),
            hover: Rgb(237, 237, 237),
            text: Rgb(26, 26, 26),
            separator: Rgb(229, 229, 229),
        }
    }
}

struct Level {
    items: Vec<Item>,
    hwnd: HWND,
    canvas: Canvas,
    /// The visible menu box on screen (without the shadow).
    rect: Rect,
    hover: Option<usize>,
    /// Submenus list choices: they get a check column before the icons.
    checks: bool,
}

struct Menu {
    levels: Vec<Level>,
    scale: f32,
    dark: bool,
    owner: HWND,
    /// Draw without windows (for checking the look in tests).
    offscreen: bool,
}

pub fn register() {
    unsafe {
        let class = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(menu_proc),
            hInstance: GetModuleHandleW(None).unwrap_or_default().into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: w!("WireViewTaskbarMenu"),
            ..Default::default()
        };
        RegisterClassExW(&class);
    }
}

unsafe extern "system" fn menu_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

/// Shows the menu with its corner at the mouse and waits for a choice. Returns the chosen command.
/// `owner` must be the foreground window (so the menu gets the keyboard and closes when it loses it).
pub fn track(owner: HWND, items: Vec<Item>, scale: f32, dark: bool) -> Option<u32> {
    let mut menu = Menu { levels: Vec::new(), scale, dark, owner, offscreen: false };
    let mut cursor = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut cursor);
    }
    menu.open(items, Anchor::Point(cursor), false)?;
    let root = menu.levels[0].hwnd;
    unsafe {
        SetCapture(root);
    }
    let mut chosen = None;
    let mut msg = MSG::default();
    let start_fg = unsafe { GetForegroundWindow() };
    loop {
        unsafe {
            if !GetMessageW(&mut msg, None, 0, 0).as_bool() {
                PostQuitMessage(msg.wParam.0 as i32);
                break;
            }
        }
        match msg.message {
            WM_MOUSEMOVE => menu.mouse_moved(),
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_NCLBUTTONDOWN | WM_NCRBUTTONDOWN => {
                if menu.hit().is_none() {
                    break; // a click outside closes the menu
                }
            }
            WM_LBUTTONUP | WM_RBUTTONUP => {
                if let Some((level, index)) = menu.hit() {
                    match menu.levels[level].items[index].action.clone() {
                        Action::Command(id) => {
                            chosen = Some(id);
                            break;
                        }
                        Action::Submenu(_) => menu.open_submenu(level, index, false),
                        Action::Separator => {}
                    }
                }
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => match menu.key(VIRTUAL_KEY(msg.wParam.0 as u16)) {
                Key::Handled => {}
                Key::Close => break,
                Key::Choose(id) => {
                    chosen = Some(id);
                    break;
                }
            },
            WM_KEYUP | WM_SYSKEYUP | WM_CHAR | WM_SYSCHAR => {}
            _ => unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            },
        }
        // Lost the mouse or the keyboard to someone else (Alt+Tab, Win key, another app): close.
        let fg = unsafe { GetForegroundWindow() };
        let switched = fg != start_fg && fg != owner && !menu.levels.iter().any(|l| l.hwnd == fg);
        if unsafe { GetCapture() } != root || switched {
            break;
        }
    }
    unsafe {
        let _ = ReleaseCapture();
    }
    menu.close_from(0);
    chosen
}

enum Anchor {
    /// The root menu: its corner at the mouse, above the taskbar.
    Point(POINT),
    /// A submenu: next to its row in the parent.
    Beside(Rect, i32),
}

enum Key {
    Handled,
    Close,
    Choose(u32),
}

impl Menu {
    fn u(&self, v: f32) -> f32 {
        px(v, self.scale) as f32
    }

    fn row_height(&self, item: &Item) -> f32 {
        match item.action {
            Action::Separator => self.u(SEPARATOR),
            _ => self.u(ROW) + self.u(ROW_GAP),
        }
    }

    fn text_left(&self, checks: bool) -> f32 {
        let icon_left = self.u(INSET + SIDE) + if checks { self.u(ICON + ICON_GAP) } else { 0.0 };
        icon_left + self.u(ICON + ICON_GAP)
    }

    fn open(&mut self, items: Vec<Item>, anchor: Anchor, checks: bool) -> Option<()> {
        let mut canvas = Canvas::new().ok()?;
        let text_w = items.iter().map(|i| canvas.measure(&i.label, TEXT_FONT, 400, self.u(FONT)).0).fold(0.0, f32::max);
        let right = self.u(SIDE + INSET) + self.u(CHEVRON) + self.u(24.0);
        let box_w = (self.text_left(checks) + text_w + right).max(self.u(MIN_WIDTH)).ceil() as i32;
        let box_h = (2.0 * self.u(PAD_V) + items.iter().map(|i| self.row_height(i)).sum::<f32>()).ceil() as i32;

        let screen = win::monitor_rect(win::monitor_of(self.owner), false).unwrap_or(Rect { left: 0, top: 0, right: 4000, bottom: 4000 });
        let work = win::monitor_rect(win::monitor_of(self.owner), true).unwrap_or(screen);
        let margin = px(4.0, self.scale);
        let (mut x, mut y) = match anchor {
            Anchor::Point(p) => (p.x, p.y.min(work.bottom) - margin - box_h),
            Anchor::Beside(parent, row_top) => (parent.right - px(2.0, self.scale), row_top - px(PAD_V + ROW_GAP / 2.0, self.scale)),
        };
        if x + box_w > screen.right - margin {
            x = match anchor {
                Anchor::Beside(parent, _) => parent.left - box_w + px(2.0, self.scale),
                Anchor::Point(_) => screen.right - margin - box_w,
            };
        }
        x = x.max(screen.left + margin);
        y = y.min(work.bottom - margin - box_h).max(screen.top + margin);

        let shadow = px(SHADOW, self.scale);
        let hwnd = if self.offscreen {
            HWND::default()
        } else { unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                w!("WireViewTaskbarMenu"),
                w!(""),
                WS_POPUP,
                x - shadow,
                y - shadow,
                box_w + 2 * shadow,
                box_h + 2 * shadow,
                self.owner,
                None,
                GetModuleHandleW(None).unwrap_or_default(),
                None,
            )
            .ok()?
        } };
        self.levels.push(Level {
            items,
            hwnd,
            canvas,
            rect: Rect { left: x, top: y, right: x + box_w, bottom: y + box_h },
            hover: None,
            checks,
        });
        let index = self.levels.len() - 1;
        self.draw(index);
        if !self.offscreen {
            unsafe {
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            }
        }
        Some(())
    }

    fn close_from(&mut self, level: usize) {
        while self.levels.len() > level {
            if let Some(l) = self.levels.pop() {
                if !l.hwnd.is_invalid() {
                    unsafe {
                        let _ = DestroyWindow(l.hwnd);
                    }
                }
            }
        }
    }

    /// Screen position of each row's top.
    fn row_tops(&self, level: usize) -> Vec<i32> {
        let l = &self.levels[level];
        let mut y = l.rect.top as f32 + self.u(PAD_V);
        l.items
            .iter()
            .map(|item| {
                let top = y;
                y += self.row_height(item);
                top.round() as i32
            })
            .collect()
    }

    /// The menu and row under the mouse, deepest menu first.
    fn hit(&self) -> Option<(usize, usize)> {
        let mut p = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut p);
        }
        for level in (0..self.levels.len()).rev() {
            let r = self.levels[level].rect;
            if p.x < r.left || p.x >= r.right || p.y < r.top || p.y >= r.bottom {
                continue;
            }
            let tops = self.row_tops(level);
            for (i, item) in self.levels[level].items.iter().enumerate() {
                let h = self.row_height(item) as i32;
                if p.y >= tops[i] && p.y < tops[i] + h {
                    return if matches!(item.action, Action::Separator) { None } else { Some((level, i)) };
                }
            }
            return None;
        }
        None
    }

    fn set_hover(&mut self, level: usize, hover: Option<usize>) {
        if self.levels[level].hover != hover {
            self.levels[level].hover = hover;
            self.draw(level);
        }
    }

    fn mouse_moved(&mut self) {
        let Some((level, index)) = self.hit() else {
            // Off the menus: only the deepest menu loses its highlight; open submenus stay.
            let last = self.levels.len() - 1;
            if last > 0 || self.levels[last].hover.is_some() {
                let keep_parent = self.levels.len() > 1 && last > 0;
                if !keep_parent {
                    self.set_hover(last, None);
                }
            }
            return;
        };
        self.set_hover(level, Some(index));
        let opens_submenu = matches!(self.levels[level].items[index].action, Action::Submenu(_));
        let already_open = self.levels.len() > level + 1 && self.levels[level + 1].rect.top != 0 && self.submenu_of(level) == Some(index);
        if opens_submenu && !already_open {
            self.open_submenu(level, index, false);
        } else if !opens_submenu {
            self.close_from(level + 1);
        }
    }

    /// Which row of `level` the open submenu belongs to (the highlighted one).
    fn submenu_of(&self, level: usize) -> Option<usize> {
        if self.levels.len() > level + 1 { self.levels[level].hover } else { None }
    }

    fn open_submenu(&mut self, level: usize, index: usize, select_first: bool) {
        let Action::Submenu(items) = self.levels[level].items[index].action.clone() else { return };
        self.close_from(level + 1);
        self.set_hover(level, Some(index));
        let row_top = self.row_tops(level)[index];
        let parent = self.levels[level].rect;
        if self.open(items, Anchor::Beside(parent, row_top), true).is_some() && select_first {
            let last = self.levels.len() - 1;
            self.set_hover(last, Some(0));
        }
    }

    fn key(&mut self, key: VIRTUAL_KEY) -> Key {
        let level = self.levels.len() - 1;
        let count = self.levels[level].items.len();
        let step = |from: Option<usize>, forward: bool, items: &[Item]| -> Option<usize> {
            let mut i = from.unwrap_or(if forward { count - 1 } else { 0 });
            for _ in 0..count {
                i = if forward { (i + 1) % count } else { (i + count - 1) % count };
                if !matches!(items[i].action, Action::Separator) {
                    return Some(i);
                }
            }
            None
        };
        match key {
            VK_DOWN | VK_UP => {
                let next = step(self.levels[level].hover, key == VK_DOWN, &self.levels[level].items);
                self.set_hover(level, next);
                Key::Handled
            }
            VK_RIGHT | VK_RETURN | VK_SPACE => {
                let Some(i) = self.levels[level].hover else { return Key::Handled };
                match self.levels[level].items[i].action.clone() {
                    Action::Submenu(_) => {
                        self.open_submenu(level, i, true);
                        Key::Handled
                    }
                    Action::Command(id) if key != VK_RIGHT => Key::Choose(id),
                    _ => Key::Handled,
                }
            }
            VK_LEFT | VK_ESCAPE => {
                if level > 0 {
                    self.close_from(level);
                    Key::Handled
                } else if key == VK_ESCAPE {
                    Key::Close
                } else {
                    Key::Handled
                }
            }
            VK_MENU | VK_F10 => Key::Close,
            _ => Key::Handled,
        }
    }

    fn draw(&mut self, level: usize) {
        let c = colors(self.dark);
        let (u, scale) = (|v: f32| px(v, self.scale) as f32, self.scale);
        let tops: Vec<f32> = {
            let base = self.levels[level].rect.top as f32;
            self.row_tops(level).into_iter().map(|t| t as f32 - base).collect()
        };
        let row_heights: Vec<f32> = self.levels[level].items.iter().map(|i| self.row_height(i)).collect();
        let checks = self.levels[level].checks;
        let text_left = self.text_left(checks);
        let l = &mut self.levels[level];
        let (bw, bh) = (l.rect.width() as f32, l.rect.height() as f32);
        let shadow = px(SHADOW, scale);
        let (w, h) = (l.rect.width() + 2 * shadow, l.rect.height() + 2 * shadow);
        let canvas = &mut l.canvas;
        if canvas.begin(w, h, D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }).is_err() {
            return;
        }
        let (ox, oy) = (shadow as f32, shadow as f32);
        // Soft shadow, a little lower than the menu.
        for i in (1..=shadow).rev() {
            let g = i as f32;
            let a = 0.11 * (1.0 - g / (shadow as f32 + 1.0)).powi(2);
            canvas.fill_round_rect(ox - g, oy - g + 2.0 * scale, bw + 2.0 * g, bh + 2.0 * g, u(RADIUS) + g, color(Rgb(0, 0, 0), a));
        }
        canvas.fill_round_rect(ox, oy, bw, bh, u(RADIUS), color(c.background, 1.0));
        canvas.stroke_round_rect(ox + 0.5, oy + 0.5, bw - 1.0, bh - 1.0, u(RADIUS), color(c.border, 1.0), 1.0);

        let ink = color(c.text, 1.0);
        for (i, item) in l.items.iter().enumerate() {
            let top = oy + tops[i];
            if let Action::Separator = item.action {
                let y = (top + row_heights[i] / 2.0).floor();
                canvas.fill_round_rect(ox, y, bw, 1.0, 0.0, color(c.separator, 1.0));
                continue;
            }
            let row_y = top + u(ROW_GAP) / 2.0;
            let row_h = u(ROW);
            if l.hover == Some(i) {
                canvas.fill_round_rect(ox + u(INSET), row_y, bw - 2.0 * u(INSET), row_h, u(HIGHLIGHT_RADIUS), color(c.hover, 1.0));
            }
            let mut icon_x = ox + u(INSET + SIDE);
            if checks {
                if item.checked {
                    canvas.text(GLYPH_CHECK, ICON_FONT, 400, u(12.0), icon_x, row_y, u(ICON), row_h, Align::Center, ink);
                }
                icon_x += u(ICON + ICON_GAP);
            }
            if let Some(icon) = &item.icon {
                draw_icon(canvas, icon, icon_x, row_y + (row_h - u(ICON)) / 2.0, u(ICON), scale, ink);
            }
            canvas.text(&item.label, TEXT_FONT, 400, u(FONT), ox + text_left, row_y, bw - text_left, row_h, Align::Left, ink);
            let right_x = ox + bw - u(INSET + SIDE) - u(CHEVRON);
            if let Action::Submenu(_) = item.action {
                canvas.text(GLYPH_CHEVRON, ICON_FONT, 400, u(CHEVRON), right_x, row_y, u(CHEVRON), row_h, Align::Center, ink);
            } else if item.checked && !checks {
                // A toggle in a menu without a check column: the check goes on the right.
                canvas.text(GLYPH_CHECK, ICON_FONT, 400, u(12.0), right_x - u(2.0), row_y, u(16.0), row_h, Align::Center, ink);
            }
        }
        if canvas.end().is_ok() && !l.hwnd.is_invalid() {
            canvas.present(l.hwnd, l.rect.left - shadow, l.rect.top - shadow);
        }
    }
}

/// Draws an icon in a `size` x `size` box at (x, y).
pub fn draw_icon(canvas: &mut Canvas, icon: &Icon, x: f32, y: f32, size: f32, scale: f32, ink: D2D1_COLOR_F) {
    let u = size / 16.0; // one unit of the 16 x 16 design grid
    match icon {
        Icon::Glyph(g) => canvas.text(g, ICON_FONT, 400, size, x, y, size, size, Align::Center, ink),
        Icon::Swatch(c) => {
            let edge = D2D1_COLOR_F { a: 0.35, ..ink };
            canvas.fill_circle(x + size / 2.0, y + size / 2.0, 6.5 * u, color(*c, 1.0), edge, scale.max(1.0));
        }
        Icon::Weight(wt) => canvas.text("A", TEXT_FONT, wt.value(), 15.0 * u, x, y, size, size, Align::Center, ink),
        Icon::Style(st) => {
            let r = |rx: f32, ry: f32, w: f32, h: f32| (x + rx * u, y + ry * u, w * u, h * u);
            let bars = [(1.0, 7.0), (4.5, 11.0), (8.0, 5.0)];
            let mut shapes: Vec<(f32, f32, f32, f32)> = Vec::new();
            match st {
                Style::BarsHighest => {
                    shapes.extend(bars.iter().map(|(bx, h)| r(*bx, 14.0 - h, 2.0, *h)));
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
                    shapes.extend(bars.iter().map(|(bx, h)| r(*bx, 14.0 - h, 2.0, *h)));
                    shapes.push(r(11.0, 4.5, 4.0, 2.0));
                    shapes.push(r(11.0, 9.5, 4.0, 2.0));
                }
            }
            for (sx, sy, w, h) in shapes {
                canvas.fill_round_rect(sx, sy, w, h, 0.0, ink);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<Item> {
        let choices = vec![
            Item::command("Semibold", Icon::Weight(TextWeight::Semibold), true, 1),
            Item::command("Regular", Icon::Weight(TextWeight::Regular), false, 2),
            Item::command("Bold", Icon::Weight(TextWeight::Bold), false, 3),
        ];
        vec![
            Item::submenu("Style", Icon::Style(Style::BarsHighest), vec![]),
            Item::submenu("Text weight", Icon::Glyph("\u{E8D2}"), choices),
            Item::command("Start with Windows", Icon::Glyph("\u{E7E8}"), true, 4),
            Item::separator(),
            Item::command("Exit", Icon::Glyph("\u{E8BB}"), false, 5),
        ]
    }

    fn offscreen(scale: f32) -> Menu {
        Menu { levels: Vec::new(), scale, dark: true, owner: HWND::default(), offscreen: true }
    }

    #[test]
    fn rows_follow_windows_11_flyout_sizes() {
        let mut m = offscreen(1.25);
        m.open(sample(), Anchor::Point(POINT { x: 500, y: 500 }), false).unwrap();
        let tops = m.row_tops(0);
        assert_eq!(tops[1] - tops[0], px(ROW + ROW_GAP, 1.25)); // 34 logical = 42-43 px at 125 %
        assert_eq!(m.levels[0].rect.bottom, 500 - px(4.0, 1.25)); // just above the mouse
    }

    #[test]
    fn submenu_opens_beside_its_row() {
        let mut m = offscreen(1.0);
        m.open(sample(), Anchor::Point(POINT { x: 500, y: 900 }), false).unwrap();
        m.open_submenu(0, 1, true);
        assert_eq!(m.levels.len(), 2);
        assert_eq!(m.levels[1].hover, Some(0));
        assert!(m.levels[1].rect.left >= m.levels[0].rect.right - 4);
        assert!(m.levels[1].checks);
    }

    #[test]
    fn keys_skip_separators_and_choose() {
        let mut m = offscreen(1.0);
        m.open(sample(), Anchor::Point(POINT { x: 500, y: 900 }), false).unwrap();
        m.set_hover(0, Some(2));
        assert!(matches!(m.key(VK_DOWN), Key::Handled));
        assert_eq!(m.levels[0].hover, Some(4)); // past the separator to Exit
        assert!(matches!(m.key(VK_RETURN), Key::Choose(5)));
        assert!(matches!(m.key(VK_ESCAPE), Key::Close));
    }

    /// Writes what the menu looks like to %TEMP%, over a dark background: `cargo test preview -- --ignored`.
    #[test]
    #[ignore]
    fn preview() {
        let mut m = offscreen(1.25);
        m.open(sample(), Anchor::Point(POINT { x: 500, y: 900 }), false).unwrap();
        m.open_submenu(0, 1, true);
        m.set_hover(0, Some(1));
        for (i, level) in m.levels.iter().enumerate() {
            let (w, h) = (level.rect.width() + 2 * px(SHADOW, 1.25), level.rect.height() + 2 * px(SHADOW, 1.25));
            let path = std::env::temp_dir().join(format!("wvtb-menu-{i}.bmp"));
            write_bmp(&path, w, h, level.canvas.pixels());
        }
    }

    /// Premultiplied pixels over a dark grey, as a plain 24-bit BMP.
    fn write_bmp(path: &std::path::Path, w: i32, h: i32, px: &[u8]) {
        let row = ((w * 3 + 3) / 4) * 4;
        let size = 54 + row * h;
        let mut f = Vec::with_capacity(size as usize);
        f.extend_from_slice(b"BM");
        f.extend_from_slice(&(size as u32).to_le_bytes());
        f.extend_from_slice(&[0; 4]);
        f.extend_from_slice(&54u32.to_le_bytes());
        f.extend_from_slice(&40u32.to_le_bytes());
        f.extend_from_slice(&w.to_le_bytes());
        f.extend_from_slice(&h.to_le_bytes());
        f.extend_from_slice(&1u16.to_le_bytes());
        f.extend_from_slice(&24u16.to_le_bytes());
        f.extend_from_slice(&[0; 24]);
        for y in (0..h).rev() {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                let a = px[i + 3] as u32;
                for c in 0..3 {
                    f.push((px[i + c] as u32 + 60 * (255 - a) / 255).min(255) as u8);
                }
            }
            f.extend(std::iter::repeat(0).take((row - w * 3) as usize));
        }
        std::fs::write(path, f).unwrap();
    }
}
