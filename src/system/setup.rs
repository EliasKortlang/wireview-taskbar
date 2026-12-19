//! Setup: this same exe, named WireViewTaskbar-Setup.exe, shows a Windows 11 style dialog and installs
//! itself for the current user (no administrator rights), then starts the installed copy.

use crate::system::install;
use crate::model::{px, Rgb, Theme, INK, WHITE};
use crate::ui::render::{color, Align, Canvas, ICON_FONT, TEXT_FONT};
use crate::system::win;
use std::cell::RefCell;
use std::path::PathBuf;
use windows::core::{w, HSTRING, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// True when this exe is the setup (its file name says so).
pub fn is_setup() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().to_lowercase()))
        .is_some_and(|s| s.contains("setup"))
}

// Windows 11 dialog layout, logical pixels.
const WIDTH: f32 = 480.0;
const PAD: f32 = 24.0;
const ICON: i32 = 32;
const TITLE: f32 = 20.0;
const BODY: f32 = 14.0;
const BUTTON_W: f32 = 120.0;
const BUTTON_H: f32 = 32.0;
const BUTTON_GAP: f32 = 8.0;
const CHECK: f32 = 20.0;
const FOOTER: f32 = 80.0;

#[derive(Clone, Copy, PartialEq)]
enum Hit {
    Check,
    Primary,
    Secondary,
}

#[derive(Clone)]
enum Screen {
    Ask,
    Finished { title: String, text: String },
}

struct Dialog {
    hwnd: HWND,
    canvas: Canvas,
    scale: f32,
    theme: Theme,
    screen: Screen,
    updating: bool,
    autostart: bool,
    hover: Option<Hit>,
    pressed: Option<Hit>,
    tracking: bool,
    /// Where the check box and buttons are, in client pixels: (hit, left, top, right, bottom).
    targets: Vec<(Hit, f32, f32, f32, f32)>,
    height: i32,
    /// Logical width: wider when a language's button or check box text needs it.
    width: f32,
}

thread_local! {
    static DIALOG: RefCell<Option<Dialog>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Dialog) -> R) -> Option<R> {
    DIALOG.with(|d| d.try_borrow_mut().ok().and_then(|mut d| d.as_mut().map(f)))
}

fn installed_exe() -> Option<PathBuf> {
    install::install_dir().map(|d| d.join("WireViewTaskbar.exe"))
}

/// `silent`: an automatic update, started by the widget itself: no dialog.
pub fn run(silent: bool) {
    crate::lang::set(crate::settings::Settings::load().language);
    let updating = installed_exe().is_some_and(|p| p.exists());
    // A first install starts with Windows; an update keeps what was chosen.
    let autostart = !updating || crate::device::serial::read_string(HKEY_CURRENT_USER_RUN.0, HKEY_CURRENT_USER_RUN.1, "WireViewTaskbar").is_some();
    if silent {
        let _ = install(autostart);
        return;
    }
    unsafe {
        let instance = GetModuleHandleW(None).unwrap_or_default();
        let icon = |size: i32| {
            LoadImageW(instance, PWSTR(1 as _), IMAGE_ICON, size, size, LR_DEFAULTCOLOR).map(|h| HICON(h.0)).unwrap_or_default()
        };
        let class = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(proc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hIcon: icon(GetSystemMetrics(SM_CXICON)),
            hIconSm: icon(GetSystemMetrics(SM_CXSMICON)),
            lpszClassName: w!("WireViewTaskbarSetup"),
            ..Default::default()
        };
        RegisterClassExW(&class);
        let Ok(hwnd) = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("WireViewTaskbarSetup"),
            &HSTRING::from(crate::lang::t().setup_window),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX,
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
        let Ok(canvas) = Canvas::new() else { return };
        let scale = GetDpiForWindow(hwnd) as f32 / 96.0;
        DIALOG.with(|d| {
            *d.borrow_mut() = Some(Dialog {
                hwnd,
                canvas,
                scale,
                theme: setup_theme(),
                screen: Screen::Ask,
                updating,
                autostart,
                hover: None,
                pressed: None,
                tracking: false,
                targets: Vec::new(),
                height: 0,
                width: WIDTH,
            })
        });
        with(|d| {
            d.apply_theme();
            d.draw();
            d.resize(None);
        });
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        drop(DIALOG.with(|d| d.take())); // before the program closes: see the end of widget::run
    }
}

const HKEY_CURRENT_USER_RUN: (windows::Win32::System::Registry::HKEY, &str) =
    (windows::Win32::System::Registry::HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Run");

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let point = || ((lparam.0 & 0xFFFF) as i16 as f32, ((lparam.0 >> 16) & 0xFFFF) as i16 as f32);
    match msg {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            with(|d| {
                let mut r = RECT::default();
                let _ = GetClientRect(hwnd, &mut r);
                let _ = BitBlt(dc, 0, 0, r.right, r.bottom, d.canvas.dc(), 0, 0, SRCCOPY);
            });
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_MOUSEMOVE => {
            let (x, y) = point();
            with(|d| {
                if !d.tracking {
                    let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                    d.tracking = TrackMouseEvent(&mut tme).is_ok();
                }
                let hover = d.hit(x, y);
                if hover != d.hover {
                    d.hover = hover;
                    d.draw();
                }
            });
            LRESULT(0)
        }
        0x02A3 /* WM_MOUSELEAVE */ => {
            with(|d| {
                d.tracking = false;
                if d.hover.take().is_some() {
                    d.draw();
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = point();
            with(|d| {
                d.pressed = d.hit(x, y);
                if d.pressed.is_some() {
                    SetCapture(hwnd);
                    d.draw();
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = point();
            let _ = ReleaseCapture();
            let action = with(|d| {
                let pressed = d.pressed.take();
                d.draw();
                pressed.filter(|p| d.hit(x, y) == Some(*p))
            })
            .flatten();
            if let Some(hit) = action {
                act(hit);
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            match VIRTUAL_KEY(wparam.0 as u16) {
                VK_RETURN => act(Hit::Primary),
                VK_ESCAPE => act(Hit::Secondary),
                VK_SPACE => act(Hit::Check),
                _ => {}
            }
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let suggested = *(lparam.0 as *const RECT);
            with(|d| {
                d.scale = (wparam.0 & 0xFFFF) as f32 / 96.0;
                d.draw();
                d.resize(Some(suggested));
            });
            LRESULT(0)
        }
        WM_SETTINGCHANGE | WM_THEMECHANGED | WM_DWMCOLORIZATIONCOLORCHANGED => {
            with(|d| {
                let theme = setup_theme();
                if theme != d.theme {
                    d.theme = theme;
                    d.apply_theme();
                    d.draw();
                }
            });
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Windows' light or dark, or the theme chosen in the widget's settings if it was installed before.
fn setup_theme() -> Theme {
    win::theme_with(crate::settings::Settings::load().theme.dark(win::system_dark()))
}

/// What a click (or Enter, Esc, Space) does.
fn act(hit: Hit) {
    let Some((screen, hwnd, autostart)) = with(|d| (d.screen.clone(), d.hwnd, d.autostart)) else { return };
    match (screen, hit) {
        (Screen::Ask, Hit::Check) => {
            with(|d| {
                d.autostart = !d.autostart;
                d.draw();
            });
        }
        (Screen::Ask, Hit::Primary) => {
            let finished = install(autostart);
            with(|d| {
                d.screen = finished;
                d.hover = None;
                d.draw();
                d.resize(None);
            });
        }
        (Screen::Finished { .. }, Hit::Check) => {}
        _ => unsafe {
            let _ = DestroyWindow(hwnd);
        },
    }
}

/// Copies this exe into place and starts it. Returns what to show next.
fn install(autostart: bool) -> Screen {
    let t = crate::lang::t();
    let fail = |title: &str, e: &dyn std::fmt::Display| Screen::Finished { title: title.into(), text: e.to_string() };
    let (Ok(me), Some(dir), Some(target)) = (std::env::current_exe(), install::install_dir(), installed_exe()) else {
        return fail(t.setup_fail_where, &t.setup_no_appdata);
    };
    let updating = target.exists();
    install::close_running_widget();
    if let Err(e) = std::fs::create_dir_all(&dir) {
        return fail(t.setup_fail_install, &e);
    }
    // The old copy may take a moment to let go of its file.
    let mut copied = Err(std::io::Error::other("not tried"));
    for _ in 0..20 {
        copied = std::fs::copy(&me, &target);
        if copied.is_ok() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    if let Err(e) = copied {
        if target.exists() {
            let _ = std::process::Command::new(&target).spawn(); // keep the old version running
        }
        return fail(t.setup_fail_install, &format!("{e}\n{}", target.display()));
    }
    let args = if autostart { "--installed --autostart" } else { "--installed" };
    let mut command: Vec<u16> = format!("\"{}\" {args}", target.display()).encode_utf16().chain(std::iter::once(0)).collect();
    let startup = STARTUPINFOW { cb: std::mem::size_of::<STARTUPINFOW>() as u32, ..Default::default() };
    let mut info = PROCESS_INFORMATION::default();
    if let Err(e) = unsafe {
        CreateProcessW(None, PWSTR(command.as_mut_ptr()), None, None, false, PROCESS_CREATION_FLAGS(0), None, None, &startup, &mut info)
    } {
        return fail(t.setup_fail_start, &e.message());
    }
    unsafe {
        let _ = CloseHandle(info.hProcess);
        let _ = CloseHandle(info.hThread);
    }
    Screen::Finished {
        title: if updating { t.setup_updated } else { t.setup_installed }.into(),
        text: format!("{}\n\n{}", t.setup_done, t.setup_remove),
    }
}

pub struct Palette {
    /// Behind everything: nothing, so Windows' Mica shows, or a contrast theme's background.
    pub page: D2D1_COLOR_F,
    pub text: D2D1_COLOR_F,
    pub secondary: D2D1_COLOR_F,
    /// Words on a button that can't be used now.
    pub disabled: D2D1_COLOR_F,
    pub card: D2D1_COLOR_F,
    pub card_edge: D2D1_COLOR_F,
    pub layer: D2D1_COLOR_F,
    pub divider: D2D1_COLOR_F,
    pub on_accent: D2D1_COLOR_F,
    pub button: [D2D1_COLOR_F; 3], // rest, hover, pressed
    pub button_text: [D2D1_COLOR_F; 3],
    pub button_edge: D2D1_COLOR_F,
    pub check_edge: D2D1_COLOR_F,
}

/// Windows 11's own colors for dialogs (WinUI), in dark and light mode, or a contrast theme's.
pub fn palette(theme: Theme) -> Palette {
    if let Some(c) = theme.contrast {
        let solid = |rgb| color(rgb, 1.0);
        Palette {
            page: solid(c.window),
            text: solid(c.text),
            secondary: solid(c.text),
            disabled: solid(c.disabled),
            card: solid(c.window),
            card_edge: solid(c.text),
            layer: solid(c.window),
            divider: solid(c.text),
            on_accent: solid(c.highlight_text),
            button: [solid(c.button), solid(c.highlight), solid(c.highlight)],
            button_text: [solid(c.button_text), solid(c.highlight_text), solid(c.highlight_text)],
            button_edge: solid(c.button_text),
            check_edge: solid(c.text),
        }
    } else if theme.dark {
        Palette {
            page: color(Rgb(0, 0, 0), 0.0),
            text: color(WHITE, 1.0),
            secondary: color(WHITE, 0.786),
            disabled: color(WHITE, 0.5302),
            card: color(WHITE, 0.0512),
            card_edge: color(Rgb(0, 0, 0), 0.1),
            layer: color(Rgb(58, 58, 58), 0.3),
            divider: color(Rgb(0, 0, 0), 0.25),
            on_accent: color(Rgb(0, 0, 0), 1.0),
            button: [color(WHITE, 0.0605), color(WHITE, 0.0837), color(WHITE, 0.0326)],
            button_text: [color(WHITE, 1.0); 3],
            button_edge: color(WHITE, 0.093),
            check_edge: color(WHITE, 0.6),
        }
    } else {
        Palette {
            page: color(Rgb(0, 0, 0), 0.0),
            text: color(INK, 1.0),
            secondary: color(Rgb(0, 0, 0), 0.606),
            disabled: color(WHITE, 1.0),
            card: color(WHITE, 0.7),
            card_edge: color(Rgb(0, 0, 0), 0.0578),
            layer: color(WHITE, 0.5),
            divider: color(Rgb(0, 0, 0), 0.0578),
            on_accent: color(WHITE, 1.0),
            button: [color(WHITE, 0.7), color(Rgb(249, 249, 249), 0.5), color(Rgb(249, 249, 249), 0.3)],
            button_text: [color(INK, 1.0); 3],
            button_edge: color(Rgb(0, 0, 0), 0.1),
            check_edge: color(Rgb(0, 0, 0), 0.45),
        }
    }
}

impl Dialog {
    /// Dark or light title bar and Mica, following Windows.
    fn apply_theme(&self) {
        unsafe {
            let dark: i32 = self.theme.dark as i32;
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as *const _, 4);
            let backdrop = DWMSBT_MAINWINDOW;
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_SYSTEMBACKDROP_TYPE, &backdrop as *const _ as *const _, 4);
            let margins = MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 };
            let _ = DwmExtendFrameIntoClientArea(self.hwnd, &margins);
        }
    }

    /// Fits the window around the content: centred on the screen, or where Windows asks after a DPI change.
    fn resize(&self, suggested: Option<RECT>) {
        let (w, h) = (px(self.width, self.scale), self.height);
        unsafe {
            let mut r = RECT { left: 0, top: 0, right: w, bottom: h };
            let dpi = (self.scale * 96.0).round() as u32;
            let _ = AdjustWindowRectExForDpi(&mut r, WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX, false, WINDOW_EX_STYLE(0), dpi);
            let (ow, oh) = (r.right - r.left, r.bottom - r.top);
            let (x, y) = match suggested {
                Some(s) => (s.left, s.top),
                None => {
                    let mut cur = RECT::default();
                    let _ = GetWindowRect(self.hwnd, &mut cur);
                    let work = win::monitor_rect(win::monitor_of(self.hwnd), true).unwrap_or_default();
                    if IsWindowVisible(self.hwnd).as_bool() {
                        (cur.left, cur.top)
                    } else {
                        (work.left + (work.width() - ow) / 2, work.top + (work.height() - oh) / 2)
                    }
                }
            };
            let _ = SetWindowPos(self.hwnd, None, x, y, ow, oh, SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }

    fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        self.targets.iter().find(|(_, l, t, r, b)| x >= *l && x < *r && y >= *t && y < *b).map(|t| t.0)
    }

    fn draw(&mut self) {
        let p = palette(self.theme);
        let accent = self.theme.accent;
        let (u, s) = (|v: f32| px(v, self.scale) as f32, self.scale);
        let t = crate::lang::t();
        // Buttons fit their words; the window fits the check box and both buttons side by side.
        let words = |c: &mut Canvas, text: &str| c.measure(text, TEXT_FONT, 400, BODY * s).0 / s;
        let labels = [t.cancel, t.close, if self.updating { t.update } else { t.install }];
        let button_w = labels.iter().map(|l| words(&mut self.canvas, l) + 32.0).fold(BUTTON_W, f32::max).ceil();
        let check_w = words(&mut self.canvas, t.start_with_windows);
        self.width = WIDTH.max((PAD + CHECK + 8.0 + check_w + 24.0 + 2.0 * button_w + BUTTON_GAP + PAD).ceil());
        let w = u(self.width);
        let (title, paragraphs): (String, Vec<(String, D2D1_COLOR_F)>) = match &self.screen {
            Screen::Ask => (
                if self.updating { t.setup_update_title } else { t.setup_install_title }.into(),
                vec![(t.setup_intro.into(), p.text), (t.setup_for_you.into(), p.secondary)],
            ),
            Screen::Finished { title, text } => (title.clone(), text.split("\n\n").enumerate().map(|(i, t)| (t.to_string(), if i == 0 { p.text } else { p.secondary })).collect()),
        };
        let text_w = w - 2.0 * u(PAD);
        let layouts: Vec<_> = paragraphs.iter().filter_map(|(t, c)| self.canvas.paragraph(t, TEXT_FONT, 400, BODY * s, text_w).map(|l| (l, *c))).collect();
        let mut y = u(PAD) + u(ICON as f32) + u(16.0);
        let mut positions = Vec::new();
        for (i, (l, _)) in layouts.iter().enumerate() {
            if i > 0 {
                y += u(12.0);
            }
            positions.push(y);
            y += Canvas::layout_height(l).ceil();
        }
        let footer_top = (y + u(PAD)).round();
        let h = (footer_top + u(FOOTER)) as i32;
        self.height = h;

        if self.canvas.begin(w as i32, h, D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }).is_err() {
            return;
        }
        let c = &mut self.canvas;
        c.fill_round_rect(0.0, 0.0, w, h as f32, 0.0, p.page);
        // The content sits on a layer over the Mica; the buttons on the Mica itself, like WinUI dialogs.
        c.fill_round_rect(0.0, 0.0, w, footer_top, 0.0, p.layer);
        c.fill_round_rect(0.0, footer_top, w, s.max(1.0).round(), 0.0, p.divider);
        c.app_icon(u(PAD), u(PAD), px(ICON as f32, s));
        let title_x = u(PAD) + u(ICON as f32) + u(12.0);
        c.text(&title, "Segoe UI Variable Display", 600, TITLE * s, title_x, u(PAD), w - title_x - u(PAD), u(ICON as f32), Align::Left, p.text);
        for ((l, col), y) in layouts.iter().zip(&positions) {
            c.draw_layout(l, u(PAD), *y, *col);
        }

        let mut targets = Vec::new();
        let button_y = footer_top + ((u(FOOTER) - u(BUTTON_H)) / 2.0).round();
        let state = |hit: Hit, hover: Option<Hit>, pressed: Option<Hit>| {
            if pressed == Some(hit) { 2 } else if hover == Some(hit) && pressed.is_none() { 1 } else { 0 }
        };
        let (hover, pressed) = (self.hover, self.pressed);
        let mut button = |c: &mut Canvas, hit: Hit, label: &str, x: f32, primary: bool| {
            let st = state(hit, hover, pressed);
            let (bw, bh, r) = (u(button_w), u(BUTTON_H), u(4.0));
            if primary {
                let a = [1.0, 0.9, 0.8][st];
                c.fill_round_rect(x, button_y, bw, bh, r, color(accent, a));
            } else {
                c.fill_round_rect(x, button_y, bw, bh, r, p.button[st]);
                c.stroke_round_rect(x + 0.5, button_y + 0.5, bw - 1.0, bh - 1.0, r, p.button_edge, 1.0);
            }
            let ink = if primary { p.on_accent } else { p.button_text[st] };
            c.text(label, TEXT_FONT, 400, BODY * s, x, button_y, bw, bh, Align::Center, ink);
            targets.push((hit, x, button_y, x + bw, button_y + bh));
        };
        let right = w - u(PAD) - u(button_w);
        match &self.screen {
            Screen::Ask => {
                button(c, Hit::Secondary, t.cancel, right, false);
                let label = if self.updating { t.update } else { t.install };
                button(c, Hit::Primary, label, right - u(BUTTON_GAP) - u(button_w), true);
                // "Start with Windows" check box.
                let (bx, by, size) = (u(PAD), footer_top + ((u(FOOTER) - u(CHECK)) / 2.0).round(), u(CHECK));
                let st = state(Hit::Check, hover, pressed);
                if self.autostart {
                    c.fill_round_rect(bx, by, size, size, u(4.0), color(accent, [1.0, 0.9, 0.8][st]));
                    c.text("\u{E73E}", ICON_FONT, 400, 12.0 * s, bx, by, size, size, Align::Center, p.on_accent);
                } else {
                    c.fill_round_rect(bx, by, size, size, u(4.0), p.button[st]);
                    c.stroke_round_rect(bx + 0.5, by + 0.5, size - 1.0, size - 1.0, u(4.0), p.check_edge, 1.0);
                }
                let label_x = bx + size + u(8.0);
                let check_w = c.measure(t.start_with_windows, TEXT_FONT, 400, BODY * s).0;
                c.text(t.start_with_windows, TEXT_FONT, 400, BODY * s, label_x, by - u(4.0), check_w + u(4.0), size + u(8.0), Align::Left, p.text);
                targets.push((Hit::Check, bx, by - u(6.0), label_x + check_w, by + size + u(6.0)));
            }
            Screen::Finished { .. } => button(c, Hit::Primary, t.close, right, true),
        }
        self.targets = targets;
        if self.canvas.end().is_ok() {
            unsafe {
                let _ = InvalidateRect(self.hwnd, None, false);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Contrast;

    #[test]
    fn a_contrast_theme_colors_everything_with_its_own_solid_colors() {
        let c = Contrast {
            window: Rgb(0, 0, 0),
            text: Rgb(255, 255, 255),
            highlight: Rgb(0x8E, 0xE3, 0xF0),
            highlight_text: Rgb(0x26, 0x3B, 0x50),
            button: Rgb(1, 1, 1),
            button_text: Rgb(0xFE, 0xFE, 0xFE),
            disabled: Rgb(0xA6, 0xA6, 0xA6),
        };
        let p = palette(c.theme());
        let solid = |rgb: Rgb| color(rgb, 1.0);
        assert_eq!(p.page, solid(c.window)); // no Mica behind the text
        assert_eq!((p.text, p.secondary), (solid(c.text), solid(c.text)));
        assert_eq!(p.card_edge, solid(c.text));
        assert_eq!(p.on_accent, solid(c.highlight_text));
        assert_eq!(p.disabled, solid(c.disabled));
        // A button: its own colors, and the highlight's under the mouse.
        assert_eq!((p.button[0], p.button_text[0]), (solid(c.button), solid(c.button_text)));
        assert_eq!((p.button[1], p.button_text[1]), (solid(c.highlight), solid(c.highlight_text)));
    }

    #[test]
    fn without_one_the_windows_11_colors_stay() {
        let dark = palette(Theme { dark: true, accent: Rgb(0, 120, 212), contrast: None });
        assert_eq!(dark.page.a, 0.0); // Mica shows
        assert_eq!(dark.text, color(WHITE, 1.0));
        assert_eq!(palette(Theme { dark: false, accent: Rgb(0, 120, 212), contrast: None }).text, color(INK, 1.0));
    }
}
