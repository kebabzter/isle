use std::{collections::BTreeMap, env, fs, path::PathBuf};

use anyhow::{Context, Result};
use serde::Deserialize;

use crate::render::{Theme, scene::Border};

/// Settings from `~/.config/isle/config.toml`. Every key is optional.
#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub font: String,
    /// Font for icons that programs put into titles. Those of isle itself are
    /// built in. The non-Mono variant draws them at a readable size.
    pub icon_font: String,
    pub font_size: f32,
    /// Corner radius of the frame. 0 is square.
    pub radius: f32,
    /// Outline of the box. By default it goes with the corners.
    pub border: Option<Border>,
    /// Animate. When off, views switch instantly.
    pub motion: bool,
    /// Width in pixels of the strip at the top edge that reveals the bar.
    pub edge_width: u32,
    /// Gap in pixels between the top of the screen and the island.
    pub top: i32,
    /// Close the island after this many seconds without a key or the pointer. 0
    /// leaves it open.
    pub idle: f32,
    /// Media players to show, by MPRIS name. The first one that plays wins.
    pub players: Vec<String>,
    /// Picture behind the lock screen, which blurs it. Empty for the wallpaper
    /// that hyprpaper shows.
    pub lock_picture: PathBuf,
    pub terminal: String,
    pub pdf_viewer: String,
    pub pdf_dirs: Vec<PathBuf>,
    /// Folders with projects, or with folders of projects.
    pub project_dirs: Vec<PathBuf>,
    /// The script that runs the timer in the background.
    pub timer: PathBuf,
    /// How long a new timer runs, unless changed on the slide.
    pub timer_minutes: u32,
    pub open: Open,
    /// Lines for the shell to have in the launcher, by name.
    pub commands: BTreeMap<String, String>,
    pub colors: Theme,
    #[serde(skip)]
    pub home: PathBuf,
}

/// Command lines of the full tools behind the slides. Empty for none.
#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Open {
    /// If it is one of the players, the one on show goes first.
    pub music: String,
    pub sound: String,
    pub time: String,
    pub system: String,
    pub load: String,
}

impl Default for Open {
    fn default() -> Self {
        Open {
            music: "spotifast".into(),
            sound: "pavucontrol".into(),
            time: "gnome-calendar".into(),
            // The class gives the window a name, so it can be found again.
            system: "kitty --class nmtui nmtui".into(),
            load: "kitty --class htop htop".into(),
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Config {
            font: "CaskaydiaCove Nerd Font Mono".into(),
            icon_font: "CaskaydiaCove Nerd Font".into(),
            font_size: 15.0,
            radius: 14.0,
            border: None,
            motion: true,
            edge_width: 480,
            top: 10,
            idle: 5.0,
            players: ["spotifast", "spotify"].map(Into::into).into(),
            lock_picture: PathBuf::new(),
            terminal: "kitty".into(),
            pdf_viewer: "zathura".into(),
            pdf_dirs: ["~/Documents", "~/books", "~/Downloads", "~/Zotero"].map(Into::into).into(),
            project_dirs: ["~/dev", "~/dev/uni/year-1", "~/dev/uni/year-2", "~/dev/work"]
                .map(Into::into)
                .into(),
            timer: "~/.local/bin/scripts/timer".into(),
            timer_minutes: 60,
            open: Open::default(),
            commands: BTreeMap::new(),
            colors: Theme::default(),
            home: env::var_os("HOME").map_or_else(|| "/".into(), PathBuf::from),
        }
    }
}

fn xdg(var: &str, fallback: &str) -> PathBuf {
    match env::var_os(var).map(PathBuf::from) {
        Some(p) if p.is_absolute() => p,
        _ => PathBuf::from(env::var_os("HOME").unwrap_or_default()).join(fallback),
    }
    .join("isle")
}

/// Do Not Disturb is on while this file is there.
pub fn dnd_path() -> PathBuf {
    xdg("XDG_STATE_HOME", ".local/state").join("dnd")
}

pub fn cache_dir() -> PathBuf {
    xdg("XDG_CACHE_HOME", ".cache")
}

pub fn history_path() -> PathBuf {
    xdg("XDG_STATE_HOME", ".local/state").join("history.json")
}

impl Config {
    pub fn load() -> Result<Config> {
        let path = xdg("XDG_CONFIG_HOME", ".config").join("config.toml");
        match fs::read_to_string(&path) {
            Ok(text) => Config::parse(&text).with_context(|| format!("in {}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Config::parse(""),
            Err(e) => Err(e).with_context(|| format!("cannot read {}", path.display())),
        }
    }

    fn parse(text: &str) -> Result<Config> {
        Ok(toml::from_str::<Config>(text)?.checked())
    }

    /// A frame suits a square box, as in a terminal. Round corners look better
    /// without a line.
    pub fn border(&self) -> Border {
        let fitting = if self.radius < 6.0 { Border::Frame } else { Border::None };
        self.border.unwrap_or(fitting)
    }

    /// With paths written out and numbers in a range that can work.
    pub fn checked(mut self) -> Config {
        self.radius = self.radius.clamp(0.0, 40.0);
        self.font_size = self.font_size.clamp(8.0, 40.0);
        self.edge_width = self.edge_width.clamp(16, 4000);
        self.top = self.top.clamp(0, 200);
        // Nobody can do anything with it in less than a second.
        self.idle = if self.idle > 0.0 { self.idle.clamp(1.0, 3600.0) } else { 0.0 };
        self.timer_minutes = self.timer_minutes.clamp(1, 24 * 60);
        let paths = self.pdf_dirs.iter_mut().chain(&mut self.project_dirs);
        for path in paths.chain([&mut self.timer, &mut self.lock_picture]) {
            if let Ok(rest) = path.strip_prefix("~") {
                *path = self.home.join(rest);
            }
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::Rgb;

    #[test]
    fn missing_keys_use_defaults() {
        let c =
            Config::parse("motion = false\npdf_dirs = ['~/x', '/y']\n[colors]\nbase = '#000000'\n[open]\nsound = 'pulsemixer'")
                .unwrap();
        assert!(!c.motion);
        assert_eq!(c.pdf_dirs, [c.home.join("x"), PathBuf::from("/y")]);
        assert_eq!(c.colors.base, Rgb(0, 0, 0));
        assert_eq!(c.colors.bright, Theme::default().bright);
        assert_eq!(c.terminal, "kitty");
        assert_eq!((c.open.sound.as_str(), c.open.music.as_str()), ("pulsemixer", "spotifast"));
        assert_eq!(c.timer, c.home.join(".local/bin/scripts/timer"));
        assert_eq!(c.border(), Border::None);
        assert_eq!(Config::parse("radius = 0").unwrap().border(), Border::Frame);
        assert_eq!(Config::parse("border = 'edge'").unwrap().border(), Border::Edge);
    }

    #[test]
    fn typos_are_errors() {
        assert!(Config::parse("motoin = false").is_err());
        assert!(Config::parse("[colors]\nbase = 'black'").is_err());
    }
}
