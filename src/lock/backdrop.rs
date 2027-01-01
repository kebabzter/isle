//! The picture behind the lock screen: the wallpaper, blurred.

use std::{
    collections::hash_map::DefaultHasher,
    fs::{self, File},
    hash::{Hash, Hasher},
    io::{BufReader, Read},
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context, Result, bail};
use zune_jpeg::{
    JpegDecoder,
    zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions},
};

use crate::{config, render::Rgb};

/// Width of the blurred picture. There is nothing in it that needs more.
const WIDE: usize = 640;
/// Each pass averages this many pixels to either side. Three passes are close
/// to a Gaussian.
const RADIUS: usize = 3;
/// How bright the picture may be on average, so that the clock stays readable.
/// In a light theme the clock is dark, and this is the distance from white.
const BRIGHTEST: f32 = 70.0;
/// Changes when the pictures on disk are made in another way.
const VERSION: u32 = 1;

/// A blurred picture, much smaller than the screen. Blue, green and red of each
/// pixel, in 256ths of a step, as steps would show in dark areas.
#[derive(Clone, Debug, PartialEq)]
pub struct Small {
    w: usize,
    h: usize,
    px: Vec<u16>,
}

/// The wallpapers that hyprpaper shows, by monitor.
pub fn wallpapers() -> Vec<(String, PathBuf)> {
    let list = Command::new("hyprctl").args(["hyprpaper", "listactive"]).output();
    list.map_or(Vec::new(), |list| active(&String::from_utf8_lossy(&list.stdout)))
}

fn active(list: &str) -> Vec<(String, PathBuf)> {
    let split = |line: &str| {
        let (name, path) = line.split_once(": ").or_else(|| line.split_once(" = "))?;
        path.starts_with('/').then(|| (name.trim().to_owned(), PathBuf::from(path.trim())))
    };
    list.lines().filter_map(split).collect()
}

/// Blur a picture, or take the result of the last time.
pub fn blurred(path: &Path) -> Result<Small> {
    let info = fs::metadata(path).with_context(|| format!("no picture at {}", path.display()))?;
    let mut hash = DefaultHasher::new();
    (VERSION, path, info.len(), info.modified().ok()).hash(&mut hash);
    let cache = config::cache_dir().join(format!("{:016x}.blur", hash.finish()));
    if let Some(small) = fs::read(&cache).ok().and_then(|bytes| Small::from_bytes(&bytes)) {
        return Ok(small);
    }
    let (w, h, rgb) = decode(path).with_context(|| format!("cannot read {}", path.display()))?;
    let mut small = shrink(w, h, &rgb);
    small.blur();
    // Without it, it takes longer the next time.
    let _ = small.keep(&cache);
    Ok(small)
}

/// Width, height, and red, green and blue of each pixel.
fn decode(path: &Path) -> Result<(usize, usize, Vec<u8>)> {
    let mut start = Vec::new();
    File::open(path)?.take(8).read_to_end(&mut start)?;
    // The name of the file does not always say what is in it.
    if start.starts_with(&[0xFF, 0xD8]) {
        let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGB);
        let mut jpeg = JpegDecoder::new_with_options(ZCursor::new(fs::read(path)?), options);
        let rgb = jpeg.decode()?;
        let (w, h) = jpeg.dimensions().context("no size")?;
        return Ok((w, h, rgb));
    }
    if !start.starts_with(b"\x89PNG") {
        bail!("only PNG and JPEG work");
    }
    let mut png = png::Decoder::new(BufReader::new(File::open(path)?));
    png.set_transformations(png::Transformations::normalize_to_color8());
    let mut png = png.read_info()?;
    let mut data = vec![0; png.output_buffer_size().context("too large")?];
    let info = png.next_frame(&mut data)?;
    data.truncate(info.buffer_size());
    let each = info.color_type.samples();
    // Grey has one value, and what is see-through has one more.
    let rgb = match each {
        3 => data,
        _ => data
            .chunks_exact(each)
            .flat_map(|p| if each == 4 { [p[0], p[1], p[2]] } else { [p[0]; 3] })
            .collect(),
    };
    Ok((info.width as usize, info.height as usize, rgb))
}

/// Average blocks of pixels.
fn shrink(w: usize, h: usize, rgb: &[u8]) -> Small {
    let to_w = w.clamp(1, WIDE);
    let to_h = (h * to_w / w.max(1)).max(1);
    let mut px = Vec::with_capacity(to_w * to_h * 3);
    for y in 0..to_h {
        let rows = y * h / to_h..((y + 1) * h / to_h).max(y * h / to_h + 1);
        for x in 0..to_w {
            let cols = x * w / to_w..((x + 1) * w / to_w).max(x * w / to_w + 1);
            let mut sum = [0u32; 3];
            for row in rows.clone() {
                for p in rgb[(row * w + cols.start) * 3..(row * w + cols.end) * 3].chunks_exact(3) {
                    sum.iter_mut().zip(p).for_each(|(s, v)| *s += u32::from(*v));
                }
            }
            let count = (rows.len() * cols.len()) as u32;
            px.extend(sum.iter().rev().map(|s| (s * 256 / count) as u16));
        }
    }
    Small { w: to_w, h: to_h, px }
}

impl Small {
    fn blur(&mut self) {
        let (w, h) = (self.w, self.h);
        for _ in 0..3 {
            (0..h).for_each(|y| self.average(y * w, 1, w));
            (0..w).for_each(|x| self.average(x, w, h));
        }
    }

    /// Average a row or a column of `count` pixels, where the next one is `step`
    /// further.
    fn average(&mut self, start: usize, step: usize, count: usize) {
        for channel in 0..3 {
            let at = |i: usize| (start + i.min(count - 1) * step) * 3 + channel;
            let old: Vec<u32> = (0..count).map(|i| self.px[at(i)].into()).collect();
            let near = |i: isize| old[i.clamp(0, count as isize - 1) as usize];
            let r = RADIUS as isize;
            let mut sum: u32 = (-r..=r).map(near).sum();
            for i in 0..count {
                self.px[at(i)] = (sum / (2 * r as u32 + 1)) as u16;
                sum = sum + near(i as isize + r + 1) - near(i as isize - r);
            }
        }
    }

    fn from_bytes(bytes: &[u8]) -> Option<Small> {
        let (size, px) = bytes.split_at_checked(8)?;
        let part = |at: usize| Some(u32::from_le_bytes(size[at..at + 4].try_into().ok()?) as usize);
        let (w, h) = (part(0)?, part(4)?);
        let fits =
            (1..=WIDE).contains(&w) && h > 0 && w.checked_mul(h)?.checked_mul(6)? == px.len();
        let px = px.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]]));
        fits.then(|| Small { w, h, px: px.collect() })
    }

    /// Save it, and drop the ones of old wallpapers.
    fn keep(&self, path: &Path) -> Result<()> {
        let dir = path.parent().context("no folder")?;
        fs::create_dir_all(dir)?;
        let old = fs::read_dir(dir)?.flatten().map(|f| f.path());
        let old = old.filter(|p| p.extension().is_some_and(|e| e == "blur"));
        let mut old: Vec<_> =
            old.map(|p| (fs::metadata(&p).and_then(|m| m.modified()).ok(), p)).collect();
        old.sort();
        for (_, path) in old.iter().rev().skip(7) {
            let _ = fs::remove_file(path);
        }
        let size = [self.w as u32, self.h as u32].into_iter().flat_map(u32::to_le_bytes);
        let bytes: Vec<u8> = size.chain(self.px.iter().flat_map(|v| v.to_le_bytes())).collect();
        let new = path.with_extension("new");
        fs::write(&new, bytes)?;
        Ok(fs::rename(new, path)?)
    }

    /// Cover a screen with it, toned towards black or white. The result has four
    /// bytes for each pixel, in the order of `wl_shm`.
    pub fn cover(&self, w: usize, h: usize, light: bool) -> Vec<u8> {
        let scale = (w as f32 / self.w as f32).max(h as f32 / self.h as f32);
        let end: u32 = if light { 255 * 256 } else { 0 };
        let mean = self.px.iter().map(|v| u64::from(end.abs_diff((*v).into()))).sum::<u64>() as f32
            / (self.px.len() * 256) as f32;
        let dim = ((BRIGHTEST / mean.max(1.0)).min(1.0) * 256.0) as u32;
        // For each pixel the one before it in the small picture, and how far it
        // is on the way to the next.
        let places = |count: usize, from: usize| -> Vec<(usize, usize, u32)> {
            let place = |i: usize| {
                let at = (i as f32 + 0.5 - count as f32 / 2.0) / scale + from as f32 / 2.0 - 0.5;
                let at = at.clamp(0.0, (from - 1) as f32);
                let first = at as usize;
                (first, (first + 1).min(from - 1), ((at - first as f32) * 256.0) as u32)
            };
            (0..count).map(place).collect()
        };
        let (cols, rows) = (places(w, self.w), places(h, self.h));
        let mut out = vec![255; w * h * 4];
        let mut line = vec![0u32; self.w * 3];
        for (y, (above, below, part)) in rows.iter().enumerate() {
            let row = |at: usize| &self.px[at * self.w * 3..(at + 1) * self.w * 3];
            for ((to, a), b) in line.iter_mut().zip(row(*above)).zip(row(*below)) {
                let mixed = (u32::from(*a) * (256 - part) + u32::from(*b) * part) >> 8;
                *to = end.abs_diff((end.abs_diff(mixed) * dim) >> 8);
            }
            let px = out[y * w * 4..(y + 1) * w * 4].chunks_exact_mut(4);
            for (x, (px, (left, right, part))) in px.zip(&cols).enumerate() {
                // Mixing neighbouring steps hides the edges between them.
                let noise = u32::from(DITHER[y % 4][x % 4]) * 16 + 8;
                for c in 0..3 {
                    let v = line[left * 3 + c] * (256 - part) + line[right * 3 + c] * part;
                    px[c] = (((v >> 8) + noise) >> 8).min(255) as u8;
                }
            }
        }
        out
    }
}

const DITHER: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];

/// For when there is no wallpaper to be had.
pub fn plain(w: usize, h: usize, c: Rgb) -> Vec<u8> {
    [c.2, c.1, c.0, 255].repeat(w * h)
}

/// Fade from one picture to another. `share` of the second one is from 0 to 256.
pub fn fade(out: &mut [u8], from: &[u8], to: &[u8], share: u32) {
    let (b, a) = (share.min(256) as u16, 256 - share.min(256) as u16);
    for ((out, from), to) in out.iter_mut().zip(from).zip(to) {
        *out = ((u16::from(*from) * a + u16::from(*to) * b) >> 8) as u8;
    }
}

/// Make a picture see-through. 256 is not at all.
pub fn thin(out: &mut [u8], share: u32) {
    let share = share.min(256) as u16;
    out.iter_mut().for_each(|v| *v = ((u16::from(*v) * share) >> 8) as u8);
}

/// Put something on top that comes out of `back`, of which `share` is left. It
/// hides what is below from the start.
pub fn uncover(out: &mut [u8], top: &[u8], back: &[u8], share: u32) {
    let share = share.min(256);
    let px = out.chunks_exact_mut(4).zip(top.chunks_exact(4)).zip(back.chunks_exact(4));
    for ((out, top), back) in px.filter(|((_, top), _)| top[3] > 0) {
        let alpha = u32::from(top[3]);
        for c in 0..4 {
            // `top` is premultiplied, and `back` is not see-through.
            let new =
                (u32::from(top[c]) * (256 - share) + u32::from(back[c]) * alpha / 255 * share) >> 8;
            out[c] = (new + u32::from(out[c]) * (255 - alpha) / 255).min(255) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_wallpaper_of_each_monitor() {
        let list = active("eDP-1: /a b/c.png\nHDMI-A-1 = /d.jpg\nerror: no such thing\n\n");
        assert_eq!(
            list,
            [("eDP-1".into(), "/a b/c.png".into()), ("HDMI-A-1".into(), "/d.jpg".into())]
        );
    }

    #[test]
    fn blurring_keeps_the_brightness() {
        // Left half black, right half grey.
        let (w, h) = (1000, 300);
        let rgb: Vec<u8> =
            (0..w * h * 3).map(|i| if i / 3 % w < w / 2 { 0 } else { 120 }).collect();
        let mut small = shrink(w, h, &rgb);
        assert_eq!((small.w, small.h, small.px.len()), (640, 192, 640 * 192 * 3));
        let sum = |s: &Small| s.px.iter().map(|v| u64::from(*v)).sum::<u64>() as f64;
        let before = sum(&small);
        small.blur();
        assert!((sum(&small) / before - 1.0).abs() < 0.01);
        let at = |x: usize| small.px[(100 * 640 + x) * 3] / 256;
        assert!(at(300) == 0 && (50..70).contains(&at(320)) && at(340) >= 119, "{}", at(320));
        let bytes: Vec<u8> = [640u32, 192]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .chain(small.px.iter().flat_map(|v| v.to_le_bytes()))
            .collect();
        assert_eq!(Small::from_bytes(&bytes).as_ref(), Some(&small));
        assert_eq!(Small::from_bytes(&bytes[..bytes.len() - 1]), None);
        assert_eq!(Small::from_bytes(&[]), None);
    }

    #[test]
    fn covers_any_screen() {
        let small = shrink(64, 36, &[30u8, 20, 10].repeat(64 * 36));
        for (w, h) in [(1920, 1200), (1080, 1920), (1, 1), (640, 360)] {
            let all = small.cover(w, h, false);
            assert_eq!(all.len(), w * h * 4);
            assert!(all.chunks_exact(4).all(|p| p == [10, 20, 30, 255]));
        }
    }

    #[test]
    fn the_clock_can_be_read_on_any_picture() {
        let plain = |v: u8, light| shrink(64, 36, &[v; 64 * 36 * 3]).cover(10, 10, light);
        for v in [0, 60, 128, 200, 255] {
            let (dark, light) = (plain(v, false), plain(v, true));
            assert!(dark[..3].iter().all(|v| *v < 75), "{v}: {:?}", &dark[..4]);
            assert!(light[..3].iter().all(|v| *v > 180), "{v}: {:?}", &light[..4]);
        }
        // Nothing changes where it is not needed.
        assert_eq!(plain(60, false)[..4], [60, 60, 60, 255]);
        assert_eq!(plain(200, true)[..4], [200, 200, 200, 255]);
    }

    #[test]
    fn fades_from_one_to_the_other() {
        let (a, b) = ([0u8, 100, 255, 255], [255u8, 100, 0, 255]);
        let mut out = [0; 4];
        fade(&mut out, &a, &b, 0);
        assert_eq!(out, a);
        fade(&mut out, &a, &b, 128);
        assert_eq!(out, [127, 100, 127, 255]);
        fade(&mut out, &a, &b, 300);
        assert_eq!(out, b);
        // Half of a grey line over white, on a picture that is almost gone.
        let mut out = [10, 10, 10, 10, 10, 10, 10, 10];
        let (line, white) = ([100, 100, 100, 255, 0, 0, 0, 0], [255; 8]);
        uncover(&mut out, &line, &white, 128);
        assert_eq!(out, [177, 177, 177, 255, 10, 10, 10, 10]);
        let mut out = b;
        thin(&mut out, 0);
        assert_eq!(out, [0; 4]);
    }
}
