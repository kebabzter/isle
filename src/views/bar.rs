use super::*;
use crate::{
    render::{cells, fit, scene::Op},
    state::{Action, Slide, Timer},
};

const GAP: f32 = 3.0;

/// Widest the bar may get, in cells.
pub const MAX: u16 = 96;

/// The one-line status bar.
pub fn scene(model: &Model, t: &Theme) -> Scene {
    // On a crowded bar the track is the first thing to give way.
    const TRACK: usize = 40;
    let s = with_track(model, t, TRACK);
    match s.cols.saturating_sub(MAX) {
        0 => s,
        over => with_track(model, t, TRACK.saturating_sub(over as usize)),
    }
}

/// The bar with at most `track` cells for title and artist, or neither if
/// that leaves too little to read.
fn with_track(model: &Model, t: &Theme, track: usize) -> Scene {
    let mut s = Scene { rows: 1.0, pad_y: 3, ..Scene::default() };
    let mut col = 0.0;

    if let Some(p) =
        model.player.as_ref().filter(|p| p.playing && !p.title.is_empty() && track >= 8)
    {
        let start = col;
        s.ops.push(Op::Bars { col, row: 0.0, levels: levels(model.beat, true), color: t.green });
        let title = fit(&p.title, track.min(24));
        let room = track - cells(&title);
        col = s.text(col + 3.0, 0.0, title, t.bright);
        if !p.artist.is_empty() && room >= 6 {
            col = s.text(col + 1.0, 0.0, fit(&p.artist, (room - 1).min(16)), t.dim);
        }
        s.click(start, 0.0, col - start, Action::Show(Slide::Music));
        col += GAP;
    }

    let start = col;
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
    s.click(start, 0.0, col - start, Action::Show(Slide::Time));

    // Glyphs only. The numbers are one click or key away in the panel. No
    // click here changes anything, so a stray one cannot silence the sound.
    if let Some(a) = &model.audio {
        let color = volume_color(a.volume, a.muted, t);
        s.click(col - 1.0, 0.0, 3.0, Action::Show(Slide::Sound));
        s.hits.last_mut().unwrap().scroll =
            Some((Action::VolumeStep(0.05), Action::VolumeStep(-0.05)));
        col = s.text(col, 0.0, volume_icon(a.volume, a.muted), color) + GAP - 1.0;
    }
    let start = col;
    if model.dnd == Some(true) {
        col = s.text(col, 0.0, "󰂛", t.clay) + GAP - 1.0;
    }
    if let Some(net) = &model.net {
        let color = if *net == Net::Offline { t.dim } else { t.blue };
        col = s.text(col, 0.0, net_icon(net), color) + GAP - 1.0;
    }
    if let Some(b) = &model.battery {
        col = s.text(col, 0.0, battery_icon(b), battery_color(b, t));
        if !b.plugged {
            col = s.text(col + 1.0, 0.0, format!("{}%", b.percent), t.text);
        }
        col += GAP - 1.0;
    }
    if let Some(name) = model.hypr.layouts.get(model.hypr.layout) {
        col = s.text(col, 0.0, name.clone(), t.text) + GAP - 1.0;
    }
    s.click(start, 0.0, col - start, Action::Show(Slide::System));

    if col > 0.0 {
        col += 1.0;
    }
    let start = col;
    let date = model.now.strftime("%a %d").to_string().to_lowercase();
    col = s.text(col, 0.0, date, t.dim) + 1.0;
    col = s.bold(col, 0.0, model.now.strftime("%H:%M").to_string(), t.bright);
    s.click(start, 0.0, col - start, Action::Show(Slide::Time));
    s.cols = col as u16;
    s
}
