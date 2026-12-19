//! What the widget shows and where: choices, colors, sizes, labels and placement rules.

use crate::device::Frame;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarColor {
    Blue,
    /// White on a dark taskbar, black on a light one: the clock's color.
    White,
    /// The accent color chosen in Windows' settings.
    Accent,
    /// A color picked in the settings window.
    Custom(Rgb),
}

/// Readings kept for the graph in the hover box: one a second, the last minute.
pub const HISTORY: usize = 60;

/// Each wire's line in a `w` x `h` graph of the last HISTORY readings, newest at the right edge, 0 A at
/// the bottom and `top_a` at the top. A missing reading breaks the line, so each wire is a list of runs.
pub fn graph_lines(history: &[Option<[f64; 6]>], w: f32, h: f32, top_a: f64) -> Vec<Vec<Vec<(f32, f32)>>> {
    let first_slot = HISTORY.saturating_sub(history.len());
    let skip = history.len().saturating_sub(HISTORY);
    let x = |slot: usize| w * slot as f32 / (HISTORY - 1) as f32;
    let y = |a: f64| h - h * (a / top_a).clamp(0.0, 1.0) as f32;
    (0..6)
        .map(|wire| {
            let mut runs: Vec<Vec<(f32, f32)>> = Vec::new();
            let mut open = false;
            for (i, reading) in history.iter().skip(skip).enumerate() {
                match reading {
                    Some(r) => {
                        let p = (x(first_slot + i), y(r[wire]));
                        if open {
                            runs.last_mut().unwrap().push(p);
                        } else {
                            runs.push(vec![p]);
                            open = true;
                        }
                    }
                    None => open = false,
                }
            }
            runs
        })
        .collect()
}

/// The Graph style's line: all six wires' current added up, over the last minute, in a `w` x `h` area,
/// newest at the right edge and scaled like the hover box's graph. A missing reading breaks the line.
pub fn total_line(history: &[Option<[f64; 6]>], w: f32, h: f32) -> Vec<Vec<(f32, f32)>> {
    let totals: Vec<Option<[f64; 6]>> = history.iter().map(|r| r.map(|r| [r.iter().sum(); 6])).collect();
    graph_lines(&totals, w, h, graph_top(&totals)).swap_remove(0)
}

/// The bars in the status dot's hover box: on the graph's scale (`top_a` fills `h`), never shorter than
/// `min`, so a wire without current still shows.
pub fn hover_bar_heights(currents: &[f64; 6], top_a: f64, h: f32, min: f32) -> [f32; 6] {
    currents.map(|a| (h * (a / top_a).clamp(0.0, 1.0) as f32).max(min))
}

/// The graph's top: the first of 1, 2, 5, 10, 15, 20 ... A at or above the highest reading, so the lines
/// fill the graph at idle as well as under load.
pub fn graph_top(history: &[Option<[f64; 6]>]) -> f64 {
    let peak = history.iter().flatten().flat_map(|r| r.iter().copied()).fold(0.0, f64::max);
    match [1.0, 2.0, 5.0, 10.0].into_iter().find(|&t| peak <= t) {
        Some(t) => t,
        None => (peak / 5.0).ceil() * 5.0,
    }
}

/// The number Windows gives a display ("\\.\DISPLAY2" is 2), as in Settings > Display.
pub fn display_number(device: &str) -> Option<u8> {
    device.strip_prefix("\\\\.\\DISPLAY")?.parse().ok()
}

/// The accent colors Windows 11 Settings offers, in its order.
const WINDOWS_COLORS: [u32; 48] = [
    0xFFB900, 0xFF8C00, 0xF7630C, 0xCA5010, 0xDA3B01, 0xEF6950, 0xD13438, 0xFF4343, //
    0xE74856, 0xE81123, 0xEA005E, 0xC30052, 0xE3008C, 0xBF0077, 0xC239B3, 0x9A0089, //
    0x0078D4, 0x0063B1, 0x8E8CD8, 0x6B69D6, 0x8764B8, 0x744DA9, 0xB146C2, 0x881798, //
    0x0099BC, 0x2D7D9A, 0x00B7C3, 0x038387, 0x00B294, 0x018574, 0x00CC6A, 0x10893E, //
    0x7A7574, 0x5D5A58, 0x68768A, 0x515C6B, 0x567C73, 0x486860, 0x498205, 0x107C10, //
    0x767676, 0x4C4A48, 0x69797E, 0x4A5459, 0x647C64, 0x525E54, 0x847545, 0x7E735F,
];

/// A color's hue in degrees, or None for a grey (too little saturation to tell).
fn hue(c: Rgb) -> Option<f32> {
    let (r, g, b) = (c.0 as f32, c.1 as f32, c.2 as f32);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    if max == 0.0 || (max - min) / max < 0.2 {
        return None;
    }
    Some(if max == r {
        (60.0 * (g - b) / (max - min)).rem_euclid(360.0)
    } else if max == g {
        60.0 * (b - r) / (max - min) + 120.0
    } else {
        60.0 * (r - g) / (max - min) + 240.0
    })
}

/// Whether `c` could be mistaken for one of the widget's signals: grey is "no reading", and `other`
/// is the other signal (the warning color, or the normal color when picking a warning color). A hue
/// within 15 degrees counts as the same.
pub fn clashes(c: Rgb, other: Rgb) -> bool {
    match (hue(c), hue(other)) {
        (None, _) => true,
        (Some(a), Some(b)) => {
            let d = (a - b).abs();
            d.min(360.0 - d) < 15.0
        }
        (Some(_), None) => false,
    }
}

/// The colors to pick from: Windows' own, without greys and without those that look like `other`.
pub fn custom_palette(other: Rgb) -> Vec<Rgb> {
    WINDOWS_COLORS.iter().map(|&c| Rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)).filter(|&c| !clashes(c, other)).collect()
}

/// Every color the Color card shows, in order: blue (the default), white, Windows' accent color, then
/// Windows' colors that don't look like the warning color, then the last color picked under "More
/// colors" if it isn't one of those.
pub fn color_choices(warning: Rgb, custom: Rgb) -> Vec<BarColor> {
    let mut list: Vec<BarColor> = BarColor::ALL.to_vec();
    list.extend(custom_palette(warning).into_iter().map(BarColor::Custom));
    if !list.contains(&BarColor::Custom(custom)) && !clashes(custom, warning) {
        list.push(BarColor::Custom(custom));
    }
    list
}

/// Every color the Warning color card shows: red (None, the default), then Windows' colors that
/// don't look like the normal color, then the last one picked under "More colors" if it's new.
pub fn warning_choices(normal: Rgb, custom: Rgb) -> Vec<Option<Rgb>> {
    let mut list: Vec<Option<Rgb>> = vec![None];
    list.extend(custom_palette(normal).into_iter().map(Some));
    if custom != RED && !list.contains(&Some(custom)) && !clashes(custom, normal) {
        list.push(Some(custom));
    }
    list
}

/// The display choices, named as in Windows Settings: each taskbar's display as (its number, its
/// monitor's name, whether it's the main one). The main display comes first, as 0. Two monitors of
/// the same model get their numbers; one without a name is called by its number.
pub fn display_labels(displays: &[(u8, Option<String>, bool)]) -> Vec<(u8, String)> {
    let t = crate::lang::t();
    let label = |(n, name, _): &(u8, Option<String>, bool)| match name {
        Some(name) if displays.iter().filter(|d| d.1.as_ref() == Some(name)).count() > 1 => format!("{name} {n}"),
        Some(name) => name.clone(),
        None => crate::lang::fill(t.display_n, &[&n.to_string()]),
    };
    let mut list: Vec<(u8, String)> = displays.iter().filter(|d| d.2).map(|d| (0, crate::lang::fill(t.main_display, &[&label(d)]))).collect();
    list.extend(displays.iter().filter(|d| !d.2).map(|d| (d.0, label(d))));
    list
}

/// How long the chosen display's taskbar must be gone before the widget moves to the main taskbar.
pub const MISSING_TASKBAR_MS: u64 = 3000;

/// Which taskbar shows the widget: the one on display `wanted` (0: the main one), or the main one when
/// that display has had no taskbar for a while (unplugged, or Windows shows the taskbar on the main
/// display only). Until then none, so a moment of Explorer not listing it doesn't make the widget jump.
/// `taskbars`: each taskbar's display number and whether it's the main taskbar.
pub fn choose_taskbar(wanted: u8, taskbars: &[(u8, bool)], wanted_missing_ms: u64) -> Option<usize> {
    let main = taskbars.iter().position(|t| t.1);
    if wanted == 0 {
        return main;
    }
    match taskbars.iter().position(|t| t.0 == wanted) {
        Some(i) => Some(i),
        None if wanted_missing_ms >= MISSING_TASKBAR_MS => main,
        None => None,
    }
}

/// Light or dark for the menu, hover box and windows: Windows' own setting unless chosen here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeMode {
    System,
    Light,
    Dark,
}

impl ThemeMode {
    pub const ALL: [ThemeMode; 3] = [ThemeMode::System, ThemeMode::Light, ThemeMode::Dark];
    pub fn name(self) -> &'static str {
        match self {
            ThemeMode::System => "System",
            ThemeMode::Light => "Light",
            ThemeMode::Dark => "Dark",
        }
    }
    /// What the settings call it.
    pub fn label(self) -> &'static str {
        let t = crate::lang::t();
        match self {
            ThemeMode::System => t.system,
            ThemeMode::Light => t.light,
            ThemeMode::Dark => t.dark,
        }
    }
    /// Dark or not, given whether Windows is dark.
    pub fn dark(self, system_dark: bool) -> bool {
        match self {
            ThemeMode::System => system_dark,
            ThemeMode::Light => false,
            ThemeMode::Dark => true,
        }
    }
}

/// The taskbar's look: light or dark mode, and the accent color in the shade Windows uses on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Theme {
    pub dark: bool,
    pub accent: Rgb,
    /// The colors of a Windows contrast theme, while one is on: they replace all others.
    pub contrast: Option<Contrast>,
}

/// What a Windows contrast theme colors, as chosen in Settings > Accessibility > Contrast themes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Contrast {
    pub window: Rgb,
    pub text: Rgb,
    pub highlight: Rgb,
    pub highlight_text: Rgb,
    pub button: Rgb,
    pub button_text: Rgb,
    pub disabled: Rgb,
}

impl Contrast {
    /// The look a contrast theme makes: dark or light by its own background, with its highlight color
    /// as the accent.
    pub fn theme(self) -> Theme {
        let Rgb(r, g, b) = self.window;
        let dark = 299 * r as u32 + 587 * g as u32 + 114 * b as u32 <= 128_000;
        Theme { dark, accent: self.highlight, contrast: Some(self) }
    }
}

/// The looks. BarsHighest is the default.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    /// Six bars plus the highest wire's current.
    BarsHighest,
    /// The six values as numbers in two rows of three.
    Numbers,
    /// Six stacked horizontal meters plus the highest wire's current.
    Meters,
    /// Six bars plus the highest wire's current and the total power.
    BarsHighestPower,
    /// Only a small dot in the status color: the least on the taskbar. Hover for the values.
    /// The last minute of total power as a line, with the highest wire's current and the power.
    Graph,
    Dot,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextWeight {
    Regular,
    Semibold,
    Bold,
}

impl BarColor {
    pub const ALL: [BarColor; 3] = [BarColor::Blue, BarColor::White, BarColor::Accent];
    pub fn name(self) -> &'static str {
        match self {
            BarColor::Blue => "Blue",
            BarColor::White => "White",
            BarColor::Accent => "Accent",
            BarColor::Custom(_) => "Custom",
        }
    }
    /// What the settings call it.
    pub fn label(self, theme: Theme) -> &'static str {
        let t = crate::lang::t();
        match self {
            BarColor::Blue => t.blue,
            BarColor::White if theme.dark => t.white,
            BarColor::White => t.black,
            BarColor::Accent => t.accent_color,
            BarColor::Custom(_) => t.custom,
        }
    }
    /// The color itself (without alarm or missing reading).
    pub fn rgb(self, theme: Theme) -> Rgb {
        match self {
            BarColor::Blue => BLUE,
            BarColor::White if theme.dark => WHITE,
            BarColor::White => INK,
            BarColor::Accent => theme.accent,
            BarColor::Custom(c) => c,
        }
    }
}

impl Style {
    pub const ALL: [Style; 6] = [Style::BarsHighest, Style::Numbers, Style::Meters, Style::BarsHighestPower, Style::Graph, Style::Dot];
    pub fn name(self) -> &'static str {
        match self {
            Style::BarsHighest => "BarsHighest",
            Style::Numbers => "Numbers",
            Style::Meters => "Meters",
            Style::BarsHighestPower => "BarsHighestPower",
            Style::Graph => "Graph",
            Style::Dot => "Dot",
        }
    }
    /// What the settings call it; the two-line style names what its second line shows.
    pub fn label(self, second: SecondLine) -> String {
        let lang = crate::lang::current();
        let t = lang.texts();
        match self {
            Style::BarsHighest => t.style_bars.into(),
            Style::Numbers => t.style_numbers.into(),
            Style::Meters => t.style_meters.into(),
            Style::BarsHighestPower => {
                let name = second.label();
                crate::lang::fill(t.style_bars_second, &[&if lang.lowercase_inside() { name.to_lowercase() } else { name }])
            }
            Style::Graph => t.style_graph.into(),
            Style::Dot => t.style_dot.into(),
        }
    }
    /// Size in logical pixels (96 DPI).
    pub fn logical_size(self) -> (i32, i32) {
        match self {
            Style::Numbers => (76, HEIGHT),
            Style::Meters => (96, HEIGHT),
            Style::Dot => (16, HEIGHT),
            _ => (100, HEIGHT),
        }
    }
}

impl TextWeight {
    /// Menu order: the default first.
    pub const MENU_ORDER: [TextWeight; 3] = [TextWeight::Semibold, TextWeight::Regular, TextWeight::Bold];
    pub fn name(self) -> &'static str {
        match self {
            TextWeight::Regular => "Regular",
            TextWeight::Semibold => "Semibold",
            TextWeight::Bold => "Bold",
        }
    }
    /// What the settings call it.
    pub fn label(self) -> &'static str {
        let t = crate::lang::t();
        match self {
            TextWeight::Regular => t.regular,
            TextWeight::Semibold => t.semibold,
            TextWeight::Bold => t.bold,
        }
    }
    /// DirectWrite font weight.
    pub fn value(self) -> i32 {
        match self {
            TextWeight::Regular => 400,
            TextWeight::Semibold => 600,
            TextWeight::Bold => 700,
        }
    }
}

pub const HEIGHT: i32 = 40;

// ---- colors ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

pub const BLUE: Rgb = Rgb(14, 165, 224);
pub const RED: Rgb = Rgb(232, 46, 46);
pub const GREY: Rgb = Rgb(128, 128, 128);
pub const WHITE: Rgb = Rgb(255, 255, 255);
/// Text on a light taskbar, like the clock's.
pub const INK: Rgb = Rgb(26, 26, 26);

/// Bar color: the warning color (red, unless chosen otherwise) on the imbalance alarm, grey without a
/// reading, otherwise the user's choice.
pub fn bar_color(choice: BarColor, imbalance: bool, has_data: bool, theme: Theme, warning: Rgb) -> Rgb {
    if !has_data {
        GREY
    } else if imbalance {
        warning
    } else {
        choice.rgb(theme)
    }
}

/// Text color: the clock's (white on dark, black on light), the warning color on the alarm, grey
/// without a reading.
pub fn text_color(imbalance: bool, has_data: bool, theme: Theme, warning: Rgb) -> Rgb {
    if !has_data {
        GREY
    } else if imbalance {
        warning
    } else if theme.dark {
        WHITE
    } else {
        INK
    }
}

// ---- bars and labels ----

/// Current that fills a bar, the same scale as the official app.
pub const FULL_SCALE_A: f64 = 10.0;

/// Length in pixels for a current; never below `min` so an idle wire still shows a stub.
pub fn bar_length(current_a: f64, max: i32, min: i32) -> i32 {
    let fraction = (current_a / FULL_SCALE_A).clamp(0.0, 1.0);
    ((fraction * max as f64).round() as i32).max(min)
}

/// Index of the wire carrying the most current (the first one on a tie).
pub fn highest_index(currents: &[f64; 6]) -> usize {
    let mut best = 0;
    for i in 1..6 {
        if currents[i] > currents[best] {
            best = i;
        }
    }
    best
}

/// A number with `decimals` places and the user's decimal separator ("0,7").
pub fn number(value: f64, decimals: usize, separator: &str) -> String {
    let s = format!("{:.*}", decimals, value);
    if separator == "." { s } else { s.replace('.', separator) }
}

pub fn amps_label(current_a: Option<f64>, sep: &str) -> String {
    current_a.map_or("—".into(), |a| format!("{} A", number(a, 1, sep)))
}

/// The sound of the alarm notification: one of Windows' own notification sounds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlarmSound {
    /// Windows' alarm clock sounds, 1 to 10.
    Alarm(u8),
    Reminder,
    Notification,
    Message,
    Mail,
    Silent,
}

impl AlarmSound {
    pub const ALL: [AlarmSound; 15] = {
        use AlarmSound::*;
        [Alarm(1), Alarm(2), Alarm(3), Alarm(4), Alarm(5), Alarm(6), Alarm(7), Alarm(8), Alarm(9), Alarm(10), Reminder, Notification, Message, Mail, Silent]
    };
    pub fn name(self) -> String {
        match self {
            AlarmSound::Reminder => "Reminder".into(),
            AlarmSound::Notification => "Notification".into(),
            AlarmSound::Message => "Message".into(),
            AlarmSound::Mail => "Mail".into(),
            AlarmSound::Alarm(n) => format!("Alarm {n}"),
            AlarmSound::Silent => "None".into(),
        }
    }
    /// What the settings call it.
    pub fn label(self) -> String {
        let t = crate::lang::t();
        match self {
            AlarmSound::Reminder => t.sound_reminder.into(),
            AlarmSound::Notification => t.sound_notification.into(),
            AlarmSound::Message => t.sound_message.into(),
            AlarmSound::Mail => t.sound_mail.into(),
            AlarmSound::Alarm(n) => crate::lang::fill(t.sound_alarm, &[&n.to_string()]),
            AlarmSound::Silent => t.sound_none.into(),
        }
    }
    /// Whether Windows plays it with an alarm notification; for any other sound it would play Alarm 1.
    pub fn in_toast(self) -> bool {
        matches!(self, AlarmSound::Alarm(_))
    }
    /// Windows' name for the sound; None for silence.
    pub fn event(self) -> Option<String> {
        Some(match self {
            AlarmSound::Reminder => "Notification.Reminder".into(),
            AlarmSound::Notification => "Notification.Default".into(),
            AlarmSound::Message => "Notification.IM".into(),
            AlarmSound::Mail => "Notification.Mail".into(),
            AlarmSound::Alarm(1) => "Notification.Looping.Alarm".into(),
            AlarmSound::Alarm(n) => format!("Notification.Looping.Alarm{n}"),
            AlarmSound::Silent => return None,
        })
    }
}

/// What the two-line style shows under the highest wire.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecondLine {
    Power,
    /// The hotter of the WireView's own sensors at the input and output connector.
    Connector,
    /// The external sensors that come with the WireView Pro II (10k NTC, on 5 and 20 cm cables).
    Sensor1,
    Sensor2,
}

impl SecondLine {
    pub const ALL: [SecondLine; 4] = [SecondLine::Power, SecondLine::Connector, SecondLine::Sensor1, SecondLine::Sensor2];
    pub fn name(self) -> &'static str {
        match self {
            SecondLine::Power => "Power",
            SecondLine::Connector => "Connector",
            SecondLine::Sensor1 => "Sensor 1",
            SecondLine::Sensor2 => "Sensor 2",
        }
    }
    /// What the settings call it.
    pub fn label(self) -> String {
        let t = crate::lang::t();
        match self {
            SecondLine::Power => t.power.into(),
            SecondLine::Connector => t.connector.into(),
            SecondLine::Sensor1 => crate::lang::fill(t.sensor, &["1"]),
            SecondLine::Sensor2 => crate::lang::fill(t.sensor, &["2"]),
        }
    }
}

/// An external sensor's reading, or None when it isn't plugged in (the WireView then reports -100 °C).
pub fn probe(t: f64) -> Option<f64> {
    (t > -50.0 && t < 150.0).then_some(t)
}

/// The second line's text, as "456 W" or "41 °C"; "—" without a reading.
pub fn second_line_label(choice: SecondLine, frame: Option<&Frame>, sep: &str) -> String {
    let Some(f) = frame else { return "—".into() };
    let temp = match choice {
        SecondLine::Power => return watts_label(Some(f.total_w), sep),
        SecondLine::Connector => Some(f.temps_c[0].max(f.temps_c[1])),
        SecondLine::Sensor1 => probe(f.temps_c[2]),
        SecondLine::Sensor2 => probe(f.temps_c[3]),
    };
    temp.map_or("—".into(), |t| format!("{} °C", number(t, 0, sep)))
}

pub fn watts_label(watts: Option<f64>, sep: &str) -> String {
    watts.map_or("—".into(), |w| format!("{} W", number(w, 0, sep)))
}

/// Amps without unit, to fit in the numbers grid ("0,7").
pub fn short_label(current_a: Option<f64>, sep: &str) -> String {
    current_a.map_or("—".into(), |a| number(a, 1, sep))
}

/// The hover text: the alarm, every wire's current and voltage, total power and temperatures.
/// The status dot's hover box: just the graph, with a line only for an alarm or a missing reading.
pub fn dot_tooltip_lines(frame: Option<&Frame>, imbalance: bool, sep: &str) -> Vec<String> {
    match frame {
        None => tooltip_lines(None, imbalance, sep),
        Some(_) if imbalance => vec![crate::lang::t().hover_imbalance.into()],
        Some(_) => Vec::new(),
    }
}

pub fn tooltip_lines(frame: Option<&Frame>, imbalance: bool, sep: &str) -> Vec<String> {
    use crate::lang::fill;
    let t = crate::lang::t();
    let Some(f) = frame else {
        return vec![t.hover_not_found.into()];
    };
    let mut lines = Vec::new();
    if imbalance {
        lines.push(t.hover_imbalance.into());
    }
    for i in 0..6 {
        lines.push(fill(t.hover_wire, &[&(i + 1).to_string(), &number(f.current_a[i], 2, sep), &number(f.voltage_v[i], 2, sep)]));
    }
    lines.push(fill(t.hover_total, &[&number(f.total_w, 1, sep)]));
    lines.push(fill(t.hover_temp, &[&number(f.temps_c[0], 1, sep), &number(f.temps_c[1], 1, sep)]));
    // Unplugged external probes read -100 °C; anything outside this range is not a real probe.
    for (i, &t) in f.temps_c.iter().enumerate().skip(2) {
        if let Some(t) = probe(t) {
            lines.push(fill(crate::lang::t().hover_sensor, &[&(i - 1).to_string(), &number(t, 1, sep)]));
        }
    }
    lines
}

// ---- whole-pixel layout ----

/// Logical pixels to device pixels, rounded half away from zero.
pub fn px(logical: f32, scale: f32) -> i32 {
    (logical * scale).round() as i32
}

/// `count` positions with one equal whole-pixel pitch, so repeated shapes keep equal gaps at any scale.
pub fn steps(start: f32, pitch: f32, count: usize, scale: f32) -> Vec<i32> {
    let (s, p) = (px(start, scale), px(pitch, scale));
    (0..count as i32).map(|i| s + i * p).collect()
}

// ---- placement ----

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn width(&self) -> i32 {
        self.right - self.left
    }
    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }
    fn intersect(&self, o: &Rect) -> Rect {
        let r = Rect {
            left: self.left.max(o.left),
            top: self.top.max(o.top),
            right: self.right.min(o.right),
            bottom: self.bottom.min(o.bottom),
        };
        if r.right <= r.left || r.bottom <= r.top { Rect::default() } else { r }
    }
}

/// Gap between the widget and the tray area, in pixels.
pub const TRAY_GAP: i32 = 8;

/// Where the hover box is centred: under the mouse while it's over the widget, otherwise at the
/// widget's nearest edge, so the box never shows up away from the taskbar.
pub fn hover_anchor_x(widget: Rect, cursor_x: i32) -> i32 {
    cursor_x.clamp(widget.left, widget.right)
}

/// The hover box's left edge: centred on `center`, kept 4 pixels inside the widget's own screen.
pub fn hover_box_x(screen: Rect, center: i32, box_w: i32) -> i32 {
    (center - box_w / 2).clamp(screen.left + 4, (screen.right - 4 - box_w).max(screen.left + 4))
}

/// Where the widget goes: right edge just left of the tray, centred in the taskbar's height. None when
/// the taskbar is vertical, mostly off-screen (auto-hidden), or there's no room.
pub fn place(taskbar: Rect, tray: Rect, size: (i32, i32), monitor: Rect) -> Option<Rect> {
    if taskbar.width() <= taskbar.height() {
        return None;
    }
    if taskbar.intersect(&monitor).height() < taskbar.height() / 2 {
        return None;
    }
    let (w, h) = size;
    let x = tray.left - TRAY_GAP - w;
    let y = taskbar.top + (taskbar.height() - h) / 2;
    if x < taskbar.left || h > taskbar.height() {
        return None;
    }
    Some(Rect { left: x, top: y, right: x + w, bottom: y + h })
}

pub fn covers(window: Rect, monitor: Rect) -> bool {
    window.left <= monitor.left && window.top <= monitor.top && window.right >= monitor.right && window.bottom >= monitor.bottom
}

/// Whether to get out of the way of a full-screen app: `over_taskbar` are the windows on top of the
/// taskbar, looked for at a few places along it (none where the taskbar itself is on top). When one
/// covers the whole screen the taskbar is out of sight, so the widget goes too, also when something
/// small, such as a game's overlay, lies over that window. Windows' own full-screen verdict isn't used: it misses video players
/// such as Plex, and it's one answer for all screens.
pub fn hides_taskbar(over_taskbar: &[Rect], monitor: Rect) -> bool {
    over_taskbar.iter().any(|r| covers(*r, monitor))
}

/// How long to wait, in milliseconds, before asking for the clock's position again. `poked`: how long
/// ago something happened that can move it; `answered`: whether the position is known already.
pub fn tray_pause(poked: Option<u64>, answered: bool) -> u64 {
    match poked {
        Some(0..=299) => 40,
        Some(300..=1999) => 150,
        _ if answered => 3000,
        _ => 250,
    }
}

/// Where the clock and tray icons start, from the taskbar's parts (their positions on screen): the
/// leftmost one that lies on the taskbar. Pop-ups above it and empty parts don't count.
pub fn tray_left_of(parts: &[Rect], taskbar: Rect) -> Option<i32> {
    parts
        .iter()
        .filter(|r| r.right > r.left && r.left >= taskbar.left && r.right <= taskbar.right && r.top >= taskbar.top && r.bottom <= taskbar.bottom)
        .map(|r| r.left)
        .min()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::tests::frame_bytes;

    #[test]
    fn hover_bars_share_the_graph_scale_and_never_vanish() {
        let h = hover_bar_heights(&[0.5, 1.0, 2.0, 0.0, 3.0, 0.25], 2.0, 40.0, 2.0);
        assert_eq!(h, [10.0, 20.0, 40.0, 2.0, 40.0, 5.0]); // above the scale: full height; 0 A: still a stub
    }

    #[test]
    fn dot_hover_shows_only_the_graph_unless_something_is_wrong() {
        let f = Frame { current_a: [1.0; 6], voltage_v: [12.0; 6], total_w: 72.0, temps_c: [30.0; 4], fault: 0 };
        assert!(dot_tooltip_lines(Some(&f), false, ",").is_empty());
        assert_eq!(dot_tooltip_lines(Some(&f), true, ","), vec!["Current imbalance: check the power connector".to_string()]);
        assert_eq!(dot_tooltip_lines(None, false, ","), tooltip_lines(None, false, ","));
    }

    #[test]
    fn graph_puts_the_newest_reading_at_the_right() {
        let mut h = [None; 3].to_vec();
        h[0] = Some([5.0; 6]);
        h[2] = Some([10.0, 0.0, 5.0, 5.0, 5.0, 5.0]);
        // 3 readings in a 60-slot, 118 x 50 graph: slots 57, 58 and 59, 2 px apart.
        let lines = graph_lines(&h, 118.0, 50.0, 10.0);
        assert_eq!(lines.len(), 6);
        // The gap (no reading) splits each wire's line in two single points.
        assert_eq!(lines[0], vec![vec![(114.0, 25.0)], vec![(118.0, 0.0)]]);
        assert_eq!(lines[1][1], vec![(118.0, 50.0)]);
    }

    #[test]
    fn graph_scale_steps_up_with_the_highest_reading() {
        assert_eq!(graph_top(&[Some([0.56; 6])]), 1.0); // idle: the lines still fill the graph
        assert_eq!(graph_top(&[Some([1.0; 6])]), 1.0);
        assert_eq!(graph_top(&[Some([3.0; 6])]), 5.0);
        assert_eq!(graph_top(&[Some([8.2; 6])]), 10.0);
        assert_eq!(graph_top(&[Some([3.0, 12.4, 0.0, 0.0, 0.0, 0.0]), None]), 15.0);
        assert_eq!(graph_top(&[]), 1.0);
    }

    #[test]
    fn display_numbers_come_from_the_device_name() {
        assert_eq!(display_number("\\\\.\\DISPLAY1"), Some(1));
        assert_eq!(display_number("\\\\.\\DISPLAY12"), Some(12));
        assert_eq!(display_number("\\\\.\\DISPLAY"), None);
        assert_eq!(display_number("garbage"), None);
    }

    #[test]
    fn widget_goes_to_the_chosen_taskbar_or_else_the_main_one() {
        // (display number, is the main taskbar)
        let bars = [(2, true), (1, false), (3, false)];
        assert_eq!(choose_taskbar(0, &bars, 0), Some(0));
        assert_eq!(choose_taskbar(1, &bars, 0), Some(1));
        assert_eq!(choose_taskbar(3, &bars, 0), Some(2));
        assert_eq!(choose_taskbar(2, &bars, 0), Some(0)); // the main display chosen by number
        assert_eq!(choose_taskbar(7, &bars, 10_000), Some(0)); // unplugged: back to the main taskbar
        assert_eq!(choose_taskbar(1, &[], 10_000), None);
    }

    #[test]
    fn a_taskbar_missing_for_a_moment_does_not_send_the_widget_to_the_main_one() {
        // Explorer briefly not listing the other display's taskbar must not make the widget jump.
        let main_only = [(2, true)];
        assert_eq!(choose_taskbar(1, &main_only, 0), None);
        assert_eq!(choose_taskbar(1, &main_only, MISSING_TASKBAR_MS - 1), None);
        assert_eq!(choose_taskbar(1, &main_only, MISSING_TASKBAR_MS), Some(0));
    }

    #[test]
    fn the_clock_area_starts_at_its_leftmost_part_inside_the_taskbar() {
        let taskbar = Rect { left: -2560, top: 1380, right: 0, bottom: 1440 };
        let clock = Rect { left: -117, top: 1380, right: -12, bottom: 1440 };
        let bell = Rect { left: -150, top: 1384, right: -120, bottom: 1436 };
        // The clock's pop-up calendar sits above the taskbar; an empty element has no width.
        let flyout = Rect { left: -400, top: 700, right: 0, bottom: 1370 };
        let empty = Rect { left: -2000, top: 1380, right: -2000, bottom: 1440 };
        assert_eq!(tray_left_of(&[clock, flyout, bell, empty], taskbar), Some(-150));
        assert_eq!(tray_left_of(&[flyout], taskbar), None);
    }

    #[test]
    fn bar_scales_to_ten_amps_with_a_minimum_stub() {
        assert_eq!(bar_length(5.0, 32, 2), 16);
        assert_eq!(bar_length(10.0, 32, 2), 32);
        assert_eq!(bar_length(15.0, 32, 2), 32);
        assert_eq!(bar_length(0.0, 32, 2), 2);
        assert_eq!(bar_length(-1.0, 32, 2), 2);
    }

    #[test]
    fn highest_takes_the_first_on_a_tie() {
        assert_eq!(highest_index(&[1.0, 3.0, 3.0, 0.0, 2.0, 1.0]), 1);
    }

    #[test]
    fn labels_use_the_users_decimal_separator() {
        assert_eq!(amps_label(Some(7.94), ","), "7,9 A");
        assert_eq!(amps_label(Some(7.94), "."), "7.9 A");
        assert_eq!(watts_label(Some(456.4), ","), "456 W");
        assert_eq!(short_label(Some(0.66), ","), "0,7");
        assert_eq!(amps_label(None, ","), "—");
        assert_eq!(watts_label(None, ","), "—");
    }

    #[test]
    fn colors() {
        let dark = Theme { dark: true, accent: Rgb(76, 194, 255), contrast: None };
        assert_eq!(bar_color(BarColor::Blue, false, true, dark, RED), BLUE);
        assert_eq!(bar_color(BarColor::White, false, true, dark, RED), WHITE);
        assert_eq!(bar_color(BarColor::Accent, false, true, dark, RED), Rgb(76, 194, 255));
        assert_eq!(bar_color(BarColor::White, true, true, dark, RED), RED);
        assert_eq!(bar_color(BarColor::Accent, true, true, dark, RED), RED);
        assert_eq!(bar_color(BarColor::Blue, true, false, dark, RED), GREY);
        assert_eq!(text_color(false, true, dark, RED), WHITE);
        assert_eq!(text_color(true, true, dark, RED), RED);
        assert_eq!(text_color(true, false, dark, RED), GREY);
    }

    #[test]
    fn the_warning_color_takes_the_place_of_red() {
        let dark = Theme { dark: true, accent: Rgb(76, 194, 255), contrast: None };
        let orange = Rgb(0xFF, 0x8C, 0x00);
        assert_eq!(bar_color(BarColor::Blue, true, true, dark, orange), orange);
        assert_eq!(text_color(true, true, dark, orange), orange);
        assert_eq!(bar_color(BarColor::Blue, true, false, dark, orange), GREY); // no reading stays grey
        assert_eq!(bar_color(BarColor::Blue, false, true, dark, orange), BLUE);
    }

    #[test]
    fn each_palette_leaves_out_the_other_signal() {
        let orange = Rgb(0xFF, 0x8C, 0x00);
        let windows_red = Rgb(0xE8, 0x11, 0x23);
        let windows_blue = Rgb(0x00, 0x78, 0xD4);
        // With an orange warning, orange isn't offered as the normal color, and red is again.
        let normal = custom_palette(orange);
        assert!(!normal.contains(&orange));
        assert!(normal.contains(&windows_red));
        // The warning colors leave out the normal blue.
        let warning = custom_palette(windows_blue);
        assert!(!warning.contains(&windows_blue));
        assert!(warning.contains(&windows_red));
        // A white normal color leaves out only the greys.
        assert_eq!(custom_palette(WHITE).len(), custom_palette(GREY).len());
    }

    #[test]
    fn theme_choice() {
        assert!(ThemeMode::System.dark(true) && !ThemeMode::System.dark(false));
        assert!(!ThemeMode::Light.dark(true));
        assert!(ThemeMode::Dark.dark(false));
    }

    #[test]
    fn light_taskbar_gets_dark_text_like_the_clock() {
        let light = Theme { dark: false, accent: Rgb(0, 95, 184), contrast: None };
        assert_eq!(text_color(false, true, light, RED), INK);
        assert_eq!(bar_color(BarColor::White, false, true, light, RED), INK); // white would vanish
        assert_eq!(bar_color(BarColor::Accent, false, true, light, RED), Rgb(0, 95, 184));
        assert_eq!(BarColor::White.label(light), "Black");
        assert_eq!(BarColor::White.label(Theme { dark: true, ..light }), "White");
        assert_eq!(BarColor::Accent.label(light), "Accent color");
    }

    #[test]
    fn style_sizes_and_names() {
        assert_eq!(Style::Numbers.logical_size(), (76, 40));
        assert_eq!(Style::Meters.logical_size(), (96, 40));
        assert_eq!(Style::BarsHighest.logical_size(), (100, 40));
        assert_eq!(Style::BarsHighestPower.label(SecondLine::Power), "Bars + highest wire + power");
        assert_eq!(Style::BarsHighestPower.label(SecondLine::Sensor1), "Bars + highest wire + sensor 1");
        assert_eq!(Style::Dot.logical_size(), (16, 40)); // the least taskbar space of all
        assert_eq!(TextWeight::MENU_ORDER[0], TextWeight::Semibold);
    }

    #[test]
    fn steps_have_equal_gaps_at_125_percent() {
        let xs = steps(2.0, 9.0, 6, 1.25);
        let gaps: Vec<i32> = xs.windows(2).map(|w| w[1] - w[0]).collect();
        assert!(gaps.iter().all(|g| *g == gaps[0]), "{gaps:?}");
        assert_eq!(px(11.5, 1.25), 14);
    }

    const MONITOR: Rect = Rect { left: 0, top: 0, right: 2560, bottom: 1440 };
    const TASKBAR: Rect = Rect { left: 0, top: 1380, right: 2560, bottom: 1440 };
    const TRAY: Rect = Rect { left: 2100, top: 1380, right: 2560, bottom: 1440 };

    #[test]
    fn the_hover_box_stays_over_the_widget() {
        let widget = Rect { left: 1000, top: 1400, right: 1100, bottom: 1440 };
        assert_eq!(hover_anchor_x(widget, 1040), 1040); // follows the mouse over the widget
        assert_eq!(hover_anchor_x(widget, 500), 1000); // a click elsewhere, such as in the settings window
        assert_eq!(hover_anchor_x(widget, 2000), 1100);
    }

    #[test]
    fn asks_for_the_clock_often_only_when_it_may_move() {
        assert_eq!(tray_pause(Some(0), true), 40); // the bell appears within a few frames
        assert_eq!(tray_pause(Some(300), true), 150);
        assert_eq!(tray_pause(Some(2000), true), 3000);
        assert_eq!(tray_pause(None, true), 3000); // the clock gets wider with the time
        assert_eq!(tray_pause(None, false), 250);
        assert_eq!(tray_pause(Some(0), false), 40);
    }

    #[test]
    fn hover_box_stays_on_the_widgets_screen() {
        let main = Rect { left: 0, top: 0, right: 2560, bottom: 1440 };
        let left = Rect { left: -2560, top: 0, right: 0, bottom: 1440 };
        assert_eq!(hover_box_x(main, 1000, 200), 900);
        assert_eq!(hover_box_x(left, -1000, 200), -1100);
        assert_eq!(hover_box_x(left, -50, 200), -204); // not onto the main screen next to it
        assert_eq!(hover_box_x(main, 2540, 200), 2356);
        assert_eq!(hover_box_x(main, 10, 200), 4);
        assert_eq!(hover_box_x(main, 10, 5000), 4); // wider than the screen
    }

    #[test]
    fn placed_left_of_the_tray_and_centred() {
        let r = place(TASKBAR, TRAY, (125, 50), MONITOR).unwrap();
        assert_eq!(r, Rect { left: 2100 - 8 - 125, top: 1385, right: 2092, bottom: 1435 });
    }

    #[test]
    fn not_placed_on_vertical_hidden_or_full_taskbar() {
        let vertical = Rect { left: 0, top: 0, right: 60, bottom: 1440 };
        assert!(place(vertical, TRAY, (125, 50), MONITOR).is_none());
        let hidden = Rect { left: 0, top: 1438, right: 2560, bottom: 1498 };
        assert!(place(hidden, TRAY, (125, 50), MONITOR).is_none());
        let crowded = Rect { left: 50, ..TRAY };
        assert!(place(TASKBAR, crowded, (125, 50), MONITOR).is_none());
    }

    #[test]
    fn a_contrast_theme_is_dark_or_light_by_its_own_background() {
        let night = Contrast {
            window: Rgb(0, 0, 0),
            text: WHITE,
            highlight: Rgb(0xD6, 0xB4, 0xFD),
            highlight_text: Rgb(0x2B, 0x2B, 0x2B),
            button: Rgb(0, 0, 0),
            button_text: Rgb(0xFF, 0xEE, 0x32),
            disabled: Rgb(0xA6, 0xA6, 0xA6),
        };
        assert_eq!(night.theme(), Theme { dark: true, accent: night.highlight, contrast: Some(night) });
        let desert = Contrast { window: Rgb(0xFF, 0xFA, 0xEF), text: Rgb(0x3D, 0x3D, 0x3D), ..night };
        assert!(!desert.theme().dark);
    }

    #[test]
    fn hides_only_behind_a_window_that_covers_the_taskbar_and_the_screen() {
        // A video player in full screen on top of the taskbar, even when Windows doesn't call it
        // full screen (Plex): hide.
        assert!(hides_taskbar(&[MONITOR], MONITOR));
        // A maximized window stops above the taskbar; the taskbar itself or nothing at all: stay.
        let maximized = Rect { left: -9, top: -9, right: 2569, bottom: 1389 };
        assert!(!hides_taskbar(&[maximized], MONITOR));
        assert!(!hides_taskbar(&[], MONITOR));
        // A full-screen window on the other screen doesn't cover this one.
        let other = Rect { left: -2560, top: 0, right: 0, bottom: 1440 };
        assert!(!hides_taskbar(&[other], MONITOR));
        // A game with a small overlay of another program on top of it: still hide.
        let overlay = Rect { left: 1130, top: 1380, right: 1430, bottom: 1440 };
        assert!(hides_taskbar(&[overlay, MONITOR], MONITOR));
        assert!(!hides_taskbar(&[overlay], MONITOR));
        assert!(covers(MONITOR, MONITOR));
        assert!(!covers(Rect { bottom: 1380, ..MONITOR }, MONITOR));
    }

    #[test]
    fn tooltip_lists_wires_power_and_real_probes() {
        let f = Frame::parse(&frame_bytes([0.6, 0.9, 1.2, 0.8, 1.0, 0.7], 0)).unwrap();
        let lines = tooltip_lines(Some(&f), false, ",");
        assert_eq!(lines[0], "Wire 1: 0,60 A  12,00 V");
        assert_eq!(lines[6], "Total: 62,4 W");
        assert_eq!(lines[7], "Temp in/out: 25,3 / 30,1 °C");
        assert_eq!(lines.len(), 8); // the unplugged probes are left out
        let alarm = tooltip_lines(Some(&f), true, ",");
        assert_eq!(alarm[0], "Current imbalance: check the power connector");
        assert_eq!(tooltip_lines(None, false, ","), vec!["WireView Pro II: not found or port busy"]);
    }

    fn with_probes(temps: [f64; 4]) -> Frame {
        Frame { current_a: [1.0; 6], voltage_v: [12.0; 6], total_w: 456.4, temps_c: temps, fault: 0 }
    }

    #[test]
    fn plugged_in_sensors_are_listed_by_name() {
        let f = with_probes([30.0, 35.0, 41.26, -100.0]);
        let lines = tooltip_lines(Some(&f), false, ",");
        assert_eq!(lines.last().unwrap(), "Sensor 1: 41,3 °C");
        assert_eq!(lines.len(), 9); // sensor 2 isn't plugged in
    }

    #[test]
    fn second_line_shows_power_or_a_temperature() {
        let f = with_probes([30.4, 35.6, 41.26, -100.0]);
        assert_eq!(second_line_label(SecondLine::Power, Some(&f), ","), "456 W");
        assert_eq!(second_line_label(SecondLine::Connector, Some(&f), ","), "36 °C"); // the hotter of in and out
        assert_eq!(second_line_label(SecondLine::Sensor1, Some(&f), ","), "41 °C");
        assert_eq!(second_line_label(SecondLine::Sensor2, Some(&f), ","), "—"); // not plugged in
        assert_eq!(second_line_label(SecondLine::Connector, None, ","), "—");
    }

    /// Writes assets/icon.ico: `cargo test write_icon -- --ignored`.
    #[test]
    #[ignore]
    fn write_icon() {
        let sizes = [16, 20, 24, 32, 40, 48, 64, 96];
        let images: Vec<Vec<u8>> = sizes
            .iter()
            .map(|&n| {
                let px = crate::ui::render::icon_pixels(n);
                // A 32-bit DIB: header (height counted twice for the mask), pixels bottom-up, empty AND mask.
                let mut d = Vec::new();
                for v in [40u32, n as u32, 2 * n as u32] {
                    d.extend_from_slice(&v.to_le_bytes());
                }
                d.extend_from_slice(&1u16.to_le_bytes());
                d.extend_from_slice(&32u16.to_le_bytes());
                d.extend_from_slice(&[0; 24]);
                for y in (0..n).rev() {
                    d.extend_from_slice(&px[(y * n * 4) as usize..((y + 1) * n * 4) as usize]);
                }
                let mask_row = ((n + 31) / 32 * 4) as usize;
                d.extend(std::iter::repeat_n(0u8, mask_row * n as usize));
                d
            })
            .collect();
        let mut f = Vec::new();
        f.extend_from_slice(&[0, 0, 1, 0]);
        f.extend_from_slice(&(sizes.len() as u16).to_le_bytes());
        let mut offset = 6 + 16 * sizes.len() as u32;
        for (n, img) in sizes.iter().zip(&images) {
            let b = if *n >= 256 { 0 } else { *n as u8 };
            f.extend_from_slice(&[b, b, 0, 0]);
            f.extend_from_slice(&1u16.to_le_bytes());
            f.extend_from_slice(&32u16.to_le_bytes());
            f.extend_from_slice(&(img.len() as u32).to_le_bytes());
            f.extend_from_slice(&offset.to_le_bytes());
            offset += img.len() as u32;
        }
        for img in &images {
            f.extend_from_slice(img);
        }
        std::fs::write(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/icon.ico"), f).unwrap();
    }

    #[test]
    fn displays_are_listed_by_their_monitor_names() {
        let named = |n: &str| Some(n.to_string());
        let list = display_labels(&[(1, named("DELL U2723QE"), true), (2, named("LG ULTRAGEAR"), false)]);
        assert_eq!(list, vec![(0, "DELL U2723QE (main display)".to_string()), (2, "LG ULTRAGEAR".to_string())]);
        // Two of the same monitor get their display numbers; a monitor without a name gets its number.
        let list = display_labels(&[(1, named("DELL P2422H"), true), (3, named("DELL P2422H"), false), (2, None, false)]);
        assert_eq!(
            list,
            vec![(0, "DELL P2422H 1 (main display)".to_string()), (3, "DELL P2422H 3".to_string()), (2, "Display 2".to_string())]
        );
    }

    #[test]
    fn the_custom_palette_leaves_out_alarm_red_and_no_reading_grey() {
        assert!(clashes(RED, RED));
        assert!(clashes(GREY, RED));
        assert!(clashes(Rgb(0xE8, 0x11, 0x23), RED)); // Windows' own red
        assert!(!clashes(Rgb(0x00, 0x78, 0xD4), RED)); // Windows' blue
        assert!(!clashes(Rgb(0xDA, 0x3B, 0x01), RED)); // a deep orange is fine
        let colors = custom_palette(RED);
        assert_eq!(colors.len(), 35);
        assert!(colors.iter().all(|&c| !clashes(c, RED)));
        assert_eq!(colors[0], Rgb(0xFF, 0xB9, 0x00)); // Windows' order
    }

    #[test]
    fn the_color_list_starts_with_blue_white_and_the_accent_color() {
        let list = color_choices(RED, Rgb(0, 120, 212));
        assert_eq!(&list[..3], &[BarColor::Blue, BarColor::White, BarColor::Accent]);
        assert!(list.contains(&BarColor::Custom(Rgb(0x88, 0x17, 0x98))));
        // Nothing that looks like the warning color or grey.
        assert!(!list.iter().skip(3).any(|c| clashes(c.rgb(Theme { dark: true, accent: BLUE, contrast: None }), RED)));
        // A color picked under "More colors" stays in the list, once.
        let own = Rgb(0x12, 0x34, 0xAB);
        let with_own = color_choices(RED, own);
        assert_eq!(with_own.last(), Some(&BarColor::Custom(own)));
        assert_eq!(with_own.len(), list.len() + 1);
        assert_eq!(color_choices(RED, Rgb(0x88, 0x17, 0x98)).len(), list.len());
    }

    #[test]
    fn the_warning_list_starts_with_red_and_leaves_out_the_normal_color() {
        let list = warning_choices(BLUE, RED);
        assert_eq!(list[0], None);
        assert!(!list.contains(&Some(RED)));
        assert!(!list.iter().flatten().any(|&c| clashes(c, BLUE)));
        let pink = Rgb(0xE3, 0x00, 0x8C);
        assert!(list.contains(&Some(pink)));
        let own = Rgb(0xFF, 0x66, 0x99);
        assert_eq!(warning_choices(BLUE, own).last(), Some(&Some(own)));
    }

    #[test]
    fn the_graph_style_draws_the_total_current_of_the_last_minute() {
        let r = |a: f64| Some([a / 6.0; 6]);
        // Empty: nothing to draw.
        assert!(total_line(&[], 50.0, 20.0).is_empty());
        // 30 A, then a gap, then 45 A and 15 A: two runs, newest at the right edge.
        let history = vec![r(30.0), None, r(45.0), r(15.0)];
        let runs = total_line(&history, 59.0, 20.0);
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].len(), 1);
        assert_eq!(runs[1].last().unwrap().0, 59.0);
        // Scaled like the hover box graph: 45 A is the highest, the top is 45 A.
        let ys: Vec<f32> = runs.iter().flatten().map(|p| p.1).collect();
        assert_eq!(ys.iter().copied().fold(f32::MAX, f32::min), 0.0);
        assert!((ys[2] - 20.0 * 2.0 / 3.0).abs() < 0.01); // 15 A of 45
    }
}
