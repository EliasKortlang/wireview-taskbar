//! The settings window, laid out like Windows 11 Settings: cards on Mica, in light or dark mode with the
//! accent color. Every change applies at once; there is no OK button. It can be resized; the cards
//! stretch with it and the page scrolls.

use crate::ui::color_picker::{For, Picker};
use crate::ui::focus::{self, Dir};
use crate::lang::{fill, Lang};
use crate::model::*;
use crate::ui::popup::Item;
use crate::ui::render::{color, Align, Canvas, ICON_FONT, TEXT_FONT};
use crate::settings::{autostart_enabled, set_autostart, Settings};
use crate::system::setup::palette;
use crate::ui::widget::{paint, with_app};
use crate::system::win;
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
const WIDTH: f32 = 640.0; // also the narrowest the window gets
const MIN_HEIGHT: f32 = 360.0;
const START_HEIGHT: f32 = 680.0;
const PAD: f32 = 24.0;
const CARD_PAD: f32 = 16.0;
const CARD_GAP: f32 = 4.0; // between cards in a group, as in Windows Settings
const SECTION_GAP: f32 = 28.0;
const HEADING: f32 = 20.0; // a group's heading line, with 8 px below it
const CARD_RADIUS: f32 = 4.0;
const ROW: f32 = 68.0; // a card with a label and a control beside it
const ICON: f32 = 18.0; // a card's icon
const ICON_COL: f32 = 36.0; // from a card's inner left to its label
const SLIDER_W: f32 = 140.0;
const TILE_W: f32 = 104.0;
const TILE_H: f32 = 52.0;
const TILE_GAP: f32 = 8.0;
const SWATCH: f32 = 32.0;
const SWATCH_GAP: f32 = 6.0;
const FONT: f32 = 14.0;
const SMALL: f32 = 12.0;
const INFO_FONT: f32 = 13.0;
const INFO_BUTTON: f32 = 28.0; // the "i" behind a label
const INFO_LABEL: f32 = 92.0; // the narrowest the color names' column in the info box gets
const BUTTON_H: f32 = 32.0;
const COMBO_W: f32 = 200.0;
/// How many cards the page has, and the first one under the General heading.
const CARDS: usize = 18;
const FIRST_GENERAL: usize = 9;
/// Moves the page a little at a time after a turn of the mouse wheel.
const SCROLL_TIMER: usize = 7;

/// Sent to the window when the WireView app was found in the background.
const WM_APP_FOUND: u32 = WM_APP + 21;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hit {
    Style(usize),
    /// One of model::color_choices.
    Swatch(usize),
    MoreColors,
    /// One of model::warning_choices.
    WarningSwatch(usize),
    MoreWarningColors,
    Weight,
    Theme,
    SecondLine,
    Blur,
    /// The blurred hover box's opacity slider.
    Opacity,
    Language,
    Display,
    Browse,
    Download,
    DoubleClick,
    Notify,
    TestAlarm,
    Autostart,
    TrayIcon,
    DotGraph,
    AutoUpdate,
    CheckNow,
    /// The "i" on a card, which shows or hides its explanation.
    Info(usize),
    /// The "More colors" panel: its spectrum, brightness slider, hex box and buttons, and the dimmed
    /// page around it, which takes clicks without doing anything.
    PickerSpectrum,
    PickerSlider,
    PickerHex,
    PickerDone,
    PickerCancel,
    PickerBackdrop,
}

type Target = focus::Spot<Hit>;

impl Hit {
    /// The choices that are one stop for the Tab key, with the arrow keys between them.
    fn set(self) -> Option<u8> {
        match self {
            Hit::Style(_) => Some(0),
            Hit::Swatch(_) => Some(1),
            Hit::WarningSwatch(_) => Some(2),
            _ => None,
        }
    }

    fn is_toggle(self) -> bool {
        matches!(self, Hit::Blur | Hit::DotGraph | Hit::DoubleClick | Hit::Notify | Hit::Autostart | Hit::TrayIcon | Hit::AutoUpdate)
    }
}

/// What Enter or Space presses. In the color panel Enter means Done, unless Cancel has the focus.
fn pressed_by_key(focus: Option<Hit>, in_picker: bool, enter: bool) -> Option<Hit> {
    match focus {
        Some(Hit::PickerCancel | Hit::PickerDone) => focus,
        _ if in_picker => enter.then_some(Hit::PickerDone),
        Some(Hit::Opacity) => None, // a slider: the arrow keys move it
        _ => focus,
    }
}

struct Window {
    hwnd: HWND,
    canvas: Canvas,
    scale: f32,
    hover: Option<Hit>,
    pressed: Option<Hit>,
    tracking: bool,
    targets: Vec<Target>,
    /// The window's inside, in device pixels: the page is as wide; it shows `view` of the page's
    /// `height`, scrolled down by `scroll`.
    width: i32,
    view: i32,
    height: i32,
    scroll: f32,
    /// The display choices, named like Windows Settings names them (asked of Windows when needed,
    /// not on every redraw).
    displays: Vec<(u8, String)>,
    app_path: Option<String>,
    /// The "More colors" panel, while it's open, and what is being dragged in it.
    picker: Option<Picker>,
    dragging: Option<Hit>,
    /// The panel's spectrum (left, top, width, height) and the slider's travel (left, width), on the page.
    spectrum: (f32, f32, f32, f32),
    slider: (f32, f32),
    /// Where the page glides to after the mouse wheel; `scroll` follows it.
    target: f32,
    /// The opacity slider's travel (left, width), on the page.
    opacity: (f32, f32),
    /// The control the keyboard acts on; its ring shows once the keyboard is used, not after a click.
    focus: Option<Hit>,
    focus_visible: bool,
    /// The choices that are on now, in each set.
    chosen: Vec<Hit>,
    /// The cards whose explanation is shown.
    open: [bool; CARDS],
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
    /// The last minute, for the Graph style's preview.
    history: Vec<Option<[f64; 6]>>,
    autostart: bool,
    status: String,
    checking: bool,
}

fn view() -> Option<View> {
    with_app(|app| View {
        settings: app.settings,
        state: app.state.clone(),
        theme: app.ui_theme(),
        taskbar: app.theme,
        separator: app.separator.clone(),
        history: app.history.iter().copied().collect(),
        autostart: autostart_enabled(),
        status: app.update_status.clone(),
        checking: app.checking,
    })
}

/// One step of the page gliding to where the mouse wheel sent it: a third of the way each 10 ms,
/// so it starts fast and settles softly, about 150 ms in all.
fn glide(scroll: f32, target: f32) -> f32 {
    let left = target - scroll;
    // At least a pixel a step, so the end doesn't creep or jump.
    let step = (left.abs() * 0.3).max(1.0).min(left.abs());
    scroll + step.copysign(left)
}

/// The info box's dots: the normal color, the warning color and grey, as chosen below it.
fn info_colors(s: &Settings, taskbar: Theme) -> [Rgb; 3] {
    [s.color.rgb(taskbar), s.warning_rgb(), GREY]
}

/// Every display with a taskbar, the main one first, named as in Windows Settings.
fn displays() -> Vec<(u8, String)> {
    let names = win::display_names();
    let list: Vec<(u8, Option<String>, bool)> = win::taskbars()
        .iter()
        .filter(|b| b.main || b.display > 0)
        .map(|b| (b.display, names.iter().find(|n| n.0 == b.display && b.display > 0).map(|n| n.1.clone()), b.main))
        .collect();
    display_labels(&list)
}

fn app_path() -> Option<String> {
    crate::system::wireview_app::known().map(|p| p.to_string_lossy().into_owned())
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
            *w.borrow_mut() = Some(Window {
                hwnd,
                canvas,
                scale,
                hover: None,
                pressed: None,
                tracking: false,
                targets: Vec::new(),
                width: 0,
                view: 0,
                height: 0,
                scroll: 0.0,
                displays: displays(),
                app_path: app_path(),
                picker: None,
                dragging: None,
                spectrum: (0.0, 0.0, 1.0, 1.0),
                slider: (0.0, 1.0),
                target: 0.0,
                opacity: (0.0, 1.0),
                focus: None,
                focus_visible: false,
                chosen: Vec::new(),
                open: [false; CARDS],
            })
        });
        apply_theme(hwnd);
        with(|w| w.place());
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        crate::system::wireview_app::search_in_background(hwnd, WM_APP_FOUND);
    }
}

/// Redraws the window if it's open (new reading, changed setting, update status).
pub fn refresh() {
    with(|w| w.draw());
}

/// Follows a change of Windows' look: light or dark, accent color, contrast theme.
pub fn theme_changed() {
    if let Some(hwnd) = with(|w| w.hwnd) {
        apply_theme(hwnd);
        refresh();
    }
}

/// Closes the window if it's open.
pub fn close() {
    if let Some(hwnd) = with(|w| w.hwnd) {
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
    }
}

const STYLE: WINDOW_STYLE = WS_OVERLAPPEDWINDOW;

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

/// The window's outer size for an inside of `w` by `h` device pixels.
fn outer(w: i32, h: i32, scale: f32) -> (i32, i32) {
    let mut r = RECT { left: 0, top: 0, right: w, bottom: h };
    unsafe {
        let _ = AdjustWindowRectExForDpi(&mut r, STYLE, false, WINDOW_EX_STYLE(0), (scale * 96.0).round() as u32);
    }
    (r.right - r.left, r.bottom - r.top)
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
        WM_SIZE => {
            let (cw, ch) = ((lparam.0 & 0xFFFF) as i32, ((lparam.0 >> 16) & 0xFFFF) as i32);
            with(|w| {
                if cw > 0 && ch > 0 && (cw, ch) != (w.width, w.view) {
                    w.width = cw;
                    w.view = ch;
                    w.draw();
                }
            });
            LRESULT(0)
        }
        WM_GETMINMAXINFO => {
            let scale = with(|w| w.scale).unwrap_or(GetDpiForWindow(hwnd) as f32 / 96.0);
            let (mw, mh) = outer(px(WIDTH, scale), px(MIN_HEIGHT, scale), scale);
            let info = &mut *(lparam.0 as *mut MINMAXINFO);
            info.ptMinTrackSize = POINT { x: mw, y: mh };
            LRESULT(0)
        }
        WM_EXITSIZEMOVE => {
            // Remember the size for next time (not when maximized).
            if !IsZoomed(hwnd).as_bool() {
                if let Some((cw, ch, scale)) = with(|w| (w.width, w.view, w.scale)) {
                    let logical = |v: i32| (v as f32 / scale).round().clamp(0.0, u16::MAX as f32) as u16;
                    with_app(|app| {
                        let mut s = app.settings;
                        s.window = (logical(cw), logical(ch));
                        if s != app.settings {
                            app.change(s);
                        }
                    });
                }
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let notches = ((wparam.0 >> 16) & 0xFFFF) as i16 as f32 / 120.0;
            with(|w| {
                if w.picker.is_some() {
                    return;
                }
                // Where to go; the timer glides there. A new turn adds to where it was going.
                let max = (w.height - w.view).max(0) as f32;
                w.target = (w.target - notches * px(96.0, w.scale) as f32).clamp(0.0, max);
                SetTimer(hwnd, SCROLL_TIMER, 10, None);
            });
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == SCROLL_TIMER => {
            with(|w| {
                w.scroll = glide(w.scroll, w.target);
                if w.scroll == w.target {
                    let _ = KillTimer(hwnd, SCROLL_TIMER);
                }
                if w.dragging.is_none() && w.pressed.is_none() {
                    // What's under the mouse has moved.
                    let mut p = POINT::default();
                    let _ = GetCursorPos(&mut p);
                    let _ = ScreenToClient(hwnd, &mut p);
                    w.hover = w.hit(p.x as f32, p.y as f32);
                }
                w.draw();
            });
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (x, y) = point();
            with(|w| {
                if w.dragging.is_some() {
                    w.drag(x, y);
                    return;
                }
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
                let hit = w.hit(x, y);
                if hit.is_some() && hit != Some(Hit::PickerBackdrop) {
                    w.focus = hit; // the keyboard goes on from here
                }
                w.focus_visible = false;
                if let Some(p) = &mut w.picker {
                    // Clicking anywhere else ends typing in the hex box.
                    if p.typing && hit != Some(Hit::PickerHex) {
                        p.end_typing();
                    }
                    if hit == Some(Hit::PickerHex) {
                        p.typing = true;
                    }
                }
                if matches!(hit, Some(Hit::PickerSpectrum | Hit::PickerSlider | Hit::Opacity)) {
                    w.dragging = hit;
                    SetCapture(hwnd);
                    w.drag(x, y);
                    return;
                }
                w.pressed = hit;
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
            if with(|w| w.dragging.take().is_some()) == Some(true) {
                return LRESULT(0);
            }
            let action = with(|w| {
                let pressed = w.pressed.take();
                w.draw();
                pressed.filter(|p| w.hit(x, y) == Some(*p))
            })
            .flatten();
            if let Some(hit) = action {
                act(hwnd, hit);
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let dir = |d: Dir| {
                with(|w| w.arrow(d));
            };
            match VIRTUAL_KEY(wparam.0 as u16) {
                VK_ESCAPE => {
                    // Escape closes the color panel first, then the window.
                    if with(|w| w.close_picker()) == Some(true) {
                        refresh();
                    } else {
                        let _ = DestroyWindow(hwnd);
                    }
                }
                VK_TAB => {
                    let back = GetKeyState(VK_SHIFT.0 as i32) < 0;
                    with(|w| w.tab(back));
                }
                VK_LEFT => dir(Dir::Left),
                VK_RIGHT => dir(Dir::Right),
                VK_UP => dir(Dir::Up),
                VK_DOWN => dir(Dir::Down),
                // Once per press, not again while the key is held down.
                key @ (VK_RETURN | VK_SPACE) if lparam.0 & (1 << 30) == 0 => {
                    if let Some(hit) = with(|w| w.press(key == VK_RETURN)).flatten() {
                        act(hwnd, hit);
                    }
                }
                _ => return DefWindowProcW(hwnd, msg, wparam, lparam),
            }
            LRESULT(0)
        }
        WM_CHAR => {
            // Typing a hex code in the color panel.
            with(|w| {
                if let Some(p) = w.picker.as_mut().filter(|p| p.typing) {
                    match char::from_u32(wparam.0 as u32) {
                        Some('\u{8}') => p.backspace(),
                        Some(ch) => p.type_char(ch),
                        None => {}
                    }
                    w.draw();
                }
            });
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let r = *(lparam.0 as *const RECT);
            with(|w| w.scale = (wparam.0 & 0xFFFF) as f32 / 96.0);
            let _ = SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            with(|w| w.draw());
            LRESULT(0)
        }
        WM_APP_FOUND => {
            with(|w| {
                w.app_path = app_path();
                w.draw();
            });
            LRESULT(0)
        }
        WM_DISPLAYCHANGE => {
            with(|w| {
                w.displays = displays();
                w.draw();
            });
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_SETTINGCHANGE | WM_THEMECHANGED | WM_DWMCOLORIZATIONCOLORCHANGED => {
            // The widget picks the new theme up on the same broadcast; follow it.
            apply_theme(hwnd);
            with(|w| {
                w.displays = displays(); // also sent when a taskbar comes or goes
                w.draw();
            });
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

fn act(hwnd: HWND, hit: Hit) {
    let t = crate::lang::t();
    match hit {
        Hit::Autostart => set_autostart(!autostart_enabled()),
        Hit::TestAlarm => {
            let _ = crate::ui::alarm::show(t.test_title, t.test_text);
        }
        Hit::CheckNow => {
            with_app(|app| app.check_for_updates(crate::ui::widget::Asked::FromSettings));
        }
        Hit::Download => crate::system::wireview_app::open_download_page(),
        Hit::Info(i) => {
            with(|w| w.open[i] = !w.open[i]);
        }
        Hit::Browse => {
            if crate::system::wireview_app::choose(hwnd) {
                with(|w| w.app_path = app_path());
            }
        }
        Hit::Language => {
            let Some(current) = with_app(|app| app.settings.language) else { return };
            let mut items = vec![Item::choice(t.windows_language, 0, current.is_none())];
            items.extend(Lang::ALL.iter().enumerate().map(|(i, l)| Item::choice(l.native_name(), i as u32 + 1, current == Some(*l))));
            if let Some(id) = drop_down(hwnd, hit, items) {
                change(|s| s.language = if id == 0 { None } else { Lang::ALL.get(id as usize - 1).copied() });
                with(|w| w.displays = displays()); // "(main display)" is in the new language too
            }
        }
        Hit::Display => {
            let Some((list, shown)) = with(|w| w.displays.clone()).zip(with_app(|app| app.settings.display)) else { return };
            let shown = if list.iter().any(|d| d.0 == shown) { shown } else { 0 };
            let items = list.iter().map(|(n, name)| Item::choice(name, *n as u32, *n == shown)).collect();
            if let Some(n) = drop_down(hwnd, hit, items) {
                change(|s| s.display = n as u8);
            }
        }
        Hit::MoreColors | Hit::MoreWarningColors => {
            let Some(s) = with_app(|app| app.settings) else { return };
            let picker = if hit == Hit::MoreColors { Picker::new(s.custom).for_target(For::Bars) } else { Picker::new(s.warning_custom).for_target(For::Warning) };
            with(|w| {
                w.picker = Some(picker);
                w.hover = None;
                w.focus = Some(Hit::PickerSpectrum);
            });
        }
        Hit::PickerCancel => {
            with(|w| w.close_picker());
        }
        Hit::PickerDone => {
            let Some((target, c)) = with(|w| w.picker.as_ref().map(|p| (p.target, p.rgb()))).flatten() else { return };
            let Some(v) = view() else { return };
            if clashes(c, other_signal(&v, target)) {
                return;
            }
            change(|s| match target {
                For::Bars => {
                    s.custom = c;
                    s.color = BarColor::Custom(c);
                }
                For::Warning => {
                    s.warning_custom = c;
                    s.warning = Some(c);
                }
            });
            with(|w| w.close_picker());
        }
        Hit::SecondLine => {
            let Some(current) = with_app(|app| app.settings.second_line) else { return };
            let items = SecondLine::ALL.iter().enumerate().map(|(i, l)| Item::choice(&l.label(), i as u32, *l == current)).collect();
            if let Some(i) = drop_down(hwnd, hit, items) {
                change(|s| s.second_line = SecondLine::ALL[i as usize]);
            }
        }
        Hit::Weight => {
            let Some(current) = with_app(|app| app.settings.weight) else { return };
            let items = TextWeight::MENU_ORDER.iter().enumerate().map(|(i, wt)| Item::choice(wt.label(), i as u32, *wt == current)).collect();
            if let Some(i) = drop_down(hwnd, hit, items) {
                change(|s| s.weight = TextWeight::MENU_ORDER[i as usize]);
            }
        }
        Hit::Theme => {
            let Some(current) = with_app(|app| app.settings.theme) else { return };
            let items = ThemeMode::ALL.iter().enumerate().map(|(i, m)| Item::choice(m.label(), i as u32, *m == current)).collect();
            if let Some(i) = drop_down(hwnd, hit, items) {
                change(|s| s.theme = ThemeMode::ALL[i as usize]);
            }
        }
        _ => {
            let Some(v) = view() else { return };
            let colors = color_choices(v.settings.warning_rgb(), v.settings.custom);
            let warnings = warning_choices(v.settings.color.rgb(v.taskbar), v.settings.warning_custom);
            let linked = app_path().is_some();
            change(|s| match hit {
                Hit::Style(i) => s.style = Style::ALL[i],
                Hit::Swatch(i) => {
                    if let Some(&bc) = colors.get(i) {
                        if let BarColor::Custom(c) = bc {
                            s.custom = c;
                        }
                        s.color = bc;
                    }
                }
                Hit::WarningSwatch(i) => {
                    if let Some(&o) = warnings.get(i) {
                        if let Some(c) = o {
                            s.warning_custom = c;
                        }
                        s.warning = o;
                    }
                }
                Hit::Blur => s.blur = !s.blur,
                Hit::AutoUpdate => s.auto_update = !s.auto_update,
                Hit::TrayIcon => s.tray_icon = !s.tray_icon,
                Hit::DotGraph => s.dot_graph = !s.dot_graph,
                Hit::DoubleClick => s.double_click = Some(!s.opens_app(linked)),
                Hit::Notify => s.notify = !s.notify,
                _ => {}
            })
        }
    }
    apply_theme(hwnd);
    refresh();
}

/// Changes the widget's settings (which saves them).
fn change(f: impl FnOnce(&mut Settings)) {
    with_app(|app| {
        let mut s = app.settings;
        f(&mut s);
        if s != app.settings {
            app.change(s);
        }
    });
}

/// Opens a drop-down list under the control `hit` and returns the chosen id.
fn drop_down(hwnd: HWND, hit: Hit, items: Vec<Item>) -> Option<u32> {
    let (rect, scale) = with(|w| w.screen_rect(hit).map(|r| (r, w.scale))).flatten()?;
    let theme = with_app(|app| app.ui_theme())?;
    crate::ui::popup::track_list(hwnd, items, scale, theme, rect)
}

/// The color a new `target` color must not look like (besides grey): the other signal.
fn other_signal(v: &View, target: For) -> Rgb {
    match target {
        For::Bars => v.settings.warning_rgb(),
        For::Warning => v.settings.color.rgb(v.taskbar),
    }
}

/// Shortens a path in the middle ("C:\Users\…\WireView2.exe") until it fits `max`.
fn shorten(c: &mut Canvas, text: &str, size: f32, max: f32) -> String {
    if c.measure(text, TEXT_FONT, 400, size).0 <= max {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut keep = chars.len();
    while keep > 2 {
        keep -= 1;
        let tail = (keep * 2).div_ceil(3);
        let head = keep - tail;
        let short: String = chars[..head].iter().chain(['…'].iter()).chain(chars[chars.len() - tail..].iter()).collect();
        if c.measure(&short, TEXT_FONT, 400, size).0 <= max {
            return short;
        }
    }
    "…".to_string()
}

impl Window {
    /// Tab and Shift+Tab: the next or previous control, in the color panel while that's open.
    fn tab(&mut self, back: bool) {
        let spots: Vec<Target> = self.targets.iter().copied().filter(|t| t.0 != Hit::PickerBackdrop).collect();
        if let Some(hit) = focus::next(&spots, self.focus, back, Hit::set, |h| self.chosen.contains(&h)) {
            self.focus_on(hit);
        }
    }

    /// The arrow keys: to another choice in the same set, or a slider's knob.
    fn arrow(&mut self, dir: Dir) {
        let Some(hit) = self.focus else { return };
        let (dx, dy) = match dir {
            Dir::Left => (-1.0, 0.0),
            Dir::Right => (1.0, 0.0),
            Dir::Up => (0.0, -1.0),
            Dir::Down => (0.0, 1.0),
        };
        match (hit, &mut self.picker) {
            (Hit::PickerSpectrum, Some(p)) => p.set_spectrum(p.h / 360.0 + dx * 0.02, 1.0 - p.s + dy * 0.02),
            (Hit::PickerSlider, Some(p)) => p.set_value(p.v + (dx - dy) * 0.02),
            (Hit::Opacity, None) => change(|s| s.blur_opacity = (s.blur_opacity as f32 + (dx - dy) * 5.0).clamp(0.0, 100.0) as u8),
            _ => match focus::within(&self.targets, hit, dir, Hit::set) {
                Some(to) => return self.focus_on(to),
                None => return,
            },
        }
        self.focus_visible = true;
        self.draw();
    }

    /// Enter or Space: what they press, with the page where it was going to.
    fn press(&mut self, enter: bool) -> Option<Hit> {
        let hit = pressed_by_key(self.focus, self.picker.is_some(), enter)?;
        self.focus_visible = true;
        self.scroll = self.target;
        self.draw();
        Some(hit)
    }

    fn focus_on(&mut self, hit: Hit) {
        self.focus = Some(hit);
        self.focus_visible = true;
        if let Some(p) = &mut self.picker {
            // The hex box takes typing as soon as it has the focus.
            if hit == Hit::PickerHex {
                p.typing = true;
            } else if p.typing {
                p.end_typing();
            }
        } else if let Some(&(_, _, top, _, bottom)) = self.targets.iter().find(|t| t.0 == hit) {
            let max = (self.height - self.view).max(0) as f32;
            self.target = focus::scroll_to(self.target, self.view as f32, top, bottom, px(56.0, self.scale) as f32).clamp(0.0, max);
            if self.target != self.scroll {
                unsafe {
                    SetTimer(self.hwnd, SCROLL_TIMER, 10, None);
                }
            }
        }
        self.draw();
    }

    /// Closes the color panel, with the focus back on the button that opened it. False if it wasn't open.
    fn close_picker(&mut self) -> bool {
        let Some(p) = self.picker.take() else { return false };
        self.focus = Some(if p.target == For::Bars { Hit::MoreColors } else { Hit::MoreWarningColors });
        true
    }

    /// Follows the mouse in the color panel's spectrum or slider.
    fn drag(&mut self, x: f32, y: f32) {
        let y = y + self.scroll;
        let ((sx, sy, sw, sh), (lx, lw)) = (self.spectrum, self.slider);
        if self.dragging == Some(Hit::Opacity) {
            let (ox, ow) = self.opacity;
            let percent = ((x - ox) / ow * 100.0).round().clamp(0.0, 100.0) as u8;
            change(|s| s.blur_opacity = percent);
            self.draw();
            return;
        }
        if let Some(p) = &mut self.picker {
            match self.dragging {
                Some(Hit::PickerSpectrum) => p.set_spectrum((x - sx) / sw, (y - sy) / sh),
                Some(Hit::PickerSlider) => p.set_value((x - lx) / lw),
                _ => return,
            }
        }
        self.draw();
    }

    fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        let y = y + self.scroll;
        self.targets.iter().find(|(_, l, t, r, b)| x >= *l && x < *r && y >= *t && y < *b).map(|t| t.0)
    }

    /// A control's place on the screen.
    fn screen_rect(&self, hit: Hit) -> Option<Rect> {
        let &(_, l, t, r, b) = self.targets.iter().find(|t| t.0 == hit)?;
        let mut corners = [POINT { x: l as i32, y: (t - self.scroll) as i32 }, POINT { x: r as i32, y: (b - self.scroll) as i32 }];
        unsafe {
            let _ = ClientToScreen(self.hwnd, &mut corners[0]);
            let _ = ClientToScreen(self.hwnd, &mut corners[1]);
        }
        Some(Rect { left: corners[0].x, top: corners[0].y, right: corners[1].x, bottom: corners[1].y })
    }

    /// Gives the new window its size (the remembered one, or a default that fits the screen) and centres
    /// it on the screen with the taskbar.
    fn place(&mut self) {
        let (lw, lh) = with_app(|app| app.settings.window).unwrap_or((0, 0));
        let (lw, lh) = if lw > 0 && lh > 0 { (lw as f32, lh as f32) } else { (WIDTH, START_HEIGHT) };
        let work = win::monitor_rect(win::monitor_of(win::find("Shell_TrayWnd")), true).unwrap_or_default();
        let (fw, fh) = outer(0, 0, self.scale);
        let cw = px(lw.max(WIDTH), self.scale).min(work.width() - fw);
        let ch = px(lh.max(MIN_HEIGHT), self.scale).min(work.height() - fh - px(32.0, self.scale));
        let (ow, oh) = outer(cw, ch, self.scale);
        let (x, y) = (work.left + (work.width() - ow) / 2, work.top + (work.height() - oh) / 2);
        unsafe {
            let _ = SetWindowPos(self.hwnd, None, x, y, ow, oh, SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }

    fn draw(&mut self) {
        if self.width <= 0 || self.view <= 0 {
            return;
        }
        let Some(v) = view() else { return };
        let t = crate::lang::t();
        let p = palette(v.theme);
        let s = self.scale;
        let u = |x: f32| px(x, s) as f32;
        let w = self.width as f32;
        let accent = v.theme.accent;
        let (hover, pressed) = (self.hover, self.pressed);
        let state = |hit: Hit| if pressed == Some(hit) { 2 } else if hover == Some(hit) && pressed.is_none() { 1 } else { 0 };
        let (card, card_edge) = (p.card, p.card_edge);
        let contrast = v.theme.contrast;
        // Small signs on a button: quieter than its words, unless a contrast theme says otherwise.
        let sign = |st: usize| if contrast.is_some() { p.button_text[st] } else { p.secondary };
        let card_x = u(PAD);
        let card_w = w - 2.0 * u(PAD);
        let inner_x = card_x + u(CARD_PAD);
        let inner_w = card_w - 2.0 * u(CARD_PAD);
        let inner_r = inner_x + inner_w;

        // Measuring, before anything is drawn.
        let c = &mut self.canvas;
        let mut measure = |text: &str, weight: i32, size: f32| c.measure(text, TEXT_FONT, weight, size).0.ceil();

        // The info box: what the colors mean, one wrapped line or more per color.
        let info_names = [t.normal, t.imbalance, t.no_reading];
        let info_label = info_names.iter().map(|n| measure(n, 600, INFO_FONT * s) + u(12.0)).fold(u(INFO_LABEL), f32::max);
        let info_text_x = u(CARD_PAD) + u(28.0) + info_label;
        let info_text_w = card_w - info_text_x - u(CARD_PAD);

        // Every card starts with an icon; its label and hint sit after it, like FluentFlyout and Windows Settings.
        let text_x = inner_x + u(ICON_COL);
        let text_w = inner_w - u(ICON_COL);

        // Drop-down lists: as wide as their longest choice.
        let combo = |measure: &mut dyn FnMut(&str, i32, f32) -> f32, choices: &mut dyn Iterator<Item = &str>| {
            let widest = choices.map(|c| measure(c, 400, FONT * s)).fold(0.0, f32::max);
            (widest + u(12.0) + u(40.0)).max(u(COMBO_W)).min(inner_w * 0.6).round()
        };
        let language = v.settings.language.map_or(t.windows_language, |l| l.native_name());
        let language_w = combo(&mut measure, &mut std::iter::once(t.windows_language).chain(Lang::ALL.iter().map(|l| l.native_name())));
        let display_w = combo(&mut measure, &mut self.displays.iter().map(|d| d.1.as_str()));
        let second_names: Vec<String> = SecondLine::ALL.iter().map(|l| l.label()).collect();
        let second_w = combo(&mut measure, &mut second_names.iter().map(|n| n.as_str()));
        let weight_w = combo(&mut measure, &mut TextWeight::MENU_ORDER.iter().map(|wt| wt.label()));
        let theme_w = combo(&mut measure, &mut ThemeMode::ALL.iter().map(|m| m.label()));

        // The two color cards: every color at once, the chosen one ringed. The hint names the color
        // under the mouse, or else the chosen one.
        let color_list = color_choices(v.settings.warning_rgb(), v.settings.custom);
        let warning_list = warning_choices(v.settings.color.rgb(v.taskbar), v.settings.warning_custom);
        let color_name = |bc: BarColor| match bc {
            BarColor::Custom(c) => crate::settings::hex(c),
            other => other.label(v.taskbar).to_string(),
        };
        let warning_name = |o: Option<Rgb>| o.map_or(t.red.to_string(), crate::settings::hex);
        let color_hint = match self.hover {
            Some(Hit::Swatch(i)) => color_list.get(i).map(|bc| color_name(*bc)),
            _ => None,
        }
        .unwrap_or_else(|| color_name(v.settings.color));
        let warning_hint = match self.hover {
            Some(Hit::WarningSwatch(i)) => warning_list.get(i).map(|o| warning_name(*o)),
            _ => None,
        }
        .unwrap_or_else(|| warning_name(v.settings.warning));
        let open = self.open;
        let warning_hint = if open[4] { format!("{} · {}", t.warning_hint, warning_hint) } else { warning_hint };

        // Buttons sized to their text.
        let button = |measure: &mut dyn FnMut(&str, i32, f32) -> f32, text: &str| (measure(text, 400, FONT * s) + u(24.0) * 2.0).max(u(96.0)).round();
        let browse_w = button(&mut measure, t.browse);
        let download_w = (u(34.0) + measure(t.download, 400, FONT * s) + u(16.0)).round().max(u(96.0));
        let test_w = button(&mut measure, t.send_test);
        let more_w = button(&mut measure, t.more_colors);
        let check_w = (u(34.0) + measure(t.menu_check_updates, 400, FONT * s) + u(16.0)).round();
        let toggle_text_w = measure(t.on, 400, FONT * s).max(measure(t.off, 400, FONT * s));
        let percent = format!("{}%", v.settings.blur_opacity);
        let percent_w = measure("100%", 400, FONT * s).ceil();
        let app_text = match &self.app_path {
            Some(path) => shorten(c, path, SMALL * s, text_w - browse_w - download_w - u(32.0)),
            None => t.wireview_app_missing.to_string(),
        };
        let display_hint = if self.displays.len() > 1 { t.display_hint } else { t.display_more };
        let version = fill(t.version, &[env!("CARGO_PKG_VERSION")]);
        let status = if v.checking { t.checking.to_string() } else { v.status.clone() };
        let mut measure = |text: &str, weight: i32, size: f32| c.measure(text, TEXT_FONT, weight, size).0.ceil();
        let toggle_w = toggle_text_w + u(12.0) + u(40.0);
        let slider_w = u(SLIDER_W);
        let blur_w = toggle_w + if v.settings.blur { u(16.0) + percent_w + u(12.0) + slider_w } else { 0.0 };

        // The cards with a label and controls: (card, icon, label, what stands under the label, the
        // explanation behind the "i", the controls' width). The controls go under the label when they
        // don't fit beside it.
        type Row<'a> = (usize, &'a str, &'a str, Option<&'a str>, Option<&'a str>, f32);
        let rows: [Row; 14] = [
            (2, "\u{E8FD}", t.second_line, None, Some(t.second_line_hint), second_w),
            (5, "\u{E8DD}", t.text_weight, None, None, weight_w),
            (6, "\u{E706}", t.theme, None, Some(t.theme_hint), theme_w),
            (7, "\u{E81E}", t.hover_blur, None, Some(t.hover_blur_hint), blur_w),
            (8, "\u{E9D2}", t.dot_graph, None, Some(t.dot_graph_hint), toggle_w),
            (9, "\u{E774}", t.language, None, None, language_w),
            (10, "\u{E7F4}", t.display, None, Some(display_hint), display_w),
            (11, "\u{E8E5}", t.wireview_app, Some(app_text.as_str()), None, download_w + u(8.0) + browse_w),
            (12, "\u{E8B0}", t.double_click, None, Some(t.double_click_hint), toggle_w),
            (13, "\u{EA8F}", t.alarm_notification, None, Some(t.alarm_hint), test_w + u(16.0) + toggle_w),
            (14, "\u{E7E8}", t.start_with_windows, None, Some(t.start_hint), toggle_w),
            (15, "\u{E7C4}", t.tray_icon, None, Some(t.tray_icon_hint), toggle_w),
            (16, "\u{E777}", t.update_auto, None, Some(t.update_auto_hint), toggle_w),
            (17, "\u{E946}", version.as_str(), (!status.is_empty()).then_some(status.as_str()), None, check_w),
        ];
        let mut under = [false; CARDS];
        let mut controls_w = [0.0f32; CARDS];
        for &(i, _, label, hint, info, cw) in &rows {
            let info_w = if info.is_some() { u(INFO_BUTTON) + u(4.0) } else { 0.0 };
            let label_w = (measure(label, 400, FONT * s) + info_w).max(hint.map_or(0.0, |h| measure(h, 400, SMALL * s)));
            under[i] = label_w + u(32.0) + cw > text_w;
            controls_w[i] = cw;
        }

        // Card heights, top to bottom.
        let label_h = u(20.0);
        let row = u(ROW);
        let base_h = |i: usize| if under[i] { u(ROW) - u(10.0) + u(BUTTON_H) + u(14.0) } else { row };
        // The explanations that are open, under their cards' controls.
        let mut notes = [const { None }; CARDS];
        for &(i, _, _, _, info, _) in &rows {
            if let Some(layout) = info.filter(|_| open[i]).and_then(|text| c.paragraph(text, TEXT_FONT, 400, INFO_FONT * s, text_w)) {
                let h = Canvas::layout_height(&layout);
                notes[i] = Some((layout, base_h(i) - if under[i] { u(2.0) } else { u(14.0) }, h));
            }
        }
        let row_h = |i: usize| notes[i].as_ref().map_or(base_h(i), |(_, y, h)| (y + h + u(CARD_PAD)).round());
        // Style previews, as many in a line as fit.
        let tile_h = u(TILE_H) + u(6.0) + u(32.0);
        let tiles_per_line = (((inner_w + u(TILE_GAP)) / (u(TILE_W) + u(TILE_GAP))).floor() as usize).max(1);
        let tile_lines = Style::ALL.len().div_ceil(tiles_per_line);
        let tiles_h = tile_lines as f32 * tile_h + (tile_lines - 1) as f32 * u(TILE_GAP);
        let info_rows: Vec<(Rgb, &str, f32, Option<windows::Win32::Graphics::DirectWrite::IDWriteTextLayout>)> = info_colors(&v.settings, v.taskbar)
            .into_iter()
            .zip([(t.normal, t.normal_text), (t.imbalance, t.imbalance_text), (t.no_reading, t.no_reading_text)])
            .map(|(rgb, (name, text))| {
                let layout = c.paragraph(text, TEXT_FONT, 400, INFO_FONT * s, info_text_w);
                let h = layout.as_ref().map_or(u(20.0), |l| Canvas::layout_height(l).max(u(20.0)));
                (rgb, name, h, layout)
            })
            .collect();
        let info_head = u(CARD_PAD) + u(20.0) + u(CARD_PAD);
        let info_h = if open[0] { info_head - u(6.0) + info_rows.iter().map(|r| r.2 + u(8.0)).sum::<f32>() - u(8.0) + u(CARD_PAD) } else { info_head };
        // Color grids start under the label, as far in as the label.
        let per_row = (((text_w + u(SWATCH_GAP)) / (u(SWATCH) + u(SWATCH_GAP))).floor() as usize).max(1);
        let grid_h = |n: usize| n.div_ceil(per_row) as f32 * (u(SWATCH) + u(SWATCH_GAP)) - u(SWATCH_GAP);
        let colors_h = |n: usize| row - u(6.0) + grid_h(n) + u(12.0) + u(BUTTON_H) + u(CARD_PAD);
        let heights: [f32; CARDS] = [
            info_h,
            u(CARD_PAD) + label_h + u(12.0) + tiles_h + u(CARD_PAD) - u(4.0),
            row_h(2),
            colors_h(color_list.len()),
            colors_h(warning_list.len()),
            row_h(5),
            row_h(6),
            row_h(7),
            row_h(8),
            row_h(9),
            row_h(10),
            row_h(11),
            row_h(12),
            row_h(13),
            row_h(14),
            row_h(15),
            row_h(16),
            row_h(17),
        ];
        // Page title and the info box, then two groups under headings: Appearance (cards 1-8) and
        // General (9-16).
        let title_h = u(40.0);
        let mut tops = Vec::new();
        let mut headings = Vec::new();
        let mut y = u(PAD) + title_h + u(16.0);
        for (i, h) in heights.iter().enumerate() {
            if i == 1 || i == FIRST_GENERAL {
                y += u(SECTION_GAP) - u(CARD_GAP);
                headings.push(y);
                y += u(HEADING) + u(8.0);
            }
            tops.push(y);
            y += h + u(CARD_GAP);
        }
        let height = (y - u(CARD_GAP) + u(PAD)) as i32;
        self.height = height;
        let max_scroll = (height - self.view).max(0) as f32;
        self.scroll = self.scroll.clamp(0.0, max_scroll);
        self.target = self.target.clamp(0.0, max_scroll);
        let (scroll, view) = (self.scroll.round(), self.view as f32);
        // The page fills the window even when it's shorter.
        if self.canvas.begin(w as i32, height.max(self.view), D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }).is_err() {
            return;
        }
        self.canvas.fill_round_rect(0.0, 0.0, w, height.max(self.view) as f32, 0.0, p.page);
        let mut targets: Vec<Target> = Vec::new();
        let mut opacity_track = (0.0, 0.0);
        let c = &mut self.canvas;

        // Page title and group headings, like Windows Settings.
        c.text(t.menu_settings, "Segoe UI Variable Display", 600, 28.0 * s, u(PAD), u(PAD), w - 2.0 * u(PAD), title_h, Align::Left, p.text);
        for (y, text) in headings.iter().zip([t.appearance, t.general]) {
            c.text(text, TEXT_FONT, 600, FONT * s, card_x, *y, card_w, u(HEADING), Align::Left, p.text);
        }

        let card_box = |c: &mut Canvas, i: usize| {
            c.fill_round_rect(card_x, tops[i], card_w, heights[i], u(CARD_RADIUS), card);
            c.stroke_round_rect(card_x + 0.5, tops[i] + 0.5, card_w - 1.0, heights[i] - 1.0, u(CARD_RADIUS), card_edge, 1.0);
        };
        // A card's icon, label and what stands under it, in the card's first ROW of height; `info`: with
        // the "i" behind the label, and the explanation itself once that is clicked.
        let label = |c: &mut Canvas, targets: &mut Vec<Target>, i: usize, icon: &str, text: &str, secondary: Option<&str>, info: bool| {
            if info {
                let (hit, size) = (Hit::Info(i), u(INFO_BUTTON));
                let st = state(hit);
                let x = (text_x + c.measure(text, TEXT_FONT, 400, FONT * s).0 + u(4.0)).round();
                let y = (if secondary.is_some() { tops[i] + u(24.0) } else { tops[i] + row / 2.0 } - size / 2.0).round();
                if st > 0 {
                    c.fill_round_rect(x, y, size, size, u(4.0), p.button[st]);
                }
                let ink = if st > 0 { p.button_text[st] } else if open[i] { p.text } else { p.secondary };
                c.text("\u{E946}", ICON_FONT, 400, u(14.0), x, y, size, size, Align::Center, ink);
                targets.push((hit, x, y, x + size, y + size));
            }
            if let Some((note, y, _)) = &notes[i] {
                c.draw_layout(note, text_x, tops[i] + y, p.secondary);
            }
            c.text(icon, ICON_FONT, 400, u(ICON), inner_x, tops[i], u(ICON), row, Align::Center, p.text);
            if let Some(sub) = secondary {
                c.text(text, TEXT_FONT, 400, FONT * s, text_x, tops[i] + u(14.0), text_w, u(20.0), Align::Left, p.text);
                c.text(sub, TEXT_FONT, 400, SMALL * s, text_x, tops[i] + u(34.0), text_w, u(18.0), Align::Left, p.secondary);
            } else {
                c.text(text, TEXT_FONT, 400, FONT * s, text_x, tops[i], text_w, row, Align::Left, p.text);
            }
        };
        // A Windows 11 button; `icon` is a Segoe Fluent Icons glyph before the text.
        let push_button = |c: &mut Canvas, targets: &mut Vec<Target>, hit: Hit, text: &str, icon: Option<&str>, x: f32, y: f32, bw: f32| {
            let bh = u(BUTTON_H);
            let st = state(hit);
            c.fill_round_rect(x, y, bw, bh, u(4.0), p.button[st]);
            c.stroke_round_rect(x + 0.5, y + 0.5, bw - 1.0, bh - 1.0, u(4.0), p.button_edge, 1.0);
            if let Some(glyph) = icon {
                c.text(glyph, ICON_FONT, 400, u(14.0), x + u(12.0), y, u(16.0), bh, Align::Center, p.button_text[st]);
                c.text(text, TEXT_FONT, 400, FONT * s, x + u(34.0), y, bw - u(40.0), bh, Align::Left, p.button_text[st]);
            } else {
                c.text(text, TEXT_FONT, 400, FONT * s, x, y, bw, bh, Align::Center, p.button_text[st]);
            }
            targets.push((hit, x, y, x + bw, y + bh));
        };
        // Where a card's controls end on the right, and their middle: beside the label, or under it.
        let anchor = |i: usize| {
            if under[i] {
                (text_x + controls_w[i], tops[i] + row - u(10.0) + u(BUTTON_H) / 2.0)
            } else {
                (inner_r, tops[i] + row / 2.0)
            }
        };
        // A Windows 11 drop-down list (combo box), right-aligned in a card.
        let combo_box = |c: &mut Canvas, targets: &mut Vec<Target>, hit: Hit, text: &str, i: usize, bw: f32| {
            let (right, cy) = anchor(i);
            let (x, y, bh) = (right - bw, (cy - u(BUTTON_H) / 2.0).round(), u(BUTTON_H));
            let st = state(hit);
            c.fill_round_rect(x, y, bw, bh, u(4.0), p.button[st]);
            c.stroke_round_rect(x + 0.5, y + 0.5, bw - 1.0, bh - 1.0, u(4.0), p.button_edge, 1.0);
            c.text(text, TEXT_FONT, 400, FONT * s, x + u(12.0), y, bw - u(44.0), bh, Align::Left, p.button_text[st]);
            c.text("\u{E70D}", ICON_FONT, 400, u(12.0), x + bw - u(32.0), y, u(20.0), bh, Align::Center, sign(st));
            targets.push((hit, x, y, x + bw, y + bh));
        };

        // 0. What the colors mean, like a Windows 11 info bar, in the colors chosen below.
        card_box(c, 0);
        let st = state(Hit::Info(0));
        if st > 0 && contrast.is_none() {
            c.fill_round_rect(card_x, tops[0], card_w, info_head, u(CARD_RADIUS), p.button[st]);
        }
        let (ix, iy) = (inner_x, tops[0] + u(CARD_PAD));
        c.fill_circle(ix + u(8.0), iy + u(10.0), u(8.0), color(accent, 1.0), color(accent, 0.0), 0.0);
        c.text("i", TEXT_FONT, 700, 11.0 * s, ix, iy + u(1.0), u(16.0), u(18.0), Align::Center, p.on_accent);
        c.text(t.colors_title, TEXT_FONT, 600, FONT * s, ix + u(28.0), iy, inner_w - u(28.0), u(20.0), Align::Left, p.text);
        c.text(if open[0] { "\u{E70E}" } else { "\u{E70D}" }, ICON_FONT, 400, u(12.0), inner_r - u(16.0), iy, u(16.0), u(20.0), Align::Center, p.secondary);
        targets.push((Hit::Info(0), card_x, tops[0], card_x + card_w, tops[0] + info_head));
        let mut ry = iy + u(20.0) + u(10.0);
        for (rgb, name, h, layout) in info_rows.iter().filter(|_| open[0]) {
            c.fill_circle(ix + u(8.0), ry + u(10.0), u(5.0), color(*rgb, 1.0), color(*rgb, 0.0), 0.0);
            c.text(name, TEXT_FONT, 600, INFO_FONT * s, ix + u(28.0), ry, info_label, u(20.0), Align::Left, p.text);
            if let Some(l) = layout {
                c.draw_layout(l, card_x + info_text_x, ry + u(1.0), p.secondary);
            }
            ry += h + u(8.0);
        }

        // 1. Style: live previews.
        card_box(c, 1);
        c.text("\u{E771}", ICON_FONT, 400, u(ICON), inner_x, tops[1] + u(CARD_PAD), u(ICON), label_h, Align::Center, p.text);
        c.text(t.style, TEXT_FONT, 400, FONT * s, text_x, tops[1] + u(CARD_PAD), text_w, label_h, Align::Left, p.text);
        let tiles_y = tops[1] + u(CARD_PAD) + label_h + u(12.0);
        // The previews follow the window's theme, so they never stand out as black boxes on a light page.
        let taskbar_bg = if let Some(c) = contrast { color(c.window, 1.0) } else if v.theme.dark { color(Rgb(28, 28, 28), 1.0) } else { color(Rgb(243, 243, 243), 1.0) };
        for (i, style) in Style::ALL.into_iter().enumerate() {
            let x = inner_x + (i % tiles_per_line) as f32 * (u(TILE_W) + u(TILE_GAP));
            let ty = tiles_y + (i / tiles_per_line) as f32 * (tile_h + u(TILE_GAP));
            let (tw, th) = (u(TILE_W), u(TILE_H));
            let selected = v.settings.style == style;
            c.fill_round_rect(x, ty, tw, th, u(4.0), taskbar_bg);
            let edge = if selected { color(accent, 1.0) } else { [card_edge, p.button_edge, p.button_edge][state(Hit::Style(i))] };
            let ew = if selected { u(2.0) } else { 1.0 };
            c.stroke_round_rect(x + ew / 2.0, ty + ew / 2.0, tw - ew, th - ew, u(4.0), edge, ew);
            let (lw, lh) = style.logical_size();
            let ox = x + ((tw - px(lw as f32, s) as f32) / 2.0).round();
            let oy = ty + ((th - px(lh as f32, s) as f32) / 2.0).round();
            c.translate(ox, oy);
            paint(c, Settings { style, ..v.settings }, &v.state, &v.history, v.theme, &v.separator, s);
            c.translate(0.0, 0.0);
            if let Some(layout) = c.paragraph(&style.label(v.settings.second_line), TEXT_FONT, 400, SMALL * s, tw) {
                c.draw_layout(&layout, x, ty + th + u(6.0), if selected { p.text } else { p.secondary });
            }
            targets.push((Hit::Style(i), x, ty, x + tw, ty + tile_h));
        }

        // Every color of a color card, then "More colors".
        let grid = |c: &mut Canvas, targets: &mut Vec<Target>, i: usize, colors: &[(Rgb, bool)], hit: fn(usize) -> Hit, more: Hit| {
            let gy = tops[i] + row - u(6.0);
            for (k, &(rgb, chosen)) in colors.iter().enumerate() {
                let x = text_x + (k % per_row) as f32 * (u(SWATCH) + u(SWATCH_GAP));
                let y = gy + (k / per_row) as f32 * (u(SWATCH) + u(SWATCH_GAP));
                c.fill_round_rect(x, y, u(SWATCH), u(SWATCH), u(4.0), color(rgb, 1.0));
                c.stroke_round_rect(x + 0.5, y + 0.5, u(SWATCH) - 1.0, u(SWATCH) - 1.0, u(4.0), p.button_edge, 1.0);
                if chosen {
                    // The chosen color: a ring in the text color with a gap, as in Windows Settings.
                    c.stroke_round_rect(x - u(3.0), y - u(3.0), u(SWATCH) + u(6.0), u(SWATCH) + u(6.0), u(6.0), p.text, u(2.0));
                } else if state(hit(k)) > 0 {
                    c.stroke_round_rect(x + 0.5, y + 0.5, u(SWATCH) - 1.0, u(SWATCH) - 1.0, u(4.0), p.text, 1.0);
                }
                targets.push((hit(k), x, y, x + u(SWATCH), y + u(SWATCH)));
            }
            push_button(c, targets, more, t.more_colors, None, text_x, gy + grid_h(colors.len()) + u(12.0), more_w);
        };

        // 2. The two-line style's second line: power or a temperature.
        card_box(c, 2);
        label(c, &mut targets, 2, rows[0].1, t.second_line, None, true);
        combo_box(c, &mut targets, Hit::SecondLine, &v.settings.second_line.label(), 2, second_w);

        // 3. Color: blue first, then every other color.
        card_box(c, 3);
        label(c, &mut targets, 3, "\u{E790}", t.color, Some(&color_hint), false);
        let colors: Vec<(Rgb, bool)> = color_list.iter().map(|&bc| (bc.rgb(v.taskbar), bc == v.settings.color)).collect();
        grid(c, &mut targets, 3, &colors, Hit::Swatch, Hit::MoreColors);

        // 4. The alarm's color: red first, then every color that doesn't look like the normal one.
        card_box(c, 4);
        label(c, &mut targets, 4, "\u{E7BA}", t.warning_color, Some(&warning_hint), true);
        let warnings: Vec<(Rgb, bool)> = warning_list.iter().map(|&o| (o.unwrap_or(RED), o == v.settings.warning)).collect();
        grid(c, &mut targets, 4, &warnings, Hit::WarningSwatch, Hit::MoreWarningColors);

        // 5. Text weight.
        card_box(c, 5);
        label(c, &mut targets, 5, rows[1].1, t.text_weight, None, false);
        combo_box(c, &mut targets, Hit::Weight, v.settings.weight.label(), 5, weight_w);

        // 6. Theme for menus and windows.
        card_box(c, 6);
        label(c, &mut targets, 6, rows[2].1, t.theme, None, true);
        combo_box(c, &mut targets, Hit::Theme, v.settings.theme.label(), 6, theme_w);

        // Windows 11 toggle switch with "On"/"Off" before it.
        let toggle = |c: &mut Canvas, targets: &mut Vec<Target>, i: usize, on: bool, hit: Hit| {
            let (tw, th) = (u(40.0), u(20.0));
            let (right, cy) = anchor(i);
            let x = right - tw;
            let y = (cy - th / 2.0).round();
            let st = state(hit);
            if on {
                c.fill_round_rect(x, y, tw, th, th / 2.0, color(accent, [1.0, 0.9, 0.8][st]));
                c.fill_circle(x + tw - th / 2.0, y + th / 2.0, u([6.0, 7.0, 7.0][st]), p.on_accent, p.on_accent, 0.0);
            } else {
                c.fill_round_rect(x, y, tw, th, th / 2.0, p.button[st]);
                c.stroke_round_rect(x + 0.5, y + 0.5, tw - 1.0, th - 1.0, th / 2.0 - 0.5, p.check_edge, 1.0);
                c.fill_circle(x + th / 2.0, y + th / 2.0, u([6.0, 7.0, 7.0][st]) - u(1.0), sign(st), sign(st), 0.0);
            }
            let text_x = x - u(12.0) - toggle_text_w;
            c.text(if on { t.on } else { t.off }, TEXT_FONT, 400, FONT * s, text_x, y - u(2.0), toggle_text_w, th + u(4.0), Align::Right, p.text);
            targets.push((hit, text_x - u(4.0), y - u(8.0), right + u(CARD_PAD), y + th + u(8.0)));
            text_x
        };
        let button_y = |i: usize| (anchor(i).1 - u(BUTTON_H) / 2.0).round();

        // 7. The hover box on Windows' blur, with how much of its own color lies over it.
        card_box(c, 7);
        label(c, &mut targets, 7, rows[3].1, t.hover_blur, None, true);
        let toggle_left = toggle(c, &mut targets, 7, v.settings.blur, Hit::Blur);
        if v.settings.blur {
            let cy = anchor(7).1.round();
            let pct_x = toggle_left - u(16.0) - percent_w;
            c.text(&percent, TEXT_FONT, 400, FONT * s, pct_x, cy - u(12.0), percent_w, u(24.0), Align::Right, p.text);
            let track_x = pct_x - u(12.0) - slider_w;
            let f = v.settings.blur_opacity as f32 / 100.0;
            let (knob, th) = (u(10.0), u(4.0));
            let travel = slider_w - 2.0 * knob;
            let kx = track_x + knob + travel * f;
            c.fill_round_rect(track_x + knob, cy - th / 2.0, travel, th, th / 2.0, p.check_edge);
            c.fill_round_rect(track_x + knob, cy - th / 2.0, kx - track_x - knob, th, th / 2.0, color(accent, 1.0));
            c.fill_circle(kx, cy, knob, p.button[0], p.button_edge, 1.0);
            let st = state(Hit::Opacity);
            c.fill_circle(kx, cy, u([6.0, 7.0, 5.0][st]), color(accent, 1.0), color(accent, 0.0), 0.0);
            targets.push((Hit::Opacity, track_x, cy - u(14.0), track_x + slider_w, cy + u(14.0)));
            let last = targets.len() - 1;
            targets.swap(last - 1, last); // left to right, as the Tab key goes
            opacity_track = (track_x + knob, travel);
        }

        // 8. The graph in the status dot's hover box.
        card_box(c, 8);
        label(c, &mut targets, 8, rows[4].1, t.dot_graph, None, true);
        toggle(c, &mut targets, 8, v.settings.dot_graph, Hit::DotGraph);

        // 9. Language.
        card_box(c, 9);
        label(c, &mut targets, 9, rows[5].1, t.language, None, false);
        combo_box(c, &mut targets, Hit::Language, language, 9, language_w);

        // 10. Which display's taskbar, by the monitors' own names.
        card_box(c, 10);
        let shown = if self.displays.iter().any(|d| d.0 == v.settings.display) { v.settings.display } else { 0 };
        let shown_name = self.displays.iter().find(|d| d.0 == shown).map_or(String::new(), |d| d.1.clone());
        label(c, &mut targets, 10, rows[6].1, t.display, None, true);
        combo_box(c, &mut targets, Hit::Display, &shown_name, 10, display_w);

        // 11. The WireView app the widget opens on a double-click.
        card_box(c, 11);
        label(c, &mut targets, 11, rows[7].1, t.wireview_app, Some(&app_text), false);
        let download_x = anchor(11).0 - browse_w - u(8.0) - download_w;
        push_button(c, &mut targets, Hit::Download, t.download, Some("\u{E896}"), download_x, button_y(11), download_w);
        push_button(c, &mut targets, Hit::Browse, t.browse, None, anchor(11).0 - browse_w, button_y(11), browse_w);

        // 12. Whether a double-click opens that app.
        card_box(c, 12);
        label(c, &mut targets, 12, rows[8].1, t.double_click, None, true);
        toggle(c, &mut targets, 12, v.settings.opens_app(self.app_path.is_some()), Hit::DoubleClick);

        // 13. The alarm as a Windows notification, with a test.
        card_box(c, 13);
        label(c, &mut targets, 13, rows[9].1, t.alarm_notification, None, true);
        let toggle_left = toggle(c, &mut targets, 13, v.settings.notify, Hit::Notify);
        push_button(c, &mut targets, Hit::TestAlarm, t.send_test, None, toggle_left - u(16.0) - test_w, button_y(13), test_w);
        let last = targets.len() - 1;
        targets.swap(last - 1, last);

        // 14. Start with Windows.
        card_box(c, 14);
        label(c, &mut targets, 14, rows[10].1, t.start_with_windows, None, true);
        toggle(c, &mut targets, 14, v.autostart, Hit::Autostart);

        // 15. The icon under "Show hidden icons".
        card_box(c, 15);
        label(c, &mut targets, 15, rows[11].1, t.tray_icon, None, true);
        toggle(c, &mut targets, 15, v.settings.tray_icon, Hit::TrayIcon);

        // 16. Automatic updates.
        card_box(c, 16);
        label(c, &mut targets, 16, rows[12].1, t.update_auto, None, true);
        toggle(c, &mut targets, 16, v.settings.auto_update, Hit::AutoUpdate);

        // 17. Version and "Check for updates".
        card_box(c, 17);
        label(c, &mut targets, 17, rows[13].1, &version, (!status.is_empty()).then_some(status.as_str()), false);
        push_button(c, &mut targets, Hit::CheckNow, t.menu_check_updates, Some("\u{E895}"), anchor(17).0 - check_w, button_y(17), check_w);
        self.opacity = opacity_track;
        let on = |list: &[(Rgb, bool)], hit: fn(usize) -> Hit| list.iter().position(|o| o.1).map(hit);
        self.chosen = Style::ALL.iter().position(|o| *o == v.settings.style).map(Hit::Style).into_iter().chain(on(&colors, Hit::Swatch)).chain(on(&warnings, Hit::WarningSwatch)).collect();

        // The "More colors" panel: a Windows 11 dialog over the dimmed page.
        if let Some(pk) = &self.picker {
            targets.clear();
            let margin = u(16.0);
            c.fill_round_rect(0.0, scroll, w, view, 0.0, color(Rgb(0, 0, 0), 0.3));
            let (pad, title_h, gap, slider_h, note_h, footer_h) = (u(24.0), u(28.0), u(16.0), u(20.0), u(26.0), u(80.0));
            let dw = u(456.0).min(w - 2.0 * margin);
            let fixed = pad + title_h + gap + gap + slider_h + note_h + pad + footer_h;
            let spec_h = (view - 2.0 * margin - fixed).clamp(u(96.0), u(200.0)).round();
            let dh = fixed + spec_h;
            let dx = ((w - dw) / 2.0).round();
            let dy = (scroll + ((view - dh) / 2.0).max(margin)).round();
            let (content, base, edge) = if contrast.is_some() {
                (p.page, p.page, p.text)
            } else if v.theme.dark {
                (color(Rgb(0x2B, 0x2B, 0x2B), 1.0), color(Rgb(0x20, 0x20, 0x20), 1.0), color(Rgb(0x75, 0x75, 0x75), 0.4))
            } else {
                (color(WHITE, 1.0), color(Rgb(0xF3, 0xF3, 0xF3), 1.0), color(Rgb(0x75, 0x75, 0x75), 0.4))
            };
            // A soft shadow, then the box: content on top, the buttons' footer below.
            for i in 1..=6 {
                let e = u(i as f32 * 2.0);
                c.fill_round_rect(dx - e, dy - e + u(8.0), dw + 2.0 * e, dh + 2.0 * e, u(8.0) + e, color(Rgb(0, 0, 0), if v.theme.dark { 0.05 } else { 0.025 }));
            }
            let fy = dy + dh - footer_h;
            c.fill_round_rect(dx, dy, dw, dh, u(8.0), content);
            c.fill_round_rect(dx, fy, dw, footer_h, u(8.0), base);
            c.fill_round_rect(dx, fy, dw, u(8.0), 0.0, base);
            c.fill_round_rect(dx, fy, dw, s.max(1.0).round(), 0.0, p.divider);
            c.stroke_round_rect(dx + 0.5, dy + 0.5, dw - 1.0, dh - 1.0, u(8.0), edge, 1.0);
            c.text(t.pick_color, "Segoe UI Variable Display", 600, 20.0 * s, dx + pad, dy + pad, dw - 2.0 * pad, title_h, Align::Left, p.text);

            // The spectrum: hues left to right, fading to white downwards, with a ring on the color.
            let right_w = u(104.0);
            let (sx, sy) = (dx + pad, dy + pad + title_h + gap);
            let sw = dw - 2.0 * pad - u(24.0) - right_w;
            let hues: Vec<D2D1_COLOR_F> = [0xFF0000, 0xFFFF00, 0x00FF00, 0x00FFFF, 0x0000FF, 0xFF00FF, 0xFF0000].iter().map(|&h| color(Rgb((h >> 16) as u8, (h >> 8) as u8, h as u8), 1.0)).collect();
            c.fill_gradient(sx, sy, sw, spec_h, u(4.0), &hues, true);
            c.fill_gradient(sx, sy, sw, spec_h, u(4.0), &[color(WHITE, 0.0), color(WHITE, 1.0)], false);
            c.stroke_round_rect(sx + 0.5, sy + 0.5, sw - 1.0, spec_h - 1.0, u(4.0), p.button_edge, 1.0);
            let (rx, ry) = (sx + pk.h / 360.0 * sw, sy + (1.0 - pk.s) * spec_h);
            c.fill_circle(rx, ry, u(8.0), color(pk.hue_color(), 1.0), color(WHITE, 1.0), u(2.0));
            c.fill_circle(rx, ry, u(9.0) + 0.5, color(WHITE, 0.0), color(Rgb(0, 0, 0), 0.4), 1.0);
            targets.push((Hit::PickerSpectrum, sx - u(4.0), sy - u(4.0), sx + sw + u(4.0), sy + spec_h + u(4.0)));
            self.spectrum = (sx, sy, sw, spec_h);

            // Brightness: from black to the spectrum's color, with a Windows 11 slider thumb.
            let ly = sy + spec_h + gap;
            let knob = u(10.0);
            c.fill_gradient(sx, ly + u(4.0), sw, u(12.0), u(6.0), &[color(Rgb(0, 0, 0), 1.0), color(pk.hue_color(), 1.0)], true);
            c.stroke_round_rect(sx + 0.5, ly + u(4.0) + 0.5, sw - 1.0, u(12.0) - 1.0, u(6.0), p.button_edge, 1.0);
            let kx = sx + knob + pk.v * (sw - 2.0 * knob);
            let thumb = if let Some(c) = contrast { c.button } else if v.theme.dark { Rgb(0x45, 0x45, 0x45) } else { WHITE };
            c.fill_circle(kx, ly + slider_h / 2.0, knob, color(thumb, 1.0), p.button_edge, 1.0);
            c.fill_circle(kx, ly + slider_h / 2.0, u(if self.dragging == Some(Hit::PickerSlider) { 5.0 } else { 6.0 }), color(accent, 1.0), color(accent, 0.0), 0.0);
            targets.push((Hit::PickerSlider, sx, ly - u(4.0), sx + sw, ly + slider_h + u(4.0)));
            self.slider = (sx + knob, sw - 2.0 * knob);

            // A warning when the color could be taken for the other signal or for "no reading".
            let rgb = pk.rgb();
            let clash = clashes(rgb, other_signal(&v, pk.target));
            if clash {
                let note = if pk.target == For::Bars { t.too_close_to_warning } else { t.too_close_to_normal };
                let caution = if let Some(c) = contrast { c.text } else if v.theme.dark { Rgb(0xFC, 0xE1, 0x00) } else { Rgb(0x9D, 0x5D, 0x00) };
                let ny = ly + slider_h + u(8.0);
                c.text("\u{E7BA}", ICON_FONT, 400, u(14.0), sx, ny, u(16.0), u(18.0), Align::Center, color(caution, 1.0));
                c.text(note, TEXT_FONT, 400, SMALL * s, sx + u(22.0), ny, dw - 2.0 * pad - u(22.0), u(18.0), Align::Left, p.secondary);
            }

            // The new color, and its hex code to read or type.
            let rx = sx + sw + u(24.0);
            c.fill_round_rect(rx, sy, right_w, u(64.0), u(4.0), color(rgb, 1.0));
            c.stroke_round_rect(rx + 0.5, sy + 0.5, right_w - 1.0, u(63.0), u(4.0), p.button_edge, 1.0);
            let (hy, hh) = (sy + u(76.0), u(32.0));
            let field = if contrast.is_some() { p.page } else if pk.typing { if v.theme.dark { color(Rgb(0x1F, 0x1F, 0x1F), 1.0) } else { color(WHITE, 1.0) } } else { p.button[state(Hit::PickerHex)] };
            c.fill_round_rect(rx, hy, right_w, hh, u(4.0), field);
            c.stroke_round_rect(rx + 0.5, hy + 0.5, right_w - 1.0, hh - 1.0, u(4.0), p.button_edge, 1.0);
            if pk.typing {
                c.fill_round_rect(rx + u(1.0), hy + hh - u(2.0), right_w - u(2.0), u(2.0), u(1.0), color(accent, 1.0));
            }
            let code = format!("#{}", pk.hex);
            c.text(&code, TEXT_FONT, 400, FONT * s, rx + u(10.0), hy, right_w - u(20.0), hh, Align::Left, p.text);
            if pk.typing {
                let cx = rx + u(10.0) + c.measure(&code, TEXT_FONT, 400, FONT * s).0.ceil() + u(1.0);
                c.fill_round_rect(cx, hy + u(8.0), s.max(1.0).round(), hh - u(16.0), 0.0, p.text);
            }
            targets.push((Hit::PickerHex, rx, hy, rx + right_w, hy + hh));

            // Done (unless the color clashes) and Cancel, side by side, as in WinUI dialogs.
            let (bw, bh) = (((dw - 2.0 * pad - u(8.0)) / 2.0).floor(), u(BUTTON_H));
            let by = fy + ((footer_h - bh) / 2.0).round();
            let done_x = dx + pad;
            if clash {
                let fill = if contrast.is_some() { p.page } else if v.theme.dark { color(WHITE, 0.1581) } else { color(Rgb(0, 0, 0), 0.2169) };
                c.fill_round_rect(done_x, by, bw, bh, u(4.0), fill);
                c.text(t.done, TEXT_FONT, 400, FONT * s, done_x, by, bw, bh, Align::Center, p.disabled);
            } else {
                c.fill_round_rect(done_x, by, bw, bh, u(4.0), color(accent, [1.0, 0.9, 0.8][state(Hit::PickerDone)]));
                c.text(t.done, TEXT_FONT, 400, FONT * s, done_x, by, bw, bh, Align::Center, p.on_accent);
                targets.push((Hit::PickerDone, done_x, by, done_x + bw, by + bh));
            }
            let cancel_x = dx + dw - pad - bw;
            c.fill_round_rect(cancel_x, by, bw, bh, u(4.0), p.button[state(Hit::PickerCancel)]);
            c.stroke_round_rect(cancel_x + 0.5, by + 0.5, bw - 1.0, bh - 1.0, u(4.0), p.button_edge, 1.0);
            c.text(t.cancel, TEXT_FONT, 400, FONT * s, cancel_x, by, bw, bh, Align::Center, p.button_text[state(Hit::PickerCancel)]);
            targets.push((Hit::PickerCancel, cancel_x, by, cancel_x + bw, by + bh));
            targets.push((Hit::PickerBackdrop, 0.0, scroll, w, scroll + view));
        }

        // The keyboard's ring, as Windows 11 draws it: a 2 px line around the control, a thin one inside.
        if let Some(&(hit, l, t, r, b)) = targets.iter().find(|t| self.focus_visible && Some(t.0) == self.focus) {
            let (l, t, r, b) = if hit.is_toggle() { (l, t + u(5.0), r - u(CARD_PAD) + u(4.0), b - u(5.0)) } else { (l, t, r, b) };
            let (outer, inner) = if contrast.is_some() {
                (p.text, p.page)
            } else if v.theme.dark {
                (color(WHITE, 1.0), color(Rgb(0, 0, 0), 0.7))
            } else {
                (color(Rgb(0, 0, 0), 0.894), color(WHITE, 1.0))
            };
            // Around a color it stays outside the ring of the chosen one.
            let gap = if matches!(hit, Hit::Swatch(_) | Hit::WarningSwatch(_)) { u(5.0) } else { u(3.0) };
            let line = |out: f32, thick: f32, ink| c.stroke_round_rect(l - out, t - out, r - l + 2.0 * out, b - t + 2.0 * out, u(4.0) + out, ink, thick);
            line(gap - 1.5 * s, s, inner);
            line(gap, 2.0 * s, outer);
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

    #[test]
    fn scrolling_glides_to_where_the_wheel_points_and_stops_there() {
        let mut y: f32 = 0.0;
        let mut steps = vec![0.0];
        while y != 128.0 {
            y = glide(y, 128.0);
            steps.push(y);
            assert!(steps.len() < 30, "never gets there");
        }
        // Fast at first, slower near the end, never past it.
        let moves: Vec<f32> = steps.windows(2).map(|w| w[1] - w[0]).collect();
        assert!(moves[0] > 128.0 / 4.0);
        assert!(moves.iter().all(|m| *m > 0.0));
        assert!(moves.windows(2).all(|m| m[1] <= m[0]));
        assert!(steps.len() <= 16, "takes about 150 ms at 10 ms a step");
        // Upwards too.
        assert!(glide(128.0, 0.0) < 128.0 && glide(128.0, 0.0) > 0.0);
        assert_eq!(glide(50.0, 50.0), 50.0);
    }

    #[test]
    fn enter_and_space_press_the_control_with_the_focus() {
        assert_eq!(pressed_by_key(Some(Hit::Blur), false, false), Some(Hit::Blur));
        assert_eq!(pressed_by_key(Some(Hit::Language), false, true), Some(Hit::Language));
        assert_eq!(pressed_by_key(Some(Hit::Info(6)), false, true), Some(Hit::Info(6)));
        assert_eq!(pressed_by_key(None, false, true), None);
        assert_eq!(pressed_by_key(Some(Hit::Opacity), false, true), None);
        // In the color panel Enter is Done from anywhere but Cancel; Space only presses the buttons.
        assert_eq!(pressed_by_key(Some(Hit::PickerHex), true, true), Some(Hit::PickerDone));
        assert_eq!(pressed_by_key(Some(Hit::PickerHex), true, false), None);
        assert_eq!(pressed_by_key(Some(Hit::PickerCancel), true, true), Some(Hit::PickerCancel));
        assert_eq!(pressed_by_key(Some(Hit::PickerDone), true, false), Some(Hit::PickerDone));
    }

    #[test]
    fn the_info_box_shows_the_chosen_colors() {
        let theme = Theme { dark: true, accent: Rgb(0, 120, 212), contrast: None };
        let pink = Rgb(0xE3, 0x00, 0x8C);
        let s = Settings { color: BarColor::Custom(Rgb(0x00, 0xB7, 0xC3)), warning: Some(pink), ..Settings::default() };
        assert_eq!(info_colors(&s, theme), [Rgb(0x00, 0xB7, 0xC3), pink, GREY]);
        assert_eq!(info_colors(&Settings::default(), theme), [BLUE, RED, GREY]);
    }
}
