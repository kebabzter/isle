//! A short line at the top edge of each monitor, with a segment for every
//! workspace there. It is all that stays on screen while the island is away.

use crate::{
    render::{Canvas, Rect, Rgb, Rounded, Theme},
    state::Hypr,
};

pub const HEIGHT: i32 = 6;
/// Radius of the corners at the bottom.
pub const CORNER: f32 = 3.0;
/// Height of a segment, and its distance from the edge of the screen.
const THICK: i32 = 3;
const TOP: i32 = 1;
/// Width of the segment for the workspace on screen, and of the others.
const WIDE: i32 = 18;
const SHORT: i32 = 6;
const GAP: i32 = 5;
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

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    segments: Vec<Segment>,
    /// Whether the keyboard is on this monitor.
    focused: bool,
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
        Line { segments: segment.collect(), focused: monitor.focused }
    }

    /// The box that holds it. Without a line, the island comes straight out of
    /// the edge of the screen.
    pub fn rect(&self, centre: i32) -> Rect {
        if self.segments.is_empty() {
            return Rect::new(centre - NONE / 2, 0, NONE, 0);
        }
        let gaps = (self.segments.len() as i32 - 1) * GAP;
        let w = self.segments.iter().map(|s| s.width()).sum::<i32>() + gaps + 2 * PAD;
        Rect::new(centre - w / 2, 0, w, HEIGHT)
    }

    /// Where the segments are, and their colours.
    pub fn segments(&self, centre: i32, t: &Theme) -> Vec<(Rect, Rgb)> {
        let mut x = self.rect(centre).x + PAD;
        let place = |segment: &Segment| {
            let color = match segment {
                Segment::Calls => t.clay,
                // All of it is quieter on a monitor without the keyboard.
                Segment::Shown if self.focused => t.bright,
                Segment::Shown => t.dim,
                Segment::Hidden if self.focused => t.dim,
                Segment::Hidden => t.dim.mix(t.base, 0.5),
            };
            let r = Rect::new(x, TOP, segment.width(), THICK);
            x += r.w + GAP;
            (r, color)
        };
        self.segments.iter().map(place).collect()
    }

    /// Whether the segment for this workspace, counted from the left, is the one
    /// on screen.
    pub fn is_shown(&self, at: usize) -> bool {
        self.segments.get(at) == Some(&Segment::Shown)
    }

    pub fn draw(&self, canvas: &mut Canvas, width: i32, t: &Theme) {
        canvas.clear();
        let all = self.rect(width / 2);
        canvas.fill(all, t.base);
        for (r, color) in self.segments(width / 2, t) {
            canvas.fill(r, color);
        }
        canvas.cut(&Rounded::uneven(all, 0.0, CORNER));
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
