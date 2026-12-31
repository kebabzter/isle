use super::*;
use crate::{
    notes::Note,
    render::{cells, fit, scene::Hit, wrap},
    state::Action,
};

/// Widest a line may get.
const WIDTH: usize = 44;
/// Narrower boxes look lost.
const MIN: usize = 16;
/// Lines of the text at first, and once the pointer rests on it.
const BRIEF: usize = 2;
const FULL: usize = 8;
/// Longest label of something the app offers.
const LABEL: usize = 14;

/// A notification that just came in. It shows all it has while the pointer
/// rests on it, and keeps its width.
pub fn scene(note: &Note, ui: &Ui, t: &Theme) -> Scene {
    let reading = ui.is_reading();
    let color = match note.urgency {
        _ if note.is_critical() => t.red,
        crate::notes::Urgency::Low => t.dim,
        _ => t.plum,
    };
    let mut s = Scene { pad_y: 4, ..Scene::default() };
    s.title = vec![(fit(&note.app, WIDTH / 2), color)];
    if note.is_critical() {
        s.frame = Some(t.red);
    }
    let covered = ui.covered();
    if covered > 0 {
        s.note = Some((format!("+{covered}"), t.dim));
    }

    let titles = wrap(&note.title, WIDTH, 2);
    let body = wrap(&note.body, WIDTH, FULL);
    let words = words(note);
    let row = words.iter().map(|(text, _)| cells(text) + 3).sum::<usize>().saturating_sub(3);
    let head = cells(&s.title[0].0) + s.note.as_ref().map_or(0, |(n, _)| cells(n) + 2) + 2;
    let widest = titles.iter().chain(&body).map(|l| cells(l)).max().unwrap_or(0);
    let cols = widest.max(row).max(head).clamp(MIN, WIDTH);
    s.cols = cols as u16;

    let mut y = 0.0;
    let title = if reading { titles } else { vec![fit(&note.title, cols)] };
    for line in title {
        s.bold(0.0, y, line, t.bright);
        y += 1.0;
    }
    for line in if reading { body } else { wrap(&note.body, cols, BRIEF) } {
        s.text(0.0, y, line, t.text);
        y += 1.0;
    }
    // The words below the text get some room, as they do something else.
    let click = Some(Action::OpenNote(note.id));
    let (wide, rows) = (cols as f32 + 2.0, if reading { y + 0.5 } else { y + 1.0 });
    s.hits.push(Hit { col: -1.0, row: -0.5, cols: wide, rows, click, ..Hit::default() });
    if reading {
        y += 0.3;
        offer(&mut s, y, cols as f32, words, t);
        y += 1.0;
    }
    s.rows = y;
    s
}

/// What can be done about a notification, in words. Putting it away comes last.
pub fn words(note: &Note) -> Vec<(String, Action)> {
    let mut words = Vec::new();
    if note.opens() {
        words.push(("open".to_owned(), Action::OpenNote(note.id)));
    }
    let labels = note.actions.iter().enumerate();
    words.extend(
        labels
            .map(|(i, (_, label))| (fit(&label.to_lowercase(), LABEL), Action::Offer(note.id, i))),
    );
    words.push(("dismiss".to_owned(), Action::DismissNote(note.id)));
    words
}

/// The words in a row, the last one at the end. Those without room are left out.
fn offer(s: &mut Scene, row: f32, cols: f32, mut words: Vec<(String, Action)>, t: &Theme) {
    let Some((last, away)) = words.pop() else { return };
    let end = cols - cells(&last) as f32;
    word(s, end, row, &last, away, t);
    let mut col = 0.0;
    for (text, action) in words {
        let next = col + cells(&text) as f32 + 3.0;
        if next > end {
            break;
        }
        word(s, col, row, &text, action, t);
        col = next;
    }
}
