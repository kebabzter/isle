use jiff::{ToSpan, civil::Date};

use super::*;
use crate::{
    render::{cells, fit, scene::Op},
    state::{Action, PanelRow, Slide, Timer},
};

/// Width of the slides, except for the calendar.
const WIDTH: u16 = 34;
const CALENDAR: u16 = 20;
/// Where values start, after the row labels.
const VALUE: f32 = 5.0;
/// Distance between rows. A bit more than a line, to let them breathe.
const STEP: f32 = 1.35;

/// One slide of the panel.
pub fn scene(ui: &Ui, model: &Model, t: &Theme) -> Scene {
    let slide = ui.slide(model);
    let mut s = Scene {
        cols: WIDTH,
        pad_y: 9,
        title: vec![(slide.name().into(), t.bright)],
        ..Scene::default()
    };
    let row = ui.row(model);
    s.rows = match slide {
        Slide::Music => music(&mut s, model, t),
        Slide::Sound => sound(&mut s, row, model, t),
        Slide::Time => time(&mut s, model, t),
        Slide::System => system(&mut s, row, model, t),
    };
    let slides = Slide::available(model);
    let lit = slides.iter().position(|s| *s == slide).unwrap_or(0);
    s.page_dots(lit, slides.into_iter().map(Action::Show).collect());
    s
}

fn music(s: &mut Scene, model: &Model, t: &Theme) -> f32 {
    let Some(p) = &model.player else { return 1.0 };
    s.ops.push(Op::Bars {
        col: 0.0,
        row: 0.0,
        levels: levels(model.beat, p.playing),
        color: t.green,
    });
    let room = WIDTH as usize - 3;
    s.bold(3.0, 0.0, fit(&p.title, room), t.bright);
    s.text(3.0, 1.0, fit(&p.artist, room), t.dim);

    let row = 2.3;
    let at = p.position_at(model.instant);
    s.text(0.0, row, clock(at.as_secs() as i64), t.dim);
    if !p.length.is_zero() {
        let total = clock(p.length.as_secs() as i64);
        right(s, row, &total, t.dim);
        let start = cells(&total) as u16 + 2;
        let value = at.as_secs_f32() / p.length.as_secs_f32();
        let track =
            Op::Track { col: start as f32, row, cells: WIDTH - 2 * start, value, color: t.green };
        s.ops.push(track);
    }

    let row = 3.6;
    let toggle = if p.playing { "󰏤" } else { "󰐊" };
    let buttons = [("󰒮", Action::Previous), (toggle, Action::PlayPause), ("󰒭", Action::Next)];
    for (i, (icon, action)) in buttons.into_iter().enumerate() {
        let col = WIDTH as f32 / 2.0 - 6.5 + i as f32 * 6.0;
        s.text(col, row, icon, if i == 1 { t.bright } else { t.text });
        s.click(col - 2.0, row, 5.0, action);
    }
    row + 1.0
}

fn sound(s: &mut Scene, focus: Option<PanelRow>, model: &Model, t: &Theme) -> f32 {
    let Some(a) = &model.audio else { return 1.0 };
    let on = |r| focus == Some(r);

    label(s, 0.0, "vol", on(PanelRow::Volume), t);
    s.click(0.0, 0.0, VALUE, Action::ToggleMute);
    let color = volume_color(a.volume, a.muted, t);
    let cells = WIDTH - VALUE as u16 - 5;
    s.ops.push(Op::Gauge { col: VALUE, row: 0.0, cells, value: a.volume, color });
    s.click(VALUE, 0.0, cells as f32, Action::Volume(0.0));
    s.hits.last_mut().unwrap().scroll = Some((Action::VolumeStep(0.05), Action::VolumeStep(-0.05)));
    let text = if a.muted { "mute".into() } else { format!("{}%", a.percent()) };
    right(s, 0.0, &text, t.bright);

    label(s, STEP, "out", on(PanelRow::Output), t);
    s.text(VALUE, STEP, fit(a.sink_label(), WIDTH as usize - VALUE as usize - 4), t.text);
    if a.sinks.len() > 1 {
        right(s, STEP, "< >", t.dim);
        s.click(0.0, STEP, WIDTH as f32 - 2.0, Action::CycleSink(1));
        s.click(WIDTH as f32 - 4.0, STEP, 2.0, Action::CycleSink(-1));
        s.click(WIDTH as f32 - 2.0, STEP, 2.0, Action::CycleSink(1));
    }

    let Some(muted) = a.mic_muted else { return STEP + 1.0 };
    label(s, 2.0 * STEP, "mic", on(PanelRow::Mic), t);
    switch(s, 2.0 * STEP, !muted, t.aqua, t);
    s.click(0.0, 2.0 * STEP, WIDTH as f32, Action::ToggleMic);
    2.0 * STEP + 1.0
}

fn system(s: &mut Scene, focus: Option<PanelRow>, model: &Model, t: &Theme) -> f32 {
    let on = |r| focus == Some(r);
    let mut row = 0.0;
    if !model.hypr.layouts.is_empty() {
        label(s, row, "lang", on(PanelRow::Layout), t);
        let mut col = VALUE;
        for (i, name) in model.hypr.layouts.iter().enumerate() {
            let name = format!(" {name} ");
            col = if i == model.hypr.layout {
                s.inverse(col, row, name, t.base, t.text)
            } else {
                s.text(col, row, name, t.dim)
            };
        }
        s.click(0.0, row, WIDTH as f32, Action::CycleLayout);
        row += STEP;
    }
    if let Some(dnd) = model.dnd {
        label(s, row, "dnd", on(PanelRow::Dnd), t);
        switch(s, row, dnd, t.clay, t);
        s.click(0.0, row, WIDTH as f32, Action::ToggleDnd);
        row += STEP;
    }
    if let Some(net) = &model.net {
        label(s, row, "net", false, t);
        let color = if *net == Net::Offline { t.dim } else { t.blue };
        s.text(VALUE, row, net_icon(net), color);
        s.text(VALUE + 3.0, row, fit(net_label(net), 20), t.text);
        if let Net::Wifi { strength, .. } = net {
            right(s, row, &format!("{strength}%"), t.dim);
        }
        row += STEP;
    }
    if let Some(b) = &model.battery {
        label(s, row, "bat", false, t);
        s.text(VALUE, row, battery_icon(b), battery_color(b, t));
        let state = match (b.plugged, b.charging, b.minutes) {
            (true, false, _) => "plugged in".into(),
            (true, true, Some(m)) => format!("full in {}h {:02}m", m / 60, m % 60),
            (true, true, None) => "charging".into(),
            (false, _, Some(m)) => format!("{}h {:02}m left", m / 60, m % 60),
            (false, _, None) => "on battery".into(),
        };
        s.text(VALUE + 3.0, row, state, t.text);
        right(s, row, &format!("{}%", b.percent), t.dim);
        row += STEP;
    }
    (row - STEP + 1.0).max(1.0)
}

fn time(s: &mut Scene, model: &Model, t: &Theme) -> f32 {
    s.cols = CALENDAR;
    let text = model.now.strftime("%H:%M").to_string();
    s.ops.push(Op::Big { col: 0.0, row: 0.1, text, span: CALENDAR, color: t.bright });
    let mut row = 2.2;
    if let Some(left) = model.timer_left() {
        let paused = matches!(model.timer, Some(Timer::Paused(_)));
        let (icon, color) = if paused { ("󰏤", t.dim) } else { ("󰔛", t.bright) };
        s.text(0.0, row, icon, color);
        s.text(3.0, row, clock(left), color);
        row += 1.0;
    }
    let today = model.now.date();
    let head = today.strftime("%A %d").to_string().to_lowercase();
    s.bold(0.0, row, head, t.plum);
    let month = today.strftime("%b").to_string().to_lowercase();
    s.text(CALENDAR as f32 - 3.0, row, month, t.plum);
    row += 1.3;

    for (i, name) in ["mo", "tu", "we", "th", "fr", "sa", "su"].into_iter().enumerate() {
        s.text(i as f32 * 3.0, row, name, t.dim);
    }
    for (week, day) in month_grid(today) {
        let x = day.weekday().to_monday_zero_offset() as f32 * 3.0;
        let y = row + 1.0 + week as f32;
        let text = format!("{:>2}", day.day());
        if day == today {
            s.inverse(x, y, text, t.base, t.plum);
        } else {
            s.text(x, y, text, if day < today { t.dim } else { t.text });
        }
    }
    let weeks = month_grid(today).last().map_or(0, |(week, _)| week + 1);
    row + 1.0 + weeks as f32
}

/// Every day of the month with its row in a calendar starting on Monday.
fn month_grid(date: Date) -> impl Iterator<Item = (usize, Date)> {
    let first = date.first_of_month();
    let lead = first.weekday().to_monday_zero_offset() as usize;
    (0..date.days_in_month() as i64)
        .map(move |i| ((lead + i as usize) / 7, first.saturating_add(i.days())))
}

fn label(s: &mut Scene, row: f32, text: &str, focus: bool, t: &Theme) {
    if focus {
        s.ops.push(Op::Mark { row });
        s.bold(0.0, row, text, t.bright);
    } else {
        s.text(0.0, row, text, t.dim);
    }
}

fn switch(s: &mut Scene, row: f32, on: bool, color: Rgb, t: &Theme) {
    let (text, color) = if on { ("[x] on", color) } else { ("[ ] off", t.dim) };
    s.text(VALUE, row, text, color);
}

fn right(s: &mut Scene, row: f32, text: &str, color: Rgb) {
    s.text(WIDTH as f32 - cells(text) as f32, row, text, color);
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    #[test]
    fn calendar_starts_on_monday_and_covers_the_month() {
        let days: Vec<_> = month_grid(date(2026, 12, 31)).collect();
        assert_eq!(days.len(), 31);
        // 1 December 2026 is a Tuesday, the 7th the first Monday.
        assert_eq!(days[0], (0, date(2026, 12, 1)));
        assert_eq!(days[6], (1, date(2026, 12, 7)));
        assert_eq!(days[30], (4, date(2026, 12, 31)));
        assert_eq!(month_grid(date(2027, 2, 10)).last().unwrap().0, 3);
    }
}
