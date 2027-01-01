mod agenda;
mod anim;
mod config;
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
mod scale;
mod settings;
mod setup;
mod shell;
mod sources;
mod state;
mod tabs;
mod typo;
mod views;

use std::{path::PathBuf, process::ExitCode, time::Duration};

use anyhow::{Context, Result, bail};

use config::Config;
use render::scene::Border;

const USAGE: &str = "\
usage: isle [COMMAND]

Without a command, isle runs the island. Commands talk to the running one:
  apps     open or close the launcher for apps, windows, commands and sums
  pdf      open or close the PDF launcher
  projects open or close the list of projects, which open in tmux
  clipboard
           open or close the list of what was copied lately
  panel    open or close the panel where it was last
  music, sound, time, system, load, inbox
           open the panel at this slide, or close it. So does the name of a tab
           of your own
  keys     show the keys of isle, or go back
  peek     show the bar for a moment
  hold     show the workspaces if no release follows shortly
  release  hide the workspaces again
  combo    the main key is part of a shortcut, so do not show them
  vol +N, vol -N
           change the volume by this many percent
  light +N, light -N
           make the screen brighter or darker by this many percent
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
  border frame, edge, hairline or none
           try another outline until the next start
  welcome  show the first keys to know, as after the installation
  quit     stop the island

  setup [--yes] [--undo]
           connect isle with Hyprland, and turn off other bars and notification
           daemons. It asks before each change. Undo takes it all back
  settings open the settings in your editor. They apply when you save
  config   print all settings with their defaults
  lock [--now]
           lock the screen, and return when nothing can be seen any more. With
           --now it does not move, as right before the computer sleeps
  --version
           print the version, for bug reports
  render VIEW [--out PATH] [--at MS] [--radius PX] [--scale N]
           draw a view with sample data to a PNG file, or all of them
";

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
                    ["--radius", px] => config.radius = px.parse()?,
                    ["--scale", times] => scale = times.parse::<f32>()?.clamp(0.25, 10.0),
                    ["--border", name] => {
                        config.border = Some(Border::parse(name).context("unknown border")?);
                    }
                    ["--at", ms] => at = Some(Duration::from_millis(ms.parse()?)),
                    _ => bail!("usage: isle render <view|all> [--out PATH] [--at MS] [--scale N]"),
                }
            }
            preview::run(name, &out, at, scale, &config)
        }
        [] => keeper::keep(),
        [keeper::ISLAND] => keeper::island(false),
        [keeper::ISLAND, keeper::AGAIN] => keeper::island(true),
        ["config"] => {
            print!("{}", config::EXAMPLE);
            Ok(())
        }
        ["settings"] => settings::edit(),
        ["setup", rest @ ..] if rest.iter().all(|a| ["--yes", "--undo"].contains(a)) => {
            setup::run(rest)
        }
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
        ["-V" | "--version"] => {
            println!("isle {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        ["-h" | "--help"] => {
            print!("{USAGE}");
            Ok(())
        }
        _ if ipc::parse(&args.join(" ")).is_some() => ipc::send(&args.join(" ")),
        _ => bail!("unknown arguments: {}\n\n{USAGE}", args.join(" ")),
    }
}
