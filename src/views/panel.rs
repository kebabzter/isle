use jiff::{ToSpan, civil::Date};

use super::*;
use crate::{
    render::{cells, fit, scene::Op},
    state::{Action, Audio, PanelRow, Player, Timer},
};

/// Width of the controls on the left and the clock on the right.
const LEFT: u16 = 42;
const RIGHT: u16 = 20;
const GAP: u16 = 4;
/// Where values start, after the row labels.
const VALUE: f32 = 7.0;

/// Controls, clock and calendar.
pub fn scene(ui: &Ui, model: &Model, t: &Theme) -> Scene {
    let mut s = Scene {
        cols: LEFT + GAP + RIGHT,
        pad_y: 8,
        title: vec![("isle".into(), t.bright)],
        ..Scene::default()
    };
    let left = controls(&mut s, ui, model, t);
    let right = clock_and_calendar(&mut s, (LEFT + GAP) as f32, model, t);
    s.rows = left.max(right);
    s
}

fn controls(s: &mut Scene, ui: &Ui, model: &Model, t: &Theme) -> f32 {
    let on = |r: PanelRow| ui.row == r;
    let mut row = player(s, 0.0, on(PanelRow::Player), model, t);
    row = rule(s, row);

    if let Some(a) = &model.audio {
        row = audio(s, row, ui, a, t);
        row = rule(s, row);
    }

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
        s.click(0.0, row, LEFT as f32, Action::CycleLayout);
        row += 1.0;
    }
    if let Some(dnd) = model.dnd {
        label(s, row, "dnd", on(PanelRow::Dnd), t);
        switch(s, row, dnd, t.clay, t);
        s.click(0.0, row, LEFT as f32, Action::ToggleDnd);
        row += 1.0;
    }
    if let Some(net) = &model.net {
        label(s, row, "net", false, t);
        let color = if *net == Net::Offline { t.dim } else { t.blue };
        s.text(VALUE, row, net_icon(net), color);
        s.text(VALUE + 3.0, row, fit(net_label(net), 24), t.text);
        if let Net::Wifi { strength, .. } = net {
            right(s, row, &format!("{strength}%"), t.dim);
        }
        row += 1.0;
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
        row += 1.0;
    }
    row
}

fn player(s: &mut Scene, row: f32, focus: bool, model: &Model, t: &Theme) -> f32 {
    let Some(p) = &model.player else {
        label(s, row, "play", focus, t);
        s.text(VALUE, row, "not running, enter to open", t.dim);
        s.click(0.0, row, LEFT as f32, Action::StartPlayer);
        return row + 1.0;
    };
    if focus {
        s.ops.push(Op::Mark { row });
    }
    s.ops.push(Op::Bars { col: 0.0, row, levels: levels(model.beat, p.playing), color: t.green });
    let buttons = LEFT as f32 - 10.0;
    s.bold(3.0, row, fit(&p.title, buttons as usize - 4), t.bright);
    let toggle = if p.playing { "󰏤" } else { "󰐊" };
    for (i, (icon, action)) in
        [("󰒮", Action::Previous), (toggle, Action::PlayPause), ("󰒭", Action::Next)]
            .into_iter()
            .enumerate()
    {
        let col = buttons + i as f32 * 4.0;
        s.text(col, row, icon, if i == 1 { t.bright } else { t.text });
        s.click(col - 1.0, row, 4.0, action);
    }
    let by = match (p.artist.is_empty(), p.album.is_empty()) {
        (false, false) => format!("{} / {}", p.artist, p.album),
        _ => format!("{}{}", p.artist, p.album),
    };
    s.text(3.0, row + 1.0, fit(&by, LEFT as usize - 3), t.dim);
    progress(s, row + 2.0, p, model, t);
    row + 3.0
}

fn progress(s: &mut Scene, row: f32, p: &Player, model: &Model, t: &Theme) {
    let at = p.position_at(model.instant);
    s.text(0.0, row, clock(at.as_secs() as i64), t.dim);
    if p.length.is_zero() {
        return;
    }
    let total = clock(p.length.as_secs() as i64);
    right(s, row, &total, t.dim);
    let start = VALUE;
    let track = LEFT - start as u16 - cells(&total) as u16 - 2;
    let value = at.as_secs_f32() / p.length.as_secs_f32();
    s.ops.push(Op::Track { col: start, row, cells: track, value, color: t.green });
}

fn audio(s: &mut Scene, mut row: f32, ui: &Ui, a: &Audio, t: &Theme) -> f32 {
    label(s, row, "vol", ui.row == PanelRow::Volume, t);
    s.click(0.0, row, VALUE, Action::ToggleMute);
    let color = if a.muted { t.dim } else { t.aqua };
    let cells = LEFT - VALUE as u16 - 6;
    s.ops.push(Op::Gauge { col: VALUE, row, cells, value: a.volume, color });
    s.click(VALUE, row, cells as f32, Action::Volume(0.0));
    s.hits.last_mut().unwrap().scroll = Some((Action::VolumeStep(0.05), Action::VolumeStep(-0.05)));
    let text = if a.muted { "mute".into() } else { format!("{}%", a.percent()) };
    right(s, row, &text, t.bright);
    row += 1.0;

    label(s, row, "out", ui.row == PanelRow::Output, t);
    let name = fit(a.sink_label(), LEFT as usize - VALUE as usize - 6);
    if a.sinks.len() > 1 {
        s.text(VALUE, row, "<", t.dim);
        s.text(VALUE + 2.0, row, name, t.text);
        right(s, row, ">", t.dim);
        s.click(VALUE - 1.0, row, 3.0, Action::CycleSink(-1));
        s.click(VALUE + 2.0, row, LEFT as f32 - VALUE - 2.0, Action::CycleSink(1));
    } else {
        s.text(VALUE, row, name, t.text);
    }
    row += 1.0;

    if let Some(muted) = a.mic_muted {
        label(s, row, "mic", ui.row == PanelRow::Mic, t);
        switch(s, row, !muted, t.aqua, t);
        s.click(0.0, row, LEFT as f32, Action::ToggleMic);
        row += 1.0;
    }
    row
}

fn clock_and_calendar(s: &mut Scene, col: f32, model: &Model, t: &Theme) -> f32 {
    let time = model.now.strftime("%H:%M").to_string();
    s.ops.push(Op::Big { col, row: 0.1, text: time, span: RIGHT, color: t.bright });
    let mut row = 2.0;
    if let Some(left) = model.timer_left() {
        let paused = matches!(model.timer, Some(Timer::Paused(_)));
        let (icon, color) = if paused { ("󰏤", t.dim) } else { ("󰔛", t.bright) };
        s.text(col, row, icon, color);
        s.text(col + 3.0, row, clock(left), color);
        row += 1.0;
    }
    let today = model.now.date();
    let head = today.strftime("%A %d").to_string().to_lowercase();
    s.bold(col, row, head, t.plum);
    let month = today.strftime("%b").to_string().to_lowercase();
    s.text(col + RIGHT as f32 - 3.0, row, month, t.plum);
    row += 1.2;

    for (i, name) in ["mo", "tu", "we", "th", "fr", "sa", "su"].into_iter().enumerate() {
        s.text(col + i as f32 * 3.0, row, name, t.dim);
    }
    for (week, day) in month_grid(today) {
        let x = col + day.weekday().to_monday_zero_offset() as f32 * 3.0;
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

fn rule(s: &mut Scene, row: f32) -> f32 {
    s.ops.push(Op::Rule { col: 0.0, row: row + 0.25, cells: Some(LEFT) });
    row + 0.5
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
    s.text(LEFT as f32 - cells(text) as f32, row, text, color);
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
