//! Views turn the model into scenes. They have no state of their own.

mod bar;
mod flash;
mod launcher;
mod panel;
mod workspaces;

use crate::{
    render::{Rgb, Scene, Theme},
    state::{Battery, Model, Net, Slide, Ui, View},
};

pub fn scene(ui: &Ui, model: &Model, theme: &Theme) -> Scene {
    match (ui.view(), ui.flash()) {
        (View::Hidden, _) => Scene::default(),
        (View::Flash, Some(f)) => flash::scene(f, model, theme),
        (View::Workspaces, _) => workspaces::scene(ui, model, theme),
        (View::Bar | View::Flash, _) => bar::scene(model, theme),
        (View::Panel, _) => panel::scene(ui, model, theme),
        (View::Launcher, _) => launcher::scene(ui, theme),
    }
}

/// Whether the view changes by itself, and how often it wants a redraw.
pub fn animates(ui: &Ui, model: &Model) -> bool {
    let playing = model.player.as_ref().is_some_and(|p| p.playing);
    match ui.view() {
        View::Bar => playing,
        View::Panel => playing && ui.slide(model) == Slide::Music,
        View::Flash => ui.flash() == Some(&crate::state::Flash::Track),
        View::Hidden | View::Workspaces | View::Launcher => false,
    }
}

const WIFI: [&str; 4] = ["󰤟", "󰤢", "󰤥", "󰤨"];
const BATTERY: [&str; 5] = ["\u{f244}", "\u{f243}", "\u{f242}", "\u{f241}", "\u{f240}"];

fn net_icon(net: &Net) -> &'static str {
    match net {
        Net::Offline => "󰤭",
        Net::Wired => "󰈀",
        Net::Wifi { strength, .. } => WIFI[(*strength as usize / 25).min(3)],
        Net::Other(_) => "󰖟",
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
    if b.plugged { "\u{f1e6}" } else { BATTERY[(b.percent as usize / 21).min(4)] }
}

fn battery_color(b: &Battery, t: &Theme) -> Rgb {
    if !b.plugged && b.percent <= 15 { t.red } else { t.yellow }
}

fn volume_icon(volume: f32, muted: bool) -> &'static str {
    match volume {
        _ if muted => "󰝟",
        v if v < 0.34 => "󰕿",
        v if v < 0.67 => "󰖀",
        _ => "󰕾",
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
