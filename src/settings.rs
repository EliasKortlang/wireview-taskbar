//! The user's choices, saved in %APPDATA%\WireViewTaskbar\settings.json, and "Start with Windows".

use crate::model::{BarColor, SecondLine, Style, TextWeight, ThemeMode};
use crate::serial::read_string;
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
    /// What the two-line style shows under the highest wire.
    pub second_line: SecondLine,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { color: BarColor::Blue, style: Style::BarsHighest, weight: TextWeight::Semibold, auto_update: true, theme: ThemeMode::System, display: 0, notify: true, second_line: SecondLine::Power }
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
        if let Some(v) = string_value(json, "Color") {
            if let Some(c) = BarColor::ALL.into_iter().find(|c| c.name() == v) {
                s.color = c;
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
        s.auto_update = flag(json, "AutoUpdate");
        s.notify = flag(json, "AlarmNotification");
        s
    }

    pub fn to_json(self) -> String {
        format!(
            "{{\n  \"Color\": \"{}\",\n  \"Style\": \"{}\",\n  \"TextWeight\": \"{}\",\n  \"AutoUpdate\": {},\n  \"Theme\": \"{}\",\n  \"Display\": \"{}\",\n  \"AlarmNotification\": {},\n  \"SecondLine\": \"{}\"\n}}\n",
            self.color.name(),
            self.style.name(),
            self.weight.name(),
            self.auto_update,
            self.theme.name(),
            if self.display == 0 { "Main".to_string() } else { format!("Display {}", self.display) },
            self.notify,
            self.second_line.name()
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
    fn second_line_choice_is_saved() {
        assert_eq!(Settings::default().second_line, SecondLine::Power);
        let s = Settings { second_line: SecondLine::Sensor2, ..Settings::default() };
        assert_eq!(Settings::parse(&s.to_json()).second_line, SecondLine::Sensor2);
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
    fn defaults() {
        assert_eq!(Settings::default(), Settings { color: BarColor::Blue, style: Style::BarsHighest, weight: TextWeight::Semibold, auto_update: true, theme: ThemeMode::System, display: 0, notify: true, second_line: SecondLine::Power });
    }

    #[test]
    fn round_trips() {
        let s = Settings { color: BarColor::White, style: Style::Meters, weight: TextWeight::Bold, auto_update: false, theme: ThemeMode::Dark, display: 0, notify: true, second_line: SecondLine::Power };
        assert_eq!(Settings::parse(&s.to_json()), s);
        assert!(!Settings::parse(r#"{"AutoUpdate": false}"#).auto_update);
        assert!(Settings::parse(r#"{"Color":"Blue"}"#).auto_update); // on unless turned off
        let dot = Settings { style: Style::Dot, color: BarColor::Accent, ..Settings::default() };
        assert_eq!(Settings::parse(&dot.to_json()), dot);
    }

    #[test]
    fn reads_the_old_apps_file() {
        let s = Settings::parse("{\n  \"Color\": \"White\",\n  \"Style\": \"BarsHighestPower\"\n}");
        assert_eq!(s, Settings { color: BarColor::White, style: Style::BarsHighestPower, weight: TextWeight::Semibold, auto_update: true, theme: ThemeMode::System, display: 0, notify: true, second_line: SecondLine::Power });
    }

    #[test]
    fn bad_values_reset_only_that_setting() {
        let s = Settings::parse(r#"{"Color":"Purple","Style":"Numbers","TextWeight":99}"#);
        assert_eq!(s, Settings { color: BarColor::Blue, style: Style::Numbers, weight: TextWeight::Semibold, auto_update: true, theme: ThemeMode::System, display: 0, notify: true, second_line: SecondLine::Power });
        assert_eq!(Settings::parse("{not json"), Settings::default());
        assert_eq!(Settings::parse(""), Settings::default());
    }
}
