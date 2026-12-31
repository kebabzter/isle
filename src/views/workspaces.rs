use super::*;
use crate::{
    render::{cells, fit},
    state::{Action, Workspace},
};

/// Between the workspaces and the clock.
const GAP: f32 = 2.0;

/// All workspaces and what runs on them, and the time, shown while the main key
/// is held.
pub fn scene(ui: &Ui, model: &Model, t: &Theme) -> Scene {
    let mut s = Scene { rows: 1.0, pad_y: 3, ..Scene::default() };
    let list = &model.hypr.workspaces;
    let monitor = |w: &Workspace| model.hypr.monitors.iter().find(|m| m.workspace == w.id);
    let full: usize = list.iter().map(|w| cells(&label(w, true)) + 1).sum();
    let time = model.now.strftime("%H:%M").to_string();
    // The battery only matters here once it runs low.
    let battery = model.battery.as_ref().filter(|b| !b.plugged && b.percent <= 20);
    let charge = battery.map(|b| format!("{}%", b.percent));
    let status = cells(&time) + charge.as_ref().map_or(0, |c| cells(c) + 5) + GAP as usize;
    // Without room for them, only the visible workspaces keep their app names.
    let roomy = full + status <= bar::MAX as usize - 2;

    // The padding of the names reaches into the margin of the box.
    let mut col = -1.0;
    for w in list {
        let here = monitor(w);
        let text = label(w, roomy || here.is_some() || w.urgent.is_some());
        s.click(col, 0.0, cells(&text) as f32, Action::Workspace(w.id));
        col = match here {
            Some(m) if m.name == ui.monitor => s.inverse(col, 0.0, text, t.base, t.bright),
            // Visible on another monitor.
            Some(_) => s.bold(col, 0.0, text, t.bright),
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

fn label(w: &Workspace, apps: bool) -> String {
    match (&w.urgent, w.apps.as_slice()) {
        // Name the app that calls, not the first one.
        (Some(app), _) => format!(" {} {} ", w.name, fit(app, 12)),
        (_, []) => format!(" {} ", w.name),
        _ if !apps => format!(" {} ", w.name),
        (_, [one]) => format!(" {} {} ", w.name, fit(one, 12)),
        (_, [first, rest @ ..]) => format!(" {} {} +{} ", w.name, fit(first, 12), rest.len()),
    }
}
