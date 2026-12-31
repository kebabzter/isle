use super::*;
use crate::{
    render::{cells, fit, scene::Op},
    state::{Action, Timer},
};

const GAP: f32 = 3.0;

/// Widest the bar may get, in cells.
pub const MAX: u16 = 96;

/// The one-line status bar.
pub fn scene(ui: &Ui, model: &Model, t: &Theme) -> Scene {
    // On a crowded bar the track is the first thing to give way.
    const TRACK: usize = 40;
    let s = with_track(ui, model, t, TRACK);
    match s.cols.saturating_sub(MAX) {
        0 => s,
        over => with_track(ui, model, t, TRACK.saturating_sub(over as usize)),
    }
}

/// The bar with at most `track` cells for title and artist, or neither if
/// that leaves too little to read.
fn with_track(ui: &Ui, model: &Model, t: &Theme, track: usize) -> Scene {
    let mut s = Scene { rows: 1.0, pad_y: 3, ..Scene::default() };
    let mut col = 0.0;

    for w in &model.hypr.workspaces {
        let name = format!(" {} ", w.name);
        let here = model.hypr.monitors.iter().find(|m| m.workspace == w.id);
        let width = cells(&name) as f32;
        s.click(col, 0.0, width, Action::Workspace(w.id));
        col = match here {
            Some(m) if m.name == ui.monitor => s.inverse(col, 0.0, name, t.base, t.bright),
            // Visible on another monitor.
            Some(_) => s.bold(col, 0.0, name, t.bright),
            None => s.text(col, 0.0, name, t.dim),
        };
    }
    if col > 0.0 {
        col += GAP - 1.0;
    }

    if let Some(p) = model.player.as_ref().filter(|p| p.playing && !p.title.is_empty() && track >= 8) {
        let start = col;
        s.ops.push(Op::Bars { col, row: 0.0, levels: levels(model.beat, true), color: t.green });
        let title = fit(&p.title, track.min(24));
        let room = track - cells(&title);
        col = s.text(col + 3.0, 0.0, title, t.bright);
        if !p.artist.is_empty() && room >= 6 {
            col = s.text(col + 1.0, 0.0, fit(&p.artist, (room - 1).min(16)), t.dim);
        }
        s.click(start, 0.0, col - start, Action::TogglePanel);
        col += GAP;
    }

    match &model.timer {
        Some(Timer::Running(_)) => {
            let left = clock(model.timer_left().unwrap_or(0));
            col = s.text(col, 0.0, format!("󰔛 {left}"), t.bright) + GAP;
        }
        Some(Timer::Paused(left)) => {
            col = s.text(col, 0.0, format!("󰏤 {}", clock(*left)), t.dim) + GAP;
        }
        Some(Timer::Done) => col = s.bold(col, 0.0, "󰔛 time's up", t.clay) + GAP,
        None => {}
    }

    if model.dnd == Some(true) {
        s.click(col, 0.0, 2.0, Action::ToggleDnd);
        col = s.text(col, 0.0, "󰂛", t.clay) + GAP - 1.0;
    }
    if let Some(name) = model.hypr.layouts.get(model.hypr.layout) {
        s.click(col, 0.0, cells(name) as f32, Action::CycleLayout);
        col = s.text(col, 0.0, name.clone(), t.text) + GAP - 1.0;
    }
    if let Some(net) = &model.net {
        let color = if *net == Net::Offline { t.dim } else { t.blue };
        col = s.text(col, 0.0, net_icon(net), color) + GAP - 1.0;
    }
    if let Some(a) = &model.audio {
        let start = col;
        let icon = if a.muted { t.dim } else { t.aqua };
        col = s.text(col, 0.0, volume_icon(a.volume, a.muted), icon) + 1.0;
        let label = if a.muted { "mute".into() } else { format!("{}%", a.percent()) };
        col = s.text(col, 0.0, label, t.text);
        s.click(start, 0.0, col - start, Action::ToggleMute);
        s.hits.last_mut().unwrap().scroll =
            Some((Action::VolumeStep(0.05), Action::VolumeStep(-0.05)));
        col += GAP - 1.0;
    }
    if let Some(b) = &model.battery {
        let color = battery_color(b, t);
        col = s.text(col, 0.0, battery_icon(b), color) + 1.0;
        col = s.text(col, 0.0, format!("{}%", b.percent), t.text) + GAP - 1.0;
    }

    let date = model.now.strftime("%a %d").to_string().to_lowercase();
    col = s.text(col, 0.0, date, t.dim) + 1.0;
    col = s.bold(col, 0.0, model.now.strftime("%H:%M").to_string(), t.bright);
    s.cols = col as u16;
    s
}
