//! Getting files from the phone: the list inside the phone's screen, and copying to the PC.

use crate::adb::{self, Lister};
use crate::session::{free_name, spawn, Event, Mailbox};
use crate::ui::{rect, Pen, Style, ACCENT, BODY, DIM, ICON, LABEL, WHITE};
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::fs::File;
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, UNIX_EPOCH};
use windows::core::Result;
use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::System::SystemInformation::GetLocalTime;

pub const STORAGE: &str = "/sdcard";
/// Where phones keep what people look for. "Recent" shows the newest from these and the folders in them.
const PLACES: [&str; 8] = [
    "DCIM",
    "Pictures",
    "Download",
    "Movies",
    "Documents",
    "Recordings",
    "Android/media/com.whatsapp/WhatsApp/Media",
    "Android/media/com.whatsapp.w4b/WhatsApp Business/Media",
];
const RECENT: usize = 400;

#[derive(Clone, Debug, PartialEq)]
pub enum View {
    Recent,
    Folder(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Folder,
    Picture,
    Video,
    Sound,
    App,
    Other,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub path: String,
    pub name: String,
    pub kind: Kind,
    size: u32,
    time: u32,
    /// "Today 14:05 · 3.2 MB"
    note: String,
}

fn kind_of(name: &str) -> Kind {
    let ending = name.rsplit_once('.').map_or(String::new(), |(_, e)| e.to_ascii_lowercase());
    match ending.as_str() {
        "jpg" | "jpeg" | "png" | "webp" | "gif" | "heic" | "heif" | "avif" | "bmp" | "dng" => Kind::Picture,
        "mp4" | "mkv" | "webm" | "3gp" | "mov" | "m4v" | "avi" | "ts" => Kind::Video,
        "mp3" | "m4a" | "ogg" | "opus" | "wav" | "flac" | "aac" | "amr" => Kind::Sound,
        "apk" => Kind::App,
        _ => Kind::Other,
    }
}

/// Reads a list on another thread. The answer carries `id`.
pub fn load(serial: String, view: View, id: u32, mail: Mailbox) {
    spawn("list-files", move || {
        let begin = Instant::now();
        let found = match &view {
            View::Recent => recent(&serial),
            View::Folder(path) => folder(&serial, path),
        };
        let found = found.map_err(|e| adb::plain(&e));
        crate::log!("listing files took {:?}: {:?}", begin.elapsed(), found.as_ref().map(Vec::len));
        mail.post(Event::Files { id, found });
    });
}

fn item(folder: &str, e: adb::Entry) -> Item {
    let kind = if e.folder { Kind::Folder } else { kind_of(&e.name) };
    Item { path: format!("{folder}/{}", e.name), name: e.name, kind, size: e.size, time: e.time, note: String::new() }
}

fn hidden(name: &str) -> bool {
    name.starts_with('.')
}

fn recent(serial: &str) -> io::Result<Vec<Item>> {
    let mut lister = Lister::new(serial)?;
    let mut found = Vec::new();
    for place in PLACES {
        let top = format!("{STORAGE}/{place}");
        let mut inside = Vec::new();
        for e in lister.list(&top)?.into_iter().filter(|e| !hidden(&e.name)) {
            if e.folder { inside.push(format!("{top}/{}", e.name)) } else { found.push(item(&top, e)) }
        }
        for path in inside {
            found.extend(lister.list(&path)?.into_iter().filter(|e| !e.folder && !hidden(&e.name)).map(|e| item(&path, e)));
        }
    }
    found.retain(|i| i.size > 0);
    found.sort_by_key(|i| std::cmp::Reverse(i.time));
    found.truncate(RECENT);
    Ok(with_notes(found))
}

fn folder(serial: &str, path: &str) -> io::Result<Vec<Item>> {
    let entries = Lister::new(serial)?.list(path)?;
    let mut found: Vec<Item> = entries.into_iter().filter(|e| !hidden(&e.name)).map(|e| item(path, e)).collect();
    // Folders by name, then files with the newest first.
    found.sort_by_cached_key(|i| match i.kind {
        Kind::Folder => (0, i.name.to_lowercase()),
        _ => (u32::MAX - i.time.min(u32::MAX - 1), i.name.to_lowercase()),
    });
    Ok(with_notes(found))
}

fn with_notes(mut items: Vec<Item>) -> Vec<Item> {
    let now = unsafe { GetLocalTime() };
    for i in items.iter_mut().filter(|i| i.kind != Kind::Folder) {
        i.note = format!("{} · {}", day(&local(i.time), &now), size(i.size as u64));
    }
    items
}

#[link(name = "kernel32")]
extern "system" {
    fn FileTimeToSystemTime(from: *const FILETIME, to: *mut SYSTEMTIME) -> i32;
    fn SystemTimeToTzSpecificLocalTime(zone: *const std::ffi::c_void, from: *const SYSTEMTIME, to: *mut SYSTEMTIME) -> i32;
}

/// Seconds since 1970 as date and time in the PC's time zone.
fn local(time: u32) -> SYSTEMTIME {
    let t = (time as u64 + 11_644_473_600) * 10_000_000;
    let (mut utc, mut here) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    unsafe {
        FileTimeToSystemTime(&FILETIME { dwLowDateTime: t as u32, dwHighDateTime: (t >> 32) as u32 }, &mut utc);
        if SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut here) == 0 {
            return utc;
        }
    }
    here
}

fn day(t: &SYSTEMTIME, now: &SYSTEMTIME) -> String {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let days = |t: &SYSTEMTIME| {
        // Counts from March, so that the leap day comes last.
        let (y, m) = if t.wMonth > 2 { (t.wYear as i32, t.wMonth as i32) } else { (t.wYear as i32 - 1, t.wMonth as i32 + 12) };
        365 * y + y / 4 - y / 100 + y / 400 + (153 * (m - 3) + 2) / 5 + t.wDay as i32
    };
    let clock = format!("{:02}:{:02}", t.wHour, t.wMinute);
    let month = MONTHS[(t.wMonth.clamp(1, 12) - 1) as usize];
    match days(now) - days(t) {
        0 => format!("Today {clock}"),
        1 => format!("Yesterday {clock}"),
        _ if t.wYear == now.wYear => format!("{} {month} {clock}", t.wDay),
        _ => format!("{} {month} {}", t.wDay, t.wYear),
    }
}

fn size(bytes: u64) -> String {
    let b = bytes as f64;
    match bytes {
        0..=999 => format!("{bytes} bytes"),
        1_000..=999_999 => format!("{:.0} KB", b / 1e3),
        1_000_000..=999_999_999 => format!("{:.1} MB", b / 1e6),
        _ => format!("{:.1} GB", b / 1e9),
    }
}

// ---- Copying ----

/// Stops copying when it is dropped, unless it is finished.
pub struct Saving {
    stop: Arc<AtomicBool>,
    pub text: String,
}

impl Drop for Saving {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Copies files into a folder on this PC.
pub fn save(serial: String, items: Vec<Item>, folder: PathBuf, mail: Mailbox) -> Saving {
    let stop = Arc::new(AtomicBool::new(false));
    let saving = Saving { stop: stop.clone(), text: "Saving…".into() };
    spawn("save-files", move || {
        let (count, mut saved, mut problem) = (items.len(), Vec::new(), None);
        for (n, i) in items.iter().enumerate() {
            let mut told = Instant::now();
            let done = fetch(&serial, i, &folder, |done, total| {
                if told.elapsed() > Duration::from_millis(300) {
                    told = Instant::now();
                    let percent = done * 100 / total.max(1);
                    let which = if count == 1 { String::new() } else { format!(" {} of {count}", n + 1) };
                    mail.post(Event::Saving(format!("Saving{which}: {percent}%")));
                }
                !stop.load(Ordering::Relaxed)
            });
            match done {
                Ok(path) => saved.push(path),
                Err(_) if stop.load(Ordering::Relaxed) => return,
                Err(e) => {
                    crate::log!("saving a file: {e}");
                    problem.get_or_insert(adb::plain(&e));
                }
            }
        }
        if !stop.load(Ordering::Relaxed) {
            mail.post(Event::Saved { files: saved, of: count, problem });
        }
    });
    saving
}

fn fetch(serial: &str, i: &Item, folder: &Path, progress: impl FnMut(u64, u64) -> bool) -> io::Result<PathBuf> {
    std::fs::create_dir_all(folder)?;
    let name = safe_name(&i.name);
    let free = |name: &str| free_name(name, |n| Ok(folder.join(n).exists()));
    // Until it is complete, the file has another name.
    let part = folder.join(free(&format!("{name}.part"))?);
    let copy = || -> io::Result<PathBuf> {
        let (mut file, marked) = begin(&part)?;
        adb::pull(serial, &i.path, &mut file, progress)?;
        let _ = file.set_modified(UNIX_EPOCH + Duration::from_secs(i.time as u64));
        if marked {
            fleeting(&file, false)?;
        }
        drop(file);
        let path = folder.join(free(&name)?);
        std::fs::rename(&part, &path)?;
        Ok(path)
    };
    copy().inspect_err(|_| {
        let _ = std::fs::remove_file(&part);
    })
}

/// Starts a file that Windows removes if Kagami ends before it is complete, whatever the reason.
/// The second value says whether it does: some network drives can't.
fn begin(path: &Path) -> io::Result<(File, bool)> {
    const WRITE_AND_DELETE: u32 = 0x4000_0000 | 0x0001_0000;
    let file = File::options().write(true).create_new(true).access_mode(WRITE_AND_DELETE).open(path)?;
    let marked = fleeting(&file, true).is_ok();
    Ok((file, marked))
}

/// Whether a file disappears as soon as nobody has it open.
fn fleeting(file: &File, yes: bool) -> io::Result<()> {
    #[link(name = "kernel32")]
    extern "system" {
        fn SetFileInformationByHandle(file: *mut c_void, class: i32, info: *const u8, size: u32) -> i32;
    }
    const DISPOSITION: i32 = 4;
    match unsafe { SetFileInformationByHandle(file.as_raw_handle(), DISPOSITION, &(yes as u8), 1) } {
        0 => Err(io::Error::last_os_error()),
        _ => Ok(()),
    }
}

/// A name Windows accepts. Android allows nearly everything.
fn safe_name(name: &str) -> String {
    const BAD: &str = r#"<>:"/\|?*"#;
    // These can make "photo.exe" look as if it ended in "jpg".
    let turns = |c| matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    let mut safe: String =
        name.chars().map(|c| if c.is_control() || BAD.contains(c) || turns(c) { '_' } else { c }).take(180).collect();
    safe.truncate(safe.trim_end_matches(['.', ' ']).len());
    let stem = safe.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.ends_with(|c: char| c.is_ascii_digit());
    if safe.is_empty() || device { format!("_{safe}") } else { safe }
}

// ---- The list ----

/// A decoded thumbnail, or None if the phone has none for that file.
type Thumb = Option<(Vec<u8>, u32, u32)>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spot {
    Recent,
    Folders,
    Up,
    Row(usize),
    /// The strip at the right for moving through the list.
    Slider,
}

pub struct Panel {
    /// Of the list that was asked for last.
    pub id: u32,
    pub view: View,
    /// None while it is on its way.
    pub items: Option<std::result::Result<Vec<Item>, String>>,
    pub chosen: HashSet<usize>,
    pub hover: Option<Spot>,
    /// Size of the area it is painted in.
    area: (f32, f32),
    scroll: f32,
    pub sliding: bool,
    thumbs: HashMap<usize, Thumb>,
    asked: HashSet<usize>,
}

const TABS: (f32, f32) = (62.0, 32.0); // top, height
const PATH: f32 = 34.0;
const ROW: f32 = 56.0;
const SIDE: f32 = 14.0;
const PICTURE: f32 = 40.0;
/// Below the list: a line about what is chosen, and the buttons.
const BELOW: f32 = 164.0;
const SLIDER: f32 = 16.0;
/// Thumbnails asked for at the same time, and how many rows out of sight keep theirs.
const AT_ONCE: usize = 4;
const KEEP: usize = 24;

impl Panel {
    /// `id` is that of the last list shown before; `go` counts on from there, so that late answers aren't mixed up.
    pub fn new(id: u32, area: (f32, f32)) -> Panel {
        Panel {
            id,
            view: View::Recent,
            items: None,
            chosen: HashSet::new(),
            hover: None,
            area,
            scroll: 0.0,
            sliding: false,
            thumbs: HashMap::new(),
            asked: HashSet::new(),
        }
    }

    /// Empties the list for another one.
    pub fn go(&mut self, view: View) {
        *self = Panel { view, hover: self.hover, ..Panel::new((self.id + 1) & 0xfff, self.area) };
    }

    pub fn set_area(&mut self, area: (f32, f32)) {
        self.area = area;
        self.scroll_to(self.scroll);
    }

    pub fn list(&self) -> &[Item] {
        match &self.items {
            Some(Ok(items)) => items,
            _ => &[],
        }
    }

    /// The folder above, if there is one.
    pub fn up(&self) -> Option<View> {
        match &self.view {
            View::Folder(p) if p != STORAGE => p.rsplit_once('/').map(|(up, _)| View::Folder(up.into())),
            _ => None,
        }
    }

    /// Top and height of the list.
    fn window(&self) -> (f32, f32) {
        let top = TABS.0 + TABS.1 + if self.up().is_some() { PATH } else { 12.0 };
        (top, (self.area.1 - BELOW - top).max(ROW))
    }

    fn most(&self) -> f32 {
        (self.list().len() as f32 * ROW - self.window().1).max(0.0)
    }

    /// Returns whether anything moved.
    fn scroll_to(&mut self, to: f32) -> bool {
        let to = to.clamp(0.0, self.most());
        std::mem::replace(&mut self.scroll, to) != to
    }

    pub fn scroll_rows(&mut self, rows: f32) -> bool {
        self.scroll_to(self.scroll + rows * ROW)
    }

    pub fn scroll_pages(&mut self, pages: f32) -> bool {
        self.scroll_to(self.scroll + pages * self.window().1)
    }

    /// Moves to where the slider is dragged.
    pub fn slide(&mut self, y: f32) -> bool {
        let (top, height) = self.window();
        let grip = self.grip().map_or(0.0, |g| g.1);
        self.scroll_to((y - top - grip / 2.0) / (height - grip).max(1.0) * self.most())
    }

    /// Top and height of the slider's grip, if the list is longer than the window.
    fn grip(&self) -> Option<(f32, f32)> {
        let ((top, height), most) = (self.window(), self.most());
        let long = (height * height / (height + most)).max(34.0);
        (most > 0.0).then(|| (top + self.scroll / most * (height - long), long))
    }

    fn tab(&self, second: bool) -> (f32, f32) {
        let w = (self.area.0 - 2.0 * SIDE) / 2.0;
        (SIDE + if second { w } else { 0.0 }, w)
    }

    pub fn at(&self, x: f32, y: f32) -> Option<Spot> {
        let (top, height) = self.window();
        if x < 0.0 || x >= self.area.0 {
            return None;
        }
        if y >= TABS.0 && y < TABS.0 + TABS.1 {
            return Some(if x < self.area.0 / 2.0 { Spot::Recent } else { Spot::Folders });
        }
        if self.up().is_some() && y >= TABS.0 + TABS.1 && y < top {
            return Some(Spot::Up);
        }
        if y < top || y >= top + height {
            return None;
        }
        if self.most() > 0.0 && x >= self.area.0 - SLIDER {
            return Some(Spot::Slider);
        }
        let row = ((y - top + self.scroll) / ROW) as usize;
        (row < self.list().len()).then_some(Spot::Row(row))
    }

    /// Marks a file, or takes the mark away.
    pub fn choose(&mut self, row: usize) {
        if !self.chosen.remove(&row) {
            self.chosen.insert(row);
        }
    }

    pub fn choose_all(&mut self) {
        let files: HashSet<usize> = (0..self.list().len()).filter(|i| self.list()[*i].kind != Kind::Folder).collect();
        self.chosen = if self.chosen == files { HashSet::new() } else { files };
    }

    /// The chosen files, in the order of the list.
    pub fn picked(&self) -> Vec<Item> {
        self.list().iter().enumerate().filter(|(i, _)| self.chosen.contains(i)).map(|(_, f)| f.clone()).collect()
    }

    /// "3 files · 12.4 MB"
    pub fn summary(&self) -> String {
        let picked = self.picked();
        let bytes = picked.iter().map(|f| f.size as u64).sum();
        match (picked.len(), &self.items) {
            (0, Some(Ok(list))) if !list.is_empty() => "Click the files you want".into(),
            (0, _) => String::new(),
            (1, _) => format!("1 file · {}", size(bytes)),
            (n, _) => format!("{n} files · {}", size(bytes)),
        }
    }

    fn visible(&self) -> std::ops::Range<usize> {
        let first = (self.scroll / ROW) as usize;
        first..(first + (self.window().1 / ROW) as usize + 2).min(self.list().len())
    }

    /// Files in sight whose thumbnails should be asked for now, with the numbers to ask under.
    pub fn wanted(&mut self) -> Vec<(u32, String)> {
        let seen = self.visible();
        let near = |i: &usize| *i + KEEP >= seen.start && *i < seen.end + KEEP;
        self.thumbs.retain(|i, _| near(i));
        let mut out = Vec::new();
        for i in seen {
            if self.asked.len() >= AT_ONCE {
                break;
            }
            let item = &self.list()[i];
            if matches!(item.kind, Kind::Picture | Kind::Video) && !self.thumbs.contains_key(&i) && i < 1 << 20 {
                let path = item.path.clone();
                if self.asked.insert(i) {
                    out.push((self.id << 20 | i as u32, path));
                }
            }
        }
        out
    }

    /// Forgets what is still unanswered, for example because the connection to the phone was lost meanwhile.
    pub fn ask_again(&mut self) {
        self.asked.clear();
    }

    /// Takes the answer to `wanted`. Returns whether it is for this list.
    pub fn thumbnail(&mut self, number: u32, jpeg: &[u8]) -> bool {
        let row = (number & 0xf_ffff) as usize;
        if number >> 20 != self.id || !self.asked.remove(&row) {
            return false;
        }
        let picture = if jpeg.is_empty() { None } else { crate::clipboard::pixels(jpeg).ok() };
        self.thumbs.insert(row, picture);
        true
    }

    /// Paints everything but the buttons. `about` is the line above them.
    pub fn paint(&self, p: &Pen, about: &str) -> Result<()> {
        let w = self.area.0;
        let title = Style { size: 19.0, wrap: false, ..BODY };
        p.text("Files on your phone", rect(SIDE + 6.0, 24.0, w - 2.0 * SIDE - 12.0, 30.0), &title, WHITE)?;

        p.fill(rect(SIDE, TABS.0, w - 2.0 * SIDE, TABS.1), 9.0, 0x26262C, 1.0)?;
        for (second, name, spot) in [(false, "Recent", Spot::Recent), (true, "Folders", Spot::Folders)] {
            let (x, tw) = self.tab(second);
            let on = (self.view != View::Recent) == second;
            if on || self.hover == Some(spot) {
                p.fill(rect(x + 2.0, TABS.0 + 2.0, tw - 4.0, TABS.1 - 4.0), 7.5, if on { 0x4A4A54 } else { 0x33333A }, 1.0)?;
            }
            p.text(name, rect(x, TABS.0, tw, TABS.1), &Style { size: 12.5, ..LABEL }, if on { WHITE } else { DIM })?;
        }
        if let (Some(_), View::Folder(path)) = (self.up(), &self.view) {
            let (y, ink) = (TABS.0 + TABS.1 + 2.0, if self.hover == Some(Spot::Up) { WHITE } else { DIM });
            p.text("\u{E76B}", rect(SIDE + 4.0, y, 18.0, PATH - 4.0), &Style { size: 11.0, ..ICON }, ink)?;
            let shown = path.strip_prefix(STORAGE).unwrap_or(path).trim_start_matches('/').replace('/', " › ");
            p.text(&shown, rect(SIDE + 26.0, y, w - 2.0 * SIDE - 30.0, PATH - 4.0), &NAME, ink)?;
        }

        let (top, height) = self.window();
        let middle = Style { size: 14.0, align: LABEL.align, wrap: true, ..BODY };
        let say = |text: &str| p.text(text, rect(28.0, top + height * 0.4, w - 56.0, 80.0), &middle, DIM).map(|_| ());
        match &self.items {
            None => say("Looking…")?,
            Some(Err(e)) => say(&format!("Couldn't look: {e}"))?,
            Some(Ok(list)) if list.is_empty() => say("Nothing here")?,
            Some(Ok(list)) => {
                p.clip(rect(0.0, top, w, height));
                let painted = self.visible().try_for_each(|i| self.paint_row(p, i, &list[i], top + i as f32 * ROW - self.scroll));
                p.unclip();
                painted?;
                if let Some((y, long)) = self.grip() {
                    let on = self.sliding || self.hover == Some(Spot::Slider);
                    let thick = if on { 6.0 } else { 3.0 };
                    p.fill(rect(w - 4.0 - thick, y, thick, long), thick / 2.0, if on { 0x8A8A92 } else { 0x55555E }, 1.0)?;
                }
            }
        }
        let small = Style { size: 12.5, wrap: false, middle: true, align: LABEL.align, ..BODY };
        p.text(about, rect(SIDE, self.area.1 - 156.0, w - 2.0 * SIDE, 20.0), &small, DIM)?;
        Ok(())
    }

    fn paint_row(&self, p: &Pen, i: usize, item: &Item, y: f32) -> Result<()> {
        let (w, chosen, over) = (self.area.0, self.chosen.contains(&i), self.hover == Some(Spot::Row(i)));
        if chosen || over {
            let (shade, a) = if chosen { (ACCENT, if over { 0.30 } else { 0.22 }) } else { (0xFFFFFF, 0.06) };
            p.fill(rect(SIDE - 4.0, y + 1.0, w - 2.0 * SIDE + 2.0, ROW - 2.0), 10.0, shade, a)?;
        }
        let square = rect(SIDE + 4.0, y + (ROW - PICTURE) / 2.0, PICTURE, PICTURE);
        match self.thumbs.get(&i) {
            Some(Some((pixels, pw, ph))) => p.picture(pixels, *pw, *ph, square, 8.0)?,
            _ => {
                let (icon, shade) = match item.kind {
                    Kind::Folder => ("\u{F12B}", 0x8FB4FF),
                    Kind::Picture => ("\u{EB9F}", 0x8A8A92),
                    Kind::Video => ("\u{E714}", 0x8A8A92),
                    Kind::Sound => ("\u{E8D6}", 0x8A8A92),
                    Kind::App => ("\u{E71D}", 0x8A8A92),
                    Kind::Other => ("\u{E7C3}", 0x8A8A92),
                };
                p.fill(square, 8.0, 0x26262C, 1.0)?;
                p.text(icon, square, &Style { size: 17.0, ..ICON }, shade)?;
            }
        }
        if item.kind == Kind::Video && matches!(self.thumbs.get(&i), Some(Some(_))) {
            let (cx, cy) = (square.left + PICTURE / 2.0, square.top + PICTURE / 2.0);
            p.fill(rect(cx - 9.0, cy - 9.0, 18.0, 18.0), 9.0, 0x000000, 0.55)?;
            p.text("\u{E768}", rect(cx - 8.5, cy - 9.0, 18.0, 18.0), &Style { size: 9.0, ..ICON }, 0xFFFFFF)?;
        }
        let (x, right) = (SIDE + PICTURE + 16.0, w - SIDE - 34.0);
        if item.kind == Kind::Folder {
            p.text(&item.name, rect(x, y, right - x, ROW), &NAME, WHITE)?;
            p.text("\u{E76C}", rect(right + 2.0, y, 22.0, ROW), &Style { size: 11.0, ..ICON }, DIM)?;
            return Ok(());
        }
        p.text(&item.name, rect(x, y + 9.0, right - x, 19.0), &NAME, WHITE)?;
        p.text(&item.note, rect(x, y + 28.0, right - x, 17.0), &Style { size: 11.5, ..NAME }, DIM)?;
        let (cx, cy) = (right + 3.0, y + (ROW - 20.0) / 2.0);
        if chosen {
            p.fill(rect(cx, cy, 20.0, 20.0), 10.0, ACCENT, 1.0)?;
            p.text("\u{E73E}", rect(cx, cy, 20.0, 20.0), &Style { size: 11.0, ..ICON }, 0xFFFFFF)?;
        } else {
            p.fill(rect(cx, cy, 20.0, 20.0), 10.0, if over { 0x8A8A92 } else { 0x4A4A52 }, 1.0)?;
            p.fill(rect(cx + 1.5, cy + 1.5, 17.0, 17.0), 8.5, 0x17171B, 1.0)?;
        }
        Ok(())
    }
}

const NAME: Style = Style { size: 13.5, middle: true, wrap: false, ..BODY };


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unfinished_files_disappear() {
        use std::io::Write;
        let folder = std::env::temp_dir().join(format!("kagami-files-test-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let (left, kept) = (folder.join("left.part"), folder.join("kept.part"));
        let (mut a, marked) = begin(&left).unwrap();
        assert!(marked);
        a.write_all(b"half").unwrap();
        // While it is on its way, another copy finds the name taken.
        assert!(left.exists() && begin(&left).is_err());
        drop(a);
        assert!(!left.exists());
        let (mut b, _) = begin(&kept).unwrap();
        b.write_all(b"whole").unwrap();
        fleeting(&b, false).unwrap();
        drop(b);
        assert_eq!(std::fs::read(&kept).unwrap(), b"whole");
        std::fs::remove_dir_all(&folder).unwrap();
    }

    fn panel(files: usize) -> Panel {
        let mut p = Panel::new(0, (343.0, 770.0));
        let file = |i: usize| Item {
            path: format!("/sdcard/DCIM/{i}.jpg"),
            name: format!("{i}.jpg"),
            kind: if i == 0 { Kind::Folder } else { Kind::Picture },
            size: 1_500_000,
            time: 0,
            note: String::new(),
        };
        p.items = Some(Ok((0..files).map(file).collect()));
        p
    }

    #[test]
    fn rows_are_found_where_they_are_painted() {
        let mut p = panel(100);
        let (top, height) = p.window();
        assert_eq!(p.at(100.0, top + 1.0), Some(Spot::Row(0)));
        assert_eq!(p.at(100.0, top + ROW + 1.0), Some(Spot::Row(1)));
        assert_eq!((p.at(20.0, 70.0), p.at(300.0, 70.0)), (Some(Spot::Recent), Some(Spot::Folders)));
        assert_eq!((p.at(100.0, top + height + 1.0), p.at(-1.0, 200.0)), (None, None));
        assert!(p.scroll_rows(2.5));
        assert_eq!(p.at(100.0, top + 1.0), Some(Spot::Row(2)));
        assert!(p.scroll_rows(1e6) && !p.scroll_rows(1.0), "stops at the end");
        assert_eq!(p.at(100.0, top + height - 1.0), Some(Spot::Row(99)));
        assert_eq!(p.at(342.0, top + 9.0), Some(Spot::Slider));
        // The slider's grip follows the mouse from one end to the other.
        let (_, long) = p.grip().unwrap();
        p.slide(top + long / 2.0);
        assert_eq!((p.scroll, p.grip().unwrap().0), (0.0, top));
        p.slide(top + height);
        assert_eq!(p.scroll, p.most());
        assert_eq!(panel(3).at(342.0, top + 9.0), Some(Spot::Row(0)), "no slider for a short list");
        assert_eq!(panel(3).at(100.0, top + 4.0 * ROW), None);
    }

    #[test]
    fn choosing() {
        let mut p = panel(4);
        assert_eq!(p.summary(), "Click the files you want");
        p.choose(2);
        assert_eq!(p.summary(), "1 file · 1.5 MB");
        p.choose(1);
        assert_eq!(p.picked().iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["1.jpg", "2.jpg"]);
        p.choose(1);
        assert_eq!(p.chosen.len(), 1);
        p.choose_all();
        assert_eq!(p.chosen.len(), 3, "folders can't be chosen");
        p.choose_all();
        assert!(p.chosen.is_empty());
    }

    #[test]
    fn folders_lead_up_to_the_storage_and_no_further() {
        let mut p = panel(1);
        assert_eq!(p.up(), None);
        p.go(View::Folder("/sdcard/DCIM/Camera".into()));
        assert_eq!(p.up(), Some(View::Folder("/sdcard/DCIM".into())));
        assert_eq!(p.at(50.0, TABS.0 + TABS.1 + 5.0), Some(Spot::Up));
        p.go(View::Folder(STORAGE.into()));
        assert_eq!((p.up(), p.id), (None, 2));
    }

    #[test]
    fn thumbnails_are_asked_for_a_few_at_a_time() {
        let mut p = panel(100);
        p.go(View::Recent);
        p.items = panel(100).items;
        let first = p.wanted();
        assert_eq!(first.iter().map(|w| w.0 & 0xfffff).collect::<Vec<_>>(), [1, 2, 3, 4], "none for the folder");
        assert!(p.wanted().is_empty());
        p.ask_again();
        assert_eq!(p.wanted(), first);
        assert!(!p.thumbnail(1, &[]), "belongs to another list");
        let mut reopened = Panel::new(p.id, p.area);
        reopened.go(View::Recent);
        reopened.items = panel(100).items;
        assert!(!reopened.wanted().is_empty() && !reopened.thumbnail(first[0].0, &[]), "meant for the list before");
        assert!(p.thumbnail(first[0].0, &[]) && !p.thumbnail(first[0].0, &[]));
        assert_eq!(p.wanted()[0].0 & 0xfffff, 5);
        for w in &first[1..] {
            p.thumbnail(w.0, b"broken");
        }
        p.scroll_rows(60.0);
        assert_eq!(p.wanted()[0].0 & 0xfffff, 60);
        assert!(p.thumbs.is_empty(), "far away ones are forgotten");
    }

    #[test]
    fn names_that_windows_accepts() {
        for (from, to) in [
            ("a.jpg", "a.jpg"),
            ("12:30 a/b?.txt", "12_30 a_b_.txt"),
            ("..", "_"),
            ("con.txt", "_con.txt"),
            ("COM1", "_COM1"),
            ("common.txt", "common.txt"),
            ("dots...", "dots"),
            ("a\u{202e}gpj.exe", "a_gpj.exe"),
        ] {
            assert_eq!(safe_name(from), to);
        }
        assert_eq!(safe_name(&"ü".repeat(300)).chars().count(), 180);
    }

    #[test]
    fn dates_and_sizes() {
        let t = |y, m, d, h| SYSTEMTIME { wYear: y, wMonth: m, wDay: d, wHour: h, ..Default::default() };
        let now = t(2027, 3, 1, 9);
        assert_eq!(day(&t(2027, 3, 1, 8), &now), "Today 08:00");
        assert_eq!(day(&t(2027, 2, 28, 23), &now), "Yesterday 23:00");
        assert_eq!(day(&t(2028, 2, 29, 23), &t(2028, 3, 1, 0)), "Yesterday 23:00");
        assert_eq!(day(&t(2026, 12, 31, 1), &t(2027, 1, 1, 0)), "Yesterday 01:00");
        assert_eq!(day(&t(2027, 2, 27, 7), &now), "27 Feb 07:00");
        assert_eq!(day(&t(2026, 3, 1, 7), &now), "1 Mar 2026");
        assert_eq!((size(5), size(1500), size(2_340_000), size(3_100_000_000)), ("5 bytes".into(), "2 KB".into(), "2.3 MB".into(), "3.1 GB".into()));
        let d = local(86_400 * 365);
        assert!(d.wYear == 1971 || d.wYear == 1970 && d.wDay == 31);
    }
}
