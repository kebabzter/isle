use std::rc::Rc;

use jiff::{ToSpan, civil::Date};

use super::*;
use crate::{
    agenda::Plan,
    render::{
        fit, fit_bold,
        scene::{Hit, Op},
        wrap, wrap_bold,
    },
    state::{Action, PanelItem},
};

/// Lines for what is planned on a day.
const LINES: usize = 4;
/// As many if one of them shows all it has.
const MORE: usize = 5;

/// Only what comes next, in one line. Returns the row below it.
pub fn next(s: &mut Scene, ui: &Ui, model: &Model, t: &Theme, y: f32) -> f32 {
    let (day, today) = (ui.day(model), model.now.date());
    let plans = model.agenda.on(day);
    let y = y + 0.5;
    s.ops.push(Op::Rule { col: 0.0, row: y - 0.12, cells: Some(s.cols) });
    let row = y + 0.2;
    let Some((at, plan)) = ui.coming(model).and_then(|at| Some((at, plans.get(at)?))) else {
        s.text(0.0, row, "nothing planned", t.dim);
        return row + 1.0;
    };
    s.hits.push(area(s.cols, row, 1.0, None, Some(Action::FocusPlan(at))));
    let mut room = s.cols;
    let more = plans.len() - at - 1;
    if more > 0 {
        let text = format!("+{more}");
        room -= wide(&text) + 2.0;
        s.text(s.cols - wide(&text), row, text, t.dim);
    }
    let mut col = 0.0;
    if day != today {
        let soon = (2..7).contains(&(day - today).get_days());
        let name =
            if soon { day.strftime("%a").to_string().to_lowercase() } else { name(day, today) };
        col = s.text(col, row, name, t.plum) + 1.0;
    }
    let col = s.text(col, row, start(plan, day, model), t.nearest(plan.color)) + 1.0;
    let now = plan.from <= model.now && !plan.all_day;
    let title = if plan.title.is_empty() { "no title" } else { &plan.title };
    let color = if now { t.bright } else { t.text };
    s.text(col, row, fit(title, room - col), color);
    row + 1.0
}

/// What is planned on the day that the calendar is at, from some row on.
/// Returns the row below it.
pub fn list(s: &mut Scene, ui: &Ui, model: &Model, t: &Theme, y: f32) -> f32 {
    let day = ui.day(model);
    let plans = model.agenda.on(day);
    let focus = match ui.item(model) {
        Some(PanelItem::Plan(at)) => Some(at),
        _ => None,
    };
    let y = y + 0.5;
    s.ops.push(Op::Rule { col: 0.0, row: y - 0.12, cells: Some(s.cols) });
    let y = y + 0.2;
    s.text(0.0, y, name(day, model.now.date()), t.plum);

    // Where the titles start, after the times.
    let title = wide(model.habits.longest()) + 1.0;
    let room = s.cols - title;
    let open = focus.or_else(|| ui.coming(model));
    let block = |(i, p): (usize, &Rc<Plan>)| Block::new(p, room, open == Some(i), focus == Some(i));
    let blocks: Vec<Block> = plans.iter().enumerate().map(block).collect();
    let most = if focus.is_some() { MORE } else { LINES };
    let heights: Vec<usize> = blocks.iter().map(Block::height).collect();
    let page = page(&heights, open.unwrap_or(0), most);
    let hidden = plans.len() - page.len();
    if hidden > 0 {
        let text = format!("+{hidden}");
        s.text(s.cols - wide(&text), y, text, t.dim);
    }

    let mut row = y + 1.0;
    if plans.is_empty() {
        s.hits.push(area(s.cols, row, 1.0, Some(PanelItem::Plan(0)), None));
        if focus.is_some() {
            s.ops.push(Op::Mark { col: 0.0, row });
        }
        s.text(0.0, row, "nothing planned", t.dim);
    }
    for i in page {
        let (plan, block) = (&plans[i], &blocks[i]);
        let focused = focus == Some(i);
        let click = if focused { Action::OpenTool } else { Action::FocusPlan(i) };
        s.hits.push(area(s.cols, row, block.height() as f32, None, Some(click)));
        if focused {
            s.ops.push(Op::Mark { col: 0.0, row });
        }
        let over = plan.is_over(model.now);
        let color = if over { t.dim } else { t.nearest(plan.color) };
        s.text(0.0, row, start(plan, day, model), color);
        let color = match () {
            _ if over => t.dim,
            _ if plan.from <= model.now && !plan.all_day => t.bright,
            _ => t.text,
        };
        for line in &block.title {
            if focused {
                s.bold(title, row, &**line, t.bright);
            } else {
                s.text(title, row, &**line, color);
            }
            row += 1.0;
        }
        // The end goes below the start, and the place next to it.
        for (at, line) in block.place.iter().enumerate() {
            if at == 0 {
                s.text(0.0, row, end(plan, day, model), t.dim);
            }
            s.text(title, row, &**line, t.dim);
            row += 1.0;
        }
    }
    // Going from day to day must not make the box jump.
    let least = if ui.is_elsewhere() { LINES } else { 1 };
    row.max(y + 1.0 + least as f32)
}

fn area(cols: f32, row: f32, rows: f32, focus: Option<PanelItem>, click: Option<Action>) -> Hit {
    Hit { col: -1.0, row, cols: cols + 2.0, rows, focus, click, ..Hit::default() }
}

/// The lines about one appointment.
struct Block {
    title: Vec<String>,
    place: Vec<String>,
}

impl Block {
    /// Only an open one tells the place, and only the focus all of a long title.
    fn new(p: &Plan, room: f32, open: bool, focused: bool) -> Block {
        let title = if p.title.is_empty() { "no title" } else { &p.title };
        let mut place = match (open, focused) {
            (false, _) => Vec::new(),
            (_, true) => wrap(&p.place, room, 2),
            _ => vec![fit(&p.place, room)],
        };
        // Without a place there is still the end.
        let timed = !p.all_day && p.to > p.from;
        if open && timed && place.is_empty() {
            place.push(String::new());
        } else if !timed {
            place.retain(|line| !line.is_empty());
        }
        let title = match focused {
            true => wrap_bold(title, room, 3),
            false => vec![fit_bold(title, room)],
        };
        Block { title, place }
    }

    fn height(&self) -> usize {
        self.title.len() + self.place.len()
    }
}

/// The blocks to show, `open` among them, in at most so many lines.
fn page(heights: &[usize], open: usize, most: usize) -> std::ops::Range<usize> {
    if heights.is_empty() {
        return 0..0;
    }
    let open = open.min(heights.len() - 1);
    let (mut from, mut to, mut used) = (open, open + 1, heights[open]);
    while to < heights.len() && used + heights[to] <= most {
        used += heights[to];
        to += 1;
    }
    while from > 0 && used + heights[from - 1] <= most {
        from -= 1;
        used += heights[from];
    }
    from..to
}

fn start(p: &Plan, day: Date, model: &Model) -> String {
    match p {
        _ if p.all_day => "day".into(),
        // Since before that day.
        _ if p.from.date() < day => "…".into(),
        _ => model.habits.time(p.from),
    }
}

fn end(p: &Plan, day: Date, model: &Model) -> String {
    match p {
        _ if p.all_day || p.to == p.from => String::new(),
        _ if p.to > day.saturating_add(1.day()).at(0, 0, 0, 0) => "…".into(),
        _ => model.habits.time(p.to),
    }
}

fn name(day: Date, today: Date) -> String {
    match (day - today).get_days() {
        0 => "today".into(),
        1 => "tomorrow".into(),
        -1 => "yesterday".into(),
        _ => {
            let format = if day.year() == today.year() { "%a %-d %b" } else { "%a %-d %b %Y" };
            day.strftime(format).to_string().to_lowercase()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preview::sample;
    use jiff::civil::date;

    #[test]
    fn pages_keep_the_open_one_in_sight() {
        assert_eq!(page(&[], 0, 4), 0..0);
        assert_eq!(page(&[2, 1, 1], 0, 4), 0..3);
        assert_eq!(page(&[2, 1, 1, 1], 0, 4), 0..3);
        assert_eq!(page(&[1, 1, 1, 2], 3, 4), 1..4);
        assert_eq!(page(&[1, 1, 2, 1], 2, 4), 1..4);
        assert_eq!(page(&[1, 5, 1], 1, 4), 1..2, "too high, but shown");
        assert_eq!(page(&[1, 1], 7, 4), 0..2, "one that is gone");
    }

    #[test]
    fn days_have_short_names() {
        let today = date(2026, 12, 31);
        let name = |y, m, d| name(date(y, m, d), today);
        assert_eq!([name(2026, 12, 31), name(2027, 1, 1)], ["today", "tomorrow"]);
        assert_eq!([name(2026, 12, 30), name(2026, 12, 7)], ["yesterday", "mon 7 dec"]);
        assert_eq!(name(2027, 1, 4), "mon 4 jan 2027");
    }

    #[test]
    fn a_click_shows_all_and_another_one_opens_the_calendar() {
        let (model, mut ui) = sample("plans").unwrap();
        let clicks = |ui: &Ui| -> Vec<Action> {
            let mut s = Scene { cols: 34.0, ..Scene::default() };
            list(&mut s, ui, &model, &Theme::default(), 6.0);
            s.hits.into_iter().filter_map(|h| h.click).collect()
        };
        use Action::*;
        assert_eq!(clicks(&ui), [FocusPlan(0), FocusPlan(1), FocusPlan(2)]);
        ui.focus(PanelItem::Plan(1));
        assert_eq!(clicks(&ui), [FocusPlan(0), OpenTool, FocusPlan(2)]);
    }
}
