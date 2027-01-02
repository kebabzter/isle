//! The clock on its way from the line to the middle of the screen.

use serde::Deserialize;

use crate::{
    line::Line,
    render::{Canvas, Fonts, Rect, Rgb, Theme, scene::lit},
};

/// What the clock looks like in the middle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Face {
    /// A dot matrix, where the dots that are off show faintly.
    #[default]
    Dots,
    /// The font of everything else.
    Font,
    /// Smooth digits without any decoration.
    Clean,
    /// Solid squares, as large letters in a terminal.
    Blocks,
}

/// Height of the digits in the line, if the monitor is not scaled.
const LOW: f32 = 8.84;
/// Radius of a dot, as a share of the distance to the next one.
const RADIUS: f32 = 0.4;
/// The clock is text until this far on the way.
const TEXT: f32 = 0.05;
/// Width of the colon in the font, as a share of a digit. In the line it has all
/// of it, which looks lost in large.
const COLON: f32 = 0.6;

/// How far round digits of the clean face go past the others, at the top and at
/// the bottom.
const OVER: f32 = 0.012;

/// Rows of the digits in squares, the leftmost one in the highest bit.
const BLOCKS: [[u8; 5]; 10] = [
    [0b111, 0b101, 0b101, 0b101, 0b111],
    [0b110, 0b010, 0b010, 0b010, 0b111],
    [0b111, 0b001, 0b111, 0b100, 0b111],
    [0b111, 0b001, 0b111, 0b001, 0b111],
    [0b101, 0b101, 0b111, 0b001, 0b001],
    [0b111, 0b100, 0b111, 0b001, 0b111],
    [0b111, 0b100, 0b111, 0b101, 0b111],
    [0b111, 0b001, 0b001, 0b001, 0b001],
    [0b111, 0b101, 0b111, 0b101, 0b111],
    [0b111, 0b101, 0b111, 0b001, 0b111],
];

pub struct Clock<'a> {
    pub face: Face,
    pub time: &'a str,
    /// The line that it comes from.
    pub line: &'a Line,
    /// Whether that line was on screen. If not, the clock appears on the way.
    pub lined: bool,
    /// How far it got, from 0 to 1.
    pub way: f32,
    pub screen: (i32, i32),
}

/// How far `x` is from `from` to `to`, from 0 to 1.
fn part(x: f32, from: f32, to: f32) -> f32 {
    ((x - from) / (to - from)).clamp(0.0, 1.0)
}

impl Face {
    /// Width of a digit and of the colon, their height, and the space between two
    /// characters, in units of this face.
    fn measures(self) -> (f32, f32, f32, f32) {
        match self {
            Face::Dots => (4.0 + 2.0 * RADIUS, 2.0 * RADIUS, 6.0 + 2.0 * RADIUS, 0.5),
            Face::Blocks => (3.0, 1.0, 5.0, 1.0),
            // A unit is the size of the font here.
            // The font knows how wide each one is.
            Face::Font => (0.6, 0.6 * COLON, 0.72, 0.0),
            Face::Clean => (0.6, 0.24, 0.727 + 2.0 * OVER, 0.0),
        }
    }
}

impl Clock<'_> {
    /// Size of a unit at the end.
    fn large(&self, high: f32) -> f32 {
        let (w, h) = (self.screen.0 as f32, self.screen.1 as f32);
        let dot = (h / 80.0).min(w / 60.0).round().max(4.0);
        match self.face {
            Face::Dots => dot,
            // The others are as high as the dots.
            _ => (6.8 * dot / high).round(),
        }
    }

    /// Draw it, and say where.
    pub fn draw(&self, canvas: &mut Canvas, fonts: &mut Fonts, t: &Theme) -> Rect {
        let (w, h) = self.screen;
        let go = |a: f32, b: f32| a + (b - a) * self.way;
        let scale = fonts.cell().scale;
        let (mut digit, mut colon, high, gap) = self.face.measures();
        if self.face == Face::Font {
            digit = fonts.digit(1000.0) as f32 / 1000.0;
            colon = digit * COLON;
        }
        // Such a font knows how wide each one is.
        let free = self.face == Face::Font && fonts.free();
        let places = if free { fonts.places(self.time, 1000.0) } else { Vec::new() };
        let large = self.large(high);
        let width = |(i, c)| match (self.face, c) {
            (Face::Font, _) if free => (places[i + 1] - places[i]) / 1000.0,
            (Face::Clean, c) => fonts.clean_width(c),
            (_, ':') => colon,
            _ => digit,
        };
        let widths: Vec<f32> = self.time.chars().enumerate().map(width).collect();
        let wide = (widths.iter().sum::<f32>() + gap * (widths.len() as f32 - 1.0)) * large;
        let strength = if self.lined { 1.0 } else { part(self.way, 0.0, 0.6) };
        let color = self.line.time_color(t).mix(t.bright, self.way);
        let middle = go(self.line.middle(), h as f32 / 2.0);

        // Where each character starts at the end.
        let mut end = (w as f32 - wide) / 2.0;
        if self.face != Face::Dots {
            // Straight edges are sharp on whole pixels.
            end = end.round();
        }
        let ends: Vec<f32> = widths
            .iter()
            .map(|width| {
                let at = end;
                end += (width + gap) * large;
                at
            })
            .collect();
        let starts = |i| self.line.time_at(w / 2, i) as f32;
        if self.face == Face::Font || (self.way < TEXT && self.lined) {
            let size = match self.face {
                Face::Font => go(fonts.small(), large).round(),
                _ => fonts.small(),
            };
            // The colon stands in the middle of a whole cell.
            let spare = |i| match self.time.as_bytes().get(i) {
                Some(b':') if self.face == Face::Font && !free => (digit - colon) / 2.0 * large,
                _ => 0.0,
            };
            let at = |i: usize| go(starts(i), ends[i] - spare(i)).round() as i32;
            fonts.time_through(canvas, self.time, size, at, middle, (color, strength));
        } else {
            let tiny = LOW * scale / high;
            let unit = go(tiny, large);
            let top = middle - high * unit / 2.0;
            for (i, c) in self.time.chars().enumerate() {
                // The colon is narrow, but it has a whole cell in the line. So
                // have digits that are not all as wide.
                let inset = match self.face {
                    _ if fonts.free() => {
                        (starts(i + 1) - starts(i) - widths[i] * tiny) / 2.0 - 0.5 * scale
                    }
                    Face::Clean => (starts(1) - starts(0) - widths[i] * tiny) / 2.0 - 0.5 * scale,
                    _ if c == ':' => (digit - colon) / 2.0 * tiny,
                    _ => 0.0,
                };
                let left = go(starts(i) + 0.5 * scale + inset, ends[i]);
                let pen = Pen { at: (left, top), unit, color, strength, way: self.way };
                match self.face {
                    Face::Dots => pen.dots(canvas, c),
                    Face::Blocks => pen.blocks(canvas, c),
                    Face::Clean => {
                        let at = (left, top + (high - OVER) * unit);
                        fonts.draw_clean(canvas, c, unit, at, (color, strength));
                    }
                    // It is drawn above, all the way.
                    Face::Font => {}
                }
            }
        }
        // With some room for the characters on the way.
        let room = (3.0 * scale).ceil() as i32;
        let (a, b) = (starts(0), starts(self.time.len()));
        let left = go(a, (w as f32 - wide) / 2.0) as i32 - room;
        let right = go(b, (w as f32 + wide) / 2.0) as i32 + room + 1;
        let half = go(8.0 * scale, large * high / 2.0) as i32 + room;
        Rect::new(left, middle as i32 - half, right - left, 2 * half)
    }
}

/// Draws one character.
struct Pen {
    /// Its corner at the top left.
    at: (f32, f32),
    unit: f32,
    color: Rgb,
    strength: f32,
    way: f32,
}

impl Pen {
    /// How much of a part that is off can be seen. It shows up late.
    fn off(&self, share: f32) -> f32 {
        share * part(self.way, 0.5, 1.0) * self.strength
    }

    fn dots(&self, canvas: &mut Canvas, c: char) {
        for row in 0..7 {
            for col in 0..if c == ':' { 1 } else { 5 } {
                let Some(on) = lit(c, col, row) else { continue };
                let share = if on { self.strength } else { self.off(0.09) };
                let place = |from: f32, n: i32| from + (n as f32 + RADIUS) * self.unit;
                let at = (place(self.at.0, col), place(self.at.1, row));
                dot(canvas, at, RADIUS * self.unit, self.color, share);
            }
        }
    }

    fn blocks(&self, canvas: &mut Canvas, c: char) {
        let squares: Vec<(f32, f32)> = match c.to_digit(10) {
            Some(d) => (0..15)
                .filter(|i| BLOCKS[d as usize][i / 3] >> (2 - i % 3) & 1 == 1)
                .map(|i| ((i % 3) as f32, (i / 3) as f32))
                .collect(),
            None => vec![(0.0, 1.0), (0.0, 3.0)],
        };
        let wide = if c == ':' { 1.0 } else { 3.0 };
        // How much of a pixel lies between two edges.
        let within = |p: f32, from: f32| {
            ((p + 1.0).min((from + 1.0) * self.unit) - p.max(from * self.unit)).max(0.0)
        };
        // All squares together, so that there is no seam between two of them.
        self.shape(canvas, (wide, 5.0), self.strength, |x, y| {
            squares.iter().map(|(a, b)| within(x, *a) * within(y, *b)).sum()
        });
    }

    /// Fill what covers each pixel by some share, counted from the corner.
    fn shape(
        &self,
        canvas: &mut Canvas,
        (wide, high): (f32, f32),
        share: f32,
        cover: impl Fn(f32, f32) -> f32,
    ) {
        if share <= 0.0 {
            return;
        }
        let (left, top) = (self.at.0.floor(), self.at.1.floor());
        let w = (wide * self.unit).ceil() as i32 + 1;
        let h = (high * self.unit).ceil() as i32 + 1;
        let at = |i: i32| ((i % w) as f32 + left - self.at.0, (i / w) as f32 + top - self.at.1);
        let ink = |(x, y)| (cover(x, y).min(1.0) * share * 255.0).round() as u8;
        let mask: Vec<u8> = (0..w * h).map(|i| ink(at(i))).collect();
        canvas.mask(left as i32, top as i32, w, h, &mask, self.color);
    }
}

/// A round dot at any place between the pixels.
fn dot(canvas: &mut Canvas, (x, y): (f32, f32), radius: f32, c: Rgb, share: f32) {
    if share <= 0.0 {
        return;
    }
    let reach = radius + 1.0;
    let (left, top) = ((x - reach).floor() as i32, (y - reach).floor() as i32);
    let size = (2.0 * reach).ceil() as i32 + 1;
    // A dot smaller than a pixel is not as bright, but it is as large as its
    // share of the pixel.
    let cover = |i: i32| {
        let (dx, dy) = ((left + i % size) as f32 + 0.5 - x, (top + i / size) as f32 + 0.5 - y);
        let inside = (radius + 0.5 - dx.hypot(dy)).clamp(0.0, 1.0);
        (inside * share * 255.0).round() as u8
    };
    let mask: Vec<u8> = (0..size * size).map(cover).collect();
    canvas.mask(left, top, size, size, &mask, c);
}

#[cfg(test)]
mod tests {
    use super::*;

    const FACES: [Face; 4] = [Face::Dots, Face::Font, Face::Clean, Face::Blocks];

    /// Where there is anything on a canvas.
    fn ink(data: &[u8], w: i32) -> Rect {
        let on = data.chunks_exact(4).enumerate().filter(|(_, p)| p[3] > 0);
        let (mut l, mut t, mut r, mut b) = (i32::MAX, i32::MAX, 0, 0);
        for (i, _) in on {
            let (x, y) = (i as i32 % w, i as i32 / w);
            (l, t, r, b) = (l.min(x), t.min(y), r.max(x + 1), b.max(y + 1));
        }
        Rect::new(l, t, r - l, b - t)
    }

    #[test]
    fn the_clock_ends_in_the_middle_and_stays_in_its_box() {
        let mut fonts = Fonts::new("no such font", "no such font", 15.0);
        let (model, _) = crate::preview::sample("ws").unwrap();
        for (time, scale, (w, h)) in [
            ("18:42", 1.0, (1920, 1200)),
            ("9:41", 1.5, (2560, 1440)),
            ("18:42", 2.0, (1080, 1920)),
        ] {
            fonts.scale_to(scale);
            let line = Line::new(&model.hypr, "eDP-1").at(time.into(), &fonts);
            let ways = [0.0, 0.04, 0.06, 0.3, 0.7, 1.0];
            for (face, way) in FACES.into_iter().flat_map(|f| ways.map(|way| (f, way))) {
                let mut data = vec![0; (w * h * 4) as usize];
                let clock = Clock { face, time, line: &line, lined: true, way, screen: (w, h) };
                let said =
                    clock.draw(&mut Canvas::new(&mut data, w, h), &mut fonts, &Theme::default());
                let ink = ink(&data, w);
                assert_eq!(
                    ink.intersect(&said),
                    ink,
                    "{face:?} at {way} on {w}x{h}: {ink:?} {said:?}"
                );
                // The others end where their digits do, and a 1 is narrow.
                if way == 1.0 && face == Face::Dots {
                    assert!((2 * ink.x + ink.w - w).abs() <= 3, "{ink:?} on {w}x{h}");
                    assert!((2 * ink.y + ink.h - h).abs() <= 3, "{ink:?} on {w}x{h}");
                }
            }
        }
    }

    #[test]
    fn every_face_is_in_the_middle_and_as_high_as_the_dots() {
        let mut fonts = Fonts::new("no such font", "no such font", 15.0);
        let line = Line::none(1.0);
        for (w, h) in [(1920, 1200), (2560, 1440), (1080, 1920), (640, 360)] {
            let mut drawn = |face| {
                let mut data = vec![0; (w * h * 4) as usize];
                // It looks the same from both sides, apart from the font.
                let clock = Clock {
                    face,
                    time: "88:88",
                    line: &line,
                    lined: false,
                    way: 1.0,
                    screen: (w, h),
                };
                clock.draw(&mut Canvas::new(&mut data, w, h), &mut fonts, &Theme::default());
                ink(&data, w)
            };
            let dots = drawn(Face::Dots);
            for face in FACES {
                let ink = drawn(face);
                let off = (2 * ink.x + ink.w - w, 2 * ink.y + ink.h - h);
                assert!(off.0.abs() <= 4 && off.1.abs() <= 4, "{face:?} {ink:?} on {w}x{h}");
                let (high, wanted) = (ink.h as f32, dots.h as f32);
                assert!((high / wanted - 1.0).abs() < 0.15, "{face:?} {ink:?} {dots:?}");
            }
        }
    }

    #[test]
    fn digits_differ() {
        for (n, digit) in BLOCKS.iter().enumerate() {
            assert!(!BLOCKS[..n].contains(digit), "{n}");
        }
    }

    #[test]
    fn dots_are_round_and_even() {
        let mut data = vec![0; 20 * 20 * 4];
        dot(&mut Canvas::new(&mut data, 20, 20), (10.0, 10.0), 6.0, Rgb(200, 200, 200), 1.0);
        let at = |x: usize, y: usize| data[(y * 20 + x) * 4 + 3];
        assert_eq!((at(10, 10), at(6, 10), at(4, 4)), (255, 255, 0));
        for (x, y) in (0..20).flat_map(|x| (0..20).map(move |y| (x, y))) {
            assert_eq!(at(x, y), at(19 - x, y));
            assert_eq!(at(x, y), at(y, x));
        }
    }
}
