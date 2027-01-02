use super::*;
use crate::{
    notes::Note,
    render::{fit, fit_bold, scene::Hit, wrap, wrap_bold},
    state::Action,
    update,
};

/// Widest a line may get.
const WIDTH: f32 = 44.0;
/// Narrower boxes look lost.
const MIN: f32 = 16.0;
/// Lines of the text at first. Below the pointer there are more.
const BRIEF: usize = 2;
/// Lines that a notification with everything it has may take.
pub const TALLEST: usize = 13;
/// Cells between two words.
const GAP: f32 = 3.0;
/// Longest label of something the app offers.
const LABEL: usize = 14;

/// A notification that just came in. It shows all it has while the pointer
/// rests on it, and keeps its width.
pub fn scene(note: &Note, ui: &Ui, model: &Model, t: &Theme) -> Scene {
    let reading = ui.is_reading();
    let color = match note.urgency {
        _ if note.is_critical() => t.red,
        crate::notes::Urgency::Low => t.dim,
        _ => t.plum,
    };
    let mut s = Scene { pad_y: 4, ..Scene::default() };
    s.title = vec![(fit_bold(&note.app.to_lowercase(), WIDTH / 2.0), color)];
    if note.is_critical() {
        s.frame = Some(t.red);
    }
    let covered = ui.covered();
    if covered > 0 {
        s.note = Some((format!("+{covered}"), t.dim));
    }

    let titles = wrap_bold(&note.title, WIDTH, 2);
    let mut words = words(note);
    let row = words.iter().map(|(text, _)| wide(text) + GAP).sum::<f32>() - GAP;
    let (_, rows) = flow(&words, WIDTH, GAP);
    let lines = TALLEST - titles.len();
    let body = |rows| wrap(&note.body, WIDTH, lines.saturating_sub(rows));
    let head =
        wide_bold(&s.title[0].0) + s.note.as_ref().map_or(0.0, |(n, _)| wide_bold(n) + 2.0) + 2.0;
    let title = titles.iter().map(|l| wide_bold(l)).fold(0.0, f32::max);
    let widest = body(rows).iter().map(|l| wide(l)).fold(title, f32::max);
    let cols = widest.max(row).max(head).clamp(MIN, WIDTH);
    s.cols = cols;
    // The keys get no more room than there is anyway.
    let keyed = |(text, action): &mut (String, Action)| {
        let (mods, key) = keys(action, model)?;
        let all = format!("{mods}{key} {text}");
        (wide(mods.as_str()) + wide_bold(&key) + wide(" ") + wide(text) <= cols + 0.01)
            .then(|| (mods, key, std::mem::replace(text, all)))
    };
    let keyed: Vec<_> = words.iter_mut().map(keyed).collect();
    let (places, rows) = flow(&words, cols, GAP);

    let mut y = 0.0;
    let title = if reading { titles } else { vec![fit_bold(&note.title, cols)] };
    for line in title {
        s.bold(0.0, y, line, t.bright);
        y += 1.0;
    }
    // What to press matters more here than what it says.
    let update = keys(&Action::OpenNote(note.id), model)
        .filter(|(mods, key)| update::is_news(note) && wide(mods) + wide_bold(key) + 10.0 <= cols);
    let text = match (&update, reading) {
        (Some((mods, key)), false) => {
            let at = s.text(0.0, y, mods.as_str(), t.dim);
            hint(&mut s, at, y, key, "to update", t);
            y += 1.0;
            Vec::new()
        }
        (_, true) => body(rows),
        (None, false) => wrap(&note.body, cols, BRIEF),
    };
    for line in text {
        s.text(0.0, y, line, t.text);
        y += 1.0;
    }
    // The words below the text get some room, as they do something else.
    let click = Some(Action::OpenNote(note.id));
    let (long, high) = (cols + 2.0, if reading { y + 0.5 } else { y + 1.0 });
    s.hits.push(Hit { col: -1.0, row: -0.5, cols: long, rows: high, click, ..Hit::default() });
    if reading {
        y += 0.3;
        for (((text, action), keyed), (col, row)) in words.into_iter().zip(keyed).zip(places) {
            let row = y + row;
            let Some((mods, key, does)) = keyed else {
                word(&mut s, col, row, &text, action, t);
                continue;
            };
            let at = s.text(col, row, mods, t.dim);
            hint(&mut s, at, row, &key, &does, t);
            s.click(col - 1.0, row, wide(&text) + 2.0, action);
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

/// The keys that Hyprland has for one of these words: modifiers and key.
fn keys(action: &Action, model: &Model) -> Option<(String, String)> {
    let command = match action {
        Action::OpenNote(_) => "open",
        Action::DismissNote(_) => "dismiss",
        _ => return None,
    };
    let found = model.shortcuts.iter().find(|s| s.command == command)?;
    let mods = found.mods(false);
    Some((if mods.is_empty() { mods } else { mods + " " }, found.key()))
}

/// Places for words in rows of this many cells, and the number of rows. The
/// last word sits at the end, away from the others.
pub fn flow(words: &[(String, Action)], cols: f32, gap: f32) -> (Vec<(f32, f32)>, usize) {
    let (mut places, mut col, mut row) = (Vec::new(), 0.0, 0);
    for (i, (text, _)) in words.iter().enumerate() {
        let wide = wide(text);
        if col > 0.0 && col + wide > cols + 0.01 {
            (col, row) = (0.0, row + 1);
        }
        let last = i + 1 == words.len();
        let at = if last { (cols - wide).max(0.0) } else { col };
        places.push((at, row as f32));
        col += wide + gap;
    }
    (places, row + 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::scene::Op;

    #[test]
    fn words_go_on_in_the_next_row() {
        let words = |words: &[&str]| -> Vec<(String, Action)> {
            words.iter().map(|w| (w.to_string(), Action::ClearNotes)).collect()
        };
        let row = words(&["open", "reply", "dismiss"]);
        assert_eq!(flow(&row, 30.0, 3.0), (vec![(0.0, 0.0), (7.0, 0.0), (23.0, 0.0)], 1));
        assert_eq!(flow(&row, 22.0, 3.0), (vec![(0.0, 0.0), (7.0, 0.0), (15.0, 0.0)], 1));
        assert_eq!(flow(&row, 21.0, 3.0), (vec![(0.0, 0.0), (7.0, 0.0), (14.0, 1.0)], 2));
        assert_eq!(flow(&words(&["dismiss"]), 16.0, 3.0), (vec![(9.0, 0.0)], 1));
    }

    #[test]
    fn words_show_the_keys_that_do_the_same() {
        for name in ["note-read", "note-long", "note-most", "note-short-read"] {
            let (mut model, ui) = crate::preview::sample(name).unwrap();
            let note = ui.note().and_then(|id| model.note(id)).unwrap().clone();
            let keyed = scene(&note, &ui, &model, &Theme::default());
            model.shortcuts.clear();
            let plain = scene(&note, &ui, &model, &Theme::default());
            let texts = |s: &Scene| -> Vec<String> {
                let texts = s.ops.iter().filter_map(|op| match op {
                    Op::Text { text, .. } => Some(text.trim().to_owned()),
                    _ => None,
                });
                texts.collect()
            };
            let has = |s: &Scene, text: &str| texts(s).iter().any(|t| t == text);
            assert!(has(&keyed, "super") && has(&keyed, "o") && has(&keyed, "x"), "{name}");
            assert!(has(&plain, "open") && !has(&plain, "super"), "{name}");
            // No wider, and a click on the keys counts as well.
            assert_eq!(keyed.cols, plain.cols, "{name}");
            let id = ui.target_note().unwrap();
            for (action, wide) in [(Action::OpenNote(id), 12.0), (Action::DismissNote(id), 15.0)] {
                let hit = |h: &&Hit| h.click.as_ref() == Some(&action) && h.rows == 1.0;
                let hit = keyed.hits.iter().find(hit).unwrap();
                assert_eq!(hit.cols, wide + 2.0, "{name}");
            }
        }
    }
}
