use super::*;
use crate::render::{fit_bold, scene::Op};

/// Fewest columns. So it stays still for the first characters.
const LEAST: f32 = 20.0;
const MOST: f32 = 60.0;

/// What the lock screen shows once someone types.
#[derive(Debug, Default)]
pub struct Field<'a> {
    /// Number of characters, which are never shown.
    pub typed: usize,
    /// Waiting to hear whether the password is right.
    pub checking: bool,
    /// Why it did not work.
    pub told: Option<&'a str>,
    /// Keyboard layout, if there is more than one.
    pub layout: Option<&'a str>,
    pub caps: bool,
}

pub fn scene(field: &Field, t: &Theme) -> Scene {
    let mut s = Scene { rows: 1.0, pad_y: 3, ..Scene::default() };
    if let Some(told) = field.told {
        s.cols = s.bold(0.0, 0.0, fit_bold(told, MOST), t.clay);
        return s;
    }
    // What goes wrong most often: the wrong layout, or caps lock.
    let right =
        [(field.caps, "caps", t.clay), (field.layout.is_some(), field.layout.unwrap_or(""), t.dim)];
    let right: Vec<_> = right.into_iter().filter(|(on, ..)| *on).collect();
    let taken: f32 = right.iter().map(|(_, text, _)| wide(text) + 2.0).sum();

    let start = 2.0;
    s.bold(0.0, 0.0, ">", t.green);
    let shown = field.typed.min(((MOST - taken - 3.0) / wide_bold("•").max(0.1)) as usize);
    let dots = "•".repeat(shown);
    let end = match field.checking {
        true => s.shine(start, 0.0, dots, t.dim, t.bright),
        false => s.bold(start, 0.0, dots, t.bright),
    };
    if !field.checking {
        s.ops.push(Op::Cursor { col: end, row: 0.0 });
    }
    s.cols = (end + 1.0 + taken).max(LEAST);
    let mut col = s.cols;
    for (_, text, color) in right.iter().rev() {
        col -= wide(text);
        s.text(col, 0.0, *text, *color);
        col -= 2.0;
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cols(field: &Field) -> f32 {
        let s = scene(field, &Theme::default());
        // Nothing pokes out, and nothing overlaps.
        let mut ends: Vec<(f32, f32)> = Vec::new();
        for op in &s.ops {
            if let Op::Text { col, text, .. } = op {
                ends.push((*col, col + wide(text)));
            }
        }
        ends.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert!(ends.windows(2).all(|w| w[0].1 <= w[1].0), "{ends:?}");
        assert!(ends.last().unwrap().1 <= s.cols, "{ends:?}");
        s.cols
    }

    #[test]
    fn it_grows_with_the_password_up_to_a_point() {
        let typed = |typed| Field { typed, layout: Some("us"), caps: true, ..Field::default() };
        assert_eq!(cols(&typed(1)), cols(&typed(7)));
        assert!(cols(&typed(20)) > cols(&typed(7)));
        assert_eq!(cols(&typed(100)), MOST);
        assert_eq!(cols(&Field { typed: 500, checking: true, ..Field::default() }), MOST);
    }

    #[test]
    fn long_reasons_are_cut() {
        let long = "The account is locked due to 3 failed logins. (10 minutes left to unlock)";
        assert_eq!(cols(&Field { told: Some(long), ..Field::default() }), MOST);
        assert_eq!(cols(&Field { told: Some("wrong password"), ..Field::default() }), 14.0);
    }
}
