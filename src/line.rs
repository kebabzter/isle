//! A short line at the top edge of each monitor, with a segment for every
//! workspace there. It is all that stays on screen while the island is away.

use crate::{
    render::{Canvas, Rect, Rounded, Theme},
    state::Hypr,
};

pub const HEIGHT: i32 = 6;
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

#[derive(Clone, Copy, Debug, PartialEq)]
enum Segment {
    /// The workspace on screen.
    Shown,
    Hidden,
    /// An app there wants attention.
    Calls,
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

    pub fn draw(&self, canvas: &mut Canvas, width: i32, t: &Theme) {
        canvas.clear();
        if self.segments.is_empty() {
            return;
        }
        let wide = |s: &Segment| if *s == Segment::Shown { WIDE } else { SHORT };
        let gaps = (self.segments.len() as i32 - 1) * GAP;
        let all = self.segments.iter().map(wide).sum::<i32>() + gaps;
        let mut x = (width - all) / 2;
        canvas.fill(Rect::new(x - PAD, 0, all + 2 * PAD, HEIGHT), t.base);
        // Only the corners at the bottom are round.
        let above = Rect::new(x - PAD, -HEIGHT, all + 2 * PAD, 2 * HEIGHT);
        canvas.cut(&Rounded::new(above, 3.0));
        for segment in &self.segments {
            let color = match segment {
                Segment::Calls => t.clay,
                // All of it is quieter on a monitor without the keyboard.
                Segment::Shown if self.focused => t.bright,
                Segment::Shown => t.dim,
                Segment::Hidden if self.focused => t.dim,
                Segment::Hidden => t.dim.mix(t.base, 0.5),
            };
            canvas.fill(Rect::new(x, TOP, wide(segment), THICK), color);
            x += wide(segment) + GAP;
        }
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
