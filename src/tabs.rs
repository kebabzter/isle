//! Tabs that people add themselves. Each is a program in `tabs` next to the
//! settings, and isle shows what it prints, as a terminal would.

use std::{
    collections::BTreeSet,
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
    time::{Duration, SystemTime},
};

use crate::render::{Rgb, Shade, Theme, cells, fit_grid};

/// Cells in a line of a tab, whether it is built in or not.
pub const WIDTH: u16 = 34;
/// Most lines of a tab, so that it fits on any screen.
const MOST: usize = 12;
/// What was printed is still worth a look for this long, until there is more.
const RECENT: Duration = Duration::from_secs(60);

/// The name of a tab for that of a program, without what comes after a dot. It
/// lives as long as isle, so that these tabs are as easy to pass around as the
/// built-in ones. Each is only kept once.
pub fn name(file: &str) -> Option<&'static str> {
    static KNOWN: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());
    let name = file.trim().split('.').next()?;
    if name.is_empty() || name.contains(|c: char| c == '/' || c.is_control()) {
        return None;
    }
    let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    Some(known.get(name).copied().unwrap_or_else(|| {
        let name = Box::leak(name.to_owned().into_boxed_str());
        known.insert(name);
        name
    }))
}

/// Why there is nothing to show.
#[derive(Clone, Debug, PartialEq)]
pub struct Trouble {
    pub what: String,
    pub why: String,
}

impl Trouble {
    pub fn new(what: impl Into<String>, why: impl Into<String>) -> Self {
        Trouble { what: what.into(), why: why.into() }
    }
}

/// The program behind a tab.
#[derive(Clone, Debug, PartialEq)]
pub struct Script {
    pub path: PathBuf,
    /// How long that which it printed stays good, as in `weather.10m.sh`.
    pub every: Option<Duration>,
    saved: Option<SystemTime>,
}

impl Script {
    /// The name of the file.
    pub fn file(&self) -> String {
        self.path.file_name().unwrap_or_default().to_string_lossy().into_owned()
    }
}

/// The names of all programs for tabs, whether they may run or not.
pub fn names(dir: &Path) -> Vec<&'static str> {
    let files = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path());
    let files = files.filter(|path| path.is_file());
    let names = files.filter_map(|path| path.file_name()?.to_str().and_then(name));
    let mut names: Vec<_> = names.filter(|name| !name.ends_with('~')).collect();
    names.sort_unstable();
    names.dedup();
    names
}

/// The program for a tab.
pub fn find(dir: &Path, name: &str) -> Result<Script, Trouble> {
    let fits = |path: &PathBuf| {
        let file = path.file_name().unwrap_or_default().to_string_lossy();
        // Some editors leave such a copy behind.
        file.split('.').next() == Some(name) && !file.ends_with('~') && path.is_file()
    };
    let files = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path());
    let mut files: Vec<PathBuf> = files.filter(fits).collect();
    files.sort();
    let runs = |p: &&PathBuf| p.metadata().is_ok_and(|m| m.permissions().mode() & 0o111 != 0);
    // The source of a program may be next to it.
    let Some(path) = files.iter().find(runs).or(files.first()) else {
        return Err(Trouble::new(format!("there is no {name} yet"), format!("in {}", short(dir))));
    };
    if !runs(&path) {
        let file = path.file_name().unwrap_or_default().to_string_lossy();
        let why = format!("chmod +x {}", short(path));
        return Err(Trouble::new(format!("{file} may not run"), why));
    }
    let every = path.file_name().unwrap_or_default().to_string_lossy();
    let every = every.split('.').skip(1).find_map(length);
    let saved = path.metadata().and_then(|m| m.modified()).ok();
    Ok(Script { path: path.clone(), every, saved })
}

/// A path as people write it.
fn short(path: &Path) -> String {
    let home = std::env::var_os("HOME").filter(|h| !h.is_empty());
    match home.and_then(|home| path.strip_prefix(home).ok()) {
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

/// `10s`, `5m`, `1h` or `1d`.
fn length(text: &str) -> Option<Duration> {
    let unit = match text.chars().last()? {
        's' => 1,
        'm' => 60,
        'h' => 60 * 60,
        'd' => 24 * 60 * 60,
        _ => return None,
    };
    let count: u32 = text[..text.len() - 1].parse().ok()?;
    Some(Duration::from_secs(u64::from(count.max(1)) * unit))
}

/// The last time a program ran.
#[derive(Clone, Debug)]
pub struct Run {
    pub script: Script,
    /// When it was done. Nothing if it still runs.
    pub done: Option<SystemTime>,
    pub worked: bool,
}

/// What to do about a tab.
#[derive(Debug, PartialEq)]
pub enum Plan {
    /// Run its program. If what is there is old, show nothing until then.
    Run { fresh: bool },
    /// What is there is good for this long.
    Wait(Duration),
    /// What is there stays until the tab is opened again.
    Stay,
}

/// What to do about a tab on show. It may have been `opened` just now.
pub fn plan(last: Option<&Run>, script: &Script, opened: bool, now: SystemTime) -> Plan {
    let Some(last) = last else { return Plan::Run { fresh: true } };
    let Some(done) = last.done else { return Plan::Stay };
    if last.script != *script {
        return Plan::Run { fresh: true };
    }
    // After the clock was set back, nobody knows.
    let age = now.duration_since(done).unwrap_or(Duration::MAX);
    let every = script.every.unwrap_or_default();
    let run = Plan::Run { fresh: !last.worked || age > every.max(RECENT) };
    match every.checked_sub(age).filter(|left| !left.is_zero()) {
        // It may work by now.
        _ if opened && !last.worked => run,
        Some(left) => Plan::Wait(left),
        None if opened || script.every.is_some() => run,
        None => Plan::Stay,
    }
}

/// The colour of some text.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Ink {
    #[default]
    Plain,
    Shade(Shade),
    /// Whatever in the theme comes close.
    Like(Rgb),
}

/// How text looks from here on.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Look {
    ink: Ink,
    bold: bool,
    faint: bool,
}

impl Look {
    fn color(self, t: &Theme) -> Rgb {
        match self.ink {
            Ink::Plain if self.bold => t.bright,
            Ink::Plain if self.faint => t.dim,
            Ink::Plain => t.text,
            Ink::Shade(shade) => t.get(shade),
            Ink::Like(color) => t.nearest(color),
        }
    }

    /// Go by the numbers between `ESC [` and `m`.
    fn change(&mut self, codes: &str) {
        let mut codes = codes.split([';', ':']).map(|c| match c {
            "" => Some(0),
            c => c.parse::<u16>().ok(),
        });
        while let Some(code) = codes.next() {
            match code {
                Some(0) => *self = Look::default(),
                Some(1) => self.bold = true,
                Some(2) => self.faint = true,
                Some(22) => (self.bold, self.faint) = (false, false),
                Some(n @ (30..=37 | 90..=97)) => self.ink = Ink::Shade(shade(n % 10, n >= 90)),
                Some(39) => self.ink = Ink::Plain,
                Some(38) => match codes.next().flatten() {
                    Some(5) => {
                        if let Some(n) = codes.next().flatten() {
                            self.ink = of_256(n);
                        }
                    }
                    Some(2) => {
                        let part = || codes.next().flatten().map(|n| n.min(255) as u8);
                        let parts: Vec<Option<u8>> = std::iter::repeat_with(part).take(3).collect();
                        if let [Some(r), Some(g), Some(b)] = parts[..] {
                            self.ink = Ink::Like(Rgb(r, g, b));
                        }
                    }
                    _ => {}
                },
                // A background would not fit in. Its numbers are no colours of text.
                Some(48) => {
                    let skip = if codes.next().flatten() == Some(5) { 1 } else { 3 };
                    codes.by_ref().take(skip).for_each(drop);
                }
                _ => {}
            }
        }
    }
}

/// The colours of a terminal, by their place among the first eight.
fn shade(n: u16, light: bool) -> Shade {
    match n {
        0 if light => Shade::Dim,
        0 => Shade::Faint,
        1 => Shade::Red,
        2 => Shade::Green,
        3 => Shade::Yellow,
        4 => Shade::Blue,
        5 => Shade::Plum,
        6 => Shade::Aqua,
        _ if light => Shade::Bright,
        _ => Shade::Text,
    }
}

/// The 256 colours: those above, a cube of 6 by 6 by 6, and greys.
fn of_256(n: u16) -> Ink {
    match n {
        0..=15 => Ink::Shade(shade(n % 8, n >= 8)),
        16..=231 => {
            let level = |n: u16| if n == 0 { 0 } else { (55 + n * 40) as u8 };
            let n = n - 16;
            Ink::Like(Rgb(level(n / 36), level(n / 6 % 6), level(n % 6)))
        }
        232..=243 => Ink::Shade(Shade::Dim),
        _ => Ink::Shade(Shade::Text),
    }
}

/// Text in one look.
#[derive(Clone, Debug, PartialEq)]
struct Span {
    text: String,
    look: Look,
}

/// A line of a tab. What comes after a tab stop goes to the right edge.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    left: Vec<Span>,
    right: Option<Vec<Span>>,
}

/// A piece of a line, ready to be drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub col: usize,
    pub text: String,
    pub color: Rgb,
    pub bold: bool,
}

impl Line {
    fn is_empty(&self) -> bool {
        self.left.is_empty() && self.right.is_none()
    }

    fn push(&mut self, text: &mut String, look: Look) {
        let text = std::mem::take(text);
        if !text.is_empty() {
            self.right.as_mut().unwrap_or(&mut self.left).push(Span { text, look });
        }
    }

    /// Lay it out. If it is too long, the left part has to give way.
    pub fn pieces(&self, width: usize, t: &Theme) -> Vec<Piece> {
        let right = cut(self.right.as_deref().unwrap_or_default(), width);
        let used: usize = right.iter().map(|s| cells(&s.text)).sum();
        let room = if used > 0 { width.saturating_sub(used + 1) } else { width };
        let place = |spans: Vec<Span>, mut col: usize| {
            let piece = move |Span { text, look }| {
                let at = col;
                col += cells(&text);
                Piece { col: at, text, color: look.color(t), bold: look.bold }
            };
            spans.into_iter().map(piece).collect::<Vec<_>>()
        };
        let mut pieces = place(cut(&self.left, room), 0);
        pieces.extend(place(right, width - used));
        pieces
    }
}

/// As much as there is room for.
fn cut(spans: &[Span], mut room: usize) -> Vec<Span> {
    let whole: usize = spans.iter().map(|s| cells(&s.text)).sum();
    if whole <= room {
        return spans.to_vec();
    }
    if room == 0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    for span in spans {
        let wide = cells(&span.text);
        // One cell is for the dots.
        if wide < room {
            room -= wide;
            out.push(span.clone());
            continue;
        }
        // Even if all of this fits, more would follow.
        let text = fit_grid(&format!("{}  ", span.text), room);
        out.push(Span { text, look: span.look });
        break;
    }
    out
}

/// Read what a program printed.
pub fn read(output: &str) -> Vec<Line> {
    let mut look = Look::default();
    let mut lines: Vec<Line> = output.lines().map(|line| read_line(line, &mut look)).collect();
    let last = lines.iter().rposition(|l| !l.is_empty()).map_or(0, |at| at + 1);
    lines.truncate(last);
    lines.drain(..lines.iter().position(|l| !l.is_empty()).unwrap_or(0));
    if lines.len() > MOST {
        let more = format!("{} more lines", lines.len() - (MOST - 1));
        lines.truncate(MOST - 1);
        let look = Look { faint: true, ..Look::default() };
        lines.push(Line { left: vec![Span { text: more, look }], right: None });
    }
    lines
}

fn read_line(text: &str, look: &mut Look) -> Line {
    // Progress is printed over and over in the same line. Only the end counts.
    let text = text.trim_end_matches('\r').rsplit('\r').next().unwrap_or_default();
    let (mut line, mut plain) = (Line::default(), String::new());
    let mut rest = text.chars().peekable();
    while let Some(c) = rest.next() {
        match c {
            '\u{1b}' => match rest.next() {
                Some('[') => {
                    let mut codes = String::new();
                    let end = loop {
                        match rest.next() {
                            Some(c @ '@'..='~') => break Some(c),
                            Some(c) => codes.push(c),
                            None => break None,
                        }
                    };
                    if end == Some('m') {
                        line.push(&mut plain, *look);
                        look.change(&codes);
                    }
                }
                // A link or a title, up to a bell or `ESC \`.
                Some(']') => {
                    while let Some(c) = rest.next() {
                        if c == '\u{7}' || (c == '\u{1b}' && rest.next_if_eq(&'\\').is_some()) {
                            break;
                        }
                    }
                }
                _ => {}
            },
            '\t' if line.right.is_none() => {
                line.push(&mut plain, *look);
                line.right = Some(Vec::new());
            }
            '\t' => plain.push_str("  "),
            c if c.is_control() => {}
            c => plain.push(c),
        }
    }
    line.push(&mut plain, *look);
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(text: &str, width: usize) -> Vec<(usize, String)> {
        let lines = read(text);
        let pieces = lines.first().map(|l| l.pieces(width, &Theme::default()));
        pieces.unwrap_or_default().into_iter().map(|p| (p.col, p.text)).collect()
    }

    fn colors(text: &str) -> Vec<(String, Rgb, bool)> {
        let pieces = read(text)[0].pieces(34, &Theme::default());
        pieces.into_iter().map(|p| (p.text, p.color, p.bold)).collect()
    }

    #[test]
    fn a_tab_stop_leads_to_the_right_edge() {
        assert_eq!(shown("disk\t42%", 12), [(0, "disk".into()), (9, "42%".into())]);
        assert_eq!(shown("\tright", 12), [(7, "right".into())]);
        // The value matters more than its label.
        assert_eq!(shown("a long label\t42%", 12), [(0, "a long…".into()), (9, "42%".into())]);
        assert_eq!(shown("a\tb\tc", 12), [(0, "a".into()), (8, "b  c".into())]);
        assert_eq!(shown("far too long for this", 12), [(0, "far too lon…".into())]);
        assert_eq!(shown("x\tfar too long for this", 12), [(0, "far too lon…".into())]);
    }

    #[test]
    fn nothing_ever_leaves_the_box() {
        let long =
            "\u{1b}[31mone two\u{1b}[0m three \u{1b}[1mfour five\u{1b}[0m\tsix \u{1b}[32mseven";
        for width in 0..40 {
            let pieces = read(long)[0].pieces(width, &Theme::default());
            let mut end = 0;
            for piece in pieces {
                assert!(piece.col >= end, "{width}: {piece:?}");
                end = piece.col + cells(&piece.text);
            }
            assert!(end <= width, "{width}: {end}");
        }
    }

    #[test]
    fn takes_the_colours_of_a_terminal_from_the_theme() {
        let t = Theme::default();
        let plain = |s: &str, color| (s.to_owned(), color, false);
        assert_eq!(
            colors("a\u{1b}[31mb\u{1b}[0;90mc\u{1b}[md\u{1b}[96me"),
            [
                plain("a", t.text),
                plain("b", t.red),
                plain("c", t.dim),
                plain("d", t.text),
                plain("e", t.aqua)
            ]
        );
        assert_eq!(colors("\u{1b}[1mbold"), [("bold".into(), t.bright, true)]);
        assert_eq!(colors("\u{1b}[1;32mbold"), [("bold".into(), t.green, true)]);
        // Any other colour turns into the closest one, and there are no others.
        assert_eq!(colors("\u{1b}[38;2;40;90;255mx"), [plain("x", t.nearest(Rgb(40, 90, 255)))]);
        assert_eq!(colors("\u{1b}[38;5;4mx"), [plain("x", t.blue)]);
        assert_eq!(colors("\u{1b}[38;5;240mx"), [plain("x", t.dim)]);
        assert_eq!(colors("\u{1b}[48;5;31;33mx"), [plain("x", t.yellow)]);
        assert_eq!(colors("\u{1b}[48;2;31;31;31mx"), [plain("x", t.text)]);
        // It goes on in the next line.
        let next = read("\u{1b}[32ma\nb")[1].pieces(34, &t);
        assert_eq!(next[0].color, t.green);
    }

    #[test]
    fn leaves_out_what_only_a_terminal_understands() {
        assert_eq!(shown("\u{1b}[2K\u{1b}[1Gok\u{7}", 34), [(0, "ok".into())]);
        let link = "\u{1b}]8;;https://example.org\u{1b}\\here\u{1b}]8;;\u{7}!";
        assert_eq!(shown(link, 34), [(0, "here!".into())]);
        assert_eq!(shown("10%\r50%\rdone\r\n", 34), [(0, "done".into())]);
        for odd in
            ["\u{1b}", "\u{1b}[", "\u{1b}[38;5m", "\u{1b}]", "\u{1b}[38;2;1m", "\u{1b}[99999999m"]
        {
            assert_eq!(read(odd), [], "{odd:?}");
        }
    }

    #[test]
    fn a_long_list_says_how_much_is_missing() {
        assert_eq!(read("\n\na\n\nb\n\n").len(), 3);
        let many: String = (1..=30).map(|n| format!("{n}\n")).collect();
        let lines = read(&many);
        assert_eq!(lines.len(), MOST);
        assert_eq!(lines[MOST - 1].pieces(34, &Theme::default())[0].text, "19 more lines");
        assert_eq!(read(&"x\n".repeat(MOST)).len(), MOST);
    }

    #[test]
    fn finds_the_program_of_a_tab() {
        let dir = std::env::temp_dir().join(format!("isle-tabs-{}", std::process::id()));
        fs::create_dir_all(dir.join("folder")).unwrap();
        let file = |name: &str, mode| {
            fs::write(dir.join(name), "").unwrap();
            fs::set_permissions(dir.join(name), fs::Permissions::from_mode(mode)).unwrap();
        };
        for (name, mode) in [
            ("weather.rs", 0o644),
            ("weather.10m", 0o755),
            ("cpu.2s.py", 0o755),
            ("plain", 0o755),
            ("notes.sh", 0o644),
            ("old.sh~", 0o755),
        ] {
            file(name, mode);
        }
        let find = |name: &str| find(&dir, name).map(|s| (s.file(), s.every.map(|e| e.as_secs())));
        assert_eq!(find("weather"), Ok(("weather.10m".into(), Some(600))));
        assert_eq!(find("cpu"), Ok(("cpu.2s.py".into(), Some(2))));
        assert_eq!(find("plain"), Ok(("plain".into(), None)));
        assert!(find("notes").unwrap_err().why.starts_with("chmod +x "));
        for missing in ["old", "folder", "weath", "nothing"] {
            assert!(find(missing).unwrap_err().what.starts_with("there is no"), "{missing}");
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn names_are_kept_once() {
        assert_eq!(name("weather.10m.sh"), Some("weather"));
        assert!(std::ptr::eq(name("weather").unwrap(), name("weather.sh").unwrap()));
        for wrong in ["", ".hidden", "../x", "a/b", "a\nb"] {
            assert_eq!(name(wrong), None, "{wrong:?}");
        }
    }

    #[test]
    fn runs_again_once_it_is_out_of_date() {
        let script = |every| Script { path: "x".into(), every, saved: None };
        let seconds = Duration::from_secs;
        let now = SystemTime::now();
        let ran = |every, ago, worked| Run {
            script: script(every),
            done: Some(now - seconds(ago)),
            worked,
        };
        let (often, seldom) = (Some(seconds(2)), Some(seconds(600)));
        let run = |fresh| Plan::Run { fresh };
        for (last, opened, expected) in [
            // Without a time, once whenever it is opened.
            (ran(None, 5, true), true, run(false)),
            (ran(None, 500, true), true, run(true)),
            (ran(None, 500, true), false, Plan::Stay),
            // With one, as long as it is on show, and no more often than that.
            (ran(often, 1, true), false, Plan::Wait(seconds(1))),
            (ran(often, 2, true), false, run(false)),
            (ran(seldom, 100, true), true, Plan::Wait(seconds(500))),
            (ran(seldom, 700, true), true, run(true)),
            // What failed gets another chance at once, but no more than one.
            (ran(seldom, 100, false), true, run(true)),
            (ran(seldom, 100, false), false, Plan::Wait(seconds(500))),
            // The clock was set back.
            (Run { done: Some(now + seconds(50)), ..ran(seldom, 0, true) }, true, run(true)),
            // It is not done yet.
            (Run { done: None, ..ran(often, 0, true) }, true, Plan::Stay),
        ] {
            let found = plan(Some(&last), &last.script, opened, now);
            assert_eq!(found, expected, "{last:?} {opened}");
        }
        assert_eq!(plan(None, &script(None), true, now), run(true));
        // Someone is working on it.
        let saved = Script { saved: Some(now), ..script(seldom) };
        assert_eq!(plan(Some(&ran(seldom, 1, true)), &saved, true, now), run(true));
    }
}
