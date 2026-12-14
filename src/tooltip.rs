//! The hover box, drawn like Windows 11's: rounded, soft shadow, in the taskbar's light or dark mode.

use crate::model::{px, Rect, Rgb, RED};
use crate::render::{color, Align, Canvas, TEXT_FONT};
use crate::win;
use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::UI::WindowsAndMessaging::*;

unsafe extern "system" fn tip_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

pub fn register(instance: HINSTANCE) {
    let class = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(tip_proc),
        hInstance: instance,
        lpszClassName: w!("WireViewTaskbarTip"),
        ..Default::default()
    };
    unsafe {
        RegisterClassExW(&class);
    }
}

pub struct Tip {
    hwnd: HWND,
    canvas: Canvas,
    shown: bool,
    anchor: Option<(Rect, i32)>,
}

impl Tip {
    pub fn new(instance: HINSTANCE) -> Option<Tip> {
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TRANSPARENT,
                w!("WireViewTaskbarTip"),
                w!(""),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                instance,
                None,
            )
            .ok()?
        };
        Some(Tip { hwnd, canvas: Canvas::new().ok()?, shown: false, anchor: None })
    }

    pub fn visible(&self) -> bool {
        self.shown
    }

    /// Shows the box above the widget, centred on the mouse.
    pub fn show(&mut self, lines: &[String], scale: f32, widget: Rect, _owner: HWND) {
        let mut cursor = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut cursor);
        }
        self.anchor = Some((widget, cursor.x));
        self.draw(lines, scale);
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            let _ = SetWindowPos(self.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
        self.shown = true;
    }

    /// New values while it's open.
    pub fn update(&mut self, lines: &[String], scale: f32) {
        if self.shown {
            self.draw(lines, scale);
        }
    }

    pub fn hide(&self) {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
        // `shown` is reset through hide_mut where possible; a hidden window just ignores updates.
    }

    pub fn hide_mut(&mut self) {
        self.hide();
        self.shown = false;
    }

    fn draw(&mut self, lines: &[String], scale: f32) {
        let Some((widget, cursor_x)) = self.anchor else { return };
        let dark = win::system_dark();
        let (background, border, ink) = if dark {
            (Rgb(44, 44, 44), Rgb(70, 70, 70), Rgb(255, 255, 255))
        } else {
            (Rgb(249, 249, 249), Rgb(229, 229, 229), Rgb(26, 26, 26))
        };
        let font = px(12.0, scale) as f32;
        let (pad_x, pad_y) = (px(9.0, scale) as f32, px(6.0, scale) as f32);
        let shadow = px(6.0, scale);
        let radius = px(6.0, scale) as f32;

        let mut text_w: f32 = 0.0;
        let mut line_h: f32 = 0.0;
        for line in lines {
            let (w, h) = self.canvas.measure(line, TEXT_FONT, 400, font);
            text_w = text_w.max(w);
            line_h = line_h.max(h);
        }
        let box_w = (text_w + 2.0 * pad_x).ceil() as i32;
        let box_h = (line_h * lines.len() as f32 + 2.0 * pad_y).ceil() as i32;
        let (w, h) = (box_w + 2 * shadow, box_h + 2 * shadow);

        // Above the widget, centred on the mouse, kept on the screen.
        let screen = win::monitor_rect(win::monitor_of(self.hwnd), false)
            .or_else(|| win::monitor_rect(win::monitor_of(win::find("Shell_TrayWnd")), false))
            .unwrap_or(Rect { left: 0, top: 0, right: 10000, bottom: 10000 });
        let box_x = (cursor_x - box_w / 2).clamp(screen.left + 4, (screen.right - 4 - box_w).max(screen.left + 4));
        let box_y = widget.top - px(10.0, scale) - box_h;

        let clear = D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 };
        if self.canvas.begin(w, h, clear).is_err() {
            return;
        }
        let (sx, sy) = (shadow as f32, shadow as f32);
        // Soft shadow: a few growing, very faint rounded rectangles, slightly lower than the box.
        for i in (1..=shadow).rev() {
            let g = i as f32;
            let alpha = 0.10 * (1.0 - g / (shadow as f32 + 1.0)).powi(2);
            self.canvas.fill_round_rect(sx - g, sy - g + scale, box_w as f32 + 2.0 * g, box_h as f32 + 2.0 * g, radius + g, color(Rgb(0, 0, 0), alpha));
        }
        self.canvas.fill_round_rect(sx, sy, box_w as f32, box_h as f32, radius, color(background, 1.0));
        self.canvas.stroke_round_rect(sx + 0.5, sy + 0.5, box_w as f32 - 1.0, box_h as f32 - 1.0, radius, color(border, 1.0), 1.0);
        for (i, line) in lines.iter().enumerate() {
            let c = if i == 0 && line.starts_with("CURRENT IMBALANCE") { RED } else { ink };
            let y = sy + pad_y + i as f32 * line_h;
            self.canvas.text(line, TEXT_FONT, 400, font, sx + pad_x, y, text_w + 1.0, line_h, Align::Left, color(c, 1.0));
        }
        if self.canvas.end().is_ok() {
            self.canvas.present(self.hwnd, box_x - shadow, box_y - shadow);
        }
    }
}
