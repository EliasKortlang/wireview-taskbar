//! The widget: a see-through window just left of the tray, its timers, and its reactions.

use crate::device::{ReadResult, Reader, ReadingState, IMBALANCE_BIT};
use crate::model::*;
use crate::ui::render::{color, Align, Canvas, TEXT_FONT};
use crate::settings::Settings;
use crate::device::serial;
use crate::system::win;
use crate::ui::{menu, tooltip, tray};
use std::cell::RefCell;
use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const WM_READING: u32 = WM_APP + 1;
const WM_UPDATE_CHECKED: u32 = WM_APP + 2;
const WM_MOUSEHOVER: u32 = 0x02A1;
const WM_MOUSELEAVE: u32 = 0x02A3;
const TIMER_LAYOUT: usize = 1;
const TIMER_FOLLOW_UP: usize = 2;
const TIMER_MESSAGE: usize = 3;
const TIMER_AUTO_UPDATE: usize = 4;
/// First automatic update check a minute after start, then twice a day.
const AUTO_UPDATE_FIRST_MS: u32 = 60_000;
const AUTO_UPDATE_EVERY_MS: u32 = 12 * 60 * 60 * 1000;

// Layout in logical pixels.
const BAR_PITCH: f32 = 9.0;
const BAR_WIDTH: f32 = 6.0;
const BAR_TOP: f32 = 4.0;
const BAR_MAX: f32 = 32.0;
const BAR_MIN: f32 = 2.0;
const TEXT_LEFT: f32 = 58.0;
const METER_LEFT: f32 = 2.0;
const METER_WIDTH: f32 = 50.0;
const METER_HEIGHT: f32 = 4.0;
const METER_PITCH: f32 = 6.0;
const NUMBER_COLUMN: f32 = 25.0;
const DOT_DIAMETER: f32 = 8.0;
const GRAPH_TOP: f32 = 8.0;
const GRAPH_HEIGHT: f32 = 24.0;

pub struct App {
    pub hwnd: HWND,
    canvas: Canvas,
    pub settings: Settings,
    pub state: ReadingState,
    demo_imbalance: bool,
    pub scale: f32,
    bounds: Option<Rect>,
    shown: bool,
    pub menu_open: bool,
    tracking_mouse: bool,
    pub separator: String,
    pub theme: Theme,
    pub tip: Option<tooltip::Tip>,
    /// The last update check's outcome, for the settings window.
    pub update_status: String,
    pub checking: bool,
    /// The hover box holds a message (such as "Up to date"), not the readings.
    message_shown: bool,
    /// The taskbar the widget sits on.
    taskbar: HWND,
    /// Since when the chosen display's taskbar has been missing.
    missing_since: Option<std::time::Instant>,
    /// The last minute of readings, for the graph in the hover box.
    pub history: std::collections::VecDeque<Option<[f64; 6]>>,
    alarm: crate::ui::alarm::Watch,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Runs `f` on the app if it isn't already busy (callbacks can arrive while the menu is open).
pub fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(f)))
}

/// Who asked for an update check: decides where the answer is shown.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Asked {
    /// The daily check: quiet unless there's an update.
    No,
    /// "Check for updates" in the widget's menu: the answer in the hover box.
    FromMenu,
    /// The settings window's button: the window shows the answer itself.
    FromSettings,
}

impl Asked {
    /// A failed update is always reported, in the settings window if that's where it was asked.
    fn or_menu(self) -> Asked {
        if self == Asked::FromSettings { self } else { Asked::FromMenu }
    }
}

pub fn run(demo_imbalance: bool) {
    unsafe {
        // UI Automation (the clock on other displays' taskbars) and notifications need COM here.
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        crate::ui::alarm::register();
        let instance = GetModuleHandleW(None).unwrap_or_default();
        let class = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: w!("WireViewTaskbar"),
            style: CS_DBLCLKS,
            ..Default::default()
        };
        RegisterClassExW(&class);
        tooltip::register(instance.into());
        crate::ui::popup::register();
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
            w!("WireViewTaskbar"),
            w!("WireView Taskbar"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            instance,
            None,
        ) else {
            return;
        };
        let Ok(canvas) = Canvas::new() else { return };
        let settings = Settings::load();
        crate::lang::set(settings.language);
        APP.with(|a| {
            *a.borrow_mut() = Some(App {
                hwnd,
                canvas,
                settings,
                state: ReadingState::default(),
                demo_imbalance,
                scale: 1.0,
                bounds: None,
                shown: false,
                menu_open: false,
                tracking_mouse: false,
                separator: win::decimal_separator(),
                theme: win::theme(),
                update_status: String::new(),
                checking: false,
                message_shown: false,
                taskbar: HWND::default(),
                missing_since: None,
                history: std::collections::VecDeque::with_capacity(HISTORY),
                alarm: Default::default(),
                tip: tooltip::Tip::new(instance.into(), settings.blur),
            })
        });

        if settings.tray_icon {
            tray::add(hwnd);
        }
        WIDGET.store(hwnd.0 as isize, std::sync::atomic::Ordering::Relaxed);
        SetTimer(hwnd, TIMER_LAYOUT, 250, None);
        SetTimer(hwnd, TIMER_AUTO_UPDATE, AUTO_UPDATE_FIRST_MS, None);
        // Clicking the taskbar brings it in front of the widget: react to that at once, and to any
        // change in window order, instead of waiting for the next check. Waiting shows as a blink.
        SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(on_foreground), 0, 0, WINEVENT_OUTOFCONTEXT);
        SetWinEventHook(EVENT_OBJECT_REORDER, EVENT_OBJECT_REORDER, None, Some(on_reorder), 0, 0, WINEVENT_OUTOFCONTEXT);
        // A window going full screen (or back) and the tray changing width: follow at once, like the
        // taskbar's own buttons, instead of at the next check.
        SetWinEventHook(EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE, None, Some(on_location), 0, 0, WINEVENT_OUTOFCONTEXT);
        with_app(|app| app.update_placement());
        start_reader(hwnd);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        // Let go of every window's drawing now. Left for Windows to clean up while the program is
        // already closing, Direct2D crashes: the threads it waits for are gone by then.
        crate::ui::settings_window::close();
        drop(APP.with(|a| a.take()));
    }
}

/// Reads once a second on its own thread (a read can take a moment) and hands each result to the window.
fn start_reader(hwnd: HWND) {
    let target = hwnd.0 as isize;
    std::thread::spawn(move || {
        let mut reader = Reader::new(serial::SystemPorts);
        loop {
            let started = std::time::Instant::now();
            let result = Box::new(reader.read_once());
            let ptr = Box::into_raw(result);
            let posted = unsafe { PostMessageW(HWND(target as *mut _), WM_READING, WPARAM(0), LPARAM(ptr as isize)) };
            if posted.is_err() {
                drop(unsafe { Box::from_raw(ptr) });
                return;
            }
            let wait = std::time::Duration::from_secs(1).saturating_sub(started.elapsed());
            std::thread::sleep(wait);
        }
    });
}

unsafe extern "system" fn on_foreground(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    tray_poke();
    with_app(|app| {
        app.update_placement();
        // Explorer may raise itself again a moment later.
        SetTimer(app.hwnd, TIMER_FOLLOW_UP, 150, None);
    });
}

unsafe extern "system" fn on_reorder(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    with_app(|app| {
        // Also when a window comes over the taskbar: then the widget goes with it.
        if !app.menu_open {
            app.update_placement();
        }
    });
}

unsafe extern "system" fn on_location(_: HWINEVENTHOOK, _: u32, hwnd: HWND, object: i32, child: i32, _: u32, _: u32) {
    if object != OBJID_WINDOW.0 || child != CHILDID_SELF as i32 || hwnd.is_invalid() {
        return; // the mouse pointer, a caret, a part of a window
    }
    with_app(|app| {
        if app.menu_open || hwnd == app.hwnd {
            return;
        }
        let root = GetAncestor(hwnd, GA_ROOT);
        if root == app.taskbar {
            // The tray got wider or narrower. On another display only its other parts say so, for
            // instance when the Do Not Disturb bell comes or goes next to the clock.
            tray_poke();
            app.update_placement();
        } else if root == hwnd && (!app.shown || win::rect_of(hwnd).is_some_and(|r| win::monitor_rect(win::monitor_of(hwnd), false).is_some_and(|m| covers(r, m)))) {
            // Full screen now, or perhaps no longer: Windows also shows or hides the Do Not Disturb
            // bell next to the clock then.
            tray_poke();
            app.update_placement();
        }
    });
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_READING => {
            let result = *Box::from_raw(lparam.0 as *mut ReadResult);
            with_app(|app| app.apply(result));
            LRESULT(0)
        }
        WM_TIMER => {
            match wparam.0 {
                TIMER_FOLLOW_UP => {
                    let _ = KillTimer(hwnd, TIMER_FOLLOW_UP);
                }
                TIMER_MESSAGE => {
                    let _ = KillTimer(hwnd, TIMER_MESSAGE);
                    with_app(|app| app.hide_tip());
                    return LRESULT(0);
                }
                TIMER_AUTO_UPDATE => {
                    SetTimer(hwnd, TIMER_AUTO_UPDATE, AUTO_UPDATE_EVERY_MS, None);
                    with_app(|app| {
                        // Only the installed copy updates itself; a copy run from elsewhere is left alone.
                        if app.settings.auto_update && crate::system::install::is_installed_copy() {
                            app.check_for_updates(Asked::No);
                        }
                    });
                    return LRESULT(0);
                }
                _ => {}
            }
            with_app(|app| app.update_placement());
            LRESULT(0)
        }
        WM_UPDATE_CHECKED => {
            let (check, asked) = *Box::from_raw(lparam.0 as *mut (crate::system::update::Check, Asked));
            with_app(|app| app.update_checked(check, asked));
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            // Without the double-click there's nothing to wait for: one click opens the hover box.
            with_app(|app| {
                if !app.opens_app() {
                    app.show_tip();
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            let opens = with_app(|app| {
                let opens = app.opens_app();
                if opens {
                    app.hide_tip();
                }
                opens
            });
            if opens == Some(true) {
                crate::system::wireview_app::open(hwnd);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            with_app(|app| {
                if !app.tracking_mouse {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_HOVER | TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 400,
                    };
                    app.tracking_mouse = TrackMouseEvent(&mut tme).is_ok();
                }
            });
            LRESULT(0)
        }
        WM_MOUSEHOVER => {
            with_app(|app| app.show_tip());
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            with_app(|app| {
                app.tracking_mouse = false;
                if let Some(tip) = &mut app.tip {
                    tip.hide_mut();
                }
            });
            LRESULT(0)
        }
        // Light/dark mode, accent color or number format changed: follow at once.
        WM_SETTINGCHANGE | WM_THEMECHANGED | WM_DWMCOLORIZATIONCOLORCHANGED => {
            with_app(|app| {
                let (theme, separator) = (win::theme(), win::decimal_separator());
                if theme != app.theme || separator != app.separator {
                    app.theme = theme;
                    app.separator = separator;
                    app.hide_tip();
                    app.render();
                }
            });
            // The settings window may have been told before the widget knew the new look.
            crate::ui::settings_window::theme_changed();
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_RBUTTONUP => {
            menu::show(hwnd);
            LRESULT(0)
        }
        tray::WM_TRAY => {
            match tray::click(lparam.0) {
                Some(tray::Click::Settings) => {
                    with_app(|app| app.hide_tip());
                    crate::ui::settings_window::open();
                }
                Some(tray::Click::Menu) => menu::show(hwnd),
                None => {}
            }
            LRESULT(0)
        }
        // Explorer restarted: its notification area starts empty.
        m if m == tray::taskbar_created() => {
            if with_app(|app| app.settings.tray_icon).unwrap_or(false) {
                tray::add(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            tray::remove(hwnd);
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

impl App {
    fn apply(&mut self, result: ReadResult) {
        let result = match result {
            ReadResult::Ok(mut f) if self.demo_imbalance => {
                f.fault |= IMBALANCE_BIT;
                ReadResult::Ok(f)
            }
            other => other,
        };
        self.state.apply(result);
        if self.history.len() == HISTORY {
            self.history.pop_front();
        }
        self.history.push_back(self.state.frame.as_ref().map(|f| f.current_a));
        let alarm = self.state.frame.is_some() && self.state.imbalance;
        if self.alarm.update(alarm, std::time::Instant::now()) && self.settings.notify {
            if let Some(f) = &self.state.frame {
                let (title, text) = crate::ui::alarm::message(f, &self.separator);
                let _ = crate::ui::alarm::show(&title, &text, self.settings.alarm_sound);
            }
        }
        self.render();
        let graph = self.graph();
        let lines = self.hover_lines();
        let (scale, theme) = (self.scale, self.ui_theme());
        let message_shown = self.message_shown;
        if let Some(tip) = self.styled_tip() {
            if tip.visible() && !message_shown {
                tip.update(&lines, graph.as_ref(), scale, theme);
            }
        }
    }

    fn hover_lines(&self) -> Vec<String> {
        let (frame, alarm) = (self.state.frame.as_ref(), self.state.imbalance);
        if self.settings.style == Style::Dot {
            dot_tooltip_lines(frame, alarm, &self.separator)
        } else {
            tooltip_lines(frame, alarm, &self.separator)
        }
    }

    /// The wires now and, unless turned off, the last minute as a graph, for the status dot, which
    /// shows no numbers of its own.
    fn graph(&self) -> Option<crate::ui::tooltip::Graph> {
        (self.settings.style == Style::Dot && self.state.frame.is_some()).then(|| crate::ui::tooltip::Graph {
            history: self.history.iter().copied().collect(),
            color: bar_color(self.settings.color, false, true, self.theme, RED),
            imbalance: self.state.imbalance,
            sep: self.separator.clone(),
            chart: self.settings.dot_graph,
        })
    }

    /// The hover box, in the chosen warning color and blur.
    fn styled_tip(&mut self) -> Option<&mut tooltip::Tip> {
        let tip = self.tip.as_mut()?;
        tip.warning = self.settings.warning_rgb();
        tip.opacity = self.settings.blur_opacity;
        Some(tip)
    }

    fn show_tip(&mut self) {
        let Some(bounds) = self.bounds else { return };
        if self.menu_open || !self.shown {
            return;
        }
        let lines = self.hover_lines();
        let graph = self.graph();
        self.message_shown = false;
        let (scale, theme) = (self.scale, self.ui_theme());
        if let Some(tip) = self.styled_tip() {
            tip.show(&lines, graph.as_ref(), scale, bounds, theme);
        }
    }

    /// The look for the menu, hover box and windows: the taskbar's, unless a theme is chosen in settings.
    /// (The widget itself always follows the taskbar, or its text would vanish.)
    pub fn ui_theme(&self) -> Theme {
        let dark = self.settings.theme.dark(self.theme.dark);
        if dark == self.theme.dark { self.theme } else { win::theme_with(dark) }
    }

    /// A short message in the hover box above the widget, gone after a few seconds.
    pub fn show_message(&mut self, text: &str) {
        let Some(bounds) = self.bounds else { return };
        if !self.shown {
            return;
        }
        let (scale, theme) = (self.scale, self.ui_theme());
        if let Some(tip) = self.styled_tip() {
            tip.show(&[text.to_string()], None, scale, bounds, theme);
            self.message_shown = true;
        }
        unsafe {
            SetTimer(self.hwnd, TIMER_MESSAGE, 5000, None);
        }
    }

    /// Asks GitHub for a newer version on another thread; the answer comes back as WM_UPDATE_CHECKED.
    pub fn check_for_updates(&mut self, asked: Asked) {
        if self.checking {
            return;
        }
        self.checking = true;
        if asked == Asked::FromMenu {
            self.show_message(crate::lang::t().checking);
        }
        let target = self.hwnd.0 as isize;
        std::thread::spawn(move || {
            let result = Box::into_raw(Box::new((crate::system::update::check(), asked)));
            if unsafe { PostMessageW(HWND(target as *mut _), WM_UPDATE_CHECKED, WPARAM(0), LPARAM(result as isize)) }.is_err() {
                drop(unsafe { Box::from_raw(result) });
            }
        });
        crate::ui::settings_window::refresh();
    }

    fn update_checked(&mut self, check: crate::system::update::Check, asked: Asked) {
        use crate::system::update::Check;
        self.checking = false;
        // Asked from the widget's menu: the answer in the hover box. The settings window shows it itself.
        let manual = asked == Asked::FromMenu;
        match check {
            Check::UpToDate => {
                self.update_status = crate::lang::t().up_to_date.into();
                if manual {
                    self.show_message(crate::lang::t().up_to_date_message);
                }
            }
            Check::Failed(why) => {
                self.update_status = crate::lang::fill(crate::lang::t().check_failed, &[&why]);
                if manual {
                    self.show_message(&crate::lang::fill(crate::lang::t().check_failed, &[&why]));
                }
            }
            Check::Newer(release) => {
                self.update_status = crate::lang::fill(crate::lang::t().updating_to, &[&release.tag]);
                if asked != Asked::FromSettings {
                    self.show_message(&crate::lang::fill(crate::lang::t().updating_message, &[&release.tag]));
                }
                // Downloading takes a moment: off this thread. The new setup closes this widget when it runs.
                let target = self.hwnd.0 as isize;
                std::thread::spawn(move || {
                    if let Err(why) = crate::system::update::install(&release) {
                        let result = Box::into_raw(Box::new((Check::Failed(why), asked.or_menu())));
                        if unsafe { PostMessageW(HWND(target as *mut _), WM_UPDATE_CHECKED, WPARAM(0), LPARAM(result as isize)) }.is_err() {
                            drop(unsafe { Box::from_raw(result) });
                        }
                    }
                });
            }
        }
        crate::ui::settings_window::refresh();
    }

    /// Whether a double-click opens the WireView app.
    fn opens_app(&self) -> bool {
        self.settings.opens_app(crate::system::wireview_app::known().is_some())
    }

    pub fn hide_tip(&mut self) {
        self.message_shown = false;
        if let Some(tip) = &mut self.tip {
            tip.hide_mut();
        }
    }

    pub fn change(&mut self, settings: Settings) {
        let resized = settings.style != self.settings.style;
        if settings.tray_icon != self.settings.tray_icon {
            if settings.tray_icon {
                tray::add(self.hwnd);
            } else {
                tray::remove(self.hwnd);
            }
        }
        if settings.blur != self.settings.blur {
            // A blurred box is another kind of window.
            self.hide_tip();
            self.tip = None;
            self.tip = tooltip::Tip::new(unsafe { GetModuleHandleW(None) }.unwrap_or_default().into(), settings.blur);
        }
        if settings.language != self.settings.language {
            crate::lang::set(settings.language);
            self.update_status.clear(); // it was in the old language
        }
        self.settings = settings;
        self.settings.save();
        if resized {
            self.bounds = None; // a different size: place it again
            self.update_placement();
        } else {
            self.render();
        }
    }

    fn size(&self) -> (i32, i32) {
        let (w, h) = self.settings.style.logical_size();
        (px(w as f32, self.scale), px(h as f32, self.scale))
    }

    pub fn update_placement(&mut self) {
        let bars = win::taskbars();
        let found = self.settings.display == 0 || bars.iter().any(|b| b.display == self.settings.display);
        let missing_ms = if found {
            self.missing_since = None;
            0
        } else {
            self.missing_since.get_or_insert_with(std::time::Instant::now).elapsed().as_millis() as u64
        };
        let pick = choose_taskbar(self.settings.display, &bars.iter().map(|b| (b.display, b.main)).collect::<Vec<_>>(), missing_ms);
        let (taskbar, main) = pick.map_or((HWND::default(), true), |i| (bars[i].hwnd, bars[i].main));
        if taskbar != self.taskbar {
            self.taskbar = taskbar;
            self.bounds = None;
        }
        let monitor = win::monitor_of(taskbar);
        let tray = if main { win::rect_of(win::find_child(taskbar, "TrayNotifyWnd")) } else { self.secondary_tray(taskbar) };
        let mut target = None;
        if let (Some(tb), Some(tr), Some(mon)) = (win::rect_of(taskbar), tray, win::monitor_rect(monitor, false)) {
            if !self.fullscreen_app_on(taskbar, mon) {
                let dpi = unsafe { GetDpiForWindow(taskbar) };
                let scale = if dpi > 0 { dpi as f32 / 96.0 } else { 1.0 };
                if (scale - self.scale).abs() > 0.001 {
                    self.scale = scale;
                    self.bounds = None;
                }
                target = place(tb, tr, self.size(), mon);
            }
        }
        let Some(t) = target else {
            if self.shown {
                unsafe {
                    let _ = ShowWindow(self.hwnd, SW_HIDE);
                }
                self.hide_tip();
            }
            self.shown = false;
            return;
        };
        let moved = self.bounds != Some(t);
        self.bounds = Some(t);
        if moved {
            self.render();
        }
        // Re-raise only when the taskbar has come above us. With the menu open, just under it, so it
        // isn't covered; skipping it then left the widget hidden after a full-screen app went away.
        let raise = !self.shown || moved || win::is_above(taskbar, self.hwnd);
        if raise {
            let after = if self.menu_open { crate::ui::popup::current().unwrap_or(HWND_TOPMOST) } else { HWND_TOPMOST };
            unsafe {
                let _ = SetWindowPos(
                    self.hwnd,
                    after,
                    t.left,
                    t.top,
                    t.width(),
                    t.height(),
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            }
        }
        self.shown = true;
    }

    /// The clock area of a taskbar on another display, which has no tray window: found by a thread of
    /// its own (see `tray_watch`). None until it has answered for this taskbar where it is now.
    fn secondary_tray(&mut self, taskbar: HWND) -> Option<Rect> {
        let tb = win::rect_of(taskbar)?;
        let known = tray_watch(taskbar);
        let (h, r, left) = known?;
        if h != taskbar.0 as isize || r != tb {
            return None;
        }
        Some(Rect { left: left.unwrap_or(tb.right), ..tb })
    }

    /// Whether a window covers the taskbar and its whole screen (a full-screen game or video): then the
    /// taskbar is out of sight, and the widget goes too.
    fn fullscreen_app_on(&self, taskbar: HWND, monitor: Rect) -> bool {
        let over: Vec<Rect> = win::windows_over(taskbar).into_iter().filter(|&w| w != self.hwnd).filter_map(win::rect_of).collect();
        hides_taskbar(&over, monitor)
    }

    /// Draws the current look. Nothing is drawn until the widget has a place, so it never flashes at (0,0).
    pub fn render(&mut self) {
        let Some(bounds) = self.bounds else { return };
        let (w, h) = self.size();
        // Alpha 1/255 keeps the whole area hoverable and clickable while it looks fully transparent.
        if self.canvas.begin(w, h, windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 1.0 / 255.0 }).is_err() {
            return;
        }
        paint(&mut self.canvas, self.settings, &self.state, self.history.make_contiguous(), self.theme, &self.separator, self.scale);
        if self.canvas.end().is_ok() {
            self.canvas.present(self.hwnd, bounds.left, bounds.top);
        }
        crate::ui::settings_window::refresh();
    }

}

/// Draws a style with the given reading at scale `s`, its corner at the canvas origin. Also used for the
/// previews in the settings window.
pub fn paint(canvas: &mut Canvas, settings: Settings, state: &ReadingState, history: &[Option<[f64; 6]>], theme: Theme, sep: &str, s: f32) {
        let frame = state.frame.clone();
        let has_data = frame.is_some();
        let imbalance = state.imbalance;
        let bar = color(bar_color(settings.color, imbalance, has_data, theme, settings.warning_rgb()), 1.0);
        let text = color(text_color(imbalance, has_data, theme, settings.warning_rgb()), 1.0);
        let sep = sep.to_string();
        let highest = frame.as_ref().map(|f| f.current_a[highest_index(&f.current_a)]);
        let weight = settings.weight.value();
        let style = settings.style;
        let currents = frame.as_ref().map_or([0.0; 6], |f| f.current_a);

        let side_width = (style.logical_size().0 as f32 - TEXT_LEFT) * s;
        let side = |canvas: &mut Canvas, label: &str, size: f32, top: f32, height: f32| {
            canvas.text(
                label,
                TEXT_FONT,
                weight,
                px(size, s) as f32,
                px(TEXT_LEFT, s) as f32,
                px(top, s) as f32,
                side_width,
                px(height, s) as f32,
                Align::Left,
                text,
            );
        };
        match style {
            Style::Numbers => {
                let hi = frame.as_ref().map(|f| highest_index(&f.current_a));
                let xs = steps(1.0, NUMBER_COLUMN, 3, s);
                let ys = [px(3.0, s), px(20.0, s)];
                for i in 0..6 {
                    let c = if Some(i) == hi && !imbalance { bar } else { text };
                    let label = short_label(frame.as_ref().map(|f| f.current_a[i]), &sep);
                    canvas.text(
                        &label,
                        TEXT_FONT,
                        weight,
                        px(12.0, s) as f32,
                        xs[i % 3] as f32,
                        ys[i / 3] as f32,
                        px(NUMBER_COLUMN, s) as f32,
                        px(17.0, s) as f32,
                        Align::Center,
                        c,
                    );
                }
            }
            Style::Dot => {
                let r = px(DOT_DIAMETER, s) as f32 / 2.0;
                let clear = windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F { a: 0.0, ..bar };
                canvas.fill_circle(px(style.logical_size().0 as f32, s) as f32 / 2.0, px(HEIGHT as f32, s) as f32 / 2.0, r, bar, clear, 0.0);
            }
            Style::Graph => {
                let (left, top, w, h) = (px(METER_LEFT, s) as f32, px(GRAPH_TOP, s) as f32, px(METER_WIDTH, s) as f32, px(GRAPH_HEIGHT, s) as f32);
                // A faint floor, so an idle minute still reads as a graph.
                canvas.fill_round_rect(left, top + h, w, s.max(1.0), 0.0, windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F { a: 0.35, ..text });
                for run in total_line(history, w, h) {
                    canvas.polyline(&run, left, top, bar, (1.5 * s).max(1.0));
                }
                side(canvas, &amps_label(highest, &sep), 12.0, 4.0, 18.0);
                side(canvas, &second_line_label(SecondLine::Power, frame.as_ref(), &sep), 12.0, 20.0, 18.0);
            }
            Style::Meters => {
                let (width, height, pitch, left) = (px(METER_WIDTH, s), px(METER_HEIGHT, s), px(METER_PITCH, s), px(METER_LEFT, s));
                let top = (px(HEIGHT as f32, s) - (pitch * 5 + height)) / 2;
                for (i, a) in currents.iter().enumerate() {
                    let len = bar_length(*a, width, height);
                    let y = top + i as i32 * pitch;
                    canvas.fill_round_rect(left as f32, y as f32, len as f32, height as f32, height as f32 / 2.0, bar);
                }
                side(canvas, &amps_label(highest, &sep), 13.0, 0.0, 40.0);
            }
            Style::BarsHighest | Style::BarsHighestPower => {
                let (max, width) = (px(BAR_MAX, s), px(BAR_WIDTH, s));
                let bottom = px(BAR_TOP, s) + max;
                for (i, x) in steps(2.0, BAR_PITCH, 6, s).into_iter().enumerate() {
                    let len = bar_length(currents[i], max, px(BAR_MIN, s));
                    let radius = len.min(width) as f32 / 2.0;
                    canvas.fill_round_rect(x as f32, (bottom - len) as f32, width as f32, len as f32, radius, bar);
                }
                if style == Style::BarsHighestPower {
                    // The clock's size: two lines like its time and date.
                    side(canvas, &amps_label(highest, &sep), 12.0, 4.0, 18.0);
                    side(canvas, &second_line_label(settings.second_line, frame.as_ref(), &sep), 12.0, 20.0, 18.0);
                } else {
                    side(canvas, &amps_label(highest, &sep), 13.0, 0.0, 40.0);
                }
            }
        }
}

/// What the clock watcher last found: (taskbar, where it was, where its clock starts or None if it has
/// none), and which taskbar it should look at.
static TRAY_FOUND: std::sync::Mutex<Option<(isize, Rect, Option<i32>)>> = std::sync::Mutex::new(None);
static TRAY_WANTED: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
/// The widget window, so the clock watcher can tell it about a change at once.
static WIDGET: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
static TRAY_THREAD: std::sync::OnceLock<std::thread::Thread> = std::sync::OnceLock::new();
static TRAY_POKED: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);

/// Something happened that can change the clock area's width (a window going full screen turns on
/// Do Not Disturb, whose bell sits next to the clock): ask again at once and a few times right after.
fn tray_poke() {
    *TRAY_POKED.lock().unwrap_or_else(|e| e.into_inner()) = Some(std::time::Instant::now());
    if let Some(t) = TRAY_THREAD.get() {
        t.unpark();
    }
}

/// Asks for a taskbar's clock position and gives the last answer. The question goes to UI Automation
/// on a thread of its own: it waits on Explorer, and waiting on the widget's own thread let clicks and
/// timers run in the middle of it. A failed answer keeps the last good one, so the widget doesn't jump
/// onto the clock.
fn tray_watch(taskbar: HWND) -> Option<(isize, Rect, Option<i32>)> {
    static STARTED: std::sync::Once = std::sync::Once::new();
    TRAY_WANTED.store(taskbar.0 as isize, std::sync::atomic::Ordering::Relaxed);
    STARTED.call_once(|| {
        let spawned = std::thread::Builder::new().name("clock".into()).spawn(|| {
            unsafe {
                let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
            }
            loop {
                let wanted = TRAY_WANTED.load(std::sync::atomic::Ordering::Relaxed);
                let taskbar = HWND(wanted as *mut _);
                if let Some(tb) = win::rect_of(taskbar) {
                    let left = tray_left_of(&win::tray_parts(taskbar), tb);
                    let mut found = TRAY_FOUND.lock().unwrap_or_else(|e| e.into_inner());
                    let same = matches!(*found, Some((h, r, _)) if h == wanted && r == tb);
                    let changed = *found != Some((wanted, tb, left));
                    if left.is_some() || !same {
                        *found = Some((wanted, tb, left));
                        if changed {
                            let widget = HWND(WIDGET.load(std::sync::atomic::Ordering::Relaxed) as *mut _);
                            unsafe {
                                let _ = PostMessageW(widget, WM_TIMER, WPARAM(TIMER_LAYOUT), LPARAM(0));
                            }
                        }
                    }
                }
                // Quick while there's no answer yet or just after a poke, else every few seconds: the
                // clock's width changes with the time.
                let answered = matches!(*TRAY_FOUND.lock().unwrap_or_else(|e| e.into_inner()), Some((h, _, _)) if h == wanted);
                let poked = TRAY_POKED.lock().unwrap_or_else(|e| e.into_inner()).map(|t| t.elapsed().as_millis() as u64);
                std::thread::park_timeout(std::time::Duration::from_millis(tray_pause(poked, answered)));
            }
        });
        if let Ok(handle) = spawned {
            let _ = TRAY_THREAD.set(handle.thread().clone());
        }
    });
    *TRAY_FOUND.lock().unwrap_or_else(|e| e.into_inner())
}
