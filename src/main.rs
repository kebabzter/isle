mod anim;
mod config;
mod launch;
mod preview;
mod render;
mod shell;
mod state;
mod views;

use std::{path::PathBuf, process::ExitCode, time::Duration};

use anyhow::{Result, bail};

use config::Config;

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
        _ => bail!("not yet"),
    }
}
