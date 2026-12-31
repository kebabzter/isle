use super::*;
use crate::{
    launch::Mode,
    render::{cells, fit, fit_left, scene::Op},
    state::Action,
};

const COLS: u16 = 64;

/// The app and PDF launcher.
pub fn scene(ui: &Ui, t: &Theme) -> Scene {
    let l = &ui.launcher;
    let mode = l.mode();
    let tab = |m, name: &str| (name.to_owned(), if m == mode { t.bright } else { t.dim });
    let mut s = Scene {
        cols: COLS,
        pad_y: 6,
        title: vec![tab(Mode::Apps, "apps"), tab(Mode::Pdf, "pdf")],
        note: Some((format!("{}/{}", l.matches(), l.total()), t.dim)),
        ..Scene::default()
    };

    let prompt = s.bold(0.0, 0.0, "> ", t.green);
    // Keep the end of a long query in view.
    let query = fit_left(&l.query(), COLS as usize - 4);
    let end = s.text(prompt, 0.0, query.clone(), t.bright);
    s.ops.push(Op::Cursor { col: end, row: 0.0 });
    if query.is_empty() {
        let hint = match mode {
            Mode::Apps => "time to search huh..",
            Mode::Pdf => "open a pdf..",
        };
        s.text(end + 1.0, 0.0, hint, t.dim);
    }

    let mut row = 1.4;
    s.ops.push(Op::Rule { col: 0.0, row: row - 0.2, cells: None });
    for (at, entry, found, selected) in l.page() {
        if selected {
            s.ops.push(Op::Select { col: 0.0, row, cells: COLS });
        }
        let room = COLS as usize - 2;
        let detail = match mode {
            Mode::Apps => fit(&entry.detail, 22),
            Mode::Pdf => fit_left(&entry.detail, 26),
        };
        let title = fit(&entry.title, room - cells(&detail) - 2);
        title_spans(&mut s, 1.0, row, &title, &found.matched, selected, t);
        s.text((COLS - 1) as f32 - cells(&detail) as f32, row, detail, t.dim);
        s.click(0.0, row, COLS as f32, Action::Pick(at));
        row += 1.0;
    }
    if l.matches() == 0 {
        let text = match (l.total(), mode) {
            (0, Mode::Apps) => "looking for apps..",
            (0, Mode::Pdf) => "no pdfs in the configured folders",
            _ => "nothing matches",
        };
        s.text(1.0, row, text, t.dim);
        row += 1.0;
    }
    s.rows = row;
    s
}

/// The title, with matched characters picked out.
fn title_spans(
    s: &mut Scene,
    col: f32,
    row: f32,
    title: &str,
    matched: &[u32],
    selected: bool,
    t: &Theme,
) {
    let plain = if selected { t.bright } else { t.text };
    let mut col = col;
    let mut run = String::new();
    let mut run_hit = false;
    let mut flush = |s: &mut Scene, run: &mut String, hit: bool| {
        if !run.is_empty() {
            let text = std::mem::take(run);
            col =
                if hit { s.bold(col, row, text, t.yellow) } else { s.text(col, row, text, plain) };
        }
    };
    // The matcher counts graphemes, and so does this.
    for (i, g) in unicode_segmentation::UnicodeSegmentation::graphemes(title, true).enumerate() {
        let hit = matched.binary_search(&(i as u32)).is_ok() && g != "…";
        if hit != run_hit {
            flush(s, &mut run, run_hit);
            run_hit = hit;
        }
        run.push_str(g);
    }
    flush(s, &mut run, run_hit);
}
