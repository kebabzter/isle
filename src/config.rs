use std::{env, fs, path::PathBuf};

use anyhow::{Context, Result};
use serde::Deserialize;

use crate::render::Theme;

/// Settings from `~/.config/isle/config.toml`. Every key is optional.
#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub font: String,
    /// Font for icons. The non-Mono variant draws them at a readable size.
    pub icon_font: String,
    pub font_size: f32,
    /// Corner radius of the frame. 0 is square.
    pub radius: f32,
    /// Animate. When off, views switch instantly.
    pub motion: bool,
    /// Width in pixels of the strip at the top edge that reveals the bar.
    pub edge_width: u32,
    /// Gap in pixels between the top of the screen and the island.
    pub top: i32,
    /// Media players to show, by MPRIS name.
    pub players: Vec<String>,
    /// Program that starts the player from the panel.
    pub player_command: String,
    pub terminal: String,
    pub pdf_viewer: String,
    pub pdf_dirs: Vec<PathBuf>,
    pub colors: Theme,
    #[serde(skip)]
    pub home: PathBuf,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            font: "CaskaydiaCove Nerd Font Mono".into(),
            icon_font: "CaskaydiaCove Nerd Font".into(),
            font_size: 15.0,
            radius: 0.0,
            motion: true,
            edge_width: 480,
            top: 4,
            players: vec!["spotify".into()],
            player_command: "spotify".into(),
            terminal: "kitty".into(),
            pdf_viewer: "zathura".into(),
            pdf_dirs: vec!["~/Documents".into(), "~/books".into()],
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
        let mut config: Config = toml::from_str(text)?;
        config.radius = config.radius.clamp(0.0, 40.0);
        config.font_size = config.font_size.clamp(8.0, 40.0);
        let home = config.home.clone();
        for dir in &mut config.pdf_dirs {
            if let Ok(rest) = dir.strip_prefix("~") {
                *dir = home.join(rest);
            }
        }
        Ok(config)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::Rgb;

    #[test]
    fn missing_keys_use_defaults() {
        let c =
            Config::parse("motion = false\npdf_dirs = ['~/x', '/y']\n[colors]\nbase = '#000000'")
                .unwrap();
        assert!(!c.motion);
        assert_eq!(c.pdf_dirs, [c.home.join("x"), PathBuf::from("/y")]);
        assert_eq!(c.colors.base, Rgb(0, 0, 0));
        assert_eq!(c.colors.bright, Theme::default().bright);
        assert_eq!(c.terminal, "kitty");
    }

    #[test]
    fn typos_are_errors() {
        assert!(Config::parse("motoin = false").is_err());
        assert!(Config::parse("[colors]\nbase = 'black'").is_err());
    }
}
