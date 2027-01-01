//! The control socket behind `isle apps` and friends.

use std::{
    env, fs,
    io::{BufRead, BufReader, Read, Write},
    os::unix::net::{UnixListener, UnixStream},
    path::{Path, PathBuf},
    thread,
    time::Duration,
};

use anyhow::{Context, Result, bail};
use rustix::process::Pid;

use crate::{
    config::tabs_dir,
    launch::Mode,
    render::scene::Border,
    sources::Tx,
    state::{Command, Event, Slide, minutes},
    tabs,
};

pub fn parse(line: &str) -> Option<Command> {
    if let Some(px) = line.strip_prefix("radius ") {
        return px.trim().parse().ok().map(|px: f32| Command::Radius(px.clamp(0.0, 40.0)));
    }
    if let Some(name) = line.strip_prefix("border ") {
        return Border::parse(name.trim()).map(Command::Border);
    }
    for (name, command) in
        [("vol ", Command::Volume as fn(i32) -> Command), ("light ", Command::Light)]
    {
        if let Some(by) = line.strip_prefix(name) {
            // `+5` or `-5`.
            let by = by.trim().parse().ok().filter(|by| (-100..=100).contains(by) && *by != 0);
            return by.map(command);
        }
    }
    if let Some(length) = line.strip_prefix("timer ") {
        return minutes(length.trim()).map(Command::StartTimer);
    }
    if let Some(mode) = Mode::parse(line) {
        return Some(Command::Launch(mode));
    }
    if let Some(slide) = Slide::parse(line) {
        return Some(Command::Panel(Some(slide)));
    }
    Some(match line {
        "panel" => Command::Panel(None),
        "keys" => Command::Keys,
        "peek" => Command::Peek,
        "hold" => Command::Hold,
        "release" => Command::Release,
        "combo" => Command::Combo,
        "mute" => Command::ToggleMute,
        "mic" => Command::ToggleMic,
        "dnd" => Command::ToggleDnd,
        "open" => Command::Open,
        "dismiss" => Command::Dismiss,
        "clear" => Command::Clear,
        "welcome" => Command::Welcome,
        "quit" => Command::Quit,
        name => return own_tab(&tabs_dir(), name),
    })
}

/// A tab of the user goes by its name as well, once there is a program for it.
fn own_tab(dir: &Path, name: &str) -> Option<Command> {
    let name = tabs::name(name).filter(|known| *known == name)?;
    tabs::find(dir, name).ok()?;
    Some(Command::Panel(Some(Slide::Own(name))))
}

pub fn path() -> Result<PathBuf> {
    let dir = env::var_os("XDG_RUNTIME_DIR").context("XDG_RUNTIME_DIR is not set")?;
    // One island per compositor, so a nested session can have its own.
    let display = env::var("WAYLAND_DISPLAY").unwrap_or_else(|_| "wayland-0".into());
    let name = display.rsplit('/').next().unwrap_or_default().to_owned();
    Ok(PathBuf::from(dir).join(format!("isle-{name}.sock")))
}

/// Send a command to the running island.
pub fn send(word: &str) -> Result<()> {
    let mut stream = UnixStream::connect(path()?).context("isle is not running")?;
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    writeln!(stream, "{word}")?;
    let mut reply = String::new();
    stream.read_to_string(&mut reply).context("isle does not answer")?;
    if reply.trim() != "ok" {
        bail!("{}", reply.trim());
    }
    Ok(())
}

/// The process of the running island.
pub fn running() -> Option<Pid> {
    let stream = UnixStream::connect(path().ok()?).ok()?;
    Some(rustix::net::sockopt::socket_peercred(&stream).ok()?.pid)
}

/// Removes the socket when the island quits.
pub struct Server(PathBuf);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Where the lock screen says that it is up.
pub fn lock_path() -> Result<PathBuf> {
    Ok(path()?.with_extension("lock"))
}

pub fn listen(tx: Tx) -> Result<Server> {
    let path = path()?;
    if UnixStream::connect(&path).is_ok() {
        bail!("already running");
    }
    // Left over from an island that was killed.
    let _ = fs::remove_file(&path);
    let listener = UnixListener::bind(&path)
        .with_context(|| format!("cannot listen on {}", path.display()))?;
    thread::Builder::new().name("commands".into()).spawn(move || {
        for stream in listener.incoming().flatten() {
            if let Err(e) = answer(stream, &tx) {
                eprintln!("isle: command: {e:#}");
            }
        }
    })?;
    Ok(Server(path))
}

fn answer(mut stream: UnixStream, tx: &Tx) -> Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(1)))?;
    let mut line = String::new();
    BufReader::new((&stream).take(64)).read_line(&mut line)?;
    match parse(line.trim()) {
        Some(command) => {
            tx.send(Event::Command(command))?;
            writeln!(stream, "ok")?;
        }
        None => writeln!(stream, "unknown command {:?}", line.trim())?,
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_tabs_go_by_their_name() {
        use std::os::unix::fs::PermissionsExt;
        let dir = env::temp_dir().join(format!("isle-commands-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("weather.10m.sh"), "").unwrap();
        let open = Some(Command::Panel(Some(Slide::Own("weather"))));
        assert_eq!(own_tab(&dir, "weather"), None, "it may not run");
        let mode = fs::Permissions::from_mode(0o755);
        fs::set_permissions(dir.join("weather.10m.sh"), mode).unwrap();
        assert_eq!(own_tab(&dir, "weather"), open);
        for wrong in ["weather.10m", "crypto", "", "weather now"] {
            assert_eq!(own_tab(&dir, wrong), None, "{wrong}");
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn reads_steps() {
        assert_eq!(parse("light +5"), Some(Command::Light(5)));
        assert_eq!(parse("clipboard"), Some(Command::Launch(Mode::Clipboard)));
        for pdfs in ["pdf", "pdfs"] {
            assert_eq!(parse(pdfs), Some(Command::Launch(Mode::Pdf)));
        }
        assert_eq!(parse("vol +5"), Some(Command::Volume(5)));
        assert_eq!(parse("vol -1"), Some(Command::Volume(-1)));
        assert_eq!(parse("timer"), Some(Command::Panel(Some(Slide::Timer))));
        assert_eq!(parse("timer 1:30"), Some(Command::StartTimer(90)));
        for wrong in ["timer 0", "timer soon", "vol", "vol 0", "vol up", "vol 500", "volume +5"] {
            assert_eq!(parse(wrong), None, "{wrong}");
        }
    }
}
