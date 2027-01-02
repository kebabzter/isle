use super::*;
use crate::{
    render::{fit, is_free, scene::Hit},
    state::{Action, Help, Shortcut},
};

const COLS: f32 = 64.0;
/// Between a key and what it does.
const GAP: f32 = 2.0;
/// Most cells between groups, and the same where letters take up less room.
const APART: f32 = 6.0;
const FURTHER: f32 = 10.0;
/// Most keys in a group, so that it fits on any screen.
const MOST: usize = 12;
/// The longest name of a tab, as there may be little room next to the keys.
const LONGEST: usize = 12;

/// What keys lead to isle, by its commands. The keys themselves are up to the
/// settings of Hyprland.
const COMMANDS: [&[(&str, &str)]; 3] = [
    &[
        ("apps", "apps"),
        ("projects", "projects"),
        ("pdf", "pdfs"),
        ("clipboard", "clipboard"),
        ("hold", "workspaces"),
        ("peek", "bar"),
    ],
    &[
        ("panel", "panel"),
        ("music", "music"),
        ("sound", "sound"),
        ("time", "time"),
        ("system", "system"),
        ("load", "load"),
        ("inbox", "inbox"),
    ],
    &[
        ("open", "open notification"),
        ("dismiss", "dismiss it"),
        ("dnd", "do not disturb"),
        ("timer", "timer"),
        ("lock", "lock the screen"),
        ("restart", "restart isle"),
        ("keys", "this help"),
    ],
];

/// Keys in the panel and the launcher, where the shell handles them.
const PANEL: [&[(&str, &str, &str)]; 3] = [
    &[
        ("", "tab", "next tab"),
        ("", "1-7", "go to tab"),
        ("", "hjkl", "move, adjust"),
        ("", "shift", "small steps"),
        ("", "space", "switch, open"),
    ],
    &[
        ("", "- =", "volume"),
        ("", "[ ]", "brightness"),
        ("", "m", "mute"),
        ("", "i", "microphone"),
        ("", "o", "output"),
        ("", "n p", "next, back"),
    ],
    &[
        ("", "d", "do not disturb"),
        ("", "t", "timer"),
        ("", "r", "reset timer"),
        ("", "x", "dismiss"),
        ("shift", "x", "dismiss all"),
        ("", "e", "full app"),
        ("", "q", "close"),
    ],
];
const LAUNCHER: [&[(&str, &str, &str)]; 2] = [
    &[
        ("", "tab", "next list"),
        ("ctrl", "j k", "move"),
        ("ctrl", "d b", "page"),
        ("ctrl", "w", "delete word"),
        ("ctrl", "u", "clear"),
    ],
    &[
        ("", "enter", "open, copy"),
        ("shift", "enter", "new window"),
        ("ctrl", "x", "forget copy"),
        ("", "esc", "close"),
    ],
];

struct Row {
    mods: String,
    key: String,
    does: String,
}

impl Row {
    fn width(&self) -> f32 {
        let gap = if self.mods.is_empty() { 0.0 } else { wide(" ") };
        wide(&self.mods) + gap + wide_bold(&self.key)
    }
}

/// The keys of isle: those that work anywhere, in the panel, and in the
/// launcher.
pub fn scene(ui: &Ui, model: &Model, t: &Theme) -> Scene {
    let page = ui.help();
    let bare = model.shortcuts.iter().all(Shortcut::has_super);
    let name = |p: Help| match p {
        Help::Anywhere if bare => "super +",
        Help::Anywhere => "anywhere",
        Help::Panel => "panel",
        Help::Launcher => "launcher",
    };
    let mut s = Scene {
        cols: COLS,
        pad_y: 9,
        title: Help::ALL
            .map(|p| (name(p).into(), if p == page { t.bright } else { t.dim }))
            .to_vec(),
        note: ui.echo().map(|flash| flash::echo(flash, model, t)),
        ..Scene::default()
    };
    // As in the launcher, the labels in the frame are tabs.
    let (mut col, mut next) = (-1.0, -0.5);
    for page in Help::ALL {
        next += wide_bold(name(page)) + 2.0;
        let click = Some(Action::Help(page));
        s.hits.push(Hit { col, row: -1.2, cols: next - col, rows: 1.1, click, ..Hit::default() });
        col = next;
    }

    let groups: Vec<Vec<Row>> = match page {
        Help::Anywhere => {
            let mut groups = COMMANDS.map(|g| anywhere(g, &model.shortcuts, bare));
            groups[1].extend(own(&model.shortcuts, bare));
            groups[1].truncate(MOST);
            groups.into()
        }
        Help::Panel => {
            let mut groups: Vec<Vec<Row>> = PANEL.map(fixed).into();
            // One key for each tab, as far as there are any.
            let last = ui.tabs.len().min(9);
            for row in groups.iter_mut().flatten().filter(|r| r.key == "1-7") {
                row.key = if last > 1 { format!("1-{last}") } else { "1".into() };
            }
            groups
        }
        Help::Launcher => LAUNCHER.map(fixed).into(),
    };
    s.rows = columns(&mut s, groups, t);
    if s.rows == 0.0 {
        s.text(0.0, 0.0, "hyprland has no keys for isle", t.dim);
        s.rows = 1.0;
    }
    s
}

/// The first keys to know. Returns the height.
pub fn first(s: &mut Scene, model: &Model, t: &Theme) -> f32 {
    const FIRST: [(&str, &str); 3] =
        [("apps", "open an app"), ("panel", "sound, music, calendar.."), ("keys", "all the keys")];
    let rows = anywhere(&FIRST, &model.shortcuts, false);
    let (top, last) = if rows.is_empty() {
        s.text(0.0, 0.0, "hyprland has no keys for isle yet", t.text);
        (1.0, "run `isle setup` in a terminal")
    } else {
        (columns(s, vec![rows], t), "or rest the pointer up here")
    };
    s.text(0.0, top + 0.5, last, t.dim);
    s.cols = s.cols.max(wide(last)).max(if top == 1.0 {
        wide("hyprland has no keys for isle yet")
    } else {
        0.0
    });
    top + 1.5
}

fn fixed(keys: &[(&str, &str, &str)]) -> Vec<Row> {
    let row = |(mods, key, does): &(&str, &str, &str)| Row {
        mods: (*mods).into(),
        key: (*key).into(),
        does: (*does).into(),
    };
    keys.iter().map(row).collect()
}

/// The keys that Hyprland has for these commands, the first one for each.
fn anywhere(commands: &[(&str, &str)], shortcuts: &[Shortcut], bare: bool) -> Vec<Row> {
    let row = |(command, does): &(&str, &str)| {
        let found = shortcuts.iter().find(|s| s.command == *command)?;
        Some(Row { mods: found.mods(bare), key: found.key(), does: (*does).into() })
    };
    commands.iter().filter_map(row).collect()
}

/// The same for the tabs of the user.
fn own(shortcuts: &[Shortcut], bare: bool) -> Vec<Row> {
    let mut tabs: Vec<&str> = shortcuts.iter().filter_map(|s| s.tab).collect();
    tabs.sort_unstable();
    tabs.dedup();
    let mut rows = anywhere(&tabs.iter().map(|t| (*t, *t)).collect::<Vec<_>>(), shortcuts, bare);
    rows.iter_mut().for_each(|row| row.does = fit(&row.does, LONGEST));
    rows
}

/// Lay out groups of keys side by side. The keys line up on the right, next to
/// what they do. Returns the height.
fn columns(s: &mut Scene, mut groups: Vec<Vec<Row>>, t: &Theme) -> f32 {
    groups.retain(|g| !g.is_empty());
    let widest = |g: &[Row], width: fn(&Row) -> f32| g.iter().map(width).fold(0.0, f32::max);
    let widths: Vec<(f32, f32)> =
        groups.iter().map(|g| (widest(g, Row::width), widest(g, |r| wide(&r.does)))).collect();
    let used: f32 = widths.iter().map(|(keys, does)| keys + GAP + does).sum();
    let between = groups.len().saturating_sub(1) as f32;
    s.cols = s.cols.max(used + between * 2.0);
    let gap =
        ((s.cols - used) / between.max(1.0)).floor().min(if is_free() { FURTHER } else { APART });

    let mut col = 0.0;
    for (group, (keys, does)) in groups.iter().zip(widths) {
        for (i, row) in group.iter().enumerate() {
            let y = i as f32;
            let start = col + keys - row.width();
            s.text(start, y, &*row.mods, t.dim);
            s.bold(col + keys - wide_bold(&row.key), y, &*row.key, t.bright);
            s.text(col + keys + GAP, y, &*row.does, t.text);
        }
        col += keys + GAP + does + gap;
    }
    groups.iter().map(Vec::len).max().unwrap_or(0) as f32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ipc;

    #[test]
    fn lists_commands_that_exist_and_have_a_key() {
        let keys = include_str!("../../contrib/hyprland.lua");
        for (command, _) in COMMANDS.into_iter().flatten() {
            // Restarting and locking are up to another process, and the inbox
            // needs no key.
            let elsewhere = ["restart", "lock"].contains(command);
            assert!(elsewhere || ipc::parse(command).is_ok(), "{command}");
            let described = [format!("{{ \"{command}\", "), format!("\"isle {command}\"")]
                .iter()
                .any(|shown| keys.contains(shown));
            assert!(*command == "inbox" || described, "{command}");
        }
    }
}
