//! Changes to other programs' configs that can be taken back. A line that is
//! replaced stays above the new one as a comment.

use crate::config;

/// Ends the lines that are ours.
const MARK: &str = "isle setup";

/// Programs that do what isle does, and would be in its way.
const RIVALS: [&str; 13] = [
    "waybar",
    "hyprpanel",
    "ags",
    "eww",
    "ironbar",
    "ashell",
    "quickshell",
    "qs",
    "nwg-panel",
    "mako",
    "dunst",
    "swaync",
    "fnott",
];
/// Lock screens that hypridle may start.
const LOCKERS: [&str; 5] = ["hyprlock", "swaylock", "gtklock", "waylock", "swaylock-effects"];

pub fn rivals() -> [&'static str; 13] {
    RIVALS
}

/// How a file begins a comment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Comment {
    Lua,
    Hash,
}

impl Comment {
    fn start(self) -> &'static str {
        match self {
            Comment::Lua => "--",
            Comment::Hash => "#",
        }
    }

    fn was(self) -> String {
        format!("{} {MARK}, was: ", self.start())
    }

    fn mark(self) -> String {
        format!(" {} {MARK}", self.start())
    }
}

/// Something to do with a line, which is counted from 0.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    /// Put this there instead, or nothing.
    Swap(usize, Option<String>),
    /// Add this after it.
    Add(usize, String),
}

pub fn apply(text: &str, changes: &[Change], comment: Comment) -> String {
    let (was, mark) = (comment.was(), comment.mark());
    let mut new = String::new();
    for (at, line) in text.lines().enumerate() {
        let swap = changes.iter().find_map(|c| match c {
            Change::Swap(i, to) if *i == at => Some(to),
            _ => None,
        });
        match swap {
            Some(to) => {
                let rest = line.trim_start();
                let indent = &line[..line.len() - rest.len()];
                new += &format!("{indent}{was}{rest}\n");
                if let Some(to) = to {
                    new += &format!("{indent}{}{mark}\n", to.trim());
                }
            }
            None => new += &format!("{line}\n"),
        }
        for change in changes {
            if let Change::Add(i, line) = change
                && *i == at
            {
                new += &format!("{line}{mark}\n");
            }
        }
    }
    new
}

/// Add a line at the end.
pub fn append(text: &str, line: &str, comment: Comment) -> String {
    let gap = if text.is_empty() || text.ends_with('\n') { "" } else { "\n" };
    format!("{text}{gap}{line}{}\n", comment.mark())
}

/// The text as it was before, with what someone else changed since then. `None`
/// if nothing in it is ours.
pub fn restore(text: &str, comment: Comment) -> Option<String> {
    let (was, mark) = (comment.was(), comment.mark());
    let mut found = false;
    let mut old = String::new();
    for line in text.lines() {
        let rest = line.trim_start();
        let indent = &line[..line.len() - rest.len()];
        if let Some(before) = rest.strip_prefix(&was) {
            old += &format!("{indent}{before}\n");
            found = true;
        } else if line.trim_end().ends_with(&mark) || loads(line) {
            found = true;
        } else {
            old += &format!("{line}\n");
        }
    }
    found.then_some(old)
}

/// Whether this line of Lua loads what comes with isle.
pub fn loads(line: &str) -> bool {
    let line = line.trim_start();
    line.starts_with("dofile(") && line.contains("isle/hyprland.lua")
}

/// The lines of a config in Lua that start a rival, without it, and the names of
/// those. Shortcuts stay as they are.
pub fn without_rivals(text: &str) -> (Vec<Change>, Vec<&'static str>) {
    let (mut changes, mut names) = (Vec::new(), Vec::new());
    for (at, line) in text.lines().enumerate() {
        let code = line.trim();
        let starts = code.contains("exec_cmd(") && !code.contains("hl.bind(");
        if !starts || code.starts_with("--") {
            continue;
        }
        let Some((new, found)) = without(code) else { continue };
        names.extend(found);
        changes.push(Change::Swap(at, new));
    }
    names.sort_unstable();
    names.dedup();
    (changes, names)
}

/// A line of Lua without the rivals that it starts. `None` inside if nothing is
/// left to do.
fn without(line: &str) -> Option<(Option<String>, Vec<&'static str>)> {
    let (mut new, mut found) = (String::new(), Vec::new());
    let mut empty = false;
    let mut rest = line;
    while let Some(at) = rest.find(['"', '\'']) {
        let quote = rest[at..].chars().next()?;
        let inside = &rest[at + 1..];
        let end = closing(inside, quote)?;
        let (kept, names) = commands_without(&inside[..end]);
        new += &rest[..=at];
        if names.is_empty() {
            new += &inside[..end];
        } else {
            empty |= kept.trim().is_empty();
            new += if kept.trim().is_empty() { "true" } else { &kept };
        }
        found.extend(names);
        new.push(quote);
        rest = &inside[end + 1..];
    }
    new += rest;
    if found.is_empty() {
        return None;
    }
    // Only this one call, so all of the line can go.
    let bare = new.trim_end_matches([';', ',']);
    let gone = empty && ["hl.exec_cmd(\"true\")", "hl.exec_cmd('true')"].contains(&bare);
    Some(((!gone).then_some(new), found))
}

/// Where a string in Lua ends.
fn closing(text: &str, quote: char) -> Option<usize> {
    let mut escaped = false;
    text.char_indices().find_map(|(at, c)| {
        let end = c == quote && !escaped;
        escaped = c == '\\' && !escaped;
        end.then_some(at)
    })
}

/// A command line for the shell without the rivals in it.
fn commands_without(line: &str) -> (String, Vec<&'static str>) {
    // Each command, and what separates it from the next one.
    let mut parts: Vec<(&str, &str)> = Vec::new();
    let mut rest = line;
    while let Some(at) = rest.find(['&', ';']) {
        let long = if rest[at..].starts_with("&&") { 2 } else { 1 };
        parts.push((&rest[..at], &rest[at..at + long]));
        rest = &rest[at + long..];
    }
    parts.push((rest, ""));
    let mut found = Vec::new();
    let mut kept: Vec<(&str, &str)> = Vec::new();
    for (command, separator) in parts {
        match rival(command) {
            Some(name) => {
                found.push(name);
                // What came before has to end as this one did.
                if let Some(last) = kept.last_mut() {
                    last.1 = separator;
                }
            }
            None => kept.push((command, separator)),
        }
    }
    let kept: String =
        kept.iter().flat_map(|(command, separator)| [*command, *separator]).collect();
    (kept.trim_start().to_owned(), found)
}

/// The rival that a command starts, if it is one.
fn rival(command: &str) -> Option<&'static str> {
    let mut words = command.split_whitespace().skip_while(|w| {
        // What comes before the name of a program.
        w.contains('=') || ["uwsm", "uwsm-app", "app", "--", "exec", "nohup", "setsid"].contains(w)
    });
    let name = words.next()?.rsplit('/').next()?;
    RIVALS.into_iter().find(|r| *r == name)
}

/// What to change in the config of hypridle, so that it locks with isle.
pub fn hypridle(text: &str, isle: &str) -> Vec<Change> {
    let lines: Vec<&str> = text.lines().collect();
    let setting = |line: &str| {
        let (key, value) = line.split('#').next()?.split_once('=')?;
        Some((key.trim().to_owned(), value.trim().to_owned()))
    };
    let wanted = [
        ("lock_cmd", format!("{isle} lock")),
        ("before_sleep_cmd", format!("{isle} lock --now")),
        // It must not sleep before the screen is locked.
        ("inhibit_sleep", "3".to_owned()),
    ];
    let mut changes = Vec::new();
    let general = lines.iter().position(|l| {
        let l = l.trim();
        l.starts_with("general") && l.contains('{')
    });
    let end = general.map(|from| {
        let end =
            lines[from..].iter().position(|l| l.split('#').next().unwrap_or("").contains('}'));
        end.map_or(lines.len(), |n| from + n)
    });
    if let (Some(from), Some(end)) = (general, end) {
        for (key, value) in &wanted {
            let there = (from..end).find(|i| setting(lines[*i]).is_some_and(|(k, _)| k == *key));
            match there.and_then(|at| Some((at, setting(lines[at])?.1))) {
                Some((_, old)) if old == *value || old.contains("isle lock") => {}
                Some((at, _)) => changes.push(Change::Swap(at, Some(format!("{key} = {value}")))),
                None => changes.push(Change::Add(from, format!("  {key} = {value}"))),
            }
        }
    }
    for (at, line) in lines.iter().enumerate() {
        let Some((key, value)) = setting(line) else { continue };
        let locks = value.split_whitespace().any(|w| {
            let name = w.rsplit('/').next().unwrap_or(w);
            LOCKERS.contains(&name)
        });
        if key == "on-timeout" && locks {
            changes.push(Change::Swap(at, Some("on-timeout = loginctl lock-session".into())));
        }
    }
    changes
}

/// A config for hypridle, for those who have none.
pub fn new_hypridle(isle: &str) -> String {
    format!(
        "# From isle setup\n\
         general {{\n  \
           lock_cmd = {isle} lock\n  \
           before_sleep_cmd = {isle} lock --now\n  \
           inhibit_sleep = 3 # do not sleep before the screen is locked\n\
         }}\n\n\
         # Lock after five minutes.\n\
         listener {{\n  \
           timeout = 300\n  \
           on-timeout = loginctl lock-session\n\
         }}\n"
    )
}

/// The settings of isle with a shortcut changed.
pub fn with_key(text: &str, name: &str, value: &str) -> String {
    // The tab of someone may be called anything.
    let bare = name.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c));
    let line = if bare { format!("{name} = {value}") } else { format!("{name:?} = {value}") };
    let lines: Vec<&str> = text.lines().collect();
    let Some(from) = lines.iter().position(|l| l.trim() == "[keys]") else {
        return format!("{}\n\n[keys]\n{line}\n", text.trim_end());
    };
    let rest = &lines[from + 1..];
    let end = rest.iter().position(|l| l.trim_start().starts_with('['));
    let section = &rest[..end.unwrap_or(rest.len())];
    let at = section.iter().position(|l| {
        let key = config::key(l.trim_start_matches(['#', ' ']));
        key.is_some_and(|key| key.split('.').next() == Some(name))
    });
    let mut new: Vec<&str> = lines[..=from].to_vec();
    match at {
        Some(at) => {
            new.extend(&section[..at]);
            new.push(&line);
            new.extend(&rest[at + 1..]);
        }
        None => {
            new.push(&line);
            new.extend(rest);
        }
    }
    new.join("\n") + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Config, EXAMPLE, bindings};

    const LUA: &str = r#"local bar = "waybar"
hl.on("hyprland.start", function()
  hl.exec_cmd("waybar")
  hl.exec_cmd("mako & hyprpaper & /usr/bin/dunst --verbose & hypridle")
  hl.exec_cmd(isle .. " & waybar & sunsetr")
  -- hl.exec_cmd("waybar")
  hl.exec_cmd("uwsm app -- swaync; nm-applet")
  hl.exec_cmd("waybar-weather & makoctl reload")
end)
hl.on("hyprland.start", function() hl.exec_cmd('eww daemon') end)
hl.bind("SUPER + B", hl.dsp.exec_cmd("pkill waybar; waybar"))
"#;

    #[test]
    fn takes_rivals_out_and_puts_them_back() {
        let (changes, names) = without_rivals(LUA);
        assert_eq!(names, ["dunst", "eww", "mako", "swaync", "waybar"]);
        let new = apply(LUA, &changes, Comment::Lua);
        let active: Vec<&str> = new.lines().filter(|l| !l.trim().starts_with("--")).collect();
        assert_eq!(
            active,
            [
                "local bar = \"waybar\"",
                "hl.on(\"hyprland.start\", function()",
                "  hl.exec_cmd(\"hyprpaper & hypridle\") -- isle setup",
                "  hl.exec_cmd(isle .. \"& sunsetr\") -- isle setup",
                "  hl.exec_cmd(\"nm-applet\") -- isle setup",
                "  hl.exec_cmd(\"waybar-weather & makoctl reload\")",
                "end)",
                "hl.on(\"hyprland.start\", function() hl.exec_cmd('true') end) -- isle setup",
                "hl.bind(\"SUPER + B\", hl.dsp.exec_cmd(\"pkill waybar; waybar\"))",
            ]
        );
        assert!(new.contains("\n  -- isle setup, was: hl.exec_cmd(\"waybar\")\n"));
        assert_eq!(without_rivals(&new).0, [], "once is enough");
        // Something else may have changed since.
        let line = "dofile(\"/usr/share/isle/hyprland.lua\")";
        let new = append(&new, line, Comment::Lua) + "hl.config({})\n";
        assert!(new.lines().any(loads));
        assert_eq!(restore(&new, Comment::Lua).unwrap(), format!("{LUA}hl.config({{}})\n"));
        assert_eq!(restore(LUA, Comment::Lua), None);
        // Added by hand, as the instructions were before.
        assert_eq!(restore(&format!("a\n{line}\n"), Comment::Lua).unwrap(), "a\n");
        assert!(!loads(&format!("-- {line}")));
    }

    #[test]
    fn hypridle_locks_with_isle() {
        let old = "general {\n  lock_cmd = pidof hyprlock || hyprlock # once\n  \
                   after_sleep_cmd = hyprctl dispatch dpms on\n}\n\
                   listener {\n  timeout = 300\n  on-timeout = swaylock -f\n}\n\
                   listener {\n  timeout = 900\n  on-timeout = systemctl suspend\n}\n";
        let new = apply(old, &hypridle(old, "isle"), Comment::Hash);
        let active: Vec<&str> =
            new.lines().map(str::trim).filter(|l| !l.starts_with('#')).take(10).collect();
        assert_eq!(
            active,
            [
                "general {",
                "before_sleep_cmd = isle lock --now # isle setup",
                "inhibit_sleep = 3 # isle setup",
                "lock_cmd = isle lock # isle setup",
                "after_sleep_cmd = hyprctl dispatch dpms on",
                "}",
                "listener {",
                "timeout = 300",
                "on-timeout = loginctl lock-session # isle setup",
                "}",
            ]
        );
        assert_eq!(hypridle(&new, "isle"), []);
        assert_eq!(restore(&new, Comment::Hash).unwrap(), old);
        assert_eq!(hypridle(&new_hypridle("isle"), "isle"), []);
    }

    #[test]
    fn a_shortcut_goes_where_the_others_are() {
        let keys = |text: &str| {
            let (config, problems) = Config::parse(text);
            assert_eq!(problems, [], "{text}");
            bindings(&config.keys)
        };
        let new = with_key(&with_key(EXAMPLE, "load", "false"), "apps", "[\"SUPER + SPACE\"]");
        assert_eq!(keys(&new), "apps\tSUPER + SPACE\nload\n");
        assert_eq!(new.lines().count(), EXAMPLE.lines().count());
        assert_eq!(keys(&with_key("top = 1", "load", "false")), "load\n");
        let text = "[keys]\napps = \"F1\"\n[open]\nload = \"btop\"\n";
        let new = with_key(text, "load", "false");
        assert_eq!(keys(&new), "apps\tF1\nload\n");
        assert!(new.ends_with("[open]\nload = \"btop\"\n"));
        // Also for tabs of the user.
        let text = "[keys]\n\"weather.10m.sh\" = \"F1\"\n";
        assert_eq!(keys(&with_key(text, "weather", "false")), "weather\n");
        assert_eq!(keys(&with_key(text, "my \"tab\"", "\"F2\"")), "my \"tab\"\tF2\nweather\tF1\n");
    }
}
