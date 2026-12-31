//! The clipboard, through a protocol for programs without a window.

use std::{
    fs::File,
    io::{Read, Write},
    os::fd::{AsFd, OwnedFd},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    io::Errno,
    pipe::{PipeFlags, pipe_with},
};
use smithay_client_toolkit::reexports::{
    client::{
        Connection, Dispatch, Proxy, QueueHandle, delegate_noop, event_created_child,
        globals::{GlobalListContents, registry_queue_init},
        protocol::{wl_registry::WlRegistry, wl_seat::WlSeat},
    },
    protocols::ext::data_control::v1::client::{
        ext_data_control_device_v1::{self as device, ExtDataControlDeviceV1 as Device},
        ext_data_control_manager_v1::ExtDataControlManagerV1 as Manager,
        ext_data_control_offer_v1::{self as offer, ExtDataControlOfferV1 as Offer},
        ext_data_control_source_v1::{self as source, ExtDataControlSourceV1 as Source},
    },
};

use super::{Tx, watch};
use crate::state::{Clip, Event};

/// Kinds of text, the best first.
const TEXT: [&str; 5] = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain", "TEXT", "STRING"];
/// Password managers add this to what nobody should keep.
const SECRET: &str = "x-kde-passwordManagerHint";
/// Tells what comes from here.
const OURS: &str = "application/x-isle";
/// Bytes. Anything longer is no text that someone looks for in a list.
const LONGEST: usize = 1 << 20;
/// Apps get this long to hand over what was copied.
const PATIENCE: Duration = Duration::from_secs(2);

#[derive(Clone, Default)]
pub struct Handle(Arc<Mutex<Option<Access>>>);

struct Access {
    connection: Connection,
    queue: QueueHandle<Watcher>,
    manager: Manager,
    device: Device,
}

impl Handle {
    /// Put text on the clipboard. It is there for as long as isle runs.
    pub fn copy(&self, text: Arc<str>) -> Result<()> {
        let access = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let access = access.as_ref().context("the clipboard is out of reach")?;
        let source = access.manager.create_data_source(&access.queue, text);
        TEXT.iter().chain([&OURS]).for_each(|kind| source.offer(kind.to_string()));
        access.device.set_selection(Some(&source));
        access.connection.flush().context("the clipboard is out of reach")
    }
}

pub fn start(tx: Tx) -> Handle {
    let handle = Handle::default();
    let access = handle.0.clone();
    watch("clipboard", move || {
        let result = follow(&tx, &access);
        *access.lock().unwrap_or_else(|e| e.into_inner()) = None;
        result
    });
    handle
}

fn follow(tx: &Tx, access: &Mutex<Option<Access>>) -> Result<()> {
    let connection = Connection::connect_to_env()?;
    let (globals, mut events) = registry_queue_init::<Watcher>(&connection)?;
    let queue = events.handle();
    let manager: Manager = globals.bind(&queue, 1..=1, ()).context("not supported here")?;
    let seat: WlSeat = globals.bind(&queue, 1..=1, ())?;
    let device = manager.get_data_device(&seat, &queue, ());
    *access.lock().unwrap_or_else(|e| e.into_inner()) =
        Some(Access { connection, queue, manager, device });
    let mut watcher = Watcher { tx: tx.clone(), finished: false };
    while !watcher.finished {
        events.blocking_dispatch(&mut watcher)?;
    }
    bail!("the seat is gone")
}

struct Watcher {
    tx: Tx,
    finished: bool,
}

/// How to get the text out of something that comes in these kinds. `None` if
/// there is no text in it, or if it is a secret.
fn best(kinds: &[String]) -> Option<&'static str> {
    let has = |kind: &str| kinds.iter().any(|k| k.eq_ignore_ascii_case(kind));
    TEXT.into_iter().find(|kind| has(kind)).filter(|_| !has(SECRET))
}

impl Watcher {
    /// Something was copied somewhere.
    fn copied(&self, offer: &Offer, connection: &Connection) -> Result<()> {
        let kinds = offer.data::<Mutex<Vec<String>>>().context("an offer of someone else")?;
        let kinds = kinds.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if kinds.iter().any(|kind| kind == OURS) {
            return Ok(());
        }
        let Some(kind) = best(&kinds) else {
            self.tx.send(Event::Clip(Clip::Other))?;
            return Ok(());
        };
        let (from, to) = pipe_with(PipeFlags::CLOEXEC)?;
        offer.receive(kind.into(), to.as_fd());
        connection.flush()?;
        drop(to);
        let tx = self.tx.clone();
        // The app may take its time, or never answer.
        thread::spawn(move || {
            let _ = tx.send(Event::Clip(read(from).map_or(Clip::Other, |text| kind_of(&text))));
        });
        Ok(())
    }
}

/// Password managers without the hint overwrite what they copied with nothing.
fn kind_of(text: &str) -> Clip {
    match text.chars().all(|c| c == '\0') {
        true => Clip::Blank,
        false => Clip::Text(text.into()),
    }
}

/// Everything from a pipe, unless it takes too long or is too much.
fn read(pipe: OwnedFd) -> Option<String> {
    let until = Instant::now() + PATIENCE;
    let mut pipe = File::from(pipe);
    let mut bytes = Vec::new();
    let mut chunk = [0; 16384];
    loop {
        let left = Timespec::try_from(until.saturating_duration_since(Instant::now())).ok()?;
        match poll(&mut [PollFd::new(&pipe, PollFlags::IN)], Some(&left)) {
            Ok(0) => return None,
            Err(Errno::INTR) => continue,
            Ok(_) => {}
            Err(_) => return None,
        }
        match pipe.read(&mut chunk).ok()? {
            0 => return Some(String::from_utf8_lossy(&bytes).into_owned()),
            n => bytes.extend_from_slice(&chunk[..n]),
        }
        if bytes.len() > LONGEST {
            return None;
        }
    }
}

impl Dispatch<Device, ()> for Watcher {
    fn event(
        watcher: &mut Self,
        _: &Device,
        event: device::Event,
        _: &(),
        connection: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            device::Event::Selection { id: Some(offer) } => {
                if let Err(e) = watcher.copied(&offer, connection) {
                    eprintln!("isle: clipboard: {e:#}");
                }
                offer.destroy();
            }
            device::Event::Selection { id: None } => {
                let _ = watcher.tx.send(Event::Clip(Clip::Other));
            }
            // What the mouse marks is not copied.
            device::Event::PrimarySelection { id: Some(offer) } => offer.destroy(),
            device::Event::Finished => watcher.finished = true,
            _ => {}
        }
    }

    event_created_child!(Watcher, Device, [
        device::EVT_DATA_OFFER_OPCODE => (Offer, Mutex::default()),
    ]);
}

impl Dispatch<Offer, Mutex<Vec<String>>> for Watcher {
    fn event(
        _: &mut Self,
        _: &Offer,
        event: offer::Event,
        kinds: &Mutex<Vec<String>>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let offer::Event::Offer { mime_type } = event {
            kinds.lock().unwrap_or_else(|e| e.into_inner()).push(mime_type);
        }
    }
}

impl Dispatch<Source, Arc<str>> for Watcher {
    fn event(
        _: &mut Self,
        source: &Source,
        event: source::Event,
        text: &Arc<str>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            source::Event::Send { fd, .. } => {
                let text = text.clone();
                // Whoever pastes may read slowly.
                thread::spawn(move || File::from(fd).write_all(text.as_bytes()));
            }
            source::Event::Cancelled => source.destroy(),
            _ => {}
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for Watcher {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: <WlRegistry as Proxy>::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(Watcher: ignore WlSeat);
delegate_noop!(Watcher: Manager);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_text_but_no_secrets() {
        let best = |kinds: &[&str]| best(&kinds.iter().map(|k| k.to_string()).collect::<Vec<_>>());
        assert_eq!(best(&["STRING", "text/html", "text/plain;charset=UTF-8"]), Some(TEXT[0]));
        assert_eq!(best(&["image/png"]), None);
        assert_eq!(best(&["text/plain", SECRET]), None);
    }

    #[test]
    fn reads_what_an_app_hands_over() {
        let through = |text: Vec<u8>| {
            let (from, to) = pipe_with(PipeFlags::CLOEXEC).unwrap();
            thread::spawn(move || File::from(to).write_all(&text));
            read(from)
        };
        assert_eq!(through("два реда\n".into()).as_deref(), Some("два реда\n"));
        assert_eq!(through(vec![b'x'; LONGEST + 1]), None);
        assert_eq!(kind_of(""), Clip::Blank);
        assert_eq!(kind_of("\0"), Clip::Blank);
        assert_eq!(kind_of(" "), Clip::Text(" ".into()));
    }
}
