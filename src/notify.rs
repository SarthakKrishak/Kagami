//! The phone's notifications: noticing new ones, and showing them through Windows.
//!
//! The phone writes one line to its event log for each notification. Following that log costs nothing while it is
//! quiet. The line doesn't contain the text, which is then asked for once.

use crate::adb::{self, quote};
use crate::session::{spawn, Event, Mailbox};
use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Read};
use std::net::{Shutdown, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use windows::core::{HRESULT, HSTRING, PCWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Notice {
    pub package: String,
    pub title: String,
    pub text: String,
    /// Belongs to a phone call, so the title is the caller.
    pub call: bool,
}

/// Reports new notifications until it is dropped.
pub struct Watch {
    pub serial: String,
    shared: Arc<Shared>,
}

#[derive(Default)]
struct Shared {
    stop: AtomicBool,
    socket: Mutex<Option<TcpStream>>,
}

impl Watch {
    pub fn start(serial: String, mail: Mailbox) -> Watch {
        let shared = Arc::new(Shared::default());
        let watch = Watch { serial: serial.clone(), shared: shared.clone() };
        spawn("notifications", move || {
            let mut seen = HashMap::new();
            while !shared.stop.load(Ordering::Relaxed) {
                if let Err(e) = follow(&serial, &shared, &mut seen, mail) {
                    crate::log!("notifications: {e}");
                }
                for _ in 0..10 {
                    if !shared.stop.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_millis(400));
                    }
                }
            }
        });
        watch
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        if let Some(s) = self.shared.socket.lock().unwrap().take() {
            let _ = s.shutdown(Shutdown::Both);
        }
    }
}

fn follow(serial: &str, shared: &Shared, seen: &mut HashMap<String, (String, String)>, mail: Mailbox) -> io::Result<()> {
    // Only what comes from now on.
    let s = adb::open(
        serial,
        "exec:exec logcat -b events -v raw -T \"$(date '+%m-%d %H:%M:%S.000')\" -s notification_enqueue 2>/dev/null",
    )?;
    *shared.socket.lock().unwrap() = Some(s.try_clone()?);
    let (mut from, mut line) = (BufReader::with_capacity(4 << 10, s), Vec::new());
    while !shared.stop.load(Ordering::Relaxed) && from.by_ref().take(16 << 10).read_until(b'\n', &mut line)? > 0 {
        let posted = parse_posted(&String::from_utf8_lossy(&std::mem::take(&mut line)));
        let Some(p) = posted.filter(Posted::worth_a_look) else { continue };
        // Older phones only have the complete list.
        let ask = format!(
            "[ $(getprop ro.build.version.sdk) -ge 30 ] && cmd notification get {} || dumpsys notification --noredact",
            quote(&p.key)
        );
        let Ok(reply) = adb::exec(serial, &ask) else { continue };
        let Some(record) = parse_record(&String::from_utf8_lossy(&reply), &p.key) else { continue };
        if record.importance < 3 && !p.call || record.title.is_empty() && record.text.is_empty() {
            continue;
        }
        // Apps post the same thing again to change a detail, such as the picture.
        let now = (record.title.clone(), record.text.clone());
        if seen.len() > 300 {
            seen.clear();
        }
        if seen.insert(p.key, now.clone()) == Some(now) && !p.new {
            continue;
        }
        mail.post(Event::Notice(Notice { package: p.package, title: record.title, text: record.text, call: p.call }));
    }
    Ok(())
}

/// One line of the event log.
#[derive(Debug, PartialEq)]
struct Posted {
    key: String,
    package: String,
    /// Rather than a change to one that is already there.
    new: bool,
    call: bool,
    flags: u32,
}

const ONGOING: u32 = 0x2;
const ALERT_ONCE: u32 = 0x8;
const SERVICE: u32 = 0x40;
const SUMMARY: u32 = 0x200;

impl Posted {
    /// Whether a phone would draw attention to this: not to music, downloads and other things that go on for a
    /// while, not to the heading over a group, and not to Android talking about itself.
    fn worth_a_look(&self) -> bool {
        let quiet = self.flags & (ONGOING | SERVICE | SUMMARY) != 0 || !self.new && self.flags & ALERT_ONCE != 0;
        self.call || !quiet && !matches!(self.package.as_str(), "android" | "com.android.systemui")
    }
}

/// "[10123,4567,com.example,7,tag,0,Notification(channel=… flags=0x10 … category=msg vis=PRIVATE),0]". The tag may
/// contain anything, commas included. Newer versions of Android add a number at the end.
fn parse_posted(line: &str) -> Option<Posted> {
    let line = line.trim().strip_prefix('[')?.strip_suffix(']')?;
    let mut start = line.splitn(5, ',');
    let (uid, _, package, id) = (start.next()?, start.next()?, start.next()?, start.next()?);
    let (before, after) = start.next()?.rsplit_once(",Notification(")?;
    let (tag, user) = before.rsplit_once(',')?;
    let (about, end) = after.rsplit_once(')')?;
    let status: u32 = end.trim_start_matches(',').split(',').next()?.parse().ok()?;
    let word = |name: &str| about.split(' ').find_map(|w| w.strip_prefix(name)).unwrap_or("");
    (status < 2).then(|| Posted {
        key: format!("{user}|{package}|{id}|{tag}|{uid}"),
        package: package.into(),
        new: status == 0,
        call: word("category=") == "call",
        flags: parse_flags(word("flags=")),
    })
}

/// "0x62", or on newer phones "ONGOING_EVENT|NO_CLEAR".
fn parse_flags(text: &str) -> u32 {
    if let Some(hex) = text.strip_prefix("0x") {
        return u32::from_str_radix(hex, 16).unwrap_or(0);
    }
    let known = [("ONGOING_EVENT", ONGOING), ("ONLY_ALERT_ONCE", ALERT_ONCE), ("FOREGROUND_SERVICE", SERVICE), ("GROUP_SUMMARY", SUMMARY)];
    text.split('|').filter_map(|w| known.iter().find(|k| k.0 == w)).map(|k| k.1).sum()
}

#[derive(Debug, PartialEq)]
struct Record {
    importance: i32,
    title: String,
    text: String,
}

/// Finds the notification with this key in what the phone prints about its notifications.
fn parse_record(all: &str, key: &str) -> Option<Record> {
    const START: &str = "NotificationRecord(";
    let mut starts: Vec<usize> = all.match_indices(START).map(|m| m.0).collect();
    starts.push(all.len());
    let part = |w: &[usize]| all[w[0]..w[1]].to_string();
    let mark = format!("key={key}");
    let same = |line: &str| line.split_once(&mark).is_some_and(|(_, after)| !after.starts_with(|c: char| c.is_ascii_digit()));
    let record = starts.windows(2).map(part).find(|r| r.lines().next().is_some_and(same))?;
    let importance = record.lines().next()?.split_whitespace().find_map(|w| w.strip_prefix("importance="))?.parse().ok()?;
    let title = extra(&record, "android.title").unwrap_or_default();
    let text = extra(&record, "android.text").or_else(|| extra(&record, "android.bigText")).unwrap_or_default();
    Some(Record { importance, title, text })
}

/// The text of a line such as "    android.title=String (Some text)". The text may have several lines itself; it ends
/// where the next entry or the end of the list follows.
fn extra(record: &str, name: &str) -> Option<String> {
    let list = &record[record.find("extras={")?..];
    let start = list.match_indices(name).find(|(i, _)| {
        list[..*i].trim_end_matches(' ').ends_with('\n') && list[i + name.len()..].starts_with('=')
    })?;
    let (kind, rest) = list[start.0 + name.len() + 1..].split_once(" (")?;
    if kind.contains('\n') {
        return None; // "null"
    }
    let mut end = 0;
    for line in rest.split_inclusive('\n') {
        end += line.len();
        let next = rest[end..].lines().next().unwrap_or("}").trim();
        let entry = next.split_once('=').is_some_and(|(n, _)| !n.is_empty() && n.chars().all(|c| c.is_alphanumeric() || "._-".contains(c)));
        if line.trim_end().ends_with(')') && (next == "}" || entry) {
            break;
        }
    }
    let text = rest[..end].trim_end().strip_suffix(')')?;
    Some(text.split_whitespace().collect::<Vec<_>>().join(" "))
}

// ---- Windows ----

/// The message Windows sends about the icon beside the clock.
pub const WM_TRAY: u32 = WM_APP + 3;

/// What happened there.
#[derive(Debug, PartialEq)]
pub enum Tray {
    Icon,
    Notification,
}

pub fn tray_event(lparam: isize) -> Option<Tray> {
    match lparam as u32 & 0xffff {
        NIN_SELECT | WM_CONTEXTMENU => Some(Tray::Icon),
        NIN_BALLOONUSERCLICK => Some(Tray::Notification),
        _ => None,
    }
}

/// The icon beside the clock, which Windows' notifications belong to. It appears with the first one.
pub struct Bell {
    hwnd: HWND,
    shown: bool,
}

impl Bell {
    pub fn new(hwnd: HWND) -> Bell {
        Bell { hwnd, shown: false }
    }

    fn data(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: self.hwnd, uID: 1, ..Default::default() }
    }

    unsafe fn add(&mut self, icon: HICON) {
        let mut d = self.data();
        d.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
        d.uCallbackMessage = WM_TRAY;
        d.hIcon = icon;
        fill(&mut d.szTip, "Kagami");
        self.shown = Shell_NotifyIconW(NIM_ADD, &d).as_bool();
        d.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        let _ = Shell_NotifyIconW(NIM_SETVERSION, &d);
    }

    /// `icon` is a PNG file's content, or empty.
    pub fn show(&mut self, icon_of_app: HICON, title: &str, text: &str, icon: &[u8]) {
        unsafe {
            if !self.shown {
                self.add(icon_of_app);
            }
            let mut d = self.data();
            d.uFlags = NIF_INFO;
            fill(&mut d.szInfoTitle, title);
            // Without any text, Windows would show nothing.
            fill(&mut d.szInfo, if text.is_empty() { " " } else { text });
            let size = GetSystemMetrics(SM_CXICON);
            let picture = if icon.is_empty() { None } else { CreateIconFromResourceEx(icon, true, 0x0003_0000, size, size, LR_DEFAULTCOLOR).ok() };
            d.dwInfoFlags = NIIF_USER | NIIF_LARGE_ICON | NIIF_RESPECT_QUIET_TIME;
            d.hBalloonIcon = picture.unwrap_or(icon_of_app);
            // The taskbar forgets its icons when Explorer restarts.
            if !Shell_NotifyIconW(NIM_MODIFY, &d).as_bool() {
                self.add(icon_of_app);
                let _ = Shell_NotifyIconW(NIM_MODIFY, &d);
            }
            if let Some(p) = picture {
                let _ = DestroyIcon(p);
            }
        }
    }
}

impl Drop for Bell {
    fn drop(&mut self) {
        if self.shown {
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &self.data());
            }
        }
    }
}

/// Copies as much as fits, without cutting a character in two.
fn fill(to: &mut [u16], text: &str) {
    let mut at = 0;
    for c in text.chars() {
        if at + c.len_utf16() >= to.len() {
            break;
        }
        at += c.encode_utf16(&mut to[at..]).len();
    }
    to[at] = 0;
}

/// Brings up the window that a second start of the app, a notification or the icon stands for.
pub fn to_front(hwnd: HWND) {
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
    }
}

/// How Windows' shell names files and folders.
type Id = *mut std::ffi::c_void;

#[link(name = "shell32")]
extern "system" {
    fn ILCreateFromPathW(path: PCWSTR) -> Id;
    fn ILFree(id: Id);
    fn SHOpenFolderAndSelectItems(folder: Id, count: u32, items: *const Id, flags: u32) -> HRESULT;
}

/// Opens Explorer with these files marked.
pub fn show_in_folder(files: &[std::path::PathBuf]) {
    unsafe {
        let Some(folder) = files.first().and_then(|f| f.parent()) else { return };
        let list = |p: &std::path::Path| ILCreateFromPathW(PCWSTR(HSTRING::from(p).as_ptr()));
        let folder = list(folder);
        let items: Vec<_> = files.iter().map(|f| list(f)).filter(|p| !p.is_null()).collect();
        if !folder.is_null() {
            if let Err(e) = SHOpenFolderAndSelectItems(folder, items.len() as u32, items.as_ptr(), 0).ok() {
                crate::log!("opening the folder: {e}");
            }
        }
        for p in items.into_iter().chain([folder]) {
            ILFree(p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANDROID_11: &str = "NotificationRecord(0x0a1b2c3d: pkg=com.example.chat user=UserHandle{0} id=7 tag=a,b importance=4 \
        key=0|com.example.chat|7|a,b|10123: Notification(channel=messages shortcut=x contentView=null vibrate=null sound=null \
        defaults=0x0 flags=0x10 color=0xff112233 category=msg vis=PRIVATE))\n  uid=10123 userId=0\n  flags=0x10\n  extras={\n\
        \x20   android.title=String (Mum)\n    android.reduced.images=Boolean (true)\n    android.subText=null\n\
        \x20   android.text=SpannableString (Are you\ncoming (today)?\nx = y)\n    android.showWhen=Boolean (true)\n    \
        android.messages=Parcelable[] (1)\n      [0] Bundle[mParcelledData.dataSize=1]\n  }\n  stats=SingleNotificationStats{}\n";

    #[test]
    fn a_line_of_the_event_log() {
        let p = parse_posted("[10123,4567,com.example.chat,7,a,b,0,Notification(channel=messages defaults=0x0 flags=0x10 category=msg vis=PRIVATE),0]\r\n").unwrap();
        assert_eq!((p.key.as_str(), p.package.as_str(), p.new, p.call), ("0|com.example.chat|7|a,b|10123", "com.example.chat", true, false));
        assert!(p.worth_a_look());
        let newer = parse_posted("[1000,1,com.phone,9,null,10,Notification(channel=c flags=ONGOING_EVENT|FOREGROUND_SERVICE category=call actions=2),1,1]").unwrap();
        assert_eq!((newer.key.as_str(), newer.new, newer.flags), ("10|com.phone|9|null|1000", false, ONGOING | SERVICE));
        assert!(newer.worth_a_look(), "calls always are");
        for bad in ["", "[]", "[1,2,3]", "--------- beginning of events", "[1,2,p,3,t,0,Notification(flags=0x0),2]", "[1,2,p,3,t,0,Notification("] {
            assert_eq!(parse_posted(bad), None, "{bad}");
        }
    }

    #[test]
    fn only_what_a_phone_would_point_out() {
        let look = |package: &str, flags: &str, status: u32| {
            parse_posted(&format!("[1,2,{package},3,null,0,Notification(flags={flags} vis=PRIVATE),{status}]")).unwrap().worth_a_look()
        };
        assert!(look("com.a", "0x0", 0) && look("com.a", "0x10", 1) && look("com.a", "AUTO_CANCEL", 0) && look("com.a", "0x8", 0));
        for flags in ["0x2", "0x62", "0x200", "GROUP_SUMMARY|AUTO_CANCEL", "ONGOING_EVENT"] {
            assert!(!look("com.a", flags, 0), "{flags}");
        }
        assert!(!look("com.a", "0x8", 1), "a silent change");
        assert!(!look("android", "0x0", 0));
    }

    #[test]
    fn the_text_of_a_notification() {
        let r = parse_record(ANDROID_11, "0|com.example.chat|7|a,b|10123").unwrap();
        assert_eq!(r, Record { importance: 4, title: "Mum".into(), text: "Are you coming (today)? x = y".into() });
        assert_eq!(parse_record(ANDROID_11, "0|com.example.chat|8|null|10123"), None);
        assert_eq!(parse_record(ANDROID_11, "0|com.example.chat|7|a,b|1012"), None);
        assert_eq!(parse_record("Invalid notification key\n", "x"), None);
        // The complete list, as on older phones: the right one is picked.
        let list = format!("Current Notification Manager state:\n  Notification List:\n    {}    {ANDROID_11}", ANDROID_11.replace("|7|", "|6|").replace("Mum", "Dad"));
        assert_eq!(parse_record(&list, "0|com.example.chat|7|a,b|10123").unwrap().title, "Mum");
        assert_eq!(parse_record(&list, "0|com.example.chat|6|a,b|10123").unwrap().title, "Dad");
        assert_eq!(extra("extras={\n  android.title=null\n  android.text=String (x)\n}", "android.title"), None);
        assert_eq!(extra("extras={\n  android.title=String (cut", "android.title"), None);
        let big = "extras={\n  android.text=String ()\n  android.bigText=String (long)\n}";
        assert_eq!((extra(big, "android.text").as_deref(), extra(big, "android.bigText").as_deref()), (Some(""), Some("long")));
    }

    #[test]
    fn long_texts_are_cut_between_characters() {
        let mut to = [1u16; 5];
        fill(&mut to, "abc\u{1F600}");
        assert_eq!(to, [97, 98, 99, 0, 1]);
        fill(&mut to, "ab\u{1F600}x");
        assert_eq!(to, [97, 98, 0xD83D, 0xDE00, 0]);
    }
}
