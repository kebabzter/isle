use jiff::{ToSpan, civil::Date};

use super::*;
use crate::{
    gesture::Target,
    render::{
        apart, fit, fit_bold, is_free,
        scene::{BLOCK, Hit, Op},
        wrap,
    },
    state::{Action, Page, PanelItem, Slide, Timer},
    tabs,
};

/// All slides are this wide, so turning them only changes the height.
const WIDTH: f32 = tabs::WIDTH as f32;
/// Blocks of the volume gauge: one for each step of the keyboard.
const BLOCKS: u16 = 20;
/// Where values start, after the labels. Letters that need no whole cell leave
/// that room to the numbers at the other end, which need more.
fn values() -> f32 {
    if is_free() { 4.0 } else { 5.0 }
}
/// Where the calendar starts.
const CALENDAR: f32 = 14.0;

/// One slide of the panel.
pub fn scene(ui: &Ui, model: &Model, t: &Theme) -> Scene {
    let slide = ui.slide();
    let mut s = Scene {
        cols: WIDTH,
        pad_y: 9,
        title: vec![(fit_bold(slide.name(), 24), t.bright)],
        ..Scene::default()
    };
    let focus = ui.item(model);
    if !matches!(slide, Slide::Own(_)) {
        let (cols, click) = (wide_bold(slide.name()) + 1.0, Some(Action::OpenTool));
        s.hits.push(Hit { col: -0.5, row: -1.2, cols, rows: 1.1, click, ..Hit::default() });
    }
    s.rows = match slide {
        Slide::Music => music(&mut s, model, t),
        Slide::Sound => sound(&mut s, focus, model, t),
        Slide::Time => time(&mut s, ui, model, t),
        Slide::Timer => timer(&mut s, ui, model, t),
        Slide::System => system(&mut s, focus, model, t),
        Slide::Load => load(&mut s, model, t),
        Slide::Inbox => inbox::slide(&mut s, ui, model, t),
        Slide::Own(name) => own(&mut s, model.pages.get(name), t),
    };
    if let Some(flash) = ui.echo() {
        s.note = Some(flash::echo(flash, model, t));
    }
    if ui.hinted && s.hints.is_empty() {
        s.hints = hints(slide, focus, model);
    }
    let slides = ui.slides(model);
    let lit = slides.iter().position(|s| *s == slide).unwrap_or(0);
    s.page_dots(lit, slides.into_iter().map(Action::Show).collect());
    s
}

/// The keys that someone may look for on a slide, the most useful ones first.
fn hints(
    slide: Slide,
    focus: Option<PanelItem>,
    model: &Model,
) -> Vec<(&'static str, &'static str)> {
    const TAB: (&str, &str) = ("tab", "next");
    match slide {
        Slide::Music => match &model.player {
            None => vec![("space", "open"), TAB],
            Some(p) => {
                let toggle = if p.playing { "pause" } else { "play" };
                vec![("space", toggle), ("n", "next"), ("p", "back")]
            }
        },
        Slide::Sound => {
            let Some(audio) = &model.audio else { return vec![TAB] };
            let mute = ("m", if audio.muted { "unmute" } else { "mute" });
            let mic = audio.mic_muted.map(|_| ("i", "mic"));
            let out = (audio.sinks.len() > 1).then_some(("o", "output"));
            [Some(mute), mic, out, Some(TAB)].into_iter().flatten().collect()
        }
        Slide::Time => match focus {
            Some(PanelItem::Plan(_)) => vec![("h l", "day"), ("enter", "open"), TAB],
            _ if model.agenda.is_empty() => vec![("h l", "month"), TAB],
            _ => vec![("h l", "month"), TAB, ("j", "plans")],
        },
        // Its keys are on it.
        Slide::Timer => vec![TAB],
        Slide::System => {
            let light = match focus {
                Some(PanelItem::Light) => Some(("h l", "light")),
                _ => model.brightness.map(|_| ("[ ]", "light")),
            };
            let switch = focus.filter(|f| *f != PanelItem::Light).map(|_| ("space", "switch"));
            [switch, light, Some(TAB)].into_iter().flatten().collect()
        }
        Slide::Load => vec![("e", "full app"), TAB],
        Slide::Inbox | Slide::Own(_) => vec![TAB],
    }
}

fn music(s: &mut Scene, model: &Model, t: &Theme) -> f32 {
    let Some(p) = &model.player else {
        s.text(0.0, 0.0, "nothing playing", t.dim);
        word(s, WIDTH - wide("open"), 0.0, "open", Action::OpenTool, t);
        return 1.0;
    };
    s.ops.push(Op::Bars {
        col: 0.0,
        row: 0.0,
        levels: levels(model.beat, p.playing),
        color: t.green,
    });
    let room = WIDTH - 3.0;
    s.bold(3.0, 0.0, fit_bold(&p.title, room), t.bright);
    s.text(3.0, 1.0, fit(&p.artist, room), t.dim);

    let row = 2.3;
    let at = model.position();
    s.text(0.0, row, clock(at.as_secs() as i64), t.dim);
    if !p.length.is_zero() {
        let total = clock(p.length.as_secs() as i64);
        right(s, WIDTH, row, &total, t.dim);
        let start = wide(&total) + 2.0;
        let cells = WIDTH - 2.0 * start;
        // In whole seconds, as the time next to it. Any finer, and each picture
        // would ask for the next one.
        let value = at.as_secs() as f32 / p.length.as_secs_f32();
        let handle = !p.id.is_empty();
        s.ops.push(Op::Track { col: start, row, cells, value, color: t.green, handle });
        if handle {
            s.click(start, row, cells, Action::SeekSlider);
        }
    }

    let row = 3.6;
    let toggle = if p.playing { icons::PAUSE } else { icons::PLAY };
    let buttons = [
        (icons::BACK, Action::Previous),
        (toggle, Action::PlayPause),
        (icons::FORWARD, Action::Next),
    ];
    for (i, (icon, action)) in buttons.into_iter().enumerate() {
        // Icons are two cells wide.
        let col = WIDTH / 2.0 - 7.0 + i as f32 * 6.0;
        s.text(col, row, icon, if i == 1 { t.bright } else { t.text });
        s.click(col - 2.0, row, 6.0, action);
    }
    row + 1.0
}

/// The volume above, and below it where the sound goes and comes from.
fn sound(s: &mut Scene, focus: Option<PanelItem>, model: &Model, t: &Theme) -> f32 {
    /// Where the output ends and the microphone starts.
    const OUT: f32 = 24.0;
    const MIC: f32 = 27.0;
    let Some(a) = &model.audio else {
        s.text(0.0, 0.0, "no sound server", t.dim);
        return 1.0;
    };
    let (edge, end) = (-1.0, WIDTH + 1.0);

    s.scroll(edge, -0.5, end - edge, 1.75, Target::Volume);
    s.item(edge, end, 0.0, PanelItem::Volume, None);
    s.click(edge, 0.0, values() - edge, Action::ToggleMute);
    label(s, 0.0, 0.0, "vol", focus == Some(PanelItem::Volume), t);
    let color = gauge_color(a.muted, t);
    s.slider((values(), 0.0), BLOCKS, (a.volume, color), Some(Action::VolumeSlider));
    s.note = remark(model, t);
    right_bold(s, WIDTH, 0.0, &percent(a), t.bright);

    let row = 1.5;
    let more = a.sinks.len() > 1;
    // Without a microphone, there is nothing else in this row.
    let (out, to) = match a.mic_muted {
        Some(_) => (OUT, OUT + 1.5),
        None => (WIDTH, end),
    };
    s.item(edge, to, row, PanelItem::Output, more.then_some(Action::CycleSink(1)));
    label(s, 0.0, row, "out", focus == Some(PanelItem::Output), t);
    let room = out - values();
    let name = match a.sinks.iter().position(|s| s.name == a.sink).filter(|_| more) {
        Some(at) => {
            let count = format!("{}/{}", at + 1, a.sinks.len());
            right(s, out, row, &count, t.dim);
            let names: Vec<&str> = a.sinks.iter().map(|s| &*s.label).collect();
            apart(&names, room - wide(&count) - 2.0).swap_remove(at)
        }
        None => fit(a.sink_label(), room),
    };
    s.text(values(), row, name, t.text);

    if let Some(muted) = a.mic_muted {
        s.item(to, end, row, PanelItem::Mic, Some(Action::ToggleMic));
        label(s, MIC, row, "mic", focus == Some(PanelItem::Mic), t);
        switch(s, WIDTH, row, !muted, t.aqua, t);
    }
    row + 1.0
}

/// The light of the screen and two switches above, two readings below. The line
/// between them measures the readings.
fn system(s: &mut Scene, focus: Option<PanelItem>, model: &Model, t: &Theme) -> f32 {
    /// Columns of the left and the right tile.
    const LEFT: (f32, f32) = (0.0, 17.0);
    const RIGHT: (f32, f32) = (20.0, 34.0);
    let (edge, middle, end) = (-1.0, 18.5, WIDTH + 1.0);

    // The last row with something to change, and the next one.
    let (mut settings, mut row) = (None, 0.0);
    if let Some(light) = model.brightness {
        s.scroll(edge, -0.5, end - edge, 1.75, Target::Light);
        s.item(edge, end, row, PanelItem::Light, None);
        label(s, 0.0, row, "light", focus == Some(PanelItem::Light), t);
        // The label takes the place of the first block of the volume.
        let gauge = (light.seen(), t.yellow);
        s.slider((values() + BLOCK, row), BLOCKS - 1, gauge, Some(Action::LightSlider));
        let percent = format!("{}%", (light.seen() * 100.0).round());
        right_bold(s, WIDTH, row, &percent, t.bright);
        (settings, row) = (Some(row), row + 1.5);
    }

    // One layout leaves nothing to choose, so DND takes its place.
    let layouts = Some(&model.hypr.layouts).filter(|l| l.len() > 1);
    if let Some(layouts) = layouts {
        s.item(edge, middle, row, PanelItem::Layout, Some(Action::CycleLayout));
        chips(s, row, LEFT, layouts, model.hypr.layout, focus == Some(PanelItem::Layout), t);
    }
    if let Some(dnd) = model.dnd {
        let (tile, from, to) =
            if layouts.is_some() { (RIGHT, middle, end) } else { (LEFT, edge, middle) };
        s.item(from, to, row, PanelItem::Dnd, Some(Action::ToggleDnd));
        label(s, tile.0, row, "dnd", focus == Some(PanelItem::Dnd), t);
        switch(s, tile.1, row, dnd, t.clay, t);
    }
    if layouts.is_some() || model.dnd.is_some() {
        settings = Some(row);
    }
    if model.net.is_none() && model.battery.is_none() {
        let top = settings.map_or(0.0, |row| row + 1.4);
        return devices(s, top, focus, model, t).max(settings.unwrap_or(0.0) + 1.0);
    }

    // A lone reading gets the full width.
    let whole = (LEFT.0, RIGHT.1);
    let row = settings.map_or(0.4, |row| row + 1.9);
    let meter = |s: &mut Scene, (from, to): (f32, f32), value: f32, color: Rgb| {
        let (col, cells) = (from, to - from);
        s.ops.push(Op::Track { col, row: row - 0.7, cells, value, color, handle: false });
    };
    if let Some(net) = &model.net {
        let tile = if model.battery.is_some() { LEFT } else { whole };
        let (value, color, text) = match net {
            Net::Offline => (0.0, t.dim, t.dim),
            Net::Wifi { strength, .. } => (*strength as f32 / 100.0, t.blue, t.text),
            _ => (1.0, t.blue, t.text),
        };
        meter(s, tile, value, color);
        s.text(tile.0, row, net_icon(net), color);
        let room = tile.1 - tile.0 - 3.0;
        s.text(tile.0 + 3.0, row, fit(net_label(net), room), text);
    }
    if let Some(b) = &model.battery {
        let tile = if model.net.is_some() { RIGHT } else { whole };
        let color = battery_color(b, t);
        meter(s, tile, b.percent as f32 / 100.0, color);
        s.text(tile.0, row, battery_icon(b), color);
        let end = s.text(tile.0 + 3.0, row, format!("{}%", b.percent), t.text);
        let left = time_left(b);
        // The minutes matter least, if there is no room for them.
        let fits = end + 1.0 <= tile.1 - wide(&left);
        let left = if fits { &left } else { left.split(' ').next().unwrap_or_default() };
        right(s, tile.1, row, left, t.dim);
    }
    devices(s, row + 1.4, focus, model, t).max(row + 1.0)
}

/// Paired Bluetooth devices from this row on. Returns where they end.
fn devices(s: &mut Scene, top: f32, focus: Option<PanelItem>, model: &Model, t: &Theme) -> f32 {
    let mut row = top;
    for (at, device) in model.devices.iter().enumerate() {
        let item = PanelItem::Device(at);
        // These rows are closer together than others.
        s.hits.push(Hit {
            col: -1.0,
            row,
            cols: WIDTH + 2.0,
            rows: 1.0,
            click: Some(Action::ToggleDevice(at)),
            focus: Some(item),
            ..Hit::default()
        });
        let doing = if device.connected { "disconnecting" } else { "connecting" };
        let room = if device.busy { WIDTH - wide_bold(doing) - 2.0 } else { 22.0 };
        label(s, 0.0, row, &fit_bold(&device.name, room), focus == Some(item), t);
        if device.busy {
            s.shine(WIDTH - wide_bold(doing), row, doing, t.blue, t.bright);
        } else {
            switch(s, WIDTH, row, device.connected, t.blue, t);
        }
        if let Some(percent) = device.battery.filter(|_| device.connected && !device.busy) {
            right(s, WIDTH - 5.0, row, &format!("{percent}%"), t.text);
        }
        row += 1.0;
    }
    if model.devices.is_empty() { 0.0 } else { row }
}

/// How busy each processor is, and how warm.
fn load(s: &mut Scene, model: &Model, t: &Theme) -> f32 {
    const BLOCKS: u16 = 14;
    /// Where the load ends. The temperature ends at the edge.
    const BUSY: f32 = 28.0;
    // Each slows down a little above these temperatures, to protect itself.
    let chips = [("cpu", Some(model.load.cpu), 95), ("gpu", model.load.gpu, 87)];
    let mut end = 0.0;
    for (name, chip, hot) in chips {
        let Some(chip) = chip else { continue };
        let row = if end > 0.0 { end + 0.5 } else { 0.0 };
        s.text(0.0, row, name, t.dim);
        s.slider((values(), row), BLOCKS, (chip.busy.unwrap_or(0.0), t.blue), None);
        if chip.asleep {
            right(s, WIDTH, row, "asleep", t.dim);
        }
        if let Some(busy) = chip.busy {
            right_bold(s, BUSY, row, &format!("{}%", (busy * 100.0).round()), t.bright);
        }
        if let Some(heat) = chip.heat {
            right(s, WIDTH, row, &format!("{heat}°"), heat_color(heat, hot, t));
        }
        end = row + 1.0;
    }
    end
}

fn heat_color(heat: i32, hot: i32, t: &Theme) -> Rgb {
    match heat {
        h if h >= hot => t.red,
        80.. => t.yellow,
        _ => t.text,
    }
}

/// A tab of the user, with what its program printed.
fn own(s: &mut Scene, page: Option<&Page>, t: &Theme) -> f32 {
    let width = tabs::WIDTH as usize;
    match page {
        // Most are so quick that a word would only flicker.
        None => {}
        Some(Page::Waiting) => _ = s.shine(0.0, 0.0, "loading", t.dim, t.bright),
        Some(Page::Lines(lines)) if lines.is_empty() => {
            s.text(0.0, 0.0, "nothing to show", t.dim);
        }
        Some(Page::Lines(lines)) => {
            for (row, line) in lines.iter().enumerate() {
                for tabs::Piece { col, text, color, bold } in line.pieces(width, t) {
                    s.on_grid((col as f32, row as f32), text, color, bold);
                }
            }
            return lines.len() as f32;
        }
        Some(Page::Failed(trouble)) => {
            s.text(0.0, 0.0, fit(&trouble.what, width), t.red);
            let why = wrap(&trouble.why, width, 4);
            for (row, line) in why.iter().enumerate() {
                s.text(0.0, row as f32 + 1.0, line, t.text);
            }
            return why.len() as f32 + 1.0;
        }
    }
    1.0
}

/// Time until the battery is empty, or full when plugged in.
fn time_left(b: &Battery) -> String {
    match b.minutes {
        _ if b.plugged && !b.charging => if b.percent >= 95 { "full" } else { "" }.into(),
        None => String::new(),
        Some(m @ 0..60) => format!("{m}m"),
        Some(m @ 60..600) => format!("{}h {:02}m", m / 60, m % 60),
        Some(m) => format!("{}h", m / 60),
    }
}

/// The keyboard layouts, right aligned, each to be picked by a click.
fn chips(
    s: &mut Scene,
    row: f32,
    (from, to): (f32, f32),
    layouts: &[String],
    active: usize,
    focus: bool,
    t: &Theme,
) {
    let all: f32 = layouts.iter().enumerate().map(|(i, n)| chip_wide(n, i == active)).sum();
    let room = to - from;
    if all > room {
        // Too many to show, so just say which one it is.
        label(s, from, row, "lang", focus, t);
        let count = format!("{}/{}", active + 1, layouts.len());
        right(s, to, row, &count, t.dim);
        let name = layouts.get(active).map_or("", String::as_str);
        let end = to - wide(&count) - 1.0;
        right(s, end, row, &fit(name, room - wide(&count) - 6.0), t.bright);
        return;
    }
    if all + 5.0 <= room {
        label(s, from, row, "lang", focus, t);
    } else if focus {
        s.ops.push(Op::Mark { col: from, row });
    }
    let mut col = to - all;
    for (i, name) in layouts.iter().enumerate() {
        let start = col;
        col = chip(s, col, row, name, i == active, t);
        if i != active {
            s.click(start, row, col - start, Action::Layout(i));
        }
    }
}

fn time(s: &mut Scene, ui: &Ui, model: &Model, t: &Theme) -> f32 {
    let (today, month) = (model.now.date(), ui.month(model));
    let lower = |d: Date, format: &str| d.strftime(format).to_string().to_lowercase();

    let text = model.clock();
    // Shorter times have dots of the same size.
    let dots = |text: &str| text.chars().map(|c| if c == ':' { 2 } else { 6 }).sum::<u16>();
    let span = ((CALENDAR as u16 - 2) * dots(&text) / dots("00:00")) as f32;
    s.ops.push(Op::Matrix { col: 0.0, row: 0.13, text, span, color: t.bright, cursor: false });
    s.bold(0.0, 1.5, lower(today, "%A"), t.plum);
    s.text(0.0, 2.5, lower(today, "%-d %b"), t.plum);

    for (i, name) in model.habits.week().enumerate() {
        // In the middle above its numbers.
        let side = (2.0 - wide(name)) / 2.0;
        s.text(CALENDAR + i as f32 * 3.0 + side, 0.0, name, t.dim);
    }
    let elsewhere = month != today.first_of_month();
    let planned = !model.agenda.is_empty();
    let listed = (planned && ui.is_listing(model)).then(|| ui.day(model));
    if elsewhere {
        s.note = Some((lower(month, "%B %Y"), t.plum));
    } else if let Some(left) = model.timer_left() {
        s.note = Some((format!("timer {}", clock(left)), t.dim));
    }
    // Leafing through the months must not make the box jump.
    let weeks = if ui.is_elsewhere() { 6 } else { model.habits.weeks(month) };
    let rows = 1.0 + weeks as f32;
    s.hits.push(Hit {
        col: CALENDAR - 1.0,
        row: -0.5,
        cols: WIDTH + 2.0 - CALENDAR,
        rows: rows + 0.5,
        focus: Some(PanelItem::Calendar),
        ..Hit::default()
    });
    for (at, day) in model.habits.days(month).take(weeks * 7).enumerate() {
        let x = CALENDAR + (at % 7) as f32 * 3.0;
        let y = 1.0 + (at / 7) as f32;
        let text = format!("{:>2}", day.day());
        let side = (2.0 - wide(&text)) / 2.0;
        let outside = day.first_of_month() != month;
        if planned {
            s.click(x - 0.5, y, 3.0, Action::PickDay(day));
        } else if outside {
            let way = if day < month { -1 } else { 1 };
            s.click(x - 0.5, y, 3.0, Action::TurnMonth(way));
        }
        let busy = !model.agenda.on(day).is_empty();
        // Below the middle of the number.
        let middle = x + if day.day() < 10 { 1.5 } else { 1.0 };
        // A round chip looks wrong if the number is not in its middle.
        let chip = |text: String| match text.trim_start() {
            bare if t.round => (x + side + wide(&text) - wide(bare), bare.to_owned()),
            _ => (x + side, text),
        };
        if day == today {
            let (col, text) = chip(text);
            s.inverse(col, y, text, t.base, t.plum);
            if busy {
                s.ops.push(Op::Dot { col: middle, row: y, color: t.base });
            }
            continue;
        }
        let color = match day {
            _ if outside => t.dim.mix(t.base, 0.5),
            _ if day < today => t.dim,
            _ => t.text,
        };
        if listed == Some(day) {
            let (col, text) = chip(text);
            s.inverse(col, y, text, t.bright, t.faint);
        } else {
            s.text(x + side, y, text, color);
        }
        if busy {
            let color = if outside || day < today { t.dim.mix(t.base, 0.4) } else { t.plum };
            s.ops.push(Op::Dot { col: middle, row: y, color });
        }
    }
    match listed {
        Some(_) => agenda::list(s, ui, model, t, rows),
        None if planned => agenda::next(s, ui, model, t, rows),
        None => rows,
    }
}

/// What is left on the timer, or how long the next one will run, and below it
/// what can be done about that.
fn timer(s: &mut Scene, ui: &Ui, model: &Model, t: &Theme) -> f32 {
    /// Cells for one dot of the digits.
    const DOT: f32 = 18.0 / 26.0;
    /// The rows below the digits, and the height of it all.
    const MIDDLE: f32 = 2.5;
    const LAST: f32 = 3.8;
    /// Both words stay where they are when the first one changes.
    const SECOND: f32 = 15.0;
    let end = WIDTH;
    s.hits.push(Hit {
        col: -1.0,
        row: -0.5,
        cols: end + 2.0,
        rows: LAST + 1.5,
        scroll: Some(Target::Timer),
        ..Hit::default()
    });
    let there = model.timer.as_ref().filter(|_| !ui.is_typing() && model.timer_left().is_some());
    let left = match there {
        Some(_) => model.timer_left().unwrap_or(0),
        None => ui.chosen() as i64 * 60,
    };
    let paused = matches!(there, Some(Timer::Paused(_)));
    // Only what was typed, as the rest of a time would look as if it was, too.
    let typing = ui.is_typing();
    let text = if typing { ui.typed().to_owned() } else { clock(left) };
    let dots: i32 = text.chars().map(|c| if c == ':' { 2 } else { 6 }).sum();
    if typing {
        // The cursor of the clean look is only a line.
        let cursor = if t.round { 2 } else { 6 };
        let unit = if text.contains(':') { "h" } else { "min" };
        s.text((dots + cursor) as f32 * DOT + 0.7, 1.0, unit, t.dim);
    }
    let dots = if typing { dots + 6 } else { dots };
    s.ops.push(Op::Matrix {
        col: 0.0,
        row: 0.13,
        text,
        // Dots are as large in short times as in long ones.
        span: dots as f32 * DOT + 0.01,
        color: match there {
            Some(_) if paused => t.dim,
            None if !typing => t.text,
            _ => t.bright,
        },
        cursor: typing,
    });
    if paused {
        right(s, WIDTH, 0.0, "paused", t.dim);
    } else if left > 0 {
        let until = model.now.saturating_add(left.seconds());
        right(s, WIDTH, 0.0, "until", t.dim);
        right(s, WIDTH, 1.0, &model.habits.time(until), t.text);
    }

    if there.is_some() {
        let value = model.timer_ran();
        let color = if paused { t.dim } else { t.plum };
        s.ops.push(Op::Track { col: 0.0, row: MIDDLE, cells: WIDTH, value, color, handle: false });
        let first = if paused { "resume" } else { "pause" };
        keyed(s, 0.0, LAST, "space", first, Action::ToggleTimer, t);
        keyed(s, SECOND, LAST, "r", "reset", Action::ResetTimer, t);
        let more = end - wide_bold("+") - wide("5");
        let less = more - 3.0 - wide_bold("-") - wide("5");
        keyed(s, less, LAST, "-", "5", Action::TimerStep(-5), t);
        keyed(s, more, LAST, "+", "5", Action::TimerStep(5), t);
    } else {
        presets(s, ui, MIDDLE, t);
        keyed(s, 0.0, LAST, "enter", "start", Action::ToggleTimer, t);
        let more = match typing {
            false => Some(("0-9", "type a time")),
            true if !ui.typed().contains(':') => Some(("1:30", "for hours")),
            true => None,
        };
        if let Some((key, text)) = more {
            let long = wide_bold(key) + wide(" ") + wide(text);
            hint(s, end - long, LAST, key, text, t);
        }
    }
    LAST + 1.0
}

/// The lengths to choose from, spread over the slide. A click starts one.
fn presets(s: &mut Scene, ui: &Ui, row: f32, t: &Theme) {
    let names: Vec<(u32, String)> = ui.presets.iter().map(|m| (*m, m.to_string())).collect();
    // As many as fit with some room in between.
    let long = |minutes: u32, name: &str| chip_wide(name, ui.chosen() == minutes);
    let mut used = 0.0;
    let fits = |(minutes, name): &&(u32, String)| {
        used += long(*minutes, name) + 1.0;
        used <= WIDTH + 1.0
    };
    let names: Vec<_> = names.iter().take_while(fits).collect();
    let all: f32 = names.iter().map(|(minutes, name)| long(*minutes, name)).sum();
    let gap = (WIDTH - all) / names.len().saturating_sub(1).max(1) as f32;
    let mut col = 0.0;
    for (minutes, name) in names {
        let on = ui.chosen() == *minutes;
        let end = chip(s, col, row, name, on, t);
        s.click(col - 1.0, row, end - col + 2.0, Action::StartTimer(*minutes));
        col = end + gap;
    }
}

fn label(s: &mut Scene, col: f32, row: f32, text: &str, focus: bool, t: &Theme) {
    if focus {
        s.ops.push(Op::Mark { col, row });
        s.bold(col, row, text, t.bright);
    } else {
        s.text(col, row, text, t.dim);
    }
}

/// Off is dim, on has the colour of what it switches.
fn switch(s: &mut Scene, end: f32, row: f32, on: bool, color: Rgb, t: &Theme) {
    if on { right_bold(s, end, row, "on", color) } else { right(s, end, row, "off", t.dim) }
}

fn right(s: &mut Scene, end: f32, row: f32, text: &str, color: Rgb) {
    s.text(end - wide(text), row, text, color);
}

fn right_bold(s: &mut Scene, end: f32, row: f32, text: &str, color: Rgb) {
    s.bold(end - wide_bold(text), row, text, color);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn today_leads_back_from_the_next_month() {
        let (model, mut ui) = crate::preview::sample("time").unwrap();
        ui.turn_month(1);
        let mut s = Scene::default();
        time(&mut s, &ui, &model, &Theme::default());
        // The first week of January 2027: 28 29 30 31 1 2 3.
        let click = |at: usize| {
            let col = CALENDAR + at as f32 * 3.0;
            let hit =
                s.hits.iter().find(|h| h.click.is_some() && h.row == 1.0 && h.col == col - 0.5);
            hit.and_then(|h| h.click.clone())
        };
        assert_eq!(
            [click(2), click(3)],
            [Some(Action::TurnMonth(-1)), Some(Action::TurnMonth(-1))]
        );
        assert_eq!(click(4), None);
    }

    #[test]
    fn the_light_can_be_dragged_and_scrolled() {
        let hits = |name: &str| {
            let (model, ui) = crate::preview::sample(name).unwrap();
            scene(&ui, &model, &Theme::default()).hits
        };
        let gauge = |hits: &[Hit], what: Action| {
            let hit = hits.iter().find(|h| h.click.as_ref() == Some(&what));
            hit.map(|h| (h.row, (h.col + h.cols).round()))
        };
        let light = gauge(&hits("system-light"), Action::LightSlider);
        assert!(light.is_some());
        assert_eq!(
            light,
            gauge(&hits("sound"), Action::VolumeSlider),
            "both end at the same place"
        );
        assert!(hits("system-light").iter().any(|h| h.scroll == Some(Target::Light)));
        // No screen of its own, as on most desktops.
        assert_eq!(gauge(&hits("system-few"), Action::LightSlider), None);
    }

    #[test]
    fn battery_time_stays_short() {
        let left =
            |minutes| time_left(&Battery { percent: 60, plugged: false, charging: false, minutes });
        assert_eq!(left(None), "");
        assert_eq!(left(Some(48)), "48m");
        assert_eq!(left(Some(194)), "3h 14m");
        assert_eq!(left(Some(725)), "12h");
        // Fits next to `100%` in a tile.
        assert!((0..3000).all(|m| left(Some(m)).len() <= 6));
    }
}
