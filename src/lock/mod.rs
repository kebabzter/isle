//! The lock screen, `isle lock`.
//!
//! It is a program of its own, so restarting the island cannot open the screen.
//! The compositor keeps everything hidden until this program says that the
//! password was right, also if it crashes. In that case it starts over.

mod auth;
mod backdrop;
mod dots;
mod screen;

use std::{
    cell::Cell,
    env,
    fs::{File, OpenOptions},
    io::{BufRead, BufReader, Write},
    os::{fd::OwnedFd, unix::fs::FileExt},
    panic::{AssertUnwindSafe, catch_unwind},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use rustix::{
    fs::{FlockOperation, flock},
    process::{DumpableBehavior, set_dumpable_behavior, setsid},
    thread::set_name,
};

use crate::{config::Config, ipc};

/// Name of the process, for scripts that want to know whether it runs.
const NAME: &std::ffi::CStr = c"isle-lock";
const LOCKED: &[u8] = b"locked";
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
    if line.trim_end().as_bytes() != LOCKED {
        let _ = stay.wait();
        bail!("the screen is not locked");
    }
    Ok(())
}

/// Says to others whether the screen is locked. The kernel lets go of it if this
/// program dies.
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
            let mut said = [0; LOCKED.len()];
            if file.read_exact_at(&mut said, 0).is_ok() && said == LOCKED {
                return Ok(None);
            }
            thread::sleep(Duration::from_millis(10));
        }
        bail!("another one is stuck");
    }

    fn locked(&self) {
        let _ = self.0.write_all_at(LOCKED, 0);
    }

    fn open(&self) {
        let _ = self.0.set_len(0);
        let _ = flock(&self.0, FlockOperation::Unlock);
    }
}

fn say_locked() {
    let mut out = std::io::stdout();
    let _ = out.write_all(LOCKED).and_then(|()| out.write_all(b"\n")).and_then(|()| out.flush());
}

/// Show the lock screen until the password is right.
pub fn stay(now: bool) -> Result<()> {
    // Go on without the terminal that this was started from.
    let _ = setsid();
    let _ = set_name(NAME);
    let open = open_signal()?;
    let Some(claim) = Claim::new()? else {
        say_locked();
        return Ok(());
    };
    // A broken line in the settings is no reason to leave the screen open.
    let config = Config::load().unwrap_or_else(|e| {
        eprintln!("isle: {e:#}");
        Config::default().checked()
    });

    let locked = Cell::new(false);
    let on_locked = || {
        // From here on there may be a password in memory.
        let _ = set_dumpable_behavior(DumpableBehavior::NotDumpable);
        if !locked.replace(true) {
            claim.locked();
            say_locked();
        }
    };
    let mut crashes = 0;
    loop {
        let since = Instant::now();
        let calm = now || locked.get();
        let hold = || screen::hold(&config, calm, &open, &on_locked, &|| claim.open());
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
