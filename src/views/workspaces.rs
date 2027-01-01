use super::*;
use crate::{
    render::{cells, fit, scene::Op},
    state::{Action, Workspace},
};

/// Between the workspaces and the clock.
const GAP: f32 = 2.0;

/// All workspaces and what runs on them, and the time, shown while the main key
/// is held.
pub fn scene(ui: &Ui, model: &Model, t: &Theme) -> Scene {
    let mut s = Scene { rows: 1.0, pad_y: 3, ..Scene::default() };
    let list = &model.hypr.workspaces;
    let monitor = |w: &Workspace| model.hypr.monitors.iter().find(|m| m.workspace == w.name);
    let time = model.now.strftime("%H:%M").to_string();
    // The battery only matters here once it runs low.
    let battery = model.battery.as_ref().filter(|b| !b.plugged && b.percent <= 20);
    let charge = battery.map(|b| format!("{}%", b.percent));
    let status = cells(&time) + charge.as_ref().map_or(0, |c| cells(c) + 5) + GAP as usize;
    // Without room for all of them, the app names go one group after the other:
    // hidden workspaces, those that call, which keep their colour, and the rest.
    // Long names of the workspaces themselves are cut last.
    let named = |w: &Workspace, tight: usize| match tight {
        0 => true,
        1 => monitor(w).is_some() || w.urgent.is_some(),
        2 => monitor(w).is_some(),
        _ => false,
    };
    // Those of one monitor stand together.
    let splits = list.windows(2).filter(|w| w[0].monitor != w[1].monitor).count();
    let wide = |tight| {
        let labels = list.iter().map(|w| cells(&label(w, named(w, tight), tight)) + 1);
        labels.sum::<usize>() + splits
    };
    let room = (bar::MAX as usize - 2).saturating_sub(status);
    let tight = (0..4).find(|tight| wide(*tight) <= room).unwrap_or(4);

    // The padding of the names reaches into the margin of the box.
    let mut col = -1.0;
    let mut before = None;
    for w in list {
        if before.is_some_and(|monitor| monitor != &w.monitor) {
            s.ops.push(Op::Split { col, row: 0.0 });
            col += 1.0;
        }
        before = Some(&w.monitor);
        let here = monitor(w);
        let text = label(w, named(w, tight), tight);
        s.click(col, 0.0, cells(&text) as f32, Action::Workspace(w.name.clone()));
        col = match here {
            Some(m) if m.name == ui.monitor => s.inverse(col, 0.0, text, t.base, t.bright),
            // Visible on another monitor.
            Some(_) => {
                let cells = cells(&text) as u16;
                s.ops.push(Op::Outline { col, row: 0.0, cells, color: t.dim });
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
    s.cols = end as u16;
    s
}

fn label(w: &Workspace, apps: bool, tight: usize) -> String {
    let name = fit(&w.name, if tight < 4 { 12 } else { 4 });
    match (&w.urgent, w.apps.as_slice()) {
        _ if !apps => format!(" {name} "),
        // Name the app that calls, not the first one.
        (Some(app), _) => format!(" {name} {} ", fit(app, 12)),
        (_, []) => format!(" {name} "),
        (_, [one]) => format!(" {name} {} ", fit(one, 12)),
        (_, [first, rest @ ..]) => format!(" {name} {} +{} ", fit(first, 12), rest.len()),
    }
}
