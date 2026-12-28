//! Paints the phone body, the toolbar and the message screens.

use crate::files::Panel;
use crate::layout::*;
use windows::core::{w, Result, HSTRING, PCWSTR};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows_numerics::{Matrix3x2, Vector2};

const TEXT_FONT: PCWSTR = w!("Segoe UI");
/// Ships with both Windows 10 and 11.
const ICON_FONT: PCWSTR = w!("Segoe MDL2 Assets");

pub const WHITE: u32 = 0xF5F5F7;
pub const DIM: u32 = 0xA1A1A8;
pub const ACCENT: u32 = 0x3D7BFF;
const GREEN: u32 = 0x2FB457;
const RED: u32 = 0xE5484D;

/// What fills the phone's screen when there is no picture from the phone.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Card {
    pub title: String,
    pub body: String,
    /// Numbered steps under the body text.
    pub steps: Vec<String>,
    pub qr: Option<String>,
    pub primary: Option<String>,
    pub secondary: Option<String>,
    /// The first button has nothing to do yet.
    pub off: bool,
    /// Shows the list of files on the phone instead of a text.
    pub files: bool,
}

pub struct BarState<'a> {
    pub title: &'a str,
    pub toast: Option<&'a str>,
    pub hover: Hit,
    pub connected: bool,
    /// During a phone call: who with, how it goes, and whether the microphone is muted.
    pub call: Option<(&'a str, &'a str, bool)>,
}

pub struct Pen<'a> {
    pub dc: &'a ID2D1DeviceContext,
    pub dw: &'a IDWriteFactory,
}

fn color(rgb: u32, a: f32) -> D2D1_COLOR_F {
    let c = |s: u32| ((rgb >> s) & 0xff) as f32 / 255.0;
    D2D1_COLOR_F { r: c(16), g: c(8), b: c(0), a }
}

pub fn rect(x: f32, y: f32, w: f32, h: f32) -> D2D_RECT_F {
    D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h }
}

pub struct Style {
    pub font: PCWSTR,
    pub size: f32,
    pub weight: DWRITE_FONT_WEIGHT,
    pub align: DWRITE_TEXT_ALIGNMENT,
    pub middle: bool,
    pub wrap: bool,
}

pub const LABEL: Style = Style {
    font: TEXT_FONT,
    size: 13.0,
    weight: DWRITE_FONT_WEIGHT_SEMI_BOLD,
    align: DWRITE_TEXT_ALIGNMENT_CENTER,
    middle: true,
    wrap: false,
};
pub const ICON: Style = Style { font: ICON_FONT, size: 13.0, weight: DWRITE_FONT_WEIGHT_NORMAL, ..LABEL };
pub const BODY: Style = Style {
    size: 14.0,
    weight: DWRITE_FONT_WEIGHT_NORMAL,
    align: DWRITE_TEXT_ALIGNMENT_LEADING,
    middle: false,
    wrap: true,
    ..LABEL
};

impl Pen<'_> {
    fn brush(&self, rgb: u32, a: f32) -> Result<ID2D1SolidColorBrush> {
        unsafe { self.dc.CreateSolidColorBrush(&color(rgb, a), None) }
    }

    pub fn fill(&self, r: D2D_RECT_F, radius: f32, rgb: u32, a: f32) -> Result<()> {
        let b = self.brush(rgb, a)?;
        unsafe { self.dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: radius, radiusY: radius }, &b) };
        Ok(())
    }

    /// Paints a picture with round corners, given as Windows' usual kind of pixels.
    pub fn picture(&self, pixels: &[u8], w: u32, h: u32, r: D2D_RECT_F, radius: f32) -> Result<()> {
        use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
        assert!(pixels.len() >= (w * h * 4) as usize);
        let format = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0,
            dpiY: 96.0,
            ..Default::default()
        };
        unsafe {
            let bitmap = self.dc.CreateBitmap(D2D_SIZE_U { width: w, height: h }, Some(pixels.as_ptr() as _), w * 4, &format)?;
            let brush = self.dc.CreateBitmapBrush(&bitmap, None, None)?;
            brush.SetInterpolationMode1(D2D1_INTERPOLATION_MODE_LINEAR);
            let (sx, sy) = ((r.right - r.left) / w as f32, (r.bottom - r.top) / h as f32);
            brush.SetTransform(&Matrix3x2 { M11: sx, M12: 0.0, M21: 0.0, M22: sy, M31: r.left, M32: r.top });
            self.dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: radius, radiusY: radius }, &brush);
        }
        Ok(())
    }

    /// Until `unclip`, nothing outside `r` is painted.
    pub fn clip(&self, r: D2D_RECT_F) {
        unsafe { self.dc.PushAxisAlignedClip(&r, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) };
    }

    pub fn unclip(&self) {
        unsafe { self.dc.PopAxisAlignedClip() };
    }

    fn layout(&self, text: &str, w: f32, h: f32, s: &Style) -> Result<IDWriteTextLayout> {
        unsafe {
            let f = self.dw.CreateTextFormat(
                s.font,
                None,
                s.weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                s.size,
                w!(""),
            )?;
            f.SetTextAlignment(s.align)?;
            if s.middle {
                f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            }
            if !s.wrap {
                f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                let dots = self.dw.CreateEllipsisTrimmingSign(&f)?;
                let how = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() };
                f.SetTrimming(&how, &dots)?;
            }
            self.dw.CreateTextLayout(&HSTRING::from(text), &f, w, h)
        }
    }

    /// Draws text and returns the height it used.
    pub fn text(&self, text: &str, r: D2D_RECT_F, s: &Style, rgb: u32) -> Result<f32> {
        unsafe {
            let l = self.layout(text, r.right - r.left, r.bottom - r.top, s)?;
            let b = self.brush(rgb, 1.0)?;
            self.dc.DrawTextLayout(Vector2 { X: r.left, Y: r.top }, &l, &b, D2D1_DRAW_TEXT_OPTIONS_CLIP);
            let mut m = DWRITE_TEXT_METRICS::default();
            l.GetMetrics(&mut m)?;
            Ok(m.height)
        }
    }
}

pub fn paint_body(
    dc: &ID2D1DeviceContext,
    dw: &IDWriteFactory,
    l: &Layout,
    hover: Hit,
    pressed: Hit,
    card: Option<&Card>,
    files: Option<(&Panel, &str)>,
) -> Result<()> {
    let p = Pen { dc, dw };
    let s = l.scale;
    if l.full {
        return card.map_or(Ok(()), |c| paint_card(&p, l, c, files, hover, pressed));
    }
    let dip = |v: i32| v as f32 / s;
    let (w, h) = (dip(l.body.w), dip(l.body.h));
    let bezel = dip(l.screen.x - l.body.x);
    let inner = l.radius / s;
    let outer = inner + bezel;

    if l.has_keys() {
        for (key, start, len) in KEYS {
            let (top, height) = l.key_span(start, len);
            let out = if pressed == key { 1.5 } else { 3.0 };
            let shade = if hover == key { 0x8A8A92 } else { 0x55555C };
            p.fill(rect(w - 6.0, dip(top), 6.0 + out, dip(height)), 2.0, shade, 1.0)?;
        }
    }
    // Metal frame, then the black glass.
    p.fill(rect(0.0, 0.0, w, h), outer, 0x5E5E66, 1.0)?;
    p.fill(rect(1.0, 1.0, w - 2.0, h - 2.0), outer - 1.0, 0x2A2A2F, 1.0)?;
    p.fill(rect(2.5, 2.5, w - 5.0, h - 5.0), outer - 2.5, 0x000000, 1.0)?;

    if let Some(card) = card {
        paint_card(&p, l, card, files, hover, pressed)?;
    }
    Ok(())
}

fn paint_card(p: &Pen, l: &Layout, c: &Card, files: Option<(&Panel, &str)>, hover: Hit, pressed: Hit) -> Result<()> {
    let (z, s) = (l.zoom(), l.scale * l.zoom());
    let mut before = Matrix3x2::default();
    unsafe {
        p.dc.GetTransform(&mut before);
        // From here on the origin is the screen's corner, and everything shrinks along with a small screen.
        p.dc.SetTransform(&Matrix3x2 {
            M11: before.M11 * z,
            M22: before.M22 * z,
            M31: before.M31 + (l.screen.x - l.body.x) as f32,
            M32: before.M32 + (l.screen.y - l.body.y) as f32,
            ..before
        });
    }
    let (w, h) = l.card_area();
    p.fill(rect(0.0, 0.0, w, h), l.radius / s, 0x111114, 1.0)?;
    let files = files.filter(|_| c.files);
    if let Some((panel, about)) = files {
        panel.paint(p, about)?;
    }

    let (x, tw) = (28.0, w - 56.0);
    let long = c.qr.is_some() || !c.steps.is_empty() || c.body.lines().count() > 8;
    let mut y = if long { h * 0.11 } else { h * 0.36 };
    let title = Style { size: 23.0, weight: DWRITE_FONT_WEIGHT_SEMI_BOLD, ..BODY };
    if files.is_none() {
        y += p.text(&c.title, rect(x, y, tw, 200.0), &title, WHITE)? + 10.0;
    }
    if !c.body.is_empty() {
        y += p.text(&c.body, rect(x, y, tw, 400.0), &BODY, DIM)? + 20.0;
    }
    if let Some(text) = &c.qr {
        y += paint_qr(p, text, w / 2.0, y, tw.min(h * 0.36))? + 20.0;
    }
    for (i, step) in c.steps.iter().enumerate() {
        p.fill(rect(x, y, 24.0, 24.0), 12.0, 0x2A2A30, 1.0)?;
        p.text(&(i + 1).to_string(), rect(x, y, 24.0, 24.0), &LABEL, WHITE)?;
        y += p.text(step, rect(x + 36.0, y + 2.0, tw - 36.0, 200.0), &BODY, WHITE)?.max(22.0) + 16.0;
    }

    for (hit, bx, by, bw, bh) in l.card_buttons() {
        let label = if hit == Hit::Primary { &c.primary } else { &c.secondary };
        let Some(label) = label else { continue };
        let r = rect(bx, by, bw, bh);
        if hit == Hit::Primary && c.off {
            p.fill(r, bh / 2.0, 0x26262C, 1.0)?;
            p.text(label, r, &LABEL, 0x6E6E76)?;
        } else if hit == Hit::Primary {
            let shade = if pressed == hit { 0x2A5FD0 } else if hover == hit { 0x5A90FF } else { ACCENT };
            p.fill(r, bh / 2.0, shade, 1.0)?;
            p.text(label, r, &LABEL, 0xFFFFFF)?;
        } else {
            p.text(label, r, &LABEL, if hover == hit { WHITE } else { DIM })?;
        }
    }
    unsafe { p.dc.SetTransform(&before) };
    Ok(())
}

fn paint_qr(p: &Pen, text: &str, center: f32, top: f32, size: f32) -> Result<f32> {
    use qrcodegen::{QrCode, QrCodeEcc};
    let Ok(qr) = QrCode::encode_text(text, QrCodeEcc::Medium) else { return Ok(0.0) };
    let n = qr.size() + 8; // the standard margin of four modules on each side
    let cell = size / n as f32;
    let left = center - size / 2.0;
    p.fill(rect(left, top, size, size), 14.0, 0xFFFFFF, 1.0)?;
    let ink = p.brush(0x000000, 1.0)?;
    unsafe { p.dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED) };
    for y in 0..qr.size() {
        for x in (0..qr.size()).filter(|x| qr.get_module(*x, y)) {
            let r = rect(left + (x + 4) as f32 * cell, top + (y + 4) as f32 * cell, cell, cell);
            unsafe { p.dc.FillRectangle(&r, &ink) };
        }
    }
    unsafe { p.dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) };
    Ok(size)
}

fn icon(hit: Hit, full: bool) -> (&'static str, &'static str) {
    match hit {
        Hit::Close => ("\u{E8BB}", "Close"),
        Hit::Minimize => ("\u{E921}", "Minimise"),
        Hit::Full if full => ("\u{E73F}", "Leave full screen"),
        Hit::Full => ("\u{E740}", "Full screen"),
        Hit::Send => ("\u{E724}", "Send files"),
        Hit::Rotate => ("\u{E7AD}", "Rotate"),
        Hit::Back => ("\u{E72B}", "Back"),
        Hit::Home => ("\u{E80F}", "Home"),
        Hit::Recents => ("\u{E7C4}", "Recents"),
        Hit::Menu => ("\u{E712}", "More"),
        Hit::Answer => ("\u{E717}", "Answer on this PC"),
        Hit::HangUp => ("\u{E778}", "End call"),
        Hit::Talk => ("\u{E95B}", "Talk on this PC"),
        Hit::Mute => ("\u{E720}", "Mute"),
        Hit::HandBack => ("\u{E8EA}", "Talk on the phone"),
        _ => ("", ""),
    }
}

pub fn paint_bar(dc: &ID2D1DeviceContext, dw: &IDWriteFactory, l: &Layout, st: &BarState) -> Result<()> {
    let p = Pen { dc, dw };
    let w = l.bar.w as f32 / l.scale;
    p.fill(rect(0.0, 0.0, w, BAR), 13.0, 0x1B1B1F, 0.96)?;
    if let (Some(t), Hit::Nothing, None) = (st.toast, st.hover, st.call) {
        p.text(t, rect(14.0, 0.0, w - 28.0, BAR), &LABEL, WHITE)?;
        return Ok(());
    }
    let of_call = |hit| matches!(hit, Hit::Answer | Hit::HangUp | Hit::Talk | Hit::Mute | Hit::HandBack);
    let muted = st.call.is_some_and(|c| c.2);
    let call_button = |hit: Hit, x: f32, w: f32| -> Result<()> {
        let on = st.hover == hit;
        let (shade, bright) = match hit {
            Hit::Answer | Hit::Talk => (GREEN, 0x3CCB68),
            Hit::HangUp => (RED, 0xF2666A),
            Hit::Mute if muted => (0xF5F5F7, 0xFFFFFF),
            _ => (0x3A3A41, 0x4E4E57),
        };
        let r = rect(x + 3.0, 6.0, w - 6.0, BAR - 12.0);
        p.fill(r, (BAR - 12.0) / 2.0, if on { bright } else { shade }, 1.0)?;
        let ink = if hit == Hit::Mute && muted { 0xC4262B } else { 0xFFFFFF };
        let glyph = if hit == Hit::Mute && muted { "\u{F781}" } else { icon(hit, l.full).0 };
        if w > 60.0 {
            p.text(glyph, rect(x + 11.0, 0.0, 18.0, BAR), &ICON, ink)?;
            p.text("Talk here", rect(x + 30.0, 0.0, w - 40.0, BAR), &Style { size: 12.0, ..LABEL }, ink)?;
        } else {
            p.text(glyph, r, &Style { size: 14.0, ..ICON }, ink)?;
        }
        Ok(())
    };
    let button = |hit: Hit, x: f32| -> Result<()> {
        let phone_only = matches!(hit, Hit::Send | Hit::Back | Hit::Home | Hit::Recents | Hit::Rotate);
        let on = st.hover == hit && (st.connected || !phone_only);
        if on {
            let shade = if hit == Hit::Close { 0xD83B3B } else { 0x3A3A41 };
            p.fill(rect(x + 1.0, 5.0, BUTTON - 2.0, BAR - 10.0), 8.0, shade, 1.0)?;
        }
        let ink = if phone_only && !st.connected { 0x55555C } else if on { 0xFFFFFF } else { 0xC9C9CF };
        p.text(icon(hit, l.full).0, rect(x, 0.0, BUTTON, BAR), &ICON, ink)?;
        Ok(())
    };
    // The free space is the widest gap between two buttons.
    let (mut from, mut to, mut end) = (PAD, PAD, PAD);
    for i in l.items() {
        if i.x - end > to - from {
            (from, to) = (end + 1.0, i.x - 1.0);
        }
        end = i.x + i.w;
        if of_call(i.hit) { call_button(i.hit, i.x, i.w)? } else { button(i.hit, i.x)? }
    }
    let tip = if muted && st.hover == Hit::Mute { "Unmute" } else { icon(st.hover, l.full).1 };
    if let (Some((who, how, _)), true) = (st.call, to - from > 40.0) {
        let line = Style { size: 12.5, weight: DWRITE_FONT_WEIGHT_SEMI_BOLD, middle: true, wrap: false, ..BODY };
        let (x, w) = (from + 5.0, to - from - 7.0);
        p.text(who, rect(x, 4.0, w, 17.0), &line, WHITE)?;
        let how = if tip.is_empty() { st.toast.unwrap_or(how) } else { tip };
        p.text(how, rect(x, 20.0, w, 15.0), &Style { size: 11.0, weight: DWRITE_FONT_WEIGHT_NORMAL, ..line }, DIM)?;
    } else if to - from > 40.0 {
        let (text, ink) = if tip.is_empty() { (st.title, WHITE) } else { (tip, DIM) };
        let style = Style { size: if to - from < 90.0 { 12.0 } else { 13.0 }, ..LABEL };
        p.text(text, rect(from, 0.0, to - from, BAR), &style, ink)?;
    }
    Ok(())
}
