//! A scene is what a view wants on screen, in character cells. Painting it
//! needs no Wayland, so every view can also be rendered to a file.

use super::{
    Canvas, Fonts, Rect, Rgb, Rounded, Theme,
    text::{Cell, cells, grid},
};
use crate::state::Action;

pub const LINE: i32 = 2;
/// Base-coloured margin outside the frame line.
const MARGIN: i32 = 4;
const PAD_X: i32 = 14;
/// Extra room below the labels in the top frame line.
const TITLE_GAP: i32 = 6;

#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    Text {
        col: f32,
        row: f32,
        text: String,
        color: Rgb,
        bold: bool,
        bg: Option<Rgb>,
    },
    /// A row of blocks, `value` of them lit.
    Gauge {
        col: f32,
        row: f32,
        cells: u16,
        value: f32,
        color: Rgb,
    },
    /// A thin progress line.
    Track {
        col: f32,
        row: f32,
        cells: u16,
        value: f32,
        color: Rgb,
    },
    /// Equaliser bars, each level from 0 to 1.
    Bars {
        col: f32,
        row: f32,
        levels: Vec<f32>,
        color: Rgb,
    },
    /// Large block digits. `span` is the width in cells to fill.
    Big {
        col: f32,
        row: f32,
        text: String,
        span: u16,
        color: Rgb,
    },
    /// Horizontal rule across `cells`, or joined to both frame edges if `None`.
    Rule {
        col: f32,
        row: f32,
        cells: Option<u16>,
    },
    /// The text cursor, drawn only in the lit half of its blink.
    Cursor {
        col: f32,
        row: f32,
    },
    /// Highlight behind a row.
    Select {
        col: f32,
        row: f32,
        cells: u16,
    },
    /// Marks the focused row in the left margin.
    Mark {
        row: f32,
    },
}

/// A clickable area, in cells.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub col: f32,
    pub row: f32,
    pub cols: f32,
    pub rows: f32,
    pub click: Option<Action>,
    /// Actions for scrolling up and down.
    pub scroll: Option<(Action, Action)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scene {
    pub cols: u16,
    pub rows: f32,
    /// Labels set into the top frame line, left aligned.
    pub title: Vec<(String, Rgb)>,
    /// Label set into the top frame line, right aligned.
    pub note: Option<(String, Rgb)>,
    /// Page dots in the bottom frame line: which one is lit, out of how many.
    pub dots: Option<(usize, usize)>,
    /// Frame colour, if not the usual one.
    pub frame: Option<Rgb>,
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
        let end = col + cells(&text) as f32;
        self.ops.push(Op::Text { col, row, text, color, bold, bg: None });
        end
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
        let end = col + cells(&text) as f32;
        self.ops.push(Op::Text { col, row, text, color: fg, bold: true, bg: Some(bg) });
        end
    }

    pub fn click(&mut self, col: f32, row: f32, cols: f32, action: Action) {
        let click = Some(action);
        self.hits.push(Hit { col, row, cols, rows: 1.0, click, scroll: None });
    }

    /// Page dots that go to these slides. Call this once the size is known.
    pub fn page_dots(&mut self, lit: usize, actions: Vec<Action>) {
        let count = actions.len();
        self.dots = Some((lit, count));
        let start = self.cols as f32 / 2.0 - count as f32;
        for (i, action) in actions.into_iter().enumerate() {
            self.click(start + 2.0 * i as f32, self.rows, 2.0, action);
        }
    }

    fn titled(&self) -> bool {
        !self.title.is_empty() || self.note.is_some()
    }

    /// Distance from the frame line to the text area.
    fn pad_top(&self) -> i32 {
        LINE + self.pad_y + if self.titled() { TITLE_GAP } else { 0 }
    }

    /// Size and frame position this scene settles at.
    pub fn frame_target(&self, cell: Cell) -> Frame {
        let inset = if self.titled() { cell.h / 2 - 1 } else { MARGIN };
        Frame {
            w: self.cols as i32 * cell.w + 2 * (PAD_X + LINE + MARGIN),
            h: (self.rows * cell.h as f32).round() as i32
                + self.pad_top()
                + self.pad_y
                + LINE
                + inset
                + MARGIN,
            inset,
        }
    }

    /// Top left corner of the text area for a box centred on `centre`.
    fn origin(&self, cell: Cell, centre: i32, top: i32) -> (i32, i32) {
        let target = self.frame_target(cell);
        (centre - target.w / 2 + MARGIN + LINE + PAD_X, top + target.inset + self.pad_top())
    }

    /// The hit area at a pixel position, for a settled box.
    pub fn hit(&self, cell: Cell, centre: i32, top: i32, x: f64, y: f64) -> Option<&Hit> {
        let (ox, oy) = self.origin(cell, centre, top);
        let col = (x as f32 - ox as f32) / cell.w as f32;
        let row = (y as f32 - oy as f32) / cell.h as f32;
        // Later hits are drawn on top.
        self.hits
            .iter()
            .rev()
            .find(|h| col >= h.col && col < h.col + h.cols && row >= h.row && row < h.row + h.rows)
    }

    /// Fraction along a hit area, for sliders.
    pub fn along(&self, cell: Cell, centre: i32, hit: &Hit, x: f64) -> f32 {
        let (ox, _) = self.origin(cell, centre, 0);
        let col = (x as f32 - ox as f32) / cell.w as f32;
        ((col - hit.col) / hit.cols).clamp(0.0, 1.0)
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
    /// Corner radius of the frame line. Zero is square.
    pub radius: f32,
    pub opacity: f32,
}

/// 5 row digits, the same shapes as in the `timer` script.
const DIGITS: [[&str; 5]; 10] = [
    ["#####", "#   #", "#   #", "#   #", "#####"],
    ["  #  ", " ##  ", "  #  ", "  #  ", " ### "],
    ["#####", "    #", "#####", "#    ", "#####"],
    ["#####", "    #", "#####", "    #", "#####"],
    ["#   #", "#   #", "#####", "    #", "    #"],
    ["#####", "#    ", "#####", "    #", "#####"],
    ["#####", "#    ", "#####", "#   #", "#####"],
    ["#####", "    #", "    #", "    #", "    #"],
    ["#####", "#   #", "#####", "#   #", "#####"],
    ["#####", "#   #", "#####", "    #", "#####"],
];
const COLON: [&str; 5] = [" ", "#", " ", "#", " "];

fn big_shape(c: char) -> Option<&'static [&'static str; 5]> {
    match c {
        ':' => Some(&COLON),
        _ => c.to_digit(10).map(|d| &DIGITS[d as usize]),
    }
}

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

    fn sweep(&self, col: f32, row: f32) -> Sweep {
        if self.reveal >= 1.0 {
            return Sweep::Done;
        }
        let cols = (self.scene.cols as f32).max(1.0);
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

        let line = Rect::new(
            outer.x + MARGIN,
            outer.y + self.frame.inset,
            outer.w - 2 * MARGIN,
            outer.h - self.frame.inset - MARGIN,
        );

        canvas.set_clip(line.inset(LINE).intersect(&outer));
        let (ox, oy) = self.scene.origin(cell, self.centre, self.top);
        let ox = ox + self.shift;
        let px = |col: f32| ox + (col * cell.w as f32).round() as i32;
        let py = |row: f32| oy + (row * cell.h as f32).round() as i32;

        for op in &self.scene.ops {
            match op {
                Op::Text { col, row, text, color, bold, bg } => {
                    for (at, g) in grid(text) {
                        let c = col + at as f32;
                        let (x, y) = (px(c), py(*row));
                        let wide = cells(g) as i32 * cell.w;
                        match self.sweep(c, *row) {
                            Sweep::Pending => {}
                            Sweep::Head => {
                                if g != " " {
                                    canvas.fill(Rect::new(x, y + 3, wide, cell.h - 6), t.faint);
                                }
                            }
                            Sweep::Done => {
                                if let Some(bg) = bg {
                                    canvas.fill(Rect::new(x, y, wide, cell.h), *bg);
                                }
                                fonts.draw(canvas, x, y, g, *bold, *color);
                            }
                        }
                    }
                }
                Op::Gauge { col, row, cells, value, color } => {
                    let lit = (value.clamp(0.0, 1.0) * *cells as f32).round() as u16;
                    for i in 0..*cells {
                        let c = col + i as f32;
                        if self.sweep(c, *row) == Sweep::Pending {
                            continue;
                        }
                        let color = if i < lit { *color } else { t.faint };
                        canvas.fill(Rect::new(px(c), py(*row) + 5, cell.w - 2, cell.h - 10), color);
                    }
                }
                Op::Track { col, row, cells, value, color } => {
                    let w = *cells as i32 * cell.w;
                    let y = py(*row) + cell.h / 2 - 1;
                    let lit = (value.clamp(0.0, 1.0) * w as f32).round() as i32;
                    let shown = (self.reveal * w as f32) as i32;
                    canvas.fill(Rect::new(px(*col), y, shown, 2), t.faint);
                    canvas.fill(Rect::new(px(*col), y, lit.min(shown), 2), *color);
                    canvas.fill(Rect::new(px(*col) + lit.min(shown) - 1, y - 4, 3, 10), *color);
                }
                Op::Bars { col, row, levels, color } => {
                    // Quantised to whole steps, like a hardware level meter.
                    let steps = 5;
                    let step = 3;
                    let bottom = py(*row) + cell.h / 2 + (steps * step) / 2;
                    for (i, level) in levels.iter().enumerate() {
                        let x = px(*col) + i as i32 * 5;
                        let on = (level.clamp(0.0, 1.0) * steps as f32).ceil().max(1.0) as i32;
                        for s in 0..on {
                            canvas.fill(Rect::new(x, bottom - (s + 1) * step, 4, step - 1), *color);
                        }
                    }
                }
                Op::Big { col, row, text, span, color } => {
                    let units: i32 = text
                        .chars()
                        .filter_map(big_shape)
                        .map(|s| s[0].len() as i32 + 1)
                        .sum::<i32>()
                        - 1;
                    let unit = (*span as i32 * cell.w / units.max(1)).max(1);
                    let mut x = px(*col);
                    for shape in text.chars().filter_map(big_shape) {
                        for (r, bits) in shape.iter().enumerate() {
                            for (i, b) in bits.bytes().enumerate() {
                                let cx = x + i as i32 * unit;
                                let c = (cx - ox) as f32 / cell.w as f32;
                                if b == b'#' && self.sweep(c, *row) != Sweep::Pending {
                                    let y = py(*row) + r as i32 * unit;
                                    canvas.fill(Rect::new(cx, y, unit - 1, unit - 1), *color);
                                }
                            }
                        }
                        x += (shape[0].len() as i32 + 1) * unit;
                    }
                }
                Op::Rule { col, row, cells } => {
                    let y = py(*row) - 1;
                    let (x, w) = match cells {
                        Some(n) => (px(*col), *n as i32 * cell.w),
                        None => (line.x, line.w),
                    };
                    canvas.fill(Rect::new(x, y, w, 1), t.faint);
                }
                Op::Cursor { col, row } => {
                    if self.cursor_on {
                        let r = Rect::new(px(*col), py(*row) + 2, cell.w, cell.h - 4);
                        canvas.fill(r, t.bright);
                    }
                }
                Op::Mark { row } => {
                    canvas.fill(Rect::new(ox - 9, py(*row) + 3, 3, cell.h - 6), t.bright);
                }
                Op::Select { col, row, cells } => {
                    let r = Rect::new(px(*col) - 6, py(*row), *cells as i32 * cell.w + 12, cell.h);
                    canvas.fill(r, t.faint);
                    canvas.fill(Rect::new(r.x, r.y, 3, r.h), t.bright);
                }
            }
        }
        self.finish(canvas, fonts, outer, line);
    }

    /// The frame goes on top of the content, which may still be wider than the
    /// box while it grows.
    fn finish(&self, canvas: &mut Canvas, fonts: &mut Fonts, outer: Rect, line: Rect) {
        let t = self.theme;
        let color = self.scene.frame.unwrap_or(t.bright);
        let cell_w = fonts.cell().w;
        canvas.set_clip(outer);
        let shape = Rounded::new(line, self.radius);
        canvas.rounded_frame(&shape, LINE, color, t.base);
        self.labels(canvas, fonts, outer, line);
        self.dots(canvas, cell_w, line);
        if self.radius > 0.0 {
            canvas.cut(&Rounded::new(outer, self.radius + MARGIN as f32));
        }
        canvas.fade(outer, self.opacity);
    }

    /// Page dots, two cells apart. `Scene::page_dots` places their hits.
    fn dots(&self, canvas: &mut Canvas, cell_w: i32, line: Rect) {
        let Some((lit, count)) = self.scene.dots else { return };
        let pitch = 2 * cell_w;
        let x = self.centre - count as i32 * cell_w;
        let y = line.y + line.h - LINE / 2 - 2;
        canvas
            .fill(Rect::new(x - cell_w, y, count as i32 * pitch + 2 * cell_w, 4), self.theme.base);
        for i in 0..count {
            let (w, color) = if i == lit { (12, self.theme.bright) } else { (4, self.theme.dim) };
            canvas.fill(Rect::new(x + i as i32 * pitch + (pitch - w) / 2, y, w, 4), color);
        }
    }

    /// Labels interrupt the top frame line, as in terminal box drawing.
    fn labels(&self, canvas: &mut Canvas, fonts: &mut Fonts, outer: Rect, line: Rect) {
        let t = self.theme;
        let cell = fonts.cell();
        let y = line.y + LINE / 2 - cell.h / 2;
        let left_end = line.x + line.w - cell.w.max(self.radius as i32);
        let mut label = |canvas: &mut Canvas, x: i32, text: &str, color: Rgb| {
            let w = (cells(text) as i32 + 2) * cell.w;
            if x + w > left_end || x < line.x + cell.w {
                return;
            }
            canvas.fill(Rect::new(x, line.y, w, LINE), t.base);
            for (at, g) in grid(text) {
                fonts.draw(canvas, x + (at as i32 + 1) * cell.w, y, g, true, color);
            }
        };
        canvas.set_clip(outer);
        let mut x = line.x + cell.w.max(self.radius as i32) + 2;
        for (text, color) in &self.scene.title {
            label(canvas, x, text, *color);
            x += (cells(text) as i32 + 2) * cell.w;
        }
        if let Some((text, color)) = &self.scene.note {
            let start = line.x + line.w
                - (cells(text) as i32 + 2) * cell.w
                - cell.w.max(self.radius as i32)
                - 2;
            if start > x {
                label(canvas, start, text, *color);
            }
        }
    }
}
