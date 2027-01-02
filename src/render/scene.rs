//! A scene is what a view wants on screen, in character cells. Painting it
//! needs no Wayland, so every view can also be rendered to a file.

use std::time::Duration;

use serde::Deserialize;

use super::{
    Canvas, Fonts, Rect, Rgb, Rounded, Theme, canvas,
    text::{Cell, Mark, scaled, wide, wide_bold},
    theme::Shine,
};
use crate::{
    gesture::Target,
    line::Line,
    state::{Action, PanelItem},
};

pub const LINE: i32 = 2;
/// Base-coloured margin outside the frame line.
const MARGIN: i32 = 4;
const PAD_X: i32 = 14;
/// Most that a gauge block takes up with the gap after it, in cells.
pub const BLOCK: f32 = 11.0 / 9.0;
/// Extra room below the labels in the top frame line.
const TITLE_GAP: i32 = 6;
/// Room above the title if there is no line for it to sit on.
const HEADING: i32 = 7;

/// How much darker every second lit block is, as on an old level meter.
const SHADED: f32 = 0.16;

/// How much louder than 100% a whole gauge shows, in steps of 5% like the keys.
/// The last of them is not a full one, as the volume ends at 153%.
const OVER: f32 = 0.55;
/// Blocks for that, where there is room for them.
pub const BEYOND: u16 = 11;

/// Where a gauge shows what is above 100%.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Over {
    /// Among its blocks. Those up to 100% move closer together to make room.
    Within,
    /// On so many more blocks after them.
    Beyond(u16),
}

/// How many blocks are lit for what is up to 100%, and how many for the rest.
fn lit_blocks(value: f32, blocks: u16, place: Over) -> (f32, f32) {
    let over = value - 1.0;
    if over <= 0.0 {
        return (value * blocks as f32, 0.0);
    }
    let (full, room) = match place {
        Over::Within => {
            let all = blocks as f32;
            let least = (all / (1.0 + OVER)).round();
            // The first step above 100% makes the room.
            let full = all + (least - all) * (over / 0.05).min(1.0);
            (full, all - full)
        }
        Over::Beyond(more) => (blocks as f32, more as f32),
    };
    // A full last block, for the 3% that are left for it.
    let over = if over > 0.5 { 0.5 + (over - 0.5) * 2.0 } else { over };
    (full, (over / OVER).min(1.0) * room)
}

/// Where the box is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Style {
    /// Floats below the edge of the screen.
    #[default]
    Island,
    /// Hangs from it, like the notch of a laptop.
    Notch,
}

/// How the box is outlined.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Border {
    /// A line inside the box, with the title set into it.
    #[default]
    Frame,
    /// A line along the edge of the box.
    Edge,
    /// The same, but thin and quiet.
    Hairline,
    /// No line. A soft shadow sets it apart.
    None,
}

impl Border {
    pub fn parse(name: &str) -> Option<Border> {
        Some(match name {
            "frame" => Border::Frame,
            "edge" => Border::Edge,
            "hairline" => Border::Hairline,
            "none" => Border::None,
            _ => return None,
        })
    }

    /// Distance from the edge of the box to the line.
    fn margin(self) -> i32 {
        if self == Border::Frame { MARGIN } else { 0 }
    }

    /// Thickness of the line.
    fn width(self) -> i32 {
        match self {
            Border::Frame | Border::Edge => LINE,
            Border::Hairline => 1,
            Border::None => 0,
        }
    }
}

/// Distance from the side of the box to the text area.
fn side(cell: Cell) -> i32 {
    cell.px(MARGIN) + cell.px(LINE) + cell.px(PAD_X)
}

/// Pixels from one gauge block to the next. Rounded down, so that a gauge never
/// outgrows its place.
fn pitch(cell: Cell) -> i32 {
    cell.w * 11 / 9
}

/// Height of a digit of the clean clock, as a share of its size.
const DIGIT: f32 = 0.727;

/// Pixels that a filled chip leaves free above and below in its row.
fn chip_inset(cell: Cell) -> i32 {
    cell.h / 11
}

#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    Text {
        col: f32,
        row: f32,
        text: String,
        color: Rgb,
        bold: bool,
        bg: Option<Rgb>,
        /// A light in this colour passes over it, as something is not done yet.
        shine: Option<Rgb>,
        /// It lines up with the cells of a terminal, whatever the font.
        on_grid: bool,
    },
    /// A row of blocks, `value` of them lit.
    Gauge { col: f32, row: f32, blocks: u16, over: Over, value: f32, color: Rgb },
    /// A thin progress line, with a handle if it can be dragged.
    Track { col: f32, row: f32, cells: f32, value: f32, color: Rgb, handle: bool },
    /// Equaliser bars, each level from 0 to 1.
    Bars { col: f32, row: f32, levels: Vec<f32>, color: Rgb },
    /// The time on a dot matrix, where the dots that are off show faintly.
    /// `span` is the most cells it may take up. Whoever types it sees a cursor
    /// after it, as wide as a digit.
    Matrix { col: f32, row: f32, text: String, span: f32, color: Rgb, cursor: bool },
    /// Horizontal rule across `cells`, or joined to both frame edges if `None`.
    Rule { col: f32, row: f32, cells: Option<f32> },
    /// The text cursor, drawn only in the lit half of its blink.
    Cursor { col: f32, row: f32 },
    /// A small mark below the text in a row, centred on a column.
    Dot { col: f32, row: f32, color: Rgb },
    /// An outline with the size of a filled background, around so many cells.
    Outline { col: f32, row: f32, cells: f32, color: Rgb },
    /// Highlight behind a row.
    Select { col: f32, row: f32, cells: f32 },
    /// Marks the focused item, to the left of it.
    Mark { col: f32, row: f32 },
}

impl Op {
    fn col(&self) -> f32 {
        match self {
            Op::Text { col, .. }
            | Op::Gauge { col, .. }
            | Op::Track { col, .. }
            | Op::Bars { col, .. }
            | Op::Matrix { col, .. }
            | Op::Rule { col, .. }
            | Op::Cursor { col, .. }
            | Op::Dot { col, .. }
            | Op::Outline { col, .. }
            | Op::Select { col, .. }
            | Op::Mark { col, .. } => *col,
        }
    }
}

/// An area that reacts to the pointer, in cells.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hit {
    pub col: f32,
    pub row: f32,
    pub cols: f32,
    pub rows: f32,
    pub click: Option<Action>,
    /// What scrolling here acts on, if not the usual thing.
    pub scroll: Option<Target>,
    /// What gets the focus when the pointer comes here.
    pub focus: Option<PanelItem>,
    /// This covers a gauge of so many blocks, which decides the width.
    pub blocks: u16,
}

impl Hit {
    /// Width in cells.
    fn width(&self, cell: Cell) -> f32 {
        match self.blocks {
            0 => self.cols,
            n => (n as i32 * pitch(cell)) as f32 / cell.w as f32,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scene {
    pub cols: f32,
    pub rows: f32,
    /// Labels set into the top frame line, left aligned.
    pub title: Vec<(String, Rgb)>,
    /// Label set into the top frame line, right aligned.
    pub note: Option<(String, Rgb)>,
    /// Keys and what they do, in the place of the note if there is none. What
    /// does not fit is left out, from the end.
    pub hints: Vec<(&'static str, &'static str)>,
    /// Page dots in the bottom frame line: which one is lit, out of how many.
    pub dots: Option<(usize, usize)>,
    /// Frame colour, if not the usual one.
    pub frame: Option<Rgb>,
    pub border: Border,
    pub style: Style,
    pub pad_y: i32,
    pub ops: Vec<Op>,
    pub hits: Vec<Hit>,
}

impl Scene {
    pub fn text(&mut self, col: f32, row: f32, text: impl Into<String>, color: Rgb) -> f32 {
        self.push_text(col, row, text.into(), color, false)
    }

    pub fn bold(&mut self, col: f32, row: f32, text: impl Into<String>, color: Rgb) -> f32 {
        self.push_text(col, row, text.into(), color, true)
    }

    /// Adds text and returns the column after it.
    fn push_text(&mut self, col: f32, row: f32, text: String, color: Rgb, bold: bool) -> f32 {
        let end = col + if bold { wide_bold(&text) } else { wide(&text) };
        let (bg, shine, on_grid) = (None, None, false);
        self.ops.push(Op::Text { col, row, text, color, bold, bg, shine, on_grid });
        end
    }

    /// Text of a program that counts on the cells of a terminal.
    pub fn on_grid(&mut self, (col, row): (f32, f32), text: String, color: Rgb, bold: bool) {
        let (bg, shine, on_grid) = (None, None, true);
        self.ops.push(Op::Text { col, row, text, color, bold, bg, shine, on_grid });
    }

    /// Bold text that a light passes over, for as long as isle waits for
    /// something. Nothing else may shine, or it would mean nothing.
    pub fn shine(
        &mut self,
        col: f32,
        row: f32,
        text: impl Into<String>,
        color: Rgb,
        light: Rgb,
    ) -> f32 {
        let text = text.into();
        let end = col + wide_bold(&text);
        let (bold, bg, shine, on_grid) = (true, None, Some(light), false);
        self.ops.push(Op::Text { col, row, text, color, bold, bg, shine, on_grid });
        end
    }

    pub fn shines(&self) -> bool {
        self.ops.iter().any(|op| matches!(op, Op::Text { shine: Some(_), .. }))
    }

    /// Bold text on a filled background.
    pub fn inverse(
        &mut self,
        col: f32,
        row: f32,
        text: impl Into<String>,
        fg: Rgb,
        bg: Rgb,
    ) -> f32 {
        let text = text.into();
        let end = col + wide_bold(&text);
        let (color, bold, bg, shine, on_grid) = (fg, true, Some(bg), None, false);
        self.ops.push(Op::Text { col, row, text, color, bold, bg, shine, on_grid });
        end
    }

    pub fn click(&mut self, col: f32, row: f32, cols: f32, action: Action) {
        let click = Some(action);
        self.hits.push(Hit { col, row, cols, rows: 1.0, click, ..Hit::default() });
    }

    /// Let an item of a slide react to the pointer, between two columns. The
    /// area is higher than the text, so that neighbours touch.
    pub fn item(&mut self, from: f32, to: f32, row: f32, item: PanelItem, action: Option<Action>) {
        self.hits.push(Hit {
            col: from,
            row: row - 0.25,
            cols: to - from,
            rows: 1.5,
            click: action,
            focus: Some(item),
            ..Hit::default()
        });
    }

    /// A gauge that can be dragged, or only looked at without an action.
    pub fn slider(
        &mut self,
        (col, row): (f32, f32),
        blocks: u16,
        (value, color): (f32, Rgb),
        action: Option<Action>,
    ) {
        self.ops.push(Op::Gauge { col, row, blocks, over: Over::Within, value, color });
        if action.is_some() {
            let cols = blocks as f32 * BLOCK;
            let click = action;
            self.hits.push(Hit { col, row, cols, rows: 1.0, click, blocks, ..Hit::default() });
        }
    }

    /// Page dots that go to these slides. Call this once the size is known.
    pub fn page_dots(&mut self, lit: usize, actions: Vec<Action>) {
        let count = actions.len();
        self.dots = Some((lit, count));
        let start = self.cols / 2.0 - count as f32;
        for (i, action) in actions.into_iter().enumerate() {
            self.click(start + 2.0 * i as f32, self.rows, 2.0, action);
        }
    }

    /// Values of the gauges, in the order they are drawn.
    pub fn gauges(&self) -> impl Iterator<Item = f32> {
        self.ops.iter().filter_map(|op| match op {
            Op::Gauge { value, .. } => Some(*value),
            _ => None,
        })
    }

    /// Let scrolling over an area act on something particular.
    pub fn scroll(&mut self, col: f32, row: f32, cols: f32, rows: f32, target: Target) {
        self.hits.push(Hit { col, row, cols, rows, scroll: Some(target), ..Hit::default() });
    }

    fn titled(&self) -> bool {
        !self.title.is_empty() || self.note.is_some() || !self.hints.is_empty()
    }

    /// Distance from the top of the box to its line.
    fn inset(&self, cell: Cell) -> i32 {
        match self.border {
            Border::Frame if self.titled() => cell.h / 2 - cell.px(3),
            border => cell.px(border.margin()),
        }
    }

    /// Distance from the top of the box to the text area.
    fn content_top(&self, cell: Cell) -> i32 {
        match (self.border, self.titled()) {
            (_, false) => cell.px(MARGIN) + cell.px(LINE) + cell.px(self.pad_y),
            (Border::Frame, _) => {
                self.inset(cell) + cell.px(LINE) + cell.px(self.pad_y) + cell.px(TITLE_GAP)
            }
            // Without a line to sit on, the title gets a row of its own.
            _ => cell.px(HEADING) + cell.h + cell.px(self.pad_y) - cell.px(5),
        }
    }

    /// Distance from the text area to the bottom of the box.
    fn content_bottom(&self, cell: Cell) -> i32 {
        // Dots on the line need no room, others do.
        let dots = if self.border != Border::Frame && self.dots.is_some() { 4 } else { 0 };
        cell.px(self.pad_y) + cell.px(LINE) + cell.px(MARGIN) + cell.px(dots)
    }

    /// Size and frame position this scene settles at.
    pub fn frame_target(&self, cell: Cell) -> Frame {
        let rows = (self.rows * cell.h as f32).round() as i32;
        Frame {
            w: (self.cols * cell.w as f32).round() as i32 + 2 * side(cell),
            h: self.content_top(cell) + rows + self.content_bottom(cell),
            inset: self.inset(cell),
        }
    }

    /// Top left corner of the text area for a box centred on `centre`.
    fn origin(&self, cell: Cell, centre: i32, top: i32) -> (i32, i32) {
        let target = self.frame_target(cell);
        (centre - target.w / 2 + side(cell), top + self.content_top(cell))
    }

    /// The hit areas at a pixel position in a settled box, topmost first.
    fn hits_at(
        &self,
        cell: Cell,
        centre: i32,
        top: i32,
        (x, y): (f64, f64),
    ) -> impl Iterator<Item = &Hit> {
        let (ox, oy) = self.origin(cell, centre, top);
        let mut col = (x as f32 - ox as f32) / cell.w as f32;
        let mut row = (y as f32 - oy as f32) / cell.h as f32;
        if self.rows <= 1.0 && self.dots.is_none() {
            // A single line fills its box, up to the edge of the screen.
            row = 0.5;
            col = col.clamp(-0.99, self.cols + 0.99);
        }
        let inside = move |h: &&Hit| {
            col >= h.col && col < h.col + h.width(cell) && row >= h.row && row < h.row + h.rows
        };
        self.hits.iter().rev().filter(inside)
    }

    /// What a click at a pixel position lands on.
    pub fn click_at(&self, cell: Cell, centre: i32, top: i32, at: (f64, f64)) -> Option<&Hit> {
        self.hits_at(cell, centre, top, at).find(|h| h.click.is_some())
    }

    /// What the pointer puts the focus on.
    pub fn focus_at(&self, cell: Cell, centre: i32, top: i32, at: (f64, f64)) -> Option<PanelItem> {
        self.hits_at(cell, centre, top, at).find_map(|h| h.focus)
    }

    /// What scrolling at a pixel position acts on.
    pub fn scroll_at(&self, cell: Cell, centre: i32, top: i32, at: (f64, f64)) -> Option<Target> {
        self.hits_at(cell, centre, top, at).find_map(|h| h.scroll)
    }

    /// Left edge and width of a hit area in pixels, for sliders.
    pub fn extent(&self, cell: Cell, centre: i32, hit: &Hit) -> (f64, f64) {
        let (ox, _) = self.origin(cell, centre, 0);
        (ox as f64 + (hit.col * cell.w as f32) as f64, (hit.width(cell) * cell.w as f32) as f64)
    }
}

/// The box itself. Animated separately from the scene inside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    pub w: i32,
    pub h: i32,
    /// Distance from the top of the box to its frame line.
    pub inset: i32,
}

pub struct Paint<'a> {
    pub scene: &'a Scene,
    pub theme: &'a Theme,
    pub frame: Frame,
    /// Horizontal centre and top of the box in pixels.
    pub centre: i32,
    pub top: i32,
    /// Sideways offset of the content while slides change.
    pub shift: i32,
    /// How much of the content has been typed out, from 0 to 1.
    pub reveal: f32,
    pub cursor_on: bool,
    /// How much of the hints has been typed out, from 0 to 1.
    pub hinted: f32,
    /// How many seconds a light has been passing over what shines, if it does.
    pub shine: Option<f32>,
    /// Values of the gauges while they glide to new ones. Those that are not
    /// here show their own.
    pub gauges: &'a [f32],
    /// The clickable area below the pointer.
    pub hover: Option<&'a Hit>,
    /// Corner radius of the frame line, before it is scaled. Zero is square.
    pub radius: f32,
    /// How many pixels a length of 1 has on this monitor.
    pub scale: f32,
    /// The line at the edge of the screen that the box grows out of, and how far
    /// it got, from 0 to 1.
    pub line: &'a Line,
    pub grown: f32,
}

/// One step of the light that passes over text.
const SHINE: Duration = Duration::from_millis(40);

/// The same where it goes from letter to letter.
const LETTER: Duration = Duration::from_millis(80);

/// How long a picture with such a light stays the same.
pub fn shine_step(t: &Theme) -> Duration {
    if t.shine == Shine::Smooth { SHINE } else { LETTER }
}

/// For how many seconds it has done that, in whole steps, so that a picture is
/// only drawn again for the next one.
pub fn shining(since: Duration, t: &Theme) -> f32 {
    let step = shine_step(t);
    (since.as_millis() / step.as_millis()) as f32 * step.as_secs_f32()
}

/// How much light falls on a cell of a text of this length. It comes in from the
/// left, goes out on the right, and takes a break before the next time.
fn light(at: f32, cells: f32, time: f32) -> f32 {
    /// Cells from the middle of the light to where it ends.
    const REACH: f32 = 4.0;
    const PER_SECOND: f32 = 20.0;
    const BREAK: f32 = 8.0;
    let way = cells + 2.0 * REACH;
    let middle = (time * PER_SECOND) % (way + BREAK) - REACH;
    let off = ((at + 0.5 - middle).abs() / REACH).min(1.0);
    0.5 + 0.5 * (off * std::f32::consts::PI).cos()
}

/// The same as in a terminal: the letters light up one after the other, and then
/// go out like that.
fn lit_letter(at: usize, letters: usize, time: f32) -> bool {
    /// Steps while all of them are lit, and while none is.
    const HOLD: usize = 3;
    let step = (time / LETTER.as_secs_f32()).round() as usize % (2 * (letters + HOLD));
    (at + 1..at + 1 + letters + HOLD).contains(&step)
}

/// A segment of the line on its way.
struct Slide {
    rect: Rect,
    color: Rgb,
    /// Distance from where it will end up.
    shift: i32,
    /// The columns of the name that it turns into.
    name: Option<(f32, f32)>,
    /// It becomes the background of the name.
    chip: bool,
}

/// How far something is that takes place from `start` to `end` of a movement.
fn part(at: f32, start: f32, end: f32) -> f32 {
    ((at - start) / (end - start)).clamp(0.0, 1.0)
}

/// Dots across and down one digit of the matrix clock.
const MATRIX: (i32, i32) = (5, 7);
/// Rows of the digits from the top, the leftmost dot in the highest bit.
const DIGITS: [[u8; 7]; 10] = [
    [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
    [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
    [0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000, 0b11111],
    [0b01110, 0b10001, 0b00001, 0b00110, 0b00001, 0b10001, 0b01110],
    [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
    [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
    [0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110],
    [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000],
    [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
    [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100],
];
/// Rows of the two dots between the hours and the minutes.
const COLON: [i32; 2] = [2, 4];

/// Whether a dot of a character is lit, or nothing if it has no dot there.
pub fn lit(c: char, col: i32, row: i32) -> Option<bool> {
    match c.to_digit(10) {
        Some(d) => Some(DIGITS[d as usize][row as usize] >> (MATRIX.0 - 1 - col) & 1 == 1),
        None => COLON.contains(&row).then_some(true),
    }
}

/// Coverage of a round dot in a square of `size` pixels.
fn dot(size: i32) -> Vec<u8> {
    const FINE: i32 = 8;
    let middle = (size * FINE) as f32 / 2.0;
    let inside = |x: i32, y: i32| {
        let (x, y) = (x as f32 + 0.5 - middle, y as f32 + 0.5 - middle);
        x * x + y * y < middle * middle
    };
    let mut mask = Vec::with_capacity((size * size) as usize);
    for y in 0..size {
        for x in 0..size {
            let on = (0..FINE * FINE)
                .filter(|i| inside(x * FINE + i % FINE, y * FINE + i / FINE))
                .count() as i32;
            mask.push((on * 255 / (FINE * FINE)) as u8);
        }
    }
    mask
}

/// See `Paint::around`.
#[derive(PartialEq)]
pub struct Around(Rect, [f32; 3], Border, Style, Option<Rgb>, Theme);

/// What the typing sweep shows in one cell.
#[derive(PartialEq)]
enum Sweep {
    Pending,
    Head,
    Done,
}

impl Paint<'_> {
    pub fn rect(&self) -> Rect {
        Rect::new(self.centre - self.frame.w / 2, self.top, self.frame.w, self.frame.h)
    }

    /// All that it draws on, with the shadow.
    pub fn extent(&self) -> Rect {
        let bare = self.scene.border != Border::None && self.scene.style == Style::Island;
        self.rect().inset(if bare { 0 } else { -self.px(canvas::SHADOW) })
    }

    /// All that the picture outside of the box depends on.
    pub fn around(&self) -> Around {
        let Scene { border, style, frame, .. } = self.scene;
        Around(
            self.rect(),
            [self.corner(), self.grown, self.scale],
            *border,
            *style,
            *frame,
            *self.theme,
        )
    }

    /// Corner radius of the box. Parallel to the frame inside, or just as square.
    fn corner(&self) -> f32 {
        if self.radius > 0.0 { (self.radius + MARGIN as f32) * self.scale } else { 0.0 }
    }

    /// A length in pixels of this monitor.
    fn px(&self, length: i32) -> i32 {
        scaled(length, self.scale)
    }

    /// Length of the curves between the edge of the screen and a notch.
    fn ears(&self) -> i32 {
        let size = (self.corner() * canvas::REACH / 2.0).min(self.px(canvas::SHADOW) as f32);
        if self.scene.style == Style::Notch { (size * self.grown).round() as i32 } else { 0 }
    }

    /// The outline of the box. The line has square corners at the top.
    fn shape(&self, outer: Rect) -> Rounded {
        let radius = self.corner();
        let corner = self.line.corner();
        let bottom = corner + (radius - corner) * self.grown;
        if self.scene.style == Style::Notch {
            // It goes on above the screen, and so do its line and its shadow.
            let more = 2 * self.px(canvas::SHADOW);
            let room = (outer.h - self.ears()).max(0) as f32 / canvas::REACH;
            let outer = Rect { y: outer.y - more, h: outer.h + more, ..outer };
            return Rounded::uneven(outer, 0.0, bottom.min(room));
        }
        Rounded::uneven(outer, radius * self.grown, bottom)
    }

    /// The segments of the line while the box grows. Each opens up into the name
    /// of its workspace. In other views, they stretch with the box and fade.
    fn slides(&self, cell: Cell) -> Vec<Slide> {
        let line = self.line.segments(self.centre, self.theme);
        let (ox, oy) = self.scene.origin(cell, self.centre, self.top);
        let names = |h: &&Hit| matches!(h.click, Some(Action::Workspace(_)));
        let names: Vec<&Hit> = self.scene.hits.iter().filter(names).collect();
        let go = |a: i32, b: i32| (a as f32 + (b - a) as f32 * self.grown).round() as i32;
        let paired = names.len() == line.len();
        let slide = |(at, (r, color)): (usize, (Rect, Rgb))| {
            let r = Rect { y: r.y + self.top, ..r };
            let Some(name) = names.get(at).filter(|_| paired) else {
                let stretch = self.frame.w as f32 / self.line.rect(0).w as f32;
                let x = |x: i32| self.centre + ((x - self.centre) as f32 * stretch).round() as i32;
                let (left, right) = (x(r.x), x(r.x + r.w));
                let y = r.y + (self.grown * cell.h as f32 / 2.0) as i32;
                let color = color.mix(self.theme.base, part(self.grown, 0.1, 0.5));
                let rect = Rect::new(left, y, right - left, r.h);
                return Slide { rect, color, shift: 0, name: None, chip: false };
            };
            let inset = chip_inset(cell);
            let x = ox + (name.col * cell.w as f32).round() as i32;
            let (w, h) = ((name.cols * cell.w as f32).round() as i32, cell.h - 2 * inset);
            let to = match self.line.is_shown(at) {
                true => Rect::new(x, oy + inset, w, h),
                // There is no chip, so it ends up below the name.
                false => {
                    let thick = cell.px(2);
                    Rect::new(x + cell.w, oy + inset + h - thick, w - 2 * cell.w, thick)
                }
            };
            let (left, top) = (go(r.x, to.x), go(r.y, to.y));
            let (right, bottom) = (go(r.x + r.w, to.x + to.w), go(r.y + r.h, to.y + to.h));
            let mut rect = Rect::new(left, top, right - left, bottom - top);
            if !self.line.is_shown(at) {
                // Below the name all the way, as far as the box has room.
                let target = self.scene.frame_target(cell).h;
                let below = self.frame.h / 2 + to.y - self.top - target / 2;
                let room = self.frame.h - (self.line.rect(0).h - (r.y - self.top));
                rect.y = self.top + below.min(room);
            }
            {
                let name = Some((name.col, name.col + name.cols));
                Slide { rect, color, shift: left - to.x, name, chip: self.line.is_shown(at) }
            }
        };
        line.into_iter().enumerate().map(slide).collect()
    }

    /// How far what is at this column still is from its place, and the segment
    /// that it shows in.
    fn lag<'s>(&self, col: f32, slides: &'s [Slide], cell: Cell) -> (i32, Option<&'s Slide>) {
        if self.grown >= 1.0 {
            return (0, None);
        }
        let Some((last, (_, end))) = slides.last().and_then(|s| Some((s, s.name?))) else {
            // The text keeps its distance from the left side.
            let wider = self.scene.frame_target(cell).w - self.line.rect(0).w;
            return ((wider as f32 / 2.0 * (1.0 - self.grown)).round() as i32, None);
        };
        let on = |s: &&Slide| s.name.is_some_and(|(from, to)| col >= from && col < to);
        if let Some(s) = slides.iter().find(on) {
            return (s.shift, Some(s));
        }
        // The time follows the last name.
        let (ox, _) = self.scene.origin(cell, self.centre, 0);
        let bare = if self.line.is_shown(slides.len() - 1) { 0 } else { cell.w };
        let place = ox + (end * cell.w as f32).round() as i32 - bare;
        (last.rect.x + last.rect.w - place, None)
    }

    /// Where the characters of the time are, on its way from the line to the
    /// clock of this view, and the clock itself.
    fn clock(&self, cell: Cell, places: Vec<f32>) -> Option<(&Op, impl Fn(usize) -> i32)> {
        let op = self.scene.ops.iter().find(|op| self.is_time(op))?;
        let (ox, _) = self.scene.origin(cell, self.centre, self.top);
        let at = move |i: usize| {
            let from = self.line.time_at(self.centre, i) as f32;
            let to = ox as f32 + (op.col() * cell.w as f32 + places[i]).round();
            (from + (to - from) * self.grown).round() as i32
        };
        Some((op, at))
    }

    /// The time of the line. If this view has no clock, it stays at the right
    /// side and fades.
    fn time(&self, canvas: &mut Canvas, fonts: &mut Fonts) {
        let (line, cell, small) = (self.line, fonts.cell(), fonts.small());
        let from = line.time_color(self.theme);
        let places = fonts.places(&line.time, fonts.size());
        if let Some((Op::Text { row, color, .. }, at)) = self.clock(cell, places) {
            let go = |a: f32, b: f32| a + (b - a) * self.grown;
            let size = go(small, fonts.size()).round();
            let (_, oy) = self.scene.origin(cell, self.centre, self.top);
            let to = oy as f32 + row * cell.h as f32 + fonts.middle(fonts.size());
            let middle = go(self.top as f32 + line.middle(), to);
            fonts.time(canvas, &line.time, size, at, middle, from.mix(*color, self.grown));
        } else if self.grown < 0.5 {
            let color = from.mix(self.theme.base, part(self.grown, 0.1, 0.5));
            let wider = (self.frame.w - line.rect(0).w) / 2;
            let middle = self.top as f32 + line.middle() + self.grown * cell.h as f32 / 2.0;
            let at = |i| line.time_at(self.centre, i) + wider;
            fonts.time(canvas, &line.time, small, at, middle, color);
        }
    }

    fn is_time(&self, op: &Op) -> bool {
        // Without a line there is no time that could move.
        let time = Some(&self.line.time).filter(|time| !time.is_empty() && self.grown < 1.0);
        matches!(op, Op::Text { text, .. } if Some(text) == time)
    }

    fn sweep(&self, col: f32, row: f32) -> Sweep {
        if self.reveal >= 1.0 {
            return Sweep::Done;
        }
        let cols = self.scene.cols.max(1.0);
        let rows = self.scene.rows.max(1.0);
        // Left to right, each row slightly behind the one above it.
        let due = 0.7 * (col / cols) + 0.2 * (row / rows);
        let ahead = self.reveal - due;
        if ahead < 0.0 {
            Sweep::Pending
        } else if ahead < 0.1 {
            Sweep::Head
        } else {
            Sweep::Done
        }
    }

    pub fn draw(&self, canvas: &mut Canvas, fonts: &mut Fonts) {
        let t = self.theme;
        let cell = fonts.cell();
        let outer = self.rect();
        canvas.set_clip(outer);
        canvas.fill(outer, t.base);

        let u = |length: i32| cell.px(length);
        let corner = t.corner(cell.scale);
        let margin = u(self.scene.border.margin());
        let line = Rect::new(
            outer.x + margin,
            outer.y + self.frame.inset,
            outer.w - 2 * margin,
            outer.h - self.frame.inset - margin,
        );

        let width = if self.scene.frame.is_some() { LINE } else { self.scene.border.width() };
        let width = u(width);
        let inside = line.inset(width).intersect(&outer);
        // Nothing may slide below the time on the way.
        let places = fonts.places(&self.line.time, fonts.size());
        let until =
            self.clock(cell, places).map_or(inside.x + inside.w, |(_, at)| at(0) - cell.w / 2);
        let inside = Rect { w: inside.w.min(until - inside.x), ..inside };
        canvas.set_clip(inside);
        let (ox, oy) = self.scene.origin(cell, self.centre, self.top);
        let ox = ox + self.shift;
        let slides = if self.grown < 1.0 { self.slides(cell) } else { Vec::new() };
        // A single line of text stays in the middle while the box grows.
        let single = self.scene.rows <= 1.0 && self.scene.title.is_empty();
        let higher = self.scene.frame_target(cell).h - self.line.rect(0).h;
        let rise = if single { higher as f32 / 2.0 * (1.0 - self.grown) } else { 0.0 };
        let oy = oy - rise.round() as i32;
        let px = |col: f32| ox + (col * cell.w as f32).round() as i32;
        let py = |row: f32| oy + (row * cell.h as f32).round() as i32;

        // Sliders answer by moving, dots by growing, items by taking the
        // focus. The rest lights up.
        let answers = |h: &Hit| {
            h.focus.is_some()
                || h.row < 0.0
                || h.row >= self.scene.rows
                || matches!(
                    h.click,
                    Some(Action::VolumeSlider
 | Action::LightSlider
 | Action::SeekSlider
 | Action::Pick(_))
                )
                // A whole notification, which unfolds.
                || h.rows > 1.3
        };
        if let Some(h) = self.hover.filter(|h| !answers(h)) {
            let (x, y) = (px(h.col), py(h.row));
            let (right, bottom) = (px(h.col + h.cols), py(h.row + h.rows));
            // As high as a chip, which may be next to it.
            let inset = chip_inset(cell);
            let r = Rect::new(x, y + inset, right - x, bottom - y - 2 * inset);
            canvas.soft(r, corner, t.faint.mix(t.base, 0.45));
        }

        let mut gauges = self.gauges.iter();
        // The time comes from the line, so it is drawn on top of all this.
        for op in self.scene.ops.iter().filter(|op| !self.is_time(op)) {
            let (lag, part) = self.lag(op.col(), &slides, cell);
            let px = |col: f32| px(col) + lag;
            let ox = ox + lag;
            if self.grown < 1.0 {
                let part = part.map(|s| match s.chip {
                    true => s.rect,
                    false => Rect { y: outer.y, h: outer.h, ..s.rect },
                });
                canvas.set_clip(part.map_or(inside, |part| part.intersect(&inside)));
            }
            match op {
                Op::Text { col, row, text, color, bold, bg, shine, on_grid } => {
                    let run = fonts.run(text, *bold, *on_grid);
                    // Text that brings no space of its own gets some.
                    let spaced = text.starts_with(' ') && text.ends_with(' ');
                    let tight = if spaced { 0 } else { u(4) };
                    if let Some(bg) = bg.filter(|_| self.sweep(*col, *row) == Sweep::Done) {
                        let wide = run.wide.round() as i32 + 2 * tight;
                        let (y, h) = (py(*row) + chip_inset(cell), cell.h - 2 * chip_inset(cell));
                        let whole = Rect::new(px(*col) - tight, y, wide, h);
                        // On the way, its corners are those of the part to see.
                        let part = part.filter(|s| s.chip && t.round);
                        canvas.soft(part.map_or(whole, |s| s.rect), corner, bg);
                    }
                    let start = (ox as f32 + col * cell.w as f32, py(*row));
                    for (i, mark) in run.marks.iter().enumerate() {
                        let at = mark.at / cell.w as f32;
                        match self.sweep(col + at, *row) {
                            Sweep::Pending => {}
                            Sweep::Head => {
                                if !mark.is_space(text) {
                                    let (x, y) = (px(col + at), start.1 + u(3));
                                    let wide = mark.wide.round() as i32;
                                    canvas.fill(Rect::new(x, y, wide, cell.h - 2 * u(3)), t.faint);
                                }
                            }
                            Sweep::Done => {
                                let lit = match (shine, self.shine) {
                                    (Some(to), Some(time)) if t.shine == Shine::Letters => {
                                        let lit = lit_letter(i, run.marks.len(), time);
                                        if lit { *to } else { *color }
                                    }
                                    (Some(to), Some(time)) => {
                                        color.mix(*to, light(at, run.wide / cell.w as f32, time))
                                    }
                                    _ => *color,
                                };
                                fonts.mark(canvas, start, text, mark, *bold, lit);
                            }
                        }
                    }
                }
                Op::Gauge { col, row, blocks, over: place, value, color } => {
                    let value = gauges.next().unwrap_or(value).max(0.0);
                    let (full, over) = lit_blocks(value, *blocks, *place);
                    let hot = if *color == t.dim { t.dim } else { t.clay };
                    let pitch = pitch(cell);
                    let block = pitch - u(2);
                    let more = if let Over::Beyond(more) = place { *more } else { 0 };
                    if t.round {
                        // All in one, without blocks.
                        let there =
                            |i: &i32| self.sweep(col + *i as f32 * BLOCK, *row) != Sweep::Pending;
                        let shown = (0..(*blocks + more) as i32).take_while(there).count() as i32;
                        let shown = (shown * pitch - u(2)).max(0);
                        let (y, h) = (py(*row) + u(7), cell.h - 2 * u(7));
                        let parts = [(1e3, t.faint), (full + over, hot), (full, *color)];
                        for (upto, color) in parts {
                            let w = ((upto * pitch as f32).round() as i32).min(shown);
                            if w > 0 {
                                // A circle is the least there can be.
                                let r = Rect::new(px(*col), y, w.max(h), h);
                                canvas.soft(r, h as f32, color);
                            }
                        }
                        continue;
                    }
                    for i in 0..(*blocks + more) as i32 {
                        if self.sweep(col + i as f32 * BLOCK, *row) == Sweep::Pending {
                            continue;
                        }
                        // The last block is lit in part, like the partial
                        // block characters of a terminal.
                        let upto = |end: f32| {
                            ((end - i as f32).clamp(0.0, 1.0) * block as f32).round() as i32
                        };
                        let (lit, more) = (upto(full), upto(full + over));
                        let (y, h) = (py(*row) + u(5), cell.h - 2 * u(5));
                        let r = Rect::new(px(*col) + i * pitch, y, block, h);
                        canvas.fill(r, t.faint);
                        // By its place, so that nothing flickers as the value
                        // changes.
                        let shade = if i % 2 == 1 { SHADED } else { 0.0 };
                        let shaded = |c: Rgb| c.mix(Rgb(0, 0, 0), shade);
                        canvas.fill(Rect { w: more, ..r }, shaded(hot));
                        canvas.fill(Rect { w: lit, ..r }, shaded(*color));
                    }
                }
                Op::Track { col, row, cells, value, color, handle } => {
                    let w = (cells * cell.w as f32).round() as i32;
                    let y = py(*row) + cell.h / 2 - u(1);
                    let lit = (value.clamp(0.0, 1.0) * w as f32).round() as i32;
                    let shown = (self.reveal * w as f32) as i32;
                    let lit = lit.min(shown);
                    canvas.soft(Rect::new(px(*col), y, shown, u(2)), corner, t.faint);
                    canvas.soft(Rect::new(px(*col), y, lit, u(2)), corner, *color);
                    if *handle && t.round {
                        let r = Rect::new(px(*col) + lit - u(4), y - u(3), u(8), u(2) + 2 * u(3));
                        canvas.soft(r, r.h as f32, *color);
                    } else if *handle {
                        let x = px(*col) + lit - u(1);
                        canvas.fill(Rect::new(x, y - u(4), u(3), u(2) + 2 * u(4)), *color);
                    }
                }
                Op::Bars { col, row, levels, color } => {
                    // Quantised to whole steps, like a hardware level meter.
                    let steps = 5;
                    let step = ((cell.h * 3 + 11) / 23).max(2);
                    let pitch = ((cell.w * 5 + 4) / 9).max(2);
                    let bottom = py(*row) + cell.h / 2 + (steps * step) / 2;
                    for (i, level) in levels.iter().enumerate() {
                        let x = px(*col) + i as i32 * pitch;
                        if t.round {
                            let w = (pitch - u(2)).max(1);
                            let most = (steps * step) as f32;
                            let h = ((level.clamp(0.0, 1.0) * most).round() as i32).max(w);
                            canvas.soft(Rect::new(x, bottom - h, w, h), w as f32, *color);
                            continue;
                        }
                        let on = (level.clamp(0.0, 1.0) * steps as f32).ceil().max(1.0) as i32;
                        for s in 0..on {
                            let y = bottom - (s + 1) * step;
                            canvas.fill(Rect::new(x, y, pitch - u(1), step - u(1)), *color);
                        }
                    }
                }
                Op::Matrix { col, row, text, span, color, cursor } => {
                    // Between two characters goes one dot and a bit.
                    let dots: i32 =
                        text.chars().map(|c| if c == ':' { 2 } else { MATRIX.0 + 1 }).sum();
                    let dots = if *cursor { dots + MATRIX.0 + 1 } else { dots };
                    let pitch = ((span * cell.w as f32 / dots.max(1) as f32) as i32).max(2);
                    if t.round {
                        // As high as the dots would be.
                        let size = (MATRIX.1 * pitch - u(1)) as f32 / DIGIT;
                        let bottom = py(*row) as f32 + size * DIGIT;
                        // All are as wide, or a timer would shake.
                        let digit = fonts.clean_width('0');
                        // The first one starts where the text below does.
                        let first = text.chars().next().map_or(digit, |c| fonts.clean_width(c));
                        let mut x = px(*col) as f32 - (digit - first) / 2.0 * size;
                        for c in text.chars() {
                            let own = fonts.clean_width(c);
                            let wide = if c.is_ascii_digit() { digit } else { own };
                            let col = (x - ox as f32) / cell.w as f32;
                            if self.sweep(col, *row) != Sweep::Pending {
                                let at = (x + (wide - own) / 2.0 * size, bottom);
                                fonts.draw_clean(canvas, c, size, at, (*color, 1.0));
                            }
                            x += wide * size;
                        }
                        if *cursor && self.cursor_on {
                            let (x, y) = (x.round() as i32 + u(2), py(*row));
                            let r = Rect::new(x, y, u(2), MATRIX.1 * pitch - u(1));
                            canvas.soft(r, corner, *color);
                        }
                        continue;
                    }
                    let size = pitch - u(1);
                    let mask = dot(size);
                    let (mut x, y) = (px(*col), py(*row));
                    for c in text.chars() {
                        let wide = if c.is_ascii_digit() { MATRIX.0 } else { 1 };
                        for at in 0..wide {
                            let left = x + at * pitch;
                            if self.sweep((left - ox) as f32 / cell.w as f32, *row)
                                == Sweep::Pending
                            {
                                continue;
                            }
                            for r in 0..MATRIX.1 {
                                let Some(lit) = lit(c, at, r) else { continue };
                                let color = if lit { *color } else { t.faint };
                                canvas.mask(left, y + r * pitch, size, size, &mask, color);
                            }
                        }
                        x += (wide + 1) * pitch + pitch / 4;
                    }
                    if *cursor {
                        // All dots of the next digit, as the block of a terminal.
                        let color = if self.cursor_on { *color } else { t.faint };
                        for at in 0..MATRIX.0 * MATRIX.1 {
                            let (left, top) = (at % MATRIX.0 * pitch, at / MATRIX.0 * pitch);
                            canvas.mask(x + left, y + top, size, size, &mask, color);
                        }
                    }
                }
                Op::Rule { col, row, cells } => {
                    let y = py(*row) - u(1);
                    let (x, w) = match cells {
                        Some(n) => (px(*col), (n * cell.w as f32).round() as i32),
                        None => (line.x, line.w),
                    };
                    canvas.fill(Rect::new(x, y, w, u(1)), t.faint);
                }
                Op::Cursor { col, row } => {
                    if self.cursor_on {
                        // A block covers one letter, which here could be any width.
                        let wide = if fonts.free() { u(2) } else { cell.w };
                        let r = Rect::new(px(*col), py(*row) + u(2), wide, cell.h - 2 * u(2));
                        canvas.fill(r, t.bright);
                    }
                }
                Op::Dot { col, row, color } => {
                    let r = Rect::new(px(*col) - u(2), py(*row) + cell.h - u(3), 2 * u(2), u(2));
                    canvas.soft(r, corner, *color);
                }
                Op::Outline { col, row, cells, color } => {
                    let inset = chip_inset(cell);
                    let (x, y) = (px(*col), py(*row) + inset);
                    let (w, h) = ((cells * cell.w as f32).round() as i32, cell.h - 2 * inset);
                    let whole = Rect::new(x, y, w, h);
                    let Rect { x, y, w, h } = part.filter(|s| s.chip).map_or(whole, |s| s.rect);
                    let thin = u(1);
                    if t.round {
                        canvas.ring(Rect { x, y, w, h }, corner, thin, *color);
                        continue;
                    }
                    canvas.fill(Rect::new(x, y, w, thin), *color);
                    canvas.fill(Rect::new(x, y + h - thin, w, thin), *color);
                    canvas.fill(Rect::new(x, y, thin, h), *color);
                    canvas.fill(Rect::new(x + w - thin, y, thin, h), *color);
                }
                Op::Mark { col, row } => {
                    let (x, y) = (px(*col) - u(9), py(*row) + u(3));
                    canvas.soft(Rect::new(x, y, u(3), cell.h - 2 * u(3)), corner, t.bright);
                }
                Op::Select { col, row, cells } => {
                    let wide = (cells * cell.w as f32).round() as i32 + 2 * u(8);
                    let r = Rect::new(px(*col) - u(8), py(*row), wide, cell.h);
                    canvas.soft(r, corner, t.faint);
                    if !t.round {
                        canvas.fill(Rect::new(r.x, r.y, u(3), r.h), t.bright);
                    }
                }
            }
        }
        self.finish(canvas, fonts, outer, line, &slides);
    }

    /// The frame goes on top of the content, which may still be wider than the
    /// box while it grows.
    fn finish(
        &self,
        canvas: &mut Canvas,
        fonts: &mut Fonts,
        outer: Rect,
        line: Rect,
        slides: &[Slide],
    ) {
        let t = self.theme;
        // The outline is there early, as it is what one sees growing.
        let early = |c: Rgb| t.base.mix(c, part(self.grown, 0.0, 0.4));
        let color = early(self.scene.frame.unwrap_or(t.bright));
        let cell = fonts.cell();
        canvas.set_clip(outer);
        let shape = self.shape(outer);
        if self.scene.border == Border::Frame && line.h > 0 {
            let shape = Rounded::new(line, self.radius * self.scale);
            canvas.rounded_frame(&shape, cell.px(LINE), color, t.base);
        }
        self.labels(canvas, fonts, outer, line);
        self.dots(canvas, cell, line);
        if self.grown < 1.0 {
            canvas.set_clip(outer);
            let share = 1.0 - part(self.grown, 0.35, 0.85);
            let slides: Vec<_> = slides.iter().map(|s| (s.rect, s.color)).collect();
            canvas.veil(outer, t.base, &slides, t.corner(cell.scale), share);
            self.time(canvas, fonts);
        }
        let (wide, color) = match (self.scene.border, self.scene.frame) {
            (Border::Frame, _) => (0, color),
            // The line has no outline.
            _ if self.grown <= 0.0 => (0, color),
            (Border::Edge, _) | (_, Some(_)) => (LINE, color),
            (Border::Hairline, _) => (1, early(t.dim.mix(t.base, 0.35))),
            (Border::None, _) => (0, color),
        };
        let wide = cell.px(wide);
        if wide > 0 {
            canvas.rounded_frame(&shape, wide, color, color);
        }
        canvas.cut(&shape);
        canvas.set_clip(outer.inset(-cell.px(canvas::SHADOW)));
        canvas.ears(outer, self.ears(), wide, color, t.base);
        if self.scene.border == Border::None {
            canvas.shadow(&shape, self.grown, self.scale);
        }
    }

    /// Page dots, two cells apart. `Scene::page_dots` places their hits.
    fn dots(&self, canvas: &mut Canvas, cell: Cell, line: Rect) {
        let Some((lit, count)) = self.scene.dots else { return };
        let u = |length: i32| cell.px(length);
        let pitch = 2 * cell.w;
        let x = self.centre - count as i32 * cell.w;
        let on_line = self.scene.border == Border::Frame;
        let bottom = line.y + line.h;
        let y = if on_line { bottom - u(LINE) / 2 - u(2) } else { bottom - u(11) };
        if on_line {
            let gap = Rect::new(x - cell.w, y, count as i32 * pitch + 2 * cell.w, u(4));
            canvas.fill(gap, self.theme.base);
        }
        // The hits of the dots are the last ones, in order.
        let first = self.scene.hits.len() - count;
        for i in 0..count {
            let hovered = self.hover.is_some_and(|h| *h == self.scene.hits[first + i]);
            let (w, color) = match (i == lit, hovered) {
                (true, _) => (12, self.theme.bright),
                (_, true) => (8, self.theme.text),
                _ => (4, self.theme.dim),
            };
            let (w, h) = (u(w), u(4));
            let r = Rect::new(x + i as i32 * pitch + (pitch - w) / 2, y, w, h);
            canvas.soft(r, self.theme.corner(cell.scale), color);
        }
    }

    /// Labels interrupt the top frame line, as in terminal box drawing.
    fn labels(&self, canvas: &mut Canvas, fonts: &mut Fonts, outer: Rect, line: Rect) {
        let t = self.theme;
        let cell = fonts.cell();
        let on_line = self.scene.border == Border::Frame;
        let thick = cell.px(LINE);
        let y = if on_line { line.y + thick / 2 - cell.h / 2 } else { line.y + cell.px(HEADING) };
        // Square corners leave room to line labels up with the content. Round
        // ones push them one cell in.
        let grid_start = thick + cell.px(PAD_X);
        // It opens the full tool, and says so by lighting up.
        let hovered = self.hover.is_some_and(|h| h.click == Some(Action::OpenTool) && h.row < 0.0);
        let lead = if !on_line {
            grid_start + cell.px(MARGIN) - cell.w
        } else if self.radius < 6.0 {
            grid_start - cell.w
        } else {
            grid_start.max((self.radius * self.scale) as i32)
        };
        // In a small box with large corners, the title goes in the middle rather
        // than missing. Labels have a cell on either side.
        let px = |cells: f32| (cells * cell.w as f32).round() as i32;
        let long = |text: &str| px(wide_bold(text) + 2.0);
        let title: i32 = self.scene.title.iter().map(|(text, _)| long(text)).sum();
        let lead = lead.min((line.w - title).max(0) / 2);
        let end = line.x + line.w - lead;
        let mut label = |canvas: &mut Canvas, x: i32, text: &str, color: Rgb| {
            let w = long(text);
            if x + w > end || x < line.x + lead {
                return;
            }
            if on_line {
                canvas.fill(Rect::new(x, line.y, w, thick), t.base);
            }
            let run = fonts.run(text, true, false);
            for mark in &run.marks {
                fonts.mark(canvas, ((x + cell.w) as f32, y), text, mark, true, color);
            }
        };
        canvas.set_clip(outer);
        let mut x = line.x + lead;
        for (text, color) in &self.scene.title {
            // Next to the content, the name of a slide should not compete.
            let quiet = !on_line && self.scene.dots.is_some();
            let color = if quiet && !hovered { t.dim } else { *color };
            label(canvas, x, text, color);
            x += long(text);
        }
        if let Some((text, color)) = &self.scene.note {
            let start = end - long(text);
            if start >= x {
                label(canvas, start, text, *color);
            }
            return;
        }
        let space = wide(" ");
        let long = |(key, does): &(&str, &str)| wide_bold(key) + space + wide(does);
        let (mut hints, mut total) = (Vec::new(), 0.0);
        for hint in &self.scene.hints {
            let more = long(hint) + if hints.is_empty() { 0.0 } else { 2.0 };
            if x + px(total + more + 2.0) > end {
                break;
            }
            total += more;
            hints.push(hint);
        }
        if hints.is_empty() {
            return;
        }
        let start = end - px(total + 2.0);
        if on_line {
            canvas.fill(Rect::new(start, line.y, px(total + 2.0), thick), t.base);
        }
        let shown = (total * self.hinted).ceil();
        let mut at = 0.0;
        for (key, does) in hints {
            for (text, bold, color) in [(key, true, t.text), (does, false, t.dim)] {
                let run = fonts.run(text, bold, false);
                let x = start as f32 + (at + 1.0) * cell.w as f32;
                let seen = |mark: &&Mark| at + mark.at / (cell.w as f32) < shown;
                for mark in run.marks.iter().filter(seen) {
                    fonts.mark(canvas, (x, y), text, mark, bold, color);
                }
                at += run.wide / cell.w as f32 + if bold { space } else { 2.0 };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matrix_digits_fit_and_differ() {
        for (n, rows) in DIGITS.iter().enumerate() {
            assert!(rows.iter().all(|r| *r > 0 && r >> MATRIX.0 == 0), "{n}");
            assert!(!DIGITS[..n].contains(rows), "{n}");
        }
    }

    #[test]
    fn letters_light_up_one_by_one() {
        let lit = |step: u32| -> String {
            let time = shining(LETTER * step, &Theme::default());
            (0..4).map(|at| if lit_letter(at, 4, time) { '#' } else { '.' }).collect()
        };
        let all: Vec<String> = (0..15).map(lit).collect();
        let expected = "
            .... #... ##.. ###. #### #### #### #### .### ..## ...# .... .... .... ....";
        assert_eq!(all, expected.split_whitespace().collect::<Vec<_>>());
    }

    #[test]
    fn a_light_passes_over_the_whole_text() {
        let lit =
            |time: f32| -> Vec<f32> { (0..10).map(|at| light(at as f32, 10.0, time)).collect() };
        // It is out of sight when it starts, and during the break.
        assert!(lit(0.0).iter().chain(&lit(0.95)).all(|l| *l < 0.05), "{:?}", lit(0.95));
        let brightest = |time| {
            let all = lit(time);
            (0..10).max_by(|a, b| all[*a].total_cmp(&all[*b])).unwrap()
        };
        assert_eq!([0.23, 0.43, 0.68].map(brightest), [0, 4, 9]);
        // No steps that anyone could see.
        for frame in 0..60 {
            let (a, b) = (lit(frame as f32 * 0.04), lit((frame + 1) as f32 * 0.04));
            assert!(a.iter().zip(&b).all(|(a, b)| (a - b).abs() < 0.35));
        }
    }

    #[test]
    fn a_gauge_goes_on_after_100_percent() {
        let px = |(a, b): (f32, f32)| ((a * 10.0).round() as i32, (b * 10.0).round() as i32);
        let beyond = Over::Beyond(BEYOND);
        // With room after it, each step of a key is one more block.
        assert_eq!(px(lit_blocks(0.5, 20, beyond)), (100, 0));
        assert_eq!(px(lit_blocks(1.0, 20, beyond)), (200, 0));
        assert_eq!(px(lit_blocks(1.05, 20, beyond)), (200, 10));
        assert_eq!(px(lit_blocks(1.5, 20, beyond)), (200, 100));
        assert_eq!(px(lit_blocks(1.5252, 20, beyond)), (200, 110));
        // On its way back to 100% that room may be gone already.
        assert_eq!(px(lit_blocks(1.2, 20, Over::Beyond(0))), (200, 0));
        // Without, the blocks up to 100% make room, and never jump.
        assert_eq!(px(lit_blocks(1.0, 20, Over::Within)), (200, 0));
        assert_eq!(px(lit_blocks(1.05, 20, Over::Within)), (130, 6));
        assert_eq!(px(lit_blocks(1.5252, 20, Over::Within)), (130, 70));
        let near = lit_blocks(1.001, 20, Over::Within);
        assert!(near.0 > 19.8 && near.1 < 0.1, "{near:?}");
        // Louder than anything here can set it.
        assert_eq!(px(lit_blocks(2.5, 20, Over::Within)), (130, 70));
    }

    #[test]
    fn every_second_block_is_darker() {
        let (t, line) = (Theme::default(), Line::none(1.0));
        let mut fonts = Fonts::new("no such font", "no such font", 15.0);
        let cell = fonts.cell();
        // The colour at the left end of each block, and at its right end.
        let mut blocks = |value: f32| {
            let mut scene =
                Scene { cols: 40.0, rows: 1.0, border: Border::None, ..Scene::default() };
            scene.slider((0.0, 0.0), 20, (value, t.aqua), None);
            let frame = scene.frame_target(cell);
            let (w, h) = (frame.w, frame.h);
            let (x, y) = scene.origin(cell, w / 2, 0);
            let mut data = vec![0; (w * h * 4) as usize];
            let paint = Paint {
                scene: &scene,
                theme: &t,
                frame,
                centre: w / 2,
                top: 0,
                shift: 0,
                reveal: 1.0,
                cursor_on: true,
                hinted: 1.0,
                shine: None,
                gauges: &[],
                hover: None,
                radius: 0.0,
                scale: 1.0,
                line: &line,
                grown: 1.0,
            };
            paint.draw(&mut Canvas::new(&mut data, w, h), &mut fonts);
            let at = |x: i32| {
                let px = &data[(((y + cell.h / 2) * w + x) * 4) as usize..];
                Rgb(px[2], px[1], px[0])
            };
            let ends = |i: i32| (at(x + i * pitch(cell)), at(x + (i + 1) * pitch(cell) - 3));
            (0..20).map(ends).collect::<Vec<_>>()
        };
        let dark = |c: Rgb| c.mix(Rgb(0, 0, 0), SHADED);
        let full = blocks(1.0);
        assert_eq!(full[..2], [(t.aqua, t.aqua), (dark(t.aqua), dark(t.aqua))]);
        assert!(full.chunks(2).all(|pair| pair == &full[..2]));
        // The others stay as they are while it goes down, and the last one is
        // only lit in part.
        let less = blocks(0.475);
        assert_eq!(less[..9], full[..9]);
        assert_eq!(less[9], (dark(t.aqua), t.faint));
        assert!(less[10..].iter().all(|ends| *ends == (t.faint, t.faint)));
        // So do those above 100%.
        let loud = blocks(1.5252);
        assert_eq!(loud[..13], full[..13]);
        assert_eq!(loud[13..15], [(dark(t.clay), dark(t.clay)), (t.clay, t.clay)]);
    }

    #[test]
    fn a_dot_is_round_and_never_vanishes() {
        assert_eq!(dot(1).len(), 1);
        for size in 1..12 {
            let mask = dot(size);
            let middle = size / 2 * size + size / 2;
            assert!(mask[middle as usize] > 150, "{size}");
            assert!(mask.iter().eq(mask.iter().rev()), "{size}");
        }
        assert!(dot(9)[0] < 30);
    }
}
