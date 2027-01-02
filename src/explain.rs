//! `isle config`: what can be set, and what it is now. All of it comes from
//! `contrib/config.toml`, and so does the manual page `isle.5`.

use std::{
    fmt::Write as _,
    io::{IsTerminal, Write as _, stdout},
};

use anyhow::{Result, bail};
use rustix::termios::tcgetwinsize;
use toml::{Table, Value};

use crate::{
    config::{self, Config, EXAMPLE},
    render::{Rgb, Shade, cells, fit, wrap},
    typo,
};

/// Width of the names, and of the values next to them.
const NAME: usize = 15;
const VALUE: usize = 22;
/// What is said about a setting gets no narrower than this, and no wider.
const ABOUT: (usize, usize) = (24, 84);

/// One setting.
#[derive(Debug, PartialEq)]
struct Entry {
    name: &'static str,
    /// As it is written in the file. Nothing if there is no fixed one.
    default: Option<Value>,
    about: &'static str,
    /// The rest of what there is to say.
    more: String,
}

/// Settings that belong together.
#[derive(Debug, PartialEq)]
struct Group {
    title: &'static str,
    /// The section in the file, or empty for the settings above all of them.
    section: &'static str,
    about: String,
    entries: Vec<Entry>,
    examples: Vec<&'static str>,
}

/// The value on a line, and the comment after it.
fn split(line: &'static str) -> (&'static str, &'static str) {
    let mut quoted = false;
    for (at, c) in line.char_indices() {
        match c {
            '"' => quoted = !quoted,
            '#' if !quoted => return (line[..at].trim_end(), line[at + 1..].trim()),
            _ => {}
        }
    }
    (line, "")
}

fn groups() -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    let mut said: Vec<&str> = Vec::new();
    for line in EXAMPLE.lines() {
        if let Some(title) = line.strip_prefix("## ") {
            let (section, about) = ("", String::new());
            groups.push(Group { title, section, about, entries: vec![], examples: vec![] });
            said.clear();
            continue;
        }
        let Some(group) = groups.last_mut() else { continue };
        if let Some(section) = line.strip_prefix('[') {
            group.section = section.trim_end_matches(']');
            group.about = said.join(" ");
            said.clear();
            continue;
        }
        let Some(text) = line.strip_prefix('#') else {
            said.clear();
            continue;
        };
        let bare = text.trim_start();
        let Some(name) = config::key(bare).filter(|name| !name.contains(' ')) else {
            said.push(bare);
            continue;
        };
        if bare != text && !group.section.is_empty() {
            group.examples.push(bare);
            said.clear();
            continue;
        }
        let (line, note) = split(bare);
        let value = toml::from_str::<Table>(line).ok().and_then(|mut t| t.remove(name));
        let about = if note.is_empty() { said.first().copied().unwrap_or_default() } else { note };
        let more = said.get(1..).unwrap_or_default().join(" ");
        let default = value.filter(|_| bare == text);
        group.entries.push(Entry { name, default, about, more });
        said.clear();
    }
    groups
}

/// A value for people, without the quotes.
fn plain(value: &Value) -> String {
    match value {
        Value::String(text) if text.is_empty() => "empty".into(),
        Value::String(text) => text.clone(),
        Value::Array(all) if all.is_empty() => "empty".into(),
        Value::Array(all) => all.iter().map(plain).collect::<Vec<_>>().join(", "),
        Value::Float(number) => number.to_string(),
        other => other.to_string(),
    }
}

/// What the settings are at the moment.
struct Now {
    config: Config,
    written: Table,
}

impl Now {
    fn own(&self, section: &str, name: &str) -> Option<&Value> {
        match section {
            "" => self.written.get(name),
            _ => self.written.get(section)?.get(name),
        }
    }

    /// What a setting is, and whether someone has chosen that.
    fn value(&self, section: &str, entry: &Entry) -> (String, bool) {
        let own = self.own(section, entry.name);
        // These depend on others.
        if section == "colors"
            && let Ok(shade) = Value::from(entry.name).try_into::<Shade>()
        {
            let Rgb(r, g, b) = self.config.colors.get(shade);
            return (format!("#{r:02X}{g:02X}{b:02X}"), own.is_some());
        }
        match own.or(entry.default.as_ref()) {
            Some(value) => (plain(value), own.is_some()),
            // These go with others.
            None => match entry.name {
                "font" => (self.config.font().into(), false),
                "lock_clock" => (format!("{:?}", self.config.lock_clock()).to_lowercase(), false),
                "shine" => (format!("{:?}", self.config.shine()).to_lowercase(), false),
                _ => (format!("{:?}", self.config.border()).to_lowercase(), false),
            },
        }
    }
}

/// How it looks: how wide, and whether it may be bold.
struct Look {
    width: usize,
    styled: bool,
}

impl Look {
    fn bold(&self, text: &str) -> String {
        if self.styled { format!("\x1b[1m{text}\x1b[0m") } else { text.into() }
    }

    fn dim(&self, text: &str) -> String {
        if self.styled { format!("\x1b[2m{text}\x1b[0m") } else { text.into() }
    }

    /// Name, value, and what it is about, which may take several lines.
    fn row(&self, out: &mut String, name: &str, (value, own): (String, bool), about: &str) {
        let room = self.width.saturating_sub(2 + NAME + VALUE + 2).clamp(ABOUT.0, ABOUT.1);
        let value = fit(&value, VALUE);
        let gap = " ".repeat(VALUE + 2 - cells(&value));
        let value = if own { self.bold(&value) } else { self.dim(&value) };
        let lines = wrap(about, room, usize::MAX);
        let first = lines.first().map_or("", String::as_str);
        let _ = writeln!(out, "{}", format!("  {name:<NAME$}{value}{gap}{first}").trim_end());
        for line in lines.iter().skip(1) {
            let _ = writeln!(out, "{:1$}{line}", "", 2 + NAME + VALUE + 2);
        }
    }

    fn text(&self, out: &mut String, text: &str) {
        for line in wrap(text, self.width.saturating_sub(4).clamp(ABOUT.0, ABOUT.1), usize::MAX) {
            let _ = writeln!(out, "  {line}");
        }
    }
}

/// All settings that are not in a section, and where to find the others.
fn overview(now: &Now, look: &Look) -> String {
    let mut out = String::new();
    let groups = groups();
    for group in groups.iter().filter(|g| g.section.is_empty()) {
        let _ = writeln!(out, "{}", look.bold(group.title));
        for entry in &group.entries {
            look.row(&mut out, entry.name, now.value("", entry), entry.about);
        }
        out.push('\n');
    }
    let _ = writeln!(out, "{}", look.bold("More"));
    for group in groups.iter().filter(|g| !g.section.is_empty()) {
        let _ = writeln!(out, "  isle config {:<11}{}", group.section, group.title.to_lowercase());
    }
    let _ = writeln!(out, "  isle config {:<11}explain a setting, such as theme", "NAME");
    let _ = writeln!(out, "  isle {:<18}change them in your editor", "settings");
    let _ = writeln!(out, "  man 5 {:<17}the manual", "isle");
    if look.styled && !now.written.is_empty() {
        let _ = writeln!(out, "\n{} is what you have set yourself.", look.bold("Bold"));
    }
    out
}

/// A whole section, with what someone has added to it.
fn section(group: &Group, now: &Now, look: &Look) -> String {
    let mut out = format!("{}\n", look.bold(&format!("{}  [{}]", group.title, group.section)));
    look.text(&mut out, &group.about);
    if !group.entries.is_empty() {
        out.push('\n');
    }
    for entry in &group.entries {
        look.row(&mut out, entry.name, now.value(group.section, entry), entry.about);
    }
    let known = |name: &String| group.entries.iter().any(|e| e.name == name);
    let own = now.written.get(group.section).and_then(Value::as_table);
    for (name, value) in own.into_iter().flatten().filter(|(name, _)| !known(name)) {
        look.row(&mut out, name, (plain(value), true), "your own");
    }
    if !group.examples.is_empty() {
        let _ = writeln!(out, "\n  For example:");
        for line in &group.examples {
            let _ = writeln!(out, "    {line}");
        }
    }
    out
}

/// Everything about one setting.
fn one(group: &Group, entry: &Entry, now: &Now, look: &Look) -> String {
    let (name, place) = (entry.name, group.section);
    let title = if place.is_empty() { name.into() } else { format!("{name}  [{place}]") };
    let mut out = format!("{}\n", look.bold(&title));
    for text in [entry.about, &entry.more] {
        look.text(&mut out, text);
    }
    let (value, own) = now.value(place, entry);
    let _ = writeln!(out, "\n  now      {}", if own { look.bold(&value) } else { value });
    if let Some(default) = entry.default.as_ref().filter(|_| place != "colors") {
        let _ = writeln!(out, "  default  {}", plain(default));
    }
    let header = if place.is_empty() { String::new() } else { format!(" below [{place}]") };
    let _ = writeln!(out, "\n  To change it, run `isle settings`, and write this{header}:");
    let line = EXAMPLE.lines().map(|l| l.trim_start_matches(['#', ' ']));
    let mut line = line.filter(|l| config::key(l) == Some(name));
    // The same name may be in several sections, but always with its value.
    let line = line.find(|l| {
        let table = toml::from_str::<Table>(l).unwrap_or_default();
        entry.default.is_none() || table.get(name) == entry.default.as_ref()
    });
    let _ = writeln!(out, "    {}", split(line.unwrap_or_default()).0);
    out
}

/// What there is to say about a name, which is a setting or a section.
fn about(name: &str, now: &Now, look: &Look) -> Result<String> {
    let groups = groups();
    let wanted = name.trim_matches(['[', ']']);
    let mut parts = Vec::new();
    if let Some(group) = groups.iter().find(|g| !wanted.is_empty() && g.section == wanted) {
        return Ok(section(group, now, look));
    }
    for group in &groups {
        let entries = group.entries.iter().filter(|e| e.name == wanted);
        parts.extend(entries.map(|entry| one(group, entry, now, look)));
    }
    if parts.is_empty() {
        let names = groups.iter().flat_map(|g| {
            let entries = g.entries.iter().map(|e| e.name);
            entries.chain([g.section]).filter(|name| !name.is_empty())
        });
        match typo::near(wanted, names) {
            Some(near) => bail!("there is no setting {name}, maybe {near}?"),
            None => bail!("there is no setting {name}. `isle config` lists all"),
        }
    }
    Ok(parts.join("\n"))
}

/// Show all settings, or one. Without a terminal it is the file to start from, so
/// that it can go into one.
pub fn run(name: Option<&str>) -> Result<()> {
    let terminal = stdout().is_terminal();
    if name.is_none() && !terminal {
        let _ = stdout().write_all(EXAMPLE.as_bytes());
        return Ok(());
    }
    let (config, problems) = Config::load();
    let now = Now { config, written: config::written() };
    let size = tcgetwinsize(stdout()).map_or(80, |size| usize::from(size.ws_col));
    let width = if size == 0 { 80 } else { size };
    let look = Look { width, styled: terminal && std::env::var_os("NO_COLOR").is_none() };
    let mut text = match name {
        Some(name) => about(name, &now, &look)?,
        None => overview(&now, &look),
    };
    if name.is_none() && !problems.is_empty() {
        let _ = writeln!(text, "\n{}", look.bold("These lines do not count:"));
        for problem in &problems {
            let _ = writeln!(text, "  {problem}");
        }
    }
    // Whoever reads it may have seen enough, as `head` does.
    let _ = stdout().write_all(text.as_bytes());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now(text: &str) -> Now {
        Now { config: Config::parse(text).0, written: toml::from_str(text).unwrap() }
    }

    /// What these are without a setting depends on others.
    const FITTING: [&str; 4] = ["border", "font", "lock_clock", "shine"];

    const LOOK: Look = Look { width: 100, styled: false };

    #[test]
    fn every_setting_is_explained() {
        let groups = groups();
        let titles: Vec<&str> = groups.iter().map(|g| g.section).collect();
        assert_eq!(titles, ["", "", "", "", "", "keys", "open", "commands", "colors"]);
        for group in &groups {
            assert_eq!(group.about.is_empty(), group.section.is_empty(), "{}", group.title);
            for entry in &group.entries {
                let Entry { name, default, about, .. } = entry;
                assert!(default.is_some() || FITTING.contains(name), "{name}");
                let clear = ["open", "colors"].contains(&group.section);
                assert!(clear || !about.is_empty(), "{name} needs a comment");
                assert!(cells(about) <= ABOUT.1, "{name} says too much on its first line");
                // The first line stands for itself.
                let whole = !group.section.is_empty() || about.ends_with('.');
                assert!(whole, "the first line about {name} has no end");
            }
        }
        // No line got lost.
        let lines = EXAMPLE.lines().filter(|l| {
            let bare = l.strip_prefix('#').unwrap_or_default();
            bare.starts_with(|c: char| c.is_ascii_lowercase())
                || FITTING.iter().any(|name| l.starts_with(&format!("# {name} = ")))
        });
        assert_eq!(groups.iter().map(|g| g.entries.len()).sum::<usize>(), lines.count());
    }

    #[test]
    fn shows_what_someone_has_set() {
        let now = now("theme = 'nord'\ntabs = ['time', 'load']\n[keys]\nweather = 'F1'\n");
        let all = overview(&now, &LOOK);
        let line = |text: &str, name: &str| {
            let start = format!("  {name} ");
            text.lines().find(|l| l.starts_with(&start)).unwrap().to_owned()
        };
        assert!(line(&all, "theme").contains(" nord "));
        assert!(line(&all, "tabs").contains(" time, load "));
        assert!(line(&all, "hours").contains(" 24 "));
        assert!(line(&all, "border").contains(" none "));
        assert!(all.lines().all(|l| cells(l) <= 100), "{all}");
        let keys = about("keys", &now, &LOOK).unwrap();
        assert!(line(&keys, "weather").contains(" F1 "));
        // There is also a shortcut of this name, which is in that list.
        assert!(!keys.contains("now "), "{keys}");
        // The colours are those of the theme.
        let base = now.config.colors.base;
        let colors = about("colors", &now, &LOOK).unwrap();
        let shown = format!(" #{:02X}{:02X}{:02X} ", base.0, base.1, base.2);
        assert!(line(&colors, "base").contains(&shown), "{colors}");
    }

    #[test]
    fn explains_one_setting() {
        let now = now("hours = 12");
        let hours = about("hours", &now, &LOOK).unwrap();
        for part in ["12 or 24", "now      12", "default  24", "    hours = 24"] {
            assert!(hours.contains(part), "{part}: {hours}");
        }
        // This one is a tab to open, and a shortcut.
        let sound = about("sound", &now, &LOOK).unwrap();
        for part in ["[keys]", "    sound = \"SUPER + A\"\n", "[open]", "\"pavucontrol\"\n"] {
            assert!(sound.contains(part), "{part}: {sound}");
        }
        let wrong = |name| about(name, &now, &LOOK).unwrap_err().to_string();
        assert_eq!(wrong("lock_clok"), "there is no setting lock_clok, maybe lock_clock?");
        assert_eq!(wrong("banana"), "there is no setting banana. `isle config` lists all");
    }

    #[test]
    fn fits_narrow_and_wide_terminals() {
        let now = now("");
        for width in [1, 40, 80, 300] {
            let look = Look { width, styled: false };
            let all = overview(&now, &look);
            let widest = all.lines().map(cells).max().unwrap();
            let most = width.max(2 + NAME + VALUE + 2 + ABOUT.0);
            assert!(widest <= most, "{widest} on {width}");
        }
    }

    /// The manual page about the settings.
    fn page() -> String {
        let text = |s: &str| {
            let s = s.replace('\\', "\\e").replace('-', "\\-").replace('~', "\\(ti");
            if s.starts_with(['.', '\'']) { format!("\\&{s}") } else { s }
        };
        let mut out = String::from(
            ".\\\" Made from config.toml. To renew it: ISLE_WRITE=1 cargo test manual\n\
             .TH ISLE 5 \"\" isle \"File Formats\"\n.SH NAME\nisle \\- settings of isle\n\
             .SH SYNOPSIS\n.I \\(ti/.config/isle/config.toml\n.SH DESCRIPTION\n\
             Every setting is optional, and applies as soon as the file is saved.\n\
             .B isle settings\nopens it in your editor, and\n.B isle config\n\
             lists all settings with what they are now.\n\
             A line that makes no sense is left out, and isle says which one.\n.PP\n\
             The file is TOML: text goes in quotes, and a list in [ ].\n\
             Settings without a section go above the first one.\n\
             Below, each has its default.\n",
        );
        for group in groups() {
            let _ = writeln!(out, ".SH {}", group.title.to_uppercase());
            if !group.section.is_empty() {
                let _ = writeln!(out, "Below\n.BR [{}] .\n{}", group.section, text(&group.about));
            }
            for Entry { name, default, about, more } in &group.entries {
                let value = default.as_ref().map(|v| format!(" = {}", text(&v.to_string())));
                let _ = writeln!(out, ".TP\n\\fB{name}\\fR{}", value.unwrap_or_default());
                let lines = [*about, more.as_str()];
                lines.iter().filter(|l| !l.is_empty()).for_each(|l| {
                    let _ = writeln!(out, "{}", text(l));
                });
            }
            if !group.examples.is_empty() {
                let _ = writeln!(out, ".PP\nFor example:\n.PP\n.EX");
                for line in &group.examples {
                    let _ = writeln!(out, "{}", text(line));
                }
                let _ = writeln!(out, ".EE");
            }
        }
        out + ".SH SEE ALSO\n.BR isle (1)\n"
    }

    #[test]
    fn the_manual_has_all_settings() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/contrib/isle.5");
        if std::env::var_os("ISLE_WRITE").is_some() {
            std::fs::write(path, page()).unwrap();
        }
        let there = std::fs::read_to_string(path).unwrap_or_default();
        assert!(there == page(), "renew contrib/isle.5: ISLE_WRITE=1 cargo test manual");
    }
}
