use super::*;
use crate::{
    notes::{Note, age},
    render::{
        fit, fit_bold,
        scene::{Hit, Op},
        wrap, wrap_bold,
    },
    state::{Action, INBOX, PanelItem},
};

/// Cells between the words at the bottom.
const GAP: f32 = 2.0;
/// Longest name of an app.
const APP: f32 = 9.0;

/// Cells of the column for the time.
fn time() -> f32 {
    wide("40m") + 1.0
}

/// Open notifications, the newest first, and below them what the focused one
/// says. The pointer chooses by clicking, since on its way to the words at the
/// bottom it passes other notifications.
pub fn slide(s: &mut Scene, ui: &Ui, model: &Model, t: &Theme) -> f32 {
    let cols = s.cols;
    if model.notes.is_empty() {
        let text = if model.inbox { "all quiet" } else { "another program has them" };
        s.text(0.0, 0.0, text, t.dim);
        return 1.0;
    }
    let focus = ui.item(model);
    let page = ui.inbox_page(model);
    let len = model.notes.len();
    // Which part of a longer list this is.
    if len > INBOX {
        s.title.push((format!("{}-{}/{len}", page.start + 1, page.end), t.dim));
    }
    s.hints = vec![("shift x", "clear")];
    let click = Some(Action::ClearNotes);
    let (col, width) = (cols - 13.5, 14.5);
    s.hits.push(Hit { col, row: -1.2, cols: width, rows: 1.1, click, ..Hit::default() });

    let mut y = 0.0;
    s.scroll(-1.0, -0.5, cols + 2.0, page.len() as f32 + 0.5, Target::Notes);
    let newest: Vec<&Note> = model.notes.iter().rev().collect();
    let listed = page.len();
    for note in &newest[page] {
        let focused = focus.and_then(PanelItem::note) == Some(note.id);
        let when = age(note.at, model.unix);
        // The app sits left of a column for the time.
        let app = fit(&note.app.to_lowercase(), APP);
        let end = cols - time();
        let room = end - wide(&app) - 1.0;
        s.hits.push(Hit {
            col: -1.0,
            row: y,
            cols: cols + 2.0,
            rows: 1.0,
            click: Some(match focused {
                true => Action::OpenNote(note.id),
                false => Action::FocusNote(note.id),
            }),
            ..Hit::default()
        });
        if focus == Some(PanelItem::Note(note.id)) {
            s.ops.push(Op::Mark { col: 0.0, row: y });
        }
        let title = fit_bold(&note.title, room);
        match (focused, note.seen) {
            (true, _) => s.bold(0.0, y, title, t.bright),
            (_, false) => s.text(0.0, y, title, t.bright),
            _ => s.text(0.0, y, title, t.dim),
        };
        let color = if note.is_critical() { t.red } else { t.dim };
        s.text(end - wide(&app), y, app, color);
        s.text(cols - wide(&when), y, when, t.dim);
        y += 1.0;
    }

    let Some(note) = focus.and_then(PanelItem::note).and_then(|id| model.note(id)) else {
        return y;
    };
    y += 0.5;
    s.ops.push(Op::Rule { col: 0.0, row: y - 0.12, cells: Some(cols) });
    let mut words = note::words(note);
    // With more than one thing to do, `enter` does the one that is marked.
    let only = words.len() <= 2;
    let keys: Vec<&str> = words
        .iter()
        .map(|(_, action)| match action {
            Action::OpenNote(_) if only => "enter",
            Action::DismissNote(_) => "x",
            _ => "",
        })
        .collect();
    for ((text, _), key) in words.iter_mut().zip(&keys).filter(|(_, key)| !key.is_empty()) {
        *text = format!("{key} {text}");
    }
    let (places, rows) = note::flow(&words, cols, GAP);
    let lines = detail(note, cols, note::TALLEST - listed - rows);
    let below = if lines.is_empty() { 0.2 } else { lines.len() as f32 + 0.5 };
    for (i, (line, title)) in lines.into_iter().enumerate() {
        let row = y + 0.2 + i as f32;
        if title {
            s.bold(0.0, row, line, t.bright)
        } else {
            s.text(0.0, row, line, t.text)
        };
    }
    y += below;
    // `h` and `l` go through these.
    for (((text, action), (col, row)), key) in words.into_iter().zip(places).zip(keys) {
        let row = y + row;
        match action {
            Action::Offer(id, i) if focus == Some(PanelItem::NoteAction(id, i)) => {
                s.bold(col, row, &*text, t.bright);
                s.ops.push(Op::Mark { col, row });
                s.click(col - 1.0, row, wide_bold(&text) + 2.0, action);
            }
            _ if key.is_empty() => word(s, col, row, &text, action, t),
            _ => keyed(s, col, row, key, &text[key.len() + 1..], action, t),
        }
    }
    y + rows as f32
}

/// The lines about one notification, at most this many: the whole title if the
/// list cut it, and the text.
fn detail(note: &Note, cols: f32, most: usize) -> Vec<(String, bool)> {
    let app = wide(&fit(&note.app, APP));
    let cut = wide_bold(&note.title) > cols - time() - 1.0 - app;
    let title = if cut { wrap_bold(&note.title, cols, 2) } else { Vec::new() };
    let body = wrap(&note.body, cols, most.saturating_sub(title.len()));
    title.into_iter().map(|l| (l, true)).chain(body.into_iter().map(|l| (l, false))).collect()
}
