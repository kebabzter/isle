use std::{cell::RefCell, collections::HashMap, process::Command, rc::Rc};

use cosmic_text::{
    Attrs, Buffer, CacheKey, Family, FeatureTag, FontFeatures, FontSystem, LayoutGlyph, Metrics,
    Shaping, SwashCache, SwashContent, Weight, fontdb,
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

/// One character, or a few that the font draws as one, in a text.
pub struct Mark {
    /// The bytes of the text that it stands for.
    from: usize,
    to: usize,
    /// Pixels from the start of the text, and how many it takes up.
    pub at: f32,
    pub wide: f32,
    /// What the font made of it. Without that, it has cells of its own.
    glyph: Option<LayoutGlyph>,
}

/// A text with the place of each character.
#[derive(Default)]
pub struct Run {
    pub marks: Vec<Mark>,
    pub wide: f32,
}

/// Sets text in a font whose characters are not all as wide. Everything around
/// the text is still measured in cells, of which a letter takes less than one.
struct Setter {
    system: FontSystem,
    family: String,
    /// Whether the font is such a one. If not, the grid is all there is.
    free: bool,
    /// Of plain text and of what stands out.
    weights: (Weight, Weight),
    /// Size of the text that is not scaled, and width of a cell there.
    base: f32,
    cell: f32,
    /// What was set lately.
    runs: HashMap<(Box<str>, bool, u32), Rc<Run>>,
}

/// Width of a cell as a share of the size, in such a font.
const SHARE: f32 = 0.6;
/// How many texts to remember.
const LATELY: usize = 600;

thread_local! {
    /// What `wide` and the like go by: the font that is drawn on this thread.
    static SETTER: RefCell<Option<Rc<RefCell<Setter>>>> = const { RefCell::new(None) };
}

/// The parts of a text, and whether each one is a number or a time.
fn numbers(text: &str) -> Vec<(&str, bool)> {
    let bytes = text.as_bytes();
    let digit = |at: usize| bytes.get(at).is_some_and(u8::is_ascii_digit);
    let number = |at: usize| digit(at) || (bytes[at] == b':' && at > 0 && digit(at - 1));
    let (mut parts, mut from) = (Vec::new(), 0);
    for at in 1..=bytes.len() {
        if at == bytes.len() || number(at) != number(from) {
            parts.push((&text[from..at], number(from)));
            from = at;
        }
    }
    parts
}

impl Setter {
    /// The glyphs of a text without icons, and their width.
    fn glyphs(&mut self, text: &str, bold: bool, size: f32) -> (Vec<LayoutGlyph>, f32) {
        let weight = if bold { self.weights.1 } else { self.weights.0 };
        let attrs = Attrs::new().family(Family::Name(&self.family)).weight(weight);
        // Digits that are all as wide, or a clock would never stand still. Some
        // fonts stretch hyphens as well, so the rest stays as it is.
        let mut even = FontFeatures::new();
        even.enable(FeatureTag::new(b"tnum"));
        let even = attrs.clone().font_features(even);
        let spans = numbers(text)
            .into_iter()
            .map(|(part, number)| (part, if number { even.clone() } else { attrs.clone() }));
        let mut buf = Buffer::new(&mut self.system, Metrics::new(size, size * 1.5));
        buf.set_rich_text(spans, &attrs, Shaping::Advanced, None);
        buf.shape_until_scroll(&mut self.system, false);
        let mut runs = buf.layout_runs();
        runs.next().map_or((Vec::new(), 0.0), |run| (run.glyphs.to_vec(), run.line_w))
    }

    fn run(&mut self, text: &str, bold: bool, size: f32) -> Rc<Run> {
        let key = (Box::from(text), bold, size.to_bits());
        if let Some(hit) = self.runs.get(&key) {
            return hit.clone();
        }
        let run = Rc::new(self.set(text, bold, size));
        if self.runs.len() >= LATELY {
            self.runs.clear();
        }
        self.runs.insert(key, run.clone());
        run
    }

    fn set(&mut self, text: &str, bold: bool, size: f32) -> Run {
        let cell = size * self.cell / self.base;
        let mut run = Run::default();
        // Spaces on both sides are the padding of a chip, and those before a
        // number stand for digits.
        let bare = text.trim_start_matches(' ');
        let before = text.len() - bare.len();
        let padded = before > 0 && text.ends_with(' ') && !bare.is_empty();
        let digits = bare.starts_with(|c: char| c.is_ascii_digit());
        let space = match () {
            _ if before == 0 => 0.0,
            _ if padded => cell,
            _ if digits => self.glyphs("0", bold, size).1,
            _ => self.glyphs(" ", bold, size).1,
        };
        for from in 0..before {
            run.push(from, from + 1, space, None);
        }
        let end = if padded { text.trim_end_matches(' ').len() } else { text.len() };
        let mut from = before;
        for (at, g) in text[..end].grapheme_indices(true).filter(|(at, _)| *at >= before) {
            if !is_icon(g) && !is_block(g) {
                continue;
            }
            self.add(&mut run, text, (from, at), bold, size);
            from = at + g.len();
            run.push(at, from, grapheme_cells(g) as f32 * cell, None);
        }
        self.add(&mut run, text, (from, end), bold, size);
        for from in end..text.len() {
            run.push(from, from + 1, cell, None);
        }
        run
    }

    /// Set a part of a text without icons.
    fn add(
        &mut self,
        run: &mut Run,
        text: &str,
        (from, to): (usize, usize),
        bold: bool,
        size: f32,
    ) {
        if from == to {
            return;
        }
        let start = run.wide;
        let (glyphs, wide) = self.glyphs(&text[from..to], bold, size);
        run.marks.extend(glyphs.into_iter().map(|mut glyph| {
            glyph.x += start;
            let (at, wide) = (glyph.x, glyph.w);
            let (from, to) = (from + glyph.start, from + glyph.end);
            Mark { from, to, at, wide, glyph: Some(glyph) }
        }));
        run.wide = start + wide;
    }
}

impl Mark {
    pub fn is_space(&self, text: &str) -> bool {
        &text[self.from..self.to] == " "
    }
}

impl Run {
    fn push(&mut self, from: usize, to: usize, wide: f32, glyph: Option<LayoutGlyph>) {
        self.marks.push(Mark { from, to, at: self.wide, wide, glyph });
        self.wide += wide;
    }
}

/// How a text is going to be drawn.
#[derive(Clone, Copy, PartialEq)]
enum Look {
    Plain,
    Bold,
    /// On the grid, whatever the font.
    Grid,
}

impl Look {
    /// Ask the font, if it is one that is not on the grid.
    fn ask<T>(self, ask: impl FnOnce(&mut Setter) -> T) -> Option<T> {
        if self == Look::Grid {
            return None;
        }
        SETTER.with_borrow(|setter| Some(ask(&mut setter.as_ref()?.borrow_mut())))
    }

    /// Cells taken by a text.
    fn wide(self, s: &str) -> f32 {
        let wide = self.ask(|f| f.run(s, self == Look::Bold, f.base).wide / f.cell);
        wide.unwrap_or_else(|| cells(s) as f32)
    }

    /// The graphemes of a text, and how many cells each of them takes up.
    fn each(self, s: &str) -> Vec<(&str, f32)> {
        let all = s.graphemes(true);
        let run = self.ask(|f| (f.run(s, self == Look::Bold, f.base), f.cell));
        let Some((run, cell)) = run else {
            return all.map(|g| (g, grapheme_cells(g) as f32)).collect();
        };
        let mut wide = vec![0.0; s.len() + 1];
        run.marks.iter().for_each(|m| wide[m.from] += m.wide / cell);
        let mut at = 0;
        all.map(|g| {
            let from = at;
            at += g.len();
            (g, wide[from..at].iter().sum())
        })
        .collect()
    }
}

/// A number of cells. Only those on the grid are whole.
pub trait Room: Copy {
    fn cells(self) -> f32;
}

impl Room for f32 {
    fn cells(self) -> f32 {
        self
    }
}

impl Room for i32 {
    fn cells(self) -> f32 {
        self as f32
    }
}

impl Room for usize {
    fn cells(self) -> f32 {
        self as f32
    }
}

/// Draws text. If all characters of the font are as wide, it does so one
/// grapheme at a time on a fixed grid, the way a terminal does.
pub struct Fonts {
    setter: Rc<RefCell<Setter>>,
    swash: SwashCache,
    /// The font for the grid, and its size as a share of that of the other one.
    family: String,
    share: f32,
    icons: String,
    /// Size of the text on a monitor that is not scaled.
    base: f32,
    size: f32,
    cell: Cell,
    /// The cells of all scales so far.
    cells: Vec<Cell>,
    cache: HashMap<Key, Rc<Vec<Image>>>,
    /// From the top of a cell to the line that letters stand on, if they are
    /// not on the grid.
    baseline: i32,
    /// Glyphs that are not on the grid.
    glyphs: HashMap<CacheKey, Option<Rc<Image>>>,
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

fn is_block(g: &str) -> bool {
    g.starts_with(|c| matches!(c, '\u{2580}'..='\u{259F}'))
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

/// Cells taken by a string on the grid.
pub fn cells(s: &str) -> usize {
    s.graphemes(true).map(grapheme_cells).sum()
}

/// Cells taken by a string in the font of isle, which may be a part of one.
pub fn wide(s: &str) -> f32 {
    Look::Plain.wide(s)
}

/// The same for bold text.
pub fn wide_bold(s: &str) -> f32 {
    Look::Bold.wide(s)
}

/// Whether the characters of the font are not all as wide.
pub fn is_free() -> bool {
    SETTER.with_borrow(Option::is_some)
}

/// Graphemes with the cell each one starts at.
fn grid(s: &str) -> impl Iterator<Item = (usize, &str)> {
    s.graphemes(true).scan(0, |col, g| {
        let at = *col;
        *col += grapheme_cells(g);
        Some((at, g))
    })
}

/// Shorten to at most `max` cells, ending in an ellipsis when cut.
pub fn fit(s: &str, max: impl Room) -> String {
    cut(s, max.cells(), Look::Plain)
}

/// The same for text that is, or may become, bold.
pub fn fit_bold(s: &str, max: impl Room) -> String {
    cut(s, max.cells(), Look::Bold)
}

/// The same for text that stays on the grid.
pub fn fit_grid(s: &str, max: impl Room) -> String {
    cut(s, max.cells(), Look::Grid)
}

fn cut(s: &str, max: f32, look: Look) -> String {
    // The start of a text may be enough to see that it is too long.
    let most = s.grapheme_indices(true).nth(max.max(0.0) as usize * 8 + 16);
    let start = most.map_or(s, |(at, _)| &s[..at]);
    if start.len() == s.len() && look.wide(s) <= max {
        return s.to_owned();
    }
    let dots = look.wide("…");
    let mut out = String::new();
    let mut at = 0.0;
    for (g, wide) in look.each(start) {
        if at + wide + dots > max {
            break;
        }
        at += wide;
        out.push_str(g);
    }
    if max < dots {
        return out;
    }
    loop {
        out.truncate(out.trim_end().len());
        let last = out.grapheme_indices(true).next_back().map(|(at, _)| at);
        out.push('…');
        // Letters may sit closer to what came after them than to the dots.
        let Some(last) = last.filter(|_| look.wide(&out) > max) else { return out };
        out.truncate(last);
    }
}

/// Break into lines of at most `width` cells, between words where possible. If
/// there are more than `most` lines, the last one ends in an ellipsis.
pub fn wrap(s: &str, width: impl Room, most: usize) -> Vec<String> {
    broken(s, width.cells(), most, Look::Plain)
}

/// The same for bold text.
pub fn wrap_bold(s: &str, width: impl Room, most: usize) -> Vec<String> {
    broken(s, width.cells(), most, Look::Bold)
}

fn broken(s: &str, width: f32, most: usize, look: Look) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let space = look.wide(" ");
    for paragraph in s.lines() {
        let mut line = String::new();
        let mut used = 0.0;
        for word in paragraph.split_whitespace() {
            let wide = look.wide(word);
            if !line.is_empty() && used + space + wide <= width {
                line.push(' ');
                line.push_str(word);
                used += space + wide;
                continue;
            }
            if !line.is_empty() {
                lines.push(std::mem::take(&mut line));
                used = 0.0;
            }
            // Longer than a line, such as an address.
            for (g, wide) in look.each(word) {
                if used + wide > width.max(2.0) {
                    lines.push(std::mem::take(&mut line));
                    used = 0.0;
                }
                line.push_str(g);
                used += wide;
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
            let room = (width - look.wide("…")).max(0.0);
            let cut = cut(last, room, look);
            *last = if cut.ends_with('…') { cut } else { cut + "…" };
        }
    }
    lines
}

/// Shorten from the left, for paths where the end matters most.
pub fn fit_left(s: &str, max: impl Room) -> String {
    let (max, look) = (max.cells(), Look::Plain);
    let most = s.grapheme_indices(true).rev().nth(max.max(0.0) as usize * 8 + 16);
    let end = most.map_or(s, |(at, _)| &s[at..]);
    if end.len() == s.len() && look.wide(s) <= max {
        return s.to_owned();
    }
    let mut tail: Vec<&str> = Vec::new();
    let mut used = look.wide("…");
    if used > max {
        return String::new();
    }
    for (g, wide) in look.each(end).into_iter().rev() {
        used += wide;
        if used > max {
            break;
        }
        tail.push(g);
    }
    loop {
        let out: String = ["…"].into_iter().chain(tail.iter().rev().copied()).collect();
        if look.wide(&out) <= max || tail.pop().is_none() {
            return out;
        }
    }
}

/// Shorten names to at most `max` cells each, so that they can still be told
/// apart. Those that would look the same leave out what they have in common at
/// the start: `main-1` and `main-2` become `…-1` and `…-2`.
pub fn apart(names: &[&str], max: impl Room) -> Vec<String> {
    let max = max.cells();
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
        let first = name.graphemes(true).next().filter(|g| twice(s) && wide(g) + wide(s) <= max);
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
fn ending(name: &str, start: usize, max: f32) -> String {
    let rest = name[start..].trim_start();
    if rest.is_empty() {
        return fit(name, max);
    }
    if wide(rest) >= max {
        return fit(rest, max);
    }
    let word = |at: &usize| {
        let sign = !name[*at..].starts_with(|c: char| c.is_alphanumeric() || c == ' ');
        (sign || name[..*at].ends_with(' ')) && wide(&name[*at..]) < max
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

/// Stands for a font as other apps have.
pub const SANS: &str = "sans-serif";
/// Those to take for it, the best one first. What the system has for it is often
/// one that nobody chose.
const GOOD: [&str; 6] =
    ["Inter", "Inter Variable", "Geist", "Geist Variable", "Adwaita Sans", "Cantarell"];

/// This font, or else the one for terminals if it is not installed.
fn installed(family: &str, fonts: &fontdb::Database) -> String {
    if family == SANS {
        let good = GOOD.into_iter().find(|name| has(name, fonts)).map(str::to_owned);
        return good.or_else(|| matched(SANS, fonts)).unwrap_or_else(|| family.into());
    }
    if has(family, fonts) {
        return family.into();
    }
    // Some come as one file with all weights, which has another name.
    let whole = format!("{family} Variable");
    if has(&whole, fonts) {
        return whole;
    }
    let other = terminal(fonts).unwrap_or_else(|| family.into());
    eprintln!("isle: the font {family} is not installed, so this is {other}");
    other
}

/// Weights for a font that is not on the grid. Its strokes are thinner than those
/// of fonts for terminals, and look lost in small text, so it is a bit heavier. If
/// the font has no such weight, asking for that could get another width.
fn weights(family: &str, fonts: &fontdb::Database) -> (Weight, Weight) {
    let faces = fonts.faces().filter(|f| f.families.iter().any(|(name, _)| name == family));
    let there: Vec<Weight> = faces.map(|f| f.weight).collect();
    // One file with all weights only tells the usual one.
    let whole = there.iter().all(|w| *w == there[0]);
    let medium = whole || there.contains(&Weight::MEDIUM);
    let plain = if medium { Weight::MEDIUM } else { Weight::NORMAL };
    (plain, Weight::BOLD)
}

/// The font that terminals use here.
fn terminal(fonts: &fontdb::Database) -> Option<String> {
    let any = || fonts.faces().find(|f| f.monospaced).map(|f| f.families[0].0.clone());
    matched("monospace", fonts).or_else(any)
}

/// The font that other programs take for a name such as monospace.
fn matched(name: &str, fonts: &fontdb::Database) -> Option<String> {
    let asked = Command::new("fc-match").args(["-f", "%{family[0]}", name]).output();
    asked.ok().and_then(|o| String::from_utf8(o.stdout).ok()).filter(|n| has(n, fonts))
}

impl Fonts {
    pub fn new(family: &str, icons: &str, size: f32) -> Self {
        let mut system = FontSystem::new();
        let family = installed(family, system.db());
        system.db_mut().load_font_data(icons::FONT.to_vec());
        system.db_mut().load_font_data(DIGITS.to_vec());
        let cell = (size * SHARE).round().max(1.0);
        let runs = HashMap::new();
        let weights = weights(&family, system.db());
        let mut setter = Setter { system, family, free: false, weights, base: size, cell, runs };
        // What a font says about itself is often wrong.
        let mut wide = |text| setter.glyphs(text, false, 100.0).1;
        setter.free = (wide("i") - wide("M")).abs() > 1.0;
        let mut fonts = Fonts {
            swash: SwashCache::new(),
            family: setter.family.clone(),
            share: 1.0,
            icons: icons.to_owned(),
            base: size,
            size,
            cell: Cell { w: 1, h: 1, scale: 0.0 },
            cells: Vec::new(),
            cache: HashMap::new(),
            baseline: 0,
            glyphs: HashMap::new(),
            setter: Rc::new(RefCell::new(setter)),
        };
        if fonts.free() {
            fonts.for_grid();
        }
        fonts.scale_to(1.0);
        let setter = fonts.free().then(|| fonts.setter.clone());
        SETTER.set(setter);
        fonts
    }

    /// Whether the characters of the font are not all as wide.
    pub fn free(&self) -> bool {
        self.setter.borrow().free
    }

    /// Find a font for what stays on the grid, at the size where it fits.
    fn for_grid(&mut self) {
        let Some(family) = terminal(self.setter.borrow().system.db()) else { return };
        self.family = family;
        let buf = self.shape("0", false, 100.0);
        let advance = buf.layout_runs().next().and_then(|r| r.glyphs.first().map(|g| g.w));
        let setter = self.setter.borrow();
        self.share = setter.cell / setter.base * 100.0 / advance.unwrap_or(60.0).max(1.0);
    }

    /// Go on with text for a monitor of this scale.
    pub fn scale_to(&mut self, scale: f32) {
        if self.cell.scale == scale {
            return;
        }
        let size = self.base * scale;
        let h = (size * 1.5).round() as i32;
        if self.free() {
            // Cells are whole pixels. The text follows them, so that it takes up
            // as many of them on every monitor.
            let share = self.setter.borrow().cell / self.base;
            let w = (size * share).round().max(1.0);
            self.size = w / share;
            self.cell = Cell { w: w as i32, h, scale };
            self.baseline = self.baseline(self.size);
            return;
        }
        self.size = size;
        if let Some(cell) = self.cells.iter().find(|c| c.scale == scale) {
            self.cell = *cell;
            return;
        }
        self.cell = Cell { w: 1, h, scale };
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
            (self.family.as_str(), size * self.share)
        };
        let weight = if bold && !icons::is_ours(g) { Weight::BOLD } else { Weight::NORMAL };
        let attrs = Attrs::new().family(Family::Name(family)).weight(weight);
        let system = &mut self.setter.borrow_mut().system;
        let mut buf = Buffer::new(system, Metrics::new(size, self.cell.h as f32));
        buf.set_text(g, &attrs, Shaping::Advanced, None);
        buf.shape_until_scroll(system, false);
        buf
    }

    /// The characters of a text, each with its place.
    pub fn run(&self, text: &str, bold: bool, on_grid: bool) -> Rc<Run> {
        if !on_grid && self.free() {
            return self.setter.borrow_mut().run(text, bold, self.size);
        }
        let mut run = Run::default();
        let mut from = 0;
        for (_, g) in grid(text) {
            let wide = grapheme_cells(g) as i32 * self.cell.w;
            run.push(from, from + g.len(), wide as f32, None);
            from += g.len();
        }
        Rc::new(run)
    }

    /// Where each character of a time starts, and where the last one ends.
    pub fn places(&self, time: &str, size: f32) -> Vec<f32> {
        if !self.free() {
            let digit = self.digit(size) as f32;
            return (0..=time.chars().count()).map(|i| i as f32 * digit).collect();
        }
        let run = self.setter.borrow_mut().run(time, true, size);
        run.marks.iter().map(|m| m.at).chain([run.wide]).collect()
    }

    /// From the top of a cell to the line that letters stand on.
    fn baseline(&self, size: f32) -> i32 {
        let mut setter = self.setter.borrow_mut();
        let setter = &mut *setter;
        let mut buf = Buffer::new(&mut setter.system, Metrics::new(size, self.cell.h as f32));
        let attrs = Attrs::new().family(Family::Name(&setter.family));
        buf.set_text("0", &attrs, Shaping::Advanced, None);
        buf.shape_until_scroll(&mut setter.system, false);
        buf.layout_runs().next().map_or(0, |r| r.line_y.round() as i32)
    }

    /// Draw a glyph that is not on the grid, with the start of its text at this
    /// point of the line that it stands on.
    fn free_glyph(
        &mut self,
        canvas: &mut Canvas,
        glyph: &LayoutGlyph,
        (x, y): (f32, i32),
        (c, share): (Rgb, f32),
    ) {
        let p = glyph.physical((x, 0.0), 1.0);
        let Some(i) = self.free_image(p.cache_key) else { return };
        let (x, y) = (p.x + i.x, y + p.y + i.y);
        if i.colour {
            canvas.image(x, y, i.w, i.h, &i.data);
        } else if share < 1.0 {
            let data: Vec<u8> = i.data.iter().map(|a| (*a as f32 * share).round() as u8).collect();
            canvas.mask(x, y, i.w, i.h, &data, c);
        } else {
            canvas.mask(x, y, i.w, i.h, &i.data, c);
        }
    }

    fn free_image(&mut self, key: CacheKey) -> Option<Rc<Image>> {
        if let Some(hit) = self.glyphs.get(&key) {
            return hit.clone();
        }
        let image = self.swash.get_image_uncached(&mut self.setter.borrow_mut().system, key);
        let image = image.filter(|i| i.content != SwashContent::SubpixelMask).map(|img| {
            Rc::new(Image {
                x: img.placement.left,
                y: -img.placement.top,
                w: img.placement.width as i32,
                h: img.placement.height as i32,
                colour: img.content == SwashContent::Color,
                data: img.data,
            })
        });
        self.glyphs.insert(key, image.clone());
        image
    }

    /// Draw one character of a text that starts at `x`, `y`.
    pub fn mark(
        &mut self,
        canvas: &mut Canvas,
        (x, y): (f32, i32),
        text: &str,
        mark: &Mark,
        bold: bool,
        c: Rgb,
    ) {
        match &mark.glyph {
            Some(glyph) => {
                let y = y + self.baseline;
                self.free_glyph(canvas, glyph, (x, y), (c, 1.0));
            }
            None => {
                let g = &text[mark.from..mark.to];
                self.draw(canvas, (x + mark.at).round() as i32, y, g, bold, c);
            }
        }
    }

    /// The middle of a digit, from the top of its cell.
    fn digit_middle(&mut self, bold: bool, size: f32) -> Option<f32> {
        if !self.free() {
            return self.glyph("0", bold, size).first().map(|d| d.y as f32 + d.h as f32 / 2.0);
        }
        let run = self.setter.borrow_mut().run("0", bold, size);
        let glyph = run.marks.first()?.glyph.as_ref()?.physical((0.0, 0.0), 1.0);
        let image = self.free_image(glyph.cache_key)?;
        Some((self.baseline(size) + image.y) as f32 + image.h as f32 / 2.0)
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
                let Some(img) = self
                    .swash
                    .get_image_uncached(&mut self.setter.borrow_mut().system, p.cache_key)
                else {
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
            let digit = self.digit_middle(false, size).unwrap_or(middle);
            let shift = (digit - middle).round() as i32;
            images.iter_mut().for_each(|i| i.y += shift);
        }
        let images = Rc::new(images);
        self.cache.insert(key, images.clone());
        images
    }

    /// The middle of bold digits, from the top of their cell.
    pub fn middle(&mut self, size: f32) -> f32 {
        self.digit_middle(true, size).unwrap_or(0.0)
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
        if self.free() {
            let run = self.setter.borrow_mut().run(text, true, size);
            let y = y + self.baseline(size);
            for (i, glyph) in run.marks.iter().enumerate() {
                let Some(glyph) = &glyph.glyph else { continue };
                self.free_glyph(canvas, glyph, (at(i) as f32 - glyph.x, y), (c, share));
            }
            return;
        }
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
        let system = &mut self.setter.borrow_mut().system;
        let mut buf = Buffer::new(system, Metrics::new(size, size));
        buf.set_text(c.encode_utf8(&mut [0; 4]), &attrs, Shaping::Advanced, None);
        buf.shape_until_scroll(system, false);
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
            let Some(image) =
                self.swash.get_image_uncached(&mut self.setter.borrow_mut().system, p.cache_key)
            else {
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

/// A font here whose characters are not all as wide, or the one of `ISLE_FONT`.
#[cfg(test)]
pub fn sans() -> Option<String> {
    if let Ok(name) = std::env::var("ISLE_FONT") {
        return Some(name);
    }
    let asked = Command::new("fc-match").args(["-f", "%{family[0]}", "sans-serif"]).output();
    let name = String::from_utf8(asked.ok()?.stdout).ok()?;
    Fonts::new(&name, "no such font", 15.0).free().then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_found_in_a_text() {
        let found = |text| numbers(text).into_iter().filter(|(_, n)| *n).map(|(t, _)| t).collect();
        let all = |text| -> Vec<&str> { found(text) };
        assert_eq!(all("at 12:30: 5 до 7"), ["12:30:", "5", "7"]);
        assert_eq!(all("a:b --all"), Vec::<&str>::new());
        assert_eq!(numbers("").len(), 0);
        for text in ["", "1", "1-7", "ж1ж", "x 1:2"] {
            assert_eq!(numbers(text).iter().map(|(t, _)| *t).collect::<String>(), text);
        }
    }

    #[test]
    fn letters_take_the_room_they_need() {
        let Some(name) = sans() else { return };
        let mut fonts = Fonts::new(&name, "no such font", 15.0);
        assert!(wide("iii") < wide("mmm") && wide("mmm") < wide_bold("mmmm"));
        assert_eq!((cells("iii"), wide(icons::BELL)), (3, 2.0));
        // Padding, and what stands for a digit.
        assert!((wide(" ab ") - wide("ab") - 2.0).abs() < 0.01);
        assert!((wide(" 5") - wide("15")).abs() < 0.01);
        // A clock stands still.
        assert!((wide_bold("11:11") - wide_bold("08:42")).abs() < 0.01);
        let long = "日本語 mixed Текст 1:24 https://example.org/a/b \u{f028} x";
        let parts: f32 = Look::Plain.each(long).iter().map(|(_, wide)| wide).sum();
        assert!((parts - wide(long)).abs() < 0.1, "{parts}");
        for max in 1..50 {
            let most = max as f32 + 0.01;
            assert!(wide(&fit(long, max)) <= most, "{max}");
            assert!(wide_bold(&fit_bold(long, max)) <= most, "{max}");
            assert!(wide(&fit_left(long, max)) <= most, "{max}");
            assert!(cells(&fit_grid(long, max)) <= max);
            let lines = wrap(long, max, 9);
            assert!(lines.iter().all(|l| wide(l) <= most.max(2.0) + 0.3), "{max}: {lines:?}");
        }
        assert_eq!(fit(long, 90), long);
        // As many cells on every monitor.
        let before = wide(long);
        for scale in [1.25, 1.5, 2.0, 1.0] {
            fonts.scale_to(scale);
            let run = fonts.run(long, false, false).wide / fonts.cell().w as f32;
            assert!((run - before).abs() < 0.1, "{scale}: {run} and {before}");
        }
        // Back to a font on the grid.
        Fonts::new("no such font", "no such font", 15.0);
        assert!(!is_free() && wide("iii") == 3.0);
    }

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
