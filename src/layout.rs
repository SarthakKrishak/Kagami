//! Where everything sits in the window, and what is under the mouse.
//! Sizes marked "dip" are 96-dpi units; everything else is physical pixels.

pub const BAR: f32 = 40.0; // dip
const GAP: f32 = 8.0;
const BEZEL: f32 = 10.0;
const SIDE: f32 = 4.0; // how far the power and volume keys stick out
const CORNER: f32 = 30.0; // size of the resize grips
/// In full screen mode: width of the toolbar, and how close to the top edge the mouse brings it out.
const FULL_BAR: f32 = 440.0;
const EDGE: i32 = 2;
/// Messages are made for a screen of at least this size; on smaller ones they shrink.
const CARD: (f32, f32) = (320.0, 720.0);
pub const BUTTON: f32 = 30.0;
pub const PAD: f32 = 4.0;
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
    Full,
    Send,
    Back,
    Home,
    Recents,
    Rotate,
    Menu,
    Power,
    VolumeUp,
    VolumeDown,
    Primary,
    Secondary,
    // During a phone call:
    Answer,
    HangUp,
    /// Take part in the call from this PC.
    Talk,
    Mute,
    /// Go on talking on the phone.
    HandBack,
}

/// What the toolbar offers during a phone call.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Strip {
    #[default]
    None,
    Ringing,
    /// Which of the buttons there are.
    Call { talk: bool, hang_up: bool },
    Talking { hang_up: bool },
}

/// A button on the toolbar: left edge and width in dips.
pub struct Item {
    pub hit: Hit,
    pub x: f32,
    pub w: f32,
}

/// Toolbar buttons from the left edge, and from the right edge inwards.
/// The last ones give way when the bar is short; they are in the menu as well.
const LEFT: [Hit; 4] = [Hit::Close, Hit::Minimize, Hit::Full, Hit::Send];
const RIGHT: [Hit; 5] = [Hit::Menu, Hit::Recents, Hit::Home, Hit::Back, Hit::Rotate];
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
    /// A message is shown instead of the phone's picture.
    pub card: bool,
    /// Covers the whole monitor, with nothing around the phone's screen.
    pub full: bool,
    /// The toolbar is out, in full screen mode.
    pub bar_out: bool,
    pub strip: Strip,
}

impl Layout {
    /// `long` is the length of the screen's long side in pixels.
    pub fn new(long: i32, video: (u32, u32), scale: f32, card: bool) -> Layout {
        let px = |dip: f32| (dip * scale).round() as i32;
        let (vw, vh) = (video.0.max(1) as f32, video.1.max(1) as f32);
        let k = long as f32 / vw.max(vh);
        let (w, h) = (((vw * k).round() as i32).max(1), ((vh * k).round() as i32).max(1));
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
            card,
            full: false,
            bar_out: false,
            strip: Strip::None,
        }
    }

    /// Full screen mode on a monitor of the given size.
    pub fn full(win: (i32, i32), video: (u32, u32), scale: f32, card: bool) -> Layout {
        let px = |dip: f32| (dip * scale).round() as i32;
        let (vw, vh) = (video.0.max(1) as f32, video.1.max(1) as f32);
        let room = if card { win.1.min(px(860.0)) } else { win.1 };
        let k = (win.0 as f32 / vw).min(room as f32 / vh);
        let (w, h) = (((vw * k).round() as i32).clamp(1, win.0), ((vh * k).round() as i32).clamp(1, win.1));
        let screen = Rect { x: (win.0 - w) / 2, y: (win.1 - h) / 2, w, h };
        let bar = px(FULL_BAR).min(win.0);
        Layout {
            scale,
            win,
            bar: Rect { x: (win.0 - bar) / 2, y: px(6.0), w: bar, h: px(BAR) },
            body: screen,
            screen,
            radius: if card { w.min(h) as f32 * 0.105 } else { 0.0 },
            video,
            card,
            full: true,
            bar_out: false,
            strip: Strip::None,
        }
    }

    /// Longest screen side that still fits a work area of the given size.
    pub fn fit(work: (i32, i32), video: (u32, u32), scale: f32) -> i32 {
        let (vw, vh) = (video.0.max(1) as f32, video.1.max(1) as f32);
        let room_w = work.0 as f32 - (2.0 * BEZEL + SIDE) * scale - 2.0;
        let room_h = work.1 as f32 - (2.0 * BEZEL + BAR + GAP) * scale - 2.0;
        (((room_w / vw).min(room_h / vh) * vw.max(vh)) as i32).max(1)
    }

    /// Toolbar buttons on the left and on the right that fit beside a few letters of the phone's name.
    pub fn buttons(&self) -> (&'static [Hit], &'static [Hit]) {
        let fit = (self.bar.w as f32 / self.scale - 2.0 * PAD - 56.0) / BUTTON;
        (&LEFT[..if fit >= 8.0 { 4 } else { 3 }], &RIGHT[..if fit >= 9.0 { 5 } else { 4 }])
    }

    /// Every button on the toolbar. In a call, those for the call take the place of others, which are in the menu
    /// or on the phone's screen as well.
    pub fn items(&self) -> Vec<Item> {
        let w = self.bar.w as f32 / self.scale;
        let (mut left, mut right) = self.buttons();
        let mut call: Vec<(Hit, f32)> = Vec::new();
        if self.strip != Strip::None {
            left = &LEFT[..2];
            right = &RIGHT[..if w >= 420.0 { 4 } else { 1 }];
            let room = w - 2.0 * PAD - (left.len() + right.len()) as f32 * BUTTON;
            call = match self.strip {
                Strip::Ringing => vec![(Hit::Answer, 44.0), (Hit::HangUp, 44.0)],
                Strip::Call { talk, hang_up } => {
                    let wide = if room >= 230.0 { 104.0 } else { 44.0 };
                    vec![(Hit::Talk, if talk { wide } else { 0.0 }), (Hit::HangUp, if hang_up { 44.0 } else { 0.0 })]
                }
                Strip::Talking { hang_up } => {
                    vec![(Hit::Mute, 36.0), (Hit::HandBack, 36.0), (Hit::HangUp, if hang_up { 44.0 } else { 0.0 })]
                }
                Strip::None => vec![],
            };
        }
        let mut items: Vec<Item> =
            left.iter().enumerate().map(|(i, hit)| Item { hit: *hit, x: PAD + i as f32 * BUTTON, w: BUTTON }).collect();
        let mut x = w - PAD - right.len() as f32 * BUTTON - call.iter().map(|c| c.1).sum::<f32>();
        for (hit, w) in call.into_iter().chain(right.iter().rev().map(|hit| (*hit, BUTTON))).filter(|i| i.1 > 0.0) {
            items.push(Item { hit, x, w });
            x += w;
        }
        items
    }

    /// The part of the screen that messages are laid out in, in zoomed dips.
    pub fn card_area(&self) -> (f32, f32) {
        let s = self.scale * self.zoom();
        (self.screen.w as f32 / s, self.screen.h as f32 / s)
    }

    /// Window pixel to a point in that area.
    pub fn card_point(&self, x: i32, y: i32) -> (f32, f32) {
        let s = self.scale * self.zoom();
        ((x - self.screen.x) as f32 / s, (y - self.screen.y) as f32 / s)
    }

    /// The power and volume keys are only there while the phone stands upright in its frame.
    pub fn has_keys(&self) -> bool {
        !self.full && self.video.1 >= self.video.0
    }

    /// How much messages shrink to fit a small screen.
    pub fn zoom(&self) -> f32 {
        let (w, h) = (self.screen.w as f32 / self.scale, self.screen.h as f32 / self.scale);
        (w / CARD.0).min(h / CARD.1).min(1.0)
    }

    /// Side key rectangle in body units (pixels from the body's top left).
    pub fn key_span(&self, start: f32, len: f32) -> (i32, i32) {
        ((self.body.h as f32 * start) as i32, (self.body.h as f32 * len) as i32)
    }

    /// The two buttons on message screens, in zoomed dips relative to the screen.
    pub fn card_buttons(&self) -> [(Hit, f32, f32, f32, f32); 2] {
        let (w, h) = self.card_area();
        [(Hit::Primary, 28.0, h - 128.0, w - 56.0, 42.0), (Hit::Secondary, 28.0, h - 78.0, w - 56.0, 36.0)]
    }

    fn on_bar(&self, x: i32, y: i32) -> Hit {
        if !self.bar.contains(x, y) {
            return Hit::Bar;
        }
        let x = ((x - self.bar.x) as f32 + 0.5) / self.scale;
        self.items().iter().find(|i| x >= i.x && x < i.x + i.w).map_or(Hit::Bar, |i| i.hit)
    }

    pub fn hit(&self, x: i32, y: i32) -> Hit {
        let s = self.scale;
        if x < 0 || y < 0 || x >= self.win.0 || y >= self.win.1 {
            return Hit::Nothing;
        }
        if self.full {
            let beside = x < self.bar.x || x >= self.bar.x + self.bar.w;
            let reach = if self.bar_out { 2 * self.bar.y + self.bar.h } else { EDGE };
            if !beside && y < reach {
                return self.on_bar(x, y);
            }
        } else if y < self.body.y {
            return self.on_bar(x, y);
        }
        if self.screen.contains(x, y) {
            if self.card {
                let (dx, dy) = self.card_point(x, y);
                for (hit, bx, by, bw, bh) in self.card_buttons() {
                    if dx >= bx && dy >= by && dx < bx + bw && dy < by + bh {
                        return hit;
                    }
                }
            }
            return Hit::Screen;
        }
        if self.full {
            return Hit::Nothing;
        }
        if self.has_keys() && x >= self.body.w - (6.0 * s) as i32 {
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
                let l = Layout::new(850, video, scale, false);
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
            let l = Layout::new(Layout::fit(work, video, 1.0), video, 1.0, false);
            assert!(l.win.0 <= work.0 && l.win.1 <= work.1, "{l:?}");
            assert!(l.win.0 >= work.0 - 6 || l.win.1 >= work.1 - 6, "wastes space: {l:?}");
        }
    }

    #[test]
    fn hits() {
        let l = Layout::new(850, (712, 1600), 1.0, false);
        assert_eq!(l.hit(10, 10), Hit::Close);
        assert_eq!(l.hit(l.bar.w - 10, 10), Hit::Menu);
        assert_eq!(l.hit(l.bar.w / 2 - 10, 20), Hit::Bar);
        assert_eq!(l.hit(200, 400), Hit::Screen);
        assert_eq!(l.hit(3, 400), Hit::Bezel);
        assert_eq!(l.hit(2, l.win.1 - 2), Hit::Corner { right: false, bottom: true });
        let power = l.body.y + (l.body.h as f32 * 0.29) as i32;
        assert_eq!(l.hit(l.win.0 - 2, power), Hit::Power);
        assert_eq!(l.hit(-1, 5), Hit::Nothing);
    }

    #[test]
    fn card_buttons_are_clickable_at_every_size() {
        for (long, full) in [(MIN_LONG as i32, false), (850, false), (0, true)] {
            let make = |card| match full {
                true => Layout::full((1360, 768), (1080, 2424), 1.0, card),
                false => Layout::new(long, (1080, 2424), 1.0, card),
            };
            let (l, z) = (make(true), make(true).zoom());
            for (hit, x, y, w, h) in l.card_buttons() {
                let (x, y) = (l.screen.x + ((x + w / 2.0) * z) as i32, l.screen.y + ((y + h / 2.0) * z) as i32);
                assert_eq!(l.hit(x, y), hit);
                assert_eq!(make(false).hit(x, y), Hit::Screen);
            }
        }
    }

    #[test]
    fn toolbar_buttons_never_overlap_at_any_size() {
        for long in MIN_LONG as i32..1100 {
            let l = Layout::new(long, (1080, 2424), 1.0, false);
            let (left, right) = l.buttons();
            assert!(l.bar.w as f32 >= (left.len() + right.len()) as f32 * BUTTON + 2.0 * PAD, "{}", l.bar.w);
            assert_eq!(l.hit(PAD as i32 + 2 * BUTTON as i32 + 5, 10), Hit::Full);
        }
        let (left, right) = Layout::new(850, (712, 1600), 1.0, false).buttons();
        assert_eq!((left.last(), right.last()), (Some(&Hit::Send), Some(&Hit::Rotate)));
    }

    #[test]
    fn call_buttons_fit_at_every_size() {
        use Hit::*;
        let strips = [
            (Strip::Ringing, vec![Answer, HangUp]),
            (Strip::Call { talk: true, hang_up: true }, vec![Talk, HangUp]),
            (Strip::Call { talk: false, hang_up: false }, vec![]),
            (Strip::Talking { hang_up: true }, vec![Mute, HandBack, HangUp]),
        ];
        for (strip, expected) in strips {
            for l in (MIN_LONG as i32..1100)
                .map(|long| Layout::new(long, (1080, 2424), 1.0, false))
                .chain([Layout::full((1360, 768), (1080, 2424), 1.0, false)])
            {
                let l = Layout { strip, bar_out: true, ..l };
                let items = l.items();
                for (a, b) in items.iter().zip(&items[1..]) {
                    assert!(a.x + a.w <= b.x + 0.01, "{:?} and {:?} overlap at {}", a.hit, b.hit, l.bar.w);
                }
                for i in &items {
                    assert_eq!(l.hit(l.bar.x + (i.x + i.w / 2.0) as i32, l.bar.y + 10), i.hit);
                }
                let of_call: Vec<Hit> = items.iter().map(|i| i.hit).filter(|h| expected.contains(h)).collect();
                assert_eq!((of_call, items[0].hit, items.last().unwrap().hit), (expected.clone(), Close, Menu));
            }
        }
    }

    #[test]
    fn full_screen_shows_only_the_phone() {
        for (win, video) in [((1920, 1080), (712, 1600)), ((1920, 1080), (1600, 712)), ((1360, 768), (1600, 1200))] {
            let mut l = Layout::full(win, video, 1.25, false);
            let s = l.screen;
            assert!(s.w == win.0 || s.h == win.1, "leaves space on all sides: {l:?}");
            assert!((s.x * 2 + s.w - win.0).abs() <= 1 && (s.y * 2 + s.h - win.1).abs() <= 1, "not centred: {l:?}");
            assert_eq!(l.hit(win.0 / 2, win.1 / 2), Hit::Screen);
            assert_eq!(l.to_video(s.x + s.w - 1, s.y + s.h - 1), (video.0 as i32 - 1, video.1 as i32 - 1));
            // The toolbar stays out of the way until the mouse touches the top edge.
            let button = l.bar.x + (PAD * 1.25) as i32 + 3;
            assert_ne!(l.hit(button, l.bar.y + 10), Hit::Close);
            assert_eq!(l.hit(win.0 / 2, 0), Hit::Bar);
            l.bar_out = true;
            assert_eq!(l.hit(button, l.bar.y + 10), Hit::Close);
            assert_ne!(l.hit(button, l.bar.y * 2 + l.bar.h), Hit::Bar);
        }
    }
}
