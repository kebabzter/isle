use std::{collections::HashMap, rc::Rc};

use cosmic_text::{
    Attrs, Buffer, Family, FontSystem, Metrics, Shaping, SwashCache, SwashContent, Weight,
};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use super::{canvas::Canvas, theme::Rgb};

/// Size of one character cell in pixels.
#[derive(Clone, Copy, Debug)]
pub struct Cell {
    pub w: i32,
    pub h: i32,
}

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
    size: f32,
    cell: Cell,
    cache: HashMap<(Box<str>, bool), Rc<Vec<Image>>>,
}

/// Nerd Font icons live in the private use areas.
fn is_icon(g: &str) -> bool {
    g.chars()
        .next()
        .is_some_and(|c| matches!(c, '\u{E000}'..='\u{F8FF}' | '\u{F0000}'..='\u{FFFFD}'))
}

/// Cells taken by a grapheme. Icons get two so they stay legible.
fn grapheme_cells(g: &str) -> usize {
    if is_icon(g) { 2 } else { g.width().min(2) }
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

/// Icons that take turns in the same place, by loudness.
const SPEAKERS: [&str; 4] = ["󰝟", "󰕿", "󰖀", "󰕾"];

impl Fonts {
    pub fn new(family: &str, icons: &str, size: f32) -> Self {
        let mut fonts = Fonts {
            system: FontSystem::new(),
            swash: SwashCache::new(),
            family: family.to_owned(),
            icons: icons.to_owned(),
            size,
            cell: Cell { w: 1, h: (size * 1.5).round() as i32 },
            cache: HashMap::new(),
        };
        let mut buf = fonts.shape("0", false);
        let advance = buf.layout_runs().next().and_then(|r| r.glyphs.first().map(|g| g.w));
        buf.set_redraw(false);
        fonts.cell.w = advance.unwrap_or(size * 0.6).round().max(1.0) as i32;
        fonts
    }

    pub fn cell(&self) -> Cell {
        self.cell
    }

    fn shape(&mut self, g: &str, bold: bool) -> Buffer {
        let (family, size) = if is_icon(g) {
            (self.icons.as_str(), self.size * 1.05)
        } else {
            (self.family.as_str(), self.size)
        };
        let weight = if bold { Weight::BOLD } else { Weight::NORMAL };
        let attrs = Attrs::new().family(Family::Name(family)).weight(weight);
        let mut buf = Buffer::new(&mut self.system, Metrics::new(size, self.cell.h as f32));
        buf.set_text(g, &attrs, Shaping::Advanced, None);
        buf.shape_until_scroll(&mut self.system, false);
        buf
    }

    fn glyph(&mut self, g: &str, bold: bool) -> Rc<Vec<Image>> {
        let key = (Box::from(g), bold);
        if let Some(hit) = self.cache.get(&key) {
            return hit.clone();
        }
        let buf = self.shape(g, bold);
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
        let width = grapheme_cells(g) as i32 * self.cell.w;
        let left = images.iter().map(|i| i.x).min().unwrap_or(0);
        let right = images.iter().map(|i| i.x + i.w).max().unwrap_or(0);
        if is_icon(g) || right > width + 1 {
            let shift = if SPEAKERS.contains(&g) {
                // Only the waves change with the volume, the speaker stays.
                (self.size / 5.0).round() as i32 - left
            } else {
                (width - (right - left)) / 2 - left
            };
            images.iter_mut().for_each(|i| i.x += shift);
        }
        let images = Rc::new(images);
        self.cache.insert(key, images.clone());
        images
    }

    /// Draw one grapheme with its cell's top left corner at `x`, `y`.
    pub fn draw(&mut self, canvas: &mut Canvas, x: i32, y: i32, g: &str, bold: bool, c: Rgb) {
        if g == " " {
            return;
        }
        for i in self.glyph(g, bold).iter() {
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
}
