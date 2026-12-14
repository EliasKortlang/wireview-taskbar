//! A popup menu drawn like Windows 11's own flyout menus (the ones on the taskbar and tray icons):
//! 14 px text, 32 px rows, 16 px icons, rounded corners, a soft shadow, rounded hover highlights,
//! submenus that open on hover, and arrow keys, Enter and Esc.

use crate::model::{px, Rect, Rgb, Style, TextWeight, WHITE};
use crate::render::{color, Align, Canvas, ICON_FONT, TEXT_FONT};
use crate::win;
use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Controls::MARGINS;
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
const CHEVRON: f32 = 12.0;
const CHEVRON_GAP: f32 = 24.0;
const MIN_WIDTH: f32 = 96.0;
const HIGHLIGHT_RADIUS: f32 = 4.0;
const HIGHLIGHT_INSET_V: f32 = 2.0;

const GLYPH_CHECK: &str = "\u{E73E}";
const GLYPH_CHEVRON: &str = "\u{E76C}";

/// Windows 11 colors for content on a flyout (the background itself is Windows' acrylic).
struct Colors {
    /// Windows 11's acrylic for flyouts is a nearly opaque tint over the blurred backdrop.
    tint: D2D1_COLOR_F,
    text: D2D1_COLOR_F,
    hover: D2D1_COLOR_F,
    separator: D2D1_COLOR_F,
}

fn colors(dark: bool) -> Colors {
    if dark {
        Colors { tint: color(Rgb(44, 44, 44), 0.96), text: color(WHITE, 1.0), hover: color(WHITE, 0.0605), separator: color(WHITE, 0.0837) }
    } else {
        Colors { tint: color(Rgb(252, 252, 252), 0.85), text: color(Rgb(0, 0, 0), 0.894), hover: color(Rgb(0, 0, 0), 0.0373), separator: color(Rgb(0, 0, 0), 0.0803) }
    }
}

struct Level {
    items: Vec<Item>,
    hwnd: HWND,
    canvas: Canvas,
    /// The menu on screen.
    rect: Rect,
    hover: Option<usize>,
    /// Submenus list choices: they get a check column before the icons.
    checks: bool,
    /// For a submenu: the row of the parent menu it belongs to.
    parent_row: Option<usize>,
}

/// What resting on a row does, after the short pause Windows menus have.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Settle {
    /// Open this row's submenu.
    Open(usize, usize),
    /// Close the submenus below this menu.
    Close(usize),
}

const SETTLE_TIMER: usize = 1;

/// How long the mouse must rest on a row before its submenu opens, as set in Windows.
fn settle_delay() -> u32 {
    let mut ms: u32 = 400;
    unsafe {
        let _ = SystemParametersInfoW(SPI_GETMENUSHOWDELAY, 0, Some(&mut ms as *mut u32 as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
    }
    ms.min(400)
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
fn system_look(hwnd: HWND, dark: bool) {
    unsafe {
        let dark_mode: i32 = dark as i32;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark_mode as *const _ as *const _, 4);
        let corners = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &corners as *const _ as *const _, 4);
        let backdrop = DWMSBT_TRANSIENTWINDOW;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, &backdrop as *const _ as *const _, 4);
        let margins = MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
        if dark {
            let edge: u32 = 0x0014_1414; // the dark edge Windows' own dark menus have
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, &edge as *const _ as *const _, 4);
        }
    }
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
    let delay = settle_delay();
    let mut pending: Option<Settle> = None;
    loop {
        unsafe {
            if !GetMessageW(&mut msg, None, 0, 0).as_bool() {
                PostQuitMessage(msg.wParam.0 as i32);
                break;
            }
        }
        match msg.message {
            WM_MOUSEMOVE => {
                let next = menu.hover(menu.hit());
                if next != pending {
                    pending = next;
                    unsafe {
                        if pending.is_some() {
                            SetTimer(root, SETTLE_TIMER, delay, None);
                        } else {
                            let _ = KillTimer(root, SETTLE_TIMER);
                        }
                    }
                }
            }
            WM_TIMER if msg.hwnd == root && msg.wParam.0 == SETTLE_TIMER => {
                unsafe {
                    let _ = KillTimer(root, SETTLE_TIMER);
                }
                if let Some(s) = pending.take() {
                    menu.settle(s);
                }
            }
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
    /// Logical to device pixels, rounded like Windows' own layout (halves go to the even neighbour).
    fn u(&self, v: f32) -> f32 {
        (v * self.scale).round_ties_even()
    }

    fn row_height(&self, item: &Item) -> f32 {
        match item.action {
            Action::Separator => self.u(SEPARATOR),
            _ => self.u(ROW),
        }
    }

    /// Space above the first row; the space below the last is one pixel less, as in Windows.
    fn pad_top(&self) -> f32 {
        ((BORDER + PAD_V) * self.scale).round()
    }

    fn pad_bottom(&self) -> f32 {
        ((BORDER + PAD_V) * self.scale).floor()
    }

    fn icon_left(&self, checks: bool) -> f32 {
        self.u(BORDER) + self.u(INSET) + self.u(SIDE) + if checks { self.u(ICON) + self.u(ICON_GAP) } else { 0.0 }
    }

    fn text_left(&self, checks: bool) -> f32 {
        self.icon_left(checks) + self.u(ICON) + self.u(ICON_GAP)
    }

    fn open(&mut self, items: Vec<Item>, anchor: Anchor, checks: bool) -> Option<()> {
        let mut canvas = Canvas::new().ok()?;
        let font = FONT * self.scale;
        let text_w = items.iter().map(|i| canvas.measure(&i.label, TEXT_FONT, 400, font).0).fold(0.0, f32::max);
        let has_submenu = items.iter().any(|i| matches!(i.action, Action::Submenu(_)));
        let has_right_check = !checks && items.iter().any(|i| matches!(i.action, Action::Command(_)));
        let right = self.u(SIDE) + self.u(INSET) + self.u(BORDER)
            + if has_submenu || has_right_check { self.u(CHEVRON) + self.u(CHEVRON_GAP) } else { 0.0 };
        let box_w = (self.text_left(checks) + text_w + right).max(self.u(MIN_WIDTH)).ceil() as i32;
        let rows: f32 = items.iter().map(|i| i.action_height(self)).sum();
        let box_h = (self.pad_top() + rows + self.pad_bottom()) as i32;

        let screen = win::monitor_rect(win::monitor_of(self.owner), false).unwrap_or(Rect { left: 0, top: 0, right: 4000, bottom: 4000 });
        let work = win::monitor_rect(win::monitor_of(self.owner), true).unwrap_or(screen);
        let margin = px(SCREEN_GAP, self.scale);
        // Like the taskbar's own menus: centred on the mouse, just above the taskbar.
        let (mut x, mut y) = match anchor {
            Anchor::Point(p) => (p.x - box_w / 2, p.y.min(work.bottom) - margin - box_h),
            Anchor::Beside(parent, row_top) => (parent.right - px(2.0, self.scale), row_top - self.pad_top() as i32),
        };
        if x + box_w > screen.right - margin {
            x = match anchor {
                Anchor::Beside(parent, _) => parent.left - box_w + px(2.0, self.scale),
                Anchor::Point(_) => screen.right - margin - box_w,
            };
        }
        x = x.max(screen.left + margin);
        y = y.min(work.bottom - margin - box_h).max(screen.top + margin);

        let hwnd = if self.offscreen {
            HWND::default()
        } else {
            unsafe {
                let hwnd = CreateWindowExW(
                    WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                    w!("WireViewTaskbarMenu"),
                    w!(""),
                    WS_POPUP,
                    x,
                    y,
                    box_w,
                    box_h,
                    self.owner,
                    None,
                    GetModuleHandleW(None).unwrap_or_default(),
                    None,
                )
                .ok()?;
                system_look(hwnd, self.dark);
                SendMessageW(hwnd, WM_NCACTIVATE, WPARAM(1), LPARAM(0));
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, canvas.dc().0 as isize);
                hwnd
            }
        };
        self.levels.push(Level { items, hwnd, canvas, rect: Rect { left: x, top: y, right: x + box_w, bottom: y + box_h }, hover: None, checks, parent_row: None });
        let index = self.levels.len() - 1;
        self.draw(index);
        if !self.offscreen {
            unsafe {
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                let _ = UpdateWindow(hwnd);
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

    /// Each row's top, relative to the menu.
    fn row_offsets(&self, level: usize) -> Vec<i32> {
        let mut y = self.pad_top();
        self.levels[level]
            .items
            .iter()
            .map(|item| {
                let top = y;
                y += self.row_height(item);
                top as i32
            })
            .collect()
    }

    /// Each row's top on screen.
    fn row_tops(&self, level: usize) -> Vec<i32> {
        let base = self.levels[level].rect.top;
        self.row_offsets(level).into_iter().map(|t| base + t).collect()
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

    /// The mouse is over a row (or no row). Highlights it and says what should happen if it rests there.
    fn hover(&mut self, hit: Option<(usize, usize)>) -> Option<Settle> {
        let Some((level, index)) = hit else {
            // Off the menus: an open submenu keeps its parent row highlighted; otherwise clear it.
            if self.levels.len() == 1 {
                self.set_hover(0, None);
            }
            return None;
        };
        if let Some(row) = self.levels[level].parent_row {
            self.set_hover(level - 1, Some(row)); // back in a submenu: its row lights up again
        }
        self.set_hover(level, Some(index));
        let open_child = if self.levels.len() > level + 1 { self.levels[level + 1].parent_row } else { None };
        if open_child == Some(index) {
            return None; // this row's submenu is already open
        }
        if matches!(self.levels[level].items[index].action, Action::Submenu(_)) {
            Some(Settle::Open(level, index))
        } else if open_child.is_some() {
            Some(Settle::Close(level))
        } else {
            None
        }
    }

    fn settle(&mut self, s: Settle) {
        match s {
            Settle::Open(level, index) if level < self.levels.len() && self.levels[level].hover == Some(index) => {
                self.open_submenu(level, index, false)
            }
            Settle::Close(level) if level < self.levels.len() => self.close_from(level + 1),
            _ => {}
        }
    }

    fn open_submenu(&mut self, level: usize, index: usize, select_first: bool) {
        let Action::Submenu(items) = self.levels[level].items[index].action.clone() else { return };
        self.close_from(level + 1);
        self.set_hover(level, Some(index));
        let row_top = self.row_tops(level)[index];
        let parent = self.levels[level].rect;
        if self.open(items, Anchor::Beside(parent, row_top), true).is_some() {
            let last = self.levels.len() - 1;
            self.levels[last].parent_row = Some(index);
        }
        if select_first && self.levels.len() == level + 2 {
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

    /// Draws the menu's content on a transparent picture; Windows' acrylic shows through around it.
    fn draw(&mut self, level: usize) {
        let c = colors(self.dark);
        let scale = self.scale;
        let tops: Vec<f32> = self.row_offsets(level).into_iter().map(|t| t as f32).collect();
        let heights: Vec<f32> = self.levels[level].items.iter().map(|i| self.row_height(i)).collect();
        let checks = self.levels[level].checks;
        let (icon_left, text_left) = (self.icon_left(checks), self.text_left(checks));
        let (inset, side, icon, chevron) = (self.u(INSET), self.u(SIDE), self.u(ICON), self.u(CHEVRON));
        let (radius, inset_v) = (self.u(HIGHLIGHT_RADIUS), self.u(HIGHLIGHT_INSET_V));
        let font = FONT * scale;
        let l = &mut self.levels[level];
        let (w, h) = (l.rect.width(), l.rect.height());
        let canvas = &mut l.canvas;
        if canvas.begin(w, h, D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }).is_err() {
            return;
        }
        let (bw, ink) = (w as f32, c.text);
        canvas.fill_round_rect(0.0, 0.0, bw, h as f32, 0.0, c.tint);
        for (i, item) in l.items.iter().enumerate() {
            let (top, row_h) = (tops[i], heights[i]);
            if let Action::Separator = item.action {
                canvas.fill_round_rect(0.0, (top + row_h / 2.0).floor(), bw, 1.0, 0.0, c.separator);
                continue;
            }
            if l.hover == Some(i) {
                canvas.fill_round_rect(inset, top + inset_v, bw - 2.0 * inset, row_h - 2.0 * inset_v, radius, c.hover);
            }
            if checks && item.checked {
                canvas.text(GLYPH_CHECK, ICON_FONT, 400, 12.0 * scale, inset + side, top, icon, row_h, Align::Center, ink);
            }
            if let Some(ic) = &item.icon {
                draw_icon(canvas, ic, icon_left, top + ((row_h - icon) / 2.0).round(), icon, scale, ink);
            }
            canvas.text(&item.label, TEXT_FONT, 400, font, text_left, top, bw - text_left, row_h, Align::Left, ink);
            let right_x = bw - inset - side - chevron;
            if let Action::Submenu(_) = item.action {
                canvas.text(GLYPH_CHEVRON, ICON_FONT, 400, chevron, right_x, top, chevron, row_h, Align::Center, ink);
            } else if item.checked && !checks {
                // A toggle in a menu without a check column: the check goes on the right.
                canvas.text(GLYPH_CHECK, ICON_FONT, 400, 12.0 * scale, right_x - 2.0 * scale, top, 16.0 * scale, row_h, Align::Center, ink);
            }
        }
        if canvas.end().is_ok() && !l.hwnd.is_invalid() {
            unsafe {
                let dc = GetDC(l.hwnd);
                let _ = BitBlt(dc, 0, 0, w, h, canvas.dc(), 0, 0, SRCCOPY);
                ReleaseDC(l.hwnd, dc);
            }
        }
    }
}

impl Item {
    fn action_height(&self, menu: &Menu) -> f32 {
        menu.row_height(self)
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
        assert_eq!(tops[1] - tops[0], 40); // 32 logical rows, 40 px at 125 %, as on Windows' own menus
        assert_eq!(tops[0] - m.levels[0].rect.top, 4);
        let r = m.levels[0].rect;
        assert_eq!(r.bottom, 500 - 15); // 12 logical px above the mouse (the taskbar), as Windows does
        assert!((r.left + r.right) / 2 - 500 <= 1); // centred on the mouse
        assert_eq!(r.height(), 4 * 40 + 4 + 4 + 3); // four rows, a separator, the padding
    }

    #[test]
    fn submenu_opens_beside_its_row() {
        let mut m = offscreen(1.0);
        m.open(sample(), Anchor::Point(POINT { x: 500, y: 900 }), false).unwrap();
        m.open_submenu(0, 1, true);
        assert_eq!(m.levels.len(), 2);
        assert_eq!(m.levels[1].hover, Some(0));
        assert!(m.levels[1].rect.left >= m.levels[0].rect.right - 4);
        assert_eq!(m.levels[1].rect.top, m.row_tops(0)[1] - m.pad_top() as i32); // first choice lines up with its row
        assert!(m.levels[1].checks);
    }

    #[test]
    fn hovering_switches_between_submenus() {
        let mut m = offscreen(1.0);
        m.open(sample(), Anchor::Point(POINT { x: 500, y: 900 }), false).unwrap();
        let rest = |m: &mut Menu, level, index| {
            if let Some(s) = m.hover(Some((level, index))) {
                m.settle(s);
            }
        };
        rest(&mut m, 0, 1); // Text weight
        assert_eq!(m.levels.len(), 2);
        assert_eq!(m.levels[1].items.len(), 3);
        rest(&mut m, 0, 0); // Style: its submenu replaces Text weight's
        assert_eq!(m.levels.len(), 2);
        assert_eq!(m.levels[1].items.len(), 0);
        rest(&mut m, 0, 2); // Start with Windows: no submenu
        assert_eq!(m.levels.len(), 1);
    }

    #[test]
    fn passing_over_a_row_does_not_open_it() {
        let mut m = offscreen(1.0);
        m.open(sample(), Anchor::Point(POINT { x: 500, y: 900 }), false).unwrap();
        if let Some(s) = m.hover(Some((0, 1))) {
            m.settle(s);
        }
        // Heading into the open submenu crosses Style; when the mouse arrives in the submenu,
        // the pending switch to Style is dropped.
        let crossing = m.hover(Some((0, 0)));
        assert!(crossing.is_some());
        assert_eq!(m.hover(Some((1, 0))), None);
        assert_eq!(m.levels[0].hover, Some(1)); // its row lights up again
        assert_eq!(m.levels.len(), 2);
        assert_eq!(m.levels[1].items.len(), 3);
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
            let (w, h) = (level.rect.width(), level.rect.height());
            let path = std::env::temp_dir().join(format!("wvtb-menu-{i}.bmp"));
            write_bmp(&path, w, h, level.canvas.pixels());
        }
    }

    /// Premultiplied pixels over the dark acrylic's average grey (45), as a plain 24-bit BMP.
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
                    f.push((px[i + c] as u32 + 45 * (255 - a) / 255).min(255) as u8);
                }
            }
            f.extend(std::iter::repeat(0).take((row - w * 3) as usize));
        }
        std::fs::write(path, f).unwrap();
    }
}
