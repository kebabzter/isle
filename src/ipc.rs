//! The control socket behind `isle apps` and friends.

use std::{
    env, fs,
    io::{BufRead, BufReader, Read, Write},
    os::unix::net::{UnixListener, UnixStream},
    path::PathBuf,
    thread,
    time::Duration,
};

use anyhow::{Context, Result, bail};

use crate::{
    launch::Mode,
    sources::Tx,
    state::{Command, Event, Slide},
};

pub fn parse(line: &str) -> Option<Command> {
    if let Some(px) = line.strip_prefix("radius ") {
        return px.trim().parse().ok().map(|px: f32| Command::Radius(px.clamp(0.0, 40.0)));
    }
    if let Some(slide) = Slide::parse(line) {
        return Some(Command::Panel(Some(slide)));
    }
    Some(match line {
        "apps" => Command::Launch(Mode::Apps),
        "pdf" => Command::Launch(Mode::Pdf),
        "panel" => Command::Panel(None),
        "peek" => Command::Peek,
        "hold" => Command::Hold,
        "release" => Command::Release,
        "quit" => Command::Quit,
        _ => return None,
    })
}

fn path() -> Result<PathBuf> {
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

/// Removes the socket when the island quits.
pub struct Server(PathBuf);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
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
