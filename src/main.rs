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
  panel    open or close the controls
  peek     show the bar for a moment
  quit     stop the island

  render VIEW [--out PATH] [--at MS]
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
            for pair in rest.chunks(2) {
                match pair {
                    ["--out", path] => out = path.into(),
                    ["--at", ms] => at = Some(Duration::from_millis(ms.parse()?)),
                    _ => bail!("usage: isle render <view|all> [--out PATH] [--at MS]"),
                }
            }
            preview::run(name, &out, at, &Config::load()?)
        }
        [] => shell::run(Config::load()?),
        ["-h" | "--help"] => {
            print!("{USAGE}");
            Ok(())
        }
        [word] if ipc::parse(word).is_some() => ipc::send(word),
        _ => bail!("unknown arguments: {}\n\n{USAGE}", args.join(" ")),
    }
}
