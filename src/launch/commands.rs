//! Things to do that are no apps: lock, sleep, restart, another monitor mode.

use std::collections::BTreeMap;

use serde::Deserialize;

use super::{Entry, Target, run::this};

/// These take a second key press, also with a line from the settings.
const ASK: [&str; 3] = ["restart", "shut down", "log out"];

/// The built-in ones, and those from the settings, which win.
pub fn commands(own: &BTreeMap<String, String>) -> Vec<Entry> {
    let isle = format!("'{}'", this());
    // The launcher should be gone from the screen by then.
    let lock = &format!("sleep 0.15; {isle} lock");
    let sleep = &format!("{isle} lock --now && systemctl suspend");
    let shell =
        |title: &str, line: &str| Target::Command { line: line.into(), ask: ASK.contains(&title) };
    let settings = &format!("{isle} settings");
    let update = &format!("{isle} update");
    let exit = vec!["dispatch hl.dsp.exit()".into(), "dispatch exit".into()];
    let built_in = [
        ("lock", "the screen", "", shell("lock", lock)),
        ("sleep", "and lock", "suspend", shell("sleep", sleep)),
        ("restart", "the computer", "reboot", shell("restart", "systemctl reboot")),
        (
            "shut down",
            "the computer",
            "power off shutdown",
            shell("shut down", "systemctl poweroff"),
        ),
        ("settings", "of isle", "isle config preferences", shell("settings", settings)),
        ("update", "isle", "upgrade version", shell("update", update)),
        ("log out", "of Hyprland", "exit quit leave", Target::Hyprland(exit)),
    ];
    let entry = |title: &str, detail: &str, keywords: &str, target| Entry {
        key: format!("command:{title}"),
        title: title.into(),
        detail: detail.into(),
        keywords: keywords.into(),
        quiet: true,
        target,
        ..Entry::default()
    };
    let kept = built_in.into_iter().filter(|(title, ..)| !own.contains_key(*title));
    let mut all: Vec<Entry> = kept.map(|(a, b, c, d)| entry(a, b, c, d)).collect();
    // An empty line takes a built-in one away.
    let own = own.iter().filter(|(_, line)| !line.trim().is_empty());
    all.extend(own.map(|(title, line)| entry(title, "", line, shell(title, line))));
    all
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Monitor {
    name: String,
    width: i32,
    height: i32,
    refresh_rate: f64,
    x: i32,
    y: i32,
    scale: f64,
    #[serde(default)]
    transform: i32,
    #[serde(default)]
    mirror_of: String,
    #[serde(default)]
    available_modes: Vec<String>,
}

impl Monitor {
    /// Its size in the layout, with a mode of this many pixels.
    fn size(&self, width: i32, height: i32) -> (i32, i32) {
        let part = |px: i32| (px as f64 / self.scale.max(0.1)).round() as i32;
        let turned = self.transform % 2 == 1;
        if turned { (part(height), part(width)) } else { (part(width), part(height)) }
    }

    /// Where it goes in another size. It stays next to its neighbours, as the
    /// pointer cannot cross a gap.
    fn place(&self, width: i32, height: i32, all: &[Monitor]) -> (i32, i32) {
        let (old, new) = (self.size(self.width, self.height), self.size(width, height));
        let others = || all.iter().filter(|m| m.name != self.name);
        let right = others().any(|m| m.x == self.x + old.0);
        let below = others().any(|m| m.y == self.y + old.1);
        let x = if right { self.x + old.0 - new.0 } else { self.x };
        let y = if below { self.y + old.1 - new.1 } else { self.y };
        (x, y)
    }
}

/// Every mode of every monitor, from what Hyprland says about them.
pub fn modes(monitors: &str) -> Vec<Entry> {
    let all: Vec<Monitor> = serde_json::from_str(monitors).unwrap_or_default();
    let mut found: Vec<Entry> = Vec::new();
    for m in all.iter().filter(|m| matches!(m.mirror_of.as_str(), "" | "none")) {
        for mode in &m.available_modes {
            let Some((width, height, rate)) = parse(mode) else { continue };
            let name = &m.name;
            let title = format!("{name} {width}x{height} {rate:.0} Hz");
            if found.iter().any(|e| e.title == title) {
                continue;
            }
            let (x, y) = m.place(width, height, &all);
            let (scale, turn) = (m.scale, m.transform);
            found.push(Entry {
                key: format!("mode:{title}"),
                open: (width, height) == (m.width, m.height) && (rate - m.refresh_rate).abs() < 0.1,
                title,
                detail: "monitor".into(),
                quiet: true,
                target: Target::Hyprland(vec![
                    format!(
                        "eval hl.monitor({{ output = {name:?}, mode = {mode:?}, position = \
                         \"{x}x{y}\", scale = {scale}, transform = {turn} }})"
                    ),
                    format!("keyword monitor {name},{mode},{x}x{y},{scale},transform,{turn}"),
                ]),
                ..Entry::default()
            });
        }
    }
    found
}

/// `1920x1200@165.00Hz`
fn parse(mode: &str) -> Option<(i32, i32, f64)> {
    let (size, rate) = mode.split_once('@')?;
    let (width, height) = size.split_once('x')?;
    Some((width.parse().ok()?, height.parse().ok()?, rate.trim_end_matches("Hz").parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_add_change_and_remove_commands() {
        let own = [("backup", "restic backup ~"), ("lock", "swaylock"), ("log out", "")];
        let all = commands(&own.map(|(a, b)| (a.into(), b.into())).into());
        let titles: Vec<_> = all.iter().map(|e| e.title.as_str()).collect();
        assert_eq!(
            titles,
            ["sleep", "restart", "shut down", "settings", "update", "backup", "lock"]
        );
        assert_eq!(all[6].target, Target::Command { line: "swaylock".into(), ask: false });
        assert!(all.iter().all(|e| e.quiet));
        assert!(all[1].asks() && all[2].asks() && !all[0].asks() && !all[3].asks());
        // Going to sleep must not leave the screen open.
        let Target::Command { line, .. } = &all[0].target else { panic!("{:?}", all[0]) };
        assert!(line.contains(" lock --now && systemctl suspend"), "{line}");
        // Another line for it is no less final.
        let own = [("restart", "systemctl soft-reboot"), ("log out", "uwsm stop")];
        let all = commands(&own.map(|(a, b)| (a.into(), b.into())).into());
        assert_eq!(all.iter().filter(|e| e.asks()).count(), 3);
    }

    #[test]
    fn modes_keep_monitors_together() {
        let all = modes(
            r#"[{"name":"eDP-1","width":1920,"height":1200,"refreshRate":60.005,"x":0,"y":0,
                 "scale":1.0,"transform":0,"mirrorOf":"none","availableModes":
                 ["1920x1200@165.00Hz","1920x1200@60.01Hz","1920x1200@59.99Hz","odd"]},
                {"name":"HDMI-A-1","width":2560,"height":1440,"refreshRate":143.91,"x":-2560,"y":0,
                 "scale":1.0,"transform":0,"mirrorOf":"none","availableModes":
                 ["2560x1440@143.91Hz","1920x1080@119.88Hz"]},
                {"name":"DP-1","width":800,"height":600,"refreshRate":60.0,"x":0,"y":0,"scale":1.0,
                 "mirrorOf":"eDP-1","availableModes":["800x600@60.00Hz"]}]"#,
        );
        let shown: Vec<_> = all.iter().map(|e| (e.title.as_str(), e.open)).collect();
        assert_eq!(
            shown,
            [
                ("eDP-1 1920x1200 165 Hz", false),
                ("eDP-1 1920x1200 60 Hz", true),
                ("HDMI-A-1 2560x1440 144 Hz", true),
                ("HDMI-A-1 1920x1080 120 Hz", false),
            ]
        );
        let Target::Hyprland(asked) = &all[3].target else { panic!() };
        assert_eq!(
            asked[0],
            "eval hl.monitor({ output = \"HDMI-A-1\", mode = \"1920x1080@119.88Hz\", \
             position = \"-1920x0\", scale = 1, transform = 0 })"
        );
        assert_eq!(asked[1], "keyword monitor HDMI-A-1,1920x1080@119.88Hz,-1920x0,1,transform,0");
        assert!(modes("no such request").is_empty());
    }
}
