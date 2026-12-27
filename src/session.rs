//! One live connection to a phone: starts the phone-side server, then runs video, audio and
//! control on their own threads. Every thread sleeps in a socket read when nothing happens.

use crate::adb::{self, Device};
use crate::audio::Player;
use crate::config::Quality;
use crate::control::{read_device_msg, truncate, DeviceMsg, Msg};
use crate::decoder::{Decoder, Frame};
use crate::gfx::Gfx;
use crate::sps::{color_info, ColorInfo};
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
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows::Win32::System::Threading::AvSetMmThreadCharacteristicsW;
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

/// Must match adb::PHONE_SERVER exactly: the server refuses other versions.
const SERVER_VERSION: &str = "5.2";
const SERVER_PATH: &str = "/data/local/tmp/kagami-server.jar";
const MAX_PACKET: usize = 32 << 20;

pub const WM_EVENT: u32 = WM_APP + 1;

/// Things background threads tell the window.
#[derive(Debug)]
pub enum Event {
    Devices(Vec<Device>),
    AdbProblem(String),
    VideoSize { session: u32, size: (u32, u32) },
    Ended { session: u32, reason: Option<String> },
    Clipboard(String),
    Toast(String),
    Paired(Result<(), String>),
    /// The phone shows its screen but refuses clicks and typing.
    InputBlocked,
    UpdateFound(crate::update::Release),
    UpdateProgress(u32),
    /// Path of the program that now is the new version.
    Updated(Result<PathBuf, String>),
    Wireless(String),
}

/// Delivers events to the window's message loop from any thread.
#[derive(Clone, Copy)]
pub struct Mailbox(pub isize);

impl Mailbox {
    pub fn post(self, e: Event) {
        let p = Box::into_raw(Box::new(e));
        unsafe {
            if PostMessageW(Some(HWND(self.0 as _)), WM_EVENT, WPARAM(0), LPARAM(p as isize)).is_err() {
                drop(Box::from_raw(p));
            }
        }
    }
}

#[derive(Clone, Copy)]
pub struct Options {
    pub quality: Quality,
    pub audio: bool,
    pub screen_off: bool,
    pub fps: u32,
}

#[derive(Default)]
struct Shared {
    stop: AtomicBool,
    sockets: Mutex<Vec<TcpStream>>,
    player: Mutex<Option<Arc<Player>>>,
    last_error: Mutex<Option<String>>,
}

impl Shared {
    fn keep(&self, s: &TcpStream) -> io::Result<()> {
        self.sockets.lock().unwrap().push(s.try_clone()?);
        Ok(())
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
        let run = Run { id, serial: device.serial.clone(), opts, gfx, mail, shared: shared.clone() };
        if opts.screen_off {
            let _ = tx.send(Msg::SetDisplayPower(false));
        }
        let _ = thread::Builder::new().name("video".into()).spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                let mut task = 0;
                let _ = AvSetMmThreadCharacteristicsW(w!("Playback"), &mut task);
            }
            let result = run.go(rx);
            let stopped = run.shared.stop.load(Ordering::Relaxed);
            run.shared.close();
            let reason = result.err().filter(|_| !stopped).map(|e| {
                run.shared.last_error.lock().unwrap().take().unwrap_or_else(|| e.to_string())
            });
            crate::log!("session {id} ended: {reason:?}");
            mail.post(Event::Ended { session: id, reason });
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

fn invalid(m: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, m.into())
}

fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

fn random_u32() -> u32 {
    use std::hash::{BuildHasher, Hasher};
    std::hash::RandomState::new().build_hasher().finish() as u32
}

impl Run {
    fn go(&self, rx: Receiver<Msg>) -> io::Result<()> {
        let begin = Instant::now();
        adb::push(&self.serial, adb::PHONE_SERVER, SERVER_PATH, |_| {})?;

        let scid = random_u32() & 0x7fff_ffff;
        let (max_size, bit_rate) = self.opts.quality.params();
        let cmd = format!(
            "shell:CLASSPATH={SERVER_PATH} app_process / com.genymobile.scrcpy.Server {SERVER_VERSION} \
             scid={scid:08x} log_level=info tunnel_forward=true send_dummy_byte=false \
             max_size={max_size} video_bit_rate={bit_rate} max_fps={} audio={} audio_codec=raw keep_active=true",
            self.opts.fps, self.opts.audio
        );
        let console = adb::open(&self.serial, &cmd)?;
        self.shared.keep(&console)?;
        let exited = Arc::new(AtomicBool::new(false));
        {
            let (exited, shared, mail) = (exited.clone(), self.shared.clone(), self.mail);
            let mut blocked = false;
            spawn("server-log", move || {
                for line in BufReader::new(console).lines().map_while(Result::ok) {
                    let line = line.trim_end();
                    // Android names this permission when a phone needs a second switch for clicks. From then on
                    // the phone repeats it for every touch, so nothing more is logged.
                    if line.contains("INJECT_EVENTS") && !std::mem::replace(&mut blocked, true) {
                        mail.post(Event::InputBlocked);
                    } else if blocked {
                        continue;
                    }
                    crate::log!("phone: {line}");
                    if let Some(e) = line.strip_prefix("[server] ERROR: ") {
                        *shared.last_error.lock().unwrap() = Some(e.to_string());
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
        video.read_exact(&mut name)?;
        crate::log!("connected to {} in {:?}", String::from_utf8_lossy(&name).trim_end_matches('\0'), begin.elapsed());
        self.receive_video(video, begin)
    }

    fn receive_video(&self, mut s: TcpStream, begin: Instant) -> io::Result<()> {
        let mut codec = [0u8; 4];
        s.read_exact(&mut codec)?;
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
        loop {
            s.read_exact(&mut head)?;
            if head[0] & 0x80 != 0 {
                size = (be32(&head[4..]), be32(&head[8..]));
                if size.0 == 0 || size.1 == 0 || size.0 > 8192 || size.1 > 8192 {
                    return Err(invalid("The phone reported an impossible screen size"));
                }
                crate::log!("video {}x{}", size.0, size.1);
                decoder = None;
                config_len = 0;
                self.gfx.lock().unwrap().begin_video(size);
                self.mail.post(Event::VideoSize { session: self.id, size });
                continue;
            }
            let len = be32(&head[8..]) as usize;
            if len > MAX_PACKET {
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

            let arrived = Instant::now();
            let decoder = match &mut decoder {
                Some(d) => d,
                none => none.insert(Decoder::new(&device, size.0, size.1).map_err(io::Error::other)?),
            };
            let pts = i64::from_be_bytes(head[..8].try_into().unwrap()) & 0x1fff_ffff_ffff_ffff;
            let mut shown = 0;
            let gfx = &self.gfx;
            decoder
                .decode(&packet, pts, &mut |f| {
                    let mut g = gfx.lock().unwrap();
                    let r = match f {
                        Frame::Gpu { texture, slice } => g.frame_from_gpu(texture, slice),
                        Frame::Memory { nv12, width, height, stride } => g.frame_from_memory(nv12, width, height, stride),
                    };
                    match r {
                        Ok(()) => shown += 1,
                        Err(e) => crate::log!("draw: {e}"),
                    }
                })
                .map_err(io::Error::other)?;
            stats.add(arrived.elapsed(), shown, begin);
        }
    }
}

/// Logs how quickly frames go from "received" to "handed to the compositor".
#[derive(Default)]
struct Stats {
    total: Duration,
    worst: Duration,
    packets: u32,
    frames: u32,
    started: bool,
}

impl Stats {
    fn add(&mut self, took: Duration, shown: u32, begin: Instant) {
        if !self.started && shown > 0 {
            self.started = true;
            crate::log!("first picture after {:?}", begin.elapsed());
            return; // includes one-time decoder start-up
        }
        self.total += took;
        self.worst = self.worst.max(took);
        self.packets += 1;
        self.frames += shown;
        if self.packets == 600 {
            crate::log!(
                "600 packets, {} frames, decode+draw average {:?}, worst {:?}",
                self.frames,
                self.total / self.packets,
                self.worst
            );
            *self = Stats { started: true, ..Default::default() };
        }
    }
}

fn spawn(name: &str, f: impl FnOnce() + Send + 'static) {
    let _ = thread::Builder::new().name(name.into()).stack_size(256 << 10).spawn(f);
}

fn receive_audio(mut s: TcpStream, shared: &Shared) -> io::Result<()> {
    let mut id = [0u8; 4];
    s.read_exact(&mut id)?;
    if &id != b"\0raw" {
        crate::log!("the phone cannot share its audio (code {})", be32(&id));
        return Ok(());
    }
    let player = Player::start();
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

/// Installs .apk files and copies everything else to the phone's Download folder.
pub fn send_files(serial: String, files: Vec<PathBuf>, tx: Sender<Msg>, mail: Mailbox) {
    spawn("files", move || {
        for path in files {
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let text = send_file(&serial, &path, &name, &tx, mail).unwrap_or_else(|e| {
                crate::log!("sending {name}: {e}");
                format!("Couldn't send {name}: {e}")
            });
            mail.post(Event::Toast(text));
        }
    });
}

fn send_file(serial: &str, path: &Path, name: &str, tx: &Sender<Msg>, mail: Mailbox) -> io::Result<String> {
    if path.is_dir() {
        return Err(io::Error::other("folders aren't supported"));
    }
    let file = File::open(path)?;
    let size = file.metadata()?.len().max(1);
    let mut last = Instant::now();
    let progress = |sent: u64| {
        if last.elapsed() > Duration::from_millis(400) {
            last = Instant::now();
            mail.post(Event::Toast(format!("Sending {name}: {}%", sent * 100 / size)));
        }
    };
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("apk")) {
        const TEMP: &str = "/data/local/tmp/kagami-install.apk";
        adb::push(serial, file, TEMP, progress)?;
        mail.post(Event::Toast(format!("Installing {name}")));
        let out = adb::shell(serial, &format!("pm install -r {TEMP}; rm -f {TEMP}"))?;
        return if out.contains("Success") {
            Ok(format!("Installed {name}"))
        } else {
            Err(io::Error::other(truncate(out.trim(), 120).to_string()))
        };
    }
    let remote = format!("/sdcard/Download/{name}");
    adb::push(serial, file, &remote, progress)?;
    let _ = tx.send(Msg::ScanFile(remote));
    Ok(format!("Sent {name} to Downloads"))
}

/// Saves a full-resolution screenshot into `folder`.
pub fn screenshot(serial: String, folder: PathBuf, file: String, mail: Mailbox) {
    spawn("screenshot", move || {
        let save = || -> io::Result<()> {
            let png = adb::exec(&serial, "screencap -p")?;
            if !png.starts_with(b"\x89PNG") {
                return Err(invalid("the phone did not return a picture"));
            }
            std::fs::create_dir_all(&folder)?;
            std::fs::write(folder.join(&file), png)
        };
        mail.post(Event::Toast(match save() {
            Ok(()) => "Screenshot saved to Pictures".into(),
            Err(e) => format!("Screenshot failed: {e}"),
        }));
    });
}

/// Switches a USB-connected phone to Wi-Fi.
pub fn go_wireless(serial: String, mail: Mailbox) {
    spawn("go-wireless", move || {
        let attempt = || -> io::Result<String> {
            let ip = find_ip(&adb::shell(&serial, "ip -f inet addr show wlan0")?)
                .ok_or_else(|| io::Error::other("connect the phone to Wi-Fi first"))?;
            adb::open(&serial, "tcpip:5555")?.read_to_end(&mut Vec::new())?;
            let addr = format!("{ip}:5555");
            for _ in 0..6 {
                thread::sleep(Duration::from_millis(1000));
                if connect_wifi(&addr) {
                    return Ok(addr);
                }
            }
            Err(io::Error::other("the PC can't reach the phone over Wi-Fi"))
        };
        mail.post(match attempt() {
            Ok(addr) => Event::Wireless(addr),
            Err(e) => Event::Toast(format!("Wi-Fi: {e}")),
        });
    });
}

fn find_ip(text: &str) -> Option<String> {
    let after = text.split("inet ").nth(1)?;
    let ip = after.split(['/', ' ']).next()?;
    ip.parse::<std::net::Ipv4Addr>().ok().map(|i| i.to_string())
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
    for _ in 0..8 {
        thread::sleep(Duration::from_millis(500));
        let services = adb::mdns_services().unwrap_or_default();
        let same = |s: &&adb::MdnsService| {
            s.kind == "_adb-tls-connect._tcp" && s.addr.rsplit_once(':').is_some_and(|a| a.0 == ip)
        };
        if let Some(s) = services.iter().find(same) {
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
        assert_eq!(find_ip("Device \"wlan0\" does not exist."), None);
    }
}
