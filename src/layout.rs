//! Where everything sits in the window, and what is under the mouse.
//! Sizes marked "dip" are 96-dpi units; everything else is physical pixels.

pub const BAR: f32 = 40.0; // dip
const GAP: f32 = 8.0;
const BEZEL: f32 = 10.0;
const SIDE: f32 = 4.0; // how far the power and volume keys stick out
const CORNER: f32 = 30.0; // size of the resize grips
pub const BUTTON: f32 = 32.0;
pub const PAD: f32 = 5.0;
/// Smallest and largest length of the phone's long side.
pub const MIN_LONG: f32 = 480.0;

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Nothing,
    Screen,
    Bezel,
    /// Resize grips; the flags say whether it is a right and a bottom corner.
    Corner { right: bool, bottom: bool },
    Bar,
    Close,
    Minimize,
    Pin,
    Back,
    Home,
    Recents,
    Menu,
    Power,
    VolumeUp,
    VolumeDown,
    Primary,
    Secondary,
}

/// Toolbar buttons from the left edge, and from the right edge inwards.
pub const LEFT: [Hit; 3] = [Hit::Close, Hit::Minimize, Hit::Pin];
pub const RIGHT: [Hit; 4] = [Hit::Menu, Hit::Recents, Hit::Home, Hit::Back];
/// Side keys as (key, start, length) fractions of the body's height.
pub const KEYS: [(Hit, f32, f32); 3] =
    [(Hit::Power, 0.265, 0.062), (Hit::VolumeUp, 0.360, 0.072), (Hit::VolumeDown, 0.436, 0.072)];

#[derive(Clone, Copy, Debug)]
pub struct Layout {
    pub scale: f32,
    pub win: (i32, i32),
    pub bar: Rect,
    pub body: Rect,
    pub screen: Rect,
    /// Corner radius of the screen, pixels.
    pub radius: f32,
    pub video: (u32, u32),
}

impl Layout {
    /// `long` is the length of the screen's long side in pixels.
    pub fn new(long: i32, video: (u32, u32), scale: f32) -> Layout {
        let px = |dip: f32| (dip * scale).round() as i32;
        let (vw, vh) = (video.0.max(1) as f32, video.1.max(1) as f32);
        let k = long as f32 / vw.max(vh);
        let (w, h) = ((vw * k).round() as i32, (vh * k).round() as i32);
        let (bezel, top) = (px(BEZEL), px(BAR) + px(GAP));
        let body = Rect { x: 0, y: top, w: w + 2 * bezel, h: h + 2 * bezel };
        Layout {
            scale,
            win: (body.w + px(SIDE), top + body.h),
            bar: Rect { x: 0, y: 0, w: body.w, h: px(BAR) },
            body,
            screen: Rect { x: bezel, y: top + bezel, w, h },
            radius: w.min(h) as f32 * 0.105,
            video,
        }
    }

    /// Longest screen side that still fits a work area of the given size.
    pub fn fit(work: (i32, i32), video: (u32, u32), scale: f32) -> i32 {
        let (vw, vh) = (video.0.max(1) as f32, video.1.max(1) as f32);
        let room_w = work.0 as f32 - (2.0 * BEZEL + SIDE) * scale - 2.0;
        let room_h = work.1 as f32 - (2.0 * BEZEL + BAR + GAP) * scale - 2.0;
        ((room_w / vw).min(room_h / vh) * vw.max(vh)) as i32
    }

    pub fn portrait(&self) -> bool {
        self.video.1 >= self.video.0
    }

    /// Side key rectangle in body units (pixels from the body's top left).
    pub fn key_span(&self, start: f32, len: f32) -> (i32, i32) {
        ((self.body.h as f32 * start) as i32, (self.body.h as f32 * len) as i32)
    }

    /// The two buttons on message screens, in dips relative to the screen.
    pub fn card_buttons(&self) -> [(Hit, f32, f32, f32, f32); 2] {
        let (w, h) = (self.screen.w as f32 / self.scale, self.screen.h as f32 / self.scale);
        [(Hit::Primary, 28.0, h - 128.0, w - 56.0, 42.0), (Hit::Secondary, 28.0, h - 78.0, w - 56.0, 36.0)]
    }

    /// `card` is true while a message is shown instead of the phone's picture.
    pub fn hit(&self, x: i32, y: i32, card: bool) -> Hit {
        let s = self.scale;
        if x < 0 || y < 0 || x >= self.win.0 || y >= self.win.1 {
            return Hit::Nothing;
        }
        if y < self.body.y {
            if !self.bar.contains(x, y) {
                return Hit::Bar;
            }
            let slot = |d: f32| ((d / s - PAD) >= 0.0).then(|| ((d / s - PAD) / BUTTON) as usize);
            let left = slot(x as f32).and_then(|i| LEFT.get(i));
            let right = slot((self.bar.w - 1 - x) as f32).and_then(|i| RIGHT.get(i));
            return *left.or(right).unwrap_or(&Hit::Bar);
        }
        if self.screen.contains(x, y) {
            if card {
                let (dx, dy) = ((x - self.screen.x) as f32 / s, (y - self.screen.y) as f32 / s);
                for (hit, bx, by, bw, bh) in self.card_buttons() {
                    if dx >= bx && dy >= by && dx < bx + bw && dy < by + bh {
                        return hit;
                    }
                }
            }
            return Hit::Screen;
        }
        if self.portrait() && x >= self.body.w - (6.0 * s) as i32 {
            for (hit, start, len) in KEYS {
                let (top, h) = self.key_span(start, len);
                if (top..top + h).contains(&(y - self.body.y)) {
                    return hit;
                }
            }
        }
        let grip = (CORNER * s) as i32;
        let (l, r) = (x < grip, x >= self.body.w - grip);
        let (t, b) = (y < self.body.y + grip, y >= self.body.y + self.body.h - grip);
        if (l || r) && (t || b) {
            return Hit::Corner { right: r, bottom: b };
        }
        Hit::Bezel
    }

    /// Window pixel to video pixel, kept inside the picture.
    pub fn to_video(&self, x: i32, y: i32) -> (i32, i32) {
        let map = |p: i32, start: i32, len: i32, video: u32| {
            let v = (p - start) as f32 + 0.5;
            ((v * video as f32 / len as f32) as i32).clamp(0, video as i32 - 1)
        };
        (map(x, self.screen.x, self.screen.w, self.video.0), map(y, self.screen.y, self.screen.h, self.video.1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corners_of_the_screen_map_to_corners_of_the_video() {
        for scale in [1.0, 1.25, 1.5, 2.0] {
            for video in [(712, 1600), (1600, 712)] {
                let l = Layout::new(850, video, scale);
                let s = l.screen;
                assert_eq!(l.to_video(s.x, s.y), (0, 0));
                assert_eq!(l.to_video(s.x + s.w - 1, s.y + s.h - 1), (video.0 as i32 - 1, video.1 as i32 - 1));
                assert_eq!(l.to_video(-500, 9999), (0, video.1 as i32 - 1));
                let (cx, cy) = l.to_video(s.x + s.w / 2, s.y + s.h / 2);
                assert!((cx - video.0 as i32 / 2).abs() <= 2 && (cy - video.1 as i32 / 2).abs() <= 2);
            }
        }
    }

    #[test]
    fn everything_fits_the_work_area() {
        for (work, video) in [((1920, 1032), (712, 1600)), ((1920, 1032), (1600, 712)), ((1366, 720), (1080, 2424))] {
            let l = Layout::new(Layout::fit(work, video, 1.0), video, 1.0);
            assert!(l.win.0 <= work.0 && l.win.1 <= work.1, "{l:?}");
            assert!(l.win.0 >= work.0 - 6 || l.win.1 >= work.1 - 6, "wastes space: {l:?}");
        }
    }

    #[test]
    fn hits() {
        let l = Layout::new(850, (712, 1600), 1.0);
        assert_eq!(l.hit(10, 10, false), Hit::Close);
        assert_eq!(l.hit(l.bar.w - 10, 10, false), Hit::Menu);
        assert_eq!(l.hit(l.bar.w / 2 - 20, 20, false), Hit::Bar);
        assert_eq!(l.hit(200, 400, false), Hit::Screen);
        assert_eq!(l.hit(3, 400, false), Hit::Bezel);
        assert_eq!(l.hit(2, l.win.1 - 2, false), Hit::Corner { right: false, bottom: true });
        let power = l.body.y + (l.body.h as f32 * 0.29) as i32;
        assert_eq!(l.hit(l.win.0 - 2, power, false), Hit::Power);
        let (_, x, y, ..) = l.card_buttons()[0];
        let (x, y) = (l.screen.x + x as i32 + 5, l.screen.y + y as i32 + 5);
        assert_eq!(l.hit(x, y, true), Hit::Primary);
        assert_eq!(l.hit(x, y, false), Hit::Screen);
        assert_eq!(l.hit(-1, 5, false), Hit::Nothing);
    }

    #[test]
    fn toolbar_buttons_never_overlap_at_the_smallest_size() {
        let l = Layout::new(MIN_LONG as i32, (1080, 2424), 1.0);
        assert!(l.bar.w as f32 >= (LEFT.len() + RIGHT.len()) as f32 * BUTTON + 2.0 * PAD, "{}", l.bar.w);
    }
}
