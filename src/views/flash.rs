use super::*;
use crate::{
    render::{cells, fit, scene::Op},
    state::{Action, Flash},
};

/// A short notice about something that just changed.
pub fn scene(flash: &Flash, model: &Model, t: &Theme) -> Scene {
    let mut s = Scene { rows: 1.0, pad_y: 4, ..Scene::default() };
    let mut title = |text: &str, color: Rgb| s.title = vec![(text.to_owned(), color)];
    match flash {
        Flash::Volume => {
            title("vol", t.aqua);
            let (volume, muted) = model.audio.as_ref().map_or((0.0, true), |a| (a.volume, a.muted));
            let percent = (volume * 100.0).round() as i32;
            let label = if muted { "mute".into() } else { format!("{percent}%") };
            gauge(&mut s, volume, volume_color(volume, muted, t), &label, t);
        }
        Flash::Brightness(v) => {
            title("light", t.yellow);
            gauge(&mut s, *v, t.yellow, &format!("{}%", (v * 100.0).round() as i32), t);
        }
        Flash::Mic(muted) => {
            title("mic", t.aqua);
            line(
                &mut s,
                if *muted { "󰍭" } else { "󰍬" },
                if *muted { "off" } else { "on" },
                t.aqua,
                t,
            );
        }
        Flash::Layout => {
            title("lang", t.bright);
            let mut col = 0.0;
            for (i, name) in model.hypr.layouts.iter().enumerate() {
                let name = format!("  {name}  ");
                col = if i == model.hypr.layout {
                    s.inverse(col, 0.0, name, t.base, t.bright)
                } else {
                    s.text(col, 0.0, name, t.dim)
                };
            }
            s.cols = col as u16;
        }
        Flash::Dnd(on) => {
            title("dnd", t.clay);
            let text = if *on { "notifications off" } else { "notifications on" };
            line(&mut s, if *on { "󰂛" } else { "󰂚" }, text, t.clay, t);
        }
        Flash::Power { plugged, percent } => {
            title("power", t.yellow);
            let text = format!("{} {percent}%", if *plugged { "plugged in" } else { "on battery" });
            let icon = if *plugged { "\u{f1e6}" } else { BATTERY[(*percent as usize / 21).min(4)] };
            line(&mut s, icon, &text, t.yellow, t);
        }
        Flash::BatteryLow(percent) => {
            title("power", t.red);
            s.frame = Some(t.red);
            line(&mut s, BATTERY[0], &format!("battery low {percent}%"), t.red, t);
        }
        Flash::Net => {
            title("net", t.blue);
            let net = model.net.as_ref().unwrap_or(&Net::Offline);
            line(&mut s, net_icon(net), &fit(net_label(net), 32), t.blue, t);
        }
        Flash::Track => {
            title("playing", t.green);
            let Some(p) = &model.player else { return s };
            s.ops.push(Op::Bars {
                col: 0.0,
                row: 0.0,
                levels: levels(model.beat, p.playing),
                color: t.green,
            });
            let mut col = s.bold(3.0, 0.0, fit(&p.title, 36), t.bright);
            if !p.artist.is_empty() {
                col = s.text(col + 2.0, 0.0, fit(&p.artist, 24), t.dim);
            }
            s.cols = col as u16;
        }
        Flash::TimerDone => {
            title("timer", t.clay);
            s.frame = Some(t.clay);
            line(&mut s, "󰔛", "time's up, take a break", t.clay, t);
        }
        Flash::Failed(why) => {
            title("error", t.red);
            s.frame = Some(t.red);
            line(&mut s, "󰅖", &fit(why, 60), t.red, t);
        }
    }
    s.cols = s.cols.max(12);
    let slide = match flash {
        Flash::Volume | Flash::Mic(_) => Slide::Sound,
        Flash::Track => Slide::Music,
        Flash::TimerDone => Slide::Time,
        _ => Slide::System,
    };
    s.click(0.0, 0.0, s.cols as f32, Action::Show(slide));
    s
}

fn gauge(s: &mut Scene, value: f32, color: Rgb, label: &str, t: &Theme) {
    const CELLS: u16 = 24;
    s.ops.push(Op::Gauge { col: 0.0, row: 0.0, cells: CELLS, value, color });
    // Right aligned, so the digits stay put while the value changes.
    s.bold((CELLS + 5) as f32 - cells(label) as f32, 0.0, label, t.bright);
    s.cols = CELLS + 5;
}

fn line(s: &mut Scene, icon: &str, text: &str, color: Rgb, t: &Theme) {
    s.text(0.0, 0.0, icon, color);
    s.cols = s.bold(3.0, 0.0, text, t.bright) as u16;
}
