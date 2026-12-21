//! A popup menu drawn like Windows 11's own taskbar menus, measured against them pixel by pixel:
//! acrylic background, 14 px text, 40 px rows at 125 %, 16 px icons, rounded hover highlights, the
//! dark edge, centred on the mouse above the taskbar. Arrow keys, Enter and Esc work.

use crate::model::{px, Rect, Rgb, Theme, WHITE};
use crate::ui::render::{color, Align, Canvas, ICON_FONT, TEXT_FONT};
use crate::system::win;
use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, PartialEq)]
pub enum Action {
    Command(u32),
    Separator,
}

#[derive(Clone)]
pub struct Item {
    pub label: String,
    /// A Segoe Fluent Icons glyph.
    pub icon: Option<&'static str>,
    pub action: Action,
    /// The current choice in a list, marked like Windows 11's drop-down lists.
    pub selected: bool,
}

impl Item {
    pub fn command(label: &str, icon: &'static str, id: u32) -> Item {
        Item { label: label.into(), icon: Some(icon), action: Action::Command(id), selected: false }
    }
    pub fn choice(label: &str, id: u32, selected: bool) -> Item {
        Item { label: label.into(), icon: None, action: Action::Command(id), selected }
    }
    pub fn separator() -> Item {
        Item { label: String::new(), icon: None, action: Action::Separator, selected: false }
    }
}

/// Where a menu opens: centred above the mouse (the widget's menu), or under a drop-down button.
#[derive(Clone, Copy)]
pub enum Place {
    Cursor(POINT),
    Below(Rect),
}

// Windows 11 flyout geometry in logical pixels, measured on the system's own menus (clock, jump lists).
const BORDER: f32 = 1.0;
const PAD_V: f32 = 2.0; // between the border and the first and last row
const SCREEN_GAP: f32 = 12.0; // between the menu and the taskbar or the screen's side
const INSET: f32 = 4.0; // the hover highlight is inset from the menu's sides
const ROW: f32 = 32.0;
const SEPARATOR: f32 = 3.0; // a 1 px line with 1 px space above and below
const SIDE: f32 = 11.0; // padding inside a row
const ICON: f32 = 16.0;
const ICON_GAP: f32 = 12.0;
const FONT: f32 = 14.0;
const END_GAP: f32 = 24.0; // after the longest label
const MIN_WIDTH: f32 = 96.0;
const HIGHLIGHT_RADIUS: f32 = 4.0;
const HIGHLIGHT_INSET_V: f32 = 2.0;

/// Windows 11 colors for content on a flyout (the background itself is Windows' acrylic).
struct Colors {
    /// Windows 11's acrylic for flyouts is a nearly opaque tint over the blurred backdrop.
    tint: D2D1_COLOR_F,
    text: D2D1_COLOR_F,
    hover: D2D1_COLOR_F,
    /// The words on the row under the mouse.
    hover_text: D2D1_COLOR_F,
    separator: D2D1_COLOR_F,
}

fn colors(theme: Theme) -> Colors {
    if let Some(c) = theme.contrast {
        let solid = |rgb| color(rgb, 1.0);
        Colors { tint: solid(c.window), text: solid(c.text), hover: solid(c.highlight), hover_text: solid(c.highlight_text), separator: solid(c.text) }
    } else if theme.dark {
        Colors { tint: color(Rgb(44, 44, 44), 0.96), text: color(WHITE, 1.0), hover: color(WHITE, 0.0605), hover_text: color(WHITE, 1.0), separator: color(WHITE, 0.0837) }
    } else {
        Colors {
            tint: color(Rgb(252, 252, 252), 0.85),
            text: color(Rgb(0, 0, 0), 0.894),
            hover: color(Rgb(0, 0, 0), 0.0373),
            hover_text: color(Rgb(0, 0, 0), 0.894),
            separator: color(Rgb(0, 0, 0), 0.0803),
        }
    }
}

struct Menu {
    items: Vec<Item>,
    hwnd: HWND,
    canvas: Canvas,
    /// The menu on screen.
    rect: Rect,
    hover: Option<usize>,
    scale: f32,
    theme: Theme,
}

pub fn register() {
    unsafe {
        let class = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DROPSHADOW,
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
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_ERASEBKGND => LRESULT(1),
        // Windows only shows the acrylic on active windows; the menu never takes focus, so it
        // always reports itself as active.
        WM_NCACTIVATE => DefWindowProcW(hwnd, msg, WPARAM(1), lparam),
        WM_PAINT => {
            // The finished picture sits in a memory DC whose handle is stored with the window.
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            let source = HDC(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut _);
            if !source.is_invalid() {
                let mut r = RECT::default();
                let _ = GetClientRect(hwnd, &mut r);
                let _ = BitBlt(dc, 0, 0, r.right, r.bottom, source, 0, 0, SRCCOPY);
            }
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Asks Windows to draw the menu's background, edge, corners and shadow the way it draws its own
/// flyouts: acrylic, rounded, in the taskbar's light or dark mode.
pub(crate) fn system_look(hwnd: HWND, theme: Theme) {
    unsafe {
        let dark_mode: i32 = theme.dark as i32;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark_mode as *const _ as *const _, 4);
        let corners = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &corners as *const _ as *const _, 4);
        let backdrop = DWMSBT_TRANSIENTWINDOW;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, &backdrop as *const _ as *const _, 4);
        let margins = MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
        let edge: u32 = match theme.contrast {
            Some(c) => c.text.0 as u32 | (c.text.1 as u32) << 8 | (c.text.2 as u32) << 16,
            None if theme.dark => 0x0014_1414, // the dark edge Windows' own dark menus have
            None => 0xFFFF_FFFF,               // Windows' own choice
        };
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, &edge as *const _ as *const _, 4);
    }
}

/// Shows the menu centred above the mouse and waits for a choice. Returns the chosen command.
/// The menu only gets the keyboard if `owner` is the foreground window; the mouse always works.
/// `previous`: the window that was active before; it may take the keyboard back without closing the menu.
pub fn track(owner: HWND, items: Vec<Item>, scale: f32, theme: Theme, previous: HWND) -> Option<u32> {
    let mut cursor = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut cursor);
    }
    run(owner, items, scale, theme, Place::Cursor(cursor), previous)
}

/// A drop-down list under `button` (on screen), starting on the selected item. Returns the chosen id.
pub fn track_list(owner: HWND, items: Vec<Item>, scale: f32, theme: Theme, button: Rect) -> Option<u32> {
    run(owner, items, scale, theme, Place::Below(button), HWND::default())
}

thread_local! {
    static SHOWN: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
}

/// The menu or list that is open now, if any.
pub fn current() -> Option<HWND> {
    let h = HWND(SHOWN.get() as *mut _);
    (!h.is_invalid()).then_some(h)
}

/// Whether another window took the keyboard (Alt+Tab, the Windows key, another app): then the menu
/// closes. The window that was active before doesn't count: a full-screen video player such as Plex
/// takes it back by itself.
fn lost_to_another_window(fg: HWND, ours: &[HWND], previous: HWND) -> bool {
    !fg.is_invalid() && !ours.contains(&fg) && fg != previous
}

/// Whether a mouse button went down outside the menu; one already held when it opened doesn't count.
fn pressed_outside(was_down: bool, down: bool, inside: bool) -> bool {
    down && !was_down && !inside
}

fn any_button_down() -> bool {
    [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON].iter().any(|&k| unsafe { GetAsyncKeyState(k.0 as i32) } as u16 & 0x8000 != 0)
}

const TIMER_WATCH: usize = 1;

fn run(owner: HWND, items: Vec<Item>, scale: f32, theme: Theme, place: Place, previous: HWND) -> Option<u32> {
    let screen = win::monitor_rect(win::monitor_of(owner), false)?;
    let work = win::monitor_rect(win::monitor_of(owner), true).unwrap_or(screen);
    let mut menu = Menu::new(items, scale, theme, place, screen, work)?;
    menu.show(owner)?;
    let root = menu.hwnd;
    SHOWN.set(root.0 as isize);
    unsafe {
        SetCapture(root);
        // Clicks elsewhere only reach the menu while it has the mouse; this also sees them without.
        SetTimer(root, TIMER_WATCH, 30, None);
    }
    let mut held = any_button_down();
    let mut chosen = None;
    let mut msg = MSG::default();
    let start_fg = unsafe { GetForegroundWindow() };
    let mut mouse = cursor_pos();
    loop {
        unsafe {
            if !GetMessageW(&mut msg, None, 0, 0).as_bool() {
                PostQuitMessage(msg.wParam.0 as i32);
                break;
            }
        }
        match msg.message {
            WM_MOUSEMOVE => {
                // Windows also sends this when only the menu appeared: then the keyboard's row stays.
                let now = cursor_pos();
                if now != mouse {
                    mouse = now;
                    let hit = menu.hit(now);
                    menu.set_hover(hit);
                }
            }
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_NCLBUTTONDOWN | WM_NCRBUTTONDOWN => {
                if !menu.rect.contains(cursor_pos()) {
                    break; // a click outside closes the menu
                }
            }
            WM_LBUTTONUP | WM_RBUTTONUP => {
                if let Some(Action::Command(id)) = menu.hit(cursor_pos()).map(|i| menu.items[i].action.clone()) {
                    chosen = Some(id);
                    break;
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
            WM_TIMER if msg.hwnd == root && msg.wParam.0 == TIMER_WATCH => {
                let down = any_button_down();
                if pressed_outside(held, down, menu.rect.contains(cursor_pos())) {
                    break;
                }
                held = down;
            }
            WM_KEYUP | WM_SYSKEYUP | WM_CHAR | WM_SYSCHAR => {}
            _ => unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            },
        }
        // Lost the keyboard to another window (Alt+Tab, Win key, another app): close. Losing only the
        // mouse doesn't close it: the timer above still sees a click elsewhere.
        let fg = unsafe { GetForegroundWindow() };
        if lost_to_another_window(fg, &[start_fg, owner, root], previous) {
            break;
        }
    }
    unsafe {
        let _ = KillTimer(root, TIMER_WATCH);
        let _ = ReleaseCapture();
        let _ = DestroyWindow(root);
    }
    SHOWN.set(0);
    chosen
}

fn cursor_pos() -> POINT {
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    p
}

impl Rect {
    fn contains(&self, p: POINT) -> bool {
        p.x >= self.left && p.x < self.right && p.y >= self.top && p.y < self.bottom
    }
}

enum Key {
    Handled,
    Close,
    Choose(u32),
}

impl Menu {
    /// Logical to device pixels, rounded like Windows' own layout (halves go to the even neighbour).
    fn u(scale: f32, v: f32) -> f32 {
        (v * scale).round_ties_even()
    }

    fn row_height(scale: f32, item: &Item) -> f32 {
        match item.action {
            Action::Separator => Self::u(scale, SEPARATOR),
            _ => Self::u(scale, ROW),
        }
    }

    /// Space above the first row; the space below the last is one pixel less, as in Windows.
    fn pad_top(scale: f32) -> f32 {
        ((BORDER + PAD_V) * scale).round()
    }

    fn pad_bottom(scale: f32) -> f32 {
        ((BORDER + PAD_V) * scale).floor()
    }

    fn icon_left(scale: f32) -> f32 {
        Self::u(scale, BORDER) + Self::u(scale, INSET) + Self::u(scale, SIDE)
    }

    fn text_left(scale: f32) -> f32 {
        Self::icon_left(scale) + Self::u(scale, ICON) + Self::u(scale, ICON_GAP)
    }

    /// A list without icons has no icon column.
    fn text_left_for(scale: f32, items: &[Item]) -> f32 {
        if items.iter().any(|i| i.icon.is_some()) { Self::text_left(scale) } else { Self::icon_left(scale) }
    }

    /// Lays the menu out: centred on the mouse just above the taskbar, or under (or else above) a
    /// drop-down button; always kept on the screen.
    fn new(items: Vec<Item>, scale: f32, theme: Theme, place: Place, screen: Rect, work: Rect) -> Option<Menu> {
        let mut canvas = Canvas::new().ok()?;
        let u = |v: f32| Self::u(scale, v);
        let text_w = items.iter().map(|i| canvas.measure(&i.label, TEXT_FONT, 400, FONT * scale).0).fold(0.0, f32::max);
        let right = u(SIDE) + u(INSET) + u(BORDER) + u(END_GAP);
        let mut box_w = (Self::text_left_for(scale, &items) + text_w + right).max(u(MIN_WIDTH)).ceil() as i32;
        let rows: f32 = items.iter().map(|i| Self::row_height(scale, i)).sum();
        let box_h = (Self::pad_top(scale) + rows + Self::pad_bottom(scale)) as i32;
        let margin = px(SCREEN_GAP, scale);
        let (x, y) = match place {
            Place::Cursor(cursor) => (
                cursor.x - box_w / 2,
                (cursor.y.min(work.bottom) - margin - box_h).min(work.bottom - margin - box_h),
            ),
            Place::Below(button) => {
                box_w = box_w.max(button.width());
                let gap = px(4.0, scale);
                let below = button.bottom + gap;
                (button.left, if below + box_h <= work.bottom { below } else { button.top - gap - box_h })
            }
        };
        let x = x.min(screen.right - margin - box_w).max(screen.left + margin);
        let y = y.max(screen.top + margin);
        let hover = items.iter().position(|i| i.selected);
        Some(Menu { items, hwnd: HWND::default(), canvas, rect: Rect { left: x, top: y, right: x + box_w, bottom: y + box_h }, hover, scale, theme })
    }

    fn show(&mut self, owner: HWND) -> Option<()> {
        let r = self.rect;
        unsafe {
            self.hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                w!("WireViewTaskbarMenu"),
                w!(""),
                WS_POPUP,
                r.left,
                r.top,
                r.width(),
                r.height(),
                owner,
                None,
                GetModuleHandleW(None).unwrap_or_default(),
                None,
            )
            .ok()?;
            system_look(self.hwnd, self.theme);
            SendMessageW(self.hwnd, WM_NCACTIVATE, WPARAM(1), LPARAM(0));
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, self.canvas.dc().0 as isize);
        }
        self.draw();
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            let _ = UpdateWindow(self.hwnd);
        }
        Some(())
    }

    /// Each row's top, relative to the menu.
    fn row_offsets(&self) -> Vec<f32> {
        let mut y = Self::pad_top(self.scale);
        self.items
            .iter()
            .map(|item| {
                let top = y;
                y += Self::row_height(self.scale, item);
                top
            })
            .collect()
    }

    /// The row under a screen point (never a separator).
    fn hit(&self, p: POINT) -> Option<usize> {
        if !self.rect.contains(p) {
            return None;
        }
        let y = (p.y - self.rect.top) as f32;
        let tops = self.row_offsets();
        (0..self.items.len()).find(|&i| {
            y >= tops[i] && y < tops[i] + Self::row_height(self.scale, &self.items[i]) && self.items[i].action != Action::Separator
        })
    }

    fn set_hover(&mut self, hover: Option<usize>) {
        if self.hover != hover {
            self.hover = hover;
            self.draw();
        }
    }

    fn key(&mut self, key: VIRTUAL_KEY) -> Key {
        let count = self.items.len();
        let step = |from: Option<usize>, forward: bool, items: &[Item]| -> Option<usize> {
            let mut i = from.unwrap_or(if forward { count - 1 } else { 0 });
            for _ in 0..count {
                i = if forward { (i + 1) % count } else { (i + count - 1) % count };
                if items[i].action != Action::Separator {
                    return Some(i);
                }
            }
            None
        };
        match key {
            VK_DOWN | VK_UP => {
                let next = step(self.hover, key == VK_DOWN, &self.items);
                self.set_hover(next);
                Key::Handled
            }
            VK_RETURN | VK_SPACE => match self.hover.map(|i| self.items[i].action.clone()) {
                Some(Action::Command(id)) => Key::Choose(id),
                _ => Key::Handled,
            },
            VK_ESCAPE | VK_MENU | VK_F10 => Key::Close,
            _ => Key::Handled,
        }
    }

    /// Draws the menu's content on a transparent picture; Windows' acrylic shows through around it.
    fn draw(&mut self) {
        let c = colors(self.theme);
        let s = self.scale;
        let u = |v: f32| Self::u(s, v);
        let tops = self.row_offsets();
        let (w, h) = (self.rect.width(), self.rect.height());
        let (icon_left, text_left) = (Self::icon_left(s), Self::text_left_for(s, &self.items));
        let canvas = &mut self.canvas;
        if canvas.begin(w, h, D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }).is_err() {
            return;
        }
        let bw = w as f32;
        canvas.fill_round_rect(0.0, 0.0, bw, h as f32, 0.0, c.tint);
        for (i, item) in self.items.iter().enumerate() {
            let (top, row_h) = (tops[i], Self::row_height(s, item));
            if item.action == Action::Separator {
                canvas.fill_round_rect(0.0, (top + row_h / 2.0).floor(), bw, 1.0, 0.0, c.separator);
                continue;
            }
            // In a contrast theme only the row under the mouse is filled: the chosen one has its pill.
            let filled = self.hover == Some(i) || (item.selected && self.theme.contrast.is_none());
            let text = if self.hover == Some(i) { c.hover_text } else { c.text };
            let (inset, inset_v) = (u(INSET), u(HIGHLIGHT_INSET_V));
            if filled {
                canvas.fill_round_rect(inset, top + inset_v, bw - 2.0 * inset, row_h - 2.0 * inset_v, u(HIGHLIGHT_RADIUS), c.hover);
            }
            if item.selected {
                // The accent pill at the left of the chosen item.
                let pill_h = u(16.0);
                canvas.fill_round_rect(inset, top + ((row_h - pill_h) / 2.0).round(), u(3.0), pill_h, u(1.5), if self.hover == Some(i) && self.theme.contrast.is_some() { c.hover_text } else { color(self.theme.accent, 1.0) });
            }
            if let Some(glyph) = item.icon {
                let size = u(ICON);
                canvas.text(glyph, ICON_FONT, 400, size, icon_left, top + ((row_h - size) / 2.0).round(), size, size, Align::Center, text);
            }
            canvas.text(&item.label, TEXT_FONT, 400, FONT * s, text_left, top, bw - text_left, row_h, Align::Left, text);
        }
        if canvas.end().is_ok() && !self.hwnd.is_invalid() {
            unsafe {
                let dc = GetDC(self.hwnd);
                let _ = BitBlt(dc, 0, 0, w, h, canvas.dc(), 0, 0, SRCCOPY);
                ReleaseDC(self.hwnd, dc);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<Item> {
        vec![
            Item::command("Settings", "\u{E713}", 1),
            Item::command("Check for updates", "\u{E895}", 2),
            Item::separator(),
            Item::command("Exit", "\u{E8BB}", 3),
        ]
    }

    const DARK: Theme = Theme { dark: true, accent: crate::model::BLUE, contrast: None };

    fn h(n: isize) -> HWND {
        HWND(n as *mut _)
    }

    #[test]
    fn stays_open_when_the_window_from_before_takes_the_keyboard_back() {
        // A full-screen video player such as Plex takes it back by itself; the menu must not close.
        assert!(!lost_to_another_window(h(5), &[h(1), h(2)], h(5)));
        assert!(!lost_to_another_window(h(1), &[h(1), h(2)], h(5)));
        assert!(!lost_to_another_window(HWND::default(), &[h(1), h(2)], h(5))); // between two windows
        assert!(lost_to_another_window(h(9), &[h(1), h(2)], h(5))); // Alt+Tab, the Windows key
    }

    #[test]
    fn closes_on_a_new_press_outside_only() {
        assert!(pressed_outside(false, true, false));
        assert!(!pressed_outside(false, true, true)); // on the menu itself
        assert!(!pressed_outside(true, true, false)); // still held from opening it
        assert!(!pressed_outside(false, false, false));
    }
    const SCREEN: Rect = Rect { left: 0, top: 0, right: 2560, bottom: 1440 };
    const WORK: Rect = Rect { left: 0, top: 0, right: 2560, bottom: 1380 };

    fn at(x: i32, y: i32, scale: f32) -> Menu {
        Menu::new(sample(), scale, DARK, Place::Cursor(POINT { x, y }), SCREEN, WORK).unwrap()
    }

    fn list() -> Vec<Item> {
        vec![Item::choice("English", 1, false), Item::choice("Nederlands", 2, true), Item::choice("Deutsch", 3, false)]
    }

    #[test]
    fn a_list_opens_under_its_button_at_least_as_wide() {
        let button = Rect { left: 1000, top: 300, right: 1300, bottom: 340 };
        let m = Menu::new(list(), 1.0, DARK, Place::Below(button), SCREEN, WORK).unwrap();
        assert_eq!(m.rect.left, 1000);
        assert_eq!(m.rect.top, 344);
        assert!(m.rect.width() >= 300);
        assert_eq!(m.hover, Some(1)); // starts on the chosen item
        assert_eq!(Menu::text_left_for(1.0, &m.items), Menu::icon_left(1.0)); // no icons: no icon column
    }

    #[test]
    fn a_list_near_the_bottom_opens_above_its_button() {
        let button = Rect { left: 1000, top: 1330, right: 1300, bottom: 1370 };
        let m = Menu::new(list(), 1.0, DARK, Place::Below(button), SCREEN, WORK).unwrap();
        assert_eq!(m.rect.bottom, 1326);
    }

    #[test]
    fn rows_follow_windows_11_flyout_sizes() {
        let m = at(1200, 1410, 1.25);
        let tops = m.row_offsets();
        assert_eq!(tops[0], 4.0);
        assert_eq!(tops[1] - tops[0], 40.0); // 32 logical rows, 40 px at 125 %, as on Windows' own menus
        assert_eq!(Menu::text_left(1.25), 55.0);
        assert_eq!(m.rect.height(), 3 * 40 + 4 + 4 + 3);
    }

    #[test]
    fn opens_centred_above_the_taskbar_and_stays_on_screen() {
        let m = at(1200, 1410, 1.25);
        assert_eq!(m.rect.bottom, 1380 - 15);
        assert!(((m.rect.left + m.rect.right) / 2 - 1200).abs() <= 1);
        let edge = at(2555, 1410, 1.25);
        assert_eq!(edge.rect.right, 2560 - 15);
    }

    #[test]
    fn hover_skips_the_separator() {
        let m = at(1200, 1410, 1.0);
        let r = m.rect;
        let tops = m.row_offsets();
        let p = |y: f32| POINT { x: r.left + 20, y: r.top + y as i32 };
        assert_eq!(m.hit(p(tops[1] + 5.0)), Some(1));
        assert_eq!(m.hit(p(tops[2] + 1.0)), None); // the separator
        assert_eq!(m.hit(POINT { x: r.right + 5, y: r.top + 10 }), None);
    }

    #[test]
    fn keys_skip_separators_and_choose() {
        let mut m = at(1200, 1410, 1.0);
        m.set_hover(Some(1));
        assert!(matches!(m.key(VK_DOWN), Key::Handled));
        assert_eq!(m.hover, Some(3)); // past the separator to Exit
        assert!(matches!(m.key(VK_RETURN), Key::Choose(3)));
        assert!(matches!(m.key(VK_ESCAPE), Key::Close));
    }
}
