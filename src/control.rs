//! scrcpy 5.2 control protocol: messages sent to the phone, and messages it sends back.
//! All integers are big-endian.

use std::io::{self, Read};

pub const ACTION_DOWN: u8 = 0;
pub const ACTION_UP: u8 = 1;
pub const ACTION_MOVE: u8 = 2;

pub const BUTTON_PRIMARY: u32 = 1;

/// Pointer ids understood by the server. "Generic finger" makes the mouse behave like a touch.
pub const POINTER_FINGER: u64 = -2i64 as u64;
pub const POINTER_VIRTUAL_FINGER: u64 = -3i64 as u64;

pub const COPY_KEY_COPY: u8 = 1;
pub const COPY_KEY_CUT: u8 = 2;

const MESSAGE_MAX: usize = 1 << 18;
const CLIPBOARD_MAX: usize = MESSAGE_MAX - 14;
/// The server's limit for one INJECT_TEXT message.
pub const TEXT_MAX: usize = 300;

/// A point in video pixels, tagged with the video size it was computed for. The server ignores
/// positions whose size is stale, which protects against taps landing wrong during a rotation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Position {
    pub x: i32,
    pub y: i32,
    pub width: u16,
    pub height: u16,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    Key { action: u8, keycode: u32, repeat: u32, meta: u32 },
    Text(String),
    Touch { action: u8, pointer: u64, pos: Position, pressure: f32, action_button: u32, buttons: u32 },
    Scroll { pos: Position, h: f32, v: f32 },
    BackOrScreenOn { action: u8 },
    ExpandNotifications,
    ExpandSettings,
    CollapsePanels,
    GetClipboard { copy_key: u8 },
    SetClipboard { sequence: u64, paste: bool, text: String },
    SetDisplayPower(bool),
    Rotate,
    /// Opens the app with this package name.
    StartApp(String),
    /// Start the picture afresh, with a complete one.
    ResetVideo,
    ScanFile(String),
}

impl Msg {
    pub fn write(&self, b: &mut Vec<u8>) {
        match self {
            Msg::Key { action, keycode, repeat, meta } => {
                b.extend([0, *action]);
                put32(b, *keycode);
                put32(b, *repeat);
                put32(b, *meta);
            }
            Msg::Text(t) => {
                b.push(1);
                put_str(b, t, TEXT_MAX);
            }
            Msg::Touch { action, pointer, pos, pressure, action_button, buttons } => {
                b.extend([2, *action]);
                b.extend(pointer.to_be_bytes());
                put_pos(b, pos);
                b.extend(u16_fixed(*pressure).to_be_bytes());
                put32(b, *action_button);
                put32(b, *buttons);
            }
            Msg::Scroll { pos, h, v } => {
                b.push(3);
                put_pos(b, pos);
                b.extend(i16_fixed(h / 16.0).to_be_bytes());
                b.extend(i16_fixed(v / 16.0).to_be_bytes());
                put32(b, 0);
            }
            Msg::BackOrScreenOn { action } => b.extend([4, *action]),
            Msg::ExpandNotifications => b.push(5),
            Msg::ExpandSettings => b.push(6),
            Msg::CollapsePanels => b.push(7),
            Msg::GetClipboard { copy_key } => b.extend([8, *copy_key]),
            Msg::SetClipboard { sequence, paste, text } => {
                b.push(9);
                b.extend(sequence.to_be_bytes());
                b.push(*paste as u8);
                put_str(b, text, CLIPBOARD_MAX);
            }
            Msg::SetDisplayPower(on) => b.extend([10, *on as u8]),
            Msg::Rotate => b.push(11),
            Msg::StartApp(package) => {
                let name = truncate(package, 255);
                b.extend([16, name.len() as u8]);
                b.extend(name.as_bytes());
            }
            Msg::ResetVideo => b.push(17),
            Msg::ScanFile(path) => {
                b.push(22);
                put_str(b, path, CLIPBOARD_MAX);
            }
        }
    }

    /// True when a newer message of the same kind makes this one pointless to send.
    pub fn superseded_by(&self, next: &Msg) -> bool {
        matches!((self, next),
            (Msg::Touch { action: ACTION_MOVE, pointer: a, .. }, Msg::Touch { action: ACTION_MOVE, pointer: b, .. }) if a == b)
    }
}

fn put32(b: &mut Vec<u8>, v: u32) {
    b.extend(v.to_be_bytes());
}

fn put_pos(b: &mut Vec<u8>, p: &Position) {
    b.extend(p.x.to_be_bytes());
    b.extend(p.y.to_be_bytes());
    b.extend(p.width.to_be_bytes());
    b.extend(p.height.to_be_bytes());
}

fn put_str(b: &mut Vec<u8>, s: &str, max: usize) {
    let s = truncate(s, max);
    put32(b, s.len() as u32);
    b.extend(s.as_bytes());
}

/// Cuts at a character boundary so the phone never receives broken UTF-8.
pub fn truncate(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn u16_fixed(f: f32) -> u16 {
    ((f.clamp(0.0, 1.0) * 65536.0) as u32).min(0xffff) as u16
}

fn i16_fixed(f: f32) -> i16 {
    ((f.clamp(-1.0, 1.0) * 32768.0) as i32).min(0x7fff) as i16
}

#[derive(Debug, PartialEq)]
pub enum DeviceMsg {
    Clipboard(String),
    AckClipboard(u64),
    Other,
}

pub fn read_device_msg(r: &mut impl Read) -> io::Result<DeviceMsg> {
    let mut t = [0u8; 1];
    r.read_exact(&mut t)?;
    match t[0] {
        0 => {
            let mut n = [0u8; 4];
            r.read_exact(&mut n)?;
            let n = u32::from_be_bytes(n) as usize;
            if n > MESSAGE_MAX {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "clipboard message too long"));
            }
            let mut buf = vec![0u8; n];
            r.read_exact(&mut buf)?;
            Ok(DeviceMsg::Clipboard(String::from_utf8_lossy(&buf).into_owned()))
        }
        1 => {
            let mut n = [0u8; 8];
            r.read_exact(&mut n)?;
            Ok(DeviceMsg::AckClipboard(u64::from_be_bytes(n)))
        }
        2 => {
            let mut h = [0u8; 4];
            r.read_exact(&mut h)?;
            let mut buf = vec![0u8; u16::from_be_bytes([h[2], h[3]]) as usize];
            r.read_exact(&mut buf)?;
            Ok(DeviceMsg::Other)
        }
        t => Err(io::Error::new(io::ErrorKind::InvalidData, format!("unknown device message {t}"))),
    }
}

/// Byte vectors copied from scrcpy 5.2's own tests (app/tests/test_control_msg_serialize.c).
#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(m: Msg) -> Vec<u8> {
        let mut b = Vec::new();
        m.write(&mut b);
        b
    }

    #[test]
    fn keycode() {
        assert_eq!(
            bytes(Msg::Key { action: ACTION_UP, keycode: 66, repeat: 5, meta: 0x41 }),
            [0, 1, 0, 0, 0, 0x42, 0, 0, 0, 5, 0, 0, 0, 0x41]
        );
    }

    #[test]
    fn text() {
        let mut want = vec![1, 0, 0, 0, 0x0d];
        want.extend(b"hello, world!");
        assert_eq!(bytes(Msg::Text("hello, world!".into())), want);
        let long = bytes(Msg::Text("a".repeat(400)));
        assert_eq!(long[..5], [1, 0, 0, 1, 0x2c]);
        assert_eq!(long.len(), 305);
    }

    #[test]
    fn touch() {
        let m = Msg::Touch {
            action: ACTION_DOWN,
            pointer: 0x1234567887654321,
            pos: Position { x: 100, y: 200, width: 1080, height: 1920 },
            pressure: 1.0,
            action_button: BUTTON_PRIMARY,
            buttons: BUTTON_PRIMARY,
        };
        assert_eq!(
            bytes(m),
            [
                2, 0, 0x12, 0x34, 0x56, 0x78, 0x87, 0x65, 0x43, 0x21, 0, 0, 0, 0x64, 0, 0, 0, 0xc8, 0x04, 0x38, 0x07, 0x80,
                0xff, 0xff, 0, 0, 0, 1, 0, 0, 0, 1
            ]
        );
    }

    #[test]
    fn scroll() {
        let m = Msg::Scroll { pos: Position { x: 260, y: 1026, width: 1080, height: 1920 }, h: 16.0, v: -16.0 };
        assert_eq!(
            bytes(m),
            [3, 0, 0, 1, 4, 0, 0, 4, 2, 4, 0x38, 7, 0x80, 0x7f, 0xff, 0x80, 0, 0, 0, 0, 0]
        );
    }

    #[test]
    fn clipboard_and_simple() {
        let mut want = vec![9, 1, 2, 3, 4, 5, 6, 7, 8, 1, 0, 0, 0, 0x0d];
        want.extend(b"hello, world!");
        assert_eq!(
            bytes(Msg::SetClipboard { sequence: 0x0102030405060708, paste: true, text: "hello, world!".into() }),
            want
        );
        assert_eq!(
            bytes(Msg::SetClipboard { sequence: 1, paste: true, text: "a".repeat(MESSAGE_MAX) }).len(),
            MESSAGE_MAX
        );
        assert_eq!(bytes(Msg::GetClipboard { copy_key: COPY_KEY_COPY }), [8, 1]);
        assert_eq!(bytes(Msg::BackOrScreenOn { action: ACTION_UP }), [4, 1]);
        assert_eq!(bytes(Msg::ExpandNotifications), [5]);
        assert_eq!(bytes(Msg::ExpandSettings), [6]);
        assert_eq!(bytes(Msg::CollapsePanels), [7]);
        assert_eq!(bytes(Msg::SetDisplayPower(true)), [10, 1]);
        assert_eq!(bytes(Msg::Rotate), [11]);
    }

    #[test]
    fn truncation_keeps_utf8_valid() {
        assert_eq!(truncate("héllo", 2), "h");
        assert_eq!(truncate("नमस्ते", 4), "न");
        assert_eq!(truncate("abc", 10), "abc");
    }

    #[test]
    fn moves_merge_but_down_and_up_do_not() {
        let t = |action, pointer| Msg::Touch {
            action,
            pointer,
            pos: Position { x: 0, y: 0, width: 1, height: 1 },
            pressure: 1.0,
            action_button: 0,
            buttons: 1,
        };
        assert!(t(ACTION_MOVE, 1).superseded_by(&t(ACTION_MOVE, 1)));
        assert!(!t(ACTION_MOVE, 1).superseded_by(&t(ACTION_MOVE, 2)));
        assert!(!t(ACTION_DOWN, 1).superseded_by(&t(ACTION_MOVE, 1)));
        assert!(!t(ACTION_MOVE, 1).superseded_by(&t(ACTION_UP, 1)));
    }

    #[test]
    fn device_messages() {
        let mut clip: &[u8] = &[0, 0, 0, 0, 3, 0x41, 0x42, 0x43];
        assert_eq!(read_device_msg(&mut clip).unwrap(), DeviceMsg::Clipboard("ABC".into()));
        let mut ack: &[u8] = &[1, 1, 2, 3, 4, 5, 6, 7, 8];
        assert_eq!(read_device_msg(&mut ack).unwrap(), DeviceMsg::AckClipboard(0x0102030405060708));
        let mut uhid: &[u8] = &[2, 0, 42, 0, 5, 1, 2, 3, 4, 5];
        assert_eq!(read_device_msg(&mut uhid).unwrap(), DeviceMsg::Other);
        assert!(uhid.is_empty());
    }
}
