//! Threads that watch the system and report to the main loop.

mod audio;
mod hyprland;
mod mpris;
mod network;
mod power;
mod swaync;
mod timer;

use std::{
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use anyhow::Result;
use calloop::channel::Sender;

use crate::{
    config::Config,
    launch::{self, Mode},
    state::{Action, Event},
};

pub type Tx = Sender<Event>;

/// Run a source on its own thread and restart it when it fails, waiting
/// longer after each quick failure.
fn watch(name: &'static str, mut run: impl FnMut() -> Result<()> + Send + 'static) {
    let body = move || {
        let mut wait = Duration::from_secs(1);
        let mut last = String::new();
        loop {
            let start = Instant::now();
            if let Err(e) = run() {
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

/// A connection for calls. It gives up on programs that hang.
fn call_bus() -> Result<zbus::blocking::Connection> {
    let builder = zbus::blocking::connection::Builder::session()?;
    Ok(builder.method_timeout(Duration::from_secs(2)).build()?)
}

/// Handles for acting on the system. Nothing here blocks the main loop.
pub struct Controls {
    audio: audio::Handle,
    bus: mpsc::Sender<BusCall>,
    tx: Tx,
    config: Config,
}

enum BusCall {
    Player(&'static str),
    /// Track id and position.
    Seek(String, Duration),
    SetDnd(bool),
    ReadNetwork,
}

impl Controls {
    pub fn start(tx: Tx, config: &Config) -> Result<Controls> {
        hyprland::start(tx.clone());
        network::start(tx.clone());
        swaync::start(tx.clone());
        mpris::start(tx.clone(), config.players.clone());
        power::start(tx.clone());
        timer::start(tx.clone());
        let audio = audio::start(tx.clone())?;

        let (bus, calls) = mpsc::channel();
        let (players, net) = (config.players.clone(), tx.clone());
        thread::Builder::new().name("bus calls".into()).spawn(move || {
            for call in calls {
                let result = match call {
                    BusCall::Player(method) => mpris::call(&players, method),
                    BusCall::Seek(id, to) => mpris::seek(&players, &id, to),
                    BusCall::SetDnd(on) => swaync::set(on),
                    BusCall::ReadNetwork => network::report(&net),
                };
                if let Err(e) = result {
                    eprintln!("isle: {e:#}");
                }
            }
        })?;
        let controls = Controls { audio, bus, tx, config: config.clone() };
        controls.scan(Mode::Apps);
        controls.scan(Mode::Pdf);
        Ok(controls)
    }

    /// Look for apps or PDFs again in the background.
    pub fn scan(&self, mode: Mode) {
        let (tx, config) = (self.tx.clone(), self.config.clone());
        thread::spawn(move || {
            let entries = match mode {
                Mode::Apps => launch::scan_apps(),
                Mode::Pdf => launch::scan_pdfs(&config.pdf_dirs, &config.home),
            };
            let _ = tx.send(Event::Entries(mode, entries));
        });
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
            Action::Workspace(id) => hyprland::focus_workspace(*id),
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
