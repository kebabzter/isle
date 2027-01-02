//! A short line at the top edge of each monitor, with a segment for every
//! workspace there, and the time. It is all that stays on screen while the
//! island is away.

use crate::{
    render::{Canvas, Fonts, Rect, Rgb, Rounded, Theme, text::scaled},
    state::Hypr,
};

pub const HEIGHT: i32 = 16;
/// Radius of the corners at the bottom.
const CORNER: f32 = 4.0;
/// Height of a segment.
const THICK: i32 = 3;
/// Width of the segment for the workspace on screen, and of the others.
const WIDE: i32 = 18;
const SHORT: i32 = 6;
const GAP: i32 = 5;
/// Between the segments and the time.
const APART: i32 = 9;
/// The background reaches this far past the segments. Without it they would
/// vanish on the border of a window.
const PAD: i32 = 8;
/// Width of the place where the island comes out if there is no line.
const NONE: i32 = 60;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Segment {
    /// The workspace on screen.
    Shown,
    Hidden,
    /// An app there wants attention.
    Calls,
}

impl Segment {
    fn width(&self) -> i32 {
        if *self == Segment::Shown { WIDE } else { SHORT }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    segments: Vec<Segment>,
    /// Whether the keyboard is on this monitor.
    focused: bool,
    pub time: String,
    /// Where each character of the time starts, and where the last one ends.
    places: Vec<i32>,
    /// How many pixels a length of 1 has on this monitor.
    scale: f32,
}

impl Default for Line {
    fn default() -> Self {
        let (segments, time) = (Vec::new(), String::new());
        Line { segments, focused: false, time, places: vec![0], scale: 1.0 }
    }
}

impl Line {
    pub fn new(hypr: &Hypr, monitor: &str) -> Line {
        let Some(monitor) = hypr.monitors.iter().find(|m| m.name == monitor) else {
            return Line::default();
        };
        let here = hypr.workspaces.iter().filter(|w| w.monitor == monitor.name);
        let segment = here.map(|w| match &w.urgent {
            _ if w.name == monitor.workspace => Segment::Shown,
            Some(_) => Segment::Calls,
            None => Segment::Hidden,
        });
        Line { segments: segment.collect(), focused: monitor.focused, ..Line::default() }
    }

    /// With the time next to the segments.
    pub fn at(self, time: String, fonts: &Fonts) -> Line {
        let scale = fonts.cell().scale;
        let places = fonts.places(&time, fonts.small());
        Line { time, places: places.iter().map(|x| x.round() as i32).collect(), scale, ..self }
    }

    /// Nothing, on a monitor of this scale.
    pub fn none(scale: f32) -> Line {
        Line { scale, ..Line::default() }
    }

    fn px(&self, length: i32) -> i32 {
        scaled(length, self.scale)
    }

    /// Height of the middle of everything on it.
    pub fn middle(&self) -> f32 {
        self.px(HEIGHT) as f32 / 2.0
    }

    /// Radius of its corners at the bottom.
    pub fn corner(&self) -> f32 {
        CORNER * self.scale
    }

    /// The box that holds it. Without a line, the island comes straight out of
    /// the edge of the screen.
    pub fn rect(&self, centre: i32) -> Rect {
        if self.segments.is_empty() {
            let wide = self.px(NONE);
            return Rect::new(centre - wide / 2, 0, wide, 0);
        }
        let gaps = (self.segments.len() as i32 - 1) * self.px(GAP);
        let segments = self.segments.iter().map(|s| self.px(s.width())).sum::<i32>() + gaps;
        let time = self.wide();
        let w = segments + if time > 0 { self.px(APART) + time } else { 0 } + 2 * self.px(PAD);
        Rect::new(centre - w / 2, 0, w, self.px(HEIGHT))
    }

    /// Where the segments are, and their colours.
    pub fn segments(&self, centre: i32, t: &Theme) -> Vec<(Rect, Rgb)> {
        let mut x = self.rect(centre).x + self.px(PAD);
        let thick = self.px(THICK);
        let top = (self.px(HEIGHT) - thick) / 2;
        let place = |segment: &Segment| {
            let color = match segment {
                Segment::Calls => t.clay,
                // All of it is quieter on a monitor without the keyboard.
                Segment::Shown if self.focused => t.bright,
                Segment::Shown => t.dim,
                Segment::Hidden if self.focused => t.dim,
                Segment::Hidden => t.dim.mix(t.base, 0.5),
            };
            let r = Rect::new(x, top, self.px(segment.width()), thick);
            x += r.w + self.px(GAP);
            (r, color)
        };
        self.segments.iter().map(place).collect()
    }

    /// Where the character of the time with this number starts.
    pub fn time_at(&self, centre: i32, number: usize) -> i32 {
        let r = self.rect(centre);
        r.x + r.w - self.px(PAD) - self.wide() + self.places.get(number).unwrap_or(&self.wide())
    }

    /// Width of the time.
    fn wide(&self) -> i32 {
        self.places.last().copied().unwrap_or(0)
    }

    pub fn time_color(&self, t: &Theme) -> Rgb {
        if self.focused { t.bright } else { t.dim }
    }

    /// Whether the segment for this workspace, counted from the left, is the one
    /// on screen.
    pub fn is_shown(&self, at: usize) -> bool {
        self.segments.get(at) == Some(&Segment::Shown)
    }

    pub fn draw(&self, canvas: &mut Canvas, fonts: &mut Fonts, width: i32, t: &Theme) {
        self.draw_bare(canvas, width, t);
        if !self.segments.is_empty() {
            let (at, size) = (|i| self.time_at(width / 2, i), fonts.small());
            fonts.time(canvas, &self.time, size, at, self.middle(), self.time_color(t));
        }
    }

    /// The same, with an empty place for the time.
    pub fn draw_bare(&self, canvas: &mut Canvas, width: i32, t: &Theme) {
        canvas.clear();
        let all = self.rect(width / 2);
        canvas.fill(all, t.base);
        for (r, color) in self.segments(width / 2, t) {
            canvas.soft(r, t.corner(self.scale), color);
        }
        canvas.cut(&Rounded::uneven(all, 0.0, self.corner()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Segment::*;

    #[test]
    fn each_monitor_shows_its_own_workspaces() {
        let (mut model, _) = crate::preview::sample("ws").unwrap();
        let hypr = &mut model.hypr;
        let line = |hypr: &Hypr, name| Line::new(hypr, name);
        assert_eq!(line(hypr, "eDP-1").segments, [Shown, Hidden, Hidden]);
        assert_eq!(line(hypr, "HDMI-A-1").segments, [Shown]);
        assert!(line(hypr, "eDP-1").focused && !line(hypr, "HDMI-A-1").focused);
        assert_eq!(line(hypr, "gone"), Line::default());
        hypr.workspaces.last_mut().unwrap().urgent = Some("discord".into());
        assert_eq!(line(hypr, "eDP-1").segments, [Shown, Hidden, Calls]);
    }
}
