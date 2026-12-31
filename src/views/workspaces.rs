use super::*;
use crate::{
    render::{cells, fit},
    state::{Action, Workspace},
};

/// Beyond this many cells only the visible workspaces keep their app names.
const ROOMY: usize = 84;

/// All workspaces and what runs on them, shown while the main key is held.
pub fn scene(ui: &Ui, model: &Model, t: &Theme) -> Scene {
    let mut s = Scene { rows: 1.0, pad_y: 3, ..Scene::default() };
    let list = &model.hypr.workspaces;
    let monitor = |w: &Workspace| model.hypr.monitors.iter().find(|m| m.workspace == w.id);
    let full: usize = list.iter().map(|w| cells(&label(w, true)) + 1).sum();

    // The padding of the names reaches into the margin of the box.
    let mut col = -1.0;
    for w in list {
        let here = monitor(w);
        let text = label(w, full <= ROOMY || here.is_some());
        s.click(col, 0.0, cells(&text) as f32, Action::Workspace(w.id));
        col = match here {
            Some(m) if m.name == ui.monitor => s.inverse(col, 0.0, text, t.base, t.bright),
            // Visible on another monitor.
            Some(_) => s.bold(col, 0.0, text, t.bright),
            None => s.text(col, 0.0, text, t.dim),
        } + 1.0;
    }
    s.cols = (col as u16).saturating_sub(2).max(1);
    s
}

fn label(w: &Workspace, apps: bool) -> String {
    match w.apps.as_slice() {
        [] => format!(" {} ", w.name),
        _ if !apps => format!(" {} ", w.name),
        [one] => format!(" {} {} ", w.name, fit(one, 12)),
        [first, rest @ ..] => format!(" {} {} +{} ", w.name, fit(first, 12), rest.len()),
    }
}
