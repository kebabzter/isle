//! Keeps the island on screen. It runs in a process of its own, and gets another
//! one if that crashes.

use std::{
    env, fs,
    os::unix::process::ExitStatusExt,
    panic,
    process::{self, Command, ExitStatus},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use jiff::ZonedDateTime;
use rustix::process::{Signal, set_parent_process_death_signal};

use crate::{config, config::Config, shell, sources::hyprland};

/// The argument that makes a process the island itself.
pub const ISLAND: &str = "--island";
/// The one before it crashed.
pub const AGAIN: &str = "--again";
/// Give up after this many crashes within a minute.
const ATTEMPTS: usize = 3;
const MINUTE: Duration = Duration::from_secs(60);
/// What fails this soon would fail again, as without a compositor.
const SOON: Duration = Duration::from_secs(5);
const PAUSE: Duration = Duration::from_millis(300);
/// Lines to keep about crashes.
const LINES: usize = 20;

#[derive(Debug, PartialEq)]
enum Fate {
    /// Someone wanted it to end.
    Done,
    /// It does not work here, and has said why.
    Failed,
    Crashed,
}

fn fate(status: ExitStatus, after: Duration) -> Fate {
    let wanted = [Signal::TERM, Signal::INT, Signal::HUP].map(Signal::as_raw);
    match (status.code(), status.signal()) {
        (Some(0), _) => Fate::Done,
        (_, Some(signal)) if wanted.contains(&signal) => Fate::Done,
        // Rust ends with this after a panic.
        (Some(101), _) | (None, _) => Fate::Crashed,
        _ if after < SOON => Fate::Failed,
        _ => Fate::Crashed,
    }
}

/// Run the island until someone ends it.
pub fn keep() -> Result<()> {
    // Later there may be another file in this place, and that is fine.
    let exe = env::current_exe()?;
    let mut crashes: Vec<Instant> = Vec::new();
    loop {
        let mut island = Command::new(&exe);
        island.arg(ISLAND).args((!crashes.is_empty()).then_some(AGAIN));
        let since = Instant::now();
        let status = island.spawn().context("cannot start the island")?.wait()?;
        match fate(status, since.elapsed()) {
            Fate::Done => return Ok(()),
            Fate::Failed => process::exit(1),
            Fate::Crashed => {}
        }
        match (status.signal(), status.code()) {
            (Some(signal), _) => report(&format!("ended by signal {signal}")),
            // A panic has said so itself.
            (_, Some(101)) => {}
            _ => report("ended with an error"),
        }
        crashes.retain(|at| at.elapsed() < MINUTE);
        crashes.push(Instant::now());
        if crashes.len() > ATTEMPTS {
            let path = config::crashes_path();
            let text = format!("keeps crashing. See {}", path.display());
            let _ = hyprland::ask(&[format!("notify 3 20000 0 isle {text}")]);
            bail!("it {text}");
        }
        thread::sleep(PAUSE);
    }
}

/// Be the island.
pub fn island(again: bool) -> Result<()> {
    // Nobody else would end it.
    set_parent_process_death_signal(Some(Signal::TERM))?;
    report_panics();
    let (config, problems) = Config::load();
    shell::run(config, &problems, again)
}

/// Write down where it crashed. What a panic says may quote a notification or
/// something that was copied, so that is left out.
pub fn report_panics() {
    panic::set_hook(Box::new(|info| {
        let place = info.location().map_or("an unknown place".into(), |l| l.to_string());
        report(&format!("crashed at {place}"));
    }));
}

fn report(what: &str) {
    eprintln!("isle: {what}");
    let path = config::crashes_path();
    let now = ZonedDateTime::now().strftime("%F %T");
    let line = format!("{now} isle {} {what}", env!("CARGO_PKG_VERSION"));
    let old = fs::read_to_string(&path).unwrap_or_default();
    if let Some(dir) = path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let _ = fs::write(&path, last(&old, &line));
}

/// These lines and one more, without the oldest if there are too many.
fn last(old: &str, line: &str) -> String {
    let lines: Vec<&str> = old.lines().chain([line]).collect();
    lines[lines.len().saturating_sub(LINES)..].join("\n") + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_crashes_bring_it_back() {
        let (soon, later) = (Duration::from_secs(1), Duration::from_secs(600));
        let code = |n: i32| ExitStatus::from_raw(n << 8);
        let signal = ExitStatus::from_raw;
        assert_eq!(fate(code(0), later), Fate::Done);
        for wanted in [1, 2, 15] {
            assert_eq!(fate(signal(wanted), later), Fate::Done);
        }
        // A panic, an abort, a bad access, and running out of memory.
        assert_eq!(fate(code(101), soon), Fate::Crashed);
        for crash in [6, 11, 9] {
            assert_eq!(fate(signal(crash), soon), Fate::Crashed);
        }
        // Without a compositor, or next to another one.
        assert_eq!(fate(code(1), soon), Fate::Failed);
        assert_eq!(fate(code(1), later), Fate::Crashed);
    }

    #[test]
    fn keeps_the_last_crashes() {
        let many = (1..=40).fold(String::new(), |all, n| last(&all, &n.to_string()));
        assert_eq!(many.lines().count(), LINES);
        assert!(many.starts_with("21\n") && many.ends_with("\n40\n"));
    }
}
