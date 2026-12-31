use super::*;
use crate::{
    notes::{Note, age},
    render::{
        cells, fit,
        scene::{Hit, Op},
        wrap,
    },
    state::{Action, INBOX, PanelItem},
};

/// Most lines of text shown of the focused notification.
const LINES: usize = 4;
/// Longest name of an app.
const APP: usize = 9;

/// Open notifications, the newest first, and below them what the focused one
/// says. The pointer chooses by clicking, since on its way to the words at the
/// bottom it passes other notifications.
pub fn slide(s: &mut Scene, ui: &Ui, model: &Model, t: &Theme) -> f32 {
    let cols = s.cols as usize;
    if model.notes.is_empty() {
        let text = if model.inbox { "all quiet" } else { "another program has them" };
        s.text(0.0, 0.0, text, t.dim);
        return 1.0;
    }
    let focus = ui.item(model);
    let page = ui.inbox_page(model);
    let len = model.notes.len();
    // Which part of a longer list this is.
    s.note = Some(if len > INBOX {
        (format!("{}-{}/{len}", page.start + 1, page.end), t.dim)
    } else {
        ("clear".into(), t.dim)
    });
    if len <= INBOX {
        let click = Some(Action::ClearNotes);
        let (col, cols) = (cols as f32 - 5.5, 6.5);
        s.hits.push(Hit { col, row: -1.2, cols, rows: 1.1, click, ..Hit::default() });
    }

    let mut y = 0.0;
    s.scroll(-1.0, -0.5, cols as f32 + 2.0, page.len() as f32 + 0.5, Target::Notes);
    let newest: Vec<&Note> = model.notes.iter().rev().collect();
    for note in &newest[page] {
        let focused = focus.and_then(PanelItem::note) == Some(note.id);
        let when = age(note.at, model.unix);
        // The app sits left of a column for the time.
        let app = fit(&note.app.to_lowercase(), APP);
        let end = cols - 4;
        let room = end - cells(&app) - 1;
        s.hits.push(Hit {
            col: -1.0,
            row: y,
            cols: cols as f32 + 2.0,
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
        let title = fit(&note.title, room);
        match (focused, note.seen) {
            (true, _) => s.bold(0.0, y, title, t.bright),
            (_, false) => s.text(0.0, y, title, t.bright),
            _ => s.text(0.0, y, title, t.dim),
        };
        let color = if note.is_critical() { t.red } else { t.dim };
        s.text((end - cells(&app)) as f32, y, app, color);
        s.text((cols - cells(&when)) as f32, y, when, t.dim);
        y += 1.0;
    }

    let Some(note) = focus.and_then(PanelItem::note).and_then(|id| model.note(id)) else {
        return y;
    };
    y += 0.5;
    s.ops.push(Op::Rule { col: 0.0, row: y - 0.12, cells: Some(cols as u16) });
    let lines = detail(note, cols);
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
    offer(s, y, note, focus, t);
    y + 1.0
}

/// The lines about one notification: the whole title if the list cut it, and
/// the text.
fn detail(note: &Note, cols: usize) -> Vec<(String, bool)> {
    let app = cells(&fit(&note.app, APP));
    let cut = cells(&note.title) > cols - 5 - app;
    let title = if cut { wrap(&note.title, cols, 2) } else { Vec::new() };
    let body = wrap(&note.body, cols, LINES);
    title.into_iter().map(|l| (l, true)).chain(body.into_iter().map(|l| (l, false))).collect()
}

/// What the notification offers. `h` and `l` go through these.
fn offer(s: &mut Scene, row: f32, note: &Note, focus: Option<PanelItem>, t: &Theme) {
    let mut words = note::words(note);
    let Some((last, away)) = words.pop() else { return };
    let end = s.cols as f32 - cells(&last) as f32;
    word(s, end, row, &last, away, t);
    let mut col = 0.0;
    for (text, action) in words {
        let next = col + cells(&text) as f32 + 2.0;
        if next > end + 1.0 {
            break;
        }
        let item = match action {
            Action::Offer(id, i) => PanelItem::NoteAction(id, i),
            _ => PanelItem::Note(note.id),
        };
        if focus == Some(item) && matches!(item, PanelItem::NoteAction(..)) {
            s.bold(col, row, &*text, t.bright);
            s.ops.push(Op::Mark { col, row });
            s.click(col - 1.0, row, cells(&text) as f32 + 2.0, action);
        } else {
            word(s, col, row, &text, action, t);
        }
        col = next;
    }
}
