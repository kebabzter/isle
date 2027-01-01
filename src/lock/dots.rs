//! The clock on its way from the line to the middle of the screen.

use crate::{
    line::Line,
    render::{Canvas, Fonts, Rect, Theme, scene::lit},
};

/// Distance between two dots of the clock in the line, where they are as large
/// as the text there, and the monitor is not scaled.
const TINY: f32 = 1.3;
/// Columns and rows of a digit.
const DIGIT: (i32, i32) = (5, 7);
/// Free space between two characters, in dots.
const GAP: f32 = 1.3;
/// Radius of a dot, as a share of the distance to the next one.
const RADIUS: f32 = 0.4;
/// The clock is text until this far on the way.
const TEXT: f32 = 0.05;

pub struct Clock<'a> {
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

fn columns(c: char) -> i32 {
    if c == ':' { 1 } else { DIGIT.0 }
}

impl Clock<'_> {
    /// Distance between two dots at the end.
    fn pitch(&self) -> f32 {
        let (w, h) = self.screen;
        (h as f32 / 80.0).min(w as f32 / 60.0).round().max(4.0)
    }

    /// Draw it, and say where.
    pub fn draw(&self, canvas: &mut Canvas, fonts: &mut Fonts, t: &Theme) -> Rect {
        let (w, h) = self.screen;
        let go = |a: f32, b: f32| a + (b - a) * self.way;
        let large = self.pitch();
        let chars = self.time.chars().count() as f32;
        let dots: i32 = self.time.chars().map(columns).sum();
        // The space after the last dot of each character belongs to the gap.
        let wide = (dots as f32 + (chars - 1.0) * (GAP - 1.0) - 1.0 + 2.0 * RADIUS) * large;
        let strength = if self.lined { 1.0 } else { part(self.way, 0.0, 0.6) };
        let color = self.line.time_color(t).mix(t.bright, self.way);
        let middle = go(self.line.middle(), h as f32 / 2.0);
        let scale = fonts.cell().scale;
        let tiny = TINY * scale;

        if self.way < TEXT && self.lined {
            let mut ends = Vec::new();
            let mut x = (w as f32 - wide) / 2.0;
            for c in self.time.chars() {
                ends.push(x);
                x += (columns(c) as f32 + GAP - 1.0) * large;
            }
            let at = |i| go(self.line.time_at(w / 2, i) as f32, ends[i]).round() as i32;
            fonts.time(canvas, self.time, fonts.small(), at, middle, color);
        } else {
            let pitch = go(tiny, large);
            let top = middle - ((DIGIT.1 - 1) as f32 / 2.0) * pitch;
            let mut end = (w as f32 - wide) / 2.0;
            for (i, c) in self.time.chars().enumerate() {
                let start = self.line.time_at(w / 2, i) as f32 + 0.5 * scale;
                // The colon is narrow, but it has a whole cell in the line.
                let start = start + if c == ':' { 2.0 * tiny } else { 0.0 };
                let left = go(start, end) + RADIUS * pitch;
                end += (columns(c) as f32 + GAP - 1.0) * large;
                for row in 0..DIGIT.1 {
                    for col in 0..columns(c) {
                        let Some(on) = lit(c, col, row) else { continue };
                        // Those that are off show up late.
                        let share = if on { 1.0 } else { 0.09 * part(self.way, 0.5, 1.0) };
                        let at = (left + col as f32 * pitch, top + row as f32 * pitch);
                        dot(canvas, at, RADIUS * pitch, color, share * strength);
                    }
                }
            }
        }
        // With some room for the characters on the way.
        let room = (3.0 * scale).ceil() as i32;
        let (a, b) = (self.line.time_at(w / 2, 0), self.line.time_at(w / 2, self.time.len()));
        let left = go(a as f32, (w as f32 - wide) / 2.0) as i32 - room;
        let right = go(b as f32, (w as f32 + wide) / 2.0) as i32 + room + 1;
        let half = go(8.0 * scale, large * DIGIT.1 as f32 / 2.0) as i32 + room;
        Rect::new(left, middle as i32 - half, right - left, 2 * half)
    }
}

/// A round dot at any place between the pixels.
fn dot(canvas: &mut Canvas, (x, y): (f32, f32), radius: f32, c: crate::render::Rgb, share: f32) {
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
    use crate::render::Rgb;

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
            for way in [0.0, 0.04, 0.06, 0.3, 0.7, 1.0] {
                let mut data = vec![0; (w * h * 4) as usize];
                let clock = Clock { time, line: &line, lined: true, way, screen: (w, h) };
                let said =
                    clock.draw(&mut Canvas::new(&mut data, w, h), &mut fonts, &Theme::default());
                let ink = ink(&data, w);
                assert_eq!(ink.intersect(&said), ink, "at {way} on {w}x{h}: {ink:?} {said:?}");
                if way == 1.0 {
                    assert!((2 * ink.x + ink.w - w).abs() <= 3, "{ink:?} on {w}x{h}");
                    assert!((2 * ink.y + ink.h - h).abs() <= 3, "{ink:?} on {w}x{h}");
                }
            }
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
