//! Threads that watch the system and report to the main loop.

mod audio;
mod bluetooth;
pub mod bus;
mod calendar;
mod clipboard;
pub mod clock;
mod dnd;
pub mod hyprland;
mod load;
mod mpris;
mod network;
mod notify;
mod power;
mod script;
mod settings;
pub mod timer;

use std::{
    os::fd::OwnedFd,
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Result, bail};
use calloop::channel::Sender;
use rustix::net::{
    AddressFamily, Protocol, SocketFlags, SocketType, bind, netlink::SocketAddrNetlink, socket_with,
};

use crate::{
    config::{Config, dnd_path, update_path},
    launch::{self, Entry, Mode, Target},
    notes::Note,
    state::{Action, Device, Event, Timer},
    tabs::Script,
    update,
};
pub use load::{Meter, chips};
pub use notify::Reason;

pub type Tx = Sender<Event>;

/// Run a source on its own thread and restart it when it fails, waiting
/// longer after each quick failure.
fn watch(name: &'static str, mut run: impl FnMut() -> Result<()> + Send + 'static) {
    let body = move || {
        let mut wait = Duration::from_secs(1);
        let mut last = String::new();
        loop {
            let start = Instant::now();
            // Without this, a crash would end the thread, and nothing would say
            // that the news stopped.
            let result = catch_unwind(AssertUnwindSafe(&mut run));
            if let Err(e) = result.unwrap_or_else(|_| bail!("it crashed")) {
                let text = format!("{e:#}");
                // Say it once, not on every retry.
                if text != last {
                    eprintln!("isle: {name}: {text}");
                    last = text;
                }
            }
            if start.elapsed() > Duration::from_secs(60) {
                wait = Duration::from_secs(1);
            }
            thread::sleep(wait);
            wait = (wait * 2).min(Duration::from_secs(15));
        }
    };
    thread::Builder::new().name(name.into()).spawn(body).expect("cannot start a thread");
}

/// A socket on which the kernel tells news, as far as these groups have any.
fn kernel_news(about: Option<Protocol>, groups: u32) -> Result<OwnedFd> {
    let flags = SocketFlags::CLOEXEC | SocketFlags::NONBLOCK;
    let socket = socket_with(AddressFamily::NETLINK, SocketType::DGRAM, flags, about)?;
    bind(&socket, &SocketAddrNetlink::new(0, groups))?;
    Ok(socket)
}

/// Handles for acting on the system. Nothing here blocks the main loop.
pub struct Controls {
    audio: audio::Handle,
    notes: notify::Handle,
    clipboard: clipboard::Handle,
    bus: mpsc::Sender<BusCall>,
    tx: Tx,
    config: Config,
    players: Players,
}

/// The players from the settings, which may change.
type Players = Arc<Mutex<Vec<String>>>;

fn names(players: &Players) -> Vec<String> {
    players.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

enum BusCall {
    Player(&'static str),
    /// Track id and position.
    Seek(String, Duration),
    SetDnd(bool),
    ReadNetwork,
    ReadPlayer,
    /// To this level.
    Light(u32),
}

/// The calls as they come. Levels of light replace each other, so of several in
/// a row only the last counts.
fn newest(calls: mpsc::Receiver<BusCall>) -> impl Iterator<Item = BusCall> {
    let mut next = None;
    std::iter::from_fn(move || {
        let mut call = next.take().or_else(|| calls.recv().ok())?;
        while let BusCall::Light(_) = call {
            match calls.try_recv().ok() {
                Some(later @ BusCall::Light(_)) => call = later,
                later => {
                    next = later;
                    break;
                }
            }
        }
        Some(call)
    })
}

impl Controls {
    /// `open` are the notifications that are there already.
    pub fn start(tx: Tx, config: &Config, open: &[Note]) -> Result<Controls> {
        clock::start(tx.clone());
        hyprland::start(tx.clone());
        network::start(tx.clone());
        bluetooth::start(tx.clone());
        let clipboard = clipboard::start(tx.clone());
        dnd::start(tx.clone());
        let notes = notify::start(tx.clone(), dnd_path(), open.iter().map(|n| n.id).collect())?;
        let players = Arc::new(Mutex::new(config.players.clone()));
        mpris::start(tx.clone(), players.clone());
        settings::start(tx.clone());
        power::start(tx.clone());
        timer::start(tx.clone());
        calendar::start(tx.clone());
        let audio = audio::start(tx.clone())?;

        let (bus, calls) = mpsc::channel();
        let (all, net) = (players.clone(), tx.clone());
        thread::Builder::new().name("bus calls".into()).spawn(move || {
            for call in newest(calls) {
                let result = match call {
                    BusCall::Player(method) => mpris::call(&names(&all), method),
                    BusCall::Seek(id, to) => mpris::seek(&names(&all), &id, to),
                    BusCall::SetDnd(on) => dnd::set(on),
                    BusCall::ReadPlayer => mpris::report(&net, &names(&all)),
                    BusCall::ReadNetwork => network::report(&net),
                    BusCall::Light(level) => {
                        if let Err(e) = power::set_light(level) {
                            let _ = net.send(Event::Failed(format!("{e:#}")));
                        }
                        // What came of it.
                        power::light().map_or(Ok(()), |light| {
                            net.send(Event::Brightness(light)).map_err(Into::into)
                        })
                    }
                };
                if let Err(e) = result {
                    eprintln!("isle: {e:#}");
                }
            }
        })?;
        let controls =
            Controls { audio, notes, clipboard, bus, tx, config: config.clone(), players };
        Mode::ALL.into_iter().for_each(|mode| controls.scan(mode));
        Ok(controls)
    }

    /// Go on with other settings.
    pub fn settle(&mut self, config: &Config) {
        let before = std::mem::replace(&mut self.config, config.clone());
        if before.players != config.players {
            *self.players.lock().unwrap_or_else(|e| e.into_inner()) = config.players.clone();
            let _ = self.bus.send(BusCall::ReadPlayer);
        }
        if before.keys != config.keys {
            // It asks for them when it reads its own settings.
            self.ask_hyprland(vec!["reload".into()]);
        }
        Mode::ALL.into_iter().for_each(|mode| self.scan(mode));
    }

    /// Look for apps, PDFs or projects again in the background.
    pub fn scan(&self, mode: Mode) {
        if mode == Mode::Clipboard {
            // It tells by itself.
            return;
        }
        let (tx, config) = (self.tx.clone(), self.config.clone());
        thread::spawn(move || {
            let entries = match mode {
                Mode::Apps => {
                    let mut all = launch::scan_apps();
                    launch::add_windows(&mut all, hyprland::windows());
                    all.extend(launch::commands(&config.commands));
                    all.extend(launch::modes(&hyprland::monitors()));
                    all
                }
                Mode::Clipboard => return,
                Mode::Pdf => launch::scan_pdfs(&config.pdf_dirs, &config.home),
                Mode::Projects => launch::scan_projects(&config.project_dirs, &config.home),
            };
            let _ = tx.send(Event::Entries(mode, entries));
        });
    }

    /// Read how busy and how warm the processors are, for as long as this lives.
    pub fn watch_load(&self) -> Meter {
        load::start(self.tx.clone())
    }

    /// Run the program behind a tab. Its output comes as an event.
    pub fn run_tab(&self, name: &'static str, script: Script) {
        script::start(self.tx.clone(), name, script, &self.config.home);
    }

    /// Do something that takes a moment, and report it if it fails.
    fn attempt(&self, what: impl FnOnce(&Config) -> Result<()> + Send + 'static) {
        let (tx, config) = (self.tx.clone(), self.config.clone());
        thread::spawn(move || {
            if let Err(e) = what(&config) {
                let _ = tx.send(Event::Failed(format!("{e:#}")));
            }
        });
    }

    /// Go to the window of an entry. If it has none any more, start it.
    pub fn go_to(&self, entry: Entry) {
        self.attempt(move |config| match &entry.window {
            Some(address) if hyprland::focus_window(address) => Ok(()),
            _ if entry.target == Target::Window => bail!("that window is gone"),
            _ => launch::run(&entry, config),
        });
    }

    pub fn ask_hyprland(&self, requests: Vec<String>) {
        self.attempt(move |_| hyprland::ask(&requests));
    }

    pub fn copy(&self, text: Arc<str>) -> Result<()> {
        self.clipboard.copy(text)
    }

    /// Set the light of the screen to this level.
    pub fn set_light(&self, level: u32) {
        let _ = self.bus.send(BusCall::Light(level));
    }

    /// Connect to a Bluetooth device, or let go of it.
    pub fn connect(&self, device: Device, on: bool) {
        let tx = self.tx.clone();
        self.attempt(move |_| {
            let result = bluetooth::connect(&device, on);
            let _ = tx.send(Event::DeviceDone(device.path));
            result
        });
    }

    /// Go to the tmux session of a project.
    pub fn enter_project(&self, dir: PathBuf) {
        self.attempt(move |config| {
            let focus = hyprland::focus_process;
            launch::enter_project(&dir, &config.project_dirs, &config.terminal, focus)
        });
    }

    /// Go to a tool, or start it if it has no window yet.
    pub fn open_tool(&self, line: String) {
        self.attempt(move |config| match launch::tool(&line, &config.terminal) {
            Some((entry, class)) if !hyprland::focus_class(&class) => launch::run(&entry, config),
            _ => Ok(()),
        });
    }

    /// Start a timer that ends at this Unix time.
    pub fn start_timer(&self, end: i64) {
        let tx = self.tx.clone();
        self.attempt(move |config| {
            let (own, script) = (launch::this(), &config.timer);
            let start = || {
                if script.as_os_str().is_empty() {
                    return timer::begin(own.as_ref(), timer::BUILT_IN, end);
                }
                if !script.to_str().is_some_and(launch::in_path) {
                    bail!("{} is not installed", script.display());
                }
                timer::begin(script, "--background", end)
            };
            start().inspect_err(|_| {
                // Back to what is really there. One that is over is old news.
                let timer = timer::current().filter(|timer| *timer != Timer::Done);
                let _ = tx.send(Event::Timer(timer));
            })
        });
    }

    /// Change the timer. Returns what it is now.
    pub fn change_timer(to: impl FnOnce(Timer) -> Option<Timer>) -> Result<Option<Timer>> {
        timer::change(to)
    }

    /// See whether there is a newer version, if it is time for that. Without a
    /// network there will be another time.
    pub fn look_for_update(&self, unix: i64) {
        let notes = self.notes.clone();
        thread::spawn(move || {
            if let Ok(Some(note)) = update::news(&update_path(), unix) {
                notes.add(note);
            }
        });
    }

    /// Tell an app that its notification is over.
    pub fn close_note(&self, id: u32, reason: Reason) {
        self.notes.close(id, reason);
    }

    /// Tell an app what was chosen, and go to its window.
    pub fn open_note(&self, note: Note, key: Option<String>) {
        if update::is_news(&note) {
            self.notes.close(note.id, Reason::Dismissed);
            return self.attempt(update::in_window);
        }
        self.notes.open(note, key);
    }

    /// Signal strength is only read while someone is looking.
    pub fn refresh_network(&self) {
        let _ = self.bus.send(BusCall::ReadNetwork);
    }

    pub fn set_volume(&self, sink: String, to: f32) {
        self.audio.send(audio::Command::Set(sink, to));
    }

    pub fn seek(&self, id: String, to: Duration) {
        let _ = self.bus.send(BusCall::Seek(id, to));
    }

    /// Carry out an action that concerns the system rather than the island.
    pub fn perform(&self, action: &Action, dnd: bool) {
        let bus = |call| {
            let _ = self.bus.send(call);
        };
        match action {
            Action::Workspace(name) => hyprland::focus_workspace(name),
            Action::CycleLayout => hyprland::set_layout(None),
            Action::Layout(at) => hyprland::set_layout(Some(*at)),
            Action::Mute(on) => self.audio.send(audio::Command::Mute(*on)),
            Action::ToggleMic => self.audio.send(audio::Command::ToggleMic),
            Action::CycleSink(by) => self.audio.send(audio::Command::CycleSink(*by)),
            Action::ToggleDnd => bus(BusCall::SetDnd(!dnd)),
            Action::PlayPause => bus(BusCall::Player("PlayPause")),
            Action::Next => bus(BusCall::Player("Next")),
            Action::Previous => bus(BusCall::Player("Previous")),
            // The rest is up to the shell.
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_last_of_several_lights_counts() {
        use BusCall::*;
        let (tx, calls) = mpsc::channel();
        for call in [Light(5), Light(4), SetDnd(true), Light(3), Light(2), Light(1)] {
            tx.send(call).unwrap();
        }
        drop(tx);
        let mut left = newest(calls);
        assert!(matches!(left.next(), Some(Light(4))));
        assert!(matches!(left.next(), Some(SetDnd(true))));
        assert!(matches!(left.next(), Some(Light(1))));
        assert!(left.next().is_none());
    }
}
