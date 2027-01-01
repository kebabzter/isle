//! What apps have to say: desktop notifications, as the island keeps them.

use std::{fs, io::Write, os::unix::fs::OpenOptionsExt, path::Path, time::Duration};

use serde::{Deserialize, Serialize};

/// Older ones make room when more than this many are open.
pub const MOST: usize = 50;
/// Things an app may offer to do. More than this is no longer a choice.
pub const OFFERS: usize = 6;
/// Characters worth keeping. Nobody reads more than this in a notification.
const LONGEST: usize = 1000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Urgency {
    Low,
    #[default]
    Normal,
    Critical,
}

/// One notification.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Note {
    pub id: u32,
    /// What the app calls itself.
    pub app: String,
    /// One line.
    pub title: String,
    /// Plain text, in lines.
    pub body: String,
    pub urgency: Urgency,
    /// Key and label of what the app offers to do, apart from the default.
    pub actions: Vec<(String, String)>,
    /// Whether the app does something when the notification itself is chosen.
    pub default: bool,
    /// How long the app wants it on screen: `Some(0)` is until someone acts.
    pub asked: Option<Duration>,
    /// Not worth keeping once it was shown.
    pub transient: bool,
    /// Stays after one of its actions was chosen.
    pub resident: bool,
    /// Name of its desktop entry, often the class of its windows too.
    pub entry: String,
    /// The process that sent it, and those that started that one.
    pub pids: Vec<u32>,
    /// The tmux pane it came from.
    pub pane: Option<String>,
    /// The window it came from, if it has one.
    pub window: Option<String>,
    /// Unix time it came in.
    pub at: i64,
    /// Whether it was open to view in the inbox.
    pub seen: bool,
}

/// Until someone acts. A day is as good as forever, and safe to calculate with.
const FOREVER: Duration = Duration::from_secs(24 * 3600);

impl Note {
    /// How long it stays on screen, if nobody touches it.
    pub fn lasts(&self) -> Duration {
        match (self.asked, self.urgency) {
            (Some(Duration::ZERO), _) | (None, Urgency::Critical) => FOREVER,
            (Some(asked), _) => asked.clamp(Duration::from_secs(1), FOREVER),
            (None, Urgency::Low) => Duration::from_secs(4),
            (None, Urgency::Normal) => {
                // Longer texts take longer to read.
                let chars = (self.title.chars().count() + self.body.chars().count()) as u64;
                Duration::from_millis((4000 + 40 * chars).min(10_000))
            }
        }
    }

    /// Whether choosing it leads somewhere.
    pub fn opens(&self) -> bool {
        self.default || self.window.is_some()
    }

    pub fn is_critical(&self) -> bool {
        self.urgency == Urgency::Critical
    }
}

/// The notifications from before isle started again.
pub fn load(path: &Path) -> Vec<Note> {
    let Ok(data) = fs::read(path) else { return Vec::new() };
    let mut notes: Vec<Note> = serde_json::from_slice(&data).unwrap_or_default();
    notes.drain(..notes.len().saturating_sub(MOST));
    notes
}

/// Write them down for the next start. Nobody else may read them.
pub fn save(path: &Path, notes: &[Note]) -> std::io::Result<()> {
    let kept: Vec<&Note> = notes.iter().filter(|n| !n.transient).collect();
    let new = path.with_extension("new");
    let _ = fs::remove_file(&new);
    let mut file = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&new)?;
    file.write_all(&serde_json::to_vec(&kept)?)?;
    fs::rename(new, path)
}

/// A title in one line.
pub fn line(text: &str) -> String {
    clean(text).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The name of an app. Some send that of their desktop entry, where the last
/// part says the most: `org.gnome.Calendar`.
pub fn name(app: &str) -> String {
    let app = line(app);
    let parts: Vec<&str> = app.split('.').collect();
    let entry = parts.len() > 2 && !app.contains(' ') && parts.iter().all(|p| !p.is_empty());
    let digits = |p: &str| p.chars().all(|c| c.is_ascii_digit());
    match parts.last() {
        Some(last) if entry && !digits(last) => last.to_string(),
        _ => app,
    }
}

/// The plain text of a body. Blank lines and spaces at the ends are left out.
pub fn body(markup: &str) -> String {
    // Tags and entities can be longer than what they stand for.
    let end = markup.char_indices().nth(8 * LONGEST).map_or(markup.len(), |(at, _)| at);
    let text = clean(&plain(&markup[..end]));
    let lines = text.lines().map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "));
    lines.filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n")
}

/// Drop what cannot be drawn or would disturb the grid, and cut what is far too
/// long.
fn clean(text: &str) -> String {
    let wanted = |c: &char| {
        let direction = matches!(c, '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}');
        *c == '\n' || *c == '\t' || !(c.is_control() || direction || *c == '\u{FEFF}')
    };
    text.chars().filter(wanted).take(LONGEST).collect()
}

/// Take the tags out that notifications may contain, and resolve entities.
/// Anything else in angle brackets is text, as in `Vec<T>`.
fn plain(markup: &str) -> String {
    const TAGS: [&str; 12] =
        ["b", "i", "u", "a", "img", "br", "p", "span", "strong", "em", "tt", "s"];
    let mut out = String::new();
    let mut rest = markup;
    while let Some(at) = rest.find(['<', '&']) {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        if let Some((text, len)) = entity(rest) {
            out.push(text);
            rest = &rest[len..];
            continue;
        }
        // Look at the name first, as the end of the tag may be far away.
        let name = rest[1..].trim_start_matches('/').split(|c: char| !c.is_alphanumeric()).next();
        let name = name.and_then(|name| TAGS.into_iter().find(|t| t.eq_ignore_ascii_case(name)));
        let tag = name.and_then(|_| rest[1..].split_once('>'));
        match (tag, name) {
            (Some((tag, after)), Some(name)) => {
                match name {
                    "br" | "p" => out.push('\n'),
                    "img" => out.push_str(&plain(attribute(tag, "alt").unwrap_or_default())),
                    _ => {}
                }
                rest = after;
            }
            _ => {
                out.push_str(&rest[..1]);
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// The value of an attribute in quotes.
fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let after = tag.split_once(&format!("{name}="))?.1;
    let quote = after.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    after[1..].split(quote).next()
}

/// The character for an entity at the start of a text, and its length there.
fn entity(text: &str) -> Option<(char, usize)> {
    let rest = text.strip_prefix('&')?;
    let name = &rest[..rest.bytes().take(10).position(|b| b == b';')?];
    let c = match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        _ => {
            let number = name.strip_prefix('#')?;
            let code = match number.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16),
                None => number.parse(),
            };
            char::from_u32(code.ok()?)?
        }
    };
    Some((c, name.len() + 2))
}

/// How long ago something was, in a few characters.
pub fn age(at: i64, now: i64) -> String {
    match (now - at).max(0) / 60 {
        0 => "now".into(),
        m @ 1..60 => format!("{m}m"),
        m @ 60..1440 => format!("{}h", m / 60),
        m => format!("{}d", m / 1440),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bodies_become_plain_text() {
        for (markup, text) in [
            ("a <b>bold</b> &amp; <i>quiet</i> word", "a bold & quiet word"),
            ("<a href=\"https://x.org/?a=1&amp;b\">x.org</a>\n\nNew  mail\n", "x.org\nNew mail"),
            ("fn f(v: Vec<T>) -> a < b && c", "fn f(v: Vec<T>) -> a < b && c"),
            ("&lt;b&gt; &#39;q&#x27; &unknown; &", "<b> 'q' &unknown; &"),
            ("one<br/>two<img src='x.png' alt='a &lt; b'/>", "one\ntwoa < b"),
            ("tab\tbell\u{7} \u{202E}right\u{202C}", "tab bell right"),
            ("", ""),
            (
                "a <B>b</B ><br><span foreground='red'>c</span> <bad> <é> &é; &",
                "a b\nc <bad> <é> &é; &",
            ),
            ("Привет <b>мир", "Привет мир"),
        ] {
            assert_eq!(body(markup), text, "{markup:?}");
        }
        assert_eq!(line(" two\nlines \n"), "two lines");
        assert_eq!(line("<b>"), "<b>", "titles have no markup");
        let names = ["org.gnome.Calendar", "notify-send", "App 1.2.3", "v1.2.3", "a..b", ""];
        let short = ["Calendar", "notify-send", "App 1.2.3", "v1.2.3", "a..b", ""];
        assert_eq!(names.map(name), short);
        assert_eq!(body(&"x".repeat(1_000_000)).len(), LONGEST);
        // None of these may take long.
        for hostile in ["<", "&", "<b", "<a href='", "<é", "&#"] {
            assert!(body(&(hostile.repeat(300_000) + ">")).chars().count() <= LONGEST);
        }
    }

    #[test]
    fn time_on_screen_depends_on_the_text_and_the_app() {
        let note = |asked, urgency, body: &str| {
            Note { asked, urgency, body: body.into(), ..Note::default() }.lasts().as_millis()
        };
        let ms = |ms| Some(Duration::from_millis(ms));
        assert_eq!(note(None, Urgency::Normal, "ten chars."), 4400);
        assert_eq!(note(None, Urgency::Normal, &"x".repeat(900)), 10_000);
        assert_eq!(note(None, Urgency::Low, ""), 4000);
        assert_eq!(note(ms(20_000), Urgency::Normal, ""), 20_000);
        assert_eq!(note(ms(5), Urgency::Critical, ""), 1000);
        assert_eq!(note(ms(0), Urgency::Low, ""), FOREVER.as_millis());
        assert_eq!(note(None, Urgency::Critical, ""), FOREVER.as_millis());
    }

    #[test]
    fn a_restart_keeps_them() {
        let path = std::env::temp_dir().join(format!("isle-notes-{}", std::process::id()));
        assert_eq!(load(&path), []);
        let note = |id| Note {
            id,
            title: "Lunch?".into(),
            body: "at \"noon\"\nor later".into(),
            urgency: Urgency::Critical,
            actions: vec![("yes".into(), "Yes".into())],
            asked: Some(Duration::from_millis(1500)),
            pids: vec![7, 1],
            window: Some("0xabc".into()),
            at: 1_798_752_125,
            seen: id == 1,
            ..Note::default()
        };
        let all = [note(1), Note { transient: true, ..note(2) }, note(3)];
        save(&path, &all).unwrap();
        assert_eq!(load(&path), [note(1), note(3)], "a fleeting one is not worth it");
        let mode = std::os::unix::fs::MetadataExt::mode(&fs::metadata(&path).unwrap());
        assert_eq!(mode & 0o777, 0o600);
        fs::write(&path, r#"[{"id":5,"title":"from a later version","new":1}]"#).unwrap();
        assert_eq!(load(&path)[0].id, 5);
        fs::write(&path, "[{").unwrap();
        assert_eq!(load(&path), []);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn ages_are_short() {
        let ago = |s: i64| age(1000, 1000 + s);
        assert_eq!([ago(-5), ago(59), ago(60)], ["now", "now", "1m"]);
        assert_eq!([ago(3599), ago(3600), ago(86400 * 3)], ["59m", "1h", "3d"]);
    }
}
