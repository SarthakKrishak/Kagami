//! Windows virtual keys -> Android key codes, for keys that do not produce text.

pub const HOME: u32 = 3;
pub const VOLUME_UP: u32 = 24;
pub const VOLUME_DOWN: u32 = 25;
pub const POWER: u32 = 26;
pub const APP_SWITCH: u32 = 187;

pub const META_SHIFT: u32 = 0x01 | 0x40;
pub const META_ALT: u32 = 0x02 | 0x10;
pub const META_CTRL: u32 = 0x1000 | 0x2000;

/// Keys that act on their own and never arrive as characters.
pub fn special(vk: u16) -> Option<u32> {
    Some(match vk {
        0x08 => 67,  // Backspace
        0x09 => 61,  // Tab
        0x0D => 66,  // Enter
        0x21 => 92,  // Page Up
        0x22 => 93,  // Page Down
        0x23 => 123, // End
        0x24 => 122, // Home
        0x25 => 21,  // Left
        0x26 => 19,  // Up
        0x27 => 22,  // Right
        0x28 => 20,  // Down
        0x2D => 124, // Insert
        0x2E => 112, // Delete
        _ => return None,
    })
}

/// Letters, digits and punctuation, used for shortcuts such as Ctrl+A.
pub fn shortcut(vk: u16) -> Option<u32> {
    Some(match vk {
        0x30..=0x39 => 7 + (vk - 0x30) as u32,
        0x41..=0x5A => 29 + (vk - 0x41) as u32,
        0x20 => 62,
        0xBC => 55, // ,
        0xBE => 56, // .
        0xBF => 76, // /
        _ => return special(vk),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_match_android() {
        assert_eq!(special(0x0D), Some(66));
        assert_eq!(special(0x08), Some(67));
        assert_eq!(shortcut(b'A' as u16), Some(29));
        assert_eq!(shortcut(b'Z' as u16), Some(54));
        assert_eq!(shortcut(b'0' as u16), Some(7));
        assert_eq!(shortcut(b'9' as u16), Some(16));
        assert_eq!(special(b'A' as u16), None);
    }
}
