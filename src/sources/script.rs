//! Runs the programs behind the tabs that people add.

use std::{
    io::{ErrorKind, Read},
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    fs::{OFlags, fcntl_setfl},
    process::{Pid, PidfdFlags, pidfd_open},
};

use super::Tx;
use crate::{
    state::{Event, Page},
    tabs::{self, Script, Trouble},
};

/// Seconds that a program may take.
const LIMIT: u32 = 10;
/// After this long, say that it takes a moment.
const MOMENT: Duration = Duration::from_millis(200);
/// Nobody reads more than this many bytes on a tab.
const MOST: usize = 64 * 1024;

/// Run the program of a tab once, and tell what it printed.
pub fn start(tx: Tx, name: &'static str, script: Script, home: &Path) {
    let home = home.to_owned();
    let spawned = thread::Builder::new().name("tab".into()).spawn(move || {
        let waits = || drop(tx.send(Event::Tab(name, Page::Waiting)));
        let page = match run(&script, &home, LIMIT, waits) {
            Ok(lines) => Page::Lines(lines),
            Err(trouble) => Page::Failed(trouble),
        };
        let _ = tx.send(Event::Tab(name, page));
    });
    spawned.expect("cannot start a thread");
}

fn run(
    script: &Script,
    home: &Path,
    limit: u32,
    waits: impl FnOnce(),
) -> Result<Vec<tabs::Line>, Trouble> {
    let file = script.file();
    let said = attempt(script, home, limit, waits)
        .map_err(|e| Trouble::new(format!("cannot run {file}"), format!("{e:#}")))?;
    // That is how `timeout` ends if it had to end the program.
    if matches!(said.status.code(), Some(124 | 137)) {
        return Err(Trouble::new(
            format!("{file} takes too long"),
            format!("isle waits for {limit} seconds"),
        ));
    }
    let lines = tabs::read(&String::from_utf8_lossy(&said.out));
    // Many scripts end with a test that fails, and mean nothing by it.
    if lines.is_empty() && !said.status.success() {
        let complaint = String::from_utf8_lossy(&said.err);
        let last = complaint.lines().rev().map(str::trim).find(|l| !l.is_empty());
        let code = said.status.code().unwrap_or_default();
        let why = last.map_or_else(|| format!("exit code {code}"), str::to_owned);
        return Err(Trouble::new(format!("{file} failed"), why));
    }
    Ok(lines)
}

/// What a program had to say.
struct Said {
    out: Vec<u8>,
    err: Vec<u8>,
    status: ExitStatus,
}

fn attempt(script: &Script, home: &Path, limit: u32, waits: impl FnOnce()) -> Result<Said> {
    // `timeout` ends the program with all that it started, even if isle itself
    // is gone by then.
    let mut child = Command::new("timeout")
        .args(["-k", "1", &limit.to_string()])
        .arg(&script.path)
        .env("COLUMNS", tabs::WIDTH.to_string())
        .current_dir(home)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("is coreutils installed?")?;
    listen(&mut child, waits).inspect_err(|_| {
        let _ = child.wait();
    })
}

/// Take in what it prints until it ends. What it leaves running in the
/// background may keep the pipes open, so their end says nothing.
fn listen(child: &mut Child, waits: impl FnOnce()) -> Result<Said> {
    let mut pipes = (child.stdout.take(), child.stderr.take());
    fcntl_setfl(pipes.0.as_ref().context("no output")?, OFlags::NONBLOCK)?;
    fcntl_setfl(pipes.1.as_ref().context("no output")?, OFlags::NONBLOCK)?;
    let end = pidfd_open(Pid::from_child(child), PidfdFlags::empty())?;
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let (since, mut waits) = (Instant::now(), Some(waits));
    loop {
        let mut fds = vec![PollFd::new(&end, PollFlags::IN)];
        fds.extend(pipes.0.as_ref().map(|p| PollFd::new(p, PollFlags::IN)));
        fds.extend(pipes.1.as_ref().map(|p| PollFd::new(p, PollFlags::IN)));
        let left = waits.is_some().then(|| MOMENT.saturating_sub(since.elapsed()));
        let left = left.map(Timespec::try_from).transpose()?;
        match poll(&mut fds, left.as_ref()) {
            Ok(_) | Err(rustix::io::Errno::INTR) => {}
            Err(e) => return Err(e.into()),
        }
        let ended = !fds[0].revents().is_empty();
        drop(fds);
        take(&mut pipes.0, &mut out);
        take(&mut pipes.1, &mut err);
        if ended {
            return Ok(Said { out, err, status: child.wait()? });
        }
        if since.elapsed() >= MOMENT
            && let Some(waits) = waits.take()
        {
            waits();
        }
    }
}

/// Read what is there. Without a pipe to write to, a program that says too much
/// ends.
fn take(pipe: &mut Option<impl Read>, into: &mut Vec<u8>) {
    let mut buf = [0; 4096];
    while let Some(from) = pipe {
        match from.read(&mut buf) {
            Ok(n) if n > 0 && into.len() < MOST => into.extend(&buf[..n]),
            Err(e) if e.kind() == ErrorKind::WouldBlock => return,
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            _ => *pipe = None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, fs, os::unix::fs::PermissionsExt};

    /// What a program shows, or why not, how long it took, and whether anyone
    /// was told to wait.
    fn outcome(name: &str, body: &str) -> (Result<Vec<tabs::Line>, Trouble>, Duration, bool) {
        let dir = std::env::temp_dir().join(format!("isle-{name}-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join(format!("{name}.sh"));
        fs::write(&file, body).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
        let script = tabs::find(&dir, name).unwrap();
        loop {
            let (since, waited) = (Instant::now(), Cell::new(false));
            let result = run(&script, &dir, 1, || waited.set(true));
            // Another test that starts a program right now may still have the
            // file open.
            if result.as_ref().is_err_and(|e| e.why.contains("busy")) {
                continue;
            }
            fs::remove_dir_all(dir).unwrap();
            return (result, since.elapsed(), waited.get());
        }
    }

    #[test]
    fn shows_what_it_prints() {
        let (result, ..) = outcome("quick", "#!/bin/sh\necho \"width\t$COLUMNS\"\n");
        assert_eq!(result, Ok(tabs::read("width\t34")));
        // Without the first line, it is for the shell. A test at the end that
        // fails means nothing.
        let (result, ..) = outcome("bare", "echo hi\n[ 1 = 2 ]\n");
        assert_eq!(result, Ok(tabs::read("hi")));
        assert_eq!(outcome("silent", "#!/bin/sh\n").0, Ok(vec![]));
    }

    #[test]
    fn says_why_it_failed() {
        let why = |name: &str, body: &str| {
            let trouble = outcome(name, body).0.unwrap_err();
            assert_eq!(trouble.what, format!("{name}.sh failed"));
            trouble.why
        };
        assert_eq!(why("loud", "#!/bin/sh\necho one >&2\necho two >&2\nexit 3\n"), "two");
        assert_eq!(why("quiet", "#!/bin/sh\nexit 3\n"), "exit code 3");
        // Each version of `timeout` has its own words for this.
        assert!(!why("lost", "#!/no/such/program\n").is_empty());
    }

    #[test]
    fn ends_what_takes_too_long() {
        let (result, took, waited) = outcome("slow", "#!/bin/sh\necho hi\nsleep 20\n");
        assert_eq!(result.unwrap_err().what, "slow.sh takes too long");
        assert!(waited && took < Duration::from_secs(3), "{took:?}");
        // Nobody reads all of this.
        let (result, took, _) = outcome("endless", "#!/bin/sh\nyes\n");
        assert!(result.is_ok_and(|lines| lines.len() == 12) && took < Duration::from_secs(3));
    }

    #[test]
    fn does_not_wait_for_what_goes_on_in_the_background() {
        let (result, took, _) = outcome("fork", "#!/bin/sh\nsleep 9 &\necho done\n");
        assert_eq!(result, Ok(tabs::read("done")));
        assert!(took < Duration::from_secs(5), "{took:?}");
    }
}
