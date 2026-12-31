//! A pretend phone for testing without hardware. It speaks the adb server protocol on its own
//! port, behaves like scrcpy-server 5.2, streams real H.264, and logs all input it receives.
//!
//!   cargo run --example mock_phone -- <port> <log file> [still|moving] [unauthorized] [unplugged] [clip] [notaps] [slow]
//!       [noencoder] [nopicture] [silent] [garbage] [unreadable] [upright]
//!       [call|appcall|deafcall|oldcall] [notices] [slowfiles] [nohelper] [wifi] [stranger] [pushy]
//!
//! With "call" it rings two seconds after Kagami's helper starts; "appcall" is one that only its app can answer,
//! "deafcall" one whose sound the phone doesn't give away after all, and "oldcall" one on a phone that says so at once.
//!
//! With "wifi" it is already reachable at its network address, and "stranger" is another phone at that address.
//! "pushy" starts to talk although nobody asked for it.
//!
//! Then start Kagami with ANDROID_ADB_SERVER_PORT=<port>.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read, Write};
use std::mem::ManuallyDrop;
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use windows::core::Interface;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Variant::VARIANT;

const WIFI: &str = "192.0.2.7:5555";
const NO_TAPS: &[u8] = b"[server] ERROR: Could not invoke method\r\n\
    java.lang.reflect.InvocationTargetException\r\n\
    Caused by: java.lang.SecurityException: Injecting input events requires the caller (or the source of the \
    instrumentation, if any) to have the INJECT_EVENTS permission.\r\n\tat android.os.Parcel.createExceptionOrNull\r\n";

#[derive(Default)]
struct Phone {
    log: Mutex<Option<File>>,
    /// scid -> number of sockets opened so far, and the options the server was started with
    servers: Mutex<HashMap<String, (u32, HashMap<String, String>, Instant)>>,
    landscape: AtomicBool,
    unauthorized: AtomicBool,
    unplugged: AtomicBool,
    moving: AtomicBool,
    /// Announce a clipboard change. Off by default: it replaces the real Windows clipboard.
    clip: AtomicBool,
    /// Refuse touches like phones that need a second switch, and say so where the real server does.
    notaps: AtomicBool,
    console: Mutex<Option<TcpStream>>,
    /// Deliver pictures at half the needed speed unless the lowest quality is asked for.
    slow: AtomicBool,
    /// Only the encoder Android itself brings along works.
    noencoder: AtomicBool,
    /// Send no picture unless less is asked of the encoder.
    nopicture: AtomicBool,
    /// Accept the connection, then say nothing at all, unless less is asked of the encoder.
    silent: AtomicBool,
    /// Send one picture no decoder understands, the first time.
    garbage: AtomicBool,
    /// Send only such pictures.
    unreadable: AtomicBool,
    /// Show an app that doesn't turn.
    upright: AtomicBool,
    /// Switched to Wi-Fi with "tcpip:5555"; then also listed under its network address once connected.
    tcpip: AtomicBool,
    on_wifi: AtomicBool,
    /// The options that need nothing more than being looked up.
    options: Vec<String>,
    /// finger position in video pixels, or u32::MAX
    finger: [AtomicU32; 2],
    generation: AtomicU32,
}

impl Phone {
    fn log(&self, s: impl AsRef<str>) {
        if let Some(f) = self.log.lock().unwrap().as_mut() {
            let _ = writeln!(f, "{}", s.as_ref());
        }
    }
    fn has(&self, option: &str) -> bool {
        self.options.iter().any(|o| o == option)
    }
    fn size(&self, max: u32) -> (u32, u32) {
        let (w, h) = ((1080 * max / 2424) & !7, max & !7);
        if self.landscape.load(Relaxed) { (h, w) } else { (w, h) }
    }
}

fn block(s: &mut TcpStream) -> io::Result<String> {
    let mut n = [0; 4];
    s.read_exact(&mut n)?;
    let n = usize::from_str_radix(std::str::from_utf8(&n).unwrap_or("0"), 16).unwrap_or(0);
    let mut b = vec![0; n];
    s.read_exact(&mut b)?;
    Ok(String::from_utf8_lossy(&b).into_owned())
}

fn reply(s: &mut TcpStream, text: &str) -> io::Result<()> {
    s.write_all(format!("{:04x}{text}", text.len()).as_bytes())
}

fn client(p: Arc<Phone>, mut s: TcpStream) -> io::Result<()> {
    s.set_nodelay(true)?;
    let mut req = block(&mut s)?;
    if req.starts_with("host:track-devices") {
        s.write_all(b"OKAY")?;
        let mut last = None;
        loop {
            let (un, wifi, out) = (p.unauthorized.load(Relaxed), p.on_wifi.load(Relaxed), p.unplugged.load(Relaxed));
            if last != Some((un, wifi, out)) {
                last = Some((un, wifi, out));
                let state = if un { "unauthorized" } else { "device product:stallion model:Pixel_10a device:stallion" };
                let mut list = if out { String::new() } else { format!("MOCK0001               {state} transport_id:1\n") };
                if wifi {
                    list += &format!("{WIFI}         {state} transport_id:2\n");
                }
                reply(&mut s, &list)?;
            }
            thread::sleep(Duration::from_millis(100));
        }
    }
    if req == "host:kill" {
        p.log("KILL");
        return Ok(());
    }
    if req.starts_with("host:mdns") {
        s.write_all(b"OKAY")?;
        return reply(&mut s, "");
    }
    if req.starts_with("host:connect:") {
        s.write_all(b"OKAY")?;
        let ok = p.tcpip.load(Relaxed) && req.ends_with(WIFI);
        p.on_wifi.fetch_or(ok, Relaxed);
        return reply(&mut s, if ok { "connected" } else { "failed to connect" });
    }
    if req.starts_with("host:transport:") {
        s.write_all(b"OKAY")?;
        req = block(&mut s)?;
    }
    if let Some(at) = req.strip_prefix("shell:").and_then(|r| r.find("CLASSPATH=")) {
        let cmd = &req[6 + at + 10..];
        s.write_all(b"OKAY")?;
        let upright = if req.contains("kagami-turned") { "(upright first) " } else { "" };
        let copy = if req.contains("kagami-base.jar") { "(with a copy) " } else { "" };
        p.log(format!("SERVER {upright}{copy}{cmd}"));
        if p.noencoder.load(Relaxed) && !cmd.contains("video_encoder=") {
            return s.write_all(b"[server] ERROR: Could not open video encoder\r\n");
        }
        let opts: HashMap<String, String> =
            cmd.split_whitespace().filter_map(|t| t.split_once('=')).map(|(a, b)| (a.into(), b.into())).collect();
        let scid = opts.get("scid").cloned().unwrap_or_default();
        p.servers.lock().unwrap().insert(format!("scrcpy_{scid}"), (0, opts, Instant::now()));
        s.write_all(b"[server] INFO: Device: [Google] google Pixel 10a (Android 16)\r\n")?;
        *p.console.lock().unwrap() = s.try_clone().ok();
        let _ = s.read(&mut [0; 1]); // until the client hangs up
        p.log("SERVER-CLOSED");
        return Ok(());
    }
    if let Some(name) = req.strip_prefix("localabstract:") {
        let found = {
            let mut m = p.servers.lock().unwrap();
            // Like the real thing, it takes a moment before anything is listening.
            m.get_mut(name).filter(|e| e.2.elapsed() > Duration::from_millis(250)).map(|e| {
                e.0 += 1;
                (e.0, e.1.clone())
            })
        };
        let Some((n, opts)) = found else {
            s.write_all(b"FAIL")?;
            return reply(&mut s, "closed");
        };
        s.write_all(b"OKAY")?;
        let audio = opts.get("audio").is_none_or(|a| a == "true");
        return match (n, audio) {
            (1, _) => video(p, s, opts),
            (2, true) => sound(s),
            _ => controls(p, s),
        };
    }
    if req == "sync:" {
        s.write_all(b"OKAY")?;
        return sync(p, s);
    }
    s.write_all(b"OKAY")?;
    if req.starts_with("exec:trap") {
        // The rotation helper: 1 is wide, 0 is upright, and hanging up puts the phone's own setting back.
        let turn = |wide: bool| {
            if !p.upright.load(Relaxed) && p.landscape.swap(wide, Relaxed) != wide {
                p.generation.fetch_add(1, Relaxed);
            }
        };
        let mut b = [0; 2];
        while s.read_exact(&mut b).is_ok() {
            p.log(format!("TURN {}", b[0] as char));
            turn(b[0] == b'1');
        }
        thread::sleep(Duration::from_secs(1));
        p.log("TURN over");
        turn(false);
        return Ok(());
    }
    if req.starts_with("exec:CLASSPATH=") {
        return helper(p, s);
    }
    if let Some(cmd) = req.strip_prefix("exec:f='") {
        return send_file(p, s, cmd.split("'; stat").next().unwrap());
    }
    if req.starts_with("exec:exec logcat") {
        return event_log(p, s);
    }
    p.log(format!("RUN {req}"));
    if req.contains("cmd notification get") {
        return s.write_all(notification(&req).as_bytes());
    }
    match req.as_str() {
        "exec:cat" => {
            let mut b = [0; 256];
            loop {
                match s.read(&mut b)? {
                    0 => return Ok(()),
                    n => s.write_all(&b[..n])?,
                }
            }
        }
        "exec:getprop ro.serialno" => s.write_all(if p.has("stranger") { b"STRANGER\n" } else { b"MOCK0001\n" }),
        "exec:screencap -p 2>/dev/null" => s.write_all(b"\x89PNG\r\n\x1a\nmock"),
        r if r.starts_with("shell:pm install") => s.write_all(b"Success\n"),
        r if r.starts_with("shell:ip ") => s.write_all(
            b"1: lo: <LOOPBACK,UP> mtu 65536\r\n    inet 127.0.0.1/8 scope host lo\r\n\
              14: rmnet_data0@rmnet_ipa0: <UP> mtu 1500\r\n    inet 10.1.2.3/30 scope global rmnet_data0\r\n\
              30: wlan0: <BROADCAST,UP> mtu 1500\r\n    inet 192.0.2.7/24 brd 192.0.2.255 scope global wlan0\r\n",
        ),
        "tcpip:5555" => {
            p.tcpip.store(true, Relaxed);
            s.write_all(b"restarting in TCP mode port: 5555\n")
        }
        _ => Ok(()),
    }
}

/// What is in a folder: (name, is a folder, size, age in minutes).
fn folder(path: &str) -> Vec<(String, bool, u32, u32)> {
    let file = |name: &str, size, age| (name.to_string(), false, size, age);
    let dir = |name: &str| (name.to_string(), true, 4096, 0);
    match path.trim_end_matches('/') {
        "/sdcard" => vec![dir("."), dir(".."), dir("Download"), dir("DCIM"), dir("Android"), dir("empty"), dir(".thumbs"), file("notes.txt", 90, 5)],
        "/sdcard/DCIM" => vec![dir("Camera"), dir("Screenshots"), dir(".hidden")],
        "/sdcard/DCIM/Camera" => (0..240)
            .map(|i| match i {
                3 => file("VID_20261228_1642.mp4", 48_211_034, i * 37),
                _ => file(&format!("IMG_20261228_{:04}.jpg", 1700 - i), 2_400_000 + i * 31_337, i * 37),
            })
            .collect(),
        "/sdcard/DCIM/Screenshots" => vec![file("Screenshot 2026-12-28.png", 812_000, 12)],
        "/sdcard/Download" => vec![
            file("Ticket Berlin \u{2192} Zürich (final).pdf", 340_123, 8),
            file("it's; reboot.txt", 41, 60),
            file("what: is <this>?.zip", 9_000_000, 3000),
            file("song.mp3", 5_100_000, 800),
            file("app.apk", 22_000_000, 90_000),
            file("nothing.bin", 0, 1),
        ],
        _ => vec![],
    }
}

/// Kagami's own way of copying: the size, then a piece for every line it sends.
fn send_file(p: Arc<Phone>, mut s: TcpStream, quoted: &str) -> io::Result<()> {
    let path = quoted.replace("'\\''", "'");
    let (parent, name) = path.rsplit_once('/').unwrap();
    let Some((_, _, size, _)) = folder(parent).into_iter().find(|f| f.0 == name) else {
        p.log(format!("PULL unknown {path}"));
        return s.write_all(b"stat: No such file or directory\n");
    };
    p.log(format!("PULL {path}"));
    s.write_all(format!("{size}\n").as_bytes())?;
    let (mut done, mut asked) = (0, [0u8; 1]);
    while s.read(&mut asked)? == 1 {
        let n = (size - done).min(256 << 10);
        s.write_all(&vec![name.len() as u8; n as usize])?;
        done += n;
        thread::sleep(Duration::from_millis(if p.has("slowfiles") { 60 } else { 3 }));
    }
    p.log(format!("PULLED {done} of {size}"));
    Ok(())
}

const NOTICES: [(&str, &str, &str, &str); 3] = [
    ("com.example.chat", "Mum", "Are you coming\nfor dinner tonight?", "flags=0x10 color=0xff112233 category=msg"),
    ("com.example.music", "Now playing", "Some song", "flags=0x62 category=transport"),
    ("com.unknown.mailer", "Your parcel arrives today", "Between 10:00 and 12:00", "flags=AUTO_CANCEL"),
];

/// A few new notifications, some seconds apart.
fn event_log(p: Arc<Phone>, mut s: TcpStream) -> io::Result<()> {
    p.log("WATCHING");
    s.write_all(b"--------- beginning of events\n")?;
    if p.has("notices") {
        for (i, (package, _, _, about)) in NOTICES.iter().enumerate() {
            thread::sleep(Duration::from_millis(1800));
            s.write_all(format!("[10123,4567,{package},{i},null,0,Notification(channel=c {about} vis=PRIVATE),0]\n").as_bytes())?;
        }
    }
    if p.has("call") || p.has("appcall") {
        thread::sleep(Duration::from_millis(2100));
        s.write_all(b"[1000,1,com.android.dialer,9,null,0,Notification(channel=c flags=0x62 category=call vis=PUBLIC),0]\n")?;
    }
    let _ = s.read(&mut [0; 1]);
    p.log("WATCHING over");
    Ok(())
}

fn notification(req: &str) -> String {
    let key = req.split('\'').nth(1).unwrap();
    let package = key.split('|').nth(1).unwrap();
    let (title, text) = NOTICES.iter().find(|n| n.0 == package).map_or(("Alex Example", "Incoming call"), |n| (n.1, n.2));
    format!(
        "NotificationRecord(0x0a: pkg={package} user=UserHandle{{0}} id=0 tag=null importance=4 key={key}: Notification(x))\n  uid=1\n  \
         extras={{\n    android.title=String ({title})\n    android.text=String ({text})\n    android.showWhen=Boolean (true)\n  }}\n"
    )
}

/// Behaves like phone/src/kagami/Helper.java.
fn helper(p: Arc<Phone>, mut s: TcpStream) -> io::Result<()> {
    if p.has("nohelper") {
        return s.write_all(b"Aborted");
    }
    p.log("HELPER");
    s.write_all(b"KGM1")?;
    let out = Arc::new(Mutex::new(s.try_clone()?));
    let send = {
        let out = out.clone();
        move |kind: u8, content: &[u8]| {
            out.lock().unwrap().write_all(&[&[kind][..], &(content.len() as u32).to_be_bytes(), content].concat())
        }
    };
    let talking = Arc::new(AtomicBool::new(false));
    let can_talk = !p.has("oldcall") as u8;
    let app = p.has("appcall");
    send(b'S', &[0, 0])?;
    if ["call", "appcall", "deafcall", "oldcall"].iter().any(|c| p.has(c)) {
        let send = send.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_secs(2));
            let _ = send(b'S', &[if app { 2 } else { 1 }, can_talk]);
            if app {
                thread::sleep(Duration::from_secs(3)); // someone answers on the phone
                let _ = send(b'S', &[4, 1]);
            }
        });
    }
    if p.has("pushy") {
        send(b'R', &48_000u32.to_be_bytes())?;
    }
    let (mut voice, mut loudest) = (0, 0);
    loop {
        let mut head = [0u8; 5];
        if s.read_exact(&mut head).is_err() {
            p.log(format!("HELPER over, talking {}, voice {voice} pieces, loudest {loudest}", talking.load(Relaxed)));
            talking.store(false, Relaxed);
            return Ok(());
        }
        let mut b = vec![0; u32::from_be_bytes(head[1..].try_into().unwrap()) as usize];
        s.read_exact(&mut b)?;
        match head[0] {
            b'V' => {
                voice += 1;
                loudest = loudest.max(b.chunks(2).map(|v| i16::from_le_bytes([v[0], v[1]]).unsigned_abs()).max().unwrap());
                if voice % 50 == 0 {
                    p.log(format!("VOICE {voice} pieces of {}, {}", b.len(), if loudest == 0 { "silent" } else { "with sound" }));
                    loudest = 0;
                }
            }
            b'A' => {
                p.log("ANSWER");
                thread::sleep(Duration::from_millis(400));
                send(b'S', &[3, can_talk])?;
            }
            b'H' => {
                p.log("HANG UP");
                if talking.swap(false, Relaxed) {
                    send(b'R', &[0; 4])?;
                }
                send(b'S', &[0, 0])?;
            }
            b'T' => {
                p.log(format!("TALK {}", b[0]));
                if b[0] == 0 || p.has("deafcall") {
                    talking.store(false, Relaxed);
                    send(b'R', &[0; 4])?;
                    continue;
                }
                talking.store(true, Relaxed);
                send(b'R', &48_000u32.to_be_bytes())?;
                let (send, talking) = (send.clone(), talking.clone());
                thread::spawn(move || {
                    let begin = Instant::now();
                    for i in 1.. {
                        // Far too quiet to hear, but not silence.
                        let quiet: Vec<u8> = (0..960).flat_map(|k: i16| (k & 1).to_le_bytes()).collect();
                        if !talking.load(Relaxed) || send(b'V', &quiet).is_err() {
                            return;
                        }
                        thread::sleep(Duration::from_millis(i * 20).saturating_sub(begin.elapsed()));
                    }
                });
            }
            b'I' => {
                let package = String::from_utf8_lossy(&b).into_owned();
                p.log(format!("DESCRIBE {package}"));
                let known = package == "com.example.chat";
                let icon = if known { png_icon() } else { vec![] };
                let name = if known { "Example Chat\0" } else { "" };
                send(b'I', &[&b[..], b"\0", name.as_bytes(), &icon].concat())?;
            }
            b'M' => {
                let path = String::from_utf8_lossy(&b[4..]).into_owned();
                let picture = if path.ends_with("0.jpg") { vec![] } else { bitmap(path.bytes().map(u32::from).sum()) };
                send(b'M', &[&b[..4], &picture].concat())?;
            }
            _ => p.log(format!("SAYS {}", head[0] as char)),
        }
    }
}

/// The first PNG inside Kagami's own icon, in place of an app's.
fn png_icon() -> Vec<u8> {
    let ico = include_bytes!("../assets/app.ico");
    let find = |what: &[u8]| ico.windows(what.len()).position(|w| w == what);
    let start = find(b"\x89PNG").expect("the icon has a PNG");
    let end = start + ico[start..].windows(4).position(|w| w == b"IEND").unwrap() + 8;
    ico[start..end].to_vec()
}

/// A .bmp with a different sky each time, in place of a thumbnail.
fn bitmap(seed: u32) -> Vec<u8> {
    const N: u32 = 120;
    let mut b = b"BM".to_vec();
    for v in [54 + N * N * 4, 0, 54, 40, N, N, 1 | 32 << 16, 0, N * N * 4, 0, 0, 0, 0] {
        b.extend(v.to_le_bytes());
    }
    for y in 0..N {
        for x in 0..N {
            let hill = 40 + ((x + seed * 7) as f32 / 17.0).sin().abs() as u32 * 9 + (x * (seed % 5)) / 12;
            let sky = [200 - y / 2, 90 + seed % 90 + y / 3, 60 + (seed * 13) % 150];
            let c = if y < hill { [50, 70 + (seed * 3) % 60, 40 + y] } else { sky };
            b.extend([c[0] as u8, c[1] as u8, c[2] as u8, 255]);
        }
    }
    b
}

fn sync(p: Arc<Phone>, mut s: TcpStream) -> io::Result<()> {
    let (mut name, mut total) = (String::new(), 0usize);
    loop {
        let mut h = [0; 8];
        s.read_exact(&mut h)?;
        let n = u32::from_le_bytes([h[4], h[5], h[6], h[7]]) as usize;
        match &h[..4] {
            b"SEND" => {
                let mut b = vec![0; n];
                s.read_exact(&mut b)?;
                name = String::from_utf8_lossy(&b).into_owned();
            }
            b"LIST" => {
                let mut b = vec![0; n];
                s.read_exact(&mut b)?;
                let path = String::from_utf8_lossy(&b).into_owned();
                p.log(format!("LIST {path}"));
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as u32;
                let mut out = Vec::new();
                for (name, dir, size, age) in folder(&path) {
                    let mode: u32 = if dir { 0o040771 } else { 0o100660 };
                    out.extend(b"DENT");
                    out.extend([mode, size, now - age * 60, name.len() as u32].iter().flat_map(|v| v.to_le_bytes()));
                    out.extend(name.as_bytes());
                }
                out.extend([&b"DONE"[..], &[0; 16]].concat());
                s.write_all(&out)?;
            }
            // Names with "taken" in them exist already, until they get a number.
            b"STAT" => {
                let mut b = vec![0; n];
                s.read_exact(&mut b)?;
                let name = String::from_utf8_lossy(&b);
                let mode: u32 = if name.contains("taken") && !name.contains("(1)") || name.ends_with("base.jar") { 0o100644 } else { 0 };
                p.log(format!("STAT {name}"));
                s.write_all(&[&b"STAT"[..], &mode.to_le_bytes(), &[0; 8]].concat())?;
            }
            b"DATA" => {
                assert!(n <= 65536, "adb limits sync packets to 64 KiB");
                s.read_exact(&mut vec![0; n])?;
                total += n;
            }
            b"DONE" => {
                p.log(format!("PUSH {name} {total}"));
                s.write_all(b"OKAY\0\0\0\0")?;
            }
            _ => return Ok(()),
        }
    }
}

/// Sound that is not digital silence (so the player really runs) but far too quiet to hear.
fn sound(mut s: TcpStream) -> io::Result<()> {
    s.write_all(b"\0raw")?;
    let begin = Instant::now();
    for i in 0u64.. {
        let mut b = (i * 21_333).to_be_bytes().to_vec();
        b.extend(4096u32.to_be_bytes());
        b.extend((0..2048).flat_map(|k: i16| (k & 1).to_le_bytes()));
        s.write_all(&b)?;
        let next = Duration::from_micros((i + 1) * 21_333);
        thread::sleep(next.saturating_sub(begin.elapsed()));
    }
    Ok(())
}

fn controls(p: Arc<Phone>, mut s: TcpStream) -> io::Result<()> {
    fn take<const N: usize>(s: &mut TcpStream) -> io::Result<[u8; N]> {
        let mut b = [0; N];
        s.read_exact(&mut b)?;
        Ok(b)
    }
    fn text(s: &mut TcpStream) -> io::Result<String> {
        let mut b = vec![0; u32::from_be_bytes(take(s)?) as usize];
        s.read_exact(&mut b)?;
        Ok(String::from_utf8_lossy(&b).into_owned())
    }
    if p.clip.load(Relaxed) {
        s.write_all(&[0, 0, 0, 0, 10])?; // the phone's clipboard changed
        s.write_all(b"from phone")?;
    }
    loop {
        match take::<1>(&mut s)?[0] {
            0 => {
                let b = take::<13>(&mut s)?;
                let n = |i: usize| u32::from_be_bytes(b[i..i + 4].try_into().unwrap());
                p.log(format!("KEY action={} code={} repeat={} meta={:#x}", b[0], n(1), n(5), n(9)));
            }
            1 => {
                let t = text(&mut s)?;
                p.log(format!("TEXT {t}"));
                // Like the real one, which also prints things that aren't text.
                if let (Some(c), Some(to)) = (t.chars().find(|c| *c == '£'), p.console.lock().unwrap().as_mut()) {
                    to.write_all(b"\xff\xfe not text\r\n")?;
                    to.write_all(format!("[server] WARN: Could not inject char u+{:04x}\r\n", c as u32).as_bytes())?;
                }
            }
            2 => {
                let b = take::<31>(&mut s)?;
                let id = i64::from_be_bytes(b[1..9].try_into().unwrap());
                let n = |i: usize| u32::from_be_bytes(b[i..i + 4].try_into().unwrap());
                let (x, y) = (n(9), n(13));
                let (w, h) = (u16::from_be_bytes([b[17], b[18]]), u16::from_be_bytes([b[19], b[20]]));
                p.log(format!("TOUCH action={} id={id} x={x} y={y} of={w}x{h}", b[0]));
                if p.notaps.load(Relaxed) {
                    if let Some(c) = p.console.lock().unwrap().as_mut() {
                        c.write_all(NO_TAPS)?;
                    }
                    continue;
                }
                let on = b[0] != 1;
                p.finger[0].store(if on { x } else { u32::MAX }, Relaxed);
                p.finger[1].store(y, Relaxed);
            }
            3 => {
                let b = take::<20>(&mut s)?;
                let f = |i: usize| i16::from_be_bytes([b[i], b[i + 1]]) as f32 / 2048.0;
                p.log(format!("SCROLL h={:.2} v={:.2}", f(12), f(14)));
            }
            4 => p.log(format!("BACK action={}", take::<1>(&mut s)?[0])),
            5 => p.log("NOTIFICATIONS"),
            6 => p.log("QUICK-SETTINGS"),
            8 => p.log(format!("GET-CLIPBOARD key={}", take::<1>(&mut s)?[0])),
            9 => {
                let b = take::<9>(&mut s)?;
                let t = text(&mut s)?;
                // What isn't pasted may be the real clipboard, which has no place in a log.
                let shown = if b[8] == 1 { format!(" {t}") } else { String::new() };
                p.log(format!("SET-CLIPBOARD paste={} length={}{shown}", b[8], t.chars().count()));
            }
            10 => p.log(format!("DISPLAY-POWER {}", take::<1>(&mut s)?[0])),
            11 => {
                p.log("ROTATE");
                if !p.upright.load(Relaxed) {
                    p.landscape.fetch_xor(true, Relaxed);
                    p.generation.fetch_add(1, Relaxed);
                }
            }
            16 => {
                let mut name = vec![0; take::<1>(&mut s)?[0] as usize];
                s.read_exact(&mut name)?;
                p.log(format!("START {}", String::from_utf8_lossy(&name)));
            }
            17 => {
                p.log("RESET-VIDEO");
                p.generation.fetch_add(1, Relaxed);
            }
            22 => p.log(format!("SCAN {}", text(&mut s)?)),
            t => {
                p.log(format!("UNKNOWN {t}"));
                return Ok(());
            }
        }
    }
}

fn video(p: Arc<Phone>, mut s: TcpStream, opts: HashMap<String, String>) -> io::Result<()> {
    let number = |k: &str, d: u32| opts.get(k).and_then(|v| v.parse().ok()).unwrap_or(d);
    let max = number("max_size", 2424);
    if p.silent.load(Relaxed) && max > 1024 {
        let _ = s.read(&mut [0; 1]);
        return Ok(());
    }
    let mut name = [0u8; 64];
    name[..9].copy_from_slice(b"Pixel 10a");
    s.write_all(&name)?;
    s.write_all(b"h264")?;
    if p.nopicture.load(Relaxed) && max > 1024 {
        let _ = s.read(&mut [0; 1]);
        return Ok(());
    }
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        MFStartup(MF_VERSION, MFSTARTUP_LITE).unwrap();
    }
    loop {
        let generation = p.generation.load(Relaxed);
        let (w, h) = p.size(max);
        let mut b = vec![0x80, 0, 0, 0];
        b.extend(w.to_be_bytes());
        b.extend(h.to_be_bytes());
        s.write_all(&b)?;
        let encoder = encoder(w, h, number("video_bit_rate", 8_000_000)).map_err(io::Error::other)?;
        let begin = Instant::now();
        let mut n = 0u64;
        while p.generation.load(Relaxed) == generation {
            // A real phone sends nothing while its screen is still.
            if p.moving.load(Relaxed) || n < 8 || p.finger[0].load(Relaxed) != u32::MAX {
                let frame = draw(&p, w, h, n);
                for (config, key, data) in encode(&encoder, &frame, n).map_err(io::Error::other)? {
                    let flags = if config { 1u64 << 62 } else { (n * 16_667) | if key { 1 << 61 } else { 0 } };
                    let mut b = flags.to_be_bytes().to_vec();
                    let bad = !config && (p.unreadable.load(Relaxed) || p.garbage.swap(false, Relaxed));
                    let data = if bad { vec![0xff; 4000] } else { data };
                    b.extend((data.len() as u32).to_be_bytes());
                    b.extend(data);
                    s.write_all(&b)?;
                }
                n += 1;
            } else {
                s.set_nonblocking(true)?;
                let closed = matches!(s.peek(&mut [0; 1]), Ok(0));
                s.set_nonblocking(false)?;
                if closed {
                    return Ok(());
                }
            }
            let slow = p.slow.load(Relaxed) && max > 1024;
            let next = Duration::from_micros(n * 16_667 * if slow { 2 } else { 1 });
            thread::sleep(next.saturating_sub(begin.elapsed()).max(Duration::from_millis(1)));
        }
    }
}

/// Colour bars with a one-pixel frame line (to check cropping), a moving strip, and a finger dot.
fn draw(p: &Phone, w: u32, h: u32, n: u64) -> Vec<u8> {
    let (wu, hu) = (w as usize, h as usize);
    let mut f = vec![0u8; wu * hu * 3 / 2];
    // Limited-range BT.709 for white, yellow, cyan, green, magenta, red, blue, black
    const BARS: [[u8; 3]; 8] = [
        [235, 128, 128],
        [219, 16, 138],
        [188, 154, 16],
        [173, 42, 26],
        [78, 214, 230],
        [63, 102, 240],
        [32, 240, 118],
        [16, 128, 128],
    ];
    let (luma, chroma) = f.split_at_mut(wu * hu);
    for y in 0..hu {
        luma[y * wu..(y + 1) * wu].fill(BARS[y * 8 / hu][0]);
    }
    for y in 0..hu / 2 {
        let c = BARS[y * 16 / hu];
        chroma[y * wu..(y + 1) * wu].chunks_exact_mut(2).for_each(|p| p.copy_from_slice(&c[1..]));
    }
    let strip = (n as usize * 7) % (hu - 40);
    for y in strip..strip + 24 {
        luma[y * wu + wu / 4..y * wu + wu * 3 / 4].fill(125);
    }
    for x in 0..wu {
        luma[x] = 235;
        luma[(hu - 1) * wu + x] = 235;
    }
    let (fx, fy) = (p.finger[0].load(Relaxed), p.finger[1].load(Relaxed));
    if fx != u32::MAX {
        let r = 40i32;
        for y in (fy as i32 - r).max(0)..(fy as i32 + r).min(h as i32) {
            for x in (fx as i32 - r).max(0)..(fx as i32 + r).min(w as i32) {
                if (x - fx as i32).pow(2) + (y - fy as i32).pow(2) < r * r {
                    luma[y as usize * wu + x as usize] = 235;
                    let c = y as usize / 2 * wu + (x as usize & !1);
                    chroma[c] = 128;
                    chroma[c + 1] = 128;
                }
            }
        }
    }
    f
}

fn encoder(w: u32, h: u32, bit_rate: u32) -> windows::core::Result<IMFTransform> {
    unsafe {
        let t: IMFTransform = CoCreateInstance(&CLSID_MSH264EncoderMFT, None, CLSCTX_INPROC_SERVER)?;
        if let Ok(api) = t.cast::<ICodecAPI>() {
            let _ = api.SetValue(&CODECAPI_AVLowLatencyMode, &VARIANT::from(true));
        }
        let make = |sub| -> windows::core::Result<IMFMediaType> {
            let m = MFCreateMediaType()?;
            m.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            m.SetGUID(&MF_MT_SUBTYPE, sub)?;
            m.SetUINT64(&MF_MT_FRAME_SIZE, ((w as u64) << 32) | h as u64)?;
            m.SetUINT64(&MF_MT_FRAME_RATE, (60 << 32) | 1)?;
            m.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1 << 32) | 1)?;
            m.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            Ok(m)
        };
        let out = make(&MFVideoFormat_H264)?;
        out.SetUINT32(&MF_MT_AVG_BITRATE, bit_rate)?;
        out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Main.0 as u32)?;
        t.SetOutputType(0, &out, 0)?;
        t.SetInputType(0, &make(&MFVideoFormat_NV12)?, 0)?;
        t.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
        Ok(t)
    }
}

/// Returns (is parameter sets, is key frame, bytes), split the way MediaCodec delivers them.
fn encode(t: &IMFTransform, nv12: &[u8], n: u64) -> windows::core::Result<Vec<(bool, bool, Vec<u8>)>> {
    unsafe {
        let buffer = |len: usize| MFCreateMemoryBuffer(len as u32);
        let b = buffer(nv12.len())?;
        let mut p = std::ptr::null_mut();
        b.Lock(&mut p, None, None)?;
        std::ptr::copy_nonoverlapping(nv12.as_ptr(), p, nv12.len());
        b.Unlock()?;
        b.SetCurrentLength(nv12.len() as u32)?;
        let s = MFCreateSample()?;
        s.AddBuffer(&b)?;
        s.SetSampleTime(n as i64 * 166_667)?;
        s.SetSampleDuration(166_667)?;
        t.ProcessInput(0, &s, 0)?;
        let mut packets = Vec::new();
        loop {
            let info = t.GetOutputStreamInfo(0)?;
            let s = MFCreateSample()?;
            s.AddBuffer(&buffer(info.cbSize as usize)?)?;
            let mut out = [MFT_OUTPUT_DATA_BUFFER { pSample: ManuallyDrop::new(Some(s)), ..Default::default() }];
            let r = t.ProcessOutput(0, &mut out, &mut 0);
            let s = ManuallyDrop::take(&mut out[0].pSample).unwrap();
            match r {
                Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(packets),
                Err(e) => return Err(e),
                Ok(()) => {}
            }
            let b = s.ConvertToContiguousBuffer()?;
            let (mut p, mut len) = (std::ptr::null_mut(), 0);
            b.Lock(&mut p, None, Some(&mut len))?;
            let data = std::slice::from_raw_parts(p, len as usize).to_vec();
            b.Unlock()?;
            // Everything before the first picture slice is parameter sets.
            let slice = (0..data.len().saturating_sub(3))
                .find(|&i| data[i..i + 3] == [0, 0, 1] && matches!(data[i + 3] & 0x1f, 1 | 5))
                .map_or(0, |i| if i > 0 && data[i - 1] == 0 { i - 1 } else { i });
            let has_sps = data[..slice].windows(4).any(|w| w[..3] == [0, 0, 1] && w[3] & 0x1f == 7);
            if has_sps {
                packets.push((true, false, data[..slice].to_vec()));
                packets.push((false, true, data[slice..].to_vec()));
            } else {
                packets.push((false, false, data));
            }
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let port: u16 = args.first().and_then(|p| p.parse().ok()).unwrap_or(5099);
    let p = Arc::new(Phone { options: args.clone(), ..Default::default() });
    p.finger[0].store(u32::MAX, Relaxed);
    *p.log.lock().unwrap() = args.get(1).map(|f| File::create(f).unwrap());
    p.clip.store(args.iter().any(|a| a == "clip"), Relaxed);
    p.slow.store(args.iter().any(|a| a == "slow"), Relaxed);
    p.noencoder.store(args.iter().any(|a| a == "noencoder"), Relaxed);
    p.nopicture.store(args.iter().any(|a| a == "nopicture"), Relaxed);
    p.silent.store(args.iter().any(|a| a == "silent"), Relaxed);
    p.garbage.store(args.iter().any(|a| a == "garbage"), Relaxed);
    p.unreadable.store(args.iter().any(|a| a == "unreadable"), Relaxed);
    p.upright.store(args.iter().any(|a| a == "upright"), Relaxed);
    p.notaps.store(args.iter().any(|a| a == "notaps"), Relaxed);
    p.moving.store(!args.iter().any(|a| a == "still"), Relaxed);
    // The user taps "Allow", or plugs the phone in, after a few seconds.
    p.unauthorized.store(args.iter().any(|a| a == "unauthorized"), Relaxed);
    p.unplugged.store(args.iter().any(|a| a == "unplugged"), Relaxed);
    p.tcpip.store(args.iter().any(|a| a == "wifi"), Relaxed);
    let q = p.clone();
    thread::spawn(move || {
        thread::sleep(Duration::from_secs(6));
        q.unauthorized.store(false, Relaxed);
        q.unplugged.store(false, Relaxed);
    });
    let l = TcpListener::bind(("127.0.0.1", port)).unwrap();
    for s in l.incoming().flatten() {
        let p = p.clone();
        thread::spawn(move || client(p, s));
    }
}
