use std::{
    env, fs,
    mem::MaybeUninit,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::Duration,
};

use anyhow::{Context, Result, bail};
use rustix::fs::inotify::{self, CreateFlags, WatchFlags};

use super::{Tx, watch};
use crate::state::{Event, Timer};

const FILE: &str = "timer-state";

/// The timer is a script in the background. What it does is in this file, which
/// the script, its views in terminals and the island all read and write.
fn dir() -> Result<PathBuf> {
    Ok(env::var_os("XDG_RUNTIME_DIR").context("XDG_RUNTIME_DIR is not set")?.into())
}

pub fn start(tx: Tx) {
    watch("timer", move || follow(&tx, &dir()?));
}

/// Change the timer that is there, if any. `None` stops it. Returns what it is
/// now.
pub fn change(to: impl FnOnce(Timer) -> Option<Timer>) -> Result<Option<Timer>> {
    change_in(&dir()?, to)
}

fn change_in(dir: &Path, to: impl FnOnce(Timer) -> Option<Timer>) -> Result<Option<Timer>> {
    let file = dir.join(FILE);
    // Read it again: a view in a terminal may have changed it just now.
    let Some((pid, timer)) = read(&file) else { return Ok(None) };
    let new = to(timer);
    match &new {
        // The script notices this within a second, and quits.
        None => fs::remove_file(file)?,
        Some(timer) => {
            // Rename into place, so nobody ever reads half a file.
            let tmp = dir.join(format!("{FILE}.isle"));
            fs::write(&tmp, format(pid, timer))?;
            fs::rename(tmp, file)?;
        }
    }
    Ok(new)
}

/// Let the script run a timer that ends at this Unix time.
pub fn begin(script: &Path, end: i64) -> Result<()> {
    let status = Command::new("setsid")
        .arg("--fork")
        .arg(script)
        .args(["--background", &end.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .context("cannot run setsid")?;
    let file = dir()?.join(FILE);
    let runs = || matches!(read(&file), Some((_, Timer::Running(at))) if at == end);
    for _ in 0..40 {
        if runs() || !status.success() {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    if !runs() {
        bail!("{} does not start a timer", script.display());
    }
    Ok(())
}

/// Watch the state file of the `timer` script.
fn follow(tx: &Tx, dir: &Path) -> Result<()> {
    let watcher = inotify::init(CreateFlags::CLOEXEC)?;
    let changes = WatchFlags::MOVED_TO
        | WatchFlags::MOVED_FROM
        | WatchFlags::CLOSE_WRITE
        | WatchFlags::DELETE;
    inotify::add_watch(&watcher, dir, changes)?;
    let read = |path: &Path| read(path).map(|(_, timer)| timer);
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

/// The process id of the timer, and its state.
fn read(path: &Path) -> Option<(u32, Timer)> {
    let (pid, timer) = parse(&fs::read_to_string(path).ok()?)?;
    // A killed timer leaves its file behind.
    Path::new("/proc").join(pid.to_string()).exists().then_some((pid, timer))
}

fn format(pid: u32, timer: &Timer) -> String {
    match timer {
        Timer::Running(end) => format!("{pid} running {end}\n"),
        Timer::Paused(left) => format!("{pid} paused {left}\n"),
        Timer::Done => format!("{pid} done 0\n"),
    }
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
    fn changes_what_the_script_wrote() {
        let dir = env::temp_dir().join(format!("isle-timer-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join(FILE);
        let pid = std::process::id();
        fs::write(&file, format!("{pid} running 1600\n")).unwrap();
        let paused = change_in(&dir, |t| Some(t.toggled(1000))).unwrap();
        assert_eq!(paused, Some(Timer::Paused(600)));
        assert_eq!(fs::read_to_string(&file).unwrap(), format!("{pid} paused 600\n"));
        assert_eq!(change_in(&dir, |_| None).unwrap(), None);
        assert!(!file.exists());
        // Nothing to change, so nothing appears.
        assert_eq!(change_in(&dir, Some).unwrap(), None);
        // This one was killed.
        fs::write(&file, "4194999 running 1600\n").unwrap();
        assert_eq!(change_in(&dir, Some).unwrap(), None);
        fs::remove_dir_all(dir).unwrap();
    }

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
