//! How the box of the island grows, moves and shrinks.

use std::time::{Duration, Instant};

use crate::{anim::Spring, line::Line, render::Frame};

/// The line that the island grows out of and shrinks back into, as a box.
fn closed_frame(line: &Line) -> Frame {
    let r = line.rect(0);
    Frame { w: r.w, h: r.h, inset: 0 }
}

/// Speed of growing out of the line and back, compared to changes between views.
/// It happens all day, and nobody should have to wait for it.
pub const PACE: f32 = 1.5;
/// The island has grown completely. This is in the range of pixels, so that it
/// settles like the rest.
pub const GROWN: i32 = 500;

/// How much text has been typed out some time after a view appeared.
pub fn reveal(since: Duration) -> f32 {
    ((since.as_secs_f32() - 0.02) / 0.1).clamp(0.0, 1.0)
}

/// Most gauges in one view.
pub const GAUGES: usize = 2;

/// The animated geometry of the box.
pub struct Motion {
    pub w: Spring,
    pub h: Spring,
    pub top: Spring,
    inset: Spring,
    /// From the line at 0 to the whole island at `GROWN`.
    pub grown: Spring,
    /// Sideways offset of the content.
    pub shift: Spring,
    /// Values of the gauges, from 0 to 1000.
    pub gauges: [Spring; GAUGES],
    pub stepped: Instant,
}

impl Motion {
    pub fn closed(line: &Line, now: Instant) -> Self {
        let f = closed_frame(line);
        Motion {
            w: Spring::at(f.w as f32),
            h: Spring::at(f.h as f32),
            top: Spring::at(0.0),
            inset: Spring::at(f.inset as f32),
            grown: Spring::at(0.0),
            shift: Spring::at(0.0),
            gauges: [Spring::at(0.0); GAUGES],
            stepped: now,
        }
    }

    fn springs(&mut self) -> impl Iterator<Item = &mut Spring> {
        [&mut self.w, &mut self.h, &mut self.top, &mut self.inset, &mut self.grown, &mut self.shift]
            .into_iter()
            .chain(&mut self.gauges)
    }

    pub fn settled(&self) -> bool {
        [&self.w, &self.h, &self.top, &self.inset, &self.grown, &self.shift]
            .into_iter()
            .chain(&self.gauges)
            .all(|s| s.settled())
    }

    /// Whether the box is where it belongs, whatever moves inside it.
    pub fn placed(&self) -> bool {
        [&self.w, &self.h, &self.top].iter().all(|s| s.settled())
    }

    /// Let the first few gauges glide to their values, and show the others at
    /// once.
    pub fn aim_gauges(&mut self, values: impl Iterator<Item = f32>, glide: usize, now: Instant) {
        if self.settled() {
            self.stepped = now;
        }
        for (at, (gauge, value)) in self.gauges.iter_mut().zip(values).enumerate() {
            gauge.aim(value * 1000.0);
            if at >= glide {
                gauge.finish();
            }
        }
    }

    /// Grow to this size, or change to it.
    pub fn open(&mut self, frame: Frame, top: i32, now: Instant) {
        self.aim(frame, top, GROWN, now);
    }

    /// Shrink back into the line.
    pub fn close(&mut self, line: &Line, now: Instant) {
        self.aim(closed_frame(line), 0, 0, now);
    }

    fn aim(&mut self, frame: Frame, top: i32, grown: i32, now: Instant) {
        if self.settled() {
            // Time spent at rest is not part of the animation.
            self.stepped = now;
        }
        self.w.aim(frame.w as f32);
        self.h.aim(frame.h as f32);
        self.top.aim(top as f32);
        self.inset.aim(frame.inset as f32);
        self.grown.aim(grown as f32);
    }

    /// Let the content come in from the side.
    pub fn push(&mut self, from: f32, now: Instant) {
        if self.settled() {
            self.stepped = now;
        }
        self.shift = Spring::at(from);
        self.shift.aim(0.0);
    }

    /// Whether it has come all the way out of the line.
    pub fn is_whole(&self) -> bool {
        self.grown.px() == GROWN
    }

    /// Keep the content at the left edge of the box while that gets wider by
    /// this much, or narrower.
    pub fn ride(&mut self, wider: f32) {
        self.shift.pos += wider / 2.0;
        self.shift.aim(0.0);
    }

    /// Get wider for a moment, as if something pushed from inside.
    pub fn strain(&mut self, by: f32, now: Instant) {
        if self.settled() {
            self.stepped = now;
        }
        self.w.pos += by;
    }

    pub fn step(&mut self, now: Instant, animate: bool) {
        // The first frame already moves, instead of showing the start again.
        let dt = now.saturating_duration_since(self.stepped).as_secs_f32().max(0.004);
        self.stepped = now;
        let dt = if self.grown.settled() { dt } else { dt * PACE };
        for s in self.springs() {
            if animate { s.step(dt) } else { s.finish() }
        }
    }

    pub fn frame(&self) -> Frame {
        Frame { w: self.w.px(), h: self.h.px(), inset: self.inset.px() }
    }
}
