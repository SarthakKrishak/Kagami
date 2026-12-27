//! The window: input, menus, and deciding which phone to connect to.

use crate::adb::Device;
use crate::config::{Config, Quality};
use crate::control::*;
use crate::gfx::{Gfx, Layer};
use crate::layout::{Hit, Layout, MIN_LONG};
use crate::session::*;
use crate::ui::{paint_bar, paint_body, BarState, Card};
use crate::update::{self, Stage};
use crate::{adb, clipboard, decoder, keymap, log};
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use windows::core::{w, HSTRING, PCSTR, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const CLASS: PCWSTR = w!("KagamiWindow");
const TITLE: PCWSTR = w!("Kagami");

const TIMER_TOAST: usize = 1;
const TIMER_PINCH: usize = 2;
const TIMER_BAR: usize = 3;
const TIMER_RETRY: usize = 4;
const TIMER_UPDATE: usize = 5;
const UPDATE_EVERY: u32 = 12 * 60 * 60 * 1000;

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

enum Reply {
    /// Let Windows handle it. Also used when Windows is about to run its own message loop.
    Default,
    Done(isize),
    Menu,
}

/// Where the window stays put when its size changes.
#[derive(Clone, Copy)]
enum Keep {
    Center,
    /// The corner opposite the one being dragged.
    Opposite { right: bool, bottom: bool },
}

struct Pinch {
    x: i32,
    y: i32,
    spread: f32,
}

impl Pinch {
    /// Position of one finger; `side` is 1 or -1.
    fn finger(&self, side: f32, (w, h): (f32, f32)) -> (i32, i32) {
        let x = (self.x as f32 + side * self.spread).clamp(0.0, w - 1.0);
        let y = (self.y as f32 - side * self.spread * 0.6).clamp(0.0, h - 1.0);
        (x as i32, y as i32)
    }
}

struct App {
    hwnd: HWND,
    mail: Mailbox,
    gfx: Arc<Mutex<Gfx>>,
    cfg: Config,
    layout: Layout,
    card: Option<Card>,

    devices: Vec<Device>,
    adb_ready: bool,
    adb_problem: Option<String>,
    started_adb: Arc<AtomicBool>,
    session: Option<Session>,
    next_id: u32,
    /// Size of the live video; None until the phone's picture is on its way.
    video: Option<(u32, u32)>,
    /// Phone the user picked, which wins over the automatic choice.
    chosen: Option<String>,
    paused_by_user: bool,
    failures: u32,
    failure: Option<String>,
    pairing: Option<Pairing>,
    pairing_problem: Option<String>,
    /// Move the phone to Wi-Fi as soon as it is connected by cable.
    wifi_next: bool,
    /// The phone refuses clicks: told once per phone, and whether that card is still open.
    blocked_told: bool,
    blocked: bool,
    update: Stage,
    /// Start this program after closing: the new version.
    restart_as: Option<PathBuf>,
    help: bool,
    seeking: Option<Arc<AtomicBool>>,

    hover: Hit,
    pressed: Hit,
    bar_hold: bool,
    toast: Option<String>,
    touching: bool,
    last_touch: (i32, i32),
    last_move: Instant,
    pinch: Option<Pinch>,
    clip_seq: u32,
    high_surrogate: Option<u16>,
    screen_dark: bool,
}

pub fn run() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let _ = SetCurrentProcessExplicitAppUserModelID(w!("Kagami.App"));

        // Opening the app twice brings the first window forward.
        let name = match std::env::var("KAGAMI_DATA") {
            Ok(dir) => format!("Kagami.{}", dir.replace('\\', "/")), // tests run beside the real one
            Err(_) => "Kagami.SingleInstance".into(),
        };
        let one = CreateMutexW(None, false, &HSTRING::from(name));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(w) = FindWindowW(CLASS, None) {
                let _ = ShowWindow(w, SW_RESTORE);
                let _ = SetForegroundWindow(w);
            }
            return;
        }
        dark_menus();

        let instance = HINSTANCE(GetModuleHandleW(None).unwrap_or_default().0);
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            hIcon: LoadIconW(Some(instance), PCWSTR(1 as _)).unwrap_or_default(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        });
        let hwnd = CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP | WS_EX_APPWINDOW | WS_EX_ACCEPTFILES,
            CLASS,
            TITLE,
            WS_POPUP | WS_SYSMENU | WS_MINIMIZEBOX,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            400,
            900,
            None,
            None,
            Some(instance),
            None,
        );
        let result = hwnd.map_err(|e| e.to_string()).and_then(|h| {
            let _ = decoder::startup();
            App::new(h).map_err(|e| format!("Couldn't start the graphics system.\n\n{e}"))
        });
        match result {
            Ok(mut app) => {
                app.open();
                APP.with(|a| *a.borrow_mut() = Some(app));
            }
            Err(e) => {
                MessageBoxW(None, &HSTRING::from(e), TITLE, MB_ICONERROR);
                return;
            }
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let restart_as = APP.with(|a| a.borrow_mut().take()).and_then(|a| a.restart_as.clone());
        if let Some(exe) = restart_as {
            if let Ok(one) = one {
                let _ = CloseHandle(one); // or the new version would think the app is already open
            }
            if let Err(e) = std::process::Command::new(exe).spawn() {
                log!("starting the new version: {e}");
            }
        }
    }
}

/// Makes the native menus follow the app's dark look, where Windows supports it.
unsafe fn dark_menus() {
    const FORCE_DARK: i32 = 2;
    if let Ok(lib) = LoadLibraryW(w!("uxtheme.dll")) {
        if let Some(f) = GetProcAddress(lib, PCSTR(135 as _)) {
            let set_preferred_app_mode: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(f);
            set_preferred_app_mode(FORCE_DARK);
        }
    }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_DESTROY {
        unsafe { PostQuitMessage(0) };
        return LRESULT(0);
    }
    // The app is already borrowed when Windows calls back in the middle of one of our own calls
    // (for example while moving the window). Those messages need no handling of ours.
    let reply = APP.with(|a| match a.try_borrow_mut() {
        Ok(mut a) => a.as_mut().map_or(Reply::Default, |app| app.handle(msg, wp, lp)),
        Err(_) => Reply::Default,
    });
    match reply {
        Reply::Default => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
        Reply::Done(v) => LRESULT(v),
        Reply::Menu => {
            run_menu(hwnd);
            LRESULT(0)
        }
    }
}

/// The menu runs its own message loop, so the app must not be borrowed while it is open.
fn run_menu(hwnd: HWND) {
    let menu = APP.with(|a| a.borrow().as_ref().map(App::build_menu));
    let Some(Ok(menu)) = menu else { return };
    unsafe {
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        let _ = SetForegroundWindow(hwnd);
        let id = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, p.x, p.y, None, hwnd, None).0;
        let _ = DestroyMenu(menu);
        APP.with(|a| {
            if let Some(app) = a.borrow_mut().as_mut() {
                app.command(id as usize);
                app.refresh_hover();
            }
        });
    }
}

const M_SCREENSHOT: usize = 10;
const M_NOTIFICATIONS: usize = 11;
const M_QUICK_SETTINGS: usize = 12;
const M_ROTATE: usize = 13;
const M_SCREEN_OFF: usize = 14;
const M_AUDIO: usize = 15;
const M_WIRELESS: usize = 16;
const M_PAIR: usize = 17;
const M_TOPMOST: usize = 18;
const M_HELP: usize = 19;
const M_DISCONNECT: usize = 20;
const M_RECONNECT: usize = 21;
const M_QUIT: usize = 22;
const M_UPDATES: usize = 23;
const M_QUALITY: usize = 30;
const M_DEVICE: usize = 100;

const QUALITIES: [(Quality, &str); 3] = [
    (Quality::Sharp, "Sharp (more detail)"),
    (Quality::Balanced, "Balanced"),
    (Quality::Light, "Light (slow Wi-Fi)"),
];

impl App {
    fn new(hwnd: HWND) -> windows::core::Result<App> {
        let cfg = Config::load();
        let mail = Mailbox(hwnd.0 as isize);
        let scale = unsafe { GetDpiForWindow(hwnd) } as f32 / 96.0;
        Ok(App {
            hwnd,
            mail,
            gfx: Arc::new(Mutex::new(Gfx::new(hwnd)?)),
            layout: Layout::new(800, cfg.aspect, scale),
            cfg,
            card: None,
            devices: Vec::new(),
            adb_ready: false,
            adb_problem: None,
            started_adb: Arc::default(),
            session: None,
            next_id: 1,
            video: None,
            chosen: None,
            paused_by_user: false,
            failures: 0,
            failure: None,
            pairing: None,
            pairing_problem: None,
            wifi_next: false,
            blocked_told: false,
            blocked: false,
            update: Stage::None,
            restart_as: None,
            help: false,
            seeking: None,
            hover: Hit::Nothing,
            pressed: Hit::Nothing,
            bar_hold: false,
            toast: None,
            touching: false,
            last_touch: (0, 0),
            last_move: Instant::now(),
            pinch: None,
            clip_seq: 0,
            high_surrogate: None,
            screen_dark: false,
        })
    }

    fn open(&mut self) {
        log!("Kagami {} starting", env!("CARGO_PKG_VERSION"));
        unsafe {
            if let Some((x, y)) = self.cfg.pos {
                let _ = SetWindowPos(self.hwnd, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
            } else {
                let work = self.work_area();
                let (x, y) = ((work.left + work.right) / 2, (work.top + work.bottom) / 2);
                let _ = SetWindowPos(self.hwnd, None, x - 200, y - 450, 400, 900, SWP_NOZORDER | SWP_NOACTIVATE);
            }
            self.card = self.make_card();
            self.relayout(Keep::Center);
            self.apply_topmost();
            let _ = ShowWindow(self.hwnd, SW_SHOW);
        }
        log!("window open");
        adb::set_search_network(self.cfg.paired);
        watch_devices(self.mail, self.started_adb.clone());
        update::clean_up();
        self.look_for_update(false);
    }

    fn look_for_update(&self, answer: bool) {
        if self.cfg.updates {
            update::check(self.mail, answer);
            unsafe { SetTimer(Some(self.hwnd), TIMER_UPDATE, UPDATE_EVERY, None) };
        }
    }

    // ---- Window geometry and painting ----

    fn work_area(&self) -> RECT {
        unsafe {
            let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST), &mut info);
            info.rcWork
        }
    }

    fn window_rect(&self) -> RECT {
        let mut r = RECT::default();
        unsafe {
            let _ = GetWindowRect(self.hwnd, &mut r);
        }
        r
    }

    fn relayout(&mut self, keep: Keep) {
        let scale = unsafe { GetDpiForWindow(self.hwnd) } as f32 / 96.0;
        let video = self.video.unwrap_or(self.cfg.aspect);
        let work = self.work_area();
        let max = Layout::fit((work.right - work.left, work.bottom - work.top), video, scale);
        let wanted = match self.cfg.size {
            0 => (max as f32 * 0.9).min(900.0 * scale) as i32,
            s => (s as f32 * scale) as i32,
        };
        let long = wanted.max((MIN_LONG * scale) as i32).min(max);
        self.layout = Layout::new(long, video, scale);

        let old = self.window_rect();
        let (w, h) = self.layout.win;
        let (x, y) = match keep {
            Keep::Center => {
                let x = (old.left + old.right - w) / 2;
                let y = (old.top + old.bottom - h) / 2;
                (x.clamp(work.left, (work.right - w).max(work.left)), y.clamp(work.top, (work.bottom - h).max(work.top)))
            }
            Keep::Opposite { right, bottom } => {
                (if right { old.left } else { old.right - w }, if bottom { old.top } else { old.bottom - h })
            }
        };
        unsafe {
            let _ = SetWindowPos(self.hwnd, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
        }
        self.paint_body();
        self.paint_bar();
        let l = &self.layout;
        let mut g = self.gfx.lock().unwrap();
        let placed =
            g.place_video((l.screen.x, l.screen.y), (l.screen.w as u32, l.screen.h as u32), l.radius, l.video);
        if let Err(e) = placed {
            log!("placing video: {e}");
        }
        g.commit();
    }

    fn paint_body(&mut self) {
        let l = &self.layout;
        let mut g = self.gfx.lock().unwrap();
        let size = ((l.win.0 - l.body.x) as u32, l.body.h as u32);
        let r = g.paint(Layer::Body, (l.body.x, l.body.y), size, l.scale, |dc, dw| {
            paint_body(dc, dw, l, self.hover, self.pressed, self.card.as_ref())
        });
        if let Err(e) = r {
            log!("painting: {e}");
        }
        g.commit();
    }

    fn paint_bar(&mut self) {
        let title = match (&self.session, self.video) {
            (Some(s), Some(_)) => s.device.name(),
            _ => "Kagami".into(),
        };
        let state = BarState {
            title: &title,
            toast: self.toast.as_deref(),
            hover: self.hover_on_bar().unwrap_or(Hit::Nothing),
            pinned: self.cfg.topmost,
            connected: self.video.is_some(),
        };
        let l = &self.layout;
        let mut g = self.gfx.lock().unwrap();
        let r = g.paint(Layer::Bar, (l.bar.x, l.bar.y), (l.bar.w as u32, l.bar.h as u32), l.scale, |dc, dw| {
            paint_bar(dc, dw, l, &state)
        });
        if let Err(e) = r {
            log!("painting: {e}");
        }
        g.commit();
    }

    fn hover_on_bar(&self) -> Option<Hit> {
        use Hit::*;
        matches!(self.hover, Bar | Close | Minimize | Pin | Back | Home | Recents | Menu).then_some(self.hover)
    }

    fn update_bar(&mut self) {
        let show = self.hover_on_bar().is_some() || self.card.is_some() || self.toast.is_some() || self.bar_hold;
        self.gfx.lock().unwrap().fade_bar(if show { 1.0 } else { 0.0 });
    }

    fn set_hover(&mut self, hit: Hit) {
        if hit == self.hover {
            return;
        }
        let old = std::mem::replace(&mut self.hover, hit);
        let on_body = |h| matches!(h, Hit::Power | Hit::VolumeUp | Hit::VolumeDown | Hit::Primary | Hit::Secondary);
        if on_body(old) || on_body(hit) {
            self.paint_body();
        }
        self.paint_bar();
        self.update_bar();
    }

    fn refresh_hover(&mut self) {
        let mut p = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut p);
            let over = WindowFromPoint(p) == self.hwnd;
            let r = self.window_rect();
            let hit = self.layout.hit(p.x - r.left, p.y - r.top, self.card.is_some());
            self.set_hover(if over { hit } else { Hit::Nothing });
        }
    }

    fn show_toast(&mut self, text: String) {
        self.toast = Some(text);
        unsafe { SetTimer(Some(self.hwnd), TIMER_TOAST, 2800, None) };
        self.paint_bar();
        self.update_bar();
    }

    fn apply_topmost(&self) {
        let z = if self.cfg.topmost { HWND_TOPMOST } else { HWND_NOTOPMOST };
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(z), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }

    fn resize_by(&mut self, factor: f32) {
        let long = self.layout.screen.w.max(self.layout.screen.h) as f32 / self.layout.scale;
        self.cfg.size = if factor == 0.0 { 0 } else { (long * factor).max(MIN_LONG) as u32 };
        self.relayout(Keep::Center);
        self.cfg.size = if factor == 0.0 { 0 } else { self.current_size() };
        self.cfg.save();
    }

    fn current_size(&self) -> u32 {
        (self.layout.screen.w.max(self.layout.screen.h) as f32 / self.layout.scale).round() as u32
    }

    fn drag_corner(&mut self, right: bool, bottom: bool) {
        let mut p = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut p);
        }
        let (r, l) = (self.window_rect(), self.layout);
        let w = if right { p.x - r.left } else { r.right - p.x } - (l.win.0 - l.screen.w);
        let h = if bottom { p.y - r.top } else { r.bottom - p.y } - (l.win.1 - l.screen.h);
        let (vw, vh) = (l.video.0 as f32, l.video.1 as f32);
        let long = (w as f32 / vw).max(h as f32 / vh) * vw.max(vh);
        let size = (long / l.scale).max(MIN_LONG) as u32;
        if size != self.cfg.size {
            self.cfg.size = size;
            self.relayout(Keep::Opposite { right, bottom });
        }
    }

    // ---- What to show and which phone to use ----

    fn make_card(&self) -> Option<Card> {
        let text = |t: &str| Some(t.to_string());
        match &self.update {
            Stage::None => {}
            Stage::Offered(r) => {
                return Some(Card {
                    title: format!("Kagami {} is ready", update::short(&r.version)),
                    body: format!(
                        "You have version {}.\n\nKagami downloads the new one, checks it and restarts. Your settings stay as they are.",
                        update::current()
                    ),
                    primary: text("Update now"),
                    secondary: text("Later"),
                    ..Default::default()
                })
            }
            Stage::Installing(percent) => {
                return Some(Card { title: "Updating Kagami…".into(), body: format!("{percent}% downloaded"), ..Default::default() })
            }
            Stage::Failed(e) => {
                return Some(Card {
                    title: "Couldn't update".into(),
                    body: format!("{e}\n\nThis version keeps working. You can also get the new one from the website."),
                    primary: text("Open the website"),
                    secondary: text("Later"),
                    ..Default::default()
                })
            }
        }
        if self.help {
            return Some(Card {
                title: "Shortcuts".into(),
                body: "Ctrl + 1   Home\nCtrl + 2   Recent apps\nCtrl + 3   Notifications\nEsc or right-click   Back\nMiddle-click   Home\n\
                       Ctrl + wheel   Zoom in or out\nCtrl + C / X / V   Copy, cut, paste\nCtrl + ↑ / ↓   Volume\n\
                       Ctrl + plus / minus   Window size\nCtrl + 0   Default size\nCtrl + Shift + S   Screenshot\n\n\
                       Drop files on the phone to copy them to Downloads. Dropping an .apk installs it."
                    .into(),
                primary: text("Done"),
                ..Default::default()
            });
        }
        if let Some(p) = &self.pairing {
            return Some(Card {
                title: "Connect over Wi-Fi".into(),
                body: "On the phone, open Developer options › Wireless debugging › Pair device with QR code, then scan this. \
                       It needs Android 11 or later.\n\nIf Windows asks about adb, choose Allow: that lets it find your phone."
                    .into(),
                qr: Some(p.qr.clone()),
                secondary: text("Cancel"),
                ..Default::default()
            });
        }
        if self.blocked {
            return Some(Card {
                title: "Clicks are blocked".into(),
                body: "This phone shows its screen but blocks clicks from a PC.\n\nIn Developer options, also turn on \
                       “USB debugging (Security settings)”, then restart the phone."
                    .into(),
                primary: text("OK"),
                ..Default::default()
            });
        }
        if self.video.is_some() {
            return None;
        }
        if let Some(s) = &self.session {
            return Some(Card {
                title: "Connecting…".into(),
                body: format!("Starting {}.", s.device.name()),
                ..Default::default()
            });
        }
        if let Some(e) = &self.adb_problem {
            return Some(Card { title: "Something is missing".into(), body: e.clone(), ..Default::default() });
        }
        if !self.adb_ready {
            return Some(Card { title: "Starting…".into(), ..Default::default() });
        }
        if let Some(e) = &self.pairing_problem {
            return Some(Card {
                title: "Pairing didn't work".into(),
                body: format!("{e}\n\nMake sure the phone and this PC are on the same Wi-Fi network."),
                primary: text("Try again"),
                secondary: text("Cancel"),
                ..Default::default()
            });
        }
        if let Some(e) = &self.failure {
            return Some(Card {
                title: "Couldn't connect".into(),
                body: e.clone(),
                primary: text("Try again"),
                ..Default::default()
            });
        }
        if self.paused_by_user {
            return Some(Card {
                title: "Disconnected".into(),
                body: "Your phone is still available.".into(),
                primary: text("Connect"),
                ..Default::default()
            });
        }
        if let Some(d) = self.devices.iter().find(|d| d.state == "unauthorized" || d.state == "authorizing") {
            return Some(Card {
                title: "Check your phone".into(),
                body: format!(
                    "Unlock {} and tap Allow on the “Allow USB debugging?” message. Tick “Always allow” so it only asks once.",
                    d.name()
                ),
                ..Default::default()
            });
        }
        if self.devices.iter().any(Device::ready) {
            return Some(Card { title: "Connecting…".into(), ..Default::default() });
        }
        Some(Card {
            title: if self.wifi_next { "Connect over Wi-Fi" } else { "Connect your phone" }.into(),
            body: if self.wifi_next {
                "Use a cable just this once. Kagami then moves your phone to Wi-Fi and tells you when to unplug."
            } else {
                "You only need to set this up once."
            }
            .into(),
            steps: vec![
                "In the phone's Settings, search for “Build number” and tap it seven times. Some phones call it “OS version”.".into(),
                "Search Settings for “USB debugging” and turn it on.".into(),
                "Plug the phone into this PC and tap Allow on the phone.".into(),
            ],
            primary: if self.wifi_next { text("I have no cable") } else { None },
            secondary: text(if self.wifi_next { "Back" } else { "Use Wi-Fi instead" }),
            ..Default::default()
        })
    }

    fn refresh_card(&mut self) {
        let card = self.make_card();
        if card != self.card {
            self.card = card;
            self.paint_body();
            self.paint_bar();
        }
        self.gfx.lock().unwrap().show_video(self.card.is_none());
        self.update_bar();
    }

    fn choose(&self) -> Option<Device> {
        let ready = || self.devices.iter().filter(|d| d.ready());
        let by_serial = |s: &str| ready().find(|d| d.serial == s);
        self.chosen
            .as_deref()
            .and_then(by_serial)
            .or_else(|| by_serial(&self.cfg.last_serial).filter(|d| !d.wireless()))
            .or_else(|| ready().find(|d| !d.wireless()))
            .or_else(|| ready().next())
            .cloned()
    }

    /// Connects if there is something to connect to and no reason not to.
    fn decide(&mut self) {
        if self.session.is_none() && !self.paused_by_user && self.failure.is_none() && self.failures == 0 {
            if let Some(d) = self.choose() {
                self.connect(d);
            }
        }
        // A phone that just moved to Wi-Fi is listed there a moment later; only then leave the cable.
        let picked = self.devices.iter().find(|d| d.ready() && Some(&d.serial) == self.chosen.as_ref()).cloned();
        if let (Some(d), Some(s)) = (picked, &self.session) {
            if s.device.serial != d.serial {
                self.connect(d);
            }
        }
        let want_wifi = self.session.is_none() && self.adb_ready && !self.cfg.wifi.is_empty() && !self.paused_by_user;
        match (&self.seeking, want_wifi) {
            (None, true) => {
                let stop = Arc::new(AtomicBool::new(false));
                seek_wifi(self.cfg.wifi.clone(), stop.clone());
                self.seeking = Some(stop);
            }
            (Some(s), false) => {
                s.store(true, Ordering::Relaxed);
                self.seeking = None;
            }
            _ => {}
        }
        self.refresh_card();
    }

    fn connect(&mut self, d: Device) {
        self.disconnect();
        let mut mode = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
        let fps = unsafe {
            let ok = EnumDisplaySettingsW(None, ENUM_CURRENT_SETTINGS, &mut mode).as_bool();
            if ok { mode.dmDisplayFrequency.clamp(30, 120) } else { 60 }
        };
        let opts = Options {
            quality: self.cfg.quality,
            audio: self.cfg.audio,
            screen_off: self.cfg.screen_off,
            fps,
        };
        log!("connecting to {} at up to {fps} fps", if d.wireless() { "a phone on Wi-Fi" } else { "a phone on USB" });
        self.screen_dark = self.cfg.screen_off;
        self.session = Some(Session::start(self.next_id, d, opts, self.gfx.clone(), self.mail));
        self.next_id += 1;
    }

    fn disconnect(&mut self) {
        self.session = None;
        self.blocked = false;
        self.video = None;
        self.touching = false;
        self.pinch = None;
        self.gfx.lock().unwrap().clear_video();
    }

    /// Restarts the stream so that changed options take effect.
    fn restart(&mut self) {
        if let Some(d) = self.session.as_ref().map(|s| s.device.clone()) {
            self.connect(d);
            self.refresh_card();
        }
    }

    fn event(&mut self, e: Event) {
        match e {
            Event::Devices(d) => {
                self.adb_ready = true;
                self.adb_problem = None;
                let had: Vec<String> = self.devices.iter().filter(|d| d.ready()).map(|d| d.serial.clone()).collect();
                self.devices = d;
                // A newly attached phone is a fresh start after an earlier failure.
                if self.devices.iter().any(|d| d.ready() && !had.contains(&d.serial)) {
                    self.failures = 0;
                    self.failure = None;
                    self.paused_by_user = false;
                    self.blocked_told = false;
                }
                let gone = |s: &Session| !self.devices.iter().any(|d| d.ready() && d.serial == s.device.serial);
                if self.session.as_ref().is_some_and(gone) {
                    self.disconnect();
                }
                self.decide();
            }
            Event::AdbProblem(p) => {
                self.adb_problem = Some(p);
                self.refresh_card();
            }
            Event::VideoSize { session, size } => {
                if self.session.as_ref().is_none_or(|s| s.id != session) {
                    return;
                }
                let first = self.video.is_none();
                self.video = Some(size);
                self.cancel_touch();
                self.pinch = None;
                self.refresh_card();
                self.relayout(Keep::Center);
                if first {
                    self.failures = 0;
                    self.cfg.aspect = (size.0.min(size.1), size.0.max(size.1));
                    self.cfg.last_serial = self.session.as_ref().map_or(String::new(), |s| s.device.serial.clone());
                    self.cfg.save();
                    self.bar_hold = true;
                    unsafe { SetTimer(Some(self.hwnd), TIMER_BAR, 3000, None) };
                    self.update_bar();
                    self.sync_clipboard();
                    let on_usb = self.session.as_ref().is_some_and(|s| !s.device.wireless());
                    if std::mem::take(&mut self.wifi_next) && on_usb {
                        self.command(M_WIRELESS);
                    }
                }
            }
            Event::Ended { session, reason } => {
                if self.session.as_ref().is_none_or(|s| s.id != session) {
                    return;
                }
                self.disconnect();
                self.failures += 1;
                if self.failures > 3 {
                    self.failure = Some(reason.unwrap_or_else(|| "The phone closed the connection.".into()));
                } else {
                    unsafe { SetTimer(Some(self.hwnd), TIMER_RETRY, 600 * self.failures, None) };
                }
                self.decide();
            }
            Event::Clipboard(text) => {
                if clipboard::set(self.hwnd, &text) {
                    self.clip_seq = clipboard::sequence();
                }
            }
            Event::Toast(t) => self.show_toast(t),
            Event::Paired(r) => {
                self.pairing = None;
                if r.is_ok() {
                    self.cfg.paired = true;
                    self.cfg.save();
                }
                self.pairing_problem = r.err();
                self.paused_by_user = false;
                self.decide();
            }
            Event::UpdateFound(r) => {
                if matches!(self.update, Stage::None) {
                    self.cancel_touch();
                    self.update = Stage::Offered(r);
                    self.refresh_card();
                }
            }
            Event::UpdateProgress(p) => {
                if matches!(self.update, Stage::Installing(_)) {
                    self.update = Stage::Installing(p);
                    self.refresh_card();
                }
            }
            Event::Updated(Ok(exe)) => {
                self.restart_as = Some(exe);
                self.post(WM_CLOSE, 0);
            }
            Event::Updated(Err(e)) => {
                self.update = Stage::Failed(e);
                self.refresh_card();
            }
            Event::InputBlocked => {
                self.blocked = !std::mem::replace(&mut self.blocked_told, true);
                self.refresh_card();
            }
            Event::Wireless(addr) => {
                self.show_toast("Now on Wi-Fi. You can unplug the cable.".into());
                self.cfg.wifi = addr.clone();
                self.cfg.save();
                self.chosen = Some(addr);
                self.failures = 0;
                self.failure = None;
                self.decide();
            }
        }
    }

    // ---- Phone input ----

    fn send(&self, m: Msg) {
        if let (Some(s), Some(_)) = (&self.session, self.video) {
            s.send(m);
        }
    }

    fn key(&self, action: u8, keycode: u32, repeat: u32, meta: u32) {
        self.send(Msg::Key { action, keycode, repeat, meta });
    }

    fn tap_key(&self, keycode: u32, meta: u32) {
        self.key(ACTION_DOWN, keycode, 0, meta);
        self.key(ACTION_UP, keycode, 0, meta);
    }

    fn back(&self) {
        self.send(Msg::BackOrScreenOn { action: ACTION_DOWN });
        self.send(Msg::BackOrScreenOn { action: ACTION_UP });
    }

    fn position(&self, (x, y): (i32, i32)) -> Position {
        let (width, height) = self.layout.video;
        Position { x, y, width: width as u16, height: height as u16 }
    }

    fn touch(&self, action: u8, pointer: u64, at: (i32, i32)) {
        let up = action == ACTION_UP;
        self.send(Msg::Touch {
            action,
            pointer,
            pos: self.position(at),
            pressure: if up { 0.0 } else { 1.0 },
            action_button: if action == ACTION_MOVE { 0 } else { BUTTON_PRIMARY },
            buttons: if up { 0 } else { BUTTON_PRIMARY },
        });
    }

    fn cancel_touch(&mut self) {
        if std::mem::take(&mut self.touching) {
            self.touch(ACTION_UP, POINTER_FINGER, self.last_touch);
        }
    }

    /// Ctrl+wheel, which is also what a touchpad pinch produces, becomes two fingers.
    fn zoom(&mut self, at: (i32, i32), notches: f32) {
        let (w, h) = (self.layout.video.0 as f32, self.layout.video.1 as f32);
        let (least, most) = (w.min(h) * 0.06, w.min(h) * 0.45);
        let place = |p: &Pinch, side: f32| p.finger(side, (w, h));
        if self.pinch.is_none() {
            let p = Pinch { x: at.0, y: at.1, spread: if notches > 0.0 { least * 1.5 } else { most * 0.8 } };
            self.touch(ACTION_DOWN, POINTER_FINGER, place(&p, 1.0));
            self.touch(ACTION_DOWN, POINTER_VIRTUAL_FINGER, place(&p, -1.0));
            self.pinch = Some(p);
        }
        let mut p = self.pinch.take().unwrap();
        p.spread = (p.spread * 1.18f32.powf(notches)).clamp(least, most);
        self.touch(ACTION_MOVE, POINTER_FINGER, place(&p, 1.0));
        self.touch(ACTION_MOVE, POINTER_VIRTUAL_FINGER, place(&p, -1.0));
        self.pinch = Some(p);
        unsafe { SetTimer(Some(self.hwnd), TIMER_PINCH, 160, None) };
    }

    fn end_zoom(&mut self) {
        if let Some(p) = self.pinch.take() {
            let size = (self.layout.video.0 as f32, self.layout.video.1 as f32);
            self.touch(ACTION_UP, POINTER_VIRTUAL_FINGER, p.finger(-1.0, size));
            self.touch(ACTION_UP, POINTER_FINGER, p.finger(1.0, size));
        }
    }

    /// Makes text copied on the PC available on the phone.
    fn sync_clipboard(&mut self) {
        let seq = clipboard::sequence();
        if self.video.is_none() || seq == self.clip_seq {
            return;
        }
        self.clip_seq = seq;
        if !clipboard::is_private() {
            if let Some(text) = clipboard::get(self.hwnd) {
                self.send(Msg::SetClipboard { sequence: 0, paste: false, text });
            }
        }
    }

    fn paste(&mut self) {
        self.clip_seq = clipboard::sequence();
        if let Some(text) = clipboard::get(self.hwnd) {
            self.send(Msg::SetClipboard { sequence: 0, paste: true, text });
        }
    }

    /// Returns true if the key was used.
    fn key_down(&mut self, vk: u16, repeat: u32) -> bool {
        let held = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0 as i32) } < 0;
        let (ctrl, shift, alt) = (held(VK_CONTROL), held(VK_SHIFT), held(VK_MENU));
        if self.help && vk == VK_ESCAPE.0 {
            self.help = false;
            self.refresh_card();
            return true;
        }
        if ctrl && !alt {
            match vk {
                0x31 => self.tap_key(keymap::HOME, 0),
                0x32 => self.tap_key(keymap::APP_SWITCH, 0),
                0x33 => self.send(Msg::ExpandNotifications),
                0x30 | 0x60 => self.resize_by(0.0),
                0xBB | 0x6B => self.resize_by(1.08),
                0xBD | 0x6D => self.resize_by(1.0 / 1.08),
                0x26 => self.tap_key(keymap::VOLUME_UP, 0),
                0x28 => self.tap_key(keymap::VOLUME_DOWN, 0),
                0x43 => self.send(Msg::GetClipboard { copy_key: COPY_KEY_COPY }),
                0x58 => self.send(Msg::GetClipboard { copy_key: COPY_KEY_CUT }),
                0x56 => self.paste(),
                0x53 if shift => self.command(M_SCREENSHOT),
                _ => {
                    let Some(code) = keymap::shortcut(vk) else { return false };
                    self.tap_key(code, keymap::META_CTRL | if shift { keymap::META_SHIFT } else { 0 });
                }
            }
            return true;
        }
        if vk == VK_ESCAPE.0 {
            self.back();
            return true;
        }
        if let (Some(code), false) = (keymap::special(vk), alt) {
            self.key(ACTION_DOWN, code, repeat, if shift { keymap::META_SHIFT } else { 0 });
            return true;
        }
        false
    }

    fn char_typed(&mut self, unit: u16) {
        let units = match (self.high_surrogate.take(), unit) {
            (_, 0xD800..=0xDBFF) => {
                self.high_surrogate = Some(unit);
                return;
            }
            (Some(high), 0xDC00..=0xDFFF) => vec![high, unit],
            _ => vec![unit],
        };
        let Some(c) = char::decode_utf16(units).next().and_then(Result::ok) else { return };
        if c.is_control() {
            return;
        }
        if (c as u32) < 0x250 {
            self.send(Msg::Text(c.into()));
        } else {
            // Android can't "type" other scripts or emoji as key presses, but it can paste them.
            self.send(Msg::SetClipboard { sequence: 0, paste: true, text: c.into() });
        }
    }

    // ---- Menu ----

    fn build_menu(&self) -> windows::core::Result<HMENU> {
        unsafe {
            let live = self.video.is_some();
            let menu = CreatePopupMenu()?;
            let add = |m: HMENU, id: usize, text: &str, on: bool, checked: bool| {
                let flags = MF_STRING | if on { MF_ENABLED } else { MF_GRAYED } | if checked { MF_CHECKED } else { MF_UNCHECKED };
                AppendMenuW(m, flags, id, &HSTRING::from(text))
            };
            let line = || AppendMenuW(menu, MF_SEPARATOR, 0, None);
            add(menu, M_SCREENSHOT, "Take screenshot\tCtrl+Shift+S", live, false)?;
            add(menu, M_NOTIFICATIONS, "Notifications\tCtrl+3", live, false)?;
            add(menu, M_QUICK_SETTINGS, "Quick settings", live, false)?;
            add(menu, M_ROTATE, "Rotate", live, false)?;
            line()?;
            add(menu, M_SCREEN_OFF, "Keep the phone's own screen dark", true, self.cfg.screen_off)?;
            add(menu, M_AUDIO, "Play phone audio on this PC", true, self.cfg.audio)?;
            add(menu, M_TOPMOST, "Keep on top", true, self.cfg.topmost)?;
            let quality = CreatePopupMenu()?;
            for (i, (q, name)) in QUALITIES.iter().enumerate() {
                add(quality, M_QUALITY + i, name, true, self.cfg.quality == *q)?;
            }
            AppendMenuW(menu, MF_POPUP, quality.0 as usize, w!("Picture quality"))?;
            line()?;
            let ready: Vec<_> = self.devices.iter().enumerate().filter(|(_, d)| d.ready()).collect();
            if ready.len() > 1 {
                let phones = CreatePopupMenu()?;
                for (i, d) in ready {
                    let current = self.session.as_ref().is_some_and(|s| s.device.serial == d.serial);
                    let how = if d.wireless() { "Wi-Fi" } else { "USB" };
                    add(phones, M_DEVICE + i, &format!("{} ({how})", d.name()), true, current)?;
                }
                AppendMenuW(menu, MF_POPUP, phones.0 as usize, w!("Phone"))?;
            }
            let on_usb = live && self.session.as_ref().is_some_and(|s| !s.device.wireless());
            add(menu, M_WIRELESS, "Switch to Wi-Fi", on_usb, false)?;
            add(menu, M_PAIR, "Pair a phone over Wi-Fi…", self.adb_ready, false)?;
            if self.session.is_some() {
                add(menu, M_DISCONNECT, "Disconnect", true, false)?;
            } else {
                add(menu, M_RECONNECT, "Connect", self.devices.iter().any(Device::ready), false)?;
            }
            line()?;
            add(menu, M_UPDATES, &format!("Tell me about new versions\tYou have {}", update::current()), true, self.cfg.updates)?;
            add(menu, M_HELP, "Shortcuts", true, false)?;
            add(menu, M_QUIT, "Quit", true, false)?;
            Ok(menu)
        }
    }

    fn command(&mut self, id: usize) {
        match id {
            M_SCREENSHOT => {
                if let (Some(s), Some(_)) = (&self.session, self.video) {
                    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
                    let name = format!(
                        "Phone {:04}-{:02}-{:02} {:02}{:02}{:02}.png",
                        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
                    );
                    screenshot(s.device.serial.clone(), pictures().join("Kagami"), name, self.mail);
                }
            }
            M_NOTIFICATIONS => self.send(Msg::ExpandNotifications),
            M_QUICK_SETTINGS => self.send(Msg::ExpandSettings),
            M_ROTATE => self.send(Msg::Rotate),
            M_SCREEN_OFF => {
                self.cfg.screen_off = !self.cfg.screen_off;
                self.screen_dark = self.cfg.screen_off;
                self.send(Msg::SetDisplayPower(!self.screen_dark));
            }
            M_AUDIO => {
                self.cfg.audio = !self.cfg.audio;
                self.restart();
            }
            M_TOPMOST => {
                self.cfg.topmost = !self.cfg.topmost;
                self.apply_topmost();
                self.paint_bar();
            }
            M_WIRELESS => {
                if let Some(s) = &self.session {
                    go_wireless(s.device.serial.clone(), self.mail);
                    self.show_toast("Switching to Wi-Fi…".into());
                }
            }
            M_PAIR => {
                self.pairing_problem = None;
                self.pairing = Some(Pairing::start(self.mail, self.started_adb.clone()));
                self.refresh_card();
            }
            M_DISCONNECT => {
                self.paused_by_user = true;
                self.disconnect();
                self.decide();
            }
            M_RECONNECT => self.reconnect(),
            M_UPDATES => {
                self.cfg.updates = !self.cfg.updates;
                self.look_for_update(true);
            }
            M_HELP => {
                self.help = true;
                self.refresh_card();
            }
            M_QUIT => self.post(WM_CLOSE, 0),
            _ if id >= M_DEVICE => {
                if let Some(d) = self.devices.get(id - M_DEVICE).cloned() {
                    self.chosen = Some(d.serial.clone());
                    self.failures = 0;
                    self.failure = None;
                    self.connect(d);
                    self.refresh_card();
                }
            }
            _ if (M_QUALITY..M_QUALITY + QUALITIES.len()).contains(&id) => {
                self.cfg.quality = QUALITIES[id - M_QUALITY].0;
                self.restart();
            }
            _ => return,
        }
        self.cfg.save();
    }

    fn reconnect(&mut self) {
        self.paused_by_user = false;
        self.failure = None;
        self.failures = 0;
        self.decide();
    }

    fn post(&self, msg: u32, wp: usize) {
        unsafe {
            let _ = PostMessageW(Some(self.hwnd), msg, WPARAM(wp), LPARAM(0));
        }
    }

    // ---- Buttons ----

    fn press(&mut self, hit: Hit) {
        self.pressed = hit;
        match hit {
            Hit::Power => self.key(ACTION_DOWN, keymap::POWER, 0, 0),
            Hit::VolumeUp => self.key(ACTION_DOWN, keymap::VOLUME_UP, 0, 0),
            Hit::VolumeDown => self.key(ACTION_DOWN, keymap::VOLUME_DOWN, 0, 0),
            _ => {}
        }
        self.paint_body();
    }

    fn release(&mut self, over: Hit) -> Reply {
        let hit = std::mem::replace(&mut self.pressed, Hit::Nothing);
        self.paint_body();
        match hit {
            Hit::Power => self.key(ACTION_UP, keymap::POWER, 0, 0),
            Hit::VolumeUp => self.key(ACTION_UP, keymap::VOLUME_UP, 0, 0),
            Hit::VolumeDown => self.key(ACTION_UP, keymap::VOLUME_DOWN, 0, 0),
            Hit::Corner { .. } => self.cfg.save(),
            _ if hit != over => {}
            Hit::Close => self.post(WM_CLOSE, 0),
            Hit::Minimize => self.post(WM_SYSCOMMAND, SC_MINIMIZE as usize),
            Hit::Pin => self.command(M_TOPMOST),
            Hit::Back => self.back(),
            Hit::Home => self.tap_key(keymap::HOME, 0),
            Hit::Recents => self.tap_key(keymap::APP_SWITCH, 0),
            Hit::Menu => return Reply::Menu,
            Hit::Primary | Hit::Secondary => self.card_button(hit),
            _ => {}
        }
        Reply::Done(0)
    }

    fn card_button(&mut self, hit: Hit) {
        let Some(card) = &self.card else { return };
        let offered = if hit == Hit::Primary { &card.primary } else { &card.secondary };
        if offered.is_none() {
            return;
        }
        let setting_up = !card.steps.is_empty();
        if !matches!(self.update, Stage::None) {
            match std::mem::take(&mut self.update) {
                Stage::Offered(r) if hit == Hit::Primary => {
                    self.update = Stage::Installing(0);
                    update::install(r, self.mail);
                }
                Stage::Failed(_) if hit == Hit::Primary => unsafe {
                    ShellExecuteW(None, w!("open"), &HSTRING::from(update::site()), None, None, SW_SHOWNORMAL);
                },
                _ => {}
            }
        } else if self.help {
            self.help = false;
        } else if self.pairing.take().is_some() || (self.pairing_problem.is_some() && hit == Hit::Secondary) {
            self.pairing_problem = None;
        } else if self.pairing_problem.is_some() || (setting_up && hit == Hit::Primary) {
            return self.command(M_PAIR);
        } else if self.blocked {
            self.blocked = false;
        } else if setting_up {
            self.wifi_next = !self.wifi_next;
        } else {
            return self.reconnect();
        }
        self.decide();
    }

    // ---- Messages ----

    fn handle(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) -> Reply {
        let (px, py) = (lp.0 as i16 as i32, (lp.0 >> 16) as i16 as i32);
        let hit_at = |a: &App, x, y| a.layout.hit(x, y, a.card.is_some());
        match msg {
            WM_EVENT => {
                let e = unsafe { Box::from_raw(lp.0 as *mut Event) };
                self.event(*e);
                Reply::Done(0)
            }
            WM_PAINT => {
                unsafe {
                    let _ = ValidateRect(Some(self.hwnd), None);
                }
                Reply::Done(0)
            }
            WM_ERASEBKGND => Reply::Done(1),
            WM_NCCALCSIZE => Reply::Done(0),
            WM_NCHITTEST => {
                let r = self.window_rect();
                Reply::Done(match hit_at(self, px - r.left, py - r.top) {
                    Hit::Bezel | Hit::Bar => HTCAPTION as isize,
                    _ => HTCLIENT as isize,
                })
            }
            WM_SETCURSOR if (lp.0 & 0xffff) as u32 == HTCLIENT => {
                let id = match self.hover {
                    Hit::Corner { right, bottom } if right == bottom => IDC_SIZENWSE,
                    Hit::Corner { .. } => IDC_SIZENESW,
                    Hit::Primary | Hit::Secondary if self.hover_has_button() => IDC_HAND,
                    _ => IDC_ARROW,
                };
                unsafe {
                    SetCursor(LoadCursorW(None, id).ok());
                }
                Reply::Done(1)
            }

            WM_MOUSEMOVE => {
                self.track_leave(TME_LEAVE);
                if self.touching {
                    // The phone samples touches far less often than a gaming mouse reports.
                    if self.last_move.elapsed().as_micros() >= 3500 {
                        self.last_move = Instant::now();
                        self.last_touch = self.layout.to_video(px, py);
                        self.touch(ACTION_MOVE, POINTER_FINGER, self.last_touch);
                    }
                } else if let Hit::Corner { right, bottom } = self.pressed {
                    self.drag_corner(right, bottom);
                } else {
                    self.set_hover(hit_at(self, px, py));
                }
                Reply::Done(0)
            }
            WM_NCMOUSEMOVE => {
                self.track_leave(TME_LEAVE | TME_NONCLIENT);
                let r = self.window_rect();
                self.set_hover(hit_at(self, px - r.left, py - r.top));
                Reply::Default
            }
            WM_MOUSELEAVE | WM_NCMOUSELEAVE => {
                self.refresh_hover();
                Reply::Done(0)
            }
            WM_LBUTTONDOWN => {
                unsafe { SetCapture(self.hwnd) };
                self.end_zoom();
                let hit = hit_at(self, px, py);
                if hit == Hit::Screen {
                    if self.video.is_some() && self.card.is_none() {
                        self.touching = true;
                        self.last_touch = self.layout.to_video(px, py);
                        self.touch(ACTION_DOWN, POINTER_FINGER, self.last_touch);
                    }
                } else {
                    self.press(hit);
                }
                Reply::Done(0)
            }
            WM_LBUTTONUP => {
                let reply = if self.touching {
                    self.last_touch = self.layout.to_video(px, py);
                    self.cancel_touch();
                    Reply::Done(0)
                } else {
                    self.release(hit_at(self, px, py))
                };
                unsafe {
                    let _ = ReleaseCapture();
                }
                reply
            }
            WM_CAPTURECHANGED => {
                self.cancel_touch();
                if self.pressed != Hit::Nothing {
                    self.release(Hit::Nothing);
                }
                Reply::Done(0)
            }
            WM_RBUTTONUP if self.hover_on_bar().is_some() => Reply::Menu,
            WM_NCRBUTTONUP => Reply::Menu,
            WM_RBUTTONDOWN if hit_at(self, px, py) == Hit::Screen => {
                self.back();
                Reply::Done(0)
            }
            WM_MBUTTONDOWN => {
                self.tap_key(keymap::HOME, 0);
                Reply::Done(0)
            }
            WM_XBUTTONDOWN => {
                if (wp.0 >> 16) & 0xffff == 1 { self.back() } else { self.tap_key(keymap::APP_SWITCH, 0) }
                Reply::Done(1)
            }
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                let r = self.window_rect();
                let (x, y) = (px - r.left, py - r.top);
                if self.card.is_none() && self.video.is_some() && self.layout.screen.contains(x, y) {
                    let notches = (wp.0 >> 16) as i16 as f32 / 120.0;
                    let at = self.layout.to_video(x, y);
                    if msg == WM_MOUSEWHEEL && wp.0 & MK_CONTROL_BIT != 0 {
                        self.zoom(at, notches);
                    } else {
                        let (h, v) = if msg == WM_MOUSEHWHEEL { (notches, 0.0) } else { (0.0, notches) };
                        self.send(Msg::Scroll { pos: self.position(at), h, v });
                    }
                }
                Reply::Done(0)
            }

            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let repeat = if lp.0 & (1 << 30) != 0 { (lp.0 & 0xffff) as u32 } else { 0 };
                if self.key_down(wp.0 as u16, repeat) { Reply::Done(0) } else { Reply::Default }
            }
            WM_KEYUP => {
                if let Some(code) = keymap::special(wp.0 as u16) {
                    if unsafe { GetKeyState(VK_CONTROL.0 as i32) } >= 0 {
                        self.key(ACTION_UP, code, 0, 0);
                    }
                }
                Reply::Default
            }
            WM_CHAR => {
                self.char_typed(wp.0 as u16);
                Reply::Done(0)
            }
            WM_SETFOCUS => {
                self.sync_clipboard();
                Reply::Default
            }

            WM_COMMAND => {
                self.command(wp.0 & 0xffff);
                Reply::Done(0)
            }
            WM_DROPFILES => {
                let files = dropped_files(HDROP(wp.0 as _));
                match (&self.session, self.video) {
                    (Some(s), Some(_)) => send_files(s.device.serial.clone(), files, s.sender(), self.mail),
                    _ => self.show_toast("Connect a phone first".into()),
                }
                Reply::Done(0)
            }
            WM_TIMER => {
                unsafe {
                    let _ = KillTimer(Some(self.hwnd), wp.0);
                }
                match wp.0 {
                    TIMER_TOAST => {
                        self.toast = None;
                        self.paint_bar();
                    }
                    TIMER_PINCH => self.end_zoom(),
                    TIMER_BAR => self.bar_hold = false,
                    TIMER_UPDATE => self.look_for_update(false),
                    TIMER_RETRY if self.session.is_none() && self.failure.is_none() && !self.paused_by_user => {
                        if let Some(d) = self.choose() {
                            self.connect(d);
                        } else {
                            self.failures = 0;
                        }
                        self.refresh_card();
                    }
                    _ => {}
                }
                self.update_bar();
                Reply::Done(0)
            }
            WM_SIZE => {
                self.gfx.lock().unwrap().paused = wp.0 as u32 == SIZE_MINIMIZED;
                if wp.0 as u32 == SIZE_RESTORED {
                    let l = self.layout;
                    let size = (l.screen.w as u32, l.screen.h as u32);
                    let mut g = self.gfx.lock().unwrap();
                    let _ = g.place_video((l.screen.x, l.screen.y), size, l.radius, l.video);
                    g.commit();
                }
                Reply::Done(0)
            }
            WM_EXITSIZEMOVE => {
                self.save_position();
                Reply::Default
            }
            WM_DPICHANGED | WM_DISPLAYCHANGE => {
                self.relayout(Keep::Center);
                Reply::Done(0)
            }
            WM_CLOSE => {
                self.save_position();
                self.pairing = None;
                self.disconnect();
                if self.started_adb.load(Ordering::Relaxed) {
                    adb::kill_server();
                }
                Reply::Default
            }
            _ => Reply::Default,
        }
    }

    fn hover_has_button(&self) -> bool {
        self.card.as_ref().is_some_and(|c| match self.hover {
            Hit::Primary => c.primary.is_some(),
            _ => c.secondary.is_some(),
        })
    }

    fn save_position(&mut self) {
        if !unsafe { IsIconic(self.hwnd) }.as_bool() {
            let r = self.window_rect();
            self.cfg.pos = Some((r.left, r.top));
        }
        self.cfg.save();
    }

    fn track_leave(&self, flags: TRACKMOUSEEVENT_FLAGS) {
        unsafe {
            let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: flags,
                hwndTrack: self.hwnd,
                dwHoverTime: 0,
            });
        }
    }
}

const MK_CONTROL_BIT: usize = 0x0008;

fn dropped_files(drop: HDROP) -> Vec<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    unsafe {
        let files = (0..DragQueryFileW(drop, u32::MAX, None))
            .map(|i| {
                let mut buf = vec![0u16; DragQueryFileW(drop, i, None) as usize + 1];
                let n = DragQueryFileW(drop, i, Some(&mut buf)) as usize;
                std::ffi::OsString::from_wide(&buf[..n]).into()
            })
            .collect();
        DragFinish(drop);
        files
    }
}

fn pictures() -> PathBuf {
    if std::env::var_os("KAGAMI_DATA").is_some() {
        return crate::config::dir(); // keeps test runs out of the user's Pictures
    }
    unsafe {
        let Ok(p) = SHGetKnownFolderPath(&FOLDERID_Pictures, KF_FLAG_DEFAULT, None) else {
            return PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join("Pictures");
        };
        let path = PathBuf::from(p.to_string().unwrap_or_default());
        CoTaskMemFree(Some(p.0 as _));
        path
    }
}
