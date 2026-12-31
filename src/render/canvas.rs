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

    /// A frame of the given thickness, drawn inside `r`.
    pub fn frame(&mut self, r: Rect, t: i32, c: Rgb) {
        self.fill(Rect::new(r.x, r.y, r.w, t), c);
        self.fill(Rect::new(r.x, r.y + r.h - t, r.w, t), c);
        self.fill(Rect::new(r.x, r.y, t, r.h), c);
        self.fill(Rect::new(r.x + r.w - t, r.y, t, r.h), c);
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

    #[test]
    fn union_ignores_empty_rects() {
        let a = Rect::new(2, 2, 3, 3);
        assert_eq!(a.union(&Rect::default()), a);
        assert_eq!(a.union(&Rect::new(0, 0, 1, 1)), Rect::new(0, 0, 5, 5));
    }
}
