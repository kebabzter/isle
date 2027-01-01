use std::{
    env, fs,
    mem::MaybeUninit,
    path::{Path, PathBuf},
    process::{self, Command, Stdio},
    thread,
    time::Duration,
};

use anyhow::{Context, Result, bail};
use rustix::{
    event::{PollFd, PollFlags, poll},
    fs::inotify::{self, CreateFlags, WatchFlags},
    process::{Pid, PidfdFlags, pidfd_open},
    thread::set_name,
};

use super::{Tx, watch};
use crate::state::{Event, Timer};

const FILE: &str = "timer-state";

/// Makes isle itself run the timer, for those without a script.
pub const BUILT_IN: &str = "countdown";
/// How long a timer that is over stays around.
const OVER: Duration = Duration::from_secs(10);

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

/// The timer that is there, if any.
pub fn current() -> Option<Timer> {
    read(&dir().ok()?.join(FILE)).map(|(_, timer)| timer)
}

/// Be the timer, until it is over or someone stops it.
pub fn run(end: i64) -> Result<()> {
    // Not by the name of the island, which a restart stops.
    let _ = set_name(c"isle-timer");
    run_in(&dir()?, process::id(), end, OVER)
}

fn run_in(dir: &Path, pid: u32, end: i64, over: Duration) -> Result<()> {
    let file = dir.join(FILE);
    let write = |timer: &Timer| -> Result<()> {
        let tmp = dir.join(format!("{FILE}.{pid}"));
        fs::write(&tmp, format(pid, timer))?;
        Ok(fs::rename(tmp, &file)?)
    };
    write(&Timer::Running(end))?;
    loop {
        match read(&file) {
            Some((of, Timer::Running(end))) if of == pid => {
                if jiff::Timestamp::now().as_second() >= end {
                    break;
                }
            }
            Some((of, Timer::Paused(_))) if of == pid => {}
            // Stopped, or another one took its place.
            _ => return Ok(()),
        }
        thread::sleep(Duration::from_secs(1).min(over));
    }
    write(&Timer::Done)?;
    thread::sleep(over);
    if read(&file).is_some_and(|(of, _)| of == pid) {
        fs::remove_file(file)?;
    }
    Ok(())
}

/// Let a program run a timer that ends at this Unix time. It gets that after
/// this argument.
pub fn begin(program: &Path, argument: &str, end: i64) -> Result<()> {
    begin_in(&dir()?, program, argument, end)
}

fn begin_in(dir: &Path, program: &Path, argument: &str, end: i64) -> Result<()> {
    let pid = || read(&dir.join(FILE)).map(|(pid, _)| pid);
    // One that is over stays around for a moment.
    let before = pid();
    let status = Command::new("setsid")
        .arg("--fork")
        .arg(program)
        .args([argument, &end.to_string()])
        .env("XDG_RUNTIME_DIR", dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .context("cannot run setsid")?;
    // Only the process matters. The time may have been changed again already.
    for _ in 0..200 {
        if pid().is_some_and(|pid| Some(pid) != before) {
            return Ok(());
        }
        if !status.success() {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    bail!("{} does not start a timer", program.display());
}

/// Watch the state file of the `timer` script.
fn follow(tx: &Tx, dir: &Path) -> Result<()> {
    let watcher = inotify::init(CreateFlags::CLOEXEC)?;
    let changes = WatchFlags::MOVED_TO
        | WatchFlags::MOVED_FROM
        | WatchFlags::CLOSE_WRITE
        | WatchFlags::DELETE;
    inotify::add_watch(&watcher, dir, changes)?;
    let file = dir.join(FILE);
    let mut known = read(&file);
    tx.send(Event::Timer(known.clone().map(|(_, timer)| timer)))?;
    let mut buf = [MaybeUninit::uninit(); 4096];
    let mut events = inotify::Reader::new(&watcher, &mut buf);
    loop {
        // A script that gets killed leaves the file as it was, so wait for the
        // end of its process as well.
        let process = known.as_ref().and_then(|(pid, _)| Pid::from_raw(*pid as i32));
        let process = process.and_then(|pid| pidfd_open(pid, PidfdFlags::empty()).ok());
        let mut fds = vec![PollFd::new(&watcher, PollFlags::IN)];
        fds.extend(process.as_ref().map(|fd| PollFd::new(fd, PollFlags::IN)));
        match poll(&mut fds, None) {
            Err(rustix::io::Errno::INTR) => continue,
            result => result?,
        };
        // Reading waits for news, so only do it if there is some.
        let mut more = !fds[0].revents().is_empty();
        let ended = fds.get(1).is_some_and(|fd| !fd.revents().is_empty());
        let mut ours = false;
        while more {
            let name = events.next()?.file_name().map(|n| n.to_bytes() == FILE.as_bytes());
            ours |= name == Some(true);
            more = !events.is_buffer_empty();
        }
        if !ours && !ended {
            continue;
        }
        let gone = known.as_ref().map(|(pid, _)| *pid).filter(|_| ended);
        let new = read(&file).filter(|(pid, _)| Some(*pid) != gone);
        let timer = |known: &Option<(u32, Timer)>| known.as_ref().map(|(_, timer)| timer.clone());
        if timer(&new) != timer(&known) {
            tx.send(Event::Timer(timer(&new)))?;
        }
        known = new;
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
    fn the_built_in_one_runs_until_it_is_over_or_stopped() {
        let dir = env::temp_dir().join(format!("isle-countdown-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let (file, pid) = (dir.join(FILE), std::process::id());
        let now = jiff::Timestamp::now().as_second();
        let quick = Duration::from_millis(40);
        let state = || read(&file).map(|(_, timer)| timer);
        let run = |end| {
            let dir = dir.clone();
            thread::spawn(move || run_in(&dir, pid, end, quick).unwrap())
        };
        let until = |wanted: Option<Timer>| {
            let hit = |_: &i32| {
                thread::sleep(Duration::from_millis(5));
                state() == wanted
            };
            assert!((0..400).any(|i| hit(&i)), "{wanted:?}, not {:?}", state());
        };
        let over = run(now - 1);
        until(Some(Timer::Done));
        over.join().unwrap();
        assert_eq!(state(), None);
        let stopped = run(now + 900);
        until(Some(Timer::Running(now + 900)));
        change_in(&dir, |_| Some(Timer::Paused(5))).unwrap();
        thread::sleep(3 * quick);
        assert_eq!(state(), Some(Timer::Paused(5)));
        change_in(&dir, |_| None).unwrap();
        stopped.join().unwrap();
        assert_eq!(state(), None);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn starts_the_script_and_notices_if_it_does_nothing() {
        use std::os::unix::fs::PermissionsExt;
        let dir = env::temp_dir().join(format!("isle-begin-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let script = |name: &str, body: &str| {
            let path = dir.join(name);
            fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
            path
        };
        // Someone made it longer in the moment it started.
        let write = "echo \"$$ running $(($2 + 300))\" > \"$XDG_RUNTIME_DIR/timer-state\"";
        let good = script("good", &format!("[ \"$1\" = --background ] && {write}; sleep 1"));
        begin_in(&dir, &good, "--background", 1600).unwrap();
        assert_eq!(read(&dir.join(FILE)).unwrap().1, Timer::Running(1900));
        // The old one is still there, which does not count.
        let error = begin_in(&dir, &script("bad", "exit 1"), "--background", 1600).unwrap_err();
        assert!(error.to_string().ends_with("bad does not start a timer"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn notices_changes_and_a_killed_script() {
        let dir = env::temp_dir().join(format!("isle-follow-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let mut script = Command::new("sleep").arg("30").spawn().unwrap();
        let write = |timer: &Timer| {
            fs::write(dir.join("new"), format(script.id(), timer)).unwrap();
            fs::rename(dir.join("new"), dir.join(FILE)).unwrap();
        };
        write(&Timer::Running(1600));
        let (tx, rx) = calloop::channel::channel();
        let watched = dir.clone();
        thread::spawn(move || follow(&tx, &watched));
        let next = || {
            for _ in 0..300 {
                if let Ok(Event::Timer(timer)) = rx.try_recv() {
                    return timer;
                }
                thread::sleep(Duration::from_millis(10));
            }
            panic!("no news");
        };
        assert_eq!(next(), Some(Timer::Running(1600)));
        write(&Timer::Paused(90));
        assert_eq!(next(), Some(Timer::Paused(90)));
        script.kill().unwrap();
        assert_eq!(next(), None);
        script.wait().unwrap();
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
