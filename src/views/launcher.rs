use super::*;
use crate::{
    launch::Mode,
    render::{
        fit, fit_bold, fit_left, is_free,
        scene::{Hit, Op},
        wide, wide_bold,
    },
    state::Action,
};

const COLS: f32 = 64.0;

/// The launcher for apps, PDFs, projects and what was copied.
pub fn scene(ui: &Ui, model: &Model, t: &Theme) -> Scene {
    let l = &ui.launcher;
    let mode = l.mode();
    let tab = |m: Mode| (m.name().to_owned(), if m == mode { t.bright } else { t.dim });
    // Who types knows what to do.
    let helps = ui.hinted && l.query().is_empty();
    let mut s = Scene {
        cols: COLS,
        pad_y: 6,
        title: Mode::ALL.map(tab).to_vec(),
        note: match ui.echo() {
            Some(flash) => Some(flash::echo(flash, model, t)),
            None if helps => None,
            None => Some((format!("{}/{}", l.matches(), l.total()), t.dim)),
        },
        hints: match mode {
            _ if !helps => Vec::new(),
            Mode::Clipboard => vec![("tab", "next list"), ("ctrl x", "forget")],
            _ => vec![("tab", "next list")],
        },
        ..Scene::default()
    };
    // The labels in the frame are tabs. Where they start depends a little on
    // the corners, so the areas meet halfway.
    let (mut col, mut next) = (-1.0, -0.5);
    for mode in Mode::ALL {
        next += wide_bold(mode.name()) + 2.0;
        let click = Some(Action::SwitchMode(mode));
        s.hits.push(Hit { col, row: -1.2, cols: next - col, rows: 1.1, click, ..Hit::default() });
        col = next;
    }

    // What is typed lines up with the titles below.
    let prompt = 2.0;
    s.bold(0.0, 0.0, ">", t.green);
    // Keep the end of a long query in view.
    let query = fit_left(&l.query(), COLS - 4.0);
    let end = s.text(prompt, 0.0, query.clone(), t.bright);
    s.ops.push(Op::Cursor { col: end, row: 0.0 });
    if query.is_empty() {
        let hint = match mode {
            Mode::Apps => "time to search huh..",
            Mode::Pdf => "open a pdf..",
            Mode::Projects => "get to work..",
            Mode::Clipboard => "what was it again..",
        };
        s.text(end + 2.0, 0.0, hint, t.dim);
    }

    let mut row = 1.4;
    s.ops.push(Op::Rule { col: 0.0, row: row - 0.29, cells: None });
    for (at, entry, found, selected) in l.page() {
        if selected {
            s.ops.push(Op::Select { col: 0.0, row, cells: COLS });
        }
        let room = COLS - 3.0;
        let asks = selected && l.is_asking();
        let detail = match mode {
            _ if asks => "enter again if you mean it".into(),
            Mode::Apps | Mode::Clipboard => fit(&entry.detail, 22),
            Mode::Pdf | Mode::Projects => fit_left(&entry.detail, 26),
        };
        let title = fit_bold(&entry.title, room - wide(&detail) - 2.0);
        if entry.open {
            s.text(0.0, row, "•", t.green);
        }
        title_spans(&mut s, 2.0, row, &title, &found.matched, selected, t);
        s.text(
            COLS - 1.0 - wide(&detail),
            row,
            detail,
            if asks { t.clay } else { [t.dim, t.text][selected as usize] },
        );
        s.click(0.0, row, COLS, Action::Pick(at));
        row += 1.0;
    }
    if l.matches() == 0 {
        let text = match (l.total(), mode) {
            (0, Mode::Apps) => "looking for apps..",
            (0, Mode::Pdf) => "no pdfs in the configured folders",
            (0, Mode::Projects) => "no projects in the configured folders",
            (0, Mode::Clipboard) => "nothing copied yet",
            _ => "nothing matches",
        };
        s.text(2.0, row, text, t.dim);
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
            col = match hit {
                // Bold would push the rest of the title around.
                true if is_free() => s.text(col, row, text, t.yellow),
                true => s.bold(col, row, text, t.yellow),
                false => s.text(col, row, text, plain),
            };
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
