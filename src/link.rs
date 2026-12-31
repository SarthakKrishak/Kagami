//! The connection to Kagami's own small program on the phone (phone/src): it reports calls, carries both voices
//! while the PC takes part in one, and makes the small pictures of apps and files.
//!
//! Both directions carry messages of the form: type (1 byte), length (4 bytes), content.

use crate::adb;
use crate::audio::Player;
use crate::mic;
use crate::session::{invalid, spawn, Event, Mailbox};
use std::io::{self, BufReader, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CallState {
    #[default]
    None,
    Ringing,
    /// An internet call, which only its own app can answer.
    AppRinging,
    On,
    OnApp,
}

/// An app on the phone.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct AppInfo {
    pub package: String,
    pub name: String,
    pub icon: Vec<u8>,
}

enum Say {
    Voice(Vec<u8>),
    Other(u8, Vec<u8>),
}

#[derive(Default)]
struct Shared {
    stop: AtomicBool,
    socket: Mutex<Option<TcpStream>>,
    talk: Mutex<Option<Talk>>,
    muted: Arc<AtomicBool>,
    /// How often this PC asked to talk without an answer so far. The phone alone can't turn on the microphone.
    asked: AtomicU32,
}

/// The PC's part in a call.
struct Talk {
    player: Arc<Player>,
    stop: Arc<AtomicBool>,
}

impl Drop for Talk {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.player.stop();
    }
}

pub struct Link {
    pub serial: String,
    tx: Sender<Say>,
    shared: Arc<Shared>,
}

/// Where a copy of the phone-side server is kept for a moment.
pub const BASE: &str = "/data/local/tmp/kagami-base.jar";
const MAX_MESSAGE: usize = 1 << 20;
/// The phone's program ends by itself when it hears nothing for a good minute.
const SIGN_OF_LIFE: Duration = Duration::from_secs(20);
/// More of the voice than this waiting to be sent (0.2 s) is too old to be of use.
const VOICE_WAITING: usize = 10;

impl Link {
    pub fn start(serial: String, id: u32, mail: Mailbox) -> Link {
        let (tx, rx) = channel();
        let shared = Arc::new(Shared::default());
        let link = Link { serial: serial.clone(), tx: tx.clone(), shared: shared.clone() };
        spawn("link", move || {
            if let Err(e) = run(&serial, tx, rx, &shared, mail) {
                crate::log!("link: {e}");
            }
            *shared.talk.lock().unwrap() = None;
            mail.post(Event::LinkLost(id));
        });
        link
    }

    fn say(&self, kind: u8, content: &[u8]) {
        let _ = self.tx.send(Say::Other(kind, content.into()));
    }

    /// Takes part in the call from this PC, or hands it back to the phone.
    pub fn talk(&self, on: bool) {
        self.mute(false);
        if on {
            self.shared.asked.fetch_add(1, Ordering::Relaxed);
        } else {
            self.shared.asked.store(0, Ordering::Relaxed);
        }
        self.say(b'T', &[on as u8]);
    }

    pub fn mute(&self, on: bool) {
        self.shared.muted.store(on, Ordering::Relaxed);
    }

    pub fn answer(&self) {
        self.say(b'A', &[]);
    }

    pub fn hang_up(&self) {
        self.say(b'H', &[]);
    }

    /// Asks for an app's name and icon.
    pub fn describe(&self, package: &str) {
        self.say(b'I', package.as_bytes());
    }

    /// Asks for a small picture of a file. The answer carries the same number.
    pub fn thumbnail(&self, number: u32, path: &str) {
        self.say(b'M', &[&number.to_be_bytes(), path.as_bytes()].concat());
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        *self.shared.talk.lock().unwrap() = None;
        if let Some(s) = self.shared.socket.lock().unwrap().take() {
            let _ = s.shutdown(Shutdown::Both);
        }
    }
}

fn run(serial: &str, tx: Sender<Say>, rx: Receiver<Say>, shared: &Arc<Shared>, mail: Mailbox) -> io::Result<()> {
    // scrcpy's program contains what lets this one act as Android's own shell app. The session leaves a copy of it on
    // the phone for that. Both files are deleted at the start.
    const HELPER: &str = "/data/local/tmp/kagami-helper.jar";
    if !adb::exists(serial, BASE)? {
        adb::push(serial, adb::PHONE_SERVER, BASE, true, |_| {})?;
    }
    adb::push(serial, adb::PHONE_HELPER, HELPER, false, |_| {})?;
    let s = adb::open(serial, &format!("exec:CLASSPATH={HELPER}:{BASE} exec app_process / kagami.Helper 2>/dev/null"))?;
    *shared.socket.lock().unwrap() = Some(s.try_clone()?);
    if shared.stop.load(Ordering::Relaxed) {
        return Ok(());
    }
    let writer = s.try_clone()?;
    spawn("link-out", move || send(writer, rx));

    let mut from = BufReader::with_capacity(8 << 10, s);
    let mut hello = [0u8; 4];
    from.read_exact(&mut hello)?;
    if &hello != b"KGM1" {
        let mut more = Vec::new();
        let _ = from.take(400).read_to_end(&mut more);
        return Err(invalid(format!("unexpected answer: {}{}", String::from_utf8_lossy(&hello), String::from_utf8_lossy(&more))));
    }
    crate::log!("link ready");
    loop {
        let (kind, b) = read_message(&mut from)?;
        match kind {
            b'S' if b.len() == 2 => {
                let state = match b[0] {
                    1 => CallState::Ringing,
                    2 => CallState::AppRinging,
                    3 => CallState::On,
                    4 => CallState::OnApp,
                    _ => CallState::None,
                };
                mail.post(Event::Call { state, can_talk: b[1] != 0 });
            }
            b'V' => {
                if let Some(t) = &*shared.talk.lock().unwrap() {
                    t.player.push_mono(&b);
                }
            }
            b'R' => {
                let on = b.iter().any(|v| *v != 0);
                let talking = shared.talk.lock().unwrap().is_some();
                if !answered(&shared.asked, on, talking) {
                    crate::log!("the phone started to talk, but nobody here asked for it");
                    continue;
                }
                *shared.talk.lock().unwrap() = (on && !shared.stop.load(Ordering::Relaxed)).then(|| begin(&tx, shared, mail));
                mail.post(Event::Talking(on));
            }
            b'I' => mail.post(Event::App(parse_app(&b))),
            b'M' if b.len() >= 4 => {
                let number = u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
                mail.post(Event::Thumbnail(number, b[4..].to_vec()));
            }
            b'L' => crate::log!("phone's helper: {}", String::from_utf8_lossy(&b)),
            _ => {}
        }
    }
}

/// Takes note of the phone's answer to a request to talk, which is a yes or a no each time. When a talk that was going
/// on ends, that is no answer. Returns false for a yes that nobody asked for.
fn answered(asked: &AtomicU32, yes: bool, talking: bool) -> bool {
    if !yes && talking {
        return true;
    }
    let waiting = asked.load(Ordering::Relaxed);
    let expected = waiting > 0 && asked.compare_exchange(waiting, waiting - 1, Ordering::Relaxed, Ordering::Relaxed).is_ok();
    expected || !yes
}

/// Turns on the microphone and the speakers for a call.
fn begin(tx: &Sender<Say>, shared: &Shared, mail: Mailbox) -> Talk {
    let (player, stop) = (Player::start(true), Arc::new(AtomicBool::new(false)));
    let (voice, end) = (tx.clone(), tx.clone());
    mic::start(
        stop.clone(),
        shared.muted.clone(),
        move |sound| _ = voice.send(Say::Voice(sound)),
        move |why| {
            let _ = end.send(Say::Other(b'T', vec![0]));
            mail.post(Event::Toast(why.into()));
        },
    );
    Talk { player, stop }
}

fn send(mut s: TcpStream, rx: Receiver<Say>) {
    let mut out = Vec::with_capacity(2048);
    loop {
        let first = match rx.recv_timeout(SIGN_OF_LIFE) {
            Ok(say) => say,
            Err(RecvTimeoutError::Timeout) => Say::Other(b'P', Vec::new()),
            Err(RecvTimeoutError::Disconnected) => return,
        };
        let mut all = vec![first];
        all.extend(rx.try_iter());
        pack(&all, &mut out);
        if s.write_all(&out).is_err() {
            return;
        }
    }
}

/// Everything that waited, without voice that is too old.
fn pack(all: &[Say], out: &mut Vec<u8>) {
    out.clear();
    let mut old = all.iter().filter(|s| matches!(s, Say::Voice(_))).count().saturating_sub(VOICE_WAITING);
    for say in all {
        let (kind, content) = match say {
            Say::Voice(_) if old > 0 => {
                old -= 1;
                continue;
            }
            Say::Voice(v) => (b'V', v),
            Say::Other(kind, content) => (*kind, content),
        };
        out.push(kind);
        out.extend((content.len() as u32).to_be_bytes());
        out.extend(content);
    }
}

fn read_message(from: &mut impl Read) -> io::Result<(u8, Vec<u8>)> {
    let mut head = [0u8; 5];
    from.read_exact(&mut head)?;
    let n = u32::from_be_bytes([head[1], head[2], head[3], head[4]]) as usize;
    if n > MAX_MESSAGE {
        return Err(invalid("message too long"));
    }
    let mut content = vec![0u8; n];
    from.read_exact(&mut content)?;
    Ok((head[0], content))
}

/// Package, 0, name, 0, icon. The last two are missing if the phone doesn't know the app.
fn parse_app(b: &[u8]) -> AppInfo {
    let mut parts = b.splitn(3, |v| *v == 0);
    let mut text = || String::from_utf8_lossy(parts.next().unwrap_or_default()).into_owned();
    let (package, name) = (text(), text());
    AppInfo { package, name, icon: parts.next().unwrap_or_default().to_vec() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_survive_the_way() {
        let all = [Say::Other(b'I', b"com.example".to_vec()), Say::Voice(vec![1, 2]), Say::Other(b'P', vec![])];
        let mut out = Vec::new();
        pack(&all, &mut out);
        let mut from = &out[..];
        assert_eq!(read_message(&mut from).unwrap(), (b'I', b"com.example".to_vec()));
        assert_eq!(read_message(&mut from).unwrap(), (b'V', vec![1, 2]));
        assert_eq!(read_message(&mut from).unwrap(), (b'P', vec![]));
        assert!(read_message(&mut from).is_err());
        assert!(read_message(&mut &b"V\xff\xff\xff\xff"[..]).is_err());
    }

    #[test]
    fn old_voice_is_dropped_but_never_a_command() {
        let mut all: Vec<Say> = (0..30).map(|i| Say::Voice(vec![i])).collect();
        all.insert(0, Say::Other(b'H', vec![]));
        let mut out = Vec::new();
        pack(&all, &mut out);
        let mut from = &out[..];
        assert_eq!(read_message(&mut from).unwrap().0, b'H');
        let left: Vec<u8> = std::iter::from_fn(|| read_message(&mut from).ok()).map(|m| m.1[0]).collect();
        assert_eq!(left, (20..30).collect::<Vec<_>>());
    }

    #[test]
    fn the_microphone_needs_a_click_here() {
        let asked = AtomicU32::new(0);
        assert!(!answered(&asked, true, false), "the phone alone");
        // A click, and a second request because the call changed meanwhile: yes, end of the first, yes.
        asked.store(2, Ordering::Relaxed);
        assert!(answered(&asked, true, false) && answered(&asked, false, true) && answered(&asked, true, false));
        assert!(!answered(&asked, true, true), "both are used up");
        // A no uses up its request as well.
        asked.store(1, Ordering::Relaxed);
        assert!(answered(&asked, false, false) && !answered(&asked, true, false));
        // The end of a talk that nobody waits for changes nothing.
        assert!(answered(&asked, false, true) && answered(&asked, false, false));
        assert_eq!(asked.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn apps() {
        let a = parse_app(b"com.example\0Example\0\x89PNG\0\0");
        assert_eq!((a.package.as_str(), a.name.as_str(), &a.icon[..]), ("com.example", "Example", &b"\x89PNG\0\0"[..]));
        assert_eq!(parse_app(b"com.gone\0"), AppInfo { package: "com.gone".into(), ..Default::default() });
        assert_eq!(parse_app(b""), AppInfo::default());
    }
}
