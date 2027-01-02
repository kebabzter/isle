mod agenda;
mod anim;
mod config;
mod explain;
mod gesture;
mod habits;
mod ical;
mod ipc;
mod keeper;
mod keys;
mod launch;
mod line;
mod lock;
mod motion;
mod notes;
mod preview;
mod render;
mod repeat;
mod scale;
mod settings;
mod setup;
mod shell;
mod sources;
mod state;
mod tabs;
mod typo;
mod update;
mod views;

use std::{path::PathBuf, process::ExitCode, time::Duration};

use anyhow::{Context, Result, bail};

use config::Config;
use render::{scene::Border, theme::Vibe};

const USAGE: &str = "\
usage: isle [COMMAND]

Without a command, isle runs the island. Commands talk to the running one:
  apps     open or close the launcher for apps, windows, commands and sums
  pdfs     open or close the list of PDFs
  projects open or close the list of projects, which open in tmux
  clipboard
           open or close the list of what was copied lately
  panel    open or close the panel where it was last
  music, sound, time, system, load, inbox
           open the panel at this tab, or close it. So does the name of a tab
           of your own
  keys     show the keys of isle, or go back
  peek     show the bar for a moment
  hold     show the workspaces if no release follows shortly
  release  hide the workspaces again
  combo    the main key is part of a shortcut, so do not show them
  vol N, vol +N, vol -N
           set the volume to this many percent, or change it by as many
  light N, light +N, light -N
           the same for how bright the screen is
  mute, mic
           mute or unmute the sound or the microphone
  timer [MINUTES]
           open the timer, or start one of this many minutes, such as 25 or
           1:30
  open     open the notification on screen, or else the inbox
  dismiss  put away the notification on screen
  clear    put away all notifications
  dnd      turn Do Not Disturb on or off
  radius PX
           try another corner radius, 0 is square
  border STYLE
           try another outline until the next start: frame, edge, hairline or
           none
  look [NAME]
           switch to the other look and save that, or to the one named:
           terminal or clean
  welcome  show the first keys to know, as after the installation
  quit     stop the island
  restart  stop it and start it again

  setup [--yes] [--undo]
           connect isle with Hyprland, and turn off other bars and notification
           daemons. It shows what it will do and asks first. Undo takes it all
           back
  update   install the newest version, if there is one
  settings open the settings in your editor. They apply when you save
  config [NAME]
           list all settings with what they are now, or explain one. Into a file
           it writes all of them with their defaults
  lock [--now]
           lock the screen, and return when nothing can be seen any more. With
           --now it does not move, as right before the computer sleeps
  --version
           print the version, for bug reports
  render VIEW [--out PATH] [--at MS] [--radius PX] [--scale N]
           draw a view with sample data to a PNG file, or all of them
";

/// All commands in the help.
fn commands() -> impl Iterator<Item = &'static str> {
    let lines = USAGE.lines().filter_map(|l| l.strip_prefix("  ")).filter(|l| !l.starts_with(' '));
    lines.flat_map(|line| {
        // What a short one does is on the same line.
        let name = line.get(..9).filter(|name| name.trim_end().len() < 9 && !name.contains(", "));
        name.unwrap_or(line).split(", ").filter_map(|part| part.split(' ').next())
    })
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("isle: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[&str]) -> Result<()> {
    match args {
        ["render", name, rest @ ..] => {
            let mut out = PathBuf::from(format!("{name}.png"));
            let mut at = None;
            let mut scale = 1.0;
            let (mut config, _) = Config::load();
            for pair in rest.chunks(2) {
                match pair {
                    ["--out", path] => out = path.into(),
                    ["--radius", px] => {
                        config.radius = px.parse().context("--radius takes pixels")?;
                    }
                    ["--scale", times] => {
                        let times: f32 = times.parse().context("--scale takes a number")?;
                        scale = times.clamp(0.25, 10.0);
                    }
                    ["--border", name] => {
                        config.border = Some(Border::parse(name).context("unknown border")?);
                    }
                    ["--at", ms] => {
                        let ms = ms.parse().context("--at takes milliseconds")?;
                        at = Some(Duration::from_millis(ms));
                    }
                    _ => bail!("usage: isle render <view|all> [--out PATH] [--at MS] [--scale N]"),
                }
            }
            preview::run(name, &out, at, scale, &config)
        }
        [] => keeper::keep(),
        [keeper::ISLAND] => keeper::island(false),
        [keeper::ISLAND, keeper::AGAIN] => keeper::island(true),
        ["config"] => explain::run(None),
        ["config", name] => explain::run(Some(name)),
        ["config", ..] => bail!("config takes one setting"),
        ["look"] => settings::look(None),
        ["look", name] => {
            settings::look(Some(Vibe::parse(name).context("look takes terminal or clean")?))
        }
        ["look", ..] => bail!("look takes terminal or clean"),
        ["settings"] => settings::edit(),
        ["restart"] => setup::restart(),
        ["update"] => update::run(false),
        ["update", "--wait"] => update::run(true),
        ["update", ..] => bail!("update takes nothing else"),
        ["setup", rest @ ..] if rest.iter().all(|a| ["--yes", "--undo"].contains(a)) => {
            setup::run(rest)
        }
        ["setup", ..] => bail!("setup takes --yes or --undo"),
        ["bindings"] => {
            // For `contrib/hyprland.lua`.
            print!("{}", config::bindings(&Config::load().0.keys));
            Ok(())
        }
        [sources::timer::BUILT_IN, end] => sources::timer::run(end.parse()?),
        ["lock"] => lock::lock(false),
        ["lock", "--now"] => lock::lock(true),
        ["lock", "--stay"] => lock::stay(false),
        ["lock", "--stay-now"] => lock::stay(true),
        ["lock", ..] => bail!("lock takes --now"),
        ["render"] => bail!("render takes a view, or all"),
        ["-V" | "--version"] => {
            println!("isle {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        ["-h" | "--help"] => {
            print!("{USAGE}");
            Ok(())
        }
        _ => {
            let line = args.join(" ");
            ipc::parse(&line)?;
            ipc::send(&line)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_commands_in_the_help() {
        let all: Vec<&str> = commands().collect();
        let first = ["apps", "pdfs", "projects", "clipboard", "panel", "music", "sound"];
        assert_eq!(all[..7], first);
        for name in ["inbox", "light", "mic", "timer", "border", "setup", "lock", "--version"] {
            assert!(all.contains(&name), "{name}");
        }
        let known = |name: &&str| ipc::parse(name).is_ok();
        let values = ["vol", "light", "radius", "border"];
        let here = [
            "look",
            "restart",
            "setup",
            "update",
            "settings",
            "config",
            "lock",
            "--version",
            "render",
        ];
        for name in all.iter().filter(|name| !known(name)) {
            assert!(values.contains(name) || here.contains(name), "{name}");
        }
    }

    #[test]
    fn shells_and_the_manual_know_every_command() {
        let bash = include_str!("../contrib/completions/isle.bash");
        let bash = bash.split('"').nth(1).unwrap();
        let zsh = include_str!("../contrib/completions/_isle");
        let fish = include_str!("../contrib/completions/isle.fish").replace(" -l ", " -a --");
        let manual = include_str!("../contrib/isle.1").replace("\\-", "-").replace("\\fB", " ");
        let titles = manual.lines().filter_map(|l| l.strip_prefix(".BR "));
        let titles: Vec<&str> = titles.flat_map(|l| l.split([' ', ',', '"', '\\'])).collect();
        for name in commands().chain(["--help"]) {
            assert!(bash.split_whitespace().any(|known| known == name), "{name} in bash");
            assert!(zsh.contains(&format!("    '{name}:")), "{name} in zsh");
            assert!(fish.contains(&format!(" -a {name} -d '")), "{name} in fish");
            assert!(titles.contains(&name), "{name} in the manual");
        }
    }
}
