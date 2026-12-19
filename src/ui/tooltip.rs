//! The hover box, drawn like Windows 11's: rounded, soft shadow, in the taskbar's light or dark mode.

use crate::model::{graph_lines, graph_top, hover_anchor_x, hover_bar_heights, hover_box_x, number, px, Rect, Rgb, Theme, RED};
use crate::ui::render::{color, Align, Canvas, TEXT_FONT};
use crate::system::win;
use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::UI::WindowsAndMessaging::*;

/// The graph shown under the values when the widget is only a status dot.
pub struct Graph {
    pub history: Vec<Option<[f64; 6]>>,
    /// The widget's color, for the wire with the most current.
    pub color: Rgb,
    pub imbalance: bool,
    /// The decimal separator, for the values under the bars.
    pub sep: String,
    /// The last minute as lines under the bars; without it only the bars show.
    pub chart: bool,
}

/// How tall the bars and the chart under them are; `spacing` is the room between the two.
fn graph_block(graph: Option<&Graph>, gap: f32, bars_block: f32, spacing: f32, line_h: f32, chart_h: f32) -> f32 {
    match graph {
        Some(g) if g.chart => gap + bars_block + line_h + chart_h,
        Some(_) => gap + bars_block - spacing,
        None => 0.0,
    }
}

/// How solid the box's own color is over the blur. Never less than what Windows' own menus keep their
/// text readable with, whatever lies behind them.
fn blur_fill(opacity: u8) -> f32 {
    0.6 + 0.4 * opacity.min(100) as f32 / 100.0
}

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
    /// The alarm's color, red unless chosen otherwise.
    pub warning: Rgb,
    /// On Windows' acrylic blur (a plain window with a backdrop) instead of a solid, self-shadowed box.
    blurred: bool,
    /// How much of the box's own color lies over the blur, in percent.
    pub opacity: u8,
    /// The light or dark look the blur was last given.
    look: Option<Theme>,
}

impl Drop for Tip {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

impl Tip {
    /// `blurred`: on Windows' acrylic blur, which needs a different kind of window, so changing it
    /// means a new Tip.
    pub fn new(instance: HINSTANCE, blurred: bool) -> Option<Tip> {
        let hwnd = unsafe {
            // The blurred box uses the menus' window class: the same backdrop and painting.
            let (ex, class) = if blurred {
                (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TRANSPARENT, w!("WireViewTaskbarMenu"))
            } else {
                (WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TRANSPARENT, w!("WireViewTaskbarTip"))
            };
            CreateWindowExW(ex, class, w!(""), WS_POPUP, 0, 0, 1, 1, None, None, instance, None).ok()?
        };
        Some(Tip { hwnd, canvas: Canvas::new().ok()?, shown: false, anchor: None, warning: RED, blurred, opacity: 70, look: None })
    }

    pub fn visible(&self) -> bool {
        self.shown
    }

    /// Shows the box above the widget, centred on the mouse (or the widget's nearest edge).
    pub fn show(&mut self, lines: &[String], graph: Option<&Graph>, scale: f32, widget: Rect, theme: Theme) {
        let mut cursor = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut cursor);
        }
        self.anchor = Some((widget, hover_anchor_x(widget, cursor.x)));
        self.draw(lines, graph, scale, theme);
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            let _ = SetWindowPos(self.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
        self.shown = true;
    }

    /// New values while it's open.
    pub fn update(&mut self, lines: &[String], graph: Option<&Graph>, scale: f32, theme: Theme) {
        if self.shown {
            self.draw(lines, graph, scale, theme);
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

    fn draw(&mut self, lines: &[String], graph: Option<&Graph>, scale: f32, theme: Theme) {
        let Some((widget, cursor_x)) = self.anchor else { return };
        let dark = theme.dark;
        let (background, border, ink) = if let Some(c) = theme.contrast {
            (c.window, c.text, c.text)
        } else if dark {
            (Rgb(44, 44, 44), Rgb(70, 70, 70), Rgb(255, 255, 255))
        } else {
            (Rgb(249, 249, 249), Rgb(229, 229, 229), Rgb(26, 26, 26))
        };
        let font = px(12.0, scale) as f32;
        let (pad_x, pad_y) = (px(9.0, scale) as f32, px(6.0, scale) as f32);
        // Windows draws the blurred box's shadow and edge itself.
        let shadow = if self.blurred { 0 } else { px(6.0, scale) };
        // A contrast theme wants its own solid background, and nothing faint in the graph.
        let solid = theme.contrast.is_some();
        let faint = |alpha: f32| color(ink, if solid { 1.0 } else { alpha });
        let fill = if self.blurred && !solid { blur_fill(self.opacity) } else { 1.0 };
        let radius = px(8.0, scale) as f32; // a flyout's corners in Windows 11

        let mut text_w: f32 = 0.0;
        let mut line_h: f32 = self.canvas.measure("Wire", TEXT_FONT, 400, font).1;
        for line in lines {
            let (w, h) = self.canvas.measure(line, TEXT_FONT, 400, font);
            text_w = text_w.max(w);
            line_h = line_h.max(h);
        }
        // The graph: a caption line, then the lines themselves.
        let (graph_w, graph_h) = (text_w.max(px(200.0, scale) as f32), px(48.0, scale) as f32);
        let gap = if lines.is_empty() { 0.0 } else { px(8.0, scale) as f32 };
        // Above the graph: a bar per wire, its value underneath.
        let bars_h = px(40.0, scale) as f32;
        let spacing = px(10.0, scale) as f32;
        let bars_block = bars_h + px(4.0, scale) as f32 + line_h + spacing;
        let graph_block = graph_block(graph, gap, bars_block, spacing, line_h, graph_h);
        let content_w = if graph.is_some() { graph_w } else { text_w };
        let box_w = (content_w + 2.0 * pad_x).ceil() as i32;
        let box_h = (line_h * lines.len() as f32 + graph_block + 2.0 * pad_y).ceil() as i32;
        let (w, h) = (box_w + 2 * shadow, box_h + 2 * shadow);

        // Above the widget, centred on the mouse, kept on the widget's screen.
        let screen = win::monitor_rect(win::monitor_at(widget), false).unwrap_or(widget);
        let box_x = hover_box_x(screen, cursor_x, box_w);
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
        if self.blurred {
            // Square: Windows rounds the window's corners.
            self.canvas.fill_round_rect(0.0, 0.0, box_w as f32, box_h as f32, 0.0, color(background, fill));
        } else {
            self.canvas.fill_round_rect(sx, sy, box_w as f32, box_h as f32, radius, color(background, 1.0));
            self.canvas.stroke_round_rect(sx + 0.5, sy + 0.5, box_w as f32 - 1.0, box_h as f32 - 1.0, radius, color(border, 1.0), 1.0);
        }
        for (i, line) in lines.iter().enumerate() {
            let c = if i == 0 && line == crate::lang::t().hover_imbalance { self.warning } else { ink };
            let y = sy + pad_y + i as f32 * line_h;
            // A wire's volts stand under each other, at the right.
            let (left, right) = line.split_once("  ").unwrap_or((line, ""));
            self.canvas.text(left, TEXT_FONT, 400, font, sx + pad_x, y, text_w + 1.0, line_h, Align::Left, color(c, 1.0));
            if !right.is_empty() {
                self.canvas.text(right, TEXT_FONT, 400, font, sx + pad_x, y, text_w, line_h, Align::Right, color(c, 1.0));
            }
        }
        if let Some(g) = graph {
            let gx = sx + pad_x;
            let top = graph_top(&g.history);
            let bar_color = color(if g.imbalance { self.warning } else { g.color }, 1.0);
            let bars_y = sy + pad_y + lines.len() as f32 * line_h + gap;
            if let Some(now) = g.history.iter().rev().flatten().next() {
                let slot = graph_w / 6.0;
                let bar_w = px(12.0, scale) as f32;
                let heights = hover_bar_heights(now, top, bars_h, px(2.0, scale) as f32);
                for (i, h) in heights.iter().enumerate() {
                    let x = (gx + slot * i as f32 + (slot - bar_w) / 2.0).round();
                    let radius = px(3.0, scale) as f32;
                    self.canvas.fill_round_rect(x, bars_y, bar_w, bars_h, radius, color(ink, 0.08));
                    self.canvas.fill_round_rect(x, bars_y + bars_h - h, bar_w, *h, radius.min(h / 2.0), bar_color);
                    let label = number(now[i], 1, &g.sep);
                    self.canvas.text(&label, TEXT_FONT, 400, font, gx + slot * i as f32, bars_y + bars_h + px(4.0, scale) as f32, slot, line_h, Align::Center, faint(0.8));
                }
            }
            // The last minute, unless it is turned off.
            if g.chart {
                let cap_y = bars_y + bars_block;
                let caption = faint(0.45);
                self.canvas.text(crate::lang::t().graph_caption, TEXT_FONT, 400, font, gx, cap_y, graph_w, line_h, Align::Left, caption);
                self.canvas.text(&format!("{} A", top), TEXT_FONT, 400, font, gx, cap_y, graph_w, line_h, Align::Right, caption);
                let gy = cap_y + line_h;
                // Grid: the bottom (0 A) and halfway.
                self.canvas.fill_round_rect(gx, gy + graph_h - 1.0, graph_w, 1.0, 0.0, color(ink, 0.18));
                self.canvas.fill_round_rect(gx, gy + (graph_h / 2.0).round(), graph_w, 1.0, 0.0, color(ink, 0.08));
                let wires = graph_lines(&g.history, graph_w, graph_h - 1.0, top);
                // The wire with the most current now stands out; the others stay in the background.
                let newest = g.history.iter().rev().flatten().next();
                let hi = newest.map(|r| (0..6).fold(0, |b, i| if r[i] > r[b] { i } else { b }));
                let line_w = px(1.0, scale).max(1) as f32;
                for (i, runs) in wires.iter().enumerate() {
                    if Some(i) == hi {
                        continue;
                    }
                    for run in runs {
                        self.canvas.polyline(run, gx, gy, faint(0.35), line_w);
                    }
                }
                if let Some(i) = hi {
                    let c = if g.imbalance { self.warning } else { g.color };
                    for run in &wires[i] {
                        self.canvas.polyline(run, gx, gy, color(c, 1.0), line_w * 1.5);
                    }
                }
            }
        }
        if self.canvas.end().is_err() {
            return;
        }
        if !self.blurred {
            self.canvas.present(self.hwnd, box_x - shadow, box_y - shadow);
            return;
        }
        unsafe {
            if self.look != Some(theme) {
                crate::ui::popup::system_look(self.hwnd, theme);
                SendMessageW(self.hwnd, WM_NCACTIVATE, WPARAM(1), LPARAM(0));
                self.look = Some(theme);
            }
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, self.canvas.dc().0 as isize);
            let _ = SetWindowPos(self.hwnd, None, box_x, box_y, box_w, box_h, SWP_NOZORDER | SWP_NOACTIVATE);
            let _ = windows::Win32::Graphics::Gdi::InvalidateRect(self.hwnd, None, false);
            let _ = windows::Win32::Graphics::Gdi::UpdateWindow(self.hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn graph(chart: bool) -> Graph {
        Graph { history: vec![Some([1.0; 6])], color: Rgb(0, 120, 212), imbalance: false, sep: ",".into(), chart }
    }

    #[test]
    fn the_blur_never_takes_over() {
        for (opacity, fill) in [(0, 0.6), (50, 0.8), (100, 1.0), (255, 1.0)] {
            assert!((blur_fill(opacity) - fill).abs() < 0.001, "{opacity}");
        }
    }

    #[test]
    fn without_the_chart_the_bars_stay() {
        // gap 8, bars 60 of which 10 space under them, a line 16, the chart 48
        assert_eq!(graph_block(Some(&graph(true)), 8.0, 60.0, 10.0, 16.0, 48.0), 8.0 + 60.0 + 16.0 + 48.0);
        assert_eq!(graph_block(Some(&graph(false)), 8.0, 60.0, 10.0, 16.0, 48.0), 8.0 + 60.0 - 10.0);
        assert_eq!(graph_block(None, 8.0, 60.0, 10.0, 16.0, 48.0), 0.0);
    }
}
