use super::theme::Rgb;

/// Integer pixel rectangle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Rect { x, y, w, h }
    }

    pub fn is_empty(&self) -> bool {
        self.w <= 0 || self.h <= 0
    }

    pub fn intersect(&self, o: &Rect) -> Rect {
        let x = self.x.max(o.x);
        let y = self.y.max(o.y);
        let r = (self.x + self.w).min(o.x + o.w);
        let b = (self.y + self.h).min(o.y + o.h);
        Rect::new(x, y, (r - x).max(0), (b - y).max(0))
    }

    pub fn union(&self, o: &Rect) -> Rect {
        if self.is_empty() {
            return *o;
        }
        if o.is_empty() {
            return *self;
        }
        let x = self.x.min(o.x);
        let y = self.y.min(o.y);
        let r = (self.x + self.w).max(o.x + o.w);
        let b = (self.y + self.h).max(o.y + o.h);
        Rect::new(x, y, r - x, b - y)
    }

    pub fn inset(&self, by: i32) -> Rect {
        Rect::new(self.x + by, self.y + by, self.w - 2 * by, self.h - 2 * by)
    }
}

/// Exponent of the corner curve. Above 2 the curvature falls to zero where the
/// corner meets the straight edge, so the outline is G2 continuous: no visible
/// seam, unlike a circular arc.
const SQUIRCLE: f32 = 4.0;
/// Corner length, relative to the radius of the circle it stands in for. This
/// makes both pass through the same point on the diagonal.
pub const REACH: f32 = 1.84;

/// A rectangle with superellipse corners.
#[derive(Clone, Copy, Debug)]
pub struct Rounded {
    rect: Rect,
    /// Length of the corners at the top and at the bottom.
    top: f32,
    bottom: f32,
}

impl Rounded {
    pub fn new(rect: Rect, radius: f32) -> Self {
        Rounded::uneven(rect, radius, radius)
    }

    /// With another radius at the top than at the bottom.
    pub fn uneven(rect: Rect, top: f32, bottom: f32) -> Self {
        let (w, h) = (rect.w.max(0) as f32, rect.h.max(0) as f32);
        let top = (top * REACH).min(w.min(h) / 2.0);
        Rounded { rect, top, bottom: (bottom * REACH).min(w / 2.0).min(h - top) }
    }

    /// Distance from the outline in pixels, negative inside. Only meant for
    /// pixels near a corner.
    fn distance(&self, x: i32, y: i32) -> f32 {
        let r = &self.rect;
        let (x, y) = (x as f32 + 0.5 - r.x as f32, y as f32 + 0.5 - r.y as f32);
        // Distance past the start of the corner, on either side.
        let (above, below) = (self.top - y, y - (r.h as f32 - self.bottom));
        let (v, reach) = if above > below { (above, self.top) } else { (below, self.bottom) };
        let u = (reach - x).max(x - (r.w as f32 - reach));
        if u <= 0.0 || v <= 0.0 {
            return u.max(v) - reach;
        }
        let sum = u.powf(SQUIRCLE) + v.powf(SQUIRCLE);
        let norm = sum.powf(1.0 / SQUIRCLE);
        // Dividing by the slope turns the implicit value into a distance.
        let slope = (u.powf(2.0 * SQUIRCLE - 2.0) + v.powf(2.0 * SQUIRCLE - 2.0)).sqrt()
            / sum.powf(1.0 - 1.0 / SQUIRCLE);
        (norm - reach) / slope
    }

    /// How much of a pixel lies inside the outline moved inwards by `inset`.
    fn cover(&self, x: i32, y: i32, inset: f32) -> f32 {
        (0.5 - self.distance(x, y) - inset).clamp(0.0, 1.0)
    }

    /// The four squares that hold the corners.
    fn corners(&self) -> [Rect; 4] {
        let (r, n, m) = (self.rect, self.top.ceil() as i32, self.bottom.ceil() as i32);
        let (right, bottom) = (r.x + r.w, r.y + r.h);
        [(r.x, r.y, n), (right - n, r.y, n), (r.x, bottom - m, m), (right - m, bottom - m, m)]
            .map(|(x, y, n)| Rect::new(x, y, n, n))
    }
}

/// How far the shadow of a box reaches, and how far it falls down.
pub const SHADOW: i32 = 28;
const DROP: f32 = 4.0;

/// A view on a premultiplied BGRA buffer, the byte order of `wl_shm` ARGB8888.
pub struct Canvas<'a> {
    data: &'a mut [u8],
    w: i32,
    h: i32,
    clip: Rect,
}

impl<'a> Canvas<'a> {
    pub fn new(data: &'a mut [u8], w: i32, h: i32) -> Self {
        assert!(data.len() >= (w * h * 4) as usize);
        Canvas { data, w, h, clip: Rect::new(0, 0, w, h) }
    }

    pub fn clear(&mut self) {
        self.data.fill(0);
    }

    pub fn set_clip(&mut self, clip: Rect) {
        self.clip = clip.intersect(&Rect::new(0, 0, self.w, self.h));
    }

    pub fn fill(&mut self, r: Rect, c: Rgb) {
        let r = r.intersect(&self.clip);
        if r.is_empty() {
            return;
        }
        let px = [c.2, c.1, c.0, 255];
        for y in r.y..r.y + r.h {
            let start = ((y * self.w + r.x) * 4) as usize;
            let row = &mut self.data[start..start + (r.w * 4) as usize];
            for dst in row.chunks_exact_mut(4) {
                dst.copy_from_slice(&px);
            }
        }
    }

    /// Draw the frame line of a rounded box over its content, and cover
    /// whatever pokes out past the line at the corners.
    pub fn rounded_frame(&mut self, shape: &Rounded, t: i32, line: Rgb, outside: Rgb) {
        let r = shape.rect;
        let (n, m) = (shape.top.ceil() as i32, shape.bottom.ceil() as i32);
        self.fill(Rect::new(r.x + n, r.y, r.w - 2 * n, t), line);
        self.fill(Rect::new(r.x + m, r.y + r.h - t, r.w - 2 * m, t), line);
        self.fill(Rect::new(r.x, r.y + n, t, r.h - n - m), line);
        self.fill(Rect::new(r.x + r.w - t, r.y + n, t, r.h - n - m), line);
        for c in shape.corners() {
            self.blit(c, |i| {
                let (x, y) = (c.x + i as i32 % c.w, c.y + i as i32 / c.w);
                // Everything beyond the inner edge: line first, then background.
                let beyond = 1.0 - shape.cover(x, y, t as f32);
                let on_line = shape.cover(x, y, 0.0);
                let mix = |l: u8, o: u8| {
                    ((l as f32 * on_line + o as f32 * (1.0 - on_line)) * beyond) as u8
                };
                let alpha = (beyond * 255.0) as u8;
                [mix(line.2, outside.2), mix(line.1, outside.1), mix(line.0, outside.0), alpha]
            });
        }
    }

    /// The curves that lead from the edge of the screen into the sides of a box
    /// that hangs from it, `size` pixels long. A line goes along them, `t`
    /// pixels wide.
    pub fn ears(&mut self, r: Rect, size: i32, t: i32, line: Rgb, inside: Rgb) {
        if size <= 0 {
            return;
        }
        // They are what the corner of another box would leave out, if it stood
        // right next to this one.
        let other = Rect::new(0, 0, 4 * size, 4 * size);
        let other = Rounded { rect: other, top: size as f32, bottom: 0.0 };
        // `x` counts from the side of the box, and is negative inside.
        let pixel = |x: i32, y: i32| {
            let away = other.distance(x, y);
            let fill = if x < 0 { 1.0 } else { (away + 0.5).clamp(0.0, 1.0) };
            let on_line = if t > 0 { (t as f32 + 0.5 - away).clamp(0.0, 1.0) } else { 0.0 };
            let c = inside.mix(line, on_line);
            let part = |v: u8| (v as f32 * fill) as u8;
            [part(c.2), part(c.1), part(c.0), (255.0 * fill) as u8]
        };
        // The line of the box itself would go on up to the edge.
        let w = size + t;
        let at = |i: usize| (i as i32 % w, i as i32 / w);
        self.blit(Rect::new(r.x - size, r.y, w, size), |i| pixel(size - 1 - at(i).0, at(i).1));
        self.blit(Rect::new(r.x + r.w - t, r.y, w, size), |i| pixel(at(i).0 - t, at(i).1));
    }

    /// Make everything outside a rounded box transparent.
    pub fn cut(&mut self, shape: &Rounded) {
        for c in shape.corners() {
            self.scale(c, |x, y| shape.cover(x, y, 0.0));
        }
    }

    /// Darken what is around a box, as if it floated above it. `depth` is how
    /// dark it is right at the edge, from 0 to 1.
    pub fn shadow(&mut self, shape: &Rounded, depth: f32) {
        let r = shape.rect;
        let area = r.inset(-SHADOW).intersect(&self.clip);
        let (cx, cy) = (r.x as f32 + r.w as f32 / 2.0, r.y as f32 + r.h as f32 / 2.0);
        // It falls down a little, as the light comes from above.
        let cy = cy + DROP;
        let reach = SHADOW as f32 - DROP;
        for y in area.y..area.y + area.h {
            let inside = y >= r.y + shape.top as i32 && y < r.y + r.h - shape.bottom as i32;
            let mut x = area.x;
            while x < area.x + area.w {
                if inside && x == r.x {
                    x += r.w;
                    continue;
                }
                let px = &mut self.data[((y * self.w + x) * 4) as usize + 3];
                x += 1;
                if *px == 255 {
                    continue;
                }
                let radius = shape.bottom / REACH;
                let past = |at: f32, half: f32| (at.abs() - half + radius).max(0.0);
                let dx = past(x as f32 - 0.5 - cx, r.w as f32 / 2.0);
                let dy = past(y as f32 + 0.5 - cy, r.h as f32 / 2.0);
                let away = ((dx.hypot(dy) - radius) / reach).clamp(0.0, 1.0);
                let dark = depth * (1.0 - away) * (1.0 - away);
                *px += ((255 - *px) as f32 * dark) as u8;
            }
        }
    }

    /// Fade an opaque area towards another picture: some boxes on a plain colour.
    pub fn veil(&mut self, area: Rect, plain: Rgb, boxes: &[(Rect, Rgb)], share: f32) {
        if share <= 0.0 {
            return;
        }
        let r = area.intersect(&self.clip);
        for y in r.y..r.y + r.h {
            let boxed = boxes.iter().any(|(b, _)| y >= b.y && y < b.y + b.h);
            for x in r.x..r.x + r.w {
                let on = boxes
                    .iter()
                    .filter(|_| boxed)
                    .find(|(b, _)| x >= b.x && x < b.x + b.w && y >= b.y && y < b.y + b.h);
                let to = on.map_or(plain, |(_, c)| *c);
                let o = ((y * self.w + x) * 4) as usize;
                let px = &mut self.data[o..o + 3];
                let c = Rgb(px[2], px[1], px[0]).mix(to, share.min(1.0));
                px.copy_from_slice(&[c.2, c.1, c.0]);
            }
        }
    }

    fn scale(&mut self, area: Rect, by: impl Fn(i32, i32) -> f32) {
        let r = area.intersect(&self.clip);
        for y in r.y..r.y + r.h {
            for x in r.x..r.x + r.w {
                let o = ((y * self.w + x) * 4) as usize;
                let k = by(x, y);
                self.data[o..o + 4].iter_mut().for_each(|b| *b = (*b as f32 * k).round() as u8);
            }
        }
    }

    /// Blend an 8-bit coverage mask in a single colour.
    pub fn mask(&mut self, x: i32, y: i32, w: i32, h: i32, mask: &[u8], c: Rgb) {
        self.blit(Rect::new(x, y, w, h), |i| {
            let a = mask[i] as u32;
            let pm = |v: u8| (v as u32 * a / 255) as u8;
            [pm(c.2), pm(c.1), pm(c.0), a as u8]
        });
    }

    /// Blend a straight-alpha RGBA image, used for colour emoji.
    pub fn image(&mut self, x: i32, y: i32, w: i32, h: i32, rgba: &[u8]) {
        self.blit(Rect::new(x, y, w, h), |i| {
            let p = &rgba[i * 4..i * 4 + 4];
            let a = p[3] as u32;
            let pm = |v: u8| (v as u32 * a / 255) as u8;
            [pm(p[2]), pm(p[1]), pm(p[0]), p[3]]
        });
    }

    /// Put a picture of this kind on top, `w` pixels wide.
    pub fn lay(&mut self, x: i32, y: i32, w: i32, data: &[u8]) {
        let h = data.len() as i32 / 4 / w.max(1);
        self.blit(Rect::new(x, y, w, h), |i| [0, 1, 2, 3].map(|c| data[i * 4 + c]));
    }

    fn blit(&mut self, dst: Rect, src: impl Fn(usize) -> [u8; 4]) {
        let r = dst.intersect(&self.clip);
        for y in r.y..r.y + r.h {
            for x in r.x..r.x + r.w {
                let s = src(((y - dst.y) * dst.w + (x - dst.x)) as usize);
                if s[3] == 0 {
                    continue;
                }
                let o = ((y * self.w + x) * 4) as usize;
                let inv = 255 - s[3] as u32;
                for (d, s) in self.data[o..o + 4].iter_mut().zip(s) {
                    *d = (s as u32 + (*d as u32 * inv + 127) / 255).min(255) as u8;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drawing_outside_the_buffer_is_clipped() {
        let mut buf = vec![0; 4 * 4 * 4];
        let mut c = Canvas::new(&mut buf, 4, 4);
        c.fill(Rect::new(-10, -10, 100, 100), Rgb(1, 2, 3));
        c.mask(3, 3, 5, 5, &[255; 25], Rgb(9, 8, 7));
        c.mask(-3, -3, 2, 2, &[255; 4], Rgb(9, 8, 7));
        assert_eq!(&buf[..4], &[3, 2, 1, 255]);
        assert_eq!(&buf[60..], &[7, 8, 9, 255]);
    }

    fn alpha(shape: Rounded, size: i32) -> Vec<u8> {
        let mut buf = vec![0; (size * size * 4) as usize];
        let mut c = Canvas::new(&mut buf, size, size);
        c.fill(Rect::new(0, 0, size, size), Rgb(255, 255, 255));
        c.cut(&shape);
        buf.chunks(4).map(|p| p[3]).collect()
    }

    #[test]
    fn corners_are_symmetric_and_edges_stay_full() {
        let n = 60;
        let a = alpha(Rounded::new(Rect::new(0, 0, n, n), 14.0), n);
        let at = |x: i32, y: i32| a[(y * n + x) as usize];
        assert_eq!((at(0, 0), at(30, 0), at(0, 30), at(30, 30)), (0, 255, 255, 255));
        for i in 0..n {
            for j in 0..n {
                assert_eq!(at(i, j), at(n - 1 - i, j));
                assert_eq!(at(i, j), at(j, i));
            }
        }
        // On the diagonal it matches a circle of the same radius.
        let edge = (0..n).find(|&i| at(i, i) > 127).unwrap();
        assert!((3..=5).contains(&edge), "{edge}");
    }

    #[test]
    fn ears_meet_the_edge_and_the_box() {
        let (w, h, size) = (60, 30, 10);
        let (line, inside) = (Rgb(200, 0, 0), Rgb(0, 0, 90));
        let draw = |t: i32| {
            let mut buf = vec![0; (w * h * 4) as usize];
            let r = Rect::new(20, 0, 20, 30);
            let mut c = Canvas::new(&mut buf, w, h);
            c.fill(r, inside);
            c.ears(r, size, t, line, inside);
            move |x: i32, y: i32| {
                <[u8; 4]>::try_from(&buf[((y * w + x) * 4) as usize..][..4]).unwrap()
            }
        };
        let plain = draw(0);
        assert_eq!(plain(19, 0), [90, 0, 0, 255], "next to the box");
        assert!(plain(12, 0)[3] > 0 && plain(9, 0)[3] == 0, "{:?}", plain(12, 0));
        assert_eq!((plain(12, 8)[3], plain(19, size)[3]), (0, 0), "only a curve");
        for y in 0..h {
            for x in 0..w {
                assert_eq!(plain(x, y), plain(w - 1 - x, y), "{x} {y}");
            }
        }
        let lined = draw(2);
        assert_eq!(lined(21, 0), [90, 0, 0, 255], "no line across the way in");
        assert_eq!(lined(20, size - 1), [0, 0, 200, 255], "it goes on along the box");
        assert!((10..20).any(|x| lined(x, 1)[2] > 150), "and along the curve");
    }

    #[test]
    fn no_radius_means_square() {
        let a = alpha(Rounded::new(Rect::new(0, 0, 10, 10), 0.0), 10);
        assert!(a.iter().all(|v| *v == 255));
    }

    #[test]
    fn union_ignores_empty_rects() {
        let a = Rect::new(2, 2, 3, 3);
        assert_eq!(a.union(&Rect::default()), a);
        assert_eq!(a.union(&Rect::new(0, 0, 1, 1)), Rect::new(0, 0, 5, 5));
    }
}
