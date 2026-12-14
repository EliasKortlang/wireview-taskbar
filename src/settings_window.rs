//! The settings window, laid out like Windows 11 Settings: cards on Mica, in light or dark mode with the
//! accent color. Every change applies at once; there is no OK button.

use crate::model::*;
use crate::render::{color, Align, Canvas, ICON_FONT, TEXT_FONT};
use crate::settings::{autostart_enabled, set_autostart, Settings};
use crate::setup::palette;
use crate::widget::{paint, with_app};
use crate::win;
use std::cell::RefCell;
use windows::core::{w, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

// Layout, logical pixels.
const WIDTH: f32 = 640.0;
const PAD: f32 = 24.0;
const CARD_PAD: f32 = 16.0;
const CARD_GAP: f32 = 4.0; // between cards in a group, as in Windows Settings
const SECTION_GAP: f32 = 28.0;
const HEADING: f32 = 20.0; // a group's heading line, with 8 px below it
const CARD_RADIUS: f32 = 4.0;
const TILE_W: f32 = 104.0;
const TILE_H: f32 = 52.0;
const TILE_GAP: f32 = 8.0;
const FONT: f32 = 14.0;
const SMALL: f32 = 12.0;
const INFO_FONT: f32 = 13.0;
const INFO_LABEL: f32 = 92.0; // the color names' column in the info box

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hit {
    Style(usize),
    Color(usize),
    Weight(usize),
    Theme(usize),
    SecondLine(usize),
    /// A display's number; 0 is the main display.
    Display(u8),
    Notify,
    TestAlarm,
    Autostart,
    AutoUpdate,
    CheckNow,
}

struct Window {
    hwnd: HWND,
    canvas: Canvas,
    scale: f32,
    hover: Option<Hit>,
    pressed: Option<Hit>,
    tracking: bool,
    targets: Vec<(Hit, f32, f32, f32, f32)>,
    /// The whole page's height; the window shows `view` of it, scrolled down by `scroll`.
    height: i32,
    view: i32,
    scroll: f32,
}

thread_local! {
    static WINDOW: RefCell<Option<Window>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Window) -> R) -> Option<R> {
    WINDOW.with(|w| w.try_borrow_mut().ok().and_then(|mut w| w.as_mut().map(f)))
}

/// What the window shows, read from the widget each time it draws.
struct View {
    settings: Settings,
    state: crate::device::ReadingState,
    /// The window's look.
    theme: Theme,
    /// The taskbar's, for the previews.
    taskbar: Theme,
    separator: String,
    autostart: bool,
    status: String,
    checking: bool,
    /// The numbers of the other displays that have a taskbar.
    other_displays: Vec<u8>,
}

fn view() -> Option<View> {
    with_app(|app| View {
        settings: app.settings,
        state: app.state.clone(),
        theme: app.ui_theme(),
        taskbar: app.theme,
        separator: app.separator.clone(),
        autostart: autostart_enabled(),
        status: app.update_status.clone(),
        checking: app.checking,
        other_displays: win::taskbars().iter().filter(|b| !b.main && b.display > 0).map(|b| b.display).collect(),
    })
}

/// Opens the window, or brings it to the front if it's already open.
pub fn open() {
    if let Some(hwnd) = with(|w| w.hwnd) {
        unsafe {
            let _ = ShowWindow(hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(hwnd);
        }
        return;
    }
    unsafe {
        let instance = GetModuleHandleW(None).unwrap_or_default();
        let icon = |size: i32| LoadImageW(instance, PWSTR(1 as _), IMAGE_ICON, size, size, LR_DEFAULTCOLOR).map(|h| HICON(h.0)).unwrap_or_default();
        let class = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(proc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hIcon: icon(GetSystemMetrics(SM_CXICON)),
            hIconSm: icon(GetSystemMetrics(SM_CXSMICON)),
            lpszClassName: w!("WireViewTaskbarSettings"),
            ..Default::default()
        };
        RegisterClassExW(&class);
        let Ok(hwnd) = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("WireViewTaskbarSettings"),
            w!("WireView Taskbar"),
            STYLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            100,
            100,
            None,
            None,
            instance,
            None,
        ) else {
            return;
        };
        let Ok(canvas) = Canvas::new() else {
            let _ = DestroyWindow(hwnd);
            return;
        };
        let scale = GetDpiForWindow(hwnd) as f32 / 96.0;
        WINDOW.with(|w| {
            *w.borrow_mut() = Some(Window { hwnd, canvas, scale, hover: None, pressed: None, tracking: false, targets: Vec::new(), height: 0, view: 0, scroll: 0.0 })
        });
        apply_theme(hwnd);
        with(|w| {
            w.draw();
            w.resize(None);
            w.draw(); // now that the window's height is known: the scroll indicator
        });
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }
}

/// Redraws the window if it's open (new reading, changed setting, update status).
pub fn refresh() {
    with(|w| w.draw());
}

const STYLE: WINDOW_STYLE = WINDOW_STYLE(WS_OVERLAPPED.0 | WS_CAPTION.0 | WS_SYSMENU.0);

fn apply_theme(hwnd: HWND) {
    let dark = with_app(|a| a.ui_theme().dark).unwrap_or(true);
    unsafe {
        let d: i32 = dark as i32;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &d as *const _ as *const _, 4);
        let backdrop = DWMSBT_MAINWINDOW;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, &backdrop as *const _ as *const _, 4);
        let margins = MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let point = || ((lparam.0 & 0xFFFF) as i16 as f32, ((lparam.0 >> 16) & 0xFFFF) as i16 as f32);
    match msg {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            with(|w| {
                let mut r = RECT::default();
                let _ = GetClientRect(hwnd, &mut r);
                let _ = BitBlt(dc, 0, 0, r.right, r.bottom, w.canvas.dc(), 0, w.scroll as i32, SRCCOPY);
            });
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_MOUSEWHEEL => {
            let notches = ((wparam.0 >> 16) & 0xFFFF) as i16 as f32 / 120.0;
            with(|w| {
                let before = w.scroll;
                w.scroll -= notches * px(64.0, w.scale) as f32;
                w.draw();
                if w.scroll != before {
                    // What's under the mouse has moved.
                    let mut p = POINT::default();
                    let _ = GetCursorPos(&mut p);
                    let _ = ScreenToClient(hwnd, &mut p);
                    w.hover = w.hit(p.x as f32, p.y as f32);
                    w.draw();
                }
            });
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (x, y) = point();
            with(|w| {
                if !w.tracking {
                    let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                    w.tracking = TrackMouseEvent(&mut tme).is_ok();
                }
                let hover = w.hit(x, y);
                if hover != w.hover {
                    w.hover = hover;
                    w.draw();
                }
            });
            LRESULT(0)
        }
        0x02A3 /* WM_MOUSELEAVE */ => {
            with(|w| {
                w.tracking = false;
                if w.hover.take().is_some() {
                    w.draw();
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = point();
            with(|w| {
                w.pressed = w.hit(x, y);
                if w.pressed.is_some() {
                    SetCapture(hwnd);
                    w.draw();
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = point();
            let _ = ReleaseCapture();
            let action = with(|w| {
                let pressed = w.pressed.take();
                w.draw();
                pressed.filter(|p| w.hit(x, y) == Some(*p))
            })
            .flatten();
            if let Some(hit) = action {
                act(hit);
            }
            LRESULT(0)
        }
        WM_KEYDOWN if VIRTUAL_KEY(wparam.0 as u16) == VK_ESCAPE => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let suggested = *(lparam.0 as *const RECT);
            with(|w| {
                w.scale = (wparam.0 & 0xFFFF) as f32 / 96.0;
                w.draw();
                w.resize(Some(suggested));
                w.draw();
            });
            LRESULT(0)
        }
        WM_SETTINGCHANGE | WM_THEMECHANGED | WM_DWMCOLORIZATIONCOLORCHANGED => {
            // The widget picks the new theme up on the same broadcast; follow it.
            apply_theme(hwnd);
            with(|w| w.draw());
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_DESTROY => {
            WINDOW.with(|w| {
                if let Ok(mut w) = w.try_borrow_mut() {
                    *w = None;
                }
            });
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn act(hit: Hit) {
    match hit {
        Hit::Autostart => set_autostart(!autostart_enabled()),
        Hit::TestAlarm => {
            let _ = crate::alarm::show(
                "Test: current imbalance on the GPU power cable",
                "This is how WireView Taskbar warns you when the WireView raises its imbalance alarm.",
            );
        }
        Hit::CheckNow => {
            with_app(|app| app.check_for_updates(true));
        }
        _ => {
            with_app(|app| {
                let mut s = app.settings;
                match hit {
                    Hit::Style(i) => s.style = Style::ALL[i],
                    Hit::Color(i) => s.color = BarColor::ALL[i],
                    Hit::Weight(i) => s.weight = TextWeight::MENU_ORDER[i],
                    Hit::AutoUpdate => s.auto_update = !s.auto_update,
                    Hit::Theme(i) => s.theme = ThemeMode::ALL[i],
                    Hit::Display(n) => s.display = n,
                    Hit::Notify => s.notify = !s.notify,
                    Hit::SecondLine(i) => s.second_line = SecondLine::ALL[i],
                    _ => {}
                }
                if s != app.settings {
                    app.change(s);
                }
            });
        }
    }
    if let Some(hwnd) = with(|w| w.hwnd) {
        apply_theme(hwnd);
    }
    refresh();
}

impl Window {
    fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        let y = y + self.scroll;
        self.targets.iter().find(|(_, l, t, r, b)| x >= *l && x < *r && y >= *t && y < *b).map(|t| t.0)
    }

    fn resize(&mut self, suggested: Option<RECT>) {
        let w = px(WIDTH, self.scale);
        unsafe {
            // As tall as the page, but no taller than the screen allows; the rest scrolls.
            let dpi = (self.scale * 96.0).round() as u32;
            let mut frame = RECT::default();
            let _ = AdjustWindowRectExForDpi(&mut frame, STYLE, false, WINDOW_EX_STYLE(0), dpi);
            let screen = if IsWindowVisible(self.hwnd).as_bool() { win::monitor_of(self.hwnd) } else { win::monitor_of(win::find("Shell_TrayWnd")) };
            let work = win::monitor_rect(screen, true).unwrap_or_default();
            let room = work.height() - (frame.bottom - frame.top) - px(32.0, self.scale);
            self.view = self.height.min(room.max(px(200.0, self.scale)));
            let h = self.view;
            let mut r = RECT { left: 0, top: 0, right: w, bottom: h };
            let _ = AdjustWindowRectExForDpi(&mut r, STYLE, false, WINDOW_EX_STYLE(0), dpi);
            let (ow, oh) = (r.right - r.left, r.bottom - r.top);
            let (x, y) = match suggested {
                Some(s) => (s.left, s.top.min(work.bottom - oh).max(work.top)),
                None => {
                    // Centred on the screen with the taskbar.
                    let work = win::monitor_rect(win::monitor_of(win::find("Shell_TrayWnd")), true).unwrap_or_default();
                    (work.left + (work.width() - ow) / 2, work.top + (work.height() - oh) / 2)
                }
            };
            let _ = SetWindowPos(self.hwnd, None, x, y, ow, oh, SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }

    fn draw(&mut self) {
        let Some(v) = view() else { return };
        let p = palette(v.theme.dark);
        let s = self.scale;
        let u = |x: f32| px(x, s) as f32;
        let w = u(WIDTH);
        let accent = v.theme.accent;
        let (hover, pressed) = (self.hover, self.pressed);
        let state = |hit: Hit| if pressed == Some(hit) { 2 } else if hover == Some(hit) && pressed.is_none() { 1 } else { 0 };
        // Card colors from Windows 11 Settings.
        let (card, card_edge) = if v.theme.dark {
            (color(WHITE, 0.0512), color(Rgb(0, 0, 0), 0.1))
        } else {
            (color(WHITE, 0.7), color(Rgb(0, 0, 0), 0.0578))
        };
        let card_x = u(PAD);
        let card_w = w - 2.0 * u(PAD);
        let inner_x = card_x + u(CARD_PAD);
        let inner_r = card_x + card_w - u(CARD_PAD);

        // Card heights, top to bottom.
        let label_h = u(20.0);
        let tiles_h = u(TILE_H) + u(6.0) + u(32.0);
        let row = u(68.0);
        // The info box: what the colors mean, one wrapped line or two per color.
        let info_text_x = u(CARD_PAD) + u(20.0) + u(INFO_LABEL);
        let info_text_w = card_w - info_text_x - u(CARD_PAD);
        let info_rows: Vec<(Rgb, &str, f32, Option<windows::Win32::Graphics::DirectWrite::IDWriteTextLayout>)> = [
            (bar_color(v.settings.color, false, true, v.theme), "Normal", "The current is spread evenly over the six 12 V wires."),
            (RED, "Imbalance", "Some wires carry much more current than others: the WireView's own alarm. Check that the power connector is pushed in fully at both ends."),
            (GREY, "No reading", "The WireView isn't connected, or another app is using it, such as WireView's own software."),
        ]
        .into_iter()
        .map(|(rgb, name, text)| {
            let layout = self.canvas.paragraph(text, TEXT_FONT, 400, INFO_FONT * s, info_text_w);
            let h = layout.as_ref().map_or(u(20.0), |l| Canvas::layout_height(l).max(u(20.0)));
            (rgb, name, h, layout)
        })
        .collect();
        let info_h = u(CARD_PAD) + u(20.0) + u(10.0) + info_rows.iter().map(|r| r.2 + u(8.0)).sum::<f32>() - u(8.0) + u(CARD_PAD);
        let heights = [info_h, u(CARD_PAD) + label_h + u(12.0) + tiles_h + u(CARD_PAD) - u(4.0), row, row, row, row, row, row, row, row, row];
        // Page title and the info box, then two groups under headings: Appearance (cards 1-5) and
        // General (6-10).
        let title_h = u(40.0);
        let mut tops = Vec::new();
        let mut headings = Vec::new();
        let mut y = u(PAD) + title_h + u(16.0);
        for (i, h) in heights.iter().enumerate() {
            if i == 1 || i == 6 {
                y += u(SECTION_GAP) - u(CARD_GAP);
                headings.push(y);
                y += u(HEADING) + u(8.0);
            }
            tops.push(y);
            y += h + u(CARD_GAP);
        }
        let height = (y - u(CARD_GAP) + u(PAD)) as i32;
        self.height = height;
        let max_scroll = if self.view > 0 { (height - self.view).max(0) as f32 } else { 0.0 };
        self.scroll = self.scroll.clamp(0.0, max_scroll).round();
        let (scroll, view) = (self.scroll, self.view as f32);
        if self.canvas.begin(w as i32, height, D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }).is_err() {
            return;
        }
        let mut targets: Vec<(Hit, f32, f32, f32, f32)> = Vec::new();
        let c = &mut self.canvas;

        // Page title and group headings, like Windows Settings.
        c.text("Settings", "Segoe UI Variable Display", 600, 28.0 * s, u(PAD), u(PAD), w, title_h, Align::Left, p.text);
        for (y, text) in headings.iter().zip(["Appearance", "General"]) {
            c.text(text, TEXT_FONT, 600, FONT * s, card_x, *y, w, u(HEADING), Align::Left, p.text);
        }

        let card_box = |c: &mut Canvas, i: usize| {
            c.fill_round_rect(card_x, tops[i], card_w, heights[i], u(CARD_RADIUS), card);
            c.stroke_round_rect(card_x + 0.5, tops[i] + 0.5, card_w - 1.0, heights[i] - 1.0, u(CARD_RADIUS), card_edge, 1.0);
        };
        let label = |c: &mut Canvas, text: &str, i: usize, secondary: Option<&str>| {
            if let Some(sub) = secondary {
                c.text(text, TEXT_FONT, 400, FONT * s, inner_x, tops[i] + u(14.0), w, u(20.0), Align::Left, p.text);
                c.text(sub, TEXT_FONT, 400, SMALL * s, inner_x, tops[i] + u(34.0), w, u(18.0), Align::Left, p.secondary);
            } else {
                c.text(text, TEXT_FONT, 400, FONT * s, inner_x, tops[i], w, heights[i], Align::Left, p.text);
            }
        };

        // 0. What the colors mean, like a Windows 11 info bar.
        card_box(c, 0);
        let (ix, iy) = (inner_x, tops[0] + u(CARD_PAD));
        c.fill_circle(ix + u(8.0), iy + u(10.0), u(8.0), color(accent, 1.0), color(accent, 0.0), 0.0);
        c.text("i", TEXT_FONT, 700, 11.0 * s, ix, iy + u(1.0), u(16.0), u(18.0), Align::Center, p.on_accent);
        c.text("What the colors mean", TEXT_FONT, 600, FONT * s, ix + u(28.0), iy, w, u(20.0), Align::Left, p.text);
        let mut ry = iy + u(20.0) + u(10.0);
        for (rgb, name, h, layout) in &info_rows {
            c.fill_circle(ix + u(8.0), ry + u(10.0), u(5.0), color(*rgb, 1.0), color(*rgb, 0.0), 0.0);
            c.text(name, TEXT_FONT, 600, INFO_FONT * s, ix + u(28.0), ry, u(INFO_LABEL), u(20.0), Align::Left, p.text);
            if let Some(l) = layout {
                c.draw_layout(l, card_x + info_text_x, ry + u(1.0), p.secondary);
            }
            ry += h + u(8.0);
        }

        // 1. Style: live previews.
        card_box(c, 1);
        c.text("Style", TEXT_FONT, 400, FONT * s, inner_x, tops[1] + u(CARD_PAD), w, label_h, Align::Left, p.text);
        let tiles_y = tops[1] + u(CARD_PAD) + label_h + u(12.0);
        // The previews follow the window's theme, so they never stand out as black boxes on a light page.
        let taskbar_bg = if v.theme.dark { color(Rgb(28, 28, 28), 1.0) } else { color(Rgb(243, 243, 243), 1.0) };
        for (i, style) in Style::ALL.into_iter().enumerate() {
            let x = inner_x + i as f32 * (u(TILE_W) + u(TILE_GAP));
            let (tw, th) = (u(TILE_W), u(TILE_H));
            let selected = v.settings.style == style;
            c.fill_round_rect(x, tiles_y, tw, th, u(4.0), taskbar_bg);
            let edge = if selected { color(accent, 1.0) } else { [card_edge, p.button_edge, p.button_edge][state(Hit::Style(i))] };
            let ew = if selected { u(2.0) } else { 1.0 };
            c.stroke_round_rect(x + ew / 2.0, tiles_y + ew / 2.0, tw - ew, th - ew, u(4.0), edge, ew);
            let (lw, lh) = style.logical_size();
            let ox = x + ((tw - px(lw as f32, s) as f32) / 2.0).round();
            let oy = tiles_y + ((th - px(lh as f32, s) as f32) / 2.0).round();
            c.translate(ox, oy);
            paint(c, Settings { style, ..v.settings }, &v.state, v.theme, &v.separator, s);
            c.translate(0.0, 0.0);
            let name = match style {
                Style::BarsHighestPower => format!("Bars + highest wire + {}", v.settings.second_line.name().to_lowercase()),
                _ => style.menu_name().to_string(),
            };
            if let Some(layout) = c.paragraph(&name, TEXT_FONT, 400, SMALL * s, tw) {
                c.draw_layout(&layout, x, tiles_y + th + u(6.0), if selected { p.text } else { p.secondary });
            }
            targets.push((Hit::Style(i), x, tiles_y, x + tw, tiles_y + tiles_h));
        }

        // Radio buttons in a row, right-aligned in a card.
        let radios = |c: &mut Canvas, targets: &mut Vec<(Hit, f32, f32, f32, f32)>, i: usize, items: Vec<(String, Option<Rgb>, i32, bool, Hit)>| {
            let cy = tops[i] + heights[i] / 2.0;
            let widths: Vec<f32> = items
                .iter()
                .map(|(t, sw, wt, _, _)| u(20.0) + u(8.0) + if sw.is_some() { u(18.0) } else { 0.0 } + c.measure(t, TEXT_FONT, *wt, FONT * s).0.ceil())
                .collect();
            let total: f32 = widths.iter().sum::<f32>() + u(24.0) * (items.len() as f32 - 1.0);
            let mut x = inner_r - total;
            for ((text, swatch, weight, on, hit), width) in items.into_iter().zip(widths) {
                let st = state(hit);
                let r = u(10.0);
                if on {
                    c.fill_circle(x + r, cy, r, color(accent, [1.0, 0.9, 0.8][st]), color(accent, 0.0), 0.0);
                    c.fill_circle(x + r, cy, u([6.0, 7.0, 5.0][st]), p.on_accent, p.on_accent, 0.0);
                } else {
                    c.fill_circle(x + r, cy, r - 0.5, p.button[st], p.check_edge, 1.0);
                }
                let mut tx = x + u(28.0);
                if let Some(rgb) = swatch {
                    c.fill_circle(tx + u(6.0), cy, u(6.0), color(rgb, 1.0), p.button_edge, 1.0);
                    tx += u(18.0);
                }
                c.text(&text, TEXT_FONT, weight, FONT * s, tx, cy - u(12.0), width, u(24.0), Align::Left, p.text);
                targets.push((hit, x - u(4.0), cy - u(16.0), x + width + u(4.0), cy + u(16.0)));
                x += width + u(24.0);
            }
        };

        // 2. The two-line style's second line: power or a temperature.
        card_box(c, 2);
        label(c, "Second line", 2, Some("In the style with two lines"));
        let lines = SecondLine::ALL
            .into_iter()
            .enumerate()
            .map(|(i, l)| (l.name().to_string(), None, 400, v.settings.second_line == l, Hit::SecondLine(i)))
            .collect();
        radios(c, &mut targets, 2, lines);

        // 3. Color.
        card_box(c, 3);
        label(c, "Color", 3, None);
        let colors = BarColor::ALL
            .into_iter()
            .enumerate()
            .map(|(i, bc)| (bc.label(v.taskbar).to_string(), None, 400, v.settings.color == bc, Hit::Color(i)))
            .collect();
        radios(c, &mut targets, 3, colors);

        // 4. Text weight: each option in its own weight.
        card_box(c, 4);
        label(c, "Text weight", 4, None);
        let weights = TextWeight::MENU_ORDER
            .into_iter()
            .enumerate()
            .map(|(i, wt)| (wt.name().to_string(), None, wt.value(), v.settings.weight == wt, Hit::Weight(i)))
            .collect();
        radios(c, &mut targets, 4, weights);

        // Windows 11 toggle switch with "On"/"Off" before it.
        let toggle = |c: &mut Canvas, targets: &mut Vec<(Hit, f32, f32, f32, f32)>, i: usize, on: bool, hit: Hit| {
            let (tw, th) = (u(40.0), u(20.0));
            let x = inner_r - tw;
            let y = tops[i] + ((heights[i] - th) / 2.0).round();
            let st = state(hit);
            if on {
                c.fill_round_rect(x, y, tw, th, th / 2.0, color(accent, [1.0, 0.9, 0.8][st]));
                c.fill_circle(x + tw - th / 2.0, y + th / 2.0, u([6.0, 7.0, 7.0][st]), p.on_accent, p.on_accent, 0.0);
            } else {
                c.fill_round_rect(x, y, tw, th, th / 2.0, p.button[st]);
                c.stroke_round_rect(x + 0.5, y + 0.5, tw - 1.0, th - 1.0, th / 2.0 - 0.5, p.check_edge, 1.0);
                c.fill_circle(x + th / 2.0, y + th / 2.0, u([6.0, 7.0, 7.0][st]) - u(1.0), p.secondary, p.secondary, 0.0);
            }
            c.text(if on { "On" } else { "Off" }, TEXT_FONT, 400, FONT * s, x - u(60.0), y - u(2.0), u(48.0), th + u(4.0), Align::Right, p.text);
            targets.push((hit, x - u(64.0), tops[i], inner_r + u(CARD_PAD), tops[i] + heights[i]));
        };

        // 5. Theme for menus and windows.
        card_box(c, 5);
        label(c, "Theme", 5, Some("Menus and windows"));
        let themes = ThemeMode::ALL
            .into_iter()
            .enumerate()
            .map(|(i, t)| (t.name().to_string(), None, 400, v.settings.theme == t, Hit::Theme(i)))
            .collect();
        radios(c, &mut targets, 5, themes);

        // 6. Which display's taskbar.
        card_box(c, 6);
        let shown = if v.other_displays.contains(&v.settings.display) { v.settings.display } else { 0 };
        let mut displays = vec![("Main display".to_string(), None, 400, shown == 0, Hit::Display(0))];
        displays.extend(v.other_displays.iter().map(|&n| (format!("Display {n}"), None, 400, shown == n, Hit::Display(n))));
        let hint = if v.other_displays.is_empty() { "Turn on \"Show my taskbar on all displays\" in Windows for more" } else { "The taskbar that shows the widget" };
        label(c, "Display", 6, Some(hint));
        radios(c, &mut targets, 6, displays);

        // 7. The alarm as a Windows notification, with a test.
        card_box(c, 7);
        label(c, "Alarm notification", 7, Some("Important, so it also shows while you game"));
        toggle(c, &mut targets, 7, v.settings.notify, Hit::Notify);
        {
            let (bw, bh) = (u(96.0), u(32.0));
            let (bx, by) = (inner_r - u(40.0) - u(64.0) - u(12.0) - bw, tops[7] + ((heights[7] - bh) / 2.0).round());
            let st = state(Hit::TestAlarm);
            c.fill_round_rect(bx, by, bw, bh, u(4.0), p.button[st]);
            c.stroke_round_rect(bx + 0.5, by + 0.5, bw - 1.0, bh - 1.0, u(4.0), p.button_edge, 1.0);
            c.text("Send test", TEXT_FONT, 400, FONT * s, bx, by, bw, bh, Align::Center, p.text);
            targets.push((Hit::TestAlarm, bx, by, bx + bw, by + bh));
        }

        // 8. Start with Windows.
        card_box(c, 8);
        label(c, "Start with Windows", 8, Some("Show the widget after you sign in"));
        toggle(c, &mut targets, 8, v.autostart, Hit::Autostart);

        // 9. Automatic updates.
        card_box(c, 9);
        label(c, "Update automatically", 9, Some("Install new versions from GitHub by itself"));
        toggle(c, &mut targets, 9, v.settings.auto_update, Hit::AutoUpdate);

        // 10. Version and "Check for updates".
        card_box(c, 10);
        let version = format!("Version {}", env!("CARGO_PKG_VERSION"));
        let status = if v.checking { "Checking for updates…".to_string() } else { v.status.clone() };
        if status.is_empty() {
            label(c, &version, 10, None);
        } else {
            label(c, &version, 10, Some(&status));
        }
        let (bw, bh) = (u(160.0), u(32.0));
        let (bx, by) = (inner_r - bw, tops[10] + ((heights[10] - bh) / 2.0).round());
        let st = state(Hit::CheckNow);
        c.fill_round_rect(bx, by, bw, bh, u(4.0), p.button[st]);
        c.stroke_round_rect(bx + 0.5, by + 0.5, bw - 1.0, bh - 1.0, u(4.0), p.button_edge, 1.0);
        c.text("\u{E895}", ICON_FONT, 400, u(14.0), bx + u(12.0), by, u(16.0), bh, Align::Center, p.text);
        c.text("Check for updates", TEXT_FONT, 400, FONT * s, bx + u(34.0), by, bw - u(40.0), bh, Align::Left, p.text);
        targets.push((Hit::CheckNow, bx, by, bx + bw, by + bh));

        // A thin Windows 11 scroll indicator when the page is taller than the window.
        if max_scroll > 0.0 {
            let track = view - 2.0 * u(4.0);
            let thumb = (track * view / height as f32).max(u(24.0));
            let ty = scroll + u(4.0) + (track - thumb) * scroll / max_scroll;
            c.fill_round_rect(w - u(6.0), ty, u(2.0), thumb, u(1.0), p.secondary);
        }

        self.targets = targets;
        if self.canvas.end().is_ok() {
            unsafe {
                let _ = InvalidateRect(self.hwnd, None, false);
            }
        }
    }
}
