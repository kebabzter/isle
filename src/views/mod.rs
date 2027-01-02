//! Views turn the model into scenes. They have no state of their own.

mod agenda;
mod bar;
mod flash;
mod help;
mod inbox;
mod launcher;
pub mod lock;
mod note;
mod panel;
mod workspaces;

use crate::{
    gesture::Target,
    render::{Rgb, Scene, Theme, icons, wide, wide_bold},
    state::{Action, Audio, Battery, Flash, Model, Net, Slide, Ui, View},
};

pub fn scene(ui: &Ui, model: &Model, theme: &Theme) -> Scene {
    match (ui.view(), ui.flash()) {
        (View::Hidden, _) => Scene::default(),
        (View::Flash, Some(Flash::Note { id, .. })) => match model.note(*id) {
            Some(note) => note::scene(note, ui, model, theme),
            None => Scene::default(),
        },
        (View::Flash, Some(f)) => flash::scene(f, model, theme),
        (View::Workspaces, _) => workspaces::scene(&ui.monitor, model, theme),
        (View::Bar | View::Flash, _) => bar::scene(ui, model, theme),
        (View::Panel, _) => panel::scene(ui, model, theme),
        (View::Launcher, _) => launcher::scene(ui, model, theme),
        (View::Help, _) => help::scene(ui, model, theme),
    }
}

/// The workspaces of a monitor that the island is not on.
pub fn workspaces(monitor: &str, model: &Model, theme: &Theme) -> Scene {
    workspaces::scene(monitor, model, theme)
}

/// Whether the view changes by itself, and how often it wants a redraw.
pub fn animates(ui: &Ui, model: &Model) -> bool {
    let playing = model.player.as_ref().is_some_and(|p| p.playing);
    match ui.view() {
        View::Bar => playing,
        View::Panel => playing && ui.slide() == Slide::Music,
        View::Flash => ui.flash() == Some(&Flash::Track),
        View::Hidden | View::Workspaces | View::Launcher | View::Help => false,
    }
}

fn net_icon(net: &Net) -> &'static str {
    match net {
        Net::Offline => icons::OFFLINE,
        Net::Wired => icons::WIRED,
        Net::Wifi { strength, .. } => icons::WIFI[(*strength as usize / 34).min(2)],
        Net::Other(_) => icons::GLOBE,
    }
}

fn net_label(net: &Net) -> &str {
    match net {
        Net::Offline => "offline",
        Net::Wired => "ethernet",
        Net::Wifi { ssid, .. } => ssid,
        Net::Other(name) => name,
    }
}

fn battery_icon(b: &Battery) -> &'static str {
    if b.plugged { icons::PLUG } else { charge_icon(b.percent) }
}

/// The picture closest to the charge.
fn charge_icon(percent: u8) -> &'static str {
    icons::BATTERY[((percent as usize + 12) / 25).min(4)]
}

fn battery_color(b: &Battery, t: &Theme) -> Rgb {
    if !b.plugged && b.percent <= 15 { t.red } else { t.yellow }
}

fn volume_icon(volume: f32, muted: bool) -> &'static str {
    match volume {
        _ if muted => icons::SPEAKER[0],
        v if v < 0.34 => icons::SPEAKER[1],
        v if v < 0.67 => icons::SPEAKER[2],
        _ => icons::SPEAKER[3],
    }
}

/// Louder than 100% distorts, so it stands out.
fn volume_color(volume: f32, muted: bool, t: &Theme) -> Rgb {
    match volume {
        _ if muted => t.dim,
        v if v > 1.005 => t.clay,
        _ => t.aqua,
    }
}

/// The gauge keeps its colour up to 100%, and is red after that.
fn gauge_color(muted: bool, t: &Theme) -> Rgb {
    if muted { t.dim } else { t.aqua }
}

/// What the wall at 100% has to say.
fn remark(model: &Model, t: &Theme) -> Option<(String, Rgb)> {
    Some((model.wall.remark()?.into(), t.dim))
}

fn percent(a: &Audio) -> String {
    if a.muted { "mute".into() } else { format!("{}%", a.percent()) }
}

/// One of several choices, filled if it is the current one.
fn chip(s: &mut Scene, col: f32, row: f32, name: &str, on: bool, t: &Theme) -> f32 {
    let name = format!(" {name} ");
    if on { s.inverse(col, row, name, t.base, t.bright) } else { s.text(col, row, name, t.dim) }
}

/// Cells that it takes up.
fn chip_wide(name: &str, on: bool) -> f32 {
    let name = format!(" {name} ");
    if on { wide_bold(&name) } else { wide(&name) }
}

/// A word that does what it says.
fn word(s: &mut Scene, col: f32, row: f32, text: &str, action: Action, t: &Theme) {
    s.text(col, row, text, t.dim);
    s.click(col - 1.0, row, wide(text) + 2.0, action);
}

/// The same with the key for it in front, as in the help.
fn keyed(s: &mut Scene, col: f32, row: f32, key: &str, text: &str, action: Action, t: &Theme) {
    let cols = hint(s, col, row, key, text, t);
    s.click(col - 1.0, row, cols + 2.0, action);
}

/// A key and what it does. Returns how wide that is.
fn hint(s: &mut Scene, col: f32, row: f32, key: &str, text: &str, t: &Theme) -> f32 {
    // What a sign does starts right after it, as in `+5`.
    let gap = if ["-", "+"].contains(&key) { 0.0 } else { wide(" ") };
    let end = s.bold(col, row, key, t.bright);
    s.text(end + gap, row, text, t.text) - col
}

fn clock(seconds: i64) -> String {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// Bar heights for the equaliser. Decorative: it follows playback, not sound.
fn levels(beat: u32, playing: bool) -> Vec<f32> {
    const WAVE: [u8; 13] = [2, 4, 3, 5, 2, 1, 4, 5, 3, 1, 3, 5, 4];
    (0..4)
        .map(|i| {
            if !playing {
                return 0.0;
            }
            let at = beat as usize * (i + 2) / 2 + i * 5;
            WAVE[at % WAVE.len()] as f32 / 5.0
        })
        .collect()
}
