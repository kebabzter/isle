//! How large things are on a monitor. Everything is laid out and drawn in its own
//! pixels, so that nothing has to be stretched, which would blur it.

use smithay_client_toolkit::output::OutputInfo;
use wayland_client::protocol::wl_output::Transform;

use crate::render::Rect;

/// Pixels of a monitor for each of the compositor's, in steps of 1/120 like the
/// compositor has them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scale(i32);

const WHOLE: i32 = 120;

impl Scale {
    pub const ONE: Scale = Scale(WHOLE);

    pub fn of(info: &OutputInfo) -> Scale {
        let turned = matches!(
            info.transform,
            Transform::_90 | Transform::_270 | Transform::Flipped90 | Transform::Flipped270
        );
        let mode = info.modes.iter().find(|m| m.current).map(|m| m.dimensions);
        let mode = mode.map(|(w, h)| if turned { (h, w) } else { (w, h) });
        match (mode, info.logical_size) {
            (Some(pixels), Some(size)) => Scale::between(pixels, size),
            _ => Scale(info.scale_factor.max(1) * WHOLE),
        }
    }

    fn between(pixels: (i32, i32), size: (i32, i32)) -> Scale {
        // The longer side tells more exactly.
        let (pixels, size) = if size.0 >= size.1 { (pixels.0, size.0) } else { (pixels.1, size.1) };
        if pixels <= 0 || size <= 0 {
            return Scale::ONE;
        }
        let share = pixels as f32 / size as f32;
        Scale(((share * WHOLE as f32).round() as i32).clamp(WHOLE / 4, 10 * WHOLE))
    }

    #[cfg(test)]
    fn new(share: f32) -> Scale {
        Scale(((share * WHOLE as f32).round() as i32).clamp(WHOLE / 4, 10 * WHOLE))
    }

    pub fn share(self) -> f32 {
        self.0 as f32 / WHOLE as f32
    }

    /// Pixels for a length of the compositor.
    pub fn up(self, length: i32) -> i32 {
        (length * self.0 + WHOLE / 2).div_euclid(WHOLE)
    }

    /// The area of the compositor that holds these pixels.
    pub fn around(self, r: Rect) -> Rect {
        let low = |v: i32| (v * WHOLE).div_euclid(self.0);
        let high = |v: i32| (v * WHOLE + self.0 - 1).div_euclid(self.0);
        let (x, y) = (low(r.x), low(r.y));
        if r.is_empty() {
            return Rect::new(x, y, 0, 0);
        }
        Rect::new(x, y, high(r.x + r.w) - x, high(r.y + r.h) - y)
    }

    /// The shortest lengths of the compositor that are whole pixels are multiples
    /// of this.
    fn step(self) -> i32 {
        let (mut a, mut b) = (self.0, WHOLE);
        while b > 0 {
            (a, b) = (b, a % b);
        }
        WHOLE / a
    }

    /// A height of at least this many pixels, for a surface at the top edge.
    pub fn height(self, pixels: i32) -> i32 {
        let step = self.step();
        let least = (pixels * WHOLE + self.0 - 1).div_euclid(self.0);
        (least + step - 1).div_euclid(step) * step
    }

    /// A width of at least this many pixels, for a surface in the middle of a
    /// monitor. Both of its sides are between two pixels there.
    pub fn width(self, pixels: i32, monitor: i32) -> i32 {
        let least = (pixels * WHOLE + self.0 - 1).div_euclid(self.0);
        let step = 2 * self.step();
        least + (monitor - least).rem_euclid(step)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_scale_of_a_monitor() {
        let share = |pixels, size| Scale::between(pixels, size).share();
        assert_eq!(share((1920, 1200), (1920, 1200)), 1.0);
        assert_eq!(share((2560, 1600), (1600, 1000)), 1.6);
        assert_eq!(share((3840, 2160), (2560, 1440)), 1.5);
        assert_eq!(share((2160, 3840), (1080, 1920)), 2.0);
        assert_eq!(Scale::between((1920, 1080), (1800, 1013)), Scale(128));
        assert_eq!(share((0, 0), (0, 0)), 1.0);
    }

    /// Otherwise the compositor would stretch a surface by a part of a pixel.
    #[test]
    fn surfaces_fit_the_pixels() {
        let monitors = [
            (Scale::ONE, 1920),
            (Scale::new(1.25), 1536),
            (Scale::new(1.5), 2560),
            (Scale::new(1.6), 1600),
            (Scale(160), 1920),
            (Scale(200), 1152),
            (Scale::new(2.0), 1920),
        ];
        for (scale, monitor) in monitors {
            for pixels in [16, 480, 924, 925, 1387] {
                let w = scale.width(pixels, monitor);
                let left = (monitor - w) * scale.0;
                assert!(w * scale.0 >= pixels * WHOLE, "{scale:?} {pixels}");
                assert_eq!((w * scale.0 % WHOLE, left % (2 * WHOLE)), (0, 0), "{scale:?} {w}");
                let h = scale.height(pixels);
                assert!(h * scale.0 >= pixels * WHOLE && h * scale.0 % WHOLE == 0);
                assert!(scale.up(h) - pixels < scale.up(scale.step()) + 1);
            }
        }
        assert_eq!((Scale::ONE.width(924, 1920), Scale::ONE.height(16)), (924, 16));
    }

    #[test]
    fn areas_hold_all_of_their_pixels() {
        let r = Rect::new(10, 0, 101, 33);
        assert_eq!(Scale::ONE.around(r), r);
        assert_eq!(Scale::new(1.5).around(r), Rect::new(6, 0, 68, 22));
        assert_eq!(Scale::new(2.0).around(r), Rect::new(5, 0, 51, 17));
        assert!(Scale::new(1.5).around(Rect::default()).is_empty());
    }
}
