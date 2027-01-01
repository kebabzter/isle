//! Scrolling and dragging, kept apart from Wayland so they can be tested.

use std::time::{Duration, Instant};

/// How far one wheel notch moves a slider, and how far with Shift held.
const NOTCH: f64 = 0.02;
const NOTCH_FINE: f64 = 0.01;
/// Touchpad distance in pixels from one end of a slider to the other. A notch
/// is 15 pixels, so both feel alike.
const FULL: f64 = 750.0;
/// Shift slows continuous movement down this much.
const FINE: f64 = 0.2;

/// Movement of one scroll event. Down and right are positive.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Scroll {
    /// Notches of a mouse wheel. Smooth wheels send fractions.
    Wheel(f64),
    /// Pixels on a touchpad.
    Touch(f64),
}

impl Scroll {
    /// How far this moves a slider that goes from 0 to 1. Up is more.
    pub fn slider(self, fine: bool) -> f32 {
        let down = match self {
            Scroll::Wheel(n) => n * if fine { NOTCH_FINE } else { NOTCH },
            Scroll::Touch(px) => px / FULL * if fine { FINE } else { 1.0 },
        };
        -down as f32
    }

    pub fn notches(self) -> f64 {
        match self {
            Scroll::Wheel(n) => n,
            Scroll::Touch(px) => px / 15.0,
        }
    }

    /// Whether this is one or more whole notches of a wheel.
    pub fn is_whole(self) -> bool {
        matches!(self, Scroll::Wheel(n) if n.fract() == 0.0)
    }
}

/// What a scroll gesture acts on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Volume,
    /// The light of the screen.
    Light,
    /// The slides of the panel.
    Slides,
    /// The entries of the launcher.
    List,
    /// The minutes of the timer.
    Timer,
    /// The notifications in the inbox.
    Notes,
}

/// Scroll events this close together belong to one gesture.
const PAUSE: Duration = Duration::from_millis(500);
/// A gesture also ends when the pointer moves this far, in pixels.
const STRAY: f64 = 48.0;

/// Slides turn at most this often, so a flick of the wheel cannot skip some.
const TURN_REST: Duration = Duration::from_millis(130);
/// Distance in notches that turns the first slide and each further one of the
/// same touchpad swipe. The second is long, as a swipe should turn one slide.
const TURN_FIRST: f64 = 2.0;
const TURN_NEXT: f64 = 9.0;

/// A run of scroll events. Its target stays the same from start to end, so
/// nothing is lost when the view changes under the pointer.
#[derive(Debug)]
pub struct Gesture {
    pub target: Target,
    last: Instant,
    at: (f64, f64),
    /// Notches not yet used up.
    rest: f64,
    turned: Option<Instant>,
}

impl Gesture {
    pub fn new(target: Target, at: (f64, f64), now: Instant) -> Self {
        Gesture { target, last: now, at, rest: 0.0, turned: None }
    }

    /// Whether an event at this time and place continues the gesture.
    pub fn continues(&self, at: (f64, f64), now: Instant) -> bool {
        let (dx, dy) = (at.0 - self.at.0, at.1 - self.at.1);
        now.saturating_duration_since(self.last) < PAUSE && dx.hypot(dy) < STRAY
    }

    /// Whole list rows to move after this event.
    pub fn rows(&mut self, by: Scroll, now: Instant) -> i32 {
        self.last = now;
        self.add(by);
        let whole = self.rest.trunc();
        self.rest -= whole;
        whole as i32
    }

    /// Slides to turn after this event: -1, 0 or 1.
    pub fn slides(&mut self, by: Scroll, now: Instant) -> i32 {
        self.last = now;
        self.add(by);
        let wheel = matches!(by, Scroll::Wheel(_));
        if wheel && self.turned.is_some_and(|at| now < at + TURN_REST) {
            self.rest = 0.0;
            return 0;
        }
        let needed = match self.turned {
            _ if wheel => 1.0,
            None => TURN_FIRST,
            Some(_) => TURN_NEXT,
        };
        // Smooth wheels may add up to a hair less than a whole notch.
        if self.rest.abs() + 1e-6 < needed {
            return 0;
        }
        self.turned = Some(now);
        let way = self.rest.signum() as i32;
        self.rest = 0.0;
        way
    }

    pub fn touch(&mut self, now: Instant) {
        self.last = now;
    }

    /// The fingers left the touchpad. Another swipe turns the next slide as
    /// easily as the first one did.
    pub fn lift(&mut self) {
        self.turned = None;
        self.rest = 0.0;
    }

    fn add(&mut self, by: Scroll) {
        let by = by.notches();
        // Turning back counts from zero.
        if by * self.rest < 0.0 {
            self.rest = 0.0;
        }
        self.rest += by;
    }
}

/// Dragging a slider that goes from 0 to 1.
#[derive(Debug)]
pub struct Drag {
    width: f64,
    /// Where the pointer was when the slider had `value`.
    x: f64,
    value: f64,
    fine: bool,
    now: f64,
    /// Something else may have set a volume above 100%.
    most: f64,
}

impl Drag {
    /// Grab a slider that starts at `left` and jump to the pointer. With
    /// `fine` it stays at `value` and moves from there.
    pub fn new(left: f64, width: f64, x: f64, value: f32, fine: bool) -> Self {
        let there = (x - left) / width;
        let value = if fine { value as f64 } else { there };
        let most = if fine { value.max(1.0) } else { 1.0 };
        Drag { width, x, value, fine, now: value.clamp(0.0, most), most }
    }

    pub fn value(&self) -> f32 {
        self.now as f32
    }

    /// Follow the pointer. Pressing or releasing Shift on the way changes the
    /// speed and never makes the slider jump.
    pub fn to(&mut self, x: f64, fine: bool) -> f32 {
        if fine != self.fine {
            (self.x, self.value, self.fine) = (x, self.now, fine);
        }
        let speed = if fine { FINE } else { 1.0 };
        self.now = (self.value + (x - self.x) / self.width * speed).clamp(0.0, self.most);
        self.value()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: fn(u64) -> Duration = Duration::from_millis;

    fn gesture(target: Target) -> (Gesture, Instant) {
        let t = Instant::now();
        (Gesture::new(target, (100.0, 20.0), t), t)
    }

    #[test]
    fn scrolling_down_turns_a_slider_down() {
        assert_eq!(Scroll::Wheel(1.0).slider(false), -0.02);
        assert_eq!(Scroll::Wheel(1.0).slider(true), -0.01);
        assert_eq!(Scroll::Wheel(-0.5).slider(false), 0.01);
        assert_eq!(Scroll::Touch(15.0).slider(false), Scroll::Wheel(1.0).slider(false));
        assert!(Scroll::Touch(15.0).slider(true) > -0.005);
    }

    #[test]
    fn a_gesture_ends_after_a_pause_or_a_move() {
        let (mut g, t) = gesture(Target::Volume);
        assert!(g.continues((110.0, 25.0), t + MS(400)));
        assert!(!g.continues((110.0, 25.0), t + MS(500)));
        assert!(!g.continues((160.0, 20.0), t + MS(10)));
        g.touch(t + MS(400));
        assert!(g.continues((100.0, 20.0), t + MS(800)));
    }

    #[test]
    fn list_rows_add_up_from_small_movements() {
        let (mut g, t) = gesture(Target::List);
        let rows: i32 = (0..10).map(|_| g.rows(Scroll::Touch(4.0), t)).sum();
        assert_eq!(rows, 2);
        // Changing direction does not first undo the remainder.
        assert_eq!(g.rows(Scroll::Wheel(-1.0), t), -1);
    }

    #[test]
    fn a_wheel_turns_one_slide_per_notch_but_not_too_fast() {
        let (mut g, t) = gesture(Target::Slides);
        assert_eq!(g.slides(Scroll::Wheel(1.0), t), 1);
        assert_eq!(g.slides(Scroll::Wheel(1.0), t + MS(30)), 0);
        assert_eq!(g.slides(Scroll::Wheel(1.0), t + MS(200)), 1);
        assert_eq!(g.slides(Scroll::Wheel(-1.0), t + MS(400)), -1);
        let eighths: i32 =
            (0..8).map(|i| g.slides(Scroll::Wheel(0.125), t + MS(600 + i * 8))).sum();
        assert_eq!(eighths, 1);
    }

    #[test]
    fn a_swipe_turns_one_slide_unless_it_is_long() {
        let (mut g, t) = gesture(Target::Slides);
        let mut swipe = |events: u64| -> i32 {
            (0..events).map(|i| g.slides(Scroll::Touch(6.0), t + MS(i * 8))).sum()
        };
        assert_eq!(swipe(20), 1);
        assert_eq!(swipe(20), 1);
    }

    #[test]
    fn each_swipe_turns_a_slide_however_quickly_it_follows() {
        let (mut g, t) = gesture(Target::Slides);
        for (at, px, way) in [(0, 10.0, 1), (200, -10.0, -1), (400, -10.0, -1)] {
            let turned: i32 =
                (0..10).map(|i| g.slides(Scroll::Touch(px), t + MS(at + i * 8))).sum();
            assert_eq!(turned, way, "swipe at {at}");
            g.lift();
        }
    }

    #[test]
    fn grabbing_a_loud_slider_with_shift_does_not_turn_it_down() {
        let mut d = Drag::new(0.0, 100.0, 80.0, 1.2, true);
        assert_eq!(d.value(), 1.2);
        assert!((d.to(70.0, true) - 1.18).abs() < 1e-6);
        assert_eq!(d.to(500.0, true), 1.2);
    }

    #[test]
    fn dragging_follows_the_pointer_and_stops_at_the_ends() {
        let mut d = Drag::new(100.0, 200.0, 150.0, 0.9, false);
        assert_eq!(d.value(), 0.25);
        assert_eq!(d.to(200.0, false), 0.5);
        assert_eq!(d.to(900.0, false), 1.0);
        assert_eq!(d.to(-900.0, false), 0.0);
        assert_eq!(d.to(200.0, false), 0.5);
    }

    #[test]
    fn shift_makes_a_drag_precise_without_a_jump() {
        let mut d = Drag::new(0.0, 100.0, 80.0, 0.5, true);
        assert_eq!(d.value(), 0.5);
        assert!((d.to(90.0, true) - 0.52).abs() < 1e-6);
        // Releasing Shift continues from here at full speed.
        assert!((d.to(90.0, false) - 0.52).abs() < 1e-6);
        assert!((d.to(100.0, false) - 0.62).abs() < 1e-6);
        assert!((d.to(100.0, true) - 0.62).abs() < 1e-6);
        assert!((d.to(50.0, true) - 0.52).abs() < 1e-6);
    }
}
