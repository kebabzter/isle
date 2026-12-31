use std::{
    env, fs,
    mem::MaybeUninit,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use rustix::fs::inotify::{self, CreateFlags, WatchFlags};

use super::{Tx, watch};
use crate::state::{Event, Timer};

const FILE: &str = "timer-state";

pub fn start(tx: Tx) {
    watch("timer", move || {
        let dir = env::var_os("XDG_RUNTIME_DIR").context("XDG_RUNTIME_DIR is not set")?;
        follow(&tx, &PathBuf::from(dir))
    });
}

/// Watch the state file of the `timer` script.
fn follow(tx: &Tx, dir: &Path) -> Result<()> {
    let watcher = inotify::init(CreateFlags::CLOEXEC)?;
    let changes = WatchFlags::MOVED_TO
        | WatchFlags::MOVED_FROM
        | WatchFlags::CLOSE_WRITE
        | WatchFlags::DELETE;
    inotify::add_watch(&watcher, dir, changes)?;
    let mut sent = read(&dir.join(FILE));
    tx.send(Event::Timer(sent.clone()))?;
    let mut buf = [MaybeUninit::uninit(); 4096];
    let mut events = inotify::Reader::new(&watcher, &mut buf);
    loop {
        let ours = events.next()?.file_name().is_some_and(|n| n.to_bytes() == FILE.as_bytes());
        if ours {
            let timer = read(&dir.join(FILE));
            if timer != sent {
                tx.send(Event::Timer(timer.clone()))?;
                sent = timer;
            }
        }
    }
}

fn read(path: &Path) -> Option<Timer> {
    let (pid, timer) = parse(&fs::read_to_string(path).ok()?)?;
    // A killed timer leaves its file behind.
    Path::new("/proc").join(pid.to_string()).exists().then_some(timer)
}

/// The format is `<pid> running <end>`, `<pid> paused <left>` or `<pid> done <at>`.
fn parse(line: &str) -> Option<(u32, Timer)> {
    let mut words = line.split_whitespace();
    let pid = words.next()?.parse().ok()?;
    let state = words.next()?;
    let value = words.next()?.parse().ok()?;
    let timer = match state {
        "running" => Timer::Running(value),
        "paused" => Timer::Paused(value),
        "done" => Timer::Done,
        _ => return None,
    };
    Some((pid, timer))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_script_format() {
        assert_eq!(parse("42 running 1700000000\n"), Some((42, Timer::Running(1700000000))));
        assert_eq!(parse("42 paused 90"), Some((42, Timer::Paused(90))));
        assert_eq!(parse("42 done 1700000000"), Some((42, Timer::Done)));
        for bad in ["", "42", "42 running", "x running 5", "42 dancing 5"] {
            assert_eq!(parse(bad), None, "{bad:?}");
        }
    }
}
