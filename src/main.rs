mod anim;
mod config;
mod ipc;
mod keys;
mod launch;
mod preview;
mod render;
mod shell;
mod sources;
mod state;
mod views;

use std::{path::PathBuf, process::ExitCode, time::Duration};

use anyhow::{Result, bail};

use config::Config;

const USAGE: &str = "\
usage: isle [COMMAND]

Without a command, isle runs the island. Commands talk to the running one:
  apps     open or close the app launcher
  pdf      open or close the PDF launcher
  panel    open or close the panel where it was last
  music, sound, time, system
           open the panel at this slide, or close it
  peek     show the bar for a moment
  hold     show the workspaces if no release follows shortly
  release  hide the workspaces again
  radius PX  try another corner radius, 0 is square
  quit     stop the island

  render VIEW [--out PATH] [--at MS] [--radius PX]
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
            let mut config = Config::load()?;
            for pair in rest.chunks(2) {
                match pair {
                    ["--out", path] => out = path.into(),
                    ["--radius", px] => config.radius = px.parse()?,
                    ["--at", ms] => at = Some(Duration::from_millis(ms.parse()?)),
                    _ => bail!("usage: isle render <view|all> [--out PATH] [--at MS]"),
                }
            }
            preview::run(name, &out, at, &config)
        }
        [] => shell::run(Config::load()?),
        ["-h" | "--help"] => {
            print!("{USAGE}");
            Ok(())
        }
        _ if ipc::parse(&args.join(" ")).is_some() => ipc::send(&args.join(" ")),
        _ => bail!("unknown arguments: {}\n\n{USAGE}", args.join(" ")),
    }
}
