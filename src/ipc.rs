//! The control socket behind `isle apps` and friends.

use std::{
    env, fs,
    io::{BufRead, BufReader, Read, Write},
    os::unix::net::{UnixListener, UnixStream},
    path::{Path, PathBuf},
    thread,
    time::Duration,
};

use anyhow::{Context, Error, Result, anyhow, bail};
use rustix::process::Pid;

use crate::{
    config::tabs_dir,
    launch::Mode,
    render::scene::Border,
    sources::Tx,
    state::{Command, Event, Slide, minutes},
    tabs, typo,
};

/// What a line asks for, or else what is wrong with it.
pub fn parse(line: &str) -> Result<Command> {
    if let Some(command) = word(line) {
        return Ok(command);
    }
    let (name, value) = line.split_once(' ').unwrap_or((line, ""));
    let value = value.trim();
    Ok(match name {
        "radius" => {
            let px = value.parse().ok().filter(|px: &f32| px.is_finite());
            Command::Radius(px.context("radius takes pixels, such as 14")?.clamp(0.0, 40.0))
        }
        "border" => {
            let border = Border::parse(value);
            Command::Border(border.context("border takes frame, edge, hairline or none")?)
        }
        "vol" => percent(name, value, Command::VolumeTo, Command::Volume)?,
        "light" => percent(name, value, Command::LightTo, Command::Light)?,
        "timer" => {
            let length = minutes(value).context("timer takes minutes, such as 25 or 1:30")?;
            Command::StartTimer(length)
        }
        _ => own_tab(&tabs_dir(), line)?,
    })
}

/// `50`, or `+5` and `-5` for a step.
fn percent(
    name: &str,
    value: &str,
    to: fn(i32) -> Command,
    by: fn(i32) -> Command,
) -> Result<Command> {
    let value = value.strip_suffix('%').unwrap_or(value).trim_end();
    let is_step = value.starts_with(['+', '-']);
    match value.parse() {
        Ok(step @ -100..=100) if is_step && step != 0 => Ok(by(step)),
        Ok(level @ 0..=100) if !is_step => Ok(to(level)),
        // Louder than that distorts, so it takes some insisting.
        Ok(_) if !is_step && name == "vol" => bail!("only steps go above 100, such as vol +5"),
        Ok(_) if !is_step => bail!("{name} ends at 100"),
        _ => bail!("{name} takes a percentage such as 50, or a step such as +5"),
    }
}

/// A command without anything after it.
fn word(line: &str) -> Option<Command> {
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
        _ => return None,
    })
}

/// A tab of the user goes by its name as well, once there is a program for it.
fn own_tab(dir: &Path, line: &str) -> Result<Command> {
    let tabs = tabs::names(dir);
    let Some(name) = tabs.iter().find(|name| **name == line) else {
        return Err(unknown(line, &tabs));
    };
    match tabs::find(dir, name) {
        Ok(_) => Ok(Command::Panel(Some(Slide::Own(name)))),
        Err(trouble) => bail!("{}. To let it:\n{}", trouble.what, trouble.why),
    }
}

fn unknown(line: &str, tabs: &[&'static str]) -> Error {
    let name = line.split(' ').next().unwrap_or_default();
    if name != line && crate::commands().any(|known| known == name) {
        return anyhow!("{name} takes nothing after it");
    }
    let near = typo::near(name, crate::commands().chain(tabs.iter().copied()));
    let near = near.map_or(String::new(), |near| format!(", maybe {near}?"));
    anyhow!("there is no {name}{near}\nisle --help lists all commands")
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
        Ok(command) => {
            tx.send(Event::Command(command))?;
            writeln!(stream, "ok")?;
        }
        Err(e) => writeln!(stream, "{e}")?,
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
        let why = own_tab(&dir, "weather").unwrap_err().to_string();
        let file = dir.join("weather.10m.sh");
        let expected =
            format!("weather.10m.sh may not run. To let it:\nchmod +x {}", file.display());
        assert_eq!(why, expected);
        let mode = fs::Permissions::from_mode(0o755);
        fs::set_permissions(file, mode).unwrap();
        let open = Command::Panel(Some(Slide::Own("weather")));
        assert_eq!(own_tab(&dir, "weather").unwrap(), open);
        for wrong in ["weather.10m", "crypto", "", "weather now"] {
            assert!(own_tab(&dir, wrong).is_err(), "{wrong}");
        }
        let why = own_tab(&dir, "waether").unwrap_err().to_string();
        assert!(why.starts_with("there is no waether, maybe weather?\n"), "{why}");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn reads_commands() {
        for (line, command) in [
            ("light +5", Command::Light(5)),
            ("clipboard", Command::Launch(Mode::Clipboard)),
            ("pdf", Command::Launch(Mode::Pdf)),
            ("pdfs", Command::Launch(Mode::Pdf)),
            ("vol +5", Command::Volume(5)),
            ("vol -1", Command::Volume(-1)),
            ("vol +5%", Command::Volume(5)),
            ("vol 50", Command::VolumeTo(50)),
            ("vol 0", Command::VolumeTo(0)),
            ("light 100%", Command::LightTo(100)),
            ("timer", Command::Panel(Some(Slide::Timer))),
            ("timer 1:30", Command::StartTimer(90)),
            ("radius 99", Command::Radius(40.0)),
        ] {
            assert_eq!(parse(line).unwrap(), command, "{line}");
        }
    }

    #[test]
    fn says_what_is_wrong() {
        let more = "\nisle --help lists all commands";
        for (line, why) in [
            ("lod", format!("there is no lod, maybe load?{more}")),
            ("vlo +5", format!("there is no vlo, maybe vol?{more}")),
            ("qwertz", format!("there is no qwertz{more}")),
            ("apps now", "apps takes nothing after it".into()),
            ("timer abc", "timer takes minutes, such as 25 or 1:30".into()),
            ("timer 0", "timer takes minutes, such as 25 or 1:30".into()),
            ("radius x", "radius takes pixels, such as 14".into()),
            ("radius", "radius takes pixels, such as 14".into()),
            ("border round", "border takes frame, edge, hairline or none".into()),
            ("vol 120", "only steps go above 100, such as vol +5".into()),
            ("light 101%", "light ends at 100".into()),
            ("vol up", "vol takes a percentage such as 50, or a step such as +5".into()),
            ("vol", "vol takes a percentage such as 50, or a step such as +5".into()),
            ("light +0", "light takes a percentage such as 50, or a step such as +5".into()),
            ("light -500", "light takes a percentage such as 50, or a step such as +5".into()),
        ] {
            assert_eq!(parse(line).unwrap_err().to_string(), why, "{line}");
        }
    }
}
