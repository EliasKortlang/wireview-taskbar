//! The imbalance alarm as a Windows notification: sent as an alarm, so it gets through
//! Do Not Disturb, which Windows turns on by itself while a game runs.

use crate::device::Frame;
use crate::model::{number, AlarmSound};
use std::time::{Duration, Instant};

/// The id Windows files the notifications under (also set on the Start menu shortcut).
pub const APP_ID: &str = "WireViewTaskbar";
/// The icon Windows shows on the notifications, saved next to the program.
pub const ICON_FILE: &str = "icon.png";

/// After an alarm, a new one is reported only once the current has been even again for this long,
/// so a connector that flickers in and out of the alarm doesn't send a stream of notifications.
const REARM_AFTER: Duration = Duration::from_secs(30);

/// Decides when to notify: once when an alarm starts.
#[derive(Default)]
pub struct Watch {
    notified: bool,
    clear_since: Option<Instant>,
}

impl Watch {
    /// Feed it every reading's alarm state; true means "notify now".
    pub fn update(&mut self, imbalance: bool, now: Instant) -> bool {
        if imbalance {
            self.clear_since = None;
            let notify = !self.notified;
            self.notified = true;
            notify
        } else {
            let since = *self.clear_since.get_or_insert(now);
            if now.duration_since(since) >= REARM_AFTER {
                self.notified = false;
            }
            false
        }
    }
}

/// The notification's title and text, naming the highest and lowest wire.
pub fn message(frame: &Frame, sep: &str) -> (String, String) {
    let a = &frame.current_a;
    let by = |pick: fn(f64, f64) -> bool| (0..6).fold(0, |best, i| if pick(a[i], a[best]) { i } else { best });
    let (hi, lo) = (by(|x, y| x > y), by(|x, y| x < y));
    let t = crate::lang::t();
    let text = crate::lang::fill(
        t.alarm_text,
        &[&(hi + 1).to_string(), &number(a[hi], 1, sep), &(lo + 1).to_string(), &number(a[lo], 1, sep)],
    );
    (t.alarm_title.into(), text)
}

/// The notification as Windows' toast XML: an alarm, the only kind Do Not Disturb lets through by
/// itself. It stays on screen until it is closed with Windows' own button, and sounds once.
pub fn toast_xml(title: &str, text: &str, sound: AlarmSound) -> String {
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
    let audio = match sound.event().filter(|_| sound.in_toast()) {
        Some(event) => format!("<audio src=\"ms-winsoundevent:{event}\" loop=\"false\"/>"),
        None => "<audio silent=\"true\"/>".into(),
    };
    format!(
        "<toast scenario=\"alarm\"><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text></binding></visual>\
         {audio}\
         <actions><action activationType=\"system\" arguments=\"dismiss\" content=\"\"/></actions></toast>",
        esc(title),
        esc(text)
    )
}

/// Shows the notification, at high priority, with its sound.
pub fn show(title: &str, text: &str, sound: AlarmSound) -> windows::core::Result<()> {
    use windows::core::HSTRING;
    use windows::Data::Xml::Dom::XmlDocument;
    use windows::UI::Notifications::*;
    let doc = XmlDocument::new()?;
    doc.LoadXml(&HSTRING::from(toast_xml(title, text, sound)))?;
    let toast = ToastNotification::CreateToastNotification(&doc)?;
    toast.SetPriority(ToastNotificationPriority::High)?;
    let notifier = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP_ID))?;
    notifier.Show(&toast)?;
    if !sound.in_toast() && notifier.Setting()? == NotificationSetting::Enabled {
        play(sound);
    }
    Ok(())
}

/// Plays the sound by itself; silence stops the one playing.
pub fn play(sound: AlarmSound) {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::Media::Audio::{PlaySoundW, SND_ALIAS, SND_ASYNC, SND_NODEFAULT};
    unsafe {
        let _ = match sound.event() {
            Some(event) => PlaySoundW(&HSTRING::from(event), None, SND_ALIAS | SND_ASYNC | SND_NODEFAULT),
            None => PlaySoundW(PCWSTR::null(), None, SND_ASYNC),
        };
    }
}

/// Tells Windows the name to show above the notifications, and files this process under APP_ID.
pub fn register() {
    let key = format!(r"Software\Classes\AppUserModelId\{APP_ID}");
    crate::system::install::set_string(&key, "DisplayName", "WireView Taskbar");
    if let Some(icon) = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join(ICON_FILE))) {
        // Written at each start, so a new logo replaces the old one.
        if crate::ui::render::save_icon_png(&icon, 96).is_ok() || icon.exists() {
            crate::system::install::set_string(&key, "IconUri", &icon.to_string_lossy());
        }
    }
    unsafe {
        let _ = windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(&windows::core::HSTRING::from(APP_ID));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notifies_once_when_the_alarm_starts() {
        let mut w = Watch::default();
        let t = Instant::now();
        assert!(!w.update(false, t));
        assert!(w.update(true, t + Duration::from_secs(1)));
        assert!(!w.update(true, t + Duration::from_secs(2)));
        assert!(!w.update(true, t + Duration::from_secs(60)));
    }

    #[test]
    fn a_flickering_alarm_is_not_reported_again() {
        let mut w = Watch::default();
        let t = Instant::now();
        assert!(w.update(true, t));
        assert!(!w.update(false, t + Duration::from_secs(1)));
        assert!(!w.update(true, t + Duration::from_secs(10))); // even for only 9 s
    }

    #[test]
    fn a_new_alarm_after_a_calm_spell_is_reported() {
        let mut w = Watch::default();
        let t = Instant::now();
        assert!(w.update(true, t));
        assert!(!w.update(false, t + Duration::from_secs(1)));
        assert!(!w.update(false, t + Duration::from_secs(40)));
        assert!(w.update(true, t + Duration::from_secs(41)));
    }

    #[test]
    fn message_names_the_highest_and_lowest_wire() {
        let frame = Frame { current_a: [3.1, 9.84, 4.0, 3.5, 3.2, 3.3], voltage_v: [12.0; 6], total_w: 323.0, temps_c: [30.0; 4], fault: 0x20 };
        let (title, text) = message(&frame, ",");
        assert_eq!(title, "Current imbalance on the GPU power cable");
        assert_eq!(text, "Wire 2 carries 9,8 A, wire 1 only 3,1 A. Check that the connector is pushed in fully at both ends.");
    }

    #[test]
    fn toast_is_an_alarm_that_gets_through_do_not_disturb() {
        let xml = toast_xml("A & B", "<1>", AlarmSound::Alarm(2));
        // Do Not Disturb only lets alarms through; "urgent" needs a permission Windows doesn't give by default.
        assert!(xml.starts_with("<toast scenario=\"alarm\""));
        // An alarm needs a button, else Windows shows it as an ordinary notification.
        assert!(xml.contains("<action activationType=\"system\" arguments=\"dismiss\" content=\"\"/>"));
        // One sound, not the alarm clock's endless loop.
        assert!(xml.contains("loop=\"false\""));
        assert!(xml.contains("<text>A &amp; B</text>"));
        assert!(xml.contains("<text>&lt;1&gt;</text>"));
    }

    #[test]
    fn toast_plays_the_chosen_sound_or_none() {
        assert!(toast_xml("", "", AlarmSound::Alarm(1)).contains("<audio src=\"ms-winsoundevent:Notification.Looping.Alarm\" loop=\"false\"/>"));
        assert!(toast_xml("", "", AlarmSound::Alarm(10)).contains("\"ms-winsoundevent:Notification.Looping.Alarm10\""));
        // For any other sound Windows would play Alarm 1, so the toast is silent and the widget plays it.
        for sound in [AlarmSound::Reminder, AlarmSound::Notification, AlarmSound::Message, AlarmSound::Mail, AlarmSound::Silent] {
            assert!(toast_xml("", "", sound).contains("<audio silent=\"true\"/>"), "{sound:?}");
        }
    }
}
