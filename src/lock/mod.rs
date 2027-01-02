//! The lock screen, `isle lock`.
//!
//! It is a program of its own, so restarting the island cannot open the screen.
//! The compositor keeps everything hidden until this program says that the
//! password or the finger was right, also if it crashes. In that case it starts
//! over.

mod auth;
mod backdrop;
mod clock;
mod finger;
mod screen;

use std::{
    cell::Cell,
    env,
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, Write},
    os::{fd::OwnedFd, unix::fs::FileExt},
    panic::{AssertUnwindSafe, catch_unwind},
    process::{self, Command, Stdio},
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use rustix::{
    fs::{FlockOperation, flock},
    process::{DumpableBehavior, Pid, Signal, kill_process, set_dumpable_behavior, setsid},
    thread::set_name,
};

pub use clock::Face;

use crate::{config::Config, ipc, keeper, sources::hyprland};

/// Name of the process, for scripts that want to know whether it runs.
const NAME: &std::ffi::CStr = c"isle-lock";
const LOCKED: &str = "locked";
/// The compositor answers questions within this time, or not at all.
const ANSWER: Duration = Duration::from_millis(500);
/// Give up after this many crashes in a row.
const ATTEMPTS: u32 = 20;

/// Lock the screen, and return once nothing can be seen any more. With `now`, it
/// does not move, as right before the computer sleeps.
pub fn lock(now: bool) -> Result<()> {
    let mut command = Command::new(env::current_exe()?);
    command.args(["lock", if now { "--stay-now" } else { "--stay" }]);
    let mut stay = command.stdin(Stdio::null()).stdout(Stdio::piped()).spawn()?;
    let mut line = String::new();
    BufReader::new(stay.stdout.take().context("no output")?).read_line(&mut line)?;
    if line.trim_end() != LOCKED {
        let _ = stay.wait();
        bail!("the screen is not locked");
    }
    Ok(())
}

/// The result of this, if it does not take too long.
fn within<T: Send + 'static>(
    patience: Duration,
    what: impl FnOnce() -> T + Send + 'static,
) -> impl FnOnce() -> Option<T> {
    let (tx, rx) = mpsc::channel();
    let until = Instant::now() + patience;
    thread::spawn(move || tx.send(what()));
    move || rx.recv_timeout(until.saturating_duration_since(Instant::now())).ok()
}

/// Whether the compositor says that nothing is locked. If it says nothing, that
/// is no reason for doubt.
fn is_open() -> bool {
    within(ANSWER, hyprland::is_locked)().flatten() == Some(false)
}

/// Says to others that the screen is locked, and by which process. The kernel
/// lets go of it if this program dies.
struct Claim(File);

impl Claim {
    /// Nothing if someone else has locked the screen.
    fn new() -> Result<Option<Claim>> {
        let path = ipc::lock_path()?;
        let file =
            OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&path);
        let file = file.with_context(|| format!("cannot open {}", path.display()))?;
        let since = Instant::now();
        while since.elapsed() < Duration::from_secs(10) {
            if flock(&file, FlockOperation::NonBlockingLockExclusive).is_ok() {
                file.set_len(0)?;
                return Ok(Some(Claim(file)));
            }
            let mut said = [0; 64];
            let length = file.read_at(&mut said, 0).unwrap_or(0);
            let said = std::str::from_utf8(&said[..length]).unwrap_or_default();
            if let Some(process) = said.strip_prefix(LOCKED) {
                if !is_open() {
                    return Ok(None);
                }
                // Another program took the lock over, and has opened the screen.
                // The one that is left behind does not know, and must not touch
                // the next lock.
                end(process.trim());
            }
            thread::sleep(Duration::from_millis(10));
        }
        bail!("another one is stuck");
    }

    fn locked(&self) {
        let _ = self.0.write_all_at(format!("{LOCKED} {}", process::id()).as_bytes(), 0);
    }

    fn open(&self) {
        let _ = self.0.set_len(0);
        let _ = flock(&self.0, FlockOperation::Unlock);
    }
}

/// Stop a lock screen that has no lock any more.
fn end(process: &str) {
    let name = fs::read_to_string(format!("/proc/{process}/comm")).unwrap_or_default();
    let number = process.parse().ok().and_then(Pid::from_raw);
    if let Some(number) = number.filter(|_| name.trim_end().as_bytes() == NAME.to_bytes()) {
        let _ = kill_process(number, Signal::KILL);
    }
}

fn say_locked() {
    let mut out = std::io::stdout();
    let _ = writeln!(out, "{LOCKED}").and_then(|()| out.flush());
}

/// Show the lock screen until the password is right.
pub fn stay(now: bool) -> Result<()> {
    // Go on without the terminal that this was started from.
    let _ = setsid();
    let _ = set_name(NAME);
    keeper::report_panics();
    let open = open_signal()?;
    let Some(claim) = Claim::new()? else {
        say_locked();
        return Ok(());
    };
    // The island tells what is wrong with the settings.
    let (config, _) = Config::load();

    let locked = Cell::new(false);
    let on_locked = || {
        // From here on there may be a password in memory.
        let _ = set_dumpable_behavior(DumpableBehavior::NotDumpable);
        if !locked.replace(true) {
            claim.locked();
            say_locked();
        }
    };
    // They still count after a crash.
    let wrong_fingers = Arc::default();
    let mut crashes = 0;
    loop {
        let since = Instant::now();
        let calm = now || locked.get();
        let hold =
            || screen::hold(&config, calm, &open, &wrong_fingers, &on_locked, &|| claim.open());
        let problem = match catch_unwind(AssertUnwindSafe(hold)) {
            Ok(Ok(())) => return Ok(()),
            Ok(Err(e)) => format!("{e:#}"),
            Err(_) => "it crashed".into(),
        };
        if !locked.get() {
            bail!(problem);
        }
        eprintln!("isle: lock: {problem}");
        crashes = if since.elapsed() > Duration::from_secs(60) { 1 } else { crashes + 1 };
        if crashes > ATTEMPTS {
            bail!("the screen is still locked, but this does not work");
        }
        thread::sleep(Duration::from_millis(250));
    }
}

/// Opens the screen without a password: `pkill -USR1 isle-lock`, from a text
/// console where one has to log in first.
fn open_signal() -> Result<OwnedFd> {
    use std::os::fd::FromRawFd;
    // SAFETY: the set is made before anyone uses it, and the new descriptor
    // belongs to nobody else. There are no other threads yet, and later ones
    // inherit the mask.
    unsafe {
        let mut set = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGUSR1);
        libc::sigprocmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
        let fd = libc::signalfd(-1, &set, libc::SFD_NONBLOCK | libc::SFD_CLOEXEC);
        if fd < 0 {
            return Err(std::io::Error::last_os_error()).context("no signals");
        }
        Ok(OwnedFd::from_raw_fd(fd))
    }
}
