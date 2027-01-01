use super::*;
use crate::{
    render::{
        cells, fit, fit_left,
        scene::{BEYOND, BLOCK, Hit, Op, Over},
    },
    state::{Flash, Timer},
};

/// Narrower boxes look lost.
const MIN: u16 = 12;
const BLOCKS: u16 = 20;

/// A short notice about something that just changed.
pub fn scene(flash: &Flash, model: &Model, t: &Theme) -> Scene {
    let mut s = Scene { rows: 1.0, pad_y: 4, ..Scene::default() };
    let mut title = |text: &str, color: Rgb| s.title = vec![(text.to_owned(), color)];
    match flash {
        Flash::Volume => {
            let Some(a) = &model.audio else { return s };
            let color = volume_color(a.volume, a.muted, t);
            title("vol", color);
            gauge(&mut s, a.volume, gauge_color(a.muted, t), &percent(a), t);
            s.note = remark(model, t);
        }
        Flash::Brightness(v) => {
            title("light", t.yellow);
            gauge(&mut s, *v, t.yellow, &format!("{}%", (v * 100.0).round() as i32), t);
        }
        Flash::Output => {
            title("out", t.aqua);
            line(&mut s, icons::OUTPUT, &fit_left(&output(model), 32), t.aqua, t);
        }
        Flash::Mic(muted) => {
            let (icon, text, color) =
                if *muted { (icons::MIC_OFF, "off", t.dim) } else { (icons::MIC, "on", t.aqua) };
            title("mic", color);
            line(&mut s, icon, text, color, t);
        }
        Flash::Layout => {
            title("lang", t.bright);
            let layouts = &model.hypr.layouts;
            let wide: usize = layouts.iter().map(|name| cells(name) + 2).sum();
            s.cols = (wide as u16).max(MIN);
            let mut col = (s.cols as f32 - wide as f32) / 2.0;
            for (i, name) in layouts.iter().enumerate() {
                col = chip(&mut s, col, 0.0, name, i == model.hypr.layout, t);
            }
        }
        Flash::Dnd(on) => {
            let (icon, text, color) =
                if *on { (icons::BELL_OFF, "on", t.clay) } else { (icons::BELL, "off", t.dim) };
            title("dnd", color);
            line(&mut s, icon, text, color, t);
        }
        Flash::Power { plugged, percent } => {
            title("battery", t.yellow);
            let text = format!("{} {percent}%", if *plugged { "plugged in" } else { "unplugged" });
            let icon = if *plugged { icons::PLUG } else { charge_icon(*percent) };
            line(&mut s, icon, &text, t.yellow, t);
        }
        Flash::BatteryLow(percent) => {
            title("battery", t.red);
            s.frame = Some(t.red);
            line(&mut s, charge_icon(*percent), &format!("low {percent}%"), t.red, t);
        }
        Flash::Net => {
            title("net", t.blue);
            let net = model.net.as_ref().unwrap_or(&Net::Offline);
            line(&mut s, net_icon(net), &fit(net_label(net), 32), t.blue, t);
        }
        Flash::Track => {
            title("music", t.green);
            let Some(p) = &model.player else { return s };
            s.ops.push(Op::Bars {
                col: 0.0,
                row: 0.0,
                levels: levels(model.beat, p.playing),
                color: t.green,
            });
            let mut col = s.bold(3.0, 0.0, fit(&p.title, 36), t.bright);
            if !p.artist.is_empty() {
                col = s.text(col + 1.0, 0.0, fit(&p.artist, 24), t.dim);
            }
            s.cols = col as u16;
        }
        Flash::Timer => {
            title("timer", t.bright);
            let paused = matches!(model.timer, Some(Timer::Paused(_)));
            let (icon, color) =
                if paused { (icons::PAUSE, t.dim) } else { (icons::TIMER, t.bright) };
            line(&mut s, icon, &clock(model.timer_left().unwrap_or(0)), color, t);
        }
        Flash::Urgent { app, workspace, more } => {
            title(&format!("workspace {}", fit(workspace, 12)), t.clay);
            line(
                &mut s,
                icons::BELL_RINGS,
                &format!("{}{}", fit(app, 24), others(*more)),
                t.clay,
                t,
            );
        }
        Flash::TimerDone => {
            title("timer", t.clay);
            s.frame = Some(t.clay);
            s.text(0.0, 0.0, icons::TIMER, t.clay);
            s.cols = s.shine(3.0, 0.0, "time's up", t.clay, t.bright) as u16;
            // A click anywhere else puts it away.
            let more = s.cols as f32 + 3.0;
            s.cols = more as u16 + 6;
            let (cols, click) = (s.cols as f32 + 2.0, Some(Action::StopTimer));
            s.hits.push(Hit { col: -1.0, row: -1.5, cols, rows: 3.0, click, ..Hit::default() });
            word(&mut s, more, 0.0, "+5 min", Action::StartTimer(5), t);
        }
        Flash::Welcome => {
            title("welcome to isle", t.bright);
            (s.rows, s.pad_y) = (help::first(&mut s, model, t), 9);
            let (cols, rows) = (s.cols as f32 + 2.0, s.rows + 2.0);
            let click = Some(Action::Dismiss);
            s.hits.push(Hit { col: -1.0, row: -1.5, cols, rows, click, ..Hit::default() });
        }
        // It has a view of its own.
        Flash::Note { .. } => {}
        Flash::Failed(why) => {
            title("error", t.red);
            s.frame = Some(t.red);
            line(&mut s, icons::CROSS, &fit(why, 60), t.red, t);
        }
    }
    // The frame needs a cell on either side of the title.
    let title: usize = s.title.iter().map(|(text, _)| cells(text) + 2).sum();
    s.cols = s.cols.max(MIN).max(title as u16);
    s
}

fn others(more: usize) -> String {
    if more == 0 { String::new() } else { format!(" +{more}") }
}

/// The same in a few words, for the frame of the panel or the launcher.
pub fn echo(flash: &Flash, model: &Model, t: &Theme) -> (String, Rgb) {
    if let Some(remark) = remark(model, t).filter(|_| *flash == Flash::Volume) {
        return remark;
    }
    let on = |on: bool| if on { "on" } else { "off" };
    let (text, color) = match flash {
        Flash::Volume => match &model.audio {
            Some(a) if !a.muted => (format!("vol {}", percent(a)), t.aqua),
            _ => ("mute".into(), t.dim),
        },
        Flash::Brightness(v) => (format!("light {}%", (v * 100.0).round()), t.yellow),
        Flash::Output => (output(model), t.aqua),
        Flash::Mic(muted) => (format!("mic {}", on(!muted)), if *muted { t.dim } else { t.aqua }),
        Flash::Layout => {
            let name = model.hypr.layouts.get(model.hypr.layout);
            (format!("lang {}", name.map_or("", String::as_str)), t.bright)
        }
        Flash::Dnd(dnd) => (format!("dnd {}", on(*dnd)), if *dnd { t.clay } else { t.dim }),
        Flash::Power { plugged, .. } => {
            (if *plugged { "plugged in" } else { "unplugged" }.into(), t.yellow)
        }
        Flash::Net => (net_label(model.net.as_ref().unwrap_or(&Net::Offline)).into(), t.blue),
        Flash::Track => (model.player.as_ref().map_or("", |p| &p.title).into(), t.green),
        Flash::Timer => {
            let paused = matches!(model.timer, Some(Timer::Paused(_)));
            let left = clock(model.timer_left().unwrap_or(0));
            (format!("{} {left}", if paused { "paused" } else { "timer" }), t.bright)
        }
        Flash::Urgent { app, workspace, more } => {
            (format!("{app}{} on {workspace}", others(*more)), t.clay)
        }
        Flash::Note { id, .. } => {
            let text = model.note(*id).map(|n| format!("{}: {}", n.app.to_lowercase(), n.title));
            (fit(&text.unwrap_or_default(), 18), t.plum)
        }
        // Warnings wait until they can be shown in full.
        Flash::BatteryLow(_) | Flash::TimerDone | Flash::Welcome | Flash::Failed(_) => {
            (String::new(), t.red)
        }
    };
    (fit_left(&text, 18), color)
}

fn output(model: &Model) -> String {
    model.audio.as_ref().map_or("", |a| a.sink_label()).replace('_', " ")
}

fn gauge(s: &mut Scene, value: f32, color: Rgb, label: &str, t: &Theme) {
    /// Past the blocks: a gap, and the label.
    const LABEL: f32 = 6.5;
    // The island opens up further for what is above 100%.
    let beyond = if value > 1.005 { BEYOND } else { 0 };
    s.cols = ((BLOCKS + beyond) as f32 * BLOCK + LABEL) as u16;
    s.ops.push(Op::Gauge {
        col: 0.0,
        row: 0.0,
        blocks: BLOCKS,
        over: Over::Beyond(beyond),
        value,
        color,
    });
    // Right aligned, so the digits stay put while the value changes.
    s.bold((s.cols as usize - cells(label)) as f32, 0.0, label, t.bright);
}

fn line(s: &mut Scene, icon: &str, text: &str, color: Rgb, t: &Theme) {
    s.text(0.0, 0.0, icon, color);
    s.cols = s.bold(3.0, 0.0, text, t.bright) as u16;
}
