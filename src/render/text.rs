use std::{collections::HashMap, process::Command, rc::Rc};

use cosmic_text::{
    Attrs, Buffer, Family, FontSystem, Metrics, Shaping, SwashCache, SwashContent, Weight, fontdb,
};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use super::{canvas::Canvas, icons, theme::Rgb};

/// The digits of Inter, for a clock. Made by `assets/clock.py`, and under the
/// licence in `assets/LICENSE-inter`.
const DIGITS: &[u8] = include_bytes!("../../assets/clock.ttf");
const DIGITS_FAMILY: &str = "isle clock";

/// Size of one character cell in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cell {
    pub w: i32,
    pub h: i32,
    /// How many pixels a length of 1 has on this monitor.
    pub scale: f32,
}

impl Cell {
    /// A length in pixels of this monitor.
    pub fn px(&self, length: i32) -> i32 {
        scaled(length, self.scale)
    }
}

/// A length in pixels. Nothing gets so thin that it is gone.
pub fn scaled(length: i32, scale: f32) -> i32 {
    let px = (length as f32 * scale).round() as i32;
    if length > 0 { px.max(1) } else { px }
}

/// Text, weight, size, and height of the cell.
type Key = (Box<str>, bool, u32, i32);

struct Image {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    colour: bool,
    data: Vec<u8>,
}

/// Rasterises text one grapheme at a time and places it on a fixed grid, the
/// way a terminal does.
pub struct Fonts {
    system: FontSystem,
    swash: SwashCache,
    family: String,
    icons: String,
    /// Size of the text on a monitor that is not scaled.
    base: f32,
    size: f32,
    cell: Cell,
    /// The cells of all scales so far.
    cells: Vec<Cell>,
    cache: HashMap<Key, Rc<Vec<Image>>>,
}

/// Icons live in the private use areas: those of Nerd Fonts, which programs put
/// into titles, and those of isle.
fn is_icon(g: &str) -> bool {
    icons::is_ours(g)
        || g.starts_with(|c| matches!(c, '\u{E000}'..='\u{F8FF}' | '\u{F0000}'..='\u{FFFFD}'))
}

/// Cells taken by a grapheme. Icons get two so they stay legible.
fn grapheme_cells(g: &str) -> usize {
    if is_icon(g) { 2 } else { g.width().min(2) }
}

/// The block elements, U+2580 to U+259F, as rectangles that fill their part of
/// the cell to the pixel. Fonts draw them with soft edges, which leaves seams
/// between neighbours.
fn blocks(g: &str, cell: Cell) -> Option<Vec<Image>> {
    /// From the highest bit: top left, top right, bottom left, bottom right.
    const QUARTERS: [u8; 10] =
        [0b0010, 0b0001, 0b1000, 0b1011, 0b1001, 0b1110, 0b1101, 0b0100, 0b0110, 0b0111];
    let mut chars = g.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else { return None };
    let n = c as i32 - 0x2580;
    // Left, top, right and bottom, in eighths of the cell.
    let parts = match n {
        0 => vec![[0, 0, 8, 4]],
        1..=8 => vec![[0, 8 - n, 8, 8]],
        9..=15 => vec![[0, 0, 16 - n, 8]],
        16 => vec![[4, 0, 8, 8]],
        17..=19 => vec![[0, 0, 8, 8]],
        20 => vec![[0, 0, 8, 1]],
        21 => vec![[7, 0, 8, 8]],
        22..=31 => {
            let all = [[0, 0, 4, 4], [4, 0, 8, 4], [0, 4, 4, 8], [4, 4, 8, 8]];
            let on = |at: &usize| QUARTERS[n as usize - 22] >> (3 - at) & 1 == 1;
            (0..4).filter(on).map(|at| all[at]).collect()
        }
        _ => return None,
    };
    // The three shades let some of what is below through.
    let ink = if (17..=19).contains(&n) { 64 * (n - 16) as u8 } else { 255 };
    let px = |eighths: i32, all: i32| (eighths * all + 4) / 8;
    let image = |[left, top, right, bottom]: [i32; 4]| {
        let (x, y) = (px(left, cell.w), px(top, cell.h));
        let (w, h) = (px(right, cell.w) - x, px(bottom, cell.h) - y);
        Image { x, y, w, h, colour: false, data: vec![ink; (w * h) as usize] }
    };
    Some(parts.into_iter().map(image).collect())
}

/// Cells taken by a string.
pub fn cells(s: &str) -> usize {
    s.graphemes(true).map(grapheme_cells).sum()
}

/// Graphemes with the cell each one starts at.
pub fn grid(s: &str) -> impl Iterator<Item = (usize, &str)> {
    s.graphemes(true).scan(0, |col, g| {
        let at = *col;
        *col += grapheme_cells(g);
        Some((at, g))
    })
}

/// Shorten to at most `max` cells, ending in an ellipsis when cut.
pub fn fit(s: &str, max: usize) -> String {
    if cells(s) <= max {
        return s.to_owned();
    }
    let mut out = String::new();
    for (at, g) in grid(s) {
        if at + grapheme_cells(g) + 1 > max {
            break;
        }
        out.push_str(g);
    }
    if max > 0 {
        out.truncate(out.trim_end().len());
        out.push('…');
    }
    out
}

/// Break into lines of at most `width` cells, between words where possible. If
/// there are more than `most` lines, the last one ends in an ellipsis.
pub fn wrap(s: &str, width: usize, most: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for paragraph in s.lines() {
        let mut line = String::new();
        for word in paragraph.split_whitespace() {
            let room = width.saturating_sub(cells(&line) + 1);
            if !line.is_empty() && cells(word) <= room {
                line.push(' ');
                line.push_str(word);
                continue;
            }
            if !line.is_empty() {
                lines.push(std::mem::take(&mut line));
            }
            // Longer than a line, such as an address.
            for g in word.graphemes(true) {
                if cells(&line) + grapheme_cells(g) > width.max(2) {
                    lines.push(std::mem::take(&mut line));
                }
                line.push_str(g);
            }
        }
        if !line.is_empty() {
            lines.push(line);
        }
        if lines.len() > most {
            break;
        }
    }
    if lines.len() > most {
        lines.truncate(most);
        if let Some(last) = lines.last_mut() {
            let cut = fit(last, width.saturating_sub(1));
            *last = if cut.ends_with('…') { cut } else { cut + "…" };
        }
    }
    lines
}

/// Shorten from the left, for paths where the end matters most.
pub fn fit_left(s: &str, max: usize) -> String {
    if cells(s) <= max {
        return s.to_owned();
    }
    let mut tail: Vec<&str> = Vec::new();
    let mut used = 1;
    for g in s.graphemes(true).rev() {
        used += grapheme_cells(g);
        if used > max {
            break;
        }
        tail.push(g);
    }
    let mut out = String::from("…");
    out.extend(tail.into_iter().rev());
    out
}

/// Shorten names to at most `max` cells each, so that they can still be told
/// apart. Those that would look the same leave out what they have in common at
/// the start: `main-1` and `main-2` become `…-1` and `…-2`.
pub fn apart(names: &[&str], max: usize) -> Vec<String> {
    let short: Vec<String> = names
        .iter()
        .map(|name| {
            let mut shown = fit(name, max);
            let mut same: Vec<&str> =
                names.iter().copied().filter(|n| fit(n, max) == shown).collect();
            let mut start = 0;
            // What is left of some may look the same once more.
            while let Some(common) = common_start(&same).filter(|end| *end > start) {
                start = common;
                shown = ending(name, start, max);
                same.retain(|n| ending(n, start, max) == shown);
            }
            shown
        })
        .collect();
    // `mail 1` and `chat 1` may both have become `…1`.
    let twice = |s: &String| s.starts_with('…') && short.iter().filter(|o| *o == s).count() > 1;
    let first = |(s, name): (&String, &&str)| {
        let first = name.graphemes(true).next().filter(|g| twice(s) && cells(g) + cells(s) <= max);
        format!("{}{s}", first.unwrap_or_default())
    };
    short.iter().zip(names).map(first).collect()
}

/// How many bytes several names have in common at the start.
fn common_start(names: &[&str]) -> Option<usize> {
    let (first, others) = names.split_first()?;
    let common = |other: &&str| -> usize {
        let pairs = first.graphemes(true).zip(other.graphemes(true));
        pairs.take_while(|(a, b)| a == b).map(|(a, _)| a.len()).sum()
    };
    others.iter().map(common).min()
}

/// A name without these bytes at the start, but with the whole words before its
/// end that fit as well.
fn ending(name: &str, start: usize, max: usize) -> String {
    let rest = name[start..].trim_start();
    if rest.is_empty() {
        return fit(name, max);
    }
    if cells(rest) >= max {
        return fit(rest, max);
    }
    let word = |at: &usize| {
        let sign = !name[*at..].starts_with(|c: char| c.is_alphanumeric() || c == ' ');
        (sign || name[..*at].ends_with(' ')) && cells(&name[*at..]) < max
    };
    let from = name.grapheme_indices(true).map(|(at, _)| at).filter(|at| (1..=start).contains(at));
    let from = from.into_iter().find(word);
    format!("…{}", from.map_or(rest, |at| &name[at..]))
}

/// Whether there is a font of this name.
pub fn is_installed(family: &str) -> bool {
    has(family, FontSystem::new().db())
}

fn has(family: &str, fonts: &fontdb::Database) -> bool {
    fonts.faces().any(|f| f.families.iter().any(|(name, _)| name == family))
}

/// This font, or else the one for terminals if it is not installed. In a font
/// that is not monospaced, nothing would fit its place.
fn installed(family: &str, fonts: &fontdb::Database) -> String {
    if has(family, fonts) {
        return family.into();
    }
    let asked = Command::new("fc-match").args(["-f", "%{family[0]}", "monospace"]).output();
    let asked = asked.ok().and_then(|o| String::from_utf8(o.stdout).ok()).filter(|n| has(n, fonts));
    let any = || fonts.faces().find(|f| f.monospaced).map(|f| f.families[0].0.clone());
    let other = asked.or_else(any).unwrap_or_else(|| family.into());
    eprintln!("isle: the font {family} is not installed, so this is {other}");
    other
}

impl Fonts {
    pub fn new(family: &str, icons: &str, size: f32) -> Self {
        let system = FontSystem::new();
        let family = installed(family, system.db());
        let mut fonts = Fonts {
            system,
            swash: SwashCache::new(),
            family,
            icons: icons.to_owned(),
            base: size,
            size,
            cell: Cell { w: 1, h: 1, scale: 0.0 },
            cells: Vec::new(),
            cache: HashMap::new(),
        };
        fonts.scale_to(1.0);
        fonts.system.db_mut().load_font_data(icons::FONT.to_vec());
        fonts.system.db_mut().load_font_data(DIGITS.to_vec());
        fonts
    }

    /// Go on with text for a monitor of this scale.
    pub fn scale_to(&mut self, scale: f32) {
        if self.cell.scale == scale {
            return;
        }
        let size = self.base * scale;
        self.size = size;
        if let Some(cell) = self.cells.iter().find(|c| c.scale == scale) {
            self.cell = *cell;
            return;
        }
        self.cell = Cell { w: 1, h: (size * 1.5).round() as i32, scale };
        let buf = self.shape("0", false, size);
        let advance = buf.layout_runs().next().and_then(|r| r.glyphs.first().map(|g| g.w));
        self.cell.w = advance.unwrap_or(size * 0.6).round().max(1.0) as i32;
        self.cells.push(self.cell);
    }

    pub fn cell(&self) -> Cell {
        self.cell
    }

    /// Side of the square that icons are drawn on. In whole pixels, as their
    /// lines are thin.
    fn icon_size(&self) -> f32 {
        (self.size * 1.2).round()
    }

    /// Font size of the time in the line.
    pub fn small(&self) -> f32 {
        (self.size * 0.8).round()
    }

    pub fn size(&self) -> f32 {
        self.size
    }

    /// Width of a digit at another size.
    pub fn digit(&self, size: f32) -> i32 {
        (self.cell.w as f32 * size / self.size).round() as i32
    }

    fn shape(&mut self, g: &str, bold: bool, size: f32) -> Buffer {
        let (family, size) = if icons::is_ours(g) {
            (icons::FAMILY, self.icon_size())
        } else if is_icon(g) {
            (self.icons.as_str(), size * 1.05)
        } else {
            (self.family.as_str(), size)
        };
        let weight = if bold && !icons::is_ours(g) { Weight::BOLD } else { Weight::NORMAL };
        let attrs = Attrs::new().family(Family::Name(family)).weight(weight);
        let mut buf = Buffer::new(&mut self.system, Metrics::new(size, self.cell.h as f32));
        buf.set_text(g, &attrs, Shaping::Advanced, None);
        buf.shape_until_scroll(&mut self.system, false);
        buf
    }

    fn glyph(&mut self, g: &str, bold: bool, size: f32) -> Rc<Vec<Image>> {
        let key = (Box::from(g), bold, size.to_bits(), self.cell.h);
        if let Some(hit) = self.cache.get(&key) {
            return hit.clone();
        }
        if let Some(images) = blocks(g, self.cell) {
            let images = Rc::new(images);
            self.cache.insert(key, images.clone());
            return images;
        }
        let buf = self.shape(g, bold, size);
        let mut images = Vec::new();
        for run in buf.layout_runs() {
            for glyph in run.glyphs {
                let p = glyph.physical((0.0, 0.0), 1.0);
                let Some(img) = self.swash.get_image_uncached(&mut self.system, p.cache_key) else {
                    continue;
                };
                let colour = match img.content {
                    SwashContent::Mask => false,
                    SwashContent::Color => true,
                    SwashContent::SubpixelMask => continue,
                };
                images.push(Image {
                    x: p.x + img.placement.left,
                    y: p.y + run.line_y.round() as i32 - img.placement.top,
                    w: img.placement.width as i32,
                    h: img.placement.height as i32,
                    colour,
                    data: img.data,
                });
            }
        }
        // Centre what does not follow the cell grid: icons and fallback glyphs.
        let width = grapheme_cells(g) as i32 * self.digit(size);
        let left = images.iter().map(|i| i.x).min().unwrap_or(0);
        let right = images.iter().map(|i| i.x + i.w).max().unwrap_or(0);
        if is_icon(g) || right > width + 1 {
            let shift = if icons::is_ours(g) {
                // All are drawn on the same square. So what they have in common
                // stays in place when one turns into another.
                (width - self.icon_size() as i32) / 2
            } else {
                (width - (right - left)) / 2 - left
            };
            images.iter_mut().for_each(|i| i.x += shift);
        }
        if icons::is_ours(g) {
            // The middle of the square belongs beside the middle of the digits.
            let base = buf.layout_runs().next().map_or(0.0, |r| r.line_y.round());
            let middle = base - self.icon_size() * icons::MIDDLE;
            let digit = self
                .glyph("0", false, size)
                .first()
                .map_or(middle, |d| d.y as f32 + d.h as f32 / 2.0);
            let shift = (digit - middle).round() as i32;
            images.iter_mut().for_each(|i| i.y += shift);
        }
        let images = Rc::new(images);
        self.cache.insert(key, images.clone());
        images
    }

    /// The middle of bold digits, from the top of their cell.
    pub fn middle(&mut self, size: f32) -> f32 {
        self.glyph("0", true, size).first().map_or(0.0, |d| d.y as f32 + d.h as f32 / 2.0)
    }

    /// Draw a time at some size, with its middle at this height and each
    /// character where `at` says.
    pub fn time(
        &mut self,
        canvas: &mut Canvas,
        text: &str,
        size: f32,
        at: impl Fn(usize) -> i32,
        middle: f32,
        c: Rgb,
    ) {
        self.time_through(canvas, text, size, at, middle, (c, 1.0));
    }

    /// The same, where some of what is below shows through.
    pub fn time_through(
        &mut self,
        canvas: &mut Canvas,
        text: &str,
        size: f32,
        at: impl Fn(usize) -> i32,
        middle: f32,
        (c, share): (Rgb, f32),
    ) {
        let y = (middle - self.middle(size)).round() as i32;
        for (i, g) in text.graphemes(true).enumerate() {
            for image in self.glyph(g, true, size).iter() {
                let (x, y) = (at(i) + image.x, y + image.y);
                if share < 1.0 {
                    let thin = |a: &u8| (*a as f32 * share).round() as u8;
                    let data: Vec<u8> = image.data.iter().map(thin).collect();
                    canvas.mask(x, y, image.w, image.h, &data, c);
                } else {
                    canvas.mask(x, y, image.w, image.h, &image.data, c);
                }
            }
        }
    }

    /// A digit or a colon in the font that is only for the clock.
    fn clean(&mut self, c: char, size: f32) -> Buffer {
        let attrs = Attrs::new().family(Family::Name(DIGITS_FAMILY));
        let mut buf = Buffer::new(&mut self.system, Metrics::new(size, size));
        buf.set_text(c.encode_utf8(&mut [0; 4]), &attrs, Shaping::Advanced, None);
        buf.shape_until_scroll(&mut self.system, false);
        buf
    }

    /// Its width, as a share of the size.
    pub fn clean_width(&mut self, c: char) -> f32 {
        const SIZE: f32 = 100.0;
        let buf = self.clean(c, SIZE);
        buf.layout_runs().map(|run| run.line_w).sum::<f32>() / SIZE
    }

    /// Draw it from this point on the baseline, which may be between two pixels.
    pub fn draw_clean(
        &mut self,
        canvas: &mut Canvas,
        ch: char,
        size: f32,
        (x, y): (f32, f32),
        (c, share): (Rgb, f32),
    ) {
        let buf = self.clean(ch, size);
        for glyph in buf.layout_runs().flat_map(|run| run.glyphs) {
            let p = glyph.physical((x, y), 1.0);
            let Some(image) = self.swash.get_image_uncached(&mut self.system, p.cache_key) else {
                continue;
            };
            let thin = |a: &u8| (*a as f32 * share).round() as u8;
            let data: Vec<u8> = image.data.iter().map(thin).collect();
            let at = image.placement;
            let (w, h) = (at.width as i32, at.height as i32);
            canvas.mask(p.x + at.left, p.y - at.top, w, h, &data, c);
        }
    }

    /// Draw one grapheme with its cell's top left corner at `x`, `y`.
    pub fn draw(&mut self, canvas: &mut Canvas, x: i32, y: i32, g: &str, bold: bool, c: Rgb) {
        if g == " " {
            return;
        }
        for i in self.glyph(g, bold, self.size).iter() {
            if i.colour {
                canvas.image(x + i.x, y + i.y, i.w, i.h, &i.data);
            } else {
                canvas.mask(x + i.x, y + i.y, i.w, i.h, &i.data, c);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measures_in_cells() {
        assert_eq!(cells("abc"), 3);
        assert_eq!(cells("Здравей"), 7);
        assert_eq!(cells("日本"), 4);
        assert_eq!(cells("e\u{301}"), 1);
        assert_eq!(cells("\u{f028}"), 2);
        assert_eq!(cells(icons::BELL), 2);
        assert!(icons::is_ours(icons::CROSS) && !icons::is_ours("\u{10001c}"));
    }

    #[test]
    fn wraps_between_words() {
        assert_eq!(wrap("one two three", 7, 9), ["one two", "three"]);
        assert_eq!(wrap("one\ntwo", 7, 9), ["one", "two"]);
        assert_eq!(wrap("a https://example.org b", 8, 9), ["a", "https://", "example.", "org b"]);
        assert_eq!(wrap("one two three four", 7, 2), ["one two", "three…"]);
        assert_eq!(wrap("one two 1234567 x", 7, 3), ["one two", "1234567", "x"]);
        assert_eq!(wrap("one two 1234567 x", 7, 2), ["one two", "12345…"]);
        assert_eq!(wrap("日本語日本語", 5, 9), ["日本", "語日", "本語"]);
        assert_eq!(wrap("", 7, 2), Vec::<String>::new());
        for width in 1..20 {
            for most in 1..4 {
                let lines = wrap("日本語 mixed Текст https://example.org/a/b", width, most);
                assert!(lines.len() <= most);
                assert!(lines.iter().all(|l| cells(l) <= width.max(2)), "{width}: {lines:?}");
            }
        }
    }

    #[test]
    fn short_names_can_be_told_apart() {
        let short = |names: &[&str]| apart(names, 4);
        assert_eq!(short(&["1", "web", "mail", "music"]), ["1", "web", "mail", "mus…"]);
        assert_eq!(short(&["main-1", "main-2", "chat"]), ["…-1", "…-2", "chat"]);
        assert_eq!(short(&["mail 1", "mail 9", "mail 10", "mail 11"]), ["…1", "…9", "…10", "…11"]);
        // One is the start of the others.
        assert_eq!(short(&["mailbox", "mailbox 2"]), ["mai…", "…2"]);
        assert_eq!(short(&["project-alpha", "project-beta"]), ["alp…", "beta"]);
        // Some are alike for longer than others.
        let three = ["web-client-1", "web-client-2", "web-server"];
        assert_eq!(short(&three), ["…-1", "…-2", "ser…"]);
        let groups = ["mail 1", "mail 2", "chat 1", "chat 2"];
        assert_eq!(short(&groups), ["m…1", "m…2", "c…1", "c…2"]);
        assert_eq!(short(&["пощата-1", "пощата-2"]), ["…-1", "…-2"]);
        // With more room, there is more of them.
        let long = ["HDA NVidia HDMI 1", "HDA NVidia HDMI 2", "Scarlett Solo USB"];
        assert_eq!(apart(&long, 14), ["…NVidia HDMI 1", "…NVidia HDMI 2", "Scarlett Solo…"]);
        assert_eq!(apart(&long, 20), long);
        // Nothing helps against these, and nothing breaks.
        assert_eq!(short(&["mailbox", "mailbox"]), ["mai…", "mai…"]);
        for max in 0..8 {
            assert!(apart(&groups, max).iter().all(|s| cells(s) <= max), "{max}");
        }
    }

    #[test]
    fn shortens_to_fit() {
        assert_eq!(fit("short", 10), "short");
        assert_eq!(fit("a longer title", 8), "a longe…");
        assert_eq!(fit("a longer title", 3), "a…");
        assert_eq!(fit("日本語", 4), "日…");
        assert_eq!(fit("abc", 0), "");
        assert_eq!(fit_left("~/Documents/uni/year-1", 8), "…/year-1");
        for n in 1..12 {
            assert!(cells(&fit("日本語 mixed Текст", n)) <= n);
            assert!(cells(&fit_left("日本語 mixed Текст", n)) <= n);
        }
    }

    #[test]
    fn every_icon_is_drawn_inside_its_cells() {
        for size in [8.0, 15.0, 22.0, 40.0] {
            let mut fonts = Fonts::new("no such font", "no such font", size);
            let (width, height) = (fonts.cell.w * 2, fonts.cell.h);
            let mut seen = Vec::new();
            for c in icons::ALL {
                let images = fonts.glyph(&c.to_string(), false, size);
                assert_eq!(images.len(), 1, "{c:?} at {size}");
                let i = &images[0];
                assert!(i.data.iter().any(|a| *a > 100), "{c:?} at {size} is empty");
                assert!(i.x >= -1 && i.x + i.w <= width + 1, "{c:?} at {size}");
                assert!(i.y >= 0 && i.y + i.h <= height, "{c:?} at {size}");
                assert!(!seen.contains(&i.data), "{c:?} at {size} is there twice");
                seen.push(i.data.clone());
            }
        }
    }

    #[test]
    fn blocks_join_without_a_seam() {
        let mut fonts = Fonts::new("no such font", "no such font", 15.0);
        for scale in [1.0, 1.25, 1.5, 2.0] {
            fonts.scale_to(scale);
            let Cell { w, h, .. } = fonts.cell();
            let mut drawn = |all: &str| {
                let mut data = vec![0; (w * h * 4) as usize];
                let mut canvas = Canvas::new(&mut data, w, h);
                for g in all.graphemes(true) {
                    fonts.draw(&mut canvas, 0, 0, g, false, Rgb(255, 255, 255));
                }
                data.chunks_exact(4).map(|p| p[0]).collect::<Vec<_>>()
            };
            let full = |ink: &[u8]| ink.iter().all(|v| *v == 255);
            // These fill the cell together, and no one of them does it alone.
            for pair in ["▀▄", "▌▐", "▖▜", "▗▛", "▘▟", "▝▙", "▚▞"] {
                assert!(full(&drawn(pair)), "{pair} at {scale}");
                assert!(pair.graphemes(true).all(|g| !full(&drawn(g))), "{pair} at {scale}");
            }
            assert!(full(&drawn("█")));
            // Each step is a little more.
            for steps in ["▁▂▃▄▅▆▇█", "▏▎▍▌▋▊▉█", "▔▀█", "▕▐█", "░▒▓█"]
            {
                let ink = steps
                    .graphemes(true)
                    .map(|g| drawn(g).iter().map(|v| u32::from(*v)).sum::<u32>());
                assert!(ink.collect::<Vec<_>>().is_sorted_by(|a, b| a < b), "{steps} at {scale}");
            }
            // A bar is as wide as its cell, and stands on the next row.
            let low = drawn("▁");
            assert!(full(&low[low.len() - w as usize..]), "at {scale}");
        }
    }

    /// Left and right edge, and top and bottom edge.
    fn ink(fonts: &mut Fonts, g: &str) -> (i32, i32, i32, i32) {
        let size = fonts.size();
        let i = &fonts.glyph(g, false, size)[0];
        (i.x, i.x + i.w, i.y, i.y + i.h)
    }

    #[test]
    fn icons_that_take_turns_share_a_place() {
        for size in [12.0, 15.0, 22.0, 40.0] {
            let mut fonts = Fonts::new("no such font", "no such font", size);
            let twice = icons::WIFI.map(|g| ink(&mut fonts, g)).map(|(l, r, ..)| l + r);
            assert!(twice.iter().all(|m| (m - twice[2]).abs() <= 2), "{twice:?} at {size}");
            let left = icons::SPEAKER.map(|g| ink(&mut fonts, g).0);
            assert!(left.iter().all(|l| *l == left[0]), "{left:?} at {size}");
            assert_eq!(ink(&mut fonts, icons::BELL).0, ink(&mut fonts, icons::BELL_OFF).0);
        }
    }

    #[test]
    fn icons_sit_beside_the_middle_of_the_digits() {
        for size in [12.0, 15.0, 22.0, 40.0] {
            let mut fonts = Fonts::new("no such font", "no such font", size);
            let (.., top, bottom) = ink(&mut fonts, "0");
            for g in [icons::BATTERY[0], icons::PAUSE, icons::GLOBE] {
                let (.., t, b) = ink(&mut fonts, g);
                assert!((t + b - top - bottom).abs() <= 2, "{g:?} at {size}");
            }
        }
    }
}
