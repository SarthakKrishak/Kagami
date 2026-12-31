//! The window: input, menus, and deciding which phone to connect to.

use crate::adb::Device;
use crate::config::{Config, Quality};
use crate::control::*;
use crate::files::{self, Kind, Panel, Saving, Spot, View};
use crate::gfx::{self, Gfx, Layer, Popup};
use crate::layout::{Hit, Layout, Strip, MIN_LONG};
use crate::link::{AppInfo, CallState, Link};
use crate::menu::{self, Entry, Menu, Row};
use crate::notify::{self, Bell, Notice, Tray, Watch, WM_TRAY};
use crate::session::*;
use crate::ui::{paint_bar, paint_body, BarState, Card};
use crate::update::{self, Stage};
use crate::{adb, clipboard, decoder, keymap, log};
use std::cell::RefCell;
use std::collections::HashMap;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use windows::core::{w, HSTRING, PCSTR, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::LibraryLoader::{
    GetModuleHandleW, GetProcAddress, LoadLibraryW, SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use windows::Win32::System::Threading::{CreateMutexW, GetCurrentProcess, TerminateProcess};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const CLASS: PCWSTR = w!("KagamiWindow");
const MENU_CLASS: PCWSTR = w!("KagamiMenu");
const TITLE: PCWSTR = w!("Kagami");

/// Opens the file picker. Handled outside the app, because the picker runs its own message loop.
const WM_PICK: u32 = WM_APP + 2;

const TIMER_TOAST: usize = 1;
const TIMER_PINCH: usize = 2;
const TIMER_BAR: usize = 3;
const TIMER_RETRY: usize = 4;
const TIMER_UPDATE: usize = 5;
const TIMER_CURSOR: usize = 6;
const TIMER_TURN: usize = 7;
const TIMER_EVENTS: usize = 8;
const TIMER_TYPED: usize = 9;
const TIMER_LINK: usize = 10;
const TIMER_CALL: usize = 11;
const TIMER_RING: usize = 12;
const TIMER_NOTICE: usize = 13;
const UPDATE_EVERY: u32 = 12 * 60 * 60 * 1000;

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

enum Reply {
    /// Let Windows handle it. Also used when Windows is about to run its own message loop.
    Default,
    Done(isize),
}

/// Where the window stays put when its size changes.
#[derive(Clone, Copy)]
enum Keep {
    Center,
    /// The top left corner goes here.
    At(i32, i32),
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

struct OpenMenu {
    hwnd: HWND,
    popup: Popup,
    menu: Menu,
    /// Pixels per unit of the menu; less than the window's on a screen too low for the whole menu.
    scale: f32,
    /// The corner it hangs from, on the screen: its top right one, or its top left one.
    corner: (i32, i32),
    right: bool,
}

/// A phone call, as far as this PC is concerned.
#[derive(Default)]
struct Call {
    state: CallState,
    can_talk: bool,
    since: Option<Instant>,
    /// This PC takes part, or is about to.
    talking: bool,
    joining: bool,
    muted: bool,
}

struct App {
    hwnd: HWND,
    mail: Mailbox,
    gfx: Arc<Mutex<Gfx>>,
    cfg: Config,
    layout: Layout,
    card: Option<Card>,
    /// Where the window's middle belongs. After turning at the edge of the screen, it goes back there.
    center: Option<(i32, i32)>,
    full: bool,
    menu: Option<OpenMenu>,
    started: Instant,

    devices: Vec<Device>,
    adb_ready: bool,
    adb_problem: Option<String>,
    started_adb: Arc<AtomicBool>,
    session: Option<Session>,
    next_id: u32,
    /// Size of the live video; None until the phone's picture is on its way.
    video: Option<(u32, u32)>,
    /// Size of the last picture, which stays up while the stream restarts with other settings.
    resuming: Option<(u32, u32)>,
    /// Phone the user picked, which wins over the automatic choice.
    chosen: Option<String>,
    paused_by_user: bool,
    failures: u32,
    failure: Option<String>,
    /// Failures the phone itself reported, and how careful the current connection is with it.
    strikes: u8,
    careful: u8,
    /// Picture quality for a connection that can't keep up with the one in the settings.
    eased: Option<Quality>,
    pairing: Option<Pairing>,
    pairing_problem: Option<String>,
    /// Move the phone to Wi-Fi as soon as it is connected by cable.
    wifi_next: bool,
    /// Keeps the phone turned, and the shape it was asked for: (wide, asked a second way).
    turn: Option<Turn>,
    turning: Option<(bool, bool)>,
    /// The phone refuses clicks: told once per phone, and whether that card is still open.
    blocked_told: bool,
    blocked: bool,
    update: Stage,
    /// Start this program after closing: the new version.
    restart_as: Option<PathBuf>,
    help: bool,
    seeking: Option<Arc<AtomicBool>>,

    /// Kagami's own program on the phone, which phone it is, and when it started.
    link: Option<Link>,
    link_id: u32,
    link_since: Instant,
    call: Call,
    /// Who the last notification about a call named, and when.
    caller: Option<(String, Instant)>,
    watch: Option<Watch>,
    bell: Bell,
    /// Names and icons of apps, and notifications waiting for them.
    apps: HashMap<String, AppInfo>,
    waiting: Vec<Notice>,
    /// The app whose notification was shown last. Clicking that opens it.
    noticed: Option<String>,
    files: Option<Panel>,
    /// Number of the last list of files. Late answers to an earlier one carry another.
    list_id: u32,
    saving: Option<Saving>,
    /// What was copied last, and how that went.
    saved: (Vec<PathBuf>, String),

    hover: Hit,
    pressed: Hit,
    bar_hold: bool,
    toast: Option<String>,
    /// In full screen mode, the mouse pointer goes away when it rests.
    pointer_hidden: bool,
    last_mouse: (i32, i32),
    touching: bool,
    last_touch: (i32, i32),
    last_move: Instant,
    pinch: Option<Pinch>,
    clip_seq: u32,
    high_surrogate: Option<u16>,
    /// Characters waiting to be pasted together.
    typed: String,
    /// Android codes of the keys now held down.
    held: Vec<u32>,
    screen_dark: bool,
}

pub fn run() {
    unsafe {
        // Never load a library from the folder the app lies in; see build.rs.
        let _ = SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32);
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
        if LoadLibraryW(w!("mfplat.dll")).is_err() {
            let text = w!(
                "Windows on this PC is missing the parts that play video. That is the case with its \"N\" editions.\n\n\
                 In Settings, search for \"Optional features\", add the \"Media Feature Pack\" and restart. Then open Kagami again."
            );
            MessageBoxW(None, text, TITLE, MB_ICONINFORMATION);
            return;
        }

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
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(menu_proc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: MENU_CLASS,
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
        // Everything is closed and saved. A normal exit would still wait for a network request that is under way.
        let _done = update::SWAP.lock();
        log!("closed");
        let _ = TerminateProcess(GetCurrentProcess(), 0);
    }
}

/// Makes Windows' own menus follow the app's dark look, where Windows supports it.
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
    if msg == WM_PICK {
        pick_files(hwnd);
        return LRESULT(0);
    }
    if msg == WM_TRAY {
        // Restoring the window sends it messages of its own, so the app must not be borrowed then.
        if let Some(what) = notify::tray_event(lp.0) {
            notify::to_front(hwnd);
            if what == Tray::Notification {
                APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(App::open_noticed)));
            }
        }
        return LRESULT(0);
    }
    // The app is already borrowed when Windows calls back in the middle of one of our own calls
    // (for example while moving the window). Those messages need no handling of ours.
    dispatch(hwnd, msg, wp, lp, App::handle)
}

extern "system" fn menu_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    dispatch(hwnd, msg, wp, lp, App::handle_menu)
}

fn dispatch(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM, f: fn(&mut App, u32, WPARAM, LPARAM) -> Reply) -> LRESULT {
    let reply = APP.with(|a| match a.try_borrow_mut() {
        Ok(mut a) => a.as_mut().map_or(Reply::Default, |app| f(app, msg, wp, lp)),
        Err(_) if msg == WM_EVENT => {
            unsafe { SetTimer(Some(hwnd), TIMER_EVENTS, 30, None) }; // looked at in a moment
            Reply::Done(0)
        }
        Err(_) => Reply::Default,
    });
    match reply {
        Reply::Default => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
        Reply::Done(v) => LRESULT(v),
    }
}

/// Lets the user choose files to send. The picker runs its own message loop, so the app must not be borrowed.
fn pick_files(hwnd: HWND) {
    let ready = APP.with(|a| {
        a.try_borrow_mut().ok().is_some_and(|mut a| a.as_mut().is_some_and(|app| {
            if app.video.is_none() {
                app.show_toast("Connect a phone first".into());
            }
            app.video.is_some()
        }))
    });
    if !ready {
        return;
    }
    let choose = || -> windows::core::Result<Vec<PathBuf>> {
        unsafe {
            let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            d.SetOptions(d.GetOptions()? | FOS_ALLOWMULTISELECT | FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST)?;
            d.SetTitle(w!("Send files to the phone"))?;
            d.SetOkButtonLabel(w!("Send"))?;
            d.Show(Some(hwnd))?;
            let items = d.GetResults()?;
            (0..items.GetCount()?)
                .map(|i| {
                    let name = items.GetItemAt(i)?.GetDisplayName(SIGDN_FILESYSPATH)?;
                    let path = PathBuf::from(std::ffi::OsString::from_wide(name.as_wide()));
                    CoTaskMemFree(Some(name.0 as _));
                    Ok(path)
                })
                .collect()
        }
    };
    // Cancelling the picker is an error too, and needs no answer.
    if let Ok(files) = choose() {
        APP.with(|a| {
            if let Some(app) = a.try_borrow_mut().ok().as_mut().and_then(|a| a.as_mut()) {
                app.send(files);
            }
        });
    }
}

#[link(name = "kernel32")]
extern "system" {
    fn SetThreadExecutionState(flags: u32) -> u32;
}

fn mouse() -> (i32, i32) {
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    (p.x, p.y)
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
const M_SEND: usize = 24;
const M_DOWNLOADS: usize = 25;
const M_LINK: usize = 26;
const M_FULL: usize = 27;
const M_POWER: usize = 28;
const M_FILES: usize = 29;
const M_QUALITY: usize = 30;
const M_NOTICES: usize = 33;
const M_DEVICE: usize = 100;

const QUALITIES: [(Quality, &str); 3] =
    [(Quality::Light, "Light"), (Quality::Balanced, "Balanced"), (Quality::Sharp, "Sharp")];

impl App {
    fn new(hwnd: HWND) -> windows::core::Result<App> {
        let cfg = Config::load();
        let mail = Mailbox(hwnd.0 as isize);
        let scale = unsafe { GetDpiForWindow(hwnd) } as f32 / 96.0;
        Ok(App {
            hwnd,
            mail,
            gfx: Arc::new(Mutex::new(Gfx::new(hwnd)?)),
            layout: Layout::new(800, cfg.aspect, scale, true),
            cfg,
            card: None,
            center: None,
            full: false,
            menu: None,
            started: Instant::now(),
            devices: Vec::new(),
            adb_ready: false,
            adb_problem: None,
            started_adb: Arc::default(),
            session: None,
            next_id: 1,
            video: None,
            resuming: None,
            chosen: None,
            paused_by_user: false,
            failures: 0,
            failure: None,
            strikes: 0,
            careful: 0,
            eased: None,
            pairing: None,
            pairing_problem: None,
            wifi_next: false,
            turn: None,
            turning: None,
            blocked_told: false,
            blocked: false,
            update: Stage::None,
            restart_as: None,
            help: false,
            seeking: None,
            link: None,
            link_id: 0,
            link_since: Instant::now(),
            call: Call::default(),
            caller: None,
            watch: None,
            bell: Bell::new(hwnd),
            apps: HashMap::new(),
            waiting: Vec::new(),
            noticed: None,
            files: None,
            list_id: 0,
            saving: None,
            saved: (Vec::new(), String::new()),
            hover: Hit::Nothing,
            pressed: Hit::Nothing,
            bar_hold: false,
            toast: None,
            pointer_hidden: false,
            last_mouse: (0, 0),
            touching: false,
            last_touch: (0, 0),
            last_move: Instant::now(),
            pinch: None,
            clip_seq: 0,
            high_surrogate: None,
            typed: String::new(),
            held: Vec::new(),
            screen_dark: false,
        })
    }

    fn open(&mut self) {
        log!("Kagami {} starting", env!("CARGO_PKG_VERSION"));
        unsafe {
            self.card = self.make_card();
            if let Some((x, y)) = self.cfg.pos {
                let _ = SetWindowPos(self.hwnd, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
                self.relayout(Keep::At(x, y));
            } else {
                let work = self.monitor().rcWork;
                self.center = Some(((work.left + work.right) / 2, (work.top + work.bottom) / 2));
                self.relayout(Keep::Center);
            }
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

    fn monitor(&self) -> MONITORINFO {
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        unsafe {
            let _ = GetMonitorInfoW(MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST), &mut info);
        }
        info
    }

    fn window_rect(&self) -> RECT {
        let mut r = RECT::default();
        unsafe {
            let _ = GetWindowRect(self.hwnd, &mut r);
        }
        r
    }

    /// The phone's shape when it isn't turned.
    fn upright(&self) -> (u32, u32) {
        let (a, b) = self.cfg.aspect;
        (a.min(b), a.max(b))
    }

    /// The window for a picture of this shape, at the size the user chose, as far as it fits the screen.
    fn window_for(&self, video: (u32, u32), card: bool) -> Layout {
        let (work, scale) = (self.monitor().rcWork, self.layout.scale);
        let max = Layout::fit((work.right - work.left, work.bottom - work.top), video, scale);
        let wanted = match self.cfg.size {
            0 => (max as f32 * 0.9).min(900.0 * scale) as i32,
            s => (s as f32 * scale) as i32,
        };
        Layout::new(wanted.max((MIN_LONG * scale) as i32).min(max), video, scale, card)
    }

    fn relayout(&mut self, keep: Keep) {
        self.layout.scale = unsafe { GetDpiForWindow(self.hwnd) } as f32 / 96.0;
        let card = self.card.is_some();
        // Messages need an upright screen, whichever way the phone is turned.
        let video = if card { None } else { self.video.or(self.resuming) }.unwrap_or(self.upright());
        let monitor = self.monitor();
        let (x, y) = if self.full {
            let m = monitor.rcMonitor;
            let out = self.layout.bar_out;
            self.layout = Layout::full((m.right - m.left, m.bottom - m.top), video, self.layout.scale, card);
            self.layout.bar_out = out;
            (m.left, m.top)
        } else {
            let work = monitor.rcWork;
            self.layout = self.window_for(video, card);
            let old = self.window_rect();
            let (w, h) = self.layout.win;
            let inside = |x: i32, y: i32| {
                (x.clamp(work.left, (work.right - w).max(work.left)), y.clamp(work.top, (work.bottom - h).max(work.top)))
            };
            let at = match keep {
                Keep::Center => {
                    let (cx, cy) = self.center.unwrap_or(((old.left + old.right) / 2, (old.top + old.bottom) / 2));
                    inside(cx - w / 2, cy - h / 2)
                }
                Keep::At(x, y) => inside(x, y),
                Keep::Opposite { right, bottom } => {
                    (if right { old.left } else { old.right - w }, if bottom { old.top } else { old.bottom - h })
                }
            };
            if !matches!(keep, Keep::Center) || self.center.is_none() {
                self.center = Some((at.0 + w / 2, at.1 + h / 2));
            }
            at
        };
        self.layout.strip = self.strip();
        if let Some(p) = &mut self.files {
            p.set_area(self.layout.card_area());
        }
        let (w, h) = self.layout.win;
        unsafe {
            let _ = SetWindowPos(self.hwnd, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
        }
        let backdrop = self.gfx.lock().unwrap().set_backdrop(self.full.then_some((w, h)));
        self.check(backdrop);
        self.paint_body();
        self.paint_bar();
        if !card {
            self.place_video();
        }
    }

    fn place_video(&mut self) {
        let l = &self.layout;
        let mut g = self.gfx.lock().unwrap();
        let placed =
            g.place_video((l.screen.x, l.screen.y), (l.screen.w as u32, l.screen.h as u32), l.radius, l.video);
        g.commit();
        drop(g);
        self.check(placed);
    }

    /// Notes a drawing problem. When the graphics card itself is gone, the app starts afresh.
    fn check(&self, r: windows::core::Result<()>) {
        if let Err(e) = r {
            log!("painting: {e}");
            if gfx::lost(&e) {
                self.mail.post(Event::GpuLost);
            }
        }
    }

    fn paint_body(&mut self) {
        let l = &self.layout;
        let about = self.about_files();
        let mut g = self.gfx.lock().unwrap();
        let r = if l.full && !l.card {
            g.hide_body();
            Ok(())
        } else {
            // The keys on the right stick out of the frame.
            let size = (if l.full { l.body.w } else { l.win.0 } as u32, l.body.h as u32);
            g.paint(Layer::Body, (l.body.x, l.body.y), size, l.scale, |dc, dw| {
                let files = self.files.as_ref().map(|p| (p, about.as_str()));
                paint_body(dc, dw, l, self.hover, self.pressed, self.card.as_ref(), files)
            })
        };
        g.commit();
        drop(g);
        self.check(r);
    }

    fn paint_bar(&mut self) {
        let title = match (&self.session, self.video) {
            (Some(s), Some(_)) => s.device.name(),
            _ => "Kagami".into(),
        };
        let (who, how) = self.call_words();
        let state = BarState {
            call: (self.layout.strip != Strip::None).then_some((&who, &how, self.call.muted)),
            title: &title,
            toast: self.toast.as_deref(),
            hover: self.hover_on_bar().unwrap_or(Hit::Nothing),
            connected: self.video.is_some(),
        };
        let l = &self.layout;
        let mut g = self.gfx.lock().unwrap();
        let r = g.paint(Layer::Bar, (l.bar.x, l.bar.y), (l.bar.w as u32, l.bar.h as u32), l.scale, |dc, dw| {
            paint_bar(dc, dw, l, &state)
        });
        g.commit();
        drop(g);
        self.check(r);
    }

    fn hover_on_bar(&self) -> Option<Hit> {
        use Hit::*;
        let on_bar = matches!(
            self.hover,
            Bar | Close | Minimize | Full | Send | Rotate | Back | Home | Recents | Menu | Answer | HangUp | Talk | Mute | HandBack
        );
        on_bar.then_some(self.hover)
    }

    fn update_bar(&mut self) {
        let used = self.hover_on_bar().is_some() || self.menu.is_some();
        let call = self.layout.strip != Strip::None;
        self.layout.bar_out = self.full && (used || self.layout.strip == Strip::Ringing);
        let show = used || self.layout.bar_out || self.toast.is_some() || !self.full && (self.card.is_some() || self.bar_hold || call);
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
        let (x, y) = mouse();
        let over = unsafe { WindowFromPoint(POINT { x, y }) } == self.hwnd;
        let r = self.window_rect();
        self.set_hover(if over { self.layout.hit(x - r.left, y - r.top) } else { Hit::Nothing });
    }

    /// Shows the phone's screen on the whole monitor and nothing else.
    fn set_full(&mut self, on: bool) {
        if self.full == on {
            return;
        }
        self.cancel_touch();
        self.end_zoom();
        self.close_menu();
        self.full = on;
        self.hover = Hit::Nothing;
        self.toast = None;
        self.card = self.make_card(); // offers of a new version wait outside
        self.relayout(Keep::Center);
        self.refresh_card();
        unsafe {
            // Tells Windows to keep the taskbar out of the way.
            if let Ok(t) = CoCreateInstance::<_, ITaskbarList2>(&TaskbarList, None, CLSCTX_INPROC_SERVER) {
                let _ = t.HrInit().and_then(|_| t.MarkFullscreenWindow(self.hwnd, on));
            }
        }
        self.keep_awake();
        self.show_pointer();
        if on {
            self.show_toast("Press Esc to leave full screen".into());
        }
    }

    /// Like a video player, full screen mode keeps the PC's screen from going dark.
    fn keep_awake(&self) {
        const CONTINUOUS: u32 = 0x8000_0000;
        const SYSTEM_AND_DISPLAY: u32 = 1 | 2;
        let on = self.full && self.video.is_some();
        unsafe { SetThreadExecutionState(CONTINUOUS | if on { SYSTEM_AND_DISPLAY } else { 0 }) };
    }

    fn show_pointer(&mut self) {
        if std::mem::take(&mut self.pointer_hidden) {
            unsafe { SetCursor(LoadCursorW(None, IDC_ARROW).ok()) };
        }
        if self.full {
            unsafe { SetTimer(Some(self.hwnd), TIMER_CURSOR, 2000, None) };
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
        if self.full {
            return;
        }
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
        let (x, y) = mouse();
        let (r, l) = (self.window_rect(), self.layout);
        let w = if right { x - r.left } else { r.right - x } - (l.win.0 - l.screen.w);
        let h = if bottom { y - r.top } else { r.bottom - y } - (l.win.1 - l.screen.h);
        let (vw, vh) = (l.video.0 as f32, l.video.1 as f32);
        let long = (w as f32 / vw).max(h as f32 / vh) * vw.max(vh);
        let size = (long / l.scale).max(MIN_LONG) as u32;
        if size != self.cfg.size {
            self.cfg.size = size;
            self.relayout(Keep::Opposite { right, bottom });
        }
    }

    // ---- What to show and which phone to use ----

    /// Whether the card is about an update. Offers wait until full screen mode is over.
    fn update_shown(&self) -> bool {
        match self.update {
            Stage::None => false,
            Stage::Offered(_) => !self.full,
            _ => true,
        }
    }

    fn make_card(&self) -> Option<Card> {
        let text = |t: &str| Some(t.to_string());
        match &self.update {
            Stage::None => {}
            Stage::Offered(_) if self.full => {}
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
                body: "F11   Full screen, Esc to leave\nCtrl + Shift + R   Rotate\nF10   Menu\nCtrl + 1   Home\nCtrl + 2   Recent apps\nCtrl + 3   Notifications\nEsc or right-click   Back\nMiddle-click   Home\n\
                       Ctrl + wheel   Zoom in or out\nCtrl + C / X / V   Copy, cut, paste\nCtrl + Shift + O   Send files\nCtrl + Shift + F   Get files\nCtrl + ↑ / ↓   Volume\n\
                       Ctrl + plus / minus   Window size\nCtrl + 0   Default size\nCtrl + Shift + S   Screenshot\n\n\
                       Send files by dropping them here, or copy them (or a picture) and press Ctrl + V. They land in Downloads; \
                       an .apk is installed."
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
                       “USB debugging (Security settings)”. If it isn't there, turn on “Disable permission monitoring”. \
                       Then restart the phone."
                    .into(),
                primary: text("OK"),
                ..Default::default()
            });
        }
        if let (Some(p), Some(_)) = (&self.files, self.video) {
            let show = p.chosen.is_empty() && !self.saved.0.is_empty();
            let busy = self.saving.is_some();
            return Some(Card {
                primary: if busy { None } else { text(if show { "Show in folder" } else { "Save to this PC" }) },
                secondary: text(if busy { "Stop" } else { "Close" }),
                off: !show && p.chosen.is_empty(),
                files: true,
                ..Default::default()
            });
        }
        if self.video.is_some() || self.resuming.is_some() {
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
        let changed = card != self.card;
        self.card = card;
        let fits = match (&self.card, self.video) {
            (None, Some(size)) => !self.layout.card && self.layout.video == size,
            (card, _) => self.layout.card == card.is_some(),
        };
        if !fits {
            self.relayout(Keep::Center);
        } else if changed {
            self.paint_body();
            self.paint_bar();
        }
        let shown = self.gfx.lock().unwrap().show_video(self.card.is_none());
        self.check(shown);
        self.update_bar();
        self.sync_menu();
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
        if self.turn.as_ref().is_some_and(|t| t.serial != d.serial) {
            self.turn = None;
        }
        let known = if d.serial == self.cfg.last_serial { self.cfg.careful } else { 0 };
        self.careful = known.max(self.strikes.min(2));
        let mut mode = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
        let fps = unsafe {
            let ok = EnumDisplaySettingsW(None, ENUM_CURRENT_SETTINGS, &mut mode).as_bool();
            if ok { mode.dmDisplayFrequency.clamp(30, 120) } else { 60 }
        };
        let opts = Options {
            // Only slow Wi-Fi lowers it, so a cable gets what was chosen.
            quality: self.eased.filter(|_| d.wireless()).unwrap_or(self.cfg.quality),
            audio: self.cfg.audio,
            screen_off: self.cfg.screen_off,
            fps,
            careful: self.careful,
            upright: self.turn.is_none(),
            copy: self.link.as_ref().is_none_or(|l| l.serial != d.serial),
            known_as: (d.serial == self.cfg.wifi).then(|| self.cfg.wifi_id.clone()),
        };
        log!("connecting to {} at up to {fps} fps", if d.wireless() { "a phone on Wi-Fi" } else { "a phone on USB" });
        self.screen_dark = self.cfg.screen_off;
        self.session = Some(Session::start(self.next_id, d, opts, self.gfx.clone(), self.mail));
        self.next_id += 1;
    }

    fn disconnect(&mut self) {
        self.session = None;
        self.blocked = false;
        (self.video, self.resuming) = (None, None);
        self.files = None;
        self.typed.clear();
        self.held.clear();
        self.touching = false;
        self.pinch = None;
        self.gfx.lock().unwrap().clear_video();
        self.keep_awake();
    }

    /// Clears what earlier failures led to, before a fresh start.
    fn forgive(&mut self) {
        self.failures = 0;
        self.failure = None;
        self.strikes = 0;
    }

    /// Restarts the stream so that changed options take effect.
    fn restart(&mut self) {
        if let Some(d) = self.session.as_ref().map(|s| s.device.clone()) {
            let last = self.video.or(self.resuming);
            self.connect(d);
            self.resuming = last;
            self.refresh_card();
        }
    }

    fn events(&mut self) {
        while let Some(e) = next_event() {
            self.event(e);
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
                    self.forgive();
                    self.paused_by_user = false;
                    self.blocked_told = false;
                }
                let gone = |s: &Session| !self.devices.iter().any(|d| d.ready() && d.serial == s.device.serial);
                if self.session.as_ref().is_some_and(gone) {
                    self.disconnect();
                    self.turn = None;
                    self.unlink();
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
                let (touching, pinch) = (std::mem::take(&mut self.touching), self.pinch.take());
                self.video = Some(size);
                self.resuming = None;
                if self.turning.is_some_and(|(wide, _)| wide == (size.0 > size.1)) {
                    self.turning = None;
                }
                self.refresh_card();
                self.keep_awake();
                // Fingers that were down while the phone turned are lifted only now: the phone ignores positions
                // on a screen of the old size, and would believe they are still there.
                if touching {
                    let (x, y) = self.last_touch;
                    self.touch(ACTION_UP, POINTER_FINGER, (x.min(size.0 as i32 - 1), y.min(size.1 as i32 - 1)));
                }
                if let Some(p) = pinch {
                    self.lift(p);
                }
                if first {
                    self.forgive();
                    self.cfg.careful = self.careful;
                    self.cfg.aspect = (size.0.min(size.1), size.0.max(size.1));
                    self.cfg.last_serial = self.session.as_ref().map_or(String::new(), |s| s.device.serial.clone());
                    self.cfg.save();
                    self.bar_hold = true;
                    unsafe { SetTimer(Some(self.hwnd), TIMER_BAR, 3000, None) };
                    // Not at once: the picture comes first.
                    unsafe { SetTimer(Some(self.hwnd), TIMER_LINK, 700, None) };
                    self.update_bar();
                    self.sync_clipboard();
                    let on_usb = self.session.as_ref().is_some_and(|s| !s.device.wireless());
                    if std::mem::take(&mut self.wifi_next) && on_usb {
                        self.command(M_WIRELESS);
                    }
                }
            }
            Event::Ended { session, reason, by_phone } => {
                if self.session.as_ref().is_none_or(|s| s.id != session) {
                    return;
                }
                let never_worked = self.video.is_none();
                self.disconnect();
                self.turn = None;
                self.failures += 1;
                if never_worked && by_phone {
                    // Its own words for "that doesn't work here"; the next attempt asks for less.
                    self.strikes = self.strikes.saturating_add(1);
                } else if never_worked && self.failures == 2 && self.started_adb.load(Ordering::Relaxed) && adb::stop_using_burst() {
                    // This phone may not get along with adb's faster mode. adb comes back without it, and then
                    // lists the phone as new.
                    log!("trying again without burst mode");
                    self.devices.clear();
                    adb::kill_server();
                }
                if self.failures > 3 {
                    self.failure = Some(reason.unwrap_or_else(|| "The phone closed the connection.".into()));
                } else {
                    unsafe { SetTimer(Some(self.hwnd), TIMER_RETRY, 600 * self.failures, None) };
                }
                self.decide();
            }
            Event::TooSlow { session } => {
                let Some(d) = self.session.as_ref().filter(|s| s.id == session).map(|s| s.device.clone()) else { return };
                let easier = match self.eased.unwrap_or(self.cfg.quality) {
                    Quality::Sharp => Quality::Balanced,
                    Quality::Balanced => Quality::Light,
                    Quality::Light => return,
                };
                if d.wireless() {
                    self.eased = Some(easier);
                    self.restart();
                    self.show_toast("Slow Wi-Fi: lowered the picture quality".into());
                }
            }
            Event::Clipboard(text) => {
                if clipboard::set(self.hwnd, &text) {
                    self.clip_seq = clipboard::sequence();
                }
            }
            Event::CantType(c) => self.type_by_pasting(c),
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
            Event::Identity { session, id } => {
                if self.session.as_ref().is_some_and(|s| s.id == session && s.device.serial == self.cfg.wifi) {
                    self.cfg.wifi_id = id;
                    self.cfg.save();
                }
            }
            Event::Wireless { addr, id } => {
                self.show_toast("Now on Wi-Fi. You can unplug the cable.".into());
                (self.cfg.wifi, self.cfg.wifi_id) = (addr.clone(), id);
                self.cfg.save();
                self.chosen = Some(addr);
                self.forgive();
                self.decide();
            }
            Event::Call { state, can_talk } => self.call_changed(state, can_talk),
            Event::Talking(on) => self.talking_changed(on),
            Event::LinkLost(id) => {
                if self.link.is_some() && id == self.link_id {
                    self.link = None;
                    self.call_changed(CallState::None, false);
                    // One that ended at once would do so again.
                    if self.video.is_some() && self.link_since.elapsed().as_secs() > 30 {
                        unsafe { SetTimer(Some(self.hwnd), TIMER_LINK, 2000, None) };
                    }
                }
            }
            Event::App(app) => {
                self.apps.insert(app.package.clone(), app);
                self.show_waiting(false);
            }
            Event::Notice(n) => self.notice(n),
            Event::Thumbnail(number, jpeg) => {
                if self.files.as_mut().is_some_and(|p| p.thumbnail(number, &jpeg)) {
                    self.refresh_files();
                }
            }
            Event::Files { id, found } => {
                if let Some(p) = self.files.as_mut().filter(|p| p.id == id) {
                    p.items = Some(found);
                    self.refresh_files();
                }
            }
            Event::Saving(text) => {
                let Some(s) = &mut self.saving else { return };
                s.text = text.clone();
                if self.files_shown() { self.paint_body() } else { self.show_toast(text) }
            }
            Event::Saved { files, of, problem } => {
                if self.saving.take().is_none() {
                    return;
                }
                let about = match (files.len(), problem) {
                    (_, Some(e)) if of == 1 => format!("Couldn't save: {e}"),
                    (n, Some(e)) => format!("Saved {n} of {of} files. {e}"),
                    (1, None) => "Saved 1 file in Downloads".into(),
                    (n, None) => format!("Saved {n} files in Downloads"),
                };
                if let Some(p) = &mut self.files {
                    p.chosen.clear();
                }
                if !self.files_shown() {
                    self.show_toast(about.clone());
                }
                self.saved = (files, about);
                self.refresh_card();
                self.paint_body();
            }
            Event::GpuLost => {
                // Never more than once in a while, in case it keeps happening.
                if self.restart_as.is_none() && self.started.elapsed().as_secs() > 20 {
                    log!("starting again with a fresh graphics device");
                    self.restart_as = std::env::current_exe().ok();
                    self.post(WM_CLOSE, 0);
                }
            }
        }
    }

    // ---- Phone calls ----

    fn start_link(&mut self) {
        let Some(serial) = self.session.as_ref().filter(|_| self.video.is_some()).map(|s| s.device.serial.clone()) else { return };
        if self.link.as_ref().is_none_or(|l| l.serial != serial) {
            self.unlink();
            self.link_id += 1;
            self.link_since = Instant::now();
            self.link = Some(Link::start(serial.clone(), self.link_id, self.mail));
            if let Some(p) = &mut self.files {
                p.ask_again();
                self.refresh_files();
            }
        }
        if !self.cfg.notices {
            self.watch = None;
        } else if self.watch.as_ref().is_none_or(|w| w.serial != serial) {
            self.watch = Some(Watch::start(serial, self.mail));
        }
    }

    fn unlink(&mut self) {
        self.link = None;
        self.watch = None;
        self.apps.clear();
        self.waiting.clear();
        self.call_changed(CallState::None, false);
    }

    fn strip(&self) -> Strip {
        let c = &self.call;
        let hang_up = c.state == CallState::On;
        match c.state {
            CallState::None => Strip::None,
            CallState::Ringing => Strip::Ringing,
            CallState::AppRinging => Strip::Call { talk: false, hang_up: false },
            _ if c.talking && !c.joining => Strip::Talking { hang_up },
            _ => Strip::Call { talk: c.can_talk && !c.joining, hang_up },
        }
    }

    /// Who is on the phone, and how it goes.
    fn call_words(&self) -> (String, String) {
        let c = &self.call;
        let who = match &self.caller {
            Some((who, _)) if c.state != CallState::None => who.clone(),
            _ => "Phone call".into(),
        };
        let time = c.since.map_or(0, |t| t.elapsed().as_secs());
        let time = format!("{}:{:02}", time / 60, time % 60);
        let how = match c.state {
            CallState::None => String::new(),
            CallState::Ringing => "Incoming call".into(),
            CallState::AppRinging => "Answer it on the screen".into(),
            _ if c.joining => "Joining…".into(),
            _ if c.muted => format!("Muted · {time}"),
            _ if c.talking => format!("Talking here · {time}"),
            // There is no room for more next to "Talk here".
            _ if matches!(self.strip(), Strip::Call { talk: true, .. }) => "On the phone".into(),
            _ => format!("On the phone · {time}"),
        };
        (who, how)
    }

    fn refresh_call(&mut self) {
        self.layout.strip = self.strip();
        if self.call.since.is_some() {
            unsafe { SetTimer(Some(self.hwnd), TIMER_CALL, 1000, None) };
        }
        self.refresh_hover();
        self.paint_bar();
        self.update_bar();
    }

    fn call_changed(&mut self, state: CallState, can_talk: bool) {
        let before = std::mem::replace(&mut self.call.state, state);
        self.call.can_talk = can_talk;
        let rings = |s| matches!(s, CallState::Ringing | CallState::AppRinging);
        if before == state {
            return;
        }
        if rings(before) {
            self.flash(false);
        }
        if state == CallState::None {
            self.call = Call::default();
            self.caller = None;
        } else if rings(state) {
            // The phone's notification names the caller. It may come before this or after it.
            if before == CallState::None && self.caller.as_ref().is_some_and(|c| c.1.elapsed().as_secs() > 15) {
                self.caller = None;
            }
            unsafe { SetTimer(Some(self.hwnd), TIMER_RING, 900, None) };
        } else {
            self.call.since.get_or_insert_with(Instant::now);
            if self.call.joining {
                if let (Some(l), true) = (&self.link, can_talk) {
                    l.talk(true);
                } else {
                    self.call.joining = false;
                    self.show_toast("Answered. Talk on the phone".into());
                }
            }
        }
        self.refresh_call();
    }

    /// Makes the taskbar button blink until the window is in front.
    fn flash(&self, on: bool) {
        unsafe {
            let _ = FlashWindowEx(&FLASHWINFO {
                cbSize: size_of::<FLASHWINFO>() as u32,
                hwnd: self.hwnd,
                dwFlags: if on { FLASHW_TRAY | FLASHW_TIMERNOFG } else { FLASHW_STOP },
                ..Default::default()
            });
        }
    }

    fn talking_changed(&mut self, on: bool) {
        let c = &mut self.call;
        let refused = !on && std::mem::take(&mut c.joining);
        c.joining = false;
        c.talking = on;
        c.muted = false;
        if refused {
            c.can_talk = false;
            self.show_toast("This phone keeps calls to itself".into());
        }
        self.refresh_call();
    }

    fn call_button(&mut self, hit: Hit) {
        let Some(link) = &self.link else { return };
        match hit {
            Hit::Answer => {
                link.answer();
                self.call.joining = true;
            }
            Hit::HangUp => link.hang_up(),
            Hit::Talk => {
                link.talk(true);
                self.call.joining = true;
            }
            Hit::HandBack => link.talk(false),
            Hit::Mute => {
                self.call.muted = !self.call.muted;
                link.mute(self.call.muted);
            }
            _ => {}
        }
        self.refresh_call();
    }

    // ---- Notifications ----

    fn in_front(&self) -> bool {
        unsafe { GetForegroundWindow() == self.hwnd && !IsIconic(self.hwnd).as_bool() }
    }

    fn notice(&mut self, n: Notice) {
        if n.call && !n.title.is_empty() {
            self.caller = Some((n.title.clone(), Instant::now()));
            if self.call.state != CallState::None {
                self.refresh_call();
            }
        }
        // The link reports calls itself. What the window already shows needs no second message.
        if n.call && self.link.is_some() || self.in_front() || !self.cfg.notices {
            return;
        }
        if let (Some(l), false) = (&self.link, self.apps.contains_key(&n.package)) {
            l.describe(&n.package);
        }
        self.waiting.push(n);
        unsafe { SetTimer(Some(self.hwnd), TIMER_NOTICE, 1500, None) };
        self.show_waiting(self.link.is_none());
    }

    /// Shows the notifications whose app is known by now, or all of them.
    fn show_waiting(&mut self, all: bool) {
        let (ready, waiting): (Vec<_>, Vec<_>) =
            std::mem::take(&mut self.waiting).into_iter().partition(|n| all || self.apps.contains_key(&n.package));
        self.waiting = waiting;
        for n in ready {
            let known = self.apps.get(&n.package).filter(|a| !a.name.is_empty());
            let last_part = n.package.rsplit('.').next().unwrap_or_default();
            let app = known.map_or(last_part, |a| a.name.as_str());
            // Windows has room for 63 characters.
            let mut title: String = n.title.chars().take(42).collect();
            if title.len() < n.title.len() {
                title += "…";
            }
            let title = if title.is_empty() || title == app { app.to_string() } else { format!("{title} · {app}") };
            let icon = known.map_or(&[][..], |a| &a.icon);
            self.bell.show(app_icon(), &title, &n.text, icon);
            self.noticed = Some(n.package);
        }
    }

    fn announce_call(&mut self) {
        if !matches!(self.call.state, CallState::Ringing | CallState::AppRinging) || self.in_front() || !self.cfg.notices {
            return;
        }
        let who = self.call_words().0;
        let text = if self.call.state == CallState::Ringing { "Incoming call. Click to answer on this PC." } else { "Incoming call" };
        self.bell.show(app_icon(), &who, text, &[]);
        self.noticed = None;
        // Calls are worth noticing even while Windows keeps notifications to itself ("Do not disturb").
        self.flash(true);
    }

    /// Someone clicked a notification.
    fn open_noticed(&mut self) {
        if let (Some(package), None) = (self.noticed.take(), &self.card) {
            self.tell(Msg::StartApp(package));
        }
    }

    // ---- Files on the phone ----

    fn files_shown(&self) -> bool {
        self.card.as_ref().is_some_and(|c| c.files)
    }

    fn about_files(&self) -> String {
        match (&self.saving, &self.files) {
            (Some(s), _) => s.text.clone(),
            (None, Some(p)) if p.chosen.is_empty() && !self.saved.1.is_empty() => self.saved.1.clone(),
            (None, Some(p)) => p.summary(),
            _ => String::new(),
        }
    }

    fn show_files(&mut self, on: bool) {
        self.cancel_touch();
        self.end_zoom();
        self.saved = Default::default();
        self.files = (on && self.video.is_some()).then(|| Panel::new(self.list_id, self.layout.card_area()));
        if self.files.is_some() {
            self.browse(View::Recent);
        }
        self.refresh_card();
    }

    fn browse(&mut self, view: View) {
        let (Some(p), Some(s)) = (&mut self.files, &self.session) else { return };
        p.go(view.clone());
        self.list_id = p.id;
        files::load(s.device.serial.clone(), view, p.id, self.mail);
        self.refresh_files();
    }

    /// After a change to the list: paints it, and asks for the pictures now in sight.
    fn refresh_files(&mut self) {
        if let (Some(p), Some(l)) = (&mut self.files, &self.link) {
            for (number, path) in p.wanted() {
                l.thumbnail(number, &path);
            }
        }
        let old = self.card.clone();
        self.refresh_card();
        if old == self.card {
            self.paint_body(); // otherwise that is done
        }
    }

    fn leave_folder(&mut self) {
        match self.files.as_ref().and_then(Panel::up) {
            Some(up) => self.browse(up),
            None => self.show_files(false),
        }
    }

    fn click_file(&mut self, x: i32, y: i32) {
        let at = self.layout.card_point(x, y);
        let Some(p) = &mut self.files else { return };
        match p.at(at.0, at.1) {
            Some(Spot::Recent) => self.browse(View::Recent),
            Some(Spot::Folders) => self.browse(View::Folder(files::STORAGE.into())),
            Some(Spot::Up) => self.leave_folder(),
            Some(Spot::Slider) => {
                p.sliding = true;
                p.slide(at.1);
                self.refresh_files();
            }
            Some(Spot::Row(i)) if p.list()[i].kind == Kind::Folder => {
                let path = p.list()[i].path.clone();
                self.browse(View::Folder(path));
            }
            Some(Spot::Row(i)) => {
                p.choose(i);
                self.saved = Default::default();
                self.refresh_files();
            }
            None => {}
        }
    }

    fn hover_file(&mut self, x: i32, y: i32) {
        let at = self.layout.card_point(x, y);
        let over = self.hover == Hit::Screen;
        let Some(p) = &mut self.files else { return };
        if p.sliding {
            p.slide(at.1);
            return self.refresh_files();
        }
        let spot = if over { p.at(at.0, at.1) } else { None };
        if std::mem::replace(&mut p.hover, spot) != spot {
            self.paint_body();
        }
    }

    fn save_files(&mut self) {
        let (Some(p), Some(s), None) = (&self.files, &self.session, &self.saving) else { return };
        let picked = p.picked();
        if !picked.is_empty() {
            self.saved = Default::default();
            self.saving = Some(files::save(s.device.serial.clone(), picked, folder(&FOLDERID_Downloads, "Downloads"), self.mail));
            self.refresh_card();
            self.paint_body();
        }
    }

    /// Keys while the list is shown. Returns true if the key was used.
    fn files_key(&mut self, vk: u16, ctrl: bool) -> bool {
        let Some(p) = &mut self.files else { return false };
        match VIRTUAL_KEY(vk) {
            VK_ESCAPE => self.show_files(false),
            VK_BACK => self.leave_folder(),
            VK_RETURN => self.save_files(),
            VK_A if ctrl => {
                p.choose_all();
                self.saved = Default::default();
                self.refresh_files();
            }
            VK_UP | VK_DOWN | VK_PRIOR | VK_NEXT | VK_HOME | VK_END if !ctrl => {
                match VIRTUAL_KEY(vk) {
                    VK_UP => p.scroll_rows(-1.0),
                    VK_DOWN => p.scroll_rows(1.0),
                    VK_PRIOR => p.scroll_pages(-0.9),
                    VK_NEXT => p.scroll_pages(0.9),
                    VK_HOME => p.scroll_pages(-1e6),
                    _ => p.scroll_pages(1e6),
                };
                self.refresh_files();
            }
            _ => return false,
        }
        true
    }

    // ---- Phone input ----

    fn tell(&self, m: Msg) {
        if let (Some(s), Some(_)) = (&self.session, self.video) {
            s.send(m);
        }
    }

    fn key(&self, action: u8, keycode: u32, repeat: u32, meta: u32) {
        self.tell(Msg::Key { action, keycode, repeat, meta });
    }

    fn tap_key(&self, keycode: u32, meta: u32) {
        self.key(ACTION_DOWN, keycode, 0, meta);
        self.key(ACTION_UP, keycode, 0, meta);
    }

    fn back(&self) {
        self.tell(Msg::BackOrScreenOn { action: ACTION_DOWN });
        self.tell(Msg::BackOrScreenOn { action: ACTION_UP });
    }

    fn position(&self, (x, y): (i32, i32)) -> Position {
        let (width, height) = self.video.unwrap_or(self.layout.video);
        Position { x, y, width: width as u16, height: height as u16 }
    }

    fn touch(&self, action: u8, pointer: u64, at: (i32, i32)) {
        let up = action == ACTION_UP;
        self.tell(Msg::Touch {
            action,
            pointer,
            pos: self.position(at),
            pressure: if up { 0.0 } else { 1.0 },
            action_button: if action == ACTION_MOVE { 0 } else { BUTTON_PRIMARY },
            buttons: if up { 0 } else { BUTTON_PRIMARY },
        });
    }

    /// Turns the phone's picture sideways or back.
    fn rotate(&mut self) {
        let (Some(s), Some((w, h))) = (&self.session, self.video) else { return };
        if let Some(mut t) = self.turn.take() {
            // The second time undoes the first, and then the phone's own setting applies again.
            t.ask(!t.wide);
            self.turning = None;
            return;
        }
        let wide = w <= h;
        self.turn = Some(Turn::start(s.device.serial.clone(), wide));
        self.turning = Some((wide, false));
        unsafe { SetTimer(Some(self.hwnd), TIMER_TURN, 1200, None) };
    }

    /// Some time after asking the phone to turn: did it?
    fn check_turn(&mut self) {
        match self.turning.take() {
            Some((wide, false)) => {
                self.tell(Msg::Rotate); // another way to ask, for phones that protect the setting
                self.turning = Some((wide, true));
                unsafe { SetTimer(Some(self.hwnd), TIMER_TURN, 900, None) };
            }
            Some((true, true)) => self.show_toast("This app stays upright. Others will turn.".into()),
            Some((false, true)) => self.show_toast("This app stays sideways. Others will turn.".into()),
            None => {}
        }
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
            self.lift(p);
        }
    }

    fn lift(&self, p: Pinch) {
        let (w, h) = self.video.unwrap_or(self.layout.video);
        self.touch(ACTION_UP, POINTER_VIRTUAL_FINGER, p.finger(-1.0, (w as f32, h as f32)));
        self.touch(ACTION_UP, POINTER_FINGER, p.finger(1.0, (w as f32, h as f32)));
    }

    /// Makes text copied on the PC available on the phone.
    fn sync_clipboard(&mut self) {
        let seq = clipboard::sequence();
        if self.video.is_none() || seq == self.clip_seq {
            return;
        }
        self.clip_seq = seq;
        if !clipboard::is_private(self.hwnd) {
            if let Some(text) = clipboard::get(self.hwnd) {
                self.tell(Msg::SetClipboard { sequence: 0, paste: false, text });
            }
        }
    }

    /// Text goes where the cursor is on the phone. Files and pictures go to its Downloads.
    fn paste(&mut self) {
        self.clip_seq = clipboard::sequence();
        let files = clipboard::files(self.hwnd);
        if !files.is_empty() {
            self.send(files);
        } else if let Some(text) = clipboard::get(self.hwnd) {
            self.tell(Msg::SetClipboard { sequence: 0, paste: true, text });
        } else if let (Some(s), Some(_)) = (&self.session, self.video) {
            if clipboard::has_picture() {
                let name = format!("Picture {}.png", timestamp());
                send_picture(s.device.serial.clone(), name, s.sender(), self.mail);
                self.show_toast("Sending the copied picture…".into());
            }
        }
    }

    fn send(&mut self, files: Vec<PathBuf>) {
        match (&self.session, self.video) {
            (Some(s), Some(_)) => {
                send_files(s.device.serial.clone(), files, s.sender(), self.mail);
                self.show_toast("Sending…".into());
            }
            _ => self.show_toast("Connect a phone first".into()),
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
        if self.files_shown() && !alt && self.files_key(vk, ctrl) {
            return true;
        }
        if self.full && vk == VK_ESCAPE.0 || vk == VK_F11.0 || alt && vk == VK_RETURN.0 {
            if repeat == 0 {
                self.set_full(!self.full);
            }
            return true;
        }
        if vk == VK_F10.0 || vk == VK_APPS.0 {
            self.open_menu(None);
            return true;
        }
        // While a message covers the phone's screen, nobody can see what a key would do there.
        let covered = self.card.is_some();
        if ctrl && !alt {
            self.paste_typed();
            match vk {
                0x30 | 0x60 => self.resize_by(0.0),
                0xBB | 0x6B => self.resize_by(1.08),
                0xBD | 0x6D => self.resize_by(1.0 / 1.08),
                0x53 if shift => self.command(M_SCREENSHOT),
                0x4F if shift => self.command(M_SEND),
                0x46 if shift => self.command(M_FILES),
                _ if covered => return false,
                0x31 => self.tap_key(keymap::HOME, 0),
                0x32 => self.tap_key(keymap::APP_SWITCH, 0),
                0x33 => self.tell(Msg::ExpandNotifications),
                0x26 => self.tap_key(keymap::VOLUME_UP, 0),
                0x28 => self.tap_key(keymap::VOLUME_DOWN, 0),
                0x43 => self.tell(Msg::GetClipboard { copy_key: COPY_KEY_COPY }),
                0x58 => self.tell(Msg::GetClipboard { copy_key: COPY_KEY_CUT }),
                0x56 => self.paste(),
                0x52 if shift => self.command(M_ROTATE),
                _ => {
                    let Some(code) = keymap::shortcut(vk) else { return false };
                    self.tap_key(code, keymap::META_CTRL | if shift { keymap::META_SHIFT } else { 0 });
                }
            }
            return true;
        }
        if covered {
            return false;
        }
        if vk == VK_ESCAPE.0 {
            self.back();
            return true;
        }
        if let (Some(code), false) = (keymap::special(vk), alt) {
            self.paste_typed();
            if !self.held.contains(&code) {
                self.held.push(code);
            }
            self.key(ACTION_DOWN, code, repeat, if shift { keymap::META_SHIFT } else { 0 });
            return true;
        }
        false
    }

    /// Every key that went down on the phone comes up again, whatever else is pressed by then.
    fn key_up(&mut self, code: u32) {
        if let Some(i) = self.held.iter().position(|c| *c == code) {
            self.held.swap_remove(i);
            self.key(ACTION_UP, code, 0, 0);
        }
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
        if c.is_control() || self.card.is_some() {
            return;
        }
        if (c as u32) < 0x250 && self.typed.is_empty() {
            self.tell(Msg::Text(c.into()));
        } else {
            self.type_by_pasting(c);
        }
    }

    /// Android can't "type" other scripts or emoji as key presses, but it can paste them. Whole words and many
    /// emoji arrive as several characters at once. They are pasted together: apps read the clipboard a moment
    /// later, and would find only the last piece there.
    fn type_by_pasting(&mut self, c: char) {
        self.typed.push(c);
        unsafe { SetTimer(Some(self.hwnd), TIMER_TYPED, 15, None) };
    }

    fn paste_typed(&mut self) {
        let text = std::mem::take(&mut self.typed);
        if !text.is_empty() {
            self.tell(Msg::SetClipboard { sequence: 0, paste: true, text });
        }
    }

    // ---- Menu ----

    fn menu_rows(&self) -> Vec<Row> {
        let live = self.video.is_some();
        let entry = |id: usize, icon: &'static str, label: &str, hint: &str, enabled: bool| Entry {
            id,
            icon,
            label: label.into(),
            hint: hint.into(),
            enabled,
        };
        let (full, name) = if self.full { ("\u{E73F}", "Window") } else { ("\u{E740}", "Full screen") };
        let mut rows = vec![
            Row::Tiles(vec![
                entry(M_FULL, full, name, "", true),
                entry(M_ROTATE, "\u{E7AD}", "Rotate", "", live),
                entry(M_SCREENSHOT, "\u{E722}", "Screenshot", "", live),
                entry(M_SEND, "\u{E724}", "Send files", "", live),
            ]),
            Row::Line,
            Row::Entry(entry(M_FILES, "\u{E896}", "Get files from the phone", "", live)),
            Row::Entry(entry(M_NOTIFICATIONS, "\u{EA8F}", "Notifications", "Ctrl 3", live)),
            Row::Entry(entry(M_QUICK_SETTINGS, "\u{E713}", "Quick settings", "", live)),
            Row::Entry(entry(M_DOWNLOADS, "\u{F12B}", "Phone's Downloads", "", live)),
        ];
        if live && clipboard::get(self.hwnd).and_then(|t| web_link(&t)).is_some() {
            rows.push(Row::Entry(entry(M_LINK, "\u{E71B}", "Open copied link on phone", "", true)));
        }
        if live && !self.layout.has_keys() {
            rows.push(Row::Entry(entry(M_POWER, "\u{E7E8}", "Phone's power button", "", true)));
        }
        let quality = QUALITIES.iter().position(|(q, _)| *q == self.cfg.quality).unwrap_or(1);
        let qualities = QUALITIES.iter().enumerate().map(|(i, (_, name))| (M_QUALITY + i, *name)).collect();
        rows.extend([
            Row::Line,
            Row::Choice(entry(0, "\u{E7F4}", "Picture", "", true), qualities, M_QUALITY + quality),
            Row::Switch(entry(M_AUDIO, "\u{E767}", "Phone sound on this PC", "", true), self.cfg.audio),
            Row::Switch(entry(M_NOTICES, "\u{E91C}", "Notifications on this PC", "", true), self.cfg.notices),
            Row::Switch(entry(M_SCREEN_OFF, "\u{E708}", "Keep phone's screen dark", "", true), self.cfg.screen_off),
            Row::Switch(entry(M_TOPMOST, "\u{E718}", "Keep window on top", "", true), self.cfg.topmost),
            Row::Line,
        ]);
        let ready: Vec<_> = self.devices.iter().enumerate().filter(|(_, d)| d.ready()).collect();
        if ready.len() > 1 {
            for (i, d) in ready {
                let current = self.session.as_ref().is_some_and(|s| s.device.serial == d.serial);
                let icon = if current { "\u{E73E}" } else { "\u{E8EA}" };
                let how = if d.wireless() { "Wi-Fi" } else { "USB" };
                rows.push(Row::Entry(entry(M_DEVICE + i, icon, &d.name(), how, !current)));
            }
        }
        if live && self.session.as_ref().is_some_and(|s| !s.device.wireless()) {
            rows.push(Row::Entry(entry(M_WIRELESS, "\u{E701}", "Switch to Wi-Fi", "", true)));
        }
        rows.push(Row::Entry(entry(M_PAIR, "\u{E710}", "Pair a phone over Wi-Fi", "", self.adb_ready)));
        rows.push(Row::Entry(if self.session.is_some() {
            entry(M_DISCONNECT, "\u{E8CD}", "Disconnect", "", true)
        } else {
            entry(M_RECONNECT, "\u{E703}", "Connect", "", self.devices.iter().any(Device::ready))
        }));
        let version = format!("Kagami {}", update::short(&update::current()));
        rows.extend([
            Row::Line,
            Row::Switch(entry(M_UPDATES, "\u{E777}", "Tell me about new versions", "", true), self.cfg.updates),
            Row::Entry(entry(M_HELP, "\u{E765}", "Shortcuts", "", true)),
            Row::Entry(entry(M_QUIT, "\u{E711}", "Quit", &version, true)),
        ]);
        rows
    }

    /// Opens the menu under the three dots, or at a point on the screen.
    fn open_menu(&mut self, at: Option<(i32, i32)>) {
        self.close_menu();
        self.cancel_touch();
        let (r, l) = (self.window_rect(), self.layout);
        let under = (r.left + l.bar.x + l.bar.w, r.top + l.bar.y + l.bar.h + (6.0 * l.scale) as i32);
        let made = unsafe {
            let _ = SetForegroundWindow(self.hwnd);
            let style = WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            CreateWindowExW(style, MENU_CLASS, None, WS_POPUP, 0, 0, 8, 8, Some(self.hwnd), None, None, None)
        };
        let popup = made.and_then(|hwnd| Ok((hwnd, self.gfx.lock().unwrap().popup(hwnd)?)));
        match popup {
            Ok((hwnd, popup)) => {
                let menu = Menu::new(self.menu_rows());
                self.menu = Some(OpenMenu { hwnd, popup, menu, scale: 1.0, corner: at.unwrap_or(under), right: at.is_none() });
                self.place_menu();
                unsafe {
                    let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                }
            }
            Err(e) => self.check(Err(e)),
        }
        self.update_bar();
    }

    fn close_menu(&mut self) {
        if let Some(m) = self.menu.take() {
            drop(m.popup);
            unsafe {
                let _ = DestroyWindow(m.hwnd);
            }
            self.refresh_hover();
            self.update_bar();
        }
    }

    /// Sizes the menu to its contents, keeps it on the monitor, and paints it.
    fn place_menu(&mut self) {
        let (info, scale) = (self.monitor(), self.layout.scale);
        let area = if self.full { info.rcMonitor } else { info.rcWork };
        let Some(m) = &mut self.menu else { return };
        let gap = (8.0 * scale) as i32;
        let room = (area.bottom - area.top - 2 * gap) as f32;
        m.scale = scale.min(room / m.menu.height);
        let px = |v: f32| (v * m.scale).ceil() as i32;
        let (w, h, margin) = (px(menu::WIDTH), px(m.menu.height), px(menu::MARGIN));
        let x = if m.right { m.corner.0 - w } else { m.corner.0 };
        let x = x.min(area.right - gap - w).max(area.left + gap);
        let y = m.corner.1.min(area.bottom - gap - h).max(area.top + gap);
        let size = (w + 2 * margin, h + 2 * margin);
        unsafe {
            let flags = SWP_NOZORDER | SWP_NOACTIVATE;
            let _ = SetWindowPos(m.hwnd, None, x - margin, y - margin, size.0, size.1, flags);
        }
        self.paint_menu();
    }

    fn paint_menu(&mut self) {
        let Some(m) = &mut self.menu else { return };
        let px = |v: f32| (v * m.scale).ceil() as u32;
        let size = (px(menu::WIDTH) + 2 * px(menu::MARGIN), px(m.menu.height) + 2 * px(menu::MARGIN));
        let (menu, popup) = (&m.menu, &mut m.popup);
        let r = self.gfx.lock().unwrap().paint_popup(popup, size, m.scale, |dc, dw| menu::paint(dc, dw, menu));
        self.check(r);
    }

    /// Keeps an open menu true to what it shows.
    fn sync_menu(&mut self) {
        if self.menu.is_none() {
            return;
        }
        let rows = self.menu_rows();
        let Some(m) = self.menu.as_mut().filter(|m| m.menu.rows != rows) else { return };
        let hover = m.menu.hover;
        m.menu = Menu::new(rows);
        m.menu.hover = hover.filter(|i| *i < m.menu.spots.len());
        self.place_menu();
    }

    fn pick(&mut self, spot: usize) {
        let Some(spot) = self.menu.as_ref().and_then(|m| m.menu.spots.get(spot)).cloned() else { return };
        if !spot.enabled {
            return;
        }
        if !spot.stays {
            self.close_menu();
        }
        self.command(spot.id);
        self.sync_menu();
    }

    fn menu_key(&mut self, vk: u16) {
        let Some(m) = &mut self.menu else { return };
        match VIRTUAL_KEY(vk) {
            VK_DOWN | VK_RIGHT | VK_TAB => m.menu.step(true),
            VK_UP | VK_LEFT => m.menu.step(false),
            VK_RETURN | VK_SPACE => {
                if let Some(i) = m.menu.hover {
                    self.pick(i);
                }
                return;
            }
            VK_ESCAPE | VK_F10 | VK_APPS => return self.close_menu(),
            _ => return,
        }
        self.paint_menu();
    }

    /// Messages of the menu's own window.
    fn handle_menu(&mut self, msg: u32, _: WPARAM, lp: LPARAM) -> Reply {
        let Some(m) = &mut self.menu else { return Reply::Default };
        let to = |v: isize| v as i16 as f32 / m.scale - menu::MARGIN;
        let over = m.menu.at(to(lp.0), to(lp.0 >> 16));
        match msg {
            WM_MOUSEACTIVATE => return Reply::Done(MA_NOACTIVATE as isize),
            WM_PAINT => unsafe {
                let _ = ValidateRect(Some(m.hwnd), None);
            },
            WM_ERASEBKGND => return Reply::Done(1),
            WM_MOUSEMOVE | WM_MOUSELEAVE => {
                let now = if msg == WM_MOUSEMOVE { over } else { None };
                if msg == WM_MOUSEMOVE {
                    track_leave(m.hwnd, TME_LEAVE);
                }
                if m.menu.hover != now {
                    m.menu.hover = now;
                    self.paint_menu();
                }
            }
            WM_LBUTTONUP => {
                if let Some(i) = over {
                    self.pick(i);
                }
            }
            _ => return Reply::Default,
        }
        Reply::Done(0)
    }

    fn command(&mut self, id: usize) {
        match id {
            M_SCREENSHOT => {
                if let (Some(s), Some(_)) = (&self.session, self.video) {
                    let name = format!("Phone {}.png", timestamp());
                    screenshot(s.device.serial.clone(), folder(&FOLDERID_Pictures, "Pictures").join("Kagami"), name, self.mail);
                }
            }
            M_NOTIFICATIONS => self.tell(Msg::ExpandNotifications),
            M_QUICK_SETTINGS => self.tell(Msg::ExpandSettings),
            M_SEND => self.post(WM_PICK, 0),
            M_LINK | M_DOWNLOADS => {
                let link = clipboard::get(self.hwnd).and_then(|t| web_link(&t)).filter(|_| id == M_LINK);
                if let (Some(s), true) = (&self.session, id == M_DOWNLOADS || link.is_some()) {
                    show_on_phone(s.device.serial.clone(), link, self.mail);
                }
            }
            M_FILES => {
                if self.video.is_none() {
                    self.show_toast("Connect a phone first".into());
                }
                self.show_files(true);
            }
            M_NOTICES => {
                self.cfg.notices = !self.cfg.notices;
                self.start_link();
            }
            M_ROTATE => self.rotate(),
            M_FULL => self.set_full(!self.full),
            M_POWER => self.tap_key(keymap::POWER, 0),
            M_SCREEN_OFF => {
                self.cfg.screen_off = !self.cfg.screen_off;
                self.screen_dark = self.cfg.screen_off;
                self.tell(Msg::SetDisplayPower(!self.screen_dark));
            }
            M_AUDIO => {
                self.cfg.audio = !self.cfg.audio;
                self.restart();
            }
            M_TOPMOST => {
                self.cfg.topmost = !self.cfg.topmost;
                self.apply_topmost();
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
                self.turn = None;
                self.unlink();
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
                    self.paused_by_user = false;
                    self.chosen = Some(d.serial.clone());
                    self.forgive();
                    self.connect(d);
                    self.refresh_card();
                }
            }
            _ if (M_QUALITY..M_QUALITY + QUALITIES.len()).contains(&id) => {
                self.cfg.quality = QUALITIES[id - M_QUALITY].0;
                self.eased = None;
                (self.cfg.careful, self.strikes) = (0, 0); // the user wants it, so try it
                self.restart();
            }
            _ => return,
        }
        self.cfg.save();
    }

    fn reconnect(&mut self) {
        self.paused_by_user = false;
        self.eased = None;
        self.forgive();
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

    fn release(&mut self, over: Hit) {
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
            Hit::Full => self.command(M_FULL),
            Hit::Send => self.command(M_SEND),
            Hit::Rotate => self.command(M_ROTATE),
            Hit::Back => self.back(),
            Hit::Home => self.tap_key(keymap::HOME, 0),
            Hit::Recents => self.tap_key(keymap::APP_SWITCH, 0),
            Hit::Menu => self.open_menu(None),
            Hit::Primary | Hit::Secondary => self.card_button(hit),
            Hit::Answer | Hit::HangUp | Hit::Talk | Hit::Mute | Hit::HandBack => self.call_button(hit),
            _ => {}
        }
    }

    fn card_button(&mut self, hit: Hit) {
        let Some(card) = &self.card else { return };
        let offered = if hit == Hit::Primary { &card.primary } else { &card.secondary };
        if offered.is_none() || hit == Hit::Primary && card.off {
            return;
        }
        if card.files {
            return match hit {
                Hit::Primary if self.saved.0.is_empty() => self.save_files(),
                Hit::Primary => notify::show_in_folder(&self.saved.0),
                _ if self.saving.take().is_some() => {
                    self.saved.1 = "Stopped".into();
                    self.refresh_card();
                    self.paint_body();
                }
                _ => self.show_files(false),
            };
        }
        let setting_up = !card.steps.is_empty();
        if self.update_shown() {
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
        if self.menu.is_some() {
            match msg {
                WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN | WM_NCLBUTTONDOWN | WM_NCRBUTTONDOWN
                | WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                    self.close_menu();
                    return Reply::Done(0);
                }
                WM_KEYDOWN | WM_SYSKEYDOWN => {
                    self.menu_key(wp.0 as u16);
                    return Reply::Done(0);
                }
                WM_CHAR => return Reply::Done(0),
                WM_ACTIVATE if wp.0 as u32 & 0xffff == WA_INACTIVE => self.close_menu(),
                WM_MOVE | WM_SIZE | WM_CLOSE => self.close_menu(),
                _ => {}
            }
        }
        match msg {
            WM_EVENT => {
                self.events();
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
                Reply::Done(match self.layout.hit(px - r.left, py - r.top) {
                    _ if self.full => HTCLIENT as isize,
                    Hit::Bezel | Hit::Bar => HTCAPTION as isize,
                    _ => HTCLIENT as isize,
                })
            }
            WM_SETCURSOR if self.pointer_hidden => {
                unsafe { SetCursor(None) };
                Reply::Done(1)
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
                track_leave(self.hwnd, TME_LEAVE);
                if std::mem::replace(&mut self.last_mouse, (px, py)) != (px, py) {
                    self.show_pointer();
                }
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
                    self.set_hover(self.layout.hit(px, py));
                    if self.files_shown() {
                        self.hover_file(px, py);
                    }
                }
                Reply::Done(0)
            }
            WM_NCMOUSEMOVE => {
                track_leave(self.hwnd, TME_LEAVE | TME_NONCLIENT);
                let r = self.window_rect();
                self.set_hover(self.layout.hit(px - r.left, py - r.top));
                Reply::Default
            }
            WM_MOUSELEAVE | WM_NCMOUSELEAVE => {
                self.refresh_hover();
                if self.files_shown() && self.hover != Hit::Screen {
                    self.hover_file(-1, -1);
                }
                Reply::Done(0)
            }
            WM_LBUTTONDOWN => {
                unsafe { SetCapture(self.hwnd) };
                self.end_zoom();
                let hit = self.layout.hit(px, py);
                if hit == Hit::Screen {
                    if self.video.is_some() && self.card.is_none() {
                        self.touching = true;
                        self.last_touch = self.layout.to_video(px, py);
                        self.touch(ACTION_DOWN, POINTER_FINGER, self.last_touch);
                    } else if self.files_shown() {
                        self.click_file(px, py);
                    }
                } else {
                    self.press(hit);
                }
                Reply::Done(0)
            }
            WM_LBUTTONUP => {
                if self.touching {
                    self.last_touch = self.layout.to_video(px, py);
                    self.cancel_touch();
                } else if self.files.as_mut().is_some_and(|p| std::mem::take(&mut p.sliding)) {
                    self.paint_body();
                } else {
                    self.release(self.layout.hit(px, py));
                }
                unsafe {
                    let _ = ReleaseCapture();
                }
                Reply::Done(0)
            }
            WM_CAPTURECHANGED => {
                self.cancel_touch();
                if let Some(p) = &mut self.files {
                    p.sliding = false;
                }
                if self.pressed != Hit::Nothing {
                    self.release(Hit::Nothing);
                }
                Reply::Done(0)
            }
            WM_RBUTTONUP | WM_NCRBUTTONUP if msg == WM_NCRBUTTONUP || self.hover_on_bar().is_some() => {
                self.open_menu(Some(mouse()));
                Reply::Done(0)
            }
            WM_NCLBUTTONDBLCLK => {
                self.set_full(true);
                Reply::Done(0)
            }
            WM_RBUTTONDOWN | WM_XBUTTONDOWN if self.files_shown() => {
                self.leave_folder();
                Reply::Done(0)
            }
            WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN if self.card.is_some() => Reply::Done(0),
            WM_RBUTTONDOWN if self.layout.hit(px, py) == Hit::Screen => {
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
                        self.tell(Msg::Scroll { pos: self.position(at), h, v });
                    }
                } else if self.files_shown() && msg == WM_MOUSEWHEEL {
                    let rows = (wp.0 >> 16) as i16 as f32 / -120.0 * 2.0;
                    if self.files.as_mut().is_some_and(|p| p.scroll_rows(rows)) {
                        self.refresh_files();
                    }
                }
                Reply::Done(0)
            }

            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let repeat = if lp.0 & (1 << 30) != 0 { (lp.0 & 0xffff) as u32 } else { 0 };
                if self.key_down(wp.0 as u16, repeat) { Reply::Done(0) } else { Reply::Default }
            }
            WM_KEYUP | WM_SYSKEYUP => {
                if let Some(code) = keymap::special(wp.0 as u16) {
                    self.key_up(code);
                }
                Reply::Default
            }
            WM_KILLFOCUS => {
                while let Some(code) = self.held.last() {
                    self.key_up(*code); // its release goes to another window
                }
                Reply::Default
            }
            // Alt on its own would open the window's hidden menu, and the next letter typed would be lost in it.
            WM_SYSCOMMAND if wp.0 & 0xfff0 == SC_KEYMENU as usize && lp.0 == 0 => Reply::Done(0),
            WM_SYSCHAR if wp.0 as u16 == VK_RETURN.0 => Reply::Done(0), // Alt+Enter was handled; no beep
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
                let drop = HDROP(wp.0 as _);
                self.send(clipboard::file_list(drop));
                unsafe { DragFinish(drop) };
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
                    TIMER_TURN => self.check_turn(),
                    TIMER_EVENTS => self.events(),
                    TIMER_TYPED => self.paste_typed(),
                    TIMER_LINK => self.start_link(),
                    TIMER_CALL if self.call.since.is_some() => {
                        unsafe { SetTimer(Some(self.hwnd), TIMER_CALL, 1000, None) };
                        self.paint_bar();
                    }
                    TIMER_RING => self.announce_call(),
                    TIMER_NOTICE => self.show_waiting(true),
                    TIMER_CURSOR if self.full => {
                        if self.menu.is_none() && !self.touching && self.hover_on_bar().is_none() {
                            self.pointer_hidden = true;
                            unsafe { SetCursor(None) };
                        } else {
                            self.show_pointer();
                        }
                    }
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
                let away = wp.0 as u32 == SIZE_MINIMIZED;
                let was_away = std::mem::replace(&mut self.gfx.lock().unwrap().paused, away);
                if was_away && !away {
                    // Nothing was decoded meanwhile, so the phone has to send a complete picture first.
                    if let Some(s) = &self.session {
                        s.send(Msg::ResetVideo);
                    }
                }
                Reply::Done(0)
            }
            // The app's own moves don't arrive here, so this is the user or Windows.
            WM_MOVE if !unsafe { IsIconic(self.hwnd) }.as_bool() => {
                let (r, m) = (self.window_rect(), self.monitor().rcMonitor);
                if !self.full {
                    self.center = Some(((r.left + r.right) / 2, (r.top + r.bottom) / 2));
                } else if r != m {
                    self.relayout(Keep::Center); // moved to another monitor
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
                self.turn = None;
                self.saving = None;
                self.link = None;
                self.watch = None;
                self.bell = Bell::new(self.hwnd); // takes the icon beside the clock away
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
            Hit::Primary => c.primary.is_some() && !c.off,
            _ => c.secondary.is_some(),
        })
    }

    fn save_position(&mut self) {
        // The next start is with an upright window, so that is the one whose corner counts.
        if let Some((x, y)) = self.center {
            let (w, h) = self.window_for(self.upright(), true).win;
            self.cfg.pos = Some((x - w / 2, y - h / 2));
        }
        self.cfg.save();
    }
}

fn track_leave(hwnd: HWND, flags: TRACKMOUSEEVENT_FLAGS) {
    unsafe {
        let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT {
            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: flags,
            hwndTrack: hwnd,
            dwHoverTime: 0,
        });
    }
}

const MK_CONTROL_BIT: usize = 0x0008;

/// For file names: "2026-01-31 175959".
fn timestamp() -> String {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!("{:04}-{:02}-{:02} {:02}{:02}{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

/// Kagami's own icon.
fn app_icon() -> HICON {
    unsafe {
        let instance = HINSTANCE(GetModuleHandleW(None).unwrap_or_default().0);
        LoadIconW(Some(instance), PCWSTR(1 as _)).unwrap_or_default()
    }
}

/// One of the user's folders. `usual` is its name if Windows doesn't say where it is.
fn folder(id: &windows::core::GUID, usual: &str) -> PathBuf {
    if std::env::var_os("KAGAMI_DATA").is_some() {
        return crate::config::dir(); // keeps test runs out of the user's folders
    }
    unsafe {
        let Ok(p) = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None) else {
            return PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join(usual);
        };
        let path = PathBuf::from(p.to_string().unwrap_or_default());
        CoTaskMemFree(Some(p.0 as _));
        path
    }
}
