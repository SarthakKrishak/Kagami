//! Minimal client for the local adb server. Talking to it directly over its socket avoids
//! launching adb.exe for every command.

use std::io::{self, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn port() -> u16 {
    std::env::var("ANDROID_ADB_SERVER_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(5037)
}

fn err(msg: impl Into<String>) -> io::Error {
    io::Error::other(msg.into())
}

/// Kagami's own small program for the phone; see phone/src.
pub const PHONE_HELPER: &[u8] = include_bytes!("../phone/helper.jar");

/// The phone-side server. It travels inside our own .exe and is copied to the phone on connect.
pub const PHONE_SERVER: &[u8] = include_bytes!("../runtime/scrcpy-server");

/// adb also travels inside the .exe, so the app is one file to download.
const ADB_FILES: [(&str, &[u8]); 3] = [
    ("AdbWinApi.dll", include_bytes!("../runtime/AdbWinApi.dll")),
    ("AdbWinUsbApi.dll", include_bytes!("../runtime/AdbWinUsbApi.dll")),
    ("adb.exe", include_bytes!("../runtime/adb.exe")),
];

fn adb_dir() -> PathBuf {
    match std::env::var_os("KAGAMI_DATA") {
        Some(d) => PathBuf::from(d).join("adb"),
        None => PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("Kagami").join("adb"),
    }
}

/// Unpacks adb the first time, or when this version of the app brings different files.
fn unpack(dir: &Path) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    for (name, data) in ADB_FILES {
        let path = dir.join(name);
        if std::fs::read(&path).is_ok_and(|have| have == data) {
            continue;
        }
        let temp = dir.join(format!("{name}.{}.new", std::process::id()));
        std::fs::write(&temp, data)?;
        std::fs::rename(&temp, &path).inspect_err(|_| {
            let _ = std::fs::remove_file(&temp);
        })?;
    }
    Ok(())
}

fn connect() -> io::Result<TcpStream> {
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port()));
    let s = TcpStream::connect_timeout(&addr, Duration::from_millis(1500))?;
    s.set_nodelay(true)?;
    Ok(s)
}

/// Whether an adb server is there. When none is, Windows keeps knocking for two seconds before it says so, but a server
/// on the same PC answers at once.
fn running() -> bool {
    TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, port())), Duration::from_millis(300)).is_ok()
}

/// Whether adb looks for phones on the local network. Only phones paired by QR code need that, and it
/// makes Windows Firewall ask about adb.exe, so it stays off until someone pairs that way.
static SEARCH_NETWORK: AtomicBool = AtomicBool::new(false);
static STARTING: Mutex<()> = Mutex::new(());
/// adb's "burst mode": the phone sends without waiting for a reply to every piece. Without it each picture
/// needs an extra round trip, which over Wi-Fi is most of the delay. adb uses it only if the phone can too.
static BURST: AtomicBool = AtomicBool::new(true);

/// For phones that can't cope with burst mode. Returns false if it was already off.
pub fn stop_using_burst() -> bool {
    BURST.swap(false, Ordering::Relaxed)
}

pub fn set_search_network(on: bool) {
    SEARCH_NETWORK.store(on, Ordering::Relaxed);
}

/// Makes adb look for phones on the local network, restarting it if it runs without that.
/// Returns true if this call started adb.
pub fn search_network(before_restart: impl FnOnce()) -> io::Result<bool> {
    set_search_network(true);
    if host("host:mdns:check").is_ok_and(|r| !r.starts_with("ERROR")) {
        return Ok(false);
    }
    before_restart();
    kill_server();
    let begin = Instant::now();
    while running() && begin.elapsed() < Duration::from_secs(3) {
        std::thread::sleep(Duration::from_millis(50));
    }
    ensure_server()
}

/// Starts the adb server if none is running. Returns true if this call started it.
pub fn ensure_server() -> io::Result<bool> {
    let _one_at_a_time = STARTING.lock().unwrap();
    if running() {
        return Ok(false);
    }
    let dir = adb_dir();
    unpack(&dir).map_err(|e| err(format!("Couldn't unpack adb into {}: {e}", dir.display())))?;
    let status = Command::new(dir.join("adb.exe"))
        .arg("start-server")
        .env("ADB_MDNS", if SEARCH_NETWORK.load(Ordering::Relaxed) { "1" } else { "0" })
        .env("ADB_BURST_MODE", if BURST.load(Ordering::Relaxed) { "1" } else { "0" })
        // adb keeps running, and would keep the folder it was started in from being moved or deleted.
        .current_dir(&dir)
        .creation_flags(CREATE_NO_WINDOW)
        .status()?;
    connect().map_err(|e| err(format!("adb did not start ({status}): {e}")))?;
    Ok(true)
}

pub fn kill_server() {
    let _ = connect().and_then(|mut s| s.write_all(&frame("host:kill")));
}

fn frame(req: &str) -> Vec<u8> {
    format!("{:04x}{req}", req.len()).into_bytes()
}

fn read_block(s: &mut impl Read) -> io::Result<String> {
    let mut len = [0u8; 4];
    s.read_exact(&mut len)?;
    let n = std::str::from_utf8(&len)
        .ok()
        .and_then(|t| usize::from_str_radix(t, 16).ok())
        .ok_or_else(|| err("bad length from adb"))?;
    let mut buf = vec![0u8; n];
    s.read_exact(&mut buf)?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

fn request(s: &mut (impl Read + Write), req: &str) -> io::Result<()> {
    if req.len() > 0xffff {
        return Err(err("too long for adb")); // its length has four digits
    }
    s.write_all(&frame(req))?;
    let mut status = [0u8; 4];
    s.read_exact(&mut status)?;
    match &status {
        b"OKAY" => Ok(()),
        b"FAIL" => Err(err(read_block(s)?)),
        _ => Err(err("unexpected reply from adb")),
    }
}

/// What went wrong, for people to read. Windows and Rust describe a broken connection in their own terms.
pub fn plain(e: &io::Error) -> String {
    use io::ErrorKind::*;
    match e.kind() {
        UnexpectedEof | ConnectionReset | ConnectionAborted | BrokenPipe => "The phone closed the connection.".into(),
        TimedOut | WouldBlock => "The phone stopped answering.".into(),
        _ => e.to_string(),
    }
}

/// Runs a host command that answers with one block of text.
pub fn host(req: &str) -> io::Result<String> {
    let mut s = connect()?;
    s.set_read_timeout(Some(Duration::from_secs(25)))?;
    request(&mut s, req)?;
    read_block(&mut s)
}

/// Opens a service on the phone, such as `shell:...` or `localabstract:...`.
pub fn open(serial: &str, service: &str) -> io::Result<TcpStream> {
    let mut s = connect()?;
    s.set_read_timeout(Some(Duration::from_secs(10)))?;
    request(&mut s, &format!("host:transport:{serial}"))?;
    request(&mut s, service)?;
    s.set_read_timeout(None)?;
    Ok(s)
}

/// Runs a shell command and returns everything it prints.
pub fn shell(serial: &str, cmd: &str) -> io::Result<String> {
    let mut out = Vec::new();
    open(serial, &format!("shell:{cmd}"))?.read_to_end(&mut out)?;
    Ok(String::from_utf8_lossy(&out).into_owned())
}

/// Like `shell`, but binary-safe, and for commands that answer quickly.
pub fn exec(serial: &str, cmd: &str) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut s = open(serial, &format!("exec:{cmd}"))?;
    s.set_read_timeout(Some(Duration::from_secs(20)))?;
    s.read_to_end(&mut out)?;
    Ok(out)
}

fn packet(s: &mut TcpStream, id: &[u8; 4], n: u32, body: &[u8]) -> io::Result<()> {
    let mut b = Vec::with_capacity(8 + body.len());
    b.extend(id);
    b.extend(n.to_le_bytes());
    b.extend(body);
    s.write_all(&b)
}

/// The phone's own serial number, which stays the same whichever way it is connected. Empty if it doesn't tell.
pub fn identity(serial: &str) -> io::Result<String> {
    let said = exec(serial, "getprop ro.serialno")?;
    Ok(String::from_utf8_lossy(&said).trim().chars().filter(char::is_ascii_graphic).take(64).collect())
}

/// Whether something with this path is on the phone.
pub fn exists(serial: &str, remote: &str) -> io::Result<bool> {
    let mut s = open(serial, "sync:")?;
    s.set_read_timeout(Some(Duration::from_secs(10)))?;
    packet(&mut s, b"STAT", remote.len() as u32, remote.as_bytes())?;
    let mut reply = [0u8; 16]; // "STAT", mode, size, time
    s.read_exact(&mut reply)?;
    Ok(reply[4..8] != [0; 4])
}

/// Keeps a large file from crowding out taps, which share its connection. A byte sent after each piece comes
/// back once that piece is through, so only a little is ever on its way.
struct Pace {
    echo: TcpStream,
    on_the_way: usize,
}

impl Pace {
    const PIECES: usize = 4;

    fn new(serial: &str) -> Option<Pace> {
        let echo = open(serial, "exec:cat").ok()?;
        echo.set_read_timeout(Some(Duration::from_secs(20))).ok()?;
        Some(Pace { echo, on_the_way: 0 })
    }

    fn step(&mut self) -> io::Result<()> {
        self.echo.write_all(b".")?;
        self.on_the_way += 1;
        while self.on_the_way >= Self::PIECES {
            let mut back = [0u8; Self::PIECES];
            match self.echo.read(&mut back)? {
                0 => return Err(io::ErrorKind::UnexpectedEof.into()),
                n => self.on_the_way -= n.min(self.on_the_way),
            }
        }
        Ok(())
    }
}

/// Whether the other side said something that nobody has read yet, or hung up.
fn spoke(s: &TcpStream) -> io::Result<bool> {
    s.set_nonblocking(true)?;
    let seen = s.peek(&mut [0; 1]);
    s.set_nonblocking(false)?;
    match seen {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(false),
        Err(e) => Err(e),
    }
}

/// Copies data to a file on the phone, creating folders as needed. `progress` receives the number of bytes
/// sent so far. A `gentle` copy leaves room for taps and the picture.
pub fn push(
    serial: &str,
    mut data: impl Read,
    remote: &str,
    gentle: bool,
    mut progress: impl FnMut(u64),
) -> io::Result<()> {
    let mut s = open(serial, "sync:")?;
    // A phone that stopped answering must not hold up whatever is to be sent after this.
    s.set_write_timeout(Some(Duration::from_secs(60)))?;
    s.set_read_timeout(Some(Duration::from_secs(120)))?;
    let target = format!("{remote},{}", 0o100644);
    packet(&mut s, b"SEND", target.len() as u32, target.as_bytes())?;
    let mut buf = vec![0u8; 8 + (64 << 10)]; // "DATA", the length, and a piece
    buf[..4].copy_from_slice(b"DATA");
    let (mut pace, mut pieces, mut total) = (None, 0u64, 0);
    let refused = loop {
        let n = data.read(&mut buf[8..])?;
        if n == 0 {
            break false;
        }
        pieces += 1;
        // A file of one piece can't crowd anything out.
        if gentle && pieces == 2 {
            pace = Pace::new(serial);
        }
        buf[4..8].copy_from_slice(&(n as u32).to_le_bytes());
        s.write_all(&buf[..8 + n])?;
        // Before the end, the phone only says something if it can't go on, for example because it is full.
        if spoke(&s)? {
            break true;
        }
        if pace.as_mut().is_some_and(|p| p.step().is_err()) {
            pace = None; // the copy itself still says whether it works
        }
        total += n as u64;
        progress(total);
    };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as u32);
    if !refused {
        packet(&mut s, b"DONE", now, &[])?;
    }

    let mut head = [0u8; 8];
    s.read_exact(&mut head)?;
    if &head[..4] == b"OKAY" {
        return Ok(());
    }
    let n = u32::from_le_bytes([head[4], head[5], head[6], head[7]]).min(4096);
    let mut msg = vec![0u8; n as usize];
    s.read_exact(&mut msg)?;
    Err(err(String::from_utf8_lossy(&msg).into_owned()))
}

/// Something in a folder on the phone.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    pub folder: bool,
    /// Only the size's lowest 32 bits: adb's oldest way of listing works on every phone, but has no more.
    pub size: u32,
    /// Seconds since 1970.
    pub time: u32,
}

/// Lists folders on the phone, one after the other over one connection.
pub struct Lister(BufReader<TcpStream>);

impl Lister {
    pub fn new(serial: &str) -> io::Result<Lister> {
        let s = open(serial, "sync:")?;
        s.set_read_timeout(Some(Duration::from_secs(30)))?;
        Ok(Lister(BufReader::with_capacity(32 << 10, s)))
    }

    /// Everything in a folder, or nothing if it doesn't exist or is off limits.
    pub fn list(&mut self, folder: &str) -> io::Result<Vec<Entry>> {
        // With the slash at the end, a link to a folder counts as that folder.
        let path = format!("{}/", folder.trim_end_matches('/'));
        packet(self.0.get_mut(), b"LIST", path.len() as u32, path.as_bytes())?;
        read_list(&mut self.0)
    }
}

fn read_list(from: &mut impl Read) -> io::Result<Vec<Entry>> {
    let mut found = Vec::new();
    loop {
        let mut head = [0u8; 20]; // "DENT", mode, size, time, length of the name
        from.read_exact(&mut head)?;
        let n = |i: usize| u32::from_le_bytes([head[i], head[i + 1], head[i + 2], head[i + 3]]);
        match &head[..4] {
            b"DENT" if n(16) <= 4096 => {}
            b"DONE" => return Ok(found),
            _ => return Err(err("unexpected reply from the phone")),
        }
        let mut name = vec![0u8; n(16) as usize];
        from.read_exact(&mut name)?;
        let kind = n(4) & 0o170000;
        // Names that aren't valid text couldn't be asked for again.
        let Ok(name) = String::from_utf8(name) else { continue };
        if name != "." && name != ".." && matches!(kind, 0o040000 | 0o100000) {
            found.push(Entry { name, folder: kind == 0o040000, size: n(8), time: n(12) });
        }
    }
}

/// Text as one word of a shell command, whatever is in it.
pub fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// Copies a file from the phone. `progress` receives the number of bytes so far and in total, and returns false
/// to stop. The phone sends piece by piece, on demand: a file sent in one go would hold up the picture and taps,
/// which share its connection.
pub fn pull(serial: &str, remote: &str, to: &mut impl Write, mut progress: impl FnMut(u64, u64) -> bool) -> io::Result<()> {
    const PIECE: u64 = 256 << 10;
    const AHEAD: u64 = 2;
    let cmd = format!(
        "exec:f={}; stat -c %s \"$f\" 2>&1 || exit; exec 3<\"$f\" || exit; \
         while read x; do dd bs=65536 count=4 <&3 2>/dev/null || exit; done",
        quote(remote)
    );
    let mut s = open(serial, &cmd)?;
    s.set_read_timeout(Some(Duration::from_secs(20)))?;
    s.set_write_timeout(Some(Duration::from_secs(20)))?;
    let mut line = Vec::new();
    let mut byte = [0u8; 1];
    while s.read(&mut byte)? == 1 && byte[0] != b'\n' && line.len() < 300 {
        line.push(byte[0]);
    }
    let said = String::from_utf8_lossy(&line).trim().to_string();
    let Ok(total) = said.parse::<u64>() else {
        crate::log!("the phone can't read a file: {said}");
        return Err(err("the phone can't read this file"));
    };
    let mut buf = vec![0u8; 64 << 10];
    let (mut asked, mut done) = (0, 0);
    while done < total {
        while asked < total && asked < done + AHEAD * PIECE {
            s.write_all(b"\n")?;
            asked += PIECE;
        }
        let want = (total - done).min(buf.len() as u64) as usize;
        match s.read(&mut buf[..want])? {
            0 => return Err(err("the phone stopped sending")),
            n => {
                to.write_all(&buf[..n])?;
                done += n as u64;
            }
        }
        if !progress(done, total) {
            return Err(io::ErrorKind::Interrupted.into());
        }
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub serial: String,
    pub state: String,
    pub model: String,
}

impl Device {
    pub fn ready(&self) -> bool {
        self.state == "device"
    }
    pub fn wireless(&self) -> bool {
        self.serial.contains(':') || self.serial.contains("._adb-tls-connect")
    }
    pub fn name(&self) -> String {
        if self.model.is_empty() { "your phone".into() } else { self.model.replace('_', " ") }
    }
}

fn parse_devices(text: &str) -> Vec<Device> {
    text.lines()
        .filter_map(|line| {
            let mut f = line.split_whitespace();
            let (serial, state) = (f.next()?, f.next()?);
            let model = f.find_map(|t| t.strip_prefix("model:")).unwrap_or("");
            Some(Device { serial: serial.into(), state: state.into(), model: model.into() })
        })
        .collect()
}

/// Calls `on_change` now and whenever a phone is plugged in, removed or authorised.
/// Blocks without using CPU; returns when the adb server goes away.
pub fn track_devices(mut on_change: impl FnMut(Vec<Device>)) -> io::Result<()> {
    let mut s = connect()?;
    request(&mut s, "host:track-devices-l")?;
    loop {
        on_change(parse_devices(&read_block(&mut s)?));
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MdnsService {
    pub name: String,
    pub kind: String,
    pub addr: String,
}

pub fn mdns_services() -> io::Result<Vec<MdnsService>> {
    Ok(parse_mdns(&host("host:mdns:services")?))
}

fn parse_mdns(text: &str) -> Vec<MdnsService> {
    text.lines()
        .filter_map(|l| {
            let mut f = l.split_whitespace();
            Some(MdnsService { name: f.next()?.into(), kind: f.next()?.trim_end_matches('.').into(), addr: f.next()?.into() })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_list() {
        let d = parse_devices(
            "4A1X     device product:stallion model:Pixel_10a device:stallion transport_id:3\n\
             192.168.1.7:5555 offline transport_id:4\n\
             adb-4A1X-abc._adb-tls-connect._tcp unauthorized transport_id:5\n",
        );
        assert_eq!(d.len(), 3);
        assert_eq!(d[0].name(), "Pixel 10a");
        assert!(d[0].ready() && !d[0].wireless());
        assert!(!d[1].ready() && d[1].wireless());
        assert_eq!((d[2].state.as_str(), d[2].wireless()), ("unauthorized", true));
        assert_eq!(parse_devices(""), []);
    }

    #[test]
    fn mdns_list() {
        let m = parse_mdns("studio-ab12\t_adb-tls-pairing._tcp.\t192.168.1.7:37123\n");
        assert_eq!(m[0].kind, "_adb-tls-pairing._tcp");
        assert_eq!(m[0].addr, "192.168.1.7:37123");
    }

    #[test]
    fn unpacks_and_repairs_adb() {
        let dir = std::env::temp_dir().join(format!("kagami-test-{}", std::process::id()));
        unpack(&dir).unwrap();
        std::fs::write(dir.join("adb.exe"), b"damaged").unwrap();
        unpack(&dir).unwrap();
        for (name, data) in ADB_FILES {
            assert!(std::fs::read(dir.join(name)).unwrap() == data, "{name}");
        }
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), ADB_FILES.len(), "no temporary files left");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn folder_listing() {
        let entry = |mode: u32, size: u32, name: &[u8]| {
            let numbers = [mode, size, 1_700_000_000, name.len() as u32].map(u32::to_le_bytes).concat();
            [&b"DENT"[..], &numbers, name].concat()
        };
        let mut all = [
            entry(0o040771, 4096, b"."),
            entry(0o040771, 4096, b"Camera"),
            entry(0o100660, 5, "Fr\u{fc}hling 1.jpg".as_bytes()),
            entry(0o120777, 5, b"link"),
            entry(0o100660, 5, b"\xff\xfe"),
        ]
        .concat();
        assert!(read_list(&mut &all[..]).is_err(), "cut off");
        all.extend([b"DONE".as_slice(), &[0; 16]].concat());
        let found = read_list(&mut &all[..]).unwrap();
        let names: Vec<_> = found.iter().map(|e| (e.name.as_str(), e.folder)).collect();
        assert_eq!(names, [("Camera", true), ("Fr\u{fc}hling 1.jpg", false)]);
        assert_eq!((found[1].size, found[1].time), (5, 1_700_000_000));
    }

    #[test]
    fn nothing_escapes_the_quotes() {
        assert_eq!(quote("a b"), "'a b'");
        assert_eq!(quote("x'; reboot; '"), r"'x'\''; reboot; '\'''");
    }

    /// Stands in for adb and a phone that is full after `room` bytes. Tells what was asked for and how much arrived.
    fn little_phone(listener: std::net::TcpListener, room: usize, tell: std::sync::mpsc::Sender<(String, usize)>) {
        for mut s in listener.incoming().flatten() {
            let tell = tell.clone();
            std::thread::spawn(move || -> io::Result<()> {
                read_block(&mut s)?; // which phone
                s.write_all(b"OKAY")?;
                let service = read_block(&mut s)?;
                s.write_all(b"OKAY")?;
                if service.contains("serialno") {
                    return s.write_all(b"R5CT 1\r\n");
                }
                if service != "sync:" {
                    let _ = tell.send((service, 0));
                    let mut b = [0; 16];
                    loop {
                        match s.read(&mut b)? {
                            0 => return Ok(()),
                            n => s.write_all(&b[..n])?,
                        }
                    }
                }
                let (mut got, mut full) = (0, false);
                loop {
                    let mut head = [0u8; 8];
                    if s.read_exact(&mut head).is_err() {
                        break;
                    }
                    let n = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
                    if &head[..4] == b"DONE" {
                        if !full {
                            s.write_all(b"OKAY\0\0\0\0")?;
                        }
                        break;
                    }
                    s.read_exact(&mut vec![0; n])?;
                    got += if &head[..4] == b"DATA" { n } else { 0 };
                    if got > room && !std::mem::replace(&mut full, true) {
                        s.write_all(b"FAIL\x07\0\0\0no room")?;
                    }
                }
                let _ = tell.send((service, got));
                Ok(())
            });
        }
    }

    #[test]
    fn copying_to_the_phone() {
        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        std::env::set_var("ANDROID_ADB_SERVER_PORT", listener.local_addr().unwrap().port().to_string());
        let (tell, told) = std::sync::mpsc::channel();
        std::thread::spawn(move || little_phone(listener, 4 << 20, tell));
        let next = || told.recv_timeout(Duration::from_secs(10)).unwrap();

        // A small file needs nothing but the copy itself.
        push("x", &[1u8; 60_000][..], "/sdcard/a", true, |_| {}).unwrap();
        assert_eq!(next(), ("sync:".into(), 60_000));
        // A larger one is sent at a pace that leaves room for taps.
        let mut last = 0;
        push("x", &vec![1u8; 1_000_000][..], "/sdcard/b", true, |n| last = n).unwrap();
        assert_eq!((next(), next(), last), (("exec:cat".into(), 0), ("sync:".into(), 1_000_000), 1_000_000));
        // A phone that is full says so long before the end, and in its own words.
        let e = push("x", io::repeat(1).take(1 << 30), "/sdcard/c", true, |_| {}).unwrap_err();
        assert_eq!((e.to_string().as_str(), next().0.as_str()), ("no room", "exec:cat"));
        let sent = next().1;
        assert!(sent < 8 << 20, "sent {sent} bytes in vain");

        assert!(running());
        assert_eq!(identity("x").unwrap(), "R5CT1");
    }

    #[test]
    fn errors_are_put_plainly() {
        assert_eq!(plain(&io::ErrorKind::UnexpectedEof.into()), "The phone closed the connection.");
        assert_eq!(plain(&err("no room")), "no room");
    }

    #[test]
    fn request_framing() {
        assert_eq!(frame("host:version"), b"000chost:version");
        let mut s = std::io::Cursor::new(Vec::new());
        assert!(request(&mut s, &"x".repeat(0x10000)).is_err());
        assert!(s.get_ref().is_empty(), "nothing half-sent");
    }
}
