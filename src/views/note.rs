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
/// Lines of the text at first. Below the pointer there are more.
const BRIEF: usize = 2;
/// Lines that a notification with everything it has may take.
pub const TALLEST: usize = 13;
/// Cells between two words.
const GAP: usize = 3;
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
    let words = words(note);
    let row = words.iter().map(|(text, _)| cells(text) + GAP).sum::<usize>().saturating_sub(GAP);
    let (_, rows) = flow(&words, WIDTH, GAP);
    let body = wrap(&note.body, WIDTH, TALLEST - titles.len() - rows);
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
        // With the final width there may be more rows than without.
        let (places, rows) = flow(&words, cols, GAP);
        for ((text, action), (col, row)) in words.into_iter().zip(places) {
            word(&mut s, col, y + row, &text, action, t);
        }
        y += rows as f32;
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

/// Places for words in rows of this many cells, and the number of rows. The
/// last word sits at the end, away from the others.
pub fn flow(words: &[(String, Action)], cols: usize, gap: usize) -> (Vec<(f32, f32)>, usize) {
    let (mut places, mut col, mut row) = (Vec::new(), 0, 0);
    for (i, (text, _)) in words.iter().enumerate() {
        let wide = cells(text);
        if col > 0 && col + wide > cols {
            (col, row) = (0, row + 1);
        }
        let last = i + 1 == words.len();
        let at = if last { cols.saturating_sub(wide) } else { col };
        places.push((at as f32, row as f32));
        col += wide + gap;
    }
    (places, row + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_go_on_in_the_next_row() {
        let words = |words: &[&str]| -> Vec<(String, Action)> {
            words.iter().map(|w| (w.to_string(), Action::ClearNotes)).collect()
        };
        let row = words(&["open", "reply", "dismiss"]);
        assert_eq!(flow(&row, 30, 3), (vec![(0.0, 0.0), (7.0, 0.0), (23.0, 0.0)], 1));
        assert_eq!(flow(&row, 22, 3), (vec![(0.0, 0.0), (7.0, 0.0), (15.0, 0.0)], 1));
        assert_eq!(flow(&row, 21, 3), (vec![(0.0, 0.0), (7.0, 0.0), (14.0, 1.0)], 2));
        assert_eq!(flow(&words(&["dismiss"]), 16, 3), (vec![(9.0, 0.0)], 1));
    }
}
