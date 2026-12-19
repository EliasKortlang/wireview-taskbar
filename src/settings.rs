//! The user's choices, saved in %APPDATA%\WireViewTaskbar\settings.json, and "Start with Windows".

use crate::lang::Lang;
use crate::model::{AlarmSound, BarColor, Rgb, SecondLine, Style, TextWeight, ThemeMode};
use crate::device::serial::read_string;
use std::path::PathBuf;
use windows::core::HSTRING;
use windows::Win32::System::Registry::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    pub color: BarColor,
    pub style: Style,
    pub weight: TextWeight,
    /// Install new releases from GitHub by itself.
    pub auto_update: bool,
    /// Light or dark menus and windows; System follows Windows.
    pub theme: ThemeMode,
    /// The display whose taskbar shows the widget; 0 is the main display.
    pub display: u8,
    /// A Windows notification when the imbalance alarm goes off.
    pub notify: bool,
    /// The sound of that notification.
    pub alarm_sound: AlarmSound,
    /// What the two-line style shows under the highest wire.
    pub second_line: SecondLine,
    /// The language of menus and windows; None follows Windows.
    pub language: Option<Lang>,
    /// The last color picked under Custom, kept while another color is chosen.
    pub custom: Rgb,
    /// The color of the imbalance alarm; None is red.
    pub warning: Option<Rgb>,
    /// The last warning color picked under Custom, kept while red is chosen; red until one is picked.
    pub warning_custom: Rgb,
    /// The settings window's size in logical pixels; (0, 0) until it is resized.
    pub window: (u16, u16),
    /// The hover box on Windows' blurred acrylic instead of a solid background.
    pub blur: bool,
    /// How much of the hover box's own color lies over the blur, in percent.
    pub blur_opacity: u8,
    /// An icon in the taskbar's notification area, which Windows puts under "Show hidden icons".
    pub tray_icon: bool,
    /// The last minute as a graph in the status dot's hover box.
    pub dot_graph: bool,
    /// Whether a double-click opens the WireView app; None until chosen: then it does once the app is linked.
    pub double_click: Option<bool>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { color: BarColor::Blue, style: Style::BarsHighest, weight: TextWeight::Semibold, auto_update: true, theme: ThemeMode::System, display: 0, notify: true, alarm_sound: AlarmSound::Reminder, second_line: SecondLine::Power, language: None, custom: Rgb(0, 120, 212), warning: None, warning_custom: crate::model::RED, window: (0, 0), blur: false, blur_opacity: 70, tray_icon: true, dot_graph: true, double_click: None }
    }
}

/// A true/false value; anything but false (or a missing key) counts as true.
fn flag(json: &str, key: &str) -> bool {
    let Some(i) = json.find(&format!("\"{key}\"")) else { return true };
    let after = json[i + key.len() + 2..].trim_start().strip_prefix(':').unwrap_or("").trim_start();
    !after.starts_with("false")
}

impl Settings {
    /// Reads the file; anything missing or unknown keeps its default, so this never fails.
    pub fn parse(json: &str) -> Settings {
        let mut s = Settings::default();
        if let Some(c) = string_value(json, "CustomColor").and_then(parse_hex) {
            s.custom = c;
        }
        if let Some(v) = string_value(json, "Color") {
            if let Some(c) = BarColor::ALL.into_iter().find(|c| c.name() == v) {
                s.color = c;
            } else if v == "Custom" {
                s.color = BarColor::Custom(s.custom);
            }
        }
        if let Some(c) = string_value(json, "CustomWarningColor").and_then(parse_hex) {
            s.warning_custom = c;
        }
        if string_value(json, "WarningColor") == Some("Custom") {
            s.warning = Some(s.warning_custom);
        }
        if let Some(v) = string_value(json, "Language") {
            s.language = Lang::ALL.into_iter().find(|l| l.code() == v);
        }
        if let Some((w, h)) = string_value(json, "SettingsWindow").and_then(|v| v.split_once('x')) {
            if let (Ok(w), Ok(h)) = (w.parse(), h.parse()) {
                s.window = (w, h);
            }
        }
        if let Some(v) = string_value(json, "Style") {
            if let Some(st) = Style::ALL.into_iter().find(|st| st.name() == v) {
                s.style = st;
            }
        }
        if let Some(v) = string_value(json, "TextWeight") {
            if let Some(w) = TextWeight::MENU_ORDER.into_iter().find(|w| w.name() == v) {
                s.weight = w;
            }
        }
        if let Some(v) = string_value(json, "Theme") {
            if let Some(t) = ThemeMode::ALL.into_iter().find(|t| t.name() == v) {
                s.theme = t;
            }
        }
        if let Some(v) = string_value(json, "Display") {
            s.display = v.strip_prefix("Display ").and_then(|n| n.parse().ok()).unwrap_or(0);
        }
        if let Some(v) = string_value(json, "SecondLine") {
            if let Some(l) = SecondLine::ALL.into_iter().find(|l| l.name() == v) {
                s.second_line = l;
            }
        }
        if let Some(v) = string_value(json, "AlarmSound") {
            if let Some(a) = AlarmSound::ALL.into_iter().find(|a| a.name() == v) {
                s.alarm_sound = a;
            }
        }
        s.blur = flag_set(json, "HoverBlur");
        if let Some(n) = number_value(json, "HoverOpacity") {
            s.blur_opacity = n.min(100) as u8;
        }
        s.auto_update = flag(json, "AutoUpdate");
        s.notify = flag(json, "AlarmNotification");
        s.tray_icon = flag(json, "TrayIcon");
        s.dot_graph = flag(json, "DotGraph");
        s.double_click = match string_value(json, "DoubleClickOpensApp") {
            Some("On") => Some(true),
            Some("Off") => Some(false),
            _ => None,
        };
        s
    }

    /// Whether a double-click opens the WireView app, given whether its location is known.
    pub fn opens_app(&self, app_linked: bool) -> bool {
        self.double_click.unwrap_or(app_linked)
    }

    /// The color the alarm is shown in.
    pub fn warning_rgb(&self) -> Rgb {
        self.warning.unwrap_or(crate::model::RED)
    }

    pub fn to_json(self) -> String {
        let custom = if let BarColor::Custom(c) = self.color { c } else { self.custom };
        format!(
            "{{\n  \"Color\": \"{}\",\n  \"CustomColor\": \"{}\",\n  \"WarningColor\": \"{}\",\n  \"CustomWarningColor\": \"{}\",\n  \"Style\": \"{}\",\n  \"TextWeight\": \"{}\",\n  \"AutoUpdate\": {},\n  \"Theme\": \"{}\",\n  \"Display\": \"{}\",\n  \"AlarmNotification\": {},\n  \"AlarmSound\": \"{}\",\n  \"SecondLine\": \"{}\",\n  \"Language\": \"{}\",\n  \"SettingsWindow\": \"{}x{}\",\n  \"HoverBlur\": {},\n  \"HoverOpacity\": {},\n  \"TrayIcon\": {},\n  \"DotGraph\": {},\n  \"DoubleClickOpensApp\": \"{}\"\n}}\n",
            self.color.name(),
            hex(custom),
            if self.warning.is_some() { "Custom" } else { "Red" },
            hex(self.warning.unwrap_or(self.warning_custom)),
            self.style.name(),
            self.weight.name(),
            self.auto_update,
            self.theme.name(),
            if self.display == 0 { "Main".to_string() } else { format!("Display {}", self.display) },
            self.notify,
            self.alarm_sound.name(),
            self.second_line.name(),
            self.language.map_or("System", Lang::code),
            self.window.0,
            self.window.1,
            self.blur,
            self.blur_opacity,
            self.tray_icon,
            self.dot_graph,
            match self.double_click {
                None => "Auto",
                Some(true) => "On",
                Some(false) => "Off",
            }
        )
    }

    pub fn path() -> Option<PathBuf> {
        std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("WireViewTaskbar").join("settings.json"))
    }

    pub fn load() -> Settings {
        Settings::path().and_then(|p| std::fs::read_to_string(p).ok()).map_or_else(Settings::default, |j| Settings::parse(&j))
    }

    pub fn save(&self) {
        if let Some(p) = Settings::path() {
            if let Some(dir) = p.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::write(p, self.to_json());
        }
    }
}

/// "#RRGGBB" as a color.
pub fn parse_hex(s: &str) -> Option<Rgb> {
    let h = s.strip_prefix('#')?;
    if h.len() != 6 || !h.is_ascii() {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
    Some(Rgb(byte(0)?, byte(2)?, byte(4)?))
}

pub fn hex(c: Rgb) -> String {
    format!("#{:02X}{:02X}{:02X}", c.0, c.1, c.2)
}

/// Whether `"key": true` is in the file.
fn flag_set(json: &str, key: &str) -> bool {
    let Some(i) = json.find(&format!("\"{key}\"")) else { return false };
    json[i + key.len() + 2..].trim_start().strip_prefix(':').unwrap_or("").trim_start().starts_with("true")
}

/// The whole number after `"key":`, if there is one.
fn number_value(json: &str, key: &str) -> Option<u32> {
    let after_key = &json[json.find(&format!("\"{key}\""))? + key.len() + 2..];
    let digits: String = after_key.trim_start().strip_prefix(':')?.trim_start().chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

/// The string after `"key":`, if there is one.
fn string_value<'a>(json: &'a str, key: &str) -> Option<&'a str> {
    let after_key = &json[json.find(&format!("\"{key}\""))? + key.len() + 2..];
    let after_colon = after_key.trim_start().strip_prefix(':')?.trim_start();
    let body = after_colon.strip_prefix('"')?;
    Some(&body[..body.find('"')?])
}

// ---- start with Windows: the per-user Run key ----

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "WireViewTaskbar";

fn run_command() -> Option<String> {
    std::env::current_exe().ok().map(|p| format!("\"{}\"", p.display()))
}

pub fn autostart_enabled() -> bool {
    match (read_string(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE), run_command()) {
        (Some(value), Some(cmd)) => value.eq_ignore_ascii_case(&cmd),
        _ => false,
    }
}

pub fn set_autostart(enabled: bool) {
    unsafe {
        if enabled {
            if let Some(cmd) = run_command() {
                let wide: Vec<u16> = cmd.encode_utf16().chain(std::iter::once(0)).collect();
                let _ = RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    &HSTRING::from(RUN_KEY),
                    &HSTRING::from(RUN_VALUE),
                    REG_SZ.0,
                    Some(wide.as_ptr() as *const _),
                    (wide.len() * 2) as u32,
                );
            }
        } else {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(RUN_KEY), &HSTRING::from(RUN_VALUE));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alarm_notification_is_on_unless_turned_off() {
        assert!(Settings::default().notify);
        assert!(Settings::parse("{}").notify);
        let off = Settings { notify: false, ..Settings::default() };
        assert!(!Settings::parse(&off.to_json()).notify);
    }

    #[test]
    fn alarm_sound_is_saved() {
        assert_eq!(Settings::default().alarm_sound, AlarmSound::Reminder);
        for sound in AlarmSound::ALL {
            let s = Settings { alarm_sound: sound, ..Settings::default() };
            assert_eq!(Settings::parse(&s.to_json()).alarm_sound, sound);
        }
        assert_eq!(Settings::parse("{\"AlarmSound\": \"Alarm 11\"}").alarm_sound, AlarmSound::Reminder);
    }

    #[test]
    fn second_line_choice_is_saved() {
        assert_eq!(Settings::default().second_line, SecondLine::Power);
        let s = Settings { second_line: SecondLine::Sensor2, ..Settings::default() };
        assert_eq!(Settings::parse(&s.to_json()).second_line, SecondLine::Sensor2);
    }

    #[test]
    fn language_choice_is_saved() {
        assert_eq!(Settings::default().language, None); // Windows' language
        let s = Settings { language: Some(Lang::Nl), ..Settings::default() };
        assert!(s.to_json().contains("\"Language\": \"nl-NL\""));
        assert_eq!(Settings::parse(&s.to_json()).language, Some(Lang::Nl));
        assert_eq!(Settings::parse(&Settings::default().to_json()).language, None);
        assert_eq!(Settings::parse(r#"{"Language": "xx-YY"}"#).language, None);
    }

    #[test]
    fn custom_color_is_saved_and_remembered() {
        let s = Settings { color: BarColor::Custom(Rgb(0x8E, 0x8C, 0xD8)), custom: Rgb(0x8E, 0x8C, 0xD8), ..Settings::default() };
        assert!(s.to_json().contains("\"CustomColor\": \"#8E8CD8\""));
        assert_eq!(Settings::parse(&s.to_json()), s);
        // Back to blue: the custom color is kept for next time.
        let blue = Settings { color: BarColor::Blue, ..s };
        assert_eq!(Settings::parse(&blue.to_json()).custom, Rgb(0x8E, 0x8C, 0xD8));
        assert_eq!(Settings::parse(r##"{"Color": "Custom", "CustomColor": "#zz0000"}"##).color, BarColor::Custom(Settings::default().custom));
    }

    #[test]
    fn settings_window_size_is_saved() {
        assert_eq!(Settings::default().window, (0, 0)); // not resized yet
        let s = Settings { window: (700, 560), ..Settings::default() };
        assert_eq!(Settings::parse(&s.to_json()).window, (700, 560));
        assert_eq!(Settings::parse(r#"{"SettingsWindow": "big"}"#).window, (0, 0));
    }

    #[test]
    fn hex_colors() {
        assert_eq!(parse_hex("#0078D4"), Some(Rgb(0, 120, 212)));
        assert_eq!(parse_hex("#0078d4"), Some(Rgb(0, 120, 212)));
        assert_eq!(parse_hex("0078D4"), None);
        assert_eq!(parse_hex("#0078D"), None);
        assert_eq!(hex(Rgb(0, 120, 212)), "#0078D4");
    }

    #[test]
    fn display_choice_is_saved() {
        assert_eq!(Settings::default().display, 0); // the main display's taskbar
        let s = Settings { display: 2, ..Settings::default() };
        assert_eq!(Settings::parse(&s.to_json()).display, 2);
        assert_eq!(Settings::parse("{ \"Display\": \"Main\" }").display, 0);
        assert_eq!(Settings::parse("{ \"Display\": \"Display 1\" }").display, 1);
        assert_eq!(Settings::parse("{ \"Display\": \"nonsense\" }").display, 0);
    }

    #[test]
    fn double_click_opens_the_app_once_it_is_linked_unless_chosen_otherwise() {
        let auto = Settings::default();
        assert_eq!(auto.double_click, None);
        assert!(!auto.opens_app(false)); // off until the app is linked
        assert!(auto.opens_app(true));
        let off = Settings { double_click: Some(false), ..Settings::default() };
        assert!(!off.opens_app(true));
        assert!(!Settings::parse(&off.to_json()).opens_app(true));
        let on = Settings { double_click: Some(true), ..Settings::default() };
        assert_eq!(Settings::parse(&on.to_json()).double_click, Some(true));
        assert_eq!(Settings::parse(&auto.to_json()).double_click, None);
        assert_eq!(Settings::parse("{}").double_click, None); // an old file
    }

    #[test]
    fn dot_graph_shows_unless_turned_off() {
        assert!(Settings::default().dot_graph);
        assert!(Settings::parse("{}").dot_graph); // an old file
        let off = Settings { dot_graph: false, ..Settings::default() };
        assert!(off.to_json().contains("\"DotGraph\": false"));
        assert!(!Settings::parse(&off.to_json()).dot_graph);
    }

    #[test]
    fn tray_icon_is_on_unless_turned_off() {
        assert!(Settings::default().tray_icon);
        assert!(Settings::parse("{}").tray_icon); // an old file, from before the icon
        let off = Settings { tray_icon: false, ..Settings::default() };
        assert!(off.to_json().contains("\"TrayIcon\": false"));
        assert!(!Settings::parse(&off.to_json()).tray_icon);
    }

    #[test]
    fn blurred_hover_box_is_off_until_turned_on() {
        assert!(!Settings::default().blur);
        assert_eq!(Settings::default().blur_opacity, 70);
        assert!(!Settings::parse("{}").blur); // an old file
        let on = Settings { blur: true, blur_opacity: 45, ..Settings::default() };
        assert!(on.to_json().contains("\"HoverBlur\": true"));
        assert!(on.to_json().contains("\"HoverOpacity\": 45"));
        assert_eq!(Settings::parse(&on.to_json()), on);
        assert_eq!(Settings::parse(r#"{"HoverOpacity": 250}"#).blur_opacity, 100);
        assert_eq!(Settings::parse(r#"{"HoverOpacity": "x"}"#).blur_opacity, 70);
    }

    #[test]
    fn defaults() {
        assert_eq!(Settings::default(), Settings { color: BarColor::Blue, style: Style::BarsHighest, weight: TextWeight::Semibold, auto_update: true, theme: ThemeMode::System, display: 0, notify: true, alarm_sound: AlarmSound::Reminder, second_line: SecondLine::Power, language: None, custom: Rgb(0, 120, 212), warning: None, warning_custom: crate::model::RED, window: (0, 0), blur: false, blur_opacity: 70, tray_icon: true, dot_graph: true, double_click: None });
    }

    #[test]
    fn warning_color_is_red_or_a_saved_custom_one() {
        assert_eq!(Settings::default().warning_rgb(), crate::model::RED);
        let s = Settings { warning: Some(Rgb(0xDA, 0x3B, 0x01)), warning_custom: Rgb(0xDA, 0x3B, 0x01), ..Settings::default() };
        let json = s.to_json();
        assert!(json.contains("\"WarningColor\": \"Custom\""));
        assert!(json.contains("\"CustomWarningColor\": \"#DA3B01\""));
        assert_eq!(Settings::parse(&json), s);
        assert_eq!(s.warning_rgb(), Rgb(0xDA, 0x3B, 0x01));
        // Back to red: the custom one is kept for next time.
        let red = Settings::parse(&Settings { warning: None, ..s }.to_json());
        assert_eq!((red.warning, red.warning_custom), (None, Rgb(0xDA, 0x3B, 0x01)));
        // An old file without the keys: red, and the custom one starts at red too.
        let old = Settings::parse("{ \"Color\": \"Blue\" }");
        assert_eq!((old.warning, old.warning_custom), (None, crate::model::RED));
    }

    #[test]
    fn round_trips() {
        let s = Settings { color: BarColor::White, style: Style::Meters, weight: TextWeight::Bold, auto_update: false, theme: ThemeMode::Dark, ..Settings::default() };
        assert_eq!(Settings::parse(&s.to_json()), s);
        assert!(!Settings::parse(r#"{"AutoUpdate": false}"#).auto_update);
        assert!(Settings::parse(r#"{"Color":"Blue"}"#).auto_update); // on unless turned off
        let dot = Settings { style: Style::Dot, color: BarColor::Accent, ..Settings::default() };
        assert_eq!(Settings::parse(&dot.to_json()), dot);
    }

    #[test]
    fn reads_the_old_apps_file() {
        let s = Settings::parse("{\n  \"Color\": \"White\",\n  \"Style\": \"BarsHighestPower\"\n}");
        assert_eq!(s, Settings { color: BarColor::White, style: Style::BarsHighestPower, ..Settings::default() });
    }

    #[test]
    fn bad_values_reset_only_that_setting() {
        let s = Settings::parse(r#"{"Color":"Purple","Style":"Numbers","TextWeight":99}"#);
        assert_eq!(s, Settings { style: Style::Numbers, ..Settings::default() });
        assert_eq!(Settings::parse("{not json"), Settings::default());
        assert_eq!(Settings::parse(""), Settings::default());
    }
}
