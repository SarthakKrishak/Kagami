//! One live connection to a phone: starts the phone-side server, then runs video, audio and
//! control on their own threads. Every thread sleeps in a socket read when nothing happens.

use crate::adb::{self, Device};
use crate::audio::Player;
use crate::config::Quality;
use crate::control::{read_device_msg, truncate, DeviceMsg, Msg};
use crate::decoder::{self, Decoder, Frame};
use crate::files::Item;
use crate::gfx::{self, Gfx};
use crate::link::{AppInfo, CallState, BASE};
use crate::notify::Notice;
use crate::sps::{color_info, ColorInfo};
use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Security::Cryptography::{BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows::Win32::System::Threading::AvSetMmThreadCharacteristicsW;
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

/// Must match adb::PHONE_SERVER exactly: the server refuses other versions.
const SERVER_VERSION: &str = "5.2";
const SERVER_PATH: &str = "/data/local/tmp/kagami-server.jar";
const MAX_PACKET: usize = 32 << 20;
/// How long a phone may take to send its first picture.
const FIRST_PICTURE: Duration = Duration::from_secs(12);
/// What a phone reported longer ago than this has nothing to do with the connection ending now.
const STILL_MATTERS: Duration = Duration::from_secs(10);

pub const WM_EVENT: u32 = WM_APP + 1;

/// Things background threads tell the window.
#[derive(Debug)]
pub enum Event {
    Devices(Vec<Device>),
    AdbProblem(String),
    VideoSize { session: u32, size: (u32, u32) },
    /// `by_phone` is true when the phone itself reported what went wrong, rather than the connection breaking.
    Ended { session: u32, reason: Option<String>, by_phone: bool },
    /// The connection can't keep up, so the picture runs further and further behind.
    TooSlow { session: u32 },
    Clipboard(String),
    /// The phone has no key press for this character.
    CantType(char),
    Toast(String),
    Paired(Result<(), String>),
    /// The phone shows its screen but refuses clicks and typing.
    InputBlocked,
    UpdateFound(crate::update::Release),
    UpdateProgress(u32),
    /// Path of the program that now is the new version.
    Updated(Result<PathBuf, String>),
    /// The phone's address on Wi-Fi, and its own serial number.
    Wireless { addr: String, id: String },
    /// Serial number of a phone on Wi-Fi that so far was known by its address only.
    Identity { session: u32, id: String },
    /// From Kagami's program on the phone; see link.rs.
    Call { state: CallState, can_talk: bool },
    /// The PC now takes part in the call, or no longer.
    Talking(bool),
    App(AppInfo),
    Thumbnail(u32, Vec<u8>),
    LinkLost(u32),
    Notice(Notice),
    /// The answer to files::load, and how copying to the PC goes.
    Files { id: u32, found: Result<Vec<Item>, String> },
    Saving(String),
    Saved { files: Vec<PathBuf>, of: usize, problem: Option<String> },
    /// The graphics card was reset, for example because Windows updated its driver.
    GpuLost,
}

/// Delivers events to the window's message loop from any thread.
#[derive(Clone, Copy)]
pub struct Mailbox(pub isize);

/// Events wait here rather than inside the window message, which any program could send.
static EVENTS: Mutex<VecDeque<Event>> = Mutex::new(VecDeque::new());

impl Mailbox {
    pub fn post(self, e: Event) {
        EVENTS.lock().unwrap().push_back(e);
        unsafe {
            let _ = PostMessageW(Some(HWND(self.0 as _)), WM_EVENT, WPARAM(0), LPARAM(0));
        }
    }
}

pub fn next_event() -> Option<Event> {
    EVENTS.lock().unwrap().pop_front()
}

#[derive(Clone)]
pub struct Options {
    pub quality: Quality,
    pub audio: bool,
    pub screen_off: bool,
    pub fps: u32,
    /// For phones whose video encoder fails: 1 asks less of it, 2 also uses the one Android itself brings along.
    pub careful: u8,
    /// Undo a rotation that a broken connection left behind.
    pub upright: bool,
    /// Leave a copy of the server on the phone for the link, which deletes it.
    pub copy: bool,
    /// For the phone at the remembered Wi-Fi address: the serial number it must have. Empty if that isn't known yet.
    pub known_as: Option<String>,
}

#[derive(Default)]
struct Shared {
    stop: AtomicBool,
    sockets: Mutex<Vec<TcpStream>>,
    player: Mutex<Option<Arc<Player>>>,
    /// What the phone last said went wrong, and when.
    last_error: Mutex<Option<(Instant, String)>>,
}

impl Shared {
    fn keep(&self, s: &TcpStream) -> io::Result<()> {
        self.sockets.lock().unwrap().push(s.try_clone()?);
        Ok(())
    }
    fn went_wrong(&self, what: &str) {
        *self.last_error.lock().unwrap() = Some((Instant::now(), what.into()));
    }
    /// Notes why, if `e` means that the phone stayed silent for too long.
    fn silent(&self, e: &io::Error) {
        if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) {
            self.went_wrong("The phone connected but sent no picture.");
        }
    }
    fn close(&self) {
        self.stop.store(true, Ordering::Relaxed);
        for s in self.sockets.lock().unwrap().drain(..) {
            let _ = s.shutdown(Shutdown::Both);
        }
        if let Some(p) = self.player.lock().unwrap().take() {
            p.stop();
        }
    }
}

pub struct Session {
    pub id: u32,
    pub device: Device,
    tx: Sender<Msg>,
    shared: Arc<Shared>,
}

impl Session {
    pub fn start(id: u32, device: Device, opts: Options, gfx: Arc<Mutex<Gfx>>, mail: Mailbox) -> Session {
        let (tx, rx) = channel();
        let shared = Arc::new(Shared::default());
        if opts.screen_off {
            let _ = tx.send(Msg::SetDisplayPower(false));
        }
        let run = Run { id, serial: device.serial.clone(), opts, gfx, mail, shared: shared.clone() };
        let _ = thread::Builder::new().name("video".into()).spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                let mut task = 0;
                let _ = AvSetMmThreadCharacteristicsW(w!("Playback"), &mut task);
            }
            let result = run.go(rx);
            let stopped = run.shared.stop.load(Ordering::Relaxed);
            run.shared.close();
            let told = run.shared.last_error.lock().unwrap().take();
            let told = told.filter(|(at, _)| at.elapsed() < STILL_MATTERS).map(|(_, what)| what);
            let by_phone = told.is_some();
            let reason = result.err().filter(|_| !stopped).map(|e| told.unwrap_or_else(|| adb::plain(&e)));
            crate::log!("session {id} ended: {reason:?}");
            mail.post(Event::Ended { session: id, reason, by_phone });
            unsafe { CoUninitialize() };
        });
        Session { id, device, tx, shared }
    }

    pub fn send(&self, m: Msg) {
        let _ = self.tx.send(m);
    }

    /// A handle other threads can use to send messages to this phone.
    pub fn sender(&self) -> Sender<Msg> {
        self.tx.clone()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.shared.close();
    }
}

struct Run {
    id: u32,
    serial: String,
    opts: Options,
    gfx: Arc<Mutex<Gfx>>,
    mail: Mailbox,
    shared: Arc<Shared>,
}

pub fn invalid(m: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, m.into())
}

fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

/// For the pairing password and the name of the connection, which others must not be able to guess.
fn random_u32() -> u32 {
    let mut b = [0; 4];
    let status = unsafe { BCryptGenRandom(None, &mut b, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    assert!(status.is_ok(), "Windows has no random numbers");
    u32::from_ne_bytes(b)
}

impl Run {
    /// In another network, something else may answer at the remembered address. It must not get what is typed and
    /// copied here.
    fn check_identity(&self) -> io::Result<()> {
        let Some(known) = &self.opts.known_as else { return Ok(()) };
        if known.is_empty() {
            let id = adb::identity(&self.serial).unwrap_or_default();
            if !id.is_empty() {
                self.mail.post(Event::Identity { session: self.id, id });
            }
        } else if *known != adb::identity(&self.serial)? {
            let what = "Another device now has the Wi-Fi address that your phone had. Connect the phone with its cable, \
                        then switch to Wi-Fi again.";
            self.shared.went_wrong(what);
            return Err(io::Error::other(what));
        }
        Ok(())
    }

    fn go(&self, rx: Receiver<Msg>) -> io::Result<()> {
        let begin = Instant::now();
        // Both at once, as every question takes a while over Wi-Fi.
        thread::scope(|s| {
            let same = s.spawn(|| self.check_identity());
            adb::push(&self.serial, adb::PHONE_SERVER, SERVER_PATH, false, |_| {})?;
            same.join().unwrap()
        })?;

        let scid = random_u32() & 0x7fff_ffff;
        let careful = self.opts.careful;
        let quality = if careful > 0 { Quality::Light } else { self.opts.quality };
        let (max_size, bit_rate) = quality.params();
        let recover = if self.opts.upright { format!("[ -f {TURNED} ] && . {TURNED}; ") } else { String::new() };
        let copy = if self.opts.copy { format!("cp {SERVER_PATH} {BASE}; ") } else { String::new() };
        let extra = match careful {
            0 => "keep_active=true",
            1 => "",
            _ => {
                "video_encoder=$([ $(getprop ro.build.version.sdk) -ge 29 ] && echo c2.android.avc.encoder || \
                 echo OMX.google.h264.encoder)"
            }
        };
        let cmd = format!(
            "shell:{recover}{copy}CLASSPATH={SERVER_PATH} app_process / com.genymobile.scrcpy.Server {SERVER_VERSION} \
             scid={scid:08x} log_level=info tunnel_forward=true send_dummy_byte=false \
             max_size={max_size} video_bit_rate={bit_rate} max_fps={} audio={} audio_codec=raw {extra}",
            if careful > 0 { 30 } else { self.opts.fps },
            self.opts.audio
        );
        if careful > 0 {
            crate::log!("asking less of the phone's video encoder (step {careful})");
        }
        let console = adb::open(&self.serial, &cmd)?;
        self.shared.keep(&console)?;
        let exited = Arc::new(AtomicBool::new(false));
        {
            let (exited, shared, mail) = (exited.clone(), self.shared.clone(), self.mail);
            let mut blocked = false;
            spawn("server-log", move || {
                // Phones may print anything, so lines are neither trusted to be text nor to end.
                let (mut from, mut bytes) = (BufReader::new(console), Vec::new());
                while from.by_ref().take(8 << 10).read_until(b'\n', &mut bytes).is_ok_and(|n| n > 0) {
                    let line = String::from_utf8_lossy(&std::mem::take(&mut bytes)).into_owned();
                    let line = line.trim_end();
                    // Android names this permission when a phone needs a second switch for clicks. From then on
                    // the phone repeats it for every touch, so nothing more is logged.
                    if line.contains("INJECT_EVENTS") && !std::mem::replace(&mut blocked, true) {
                        mail.post(Event::InputBlocked);
                    } else if blocked {
                        continue;
                    }
                    if let Some(c) = cant_type(line) {
                        mail.post(Event::CantType(c));
                        continue;
                    }
                    crate::log!("phone: {line}");
                    if let Some(e) = line.strip_prefix("[server] ERROR: ") {
                        shared.went_wrong(e);
                    }
                }
                exited.store(true, Ordering::Relaxed);
            });
        }

        // The server needs a moment to start listening. adb says at once whether it does.
        let name = format!("localabstract:scrcpy_{scid:08x}");
        let mut video = loop {
            match adb::open(&self.serial, &name) {
                Ok(s) => break s,
                Err(e) if exited.load(Ordering::Relaxed) || begin.elapsed() > Duration::from_secs(15) => return Err(e),
                Err(_) if self.shared.stop.load(Ordering::Relaxed) => return Ok(()),
                Err(_) => thread::sleep(Duration::from_millis(25)),
            }
        };
        self.shared.keep(&video)?;
        video.set_read_timeout(Some(FIRST_PICTURE))?;
        let audio = if self.opts.audio { Some(adb::open(&self.serial, &name)?) } else { None };
        let control = adb::open(&self.serial, &name)?;
        self.shared.keep(&control)?;

        if let Some(audio) = audio {
            self.shared.keep(&audio)?;
            let shared = self.shared.clone();
            spawn("audio-in", move || {
                if let Err(e) = receive_audio(audio, &shared) {
                    crate::log!("audio stream ended: {e}");
                }
            });
        }
        let (mail, reader) = (self.mail, control.try_clone()?);
        spawn("control-in", move || {
            let mut r = BufReader::new(reader);
            while let Ok(m) = read_device_msg(&mut r) {
                if let DeviceMsg::Clipboard(text) = m {
                    mail.post(Event::Clipboard(text));
                }
            }
        });
        spawn("control-out", move || send_controls(control, rx));
        if self.shared.stop.load(Ordering::Relaxed) {
            return Ok(());
        }

        let mut name = [0u8; 64];
        video.read_exact(&mut name).inspect_err(|e| self.shared.silent(e))?;
        crate::log!("connected to {} in {:?}", String::from_utf8_lossy(&name).trim_end_matches('\0'), begin.elapsed());
        self.receive_video(video, begin)
    }

    fn receive_video(&self, mut s: TcpStream, begin: Instant) -> io::Result<()> {
        let mut codec = [0u8; 4];
        s.read_exact(&mut codec).inspect_err(|e| self.shared.silent(e))?;
        if &codec != b"h264" {
            return Err(invalid("The phone could not start its video encoder"));
        }
        let device = self.gfx.lock().unwrap().device.clone();
        let mut decoder: Option<Decoder> = None;
        let mut size = (0, 0);
        let mut head = [0u8; 12];
        let mut packet: Vec<u8> = Vec::new();
        let mut config_len = 0; // SPS/PPS bytes waiting at the front of `packet`
        let mut stats = Stats::default();
        let mut delay = Delay::new();
        // The window only takes on a new shape once there is a picture to fill it.
        let mut announced = false;
        // Nothing is decoded while the window is minimized. Decoding can only resume at a complete picture.
        let mut asleep = false;
        let mut undecoded = 0;
        // Until there is a picture, the phone may not stay silent for long. A still screen sends nothing at all.
        let mut waiting = true;
        loop {
            s.read_exact(&mut head).inspect_err(|e| self.shared.silent(e))?;
            if head[0] & 0x80 != 0 {
                size = (be32(&head[4..]), be32(&head[8..]));
                if size.0 == 0 || size.1 == 0 || size.0 > 8192 || size.1 > 8192 {
                    return Err(invalid("The phone reported an impossible screen size"));
                }
                crate::log!("video {}x{}", size.0, size.1);
                decoder = None;
                config_len = 0;
                delay = Delay::new();
                undecoded = 0;
                announced = false;
                self.gfx.lock().unwrap().begin_video(size);
                continue;
            }
            let len = be32(&head[8..]) as usize;
            if config_len + len > MAX_PACKET {
                return Err(invalid("Video packet too large"));
            }
            packet.resize(config_len + len, 0);
            s.read_exact(&mut packet[config_len..])?;
            if head[0] & 0x40 != 0 {
                // Parameter sets: decode them together with the picture that follows.
                config_len = packet.len();
                // Android encodes anything larger than 720x576 as BT.709 unless the stream says otherwise.
                let usual = ColorInfo { bt709: true, full_range: false };
                self.gfx.lock().unwrap().set_color(color_info(&packet).unwrap_or(usual));
                continue;
            }
            config_len = 0;
            if self.gfx.lock().unwrap().paused {
                asleep = true;
                if std::mem::take(&mut waiting) {
                    s.set_read_timeout(None)?;
                }
                continue;
            }
            let complete = head[0] & 0x20 != 0;
            if asleep && !complete {
                continue;
            }
            if std::mem::take(&mut asleep) {
                delay = Delay::new();
            }

            let arrived = Instant::now();
            let decoder = match &mut decoder {
                Some(d) => d,
                none => none.insert(Decoder::new(&device, size.0, size.1).map_err(io::Error::other)?),
            };
            let pts = i64::from_be_bytes(head[..8].try_into().unwrap()) & 0x1fff_ffff_ffff_ffff;
            if delay.add(pts, arrived) {
                crate::log!("the connection is too slow for this picture quality");
                self.mail.post(Event::TooSlow { session: self.id });
            }
            let (mut shown, mut held, mut lost) = (0, false, false);
            let screen = &self.gfx;
            let decoded = decoder.decode(&packet, pts, &mut |f, time| {
                    held |= time != pts;
                    let mut g = screen.lock().unwrap();
                    let r = match f {
                        Frame::Gpu { texture, slice } => g.frame_from_gpu(texture, slice),
                        Frame::Memory { nv12, width, height, stride } => g.frame_from_memory(nv12, width, height, stride),
                    };
                    match r {
                        Ok(()) => shown += 1,
                        Err(e) => {
                            crate::log!("draw: {e}");
                            lost |= gfx::lost(&e);
                        }
                    }
                });
            if lost {
                self.mail.post(Event::GpuLost);
                return Err(io::Error::other("The graphics card was reset"));
            }
            undecoded = if shown > 0 { 0 } else { undecoded + 1 };
            if (decoded.is_err() || undecoded >= 6) && decoder::avoid_gpu() {
                crate::log!("decoding on the processor from now on: {:?}", decoded.as_ref().err());
                return Err(io::Error::other("The graphics card couldn't decode the picture"));
            }
            if waiting && (decoded.is_err() || undecoded >= 6) {
                // Counts as the phone's word, so that the next attempt asks for a simpler picture.
                self.shared.went_wrong("This PC can't show the picture this phone sends.");
                return Err(invalid("undecodable"));
            }
            decoded.map_err(io::Error::other)?;
            if shown > 0 && !std::mem::replace(&mut announced, true) {
                self.mail.post(Event::VideoSize { session: self.id, size });
                if std::mem::take(&mut waiting) {
                    s.set_read_timeout(None)?;
                }
            }
            stats.add(arrived.elapsed(), shown, held, &mut delay, begin);
        }
    }
}

/// How late pictures arrive. The clocks of phone and PC are unrelated, so the fastest picture so far counts
/// as being on time.
struct Delay {
    begin: Instant,
    last: f64,
    fastest: f64,
    /// Milliseconds behind, for the log.
    recent: Vec<u32>,
    /// Pictures in a row that were far too late, and since when.
    late: u32,
    late_since: Instant,
    told: bool,
}

impl Delay {
    const TOO_LATE: f64 = 700.0;

    fn new() -> Delay {
        let now = Instant::now();
        Delay { begin: now, last: 0.0, fastest: f64::MAX, recent: Vec::new(), late: 0, late_since: now, told: false }
    }

    /// Returns true, once, when pictures keep arriving too late. A hiccup doesn't count: after one, the
    /// waiting pictures arrive all at once.
    fn add(&mut self, pts_us: i64, now: Instant) -> bool {
        let t = now.duration_since(self.begin).as_secs_f64() * 1000.0;
        let trip = t - pts_us as f64 / 1000.0;
        // Two clocks drift apart by up to 0.1 ms per second.
        self.fastest = (self.fastest + (t - self.last) * 1e-4).min(trip);
        self.last = t;
        let behind = trip - self.fastest;
        self.recent.push(behind.round() as u32);
        if behind < Self::TOO_LATE {
            self.late = 0;
            return false;
        }
        if self.late == 0 {
            self.late_since = now;
        }
        self.late += 1;
        let give_up = self.late >= 40 && now.duration_since(self.late_since) > Duration::from_millis(2500);
        give_up && !std::mem::replace(&mut self.told, true)
    }

    /// (typical, 99% within) since the last call.
    fn summary(&mut self) -> (u32, u32) {
        let mut r = std::mem::take(&mut self.recent);
        r.sort_unstable();
        let at = |part: usize| r.get(r.len() * part / 100).copied().unwrap_or(0);
        (at(50), at(99))
    }
}

/// Logs how quickly frames go from "received" to "handed to the compositor".
#[derive(Default)]
struct Stats {
    total: Duration,
    worst: Duration,
    packets: u32,
    frames: u32,
    /// Times the decoder kept a picture back instead of showing it at once.
    held: u32,
    started: bool,
}

impl Stats {
    fn add(&mut self, took: Duration, shown: u32, held: bool, delay: &mut Delay, begin: Instant) {
        if !self.started && shown > 0 {
            self.started = true;
            crate::log!("first picture after {:?}", begin.elapsed());
            return; // includes one-time decoder start-up
        }
        self.total += took;
        self.worst = self.worst.max(took);
        self.packets += 1;
        self.frames += shown;
        self.held += held as u32;
        if self.packets == 600 {
            let (typical, slow) = delay.summary();
            crate::log!(
                "600 packets, {} frames, {} held; decode+draw average {:?}, worst {:?}; on the way {typical} ms longer than the \
                 fastest, 99% within {slow} ms",
                self.frames,
                self.held,
                self.total / self.packets,
                self.worst
            );
            *self = Stats { started: true, ..Default::default() };
        }
    }
}

pub fn spawn(name: &str, f: impl FnOnce() + Send + 'static) {
    let _ = thread::Builder::new().name(name.into()).stack_size(256 << 10).spawn(f);
}

/// The character from "Could not inject char u+00a3".
fn cant_type(line: &str) -> Option<char> {
    let (_, code) = line.split_once("Could not inject char u+")?;
    u32::from_str_radix(code.trim(), 16).ok().and_then(char::from_u32).filter(|c| !c.is_control())
}

fn receive_audio(mut s: TcpStream, shared: &Shared) -> io::Result<()> {
    let mut id = [0u8; 4];
    s.read_exact(&mut id)?;
    if &id != b"\0raw" {
        crate::log!("the phone cannot share its audio (code {})", be32(&id));
        return Ok(());
    }
    let player = Player::start(false);
    *shared.player.lock().unwrap() = Some(player.clone());
    if shared.stop.load(Ordering::Relaxed) {
        player.stop();
        return Ok(());
    }
    let (mut head, mut buf) = ([0u8; 12], Vec::new());
    loop {
        s.read_exact(&mut head)?;
        let len = be32(&head[8..]) as usize;
        if len > 1 << 20 {
            return Err(invalid("Audio packet too large"));
        }
        buf.resize(len, 0);
        s.read_exact(&mut buf)?;
        if head[0] & 0x40 == 0 {
            player.push(&buf);
        }
    }
}

fn send_controls(mut s: TcpStream, rx: Receiver<Msg>) {
    let mut out = Vec::with_capacity(4096);
    while let Ok(first) = rx.recv() {
        // Whatever piled up while the last write was in progress goes out as one write, and
        // finger positions that are already outdated are skipped.
        let mut batch = vec![first];
        while let Ok(next) = rx.try_recv() {
            if batch.last().unwrap().superseded_by(&next) {
                batch.pop();
            }
            batch.push(next);
        }
        out.clear();
        batch.iter().for_each(|m| m.write(&mut out));
        if s.write_all(&out).is_err() {
            return;
        }
    }
}

/// Starts adb if needed, then reports phones as they come and go.
pub fn watch_devices(mail: Mailbox, started_adb: Arc<AtomicBool>) {
    spawn("devices", move || loop {
        match adb::ensure_server() {
            Ok(started) => {
                started_adb.fetch_or(started, Ordering::Relaxed);
                let _ = adb::track_devices(|d| mail.post(Event::Devices(d)));
            }
            Err(e) => {
                crate::log!("adb: {e}");
                mail.post(Event::AdbProblem(e.to_string()));
            }
        }
        thread::sleep(Duration::from_secs(2));
    });
}

/// Holds the commands that put the phone's own rotation setting back.
const TURNED: &str = "/data/local/tmp/kagami-turned";

/// Turns the phone's screen by setting its rotation lock. The phone puts its own setting back when this is dropped,
/// and also when the connection breaks: that is why it runs there, and why it ignores being hung up on.
pub struct Turn {
    pub serial: String,
    /// The last shape asked for: true is wider than high.
    pub wide: bool,
    tx: Sender<bool>,
}

impl Turn {
    pub fn start(serial: String, wide: bool) -> Turn {
        let (tx, rx) = channel::<bool>();
        let to = serial.clone();
        spawn("turn", move || {
            // Rotation 0 is upright for phones, but the wide way up for most tablets; the screen's own size tells.
            let helper = format!(
                "exec:trap '' HUP TERM PIPE; R={TURNED}; [ -f $R ] && . $R; \
                 a=$(settings get system accelerometer_rotation); u=$(settings get system user_rotation); \
                 case $a in 0|1) ;; *) a=1;; esac; case $u in [0-3]) ;; *) u=0;; esac; \
                 echo \"settings put system user_rotation $u; settings put system accelerometer_rotation $a; rm -f $R\" > $R; \
                 s=$(wm size); s=${{s#*: }}; w=${{s%%x*}}; h=${{s#*x}}; h=${{h%%[!0-9]*}}; n=0; [ \"$w\" -gt \"$h\" ] && n=1; \
                 while read v; do settings put system accelerometer_rotation 0; settings put system user_rotation $((v ^ n)); \
                 done; sleep 1; . $R"
            );
            let run = || -> io::Result<()> {
                let mut s = adb::open(&to, &helper)?;
                for wide in rx {
                    s.write_all(if wide { b"1\n" } else { b"0\n" })?;
                }
                Ok(())
            };
            if let Err(e) = run() {
                crate::log!("rotating: {e}");
            }
        });
        let _ = tx.send(wide);
        Turn { serial, wide, tx }
    }

    pub fn ask(&mut self, wide: bool) {
        self.wide = wide;
        let _ = self.tx.send(wide);
    }
}

/// Something to copy into the phone's Download folder.
struct Parcel {
    /// Path below the Download folder, with forward slashes.
    name: String,
    data: Data,
}

enum Data {
    File(PathBuf),
    Memory(Vec<u8>),
}

const DOWNLOADS: &str = "/sdcard/Download";

/// Files are sent one lot after the other. Two at once could pick the same free name, or install each other's app.
static SENDING: Mutex<()> = Mutex::new(());

/// The last part of a path. A whole drive has none.
fn name_of(path: &Path) -> String {
    path.file_name().map_or("Files".into(), |n| n.to_string_lossy().into_owned())
}

/// Installs .apk files and copies everything else, folders included, to the phone's Download folder.
pub fn send_files(serial: String, files: Vec<PathBuf>, tx: Sender<Msg>, mail: Mailbox) {
    spawn("files", move || {
        let _turn = SENDING.lock().unwrap();
        let (apps, files): (Vec<_>, Vec<_>) =
            files.into_iter().partition(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("apk")) && p.is_file());
        for app in apps {
            let name = name_of(&app);
            let text = install(&serial, &app, &name, mail).unwrap_or_else(|e| {
                crate::log!("installing: {e}");
                format!("Couldn't install {name}: {}", adb::plain(&e))
            });
            mail.post(Event::Toast(text));
        }
        let mut parcels = Vec::new();
        for path in files {
            let name = name_of(&path);
            pack(path, name, &mut parcels);
        }
        deliver(&serial, parcels, &tx, mail);
    });
}

/// Copies the picture on the clipboard to the phone.
pub fn send_picture(serial: String, name: String, tx: Sender<Msg>, mail: Mailbox) {
    spawn("files", move || {
        // First of all, because by the time it is this one's turn, something else may have been copied.
        let picture = unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let picture = crate::clipboard::picture();
            CoUninitialize();
            picture
        };
        let Some(png) = picture else {
            return mail.post(Event::Toast("Couldn't read the copied picture".into()));
        };
        let _turn = SENDING.lock().unwrap();
        deliver(&serial, vec![Parcel { name, data: Data::Memory(png) }], &tx, mail);
    });
}

/// Lists a file, or everything inside a folder. Links are left out: they could lead round in circles.
fn pack(path: PathBuf, name: String, out: &mut Vec<Parcel>) {
    let mut todo = vec![(path, name)];
    while let Some((path, name)) = todo.pop() {
        match std::fs::read_dir(&path) {
            Ok(inside) => {
                for e in inside.flatten().filter(|e| e.file_type().is_ok_and(|t| !t.is_symlink())) {
                    todo.push((e.path(), format!("{name}/{}", e.file_name().to_string_lossy())));
                }
            }
            Err(_) => out.push(Parcel { name, data: Data::File(path) }),
        }
    }
}

/// "photo.jpg" -> "photo (1).jpg"
fn numbered(name: &str, n: u32) -> String {
    match name.rsplit_once('.') {
        Some((stem, ending)) if !stem.is_empty() => format!("{stem} ({n}).{ending}"),
        _ => format!("{name} ({n})"),
    }
}

/// Picks a name that is still free, so nothing is ever overwritten.
pub fn free_name(name: &str, mut taken: impl FnMut(&str) -> io::Result<bool>) -> io::Result<String> {
    let mut free = name.to_string();
    let mut n = 0;
    while taken(&free)? {
        n += 1;
        free = numbered(name, n);
    }
    Ok(free)
}

fn deliver(serial: &str, parcels: Vec<Parcel>, tx: &Sender<Msg>, mail: Mailbox) {
    let count = parcels.len();
    let label = parcels.first().map_or(String::new(), |p| p.name.clone());
    // A folder's files share one new name for the folder.
    let mut tops: Vec<(String, String)> = Vec::new();
    let mut problem = None;
    let mut sent = 0;
    for (i, p) in parcels.into_iter().enumerate() {
        let what = if count == 1 { p.name.clone() } else { format!("{} of {count}", i + 1) };
        match send_parcel(serial, p, &what, &mut tops, mail) {
            Ok(remote) => {
                sent += 1;
                let _ = tx.send(Msg::ScanFile(remote));
            }
            Err(e) => {
                crate::log!("sending: {e}");
                problem.get_or_insert(adb::plain(&e));
            }
        }
    }
    mail.post(Event::Toast(match problem {
        Some(e) if count == 1 => format!("Couldn't send {label}: {e}"),
        Some(e) => format!("Sent {sent} of {count} files. {e}"),
        None if count == 0 => "That folder is empty".into(),
        None if count == 1 => format!("Sent {label} to Downloads"),
        None => format!("Sent {count} files to Downloads"),
    }));
}

fn send_parcel(serial: &str, p: Parcel, what: &str, tops: &mut Vec<(String, String)>, mail: Mailbox) -> io::Result<String> {
    let (top, rest) = p.name.split_once('/').map_or((p.name.as_str(), None), |(t, r)| (t, Some(r)));
    let renamed = match tops.iter().find(|t| rest.is_some() && t.0 == top) {
        Some(t) => t.1.clone(),
        None => {
            let free = free_name(top, |n| adb::exists(serial, &format!("{DOWNLOADS}/{n}")))?;
            tops.push((top.into(), free.clone()));
            free
        }
    };
    let remote = match rest {
        Some(r) => format!("{DOWNLOADS}/{renamed}/{r}"),
        None => format!("{DOWNLOADS}/{renamed}"),
    };
    match p.data {
        Data::File(path) => {
            let file = File::open(path)?;
            let size = file.metadata()?.len();
            adb::push(serial, file, &remote, true, progress(what, size, mail))?;
        }
        Data::Memory(bytes) => adb::push(serial, &bytes[..], &remote, true, progress(what, bytes.len() as u64, mail))?,
    }
    Ok(remote)
}

fn progress(what: &str, size: u64, mail: Mailbox) -> impl FnMut(u64) {
    let (what, mut last) = (what.to_string(), Instant::now());
    move |sent| {
        if last.elapsed() > Duration::from_millis(400) {
            last = Instant::now();
            mail.post(Event::Toast(format!("Sending {what}: {}%", sent * 100 / size.max(1))));
        }
    }
}

fn install(serial: &str, path: &Path, name: &str, mail: Mailbox) -> io::Result<String> {
    const TEMP: &str = "/data/local/tmp/kagami-install.apk";
    let file = File::open(path)?;
    let size = file.metadata()?.len();
    adb::push(serial, file, TEMP, true, progress(name, size, mail))?;
    mail.post(Event::Toast(format!("Installing {name}")));
    let out = adb::shell(serial, &format!("pm install -r {TEMP}; rm -f {TEMP}"))?;
    if out.contains("Success") {
        Ok(format!("Installed {name}"))
    } else {
        Err(io::Error::other(truncate(out.trim(), 120).to_string()))
    }
}

/// The web address in `text`, if that is all it holds. Safe to put between single quotes in a shell command.
pub fn web_link(text: &str) -> Option<String> {
    let t = text.trim();
    let web = ["http://", "https://"].iter().any(|p| t.len() > p.len() && t.get(..p.len()).is_some_and(|s| s.eq_ignore_ascii_case(p)));
    (web && t.len() < 4000 && !t.contains(|c: char| c.is_whitespace() || c.is_control())).then(|| t.replace('\'', "%27"))
}

/// Opens a web address, or the Downloads list when there is none, on the phone.
pub fn show_on_phone(serial: String, link: Option<String>, mail: Mailbox) {
    spawn("show", move || {
        let what = match link {
            Some(l) => format!("android.intent.action.VIEW -d '{l}'"),
            None => "android.intent.action.VIEW_DOWNLOADS".into(),
        };
        let text = match adb::shell(&serial, &format!("am start -a {what}")) {
            Ok(out) if out.contains("Error") => "The phone has no app for that".to_string(),
            Ok(_) => return,
            Err(e) => adb::plain(&e),
        };
        mail.post(Event::Toast(text));
    });
}

/// Saves a full-resolution screenshot into `folder`.
pub fn screenshot(serial: String, folder: PathBuf, file: String, mail: Mailbox) {
    spawn("screenshot", move || {
        let save = || -> io::Result<()> {
            // Phones with two screens also print a warning, which would end up in the picture.
            let png = adb::exec(&serial, "screencap -p 2>/dev/null")?;
            if !png.starts_with(b"\x89PNG") {
                return Err(invalid("the phone did not return a picture"));
            }
            std::fs::create_dir_all(&folder)?;
            let name = free_name(&file, |n| Ok(folder.join(n).exists()))?;
            File::create_new(folder.join(name))?.write_all(&png)
        };
        mail.post(Event::Toast(match save() {
            Ok(()) => "Screenshot saved to Pictures".into(),
            Err(e) => format!("Screenshot failed: {}", adb::plain(&e)),
        }));
    });
}

/// Switches a USB-connected phone to Wi-Fi.
pub fn go_wireless(serial: String, mail: Mailbox) {
    spawn("go-wireless", move || {
        let attempt = || -> io::Result<(String, String)> {
            // The cable leaves no doubt which phone this is.
            let id = adb::identity(&serial).unwrap_or_default();
            let ip = find_ip(&adb::shell(&serial, "ip -f inet addr show")?)
                .ok_or_else(|| io::Error::other("connect the phone to Wi-Fi first"))?;
            adb::open(&serial, "tcpip:5555")?.read_to_end(&mut Vec::new())?;
            let addr = format!("{ip}:5555");
            for _ in 0..6 {
                thread::sleep(Duration::from_millis(1000));
                if connect_wifi(&addr) {
                    return Ok((addr, id));
                }
            }
            Err(io::Error::other("the PC can't reach the phone over Wi-Fi"))
        };
        mail.post(match attempt() {
            Ok((addr, id)) => Event::Wireless { addr, id },
            Err(e) => Event::Toast(format!("Wi-Fi: {}", adb::plain(&e))),
        });
    });
}

/// The phone's address on its Wi-Fi network. Mobile data, VPNs and hotspots have addresses too, but the PC
/// can't reach the phone there. Nearly every phone calls its Wi-Fi "wlan0".
fn find_ip(text: &str) -> Option<String> {
    let (mut found, mut on) = (Vec::new(), "");
    for line in text.lines() {
        if let Some(after) = line.trim_start().strip_prefix("inet ") {
            let ip = after.split(['/', ' ']).next().and_then(|ip| ip.parse::<std::net::Ipv4Addr>().ok());
            found.extend(ip.map(|ip| (on, ip)));
        } else if let Some((_, rest)) = line.split_once(": ").filter(|_| !line.starts_with(' ')) {
            on = rest.split([':', '@']).next().unwrap_or("");
        }
    }
    let names = ["wlan0", "wlan", "wifi", "wl", "mlan", "eth"];
    names.iter().find_map(|n| found.iter().find(|f| f.0.starts_with(n))).map(|f| f.1.to_string())
}

pub fn connect_wifi(addr: &str) -> bool {
    match adb::host(&format!("host:connect:{addr}")) {
        Ok(reply) => reply.starts_with("connected") || reply.starts_with("already"),
        Err(_) => false,
    }
}

/// Keeps trying a phone last seen on Wi-Fi until `stop` is set.
pub fn seek_wifi(addr: String, stop: Arc<AtomicBool>) {
    spawn("seek-wifi", move || {
        while !stop.load(Ordering::Relaxed) && !connect_wifi(&addr) {
            for _ in 0..16 {
                thread::sleep(Duration::from_millis(500));
                if stop.load(Ordering::Relaxed) {
                    return;
                }
            }
        }
    });
}

pub struct Pairing {
    /// Text of the QR code the phone scans.
    pub qr: String,
    stop: Arc<AtomicBool>,
}

impl Pairing {
    /// Shows up on the phone as "Pair device with QR code". The phone then advertises itself
    /// under the name from the code, and adb pairs using the password from the code.
    pub fn start(mail: Mailbox, started_adb: Arc<AtomicBool>) -> Pairing {
        let name = format!("studio-{:08x}", random_u32());
        let password = format!("{:08x}{:08x}", random_u32(), random_u32());
        let qr = format!("WIFI:T:ADB;S:{name};P:{password};;");
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        spawn("pairing", move || {
            // An empty list ends the current session properly before adb restarts.
            match adb::search_network(|| mail.post(Event::Devices(Vec::new()))) {
                Ok(started) => _ = started_adb.fetch_or(started, Ordering::Relaxed),
                Err(e) => return mail.post(Event::Paired(Err(e.to_string()))),
            }
            while !stopped.load(Ordering::Relaxed) {
                let found = adb::mdns_services().unwrap_or_default();
                if let Some(s) = found.iter().find(|s| s.name == name && s.kind == "_adb-tls-pairing._tcp") {
                    let result = match adb::host(&format!("host:pair:{password}:{}", s.addr)) {
                        Ok(r) if r.starts_with("Successfully") => Ok(()),
                        Ok(r) => Err(r),
                        Err(e) => Err(e.to_string()),
                    };
                    if result.is_ok() {
                        connect_paired(&s.addr);
                    }
                    mail.post(Event::Paired(result));
                    return;
                }
                thread::sleep(Duration::from_millis(700));
            }
        });
        Pairing { qr, stop }
    }
}

impl Drop for Pairing {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// adb normally connects to a newly paired phone by itself; this covers the times it doesn't.
fn connect_paired(pairing_addr: &str) {
    let ip = pairing_addr.rsplit_once(':').map_or(pairing_addr, |p| p.0);
    for i in 0..10 {
        thread::sleep(Duration::from_millis(500));
        let services = adb::mdns_services().unwrap_or_default();
        let same = |s: &&adb::MdnsService| {
            s.kind == "_adb-tls-connect._tcp" && s.addr.rsplit_once(':').is_some_and(|a| a.0 == ip)
        };
        let Some(s) = services.iter().find(same) else { continue };
        // Connecting a second time would list the same phone twice, so adb gets a moment to do it.
        if adb::host("host:devices").is_ok_and(|d| d.contains(&s.name)) {
            return;
        }
        if i >= 5 {
            connect_wifi(&s.addr);
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_wifi_address() {
        let t = "30: wlan0: <BROADCAST,MULTICAST,UP> mtu 1500\n    inet 192.168.1.42/24 brd 192.168.1.255 scope global wlan0\n";
        assert_eq!(find_ip(t).as_deref(), Some("192.168.1.42"));
        assert_eq!(find_ip(""), None);
        let part = |name: &str, ip: &str| format!("7: {name}: <UP> mtu 1500\r\n    inet {ip}/24 scope global {name}\r\n");
        let all = [("lo", "127.0.0.1"), ("rmnet_data0@rmnet_ipa0", "10.9.8.7"), ("swlan0", "192.168.43.1"), ("tun0", "10.0.0.2")];
        let others: String = all.iter().map(|(n, ip)| part(n, ip)).collect();
        assert_eq!(find_ip(&others), None, "only addresses the PC can't reach");
        assert_eq!(find_ip(&(others.clone() + &part("wlan1", "192.168.1.8"))).as_deref(), Some("192.168.1.8"));
        assert_eq!(find_ip(&(others + &part("wlan1", "1.1.1.1") + &part("wlan0", "1.1.1.2"))).as_deref(), Some("1.1.1.2"));
    }

    #[test]
    fn characters_the_phone_cannot_type() {
        assert_eq!(cant_type("[server] WARN: Could not inject char u+00a3"), Some('£'));
        assert_eq!(cant_type("[server] WARN: Could not inject char u+0009"), None);
        assert_eq!(cant_type("[server] WARN: Could not inject char u+d83d"), None);
        assert_eq!(cant_type("[server] INFO: Device: x"), None);
    }

    #[test]
    fn random_numbers_differ() {
        let mut n: Vec<_> = (0..64).map(|_| random_u32()).collect();
        n.sort();
        n.dedup();
        assert!(n.len() >= 63);
    }

    #[test]
    fn only_a_lasting_delay_counts_as_too_slow() {
        // Each picture was taken 16 ms after the one before and arrives `late(i)` ms after that.
        let run = |late: &dyn Fn(u64) -> u64| {
            let mut d = Delay::new();
            let begin = d.begin;
            let told: Vec<u64> = (0..1200)
                .filter(|&i| d.add(i as i64 * 16_000 + 5_000_000_000, begin + Duration::from_millis(i * 16 + late(i))))
                .collect();
            (told, d.summary())
        };
        let (told, (typical, slow)) = run(&|i| if i % 50 == 0 { 90 } else { 20 });
        assert_eq!((told, typical, slow), (vec![], 0, 70));
        // A three second gap, after which everything that waited arrives at once.
        assert_eq!(run(&|i| if (300..487).contains(&i) { (487 - i) * 16 } else { 20 }).0, []);
        // A connection half as fast as needed: once, and before it is seconds behind.
        let told = run(&|i| 20 + i * 16).0;
        assert_eq!(told.len(), 1);
        assert!((100..200).contains(&told[0]), "{told:?}");
    }

    #[test]
    fn names_that_are_taken_get_a_number() {
        let on_phone = ["a.jpg", "a (1).jpg", "Trip", ".nomedia"];
        let pick = |n: &str| free_name(n, |x| Ok(on_phone.contains(&x))).unwrap();
        assert_eq!(pick("b.jpg"), "b.jpg");
        assert_eq!(pick("a.jpg"), "a (2).jpg");
        assert_eq!(pick("Trip"), "Trip (1)");
        assert_eq!(pick(".nomedia"), ".nomedia (1)");
        assert!(free_name("a", |_| Err(io::Error::other("gone"))).is_err());
    }

    #[test]
    fn folders_are_unpacked() {
        let dir = std::env::temp_dir().join(format!("kagami-pack-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("in/deep")).unwrap();
        std::fs::write(dir.join("one.txt"), "1").unwrap();
        std::fs::write(dir.join("in/deep/two.txt"), "2").unwrap();
        let mut out = Vec::new();
        pack(dir.clone(), "Trip".into(), &mut out);
        let mut names: Vec<_> = out.into_iter().map(|p| p.name).collect();
        names.sort();
        assert_eq!(names, ["Trip/in/deep/two.txt", "Trip/one.txt"]);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!((name_of(Path::new("E:\\")), name_of(Path::new("E:\\a\\b.txt"))), ("Files".into(), "b.txt".into()));
    }

    #[test]
    fn only_plain_web_links_reach_the_phone() {
        assert_eq!(web_link(" https://example.com/a?b=c&d=e#f \n").as_deref(), Some("https://example.com/a?b=c&d=e#f"));
        assert_eq!(web_link("HTTP://EXAMPLE.COM").as_deref(), Some("HTTP://EXAMPLE.COM"));
        assert_eq!(web_link("https://e.com/it's;rm -rf"), None);
        assert_eq!(web_link("https://e.com/';reboot;'").as_deref(), Some("https://e.com/%27;reboot;%27"));
        for bad in ["", "https://", "hello", "see https://e.com", "file:///sdcard/x", "ééééééééé", "intent://x"] {
            assert_eq!(web_link(bad), None, "{bad}");
        }
    }
}
