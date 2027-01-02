use super::*;
use crate::{
    render::{apart, fit, scene::Op, wide_bold},
    state::{Action, Workspace},
};

/// Between the workspaces and the clock.
const GAP: f32 = 2.0;

/// The workspaces of one monitor and what runs on them, and the time.
pub fn scene(on: &str, model: &Model, t: &Theme) -> Scene {
    let mut s = Scene { rows: 1.0, pad_y: 3, ..Scene::default() };
    let list: Vec<&Workspace> = model.hypr.workspaces.iter().filter(|w| w.monitor == on).collect();
    let monitor = |w: &Workspace| model.hypr.monitors.iter().find(|m| m.workspace == w.name);
    let time = model.clock();
    // The battery only matters here once it runs low.
    let battery = model.battery.as_ref().filter(|b| !b.plugged && b.percent <= 20);
    let charge = battery.map(|b| format!("{}%", b.percent));
    let status = wide_bold(&time) + charge.as_ref().map_or(0.0, |c| wide(c) + 5.0) + GAP;
    // Without room for all of them, the app names go one group after the other:
    // hidden workspaces, those that call, which keep their colour, and the rest.
    // Long names of the workspaces themselves are cut last.
    let names: Vec<&str> = list.iter().map(|w| &*w.name).collect();
    let (long, short) = (apart(&names, 12), apart(&names, 4));
    let names = |tight| if tight < 4 { &long } else { &short }.iter().zip(&list);
    let named = |w: &Workspace, tight: usize| match tight {
        0 => true,
        1 => monitor(w).is_some() || w.urgent.is_some(),
        2 => monitor(w).is_some(),
        _ => false,
    };
    // What stands out is bold.
    let shown = |w: &Workspace| monitor(w).is_some() || w.urgent.is_some();
    let all = |tight| {
        let long = |(name, w): (&String, &&Workspace)| {
            let text = label(name, w, named(w, tight));
            if shown(w) { wide_bold(&text) } else { wide(&text) }
        };
        names(tight).map(|name| long(name) + 1.0).sum::<f32>()
    };
    let room = bar::MAX - 2.0 - status;
    let tight = (0..4).find(|tight| all(*tight) <= room).unwrap_or(4);

    // The padding of the names reaches into the margin of the box.
    let mut col = -1.0;
    for (name, w) in names(tight) {
        let here = monitor(w);
        let text = label(name, w, named(w, tight));
        let cols = if shown(w) { wide_bold(&text) } else { wide(&text) };
        s.click(col, 0.0, cols, Action::Workspace(w.name.clone()));
        col = match here {
            Some(m) if m.focused => s.inverse(col, 0.0, text, t.base, t.bright),
            // On screen, but the keyboard is on another monitor.
            Some(_) => {
                s.ops.push(Op::Outline { col, row: 0.0, cells: cols, color: t.dim });
                s.bold(col, 0.0, text, t.bright)
            }
            None if w.urgent.is_some() => s.bold(col, 0.0, text, t.clay),
            None => s.text(col, 0.0, text, t.dim),
        } + 1.0;
    }

    // The last name brings a space of its own.
    let mut col = if list.is_empty() { 0.0 } else { col - 1.0 + GAP };
    if let (Some(b), Some(charge)) = (battery, charge) {
        let start = col;
        let color = battery_color(b, t);
        s.text(col, 0.0, battery_icon(b), color);
        col = s.text(col + 3.0, 0.0, charge, color) + 2.0;
        s.click(start - 1.0, 0.0, col - start, Action::Show(Slide::System));
    }
    let end = s.bold(col, 0.0, time, t.bright);
    s.click(col - 1.0, 0.0, end - col + 2.0, Action::Show(Slide::Time));
    s.cols = end;
    s
}

fn label(name: &str, w: &Workspace, apps: bool) -> String {
    match (&w.urgent, w.apps.as_slice()) {
        _ if !apps => format!(" {name} "),
        // Name the app that calls, not the first one.
        (Some(app), _) => format!(" {name} {} ", fit(app, 12)),
        (_, []) => format!(" {name} "),
        (_, [one]) => format!(" {name} {} ", fit(one, 12)),
        (_, [first, rest @ ..]) => format!(" {name} {} +{} ", fit(first, 12), rest.len()),
    }
}
