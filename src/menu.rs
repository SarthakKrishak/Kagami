//! The menu behind the three dots: where everything in it goes, and how it looks.
//! Sizes are in 96-dpi units.

use crate::ui::{rect, Pen, Style, ACCENT, BODY, DIM, ICON, LABEL, WHITE};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::ID2D1DeviceContext;
use windows::Win32::Graphics::DirectWrite::*;

pub const WIDTH: f32 = 292.0;
/// Room for the shadow around the menu.
pub const MARGIN: f32 = 14.0;
const PAD: f32 = 8.0;
const TILE: (f32, f32) = (64.5, 62.0);
const TILE_GAP: f32 = 6.0;
const ROW: f32 = 33.0;
const CHOICE: f32 = 40.0;
const LINE: f32 = 11.0;
/// Where labels start, and how much of a choice row its label takes.
const TEXT_X: f32 = 40.0;
const CHOICE_X: f32 = 102.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub id: usize,
    pub icon: &'static str,
    pub label: String,
    /// Smaller text on the right: a shortcut, or a detail.
    pub hint: String,
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    /// Big buttons side by side, four at most.
    Tiles(Vec<Entry>),
    Entry(Entry),
    Switch(Entry, bool),
    /// One of several (id, name); the entry only labels them.
    Choice(Entry, Vec<(usize, &'static str)>, usize),
    Line,
}

/// Something that can be clicked.
#[derive(Clone, Debug, PartialEq)]
pub struct Spot {
    pub id: usize,
    pub enabled: bool,
    /// The menu stays open, so that the change can be seen and more can follow.
    pub stays: bool,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

pub struct Menu {
    pub rows: Vec<Row>,
    pub spots: Vec<Spot>,
    pub height: f32,
    pub hover: Option<usize>,
}

impl Menu {
    pub fn new(rows: Vec<Row>) -> Menu {
        let (mut spots, mut y) = (Vec::new(), PAD);
        for row in &rows {
            let mut add = |e: &Entry, stays, x, w, h| {
                spots.push(Spot { id: e.id, enabled: e.enabled, stays, x, y, w, h });
            };
            match row {
                Row::Tiles(tiles) => {
                    for (i, e) in tiles.iter().enumerate() {
                        add(e, false, PAD + i as f32 * (TILE.0 + TILE_GAP), TILE.0, TILE.1);
                    }
                }
                Row::Entry(e) => add(e, false, PAD, WIDTH - 2.0 * PAD, ROW),
                Row::Switch(e, _) => add(e, true, PAD, WIDTH - 2.0 * PAD, ROW),
                Row::Choice(e, names, _) => {
                    let w = (WIDTH - PAD - CHOICE_X - 6.0) / names.len() as f32;
                    for (i, (id, _)) in names.iter().enumerate() {
                        add(&Entry { id: *id, ..e.clone() }, true, CHOICE_X + i as f32 * w, w, CHOICE);
                    }
                }
                Row::Line => {}
            }
            y += height(row);
        }
        Menu { rows, spots, height: y + PAD, hover: None }
    }

    /// The spot under a point, whether or not it can be used right now.
    pub fn at(&self, x: f32, y: f32) -> Option<usize> {
        self.spots.iter().position(|s| x >= s.x && y >= s.y && x < s.x + s.w && y < s.y + s.h)
    }

    /// Moves the highlight with the arrow keys, skipping what can't be used.
    pub fn step(&mut self, forward: bool) {
        let n = self.spots.len();
        let from = self.hover.unwrap_or(if forward { n - 1 } else { 0 });
        self.hover = (1..=n)
            .map(|i| if forward { (from + i) % n } else { (from + n - i) % n })
            .find(|i| self.spots[*i].enabled);
    }
}

fn height(row: &Row) -> f32 {
    match row {
        Row::Tiles(_) => TILE.1,
        Row::Choice(..) => CHOICE,
        Row::Line => LINE,
        _ => ROW,
    }
}

const TILE_LABEL: Style = Style { size: 11.0, ..LABEL };
const TILE_ICON: Style = Style { size: 18.0, ..ICON };
const ROW_ICON: Style = Style { size: 15.0, ..ICON };
const ROW_LABEL: Style = Style { size: 13.5, middle: true, wrap: false, ..BODY };
const HINT: Style = Style { size: 12.0, align: DWRITE_TEXT_ALIGNMENT_TRAILING, ..ROW_LABEL };
const NAME: Style = Style { size: 12.5, ..LABEL };

const OFF: u32 = 0x66666E;

/// Paints the menu with its shadow; the origin is the window's top left corner.
pub fn paint(dc: &ID2D1DeviceContext, dw: &IDWriteFactory, m: &Menu) -> Result<()> {
    let p = Pen { dc, dw };
    let at = |x: f32, y: f32, w: f32, h: f32| rect(MARGIN + x, MARGIN + y, w, h);
    for i in 0..7 {
        let out = 1.0 + i as f32 * 1.8;
        p.fill(at(-out, 3.0 - out, WIDTH + 2.0 * out, m.height + 2.0 * out - 3.0), 14.0 + out, 0x000000, 0.055)?;
    }
    p.fill(at(0.0, 0.0, WIDTH, m.height), 14.0, 0x45454D, 1.0)?;
    p.fill(at(1.0, 1.0, WIDTH - 2.0, m.height - 2.0), 13.0, 0x1F1F24, 1.0)?;

    let hovered = m.hover.and_then(|i| m.spots.get(i)).filter(|s| s.enabled);
    let mut y = PAD;
    let mut spots = m.spots.iter();
    for row in &m.rows {
        let h = height(row);
        let row_of = |e: &Entry, right: f32| -> Result<()> {
            if hovered.is_some_and(|s| s.y == y) {
                p.fill(at(PAD, y, WIDTH - 2.0 * PAD, h), 8.0, 0x34343B, 1.0)?;
            }
            p.text(e.icon, at(PAD, y, TEXT_X - PAD, h), &ROW_ICON, if e.enabled { 0xC9C9CF } else { OFF })?;
            let hint = if e.hint.is_empty() { 0.0 } else { 76.0 };
            p.text(&e.label, at(TEXT_X, y, WIDTH - TEXT_X - right - hint, h), &ROW_LABEL, if e.enabled { WHITE } else { OFF })?;
            if !e.hint.is_empty() {
                p.text(&e.hint, at(WIDTH - right - 90.0, y, 90.0, h), &HINT, if e.enabled { DIM } else { OFF })?;
            }
            Ok(())
        };
        match row {
            Row::Tiles(tiles) => {
                for (e, s) in tiles.iter().zip(&mut spots) {
                    let on = hovered == Some(s);
                    p.fill(at(s.x, s.y, s.w, s.h), 10.0, if on { 0x3D3D46 } else { 0x2B2B32 }, 1.0)?;
                    p.text(e.icon, at(s.x, s.y + 8.0, s.w, 28.0), &TILE_ICON, if e.enabled { WHITE } else { OFF })?;
                    p.text(&e.label, at(s.x, s.y + 38.0, s.w, 16.0), &TILE_LABEL, if e.enabled { 0xD6D6DB } else { OFF })?;
                }
            }
            Row::Entry(e) => {
                spots.next();
                row_of(e, 18.0)?;
            }
            Row::Switch(e, on) => {
                spots.next();
                row_of(e, 62.0)?;
                let (x, top) = (WIDTH - 18.0 - 34.0, y + (h - 19.0) / 2.0);
                p.fill(at(x, top, 34.0, 19.0), 9.5, if *on { ACCENT } else { 0x55555E }, 1.0)?;
                p.fill(at(x + if *on { 17.0 } else { 2.0 }, top + 2.0, 15.0, 15.0), 7.5, 0xFFFFFF, 1.0)?;
            }
            Row::Choice(e, names, chosen) => {
                p.text(e.icon, at(PAD, y, TEXT_X - PAD, h), &ROW_ICON, 0xC9C9CF)?;
                p.text(&e.label, at(TEXT_X, y, CHOICE_X - TEXT_X, h), &ROW_LABEL, WHITE)?;
                p.fill(at(CHOICE_X, y + 5.0, WIDTH - PAD - 6.0 - CHOICE_X, h - 10.0), 8.0, 0x2B2B32, 1.0)?;
                for ((id, name), s) in names.iter().zip(&mut spots) {
                    let (picked, on) = (id == chosen, hovered == Some(s));
                    if picked || on {
                        let shade = if picked { ACCENT } else { 0x3D3D46 };
                        p.fill(at(s.x + 2.0, s.y + 7.0, s.w - 4.0, s.h - 14.0), 6.5, shade, 1.0)?;
                    }
                    p.text(name, at(s.x, s.y, s.w, s.h), &NAME, if picked { 0xFFFFFF } else { 0xD6D6DB })?;
                }
            }
            Row::Line => p.fill(at(PAD + 6.0, y + LINE / 2.0, WIDTH - 2.0 * PAD - 12.0, 1.0), 0.0, 0x3A3A42, 1.0)?,
        }
        y += h;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: usize, enabled: bool) -> Entry {
        Entry { id, icon: "", label: String::new(), hint: String::new(), enabled }
    }

    #[test]
    fn every_spot_is_found_where_it_is_drawn() {
        let m = Menu::new(vec![
            Row::Tiles((1..=4).map(|i| entry(i, true)).collect()),
            Row::Line,
            Row::Entry(entry(5, true)),
            Row::Choice(entry(0, true), vec![(6, "a"), (7, "b"), (8, "c")], 7),
            Row::Switch(entry(9, true), true),
        ]);
        assert_eq!(m.spots.iter().map(|s| s.id).collect::<Vec<_>>(), (1..=9).collect::<Vec<_>>());
        for (i, s) in m.spots.iter().enumerate() {
            assert_eq!(m.at(s.x + s.w / 2.0, s.y + s.h / 2.0), Some(i));
            assert!(s.x >= PAD && s.x + s.w <= WIDTH - PAD + 0.1 && s.y + s.h <= m.height - PAD + 0.1, "{s:?} sticks out");
        }
        assert_eq!(m.at(WIDTH / 2.0, 2.0), None);
    }

    #[test]
    fn arrow_keys_skip_what_cannot_be_used() {
        let mut m = Menu::new(vec![Row::Entry(entry(1, false)), Row::Entry(entry(2, true)), Row::Entry(entry(3, true))]);
        m.step(true);
        assert_eq!(m.hover, Some(1));
        m.step(true);
        m.step(true);
        assert_eq!(m.hover, Some(1));
        m.step(false);
        assert_eq!(m.hover, Some(2));
        let mut none = Menu::new(vec![Row::Entry(entry(1, false))]);
        none.step(true);
        assert_eq!(none.hover, None);
    }
}
