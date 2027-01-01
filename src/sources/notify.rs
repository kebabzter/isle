//! The notification service of the desktop, `org.freedesktop.Notifications`.
//!
//! Only one program can have that name. While another one does, the island waits
//! in line, and takes over when it quits. It then answers to the name of swaync
//! too, so that scripts with `swaync-client` go on working, and D-Bus does not
//! start swaync for them.

use std::{
    collections::{HashMap, HashSet},
    fs,
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Deserializer};
use zbus::{
    blocking::{Connection, MessageIterator, connection::Builder},
    fdo::{RequestNameFlags, RequestNameReply},
    message::Header,
    names::BusName,
    object_server::SignalEmitter,
    zvariant::{OwnedValue, Type, Value},
};

use super::{Tx, bus::SESSION, dnd, hyprland, watch};
use crate::{
    launch,
    notes::{self, Note, Urgency},
    state::{Command, Event, Slide},
};

const NAME: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";

/// Why a notification is over, in the numbers of the specification.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reason {
    Expired = 1,
    Dismissed = 2,
    /// The app took it back.
    Closed = 3,
}

/// What the bus and the island both know.
struct Shared {
    tx: Tx,
    ids: Mutex<Ids>,
    dnd: AtomicBool,
    /// Remembers Do Not Disturb by being there.
    file: PathBuf,
    /// The bus while the island is on it.
    bus: Mutex<Option<Connection>>,
    calls: mpsc::Sender<Call>,
}

impl Shared {
    fn ids(&self) -> MutexGuard<'_, Ids> {
        self.ids.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Take a notification off the list. Returns whether it was there.
    fn close(&self, id: u32) -> bool {
        let open = self.ids().close(id);
        if open {
            let _ = self.calls.send(Call::Count);
        }
        open
    }

    fn set_dnd(&self, on: bool) {
        self.dnd.store(on, Ordering::Relaxed);
        let saved = if on {
            self.file.parent().map_or(Ok(()), fs::create_dir_all).and(fs::write(&self.file, ""))
        } else {
            fs::remove_file(&self.file)
        };
        if let Err(e) = saved
            && e.kind() != std::io::ErrorKind::NotFound
        {
            eprintln!("isle: cannot remember do not disturb: {e}");
        }
    }
}

/// Numbers of open notifications.
#[derive(Default)]
struct Ids {
    last: u32,
    open: HashSet<u32>,
    /// Apps can name a notification, to replace it without knowing its number.
    tags: HashMap<(String, String), u32>,
}

impl Ids {
    /// Apps go on using numbers from before a restart. So count from the time,
    /// which is always further than any earlier run got.
    fn starting_at(unix: i64, open: HashSet<u32>) -> Ids {
        Ids { last: (unix & 0x3FFF_FFFF) as u32, open, ..Ids::default() }
    }

    /// The number for a new notification, or for one that replaces another.
    fn take(&mut self, replaces: u32, app: &str, tag: Option<String>) -> u32 {
        let tag = tag.map(|tag| (app.to_owned(), tag));
        let tagged = tag.as_ref().and_then(|tag| self.tags.get(tag)).copied();
        let id = match (replaces, tagged) {
            // Whoever replaces one that is over still expects its number back.
            (1.., _) => replaces,
            (_, Some(id)) => id,
            _ => loop {
                self.last = self.last.checked_add(1).unwrap_or(1);
                if !self.open.contains(&self.last) {
                    break self.last;
                }
            },
        };
        self.open.insert(id);
        if let Some(tag) = tag {
            self.tags.insert(tag, id);
        }
        id
    }

    /// Returns whether it was open.
    fn close(&mut self, id: u32) -> bool {
        self.tags.retain(|_, tagged| *tagged != id);
        self.open.remove(&id)
    }
}

/// A hint of whatever type the app chose. A wrong one must not lose the message.
#[derive(Default)]
struct Loose(Option<OwnedValue>);

impl<'de> Deserialize<'de> for Loose {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        OwnedValue::deserialize(d).map(|value| Loose(Some(value)))
    }
}

impl Loose {
    fn number(&self) -> Option<i64> {
        Some(match &**self.0.as_ref()? {
            Value::Bool(v) => *v as i64,
            Value::U8(v) => *v as i64,
            Value::I16(v) => *v as i64,
            Value::U16(v) => *v as i64,
            Value::I32(v) => *v as i64,
            Value::U32(v) => *v as i64,
            Value::I64(v) => *v,
            Value::U64(v) => *v as i64,
            Value::Str(v) => v.trim().parse().ok()?,
            _ => return None,
        })
    }

    fn on(&self) -> bool {
        self.number().is_some_and(|n| n != 0)
    }

    fn text(&self) -> Option<String> {
        match &**self.0.as_ref()? {
            Value::Str(v) if !v.is_empty() => Some(v.to_string()),
            _ => None,
        }
    }
}

/// The hints that matter here. Others are skipped without unpacking them, since
/// pictures can be megabytes large.
#[derive(Default, Deserialize, Type)]
#[serde(default, rename_all = "kebab-case")]
#[zvariant(signature = "a{sv}")]
struct Hints {
    urgency: Loose,
    transient: Loose,
    resident: Loose,
    desktop_entry: Loose,
    x_canonical_private_synchronous: Loose,
    synchronous: Loose,
    x_dunst_stack_tag: Loose,
}

struct Service {
    shared: Arc<Shared>,
    /// For questions to the bus. Asking on the connection that serves would
    /// have to wait for itself.
    ask: zbus::Connection,
}

/// Messages are handled in the order they came, so that nothing gets replaced
/// or closed before it is there.
#[zbus::interface(name = "org.freedesktop.Notifications", spawn = false)]
impl Service {
    fn get_capabilities(&self) -> Vec<&'static str> {
        vec!["actions", "body", "body-markup", "persistence", "x-canonical-private-synchronous"]
    }

    fn get_server_information(&self) -> (&str, &str, &str, &str) {
        ("isle", "isle", env!("CARGO_PKG_VERSION"), "1.2")
    }

    #[allow(clippy::too_many_arguments)]
    async fn notify(
        &self,
        #[zbus(header)] header: Header<'_>,
        app: String,
        replaces: u32,
        _icon: String,
        title: String,
        body: String,
        actions: Vec<String>,
        hints: Hints,
        expire: i32,
    ) -> u32 {
        let entry = hints.desktop_entry.text().unwrap_or_default();
        let app =
            [&app, &entry].map(|name| notes::name(name)).into_iter().find(|name| !name.is_empty());
        let app = app.unwrap_or_else(|| "message".into());
        let tags =
            [&hints.x_canonical_private_synchronous, &hints.synchronous, &hints.x_dunst_stack_tag];
        let tag = tags.into_iter().find_map(Loose::text);

        let mut pids = match header.sender() {
            Some(sender) => self.processes(BusName::from(sender.clone())).await,
            None => Vec::new(),
        };
        let pane = launch::pane_of(&pids).map(|(pane, client)| {
            pids.extend(hyprland::ancestry(client));
            pane
        });
        let window = hyprland::window_of_app(&pids, &[&entry, &app]);

        let (mut keys, mut offers) = (actions.into_iter(), Vec::new());
        while let (Some(key), Some(label)) = (keys.next(), keys.next()) {
            offers.push((key, notes::line(&label)));
        }
        let default = offers.iter().any(|(key, _)| key == "default");
        offers.retain(|(key, label)| key != "default" && !label.is_empty());
        offers.truncate(notes::OFFERS);

        let (mut title, mut body) = (notes::line(&title), notes::body(&body));
        if title.is_empty() {
            // Something has to be in the first line.
            title = body.lines().next().unwrap_or(&app).to_owned();
            body = body.split_once('\n').map(|(_, rest)| rest.to_owned()).unwrap_or_default();
        }
        let id = self.shared.ids().take(replaces, &app, tag);
        let _ = self.shared.calls.send(Call::Count);
        let note = Note {
            id,
            title,
            body,
            urgency: match hints.urgency.number() {
                Some(0) => Urgency::Low,
                Some(2) => Urgency::Critical,
                _ => Urgency::Normal,
            },
            actions: offers,
            default,
            asked: u64::try_from(expire).ok().map(Duration::from_millis),
            transient: hints.transient.on(),
            resident: hints.resident.on(),
            entry,
            app,
            pids,
            pane,
            window,
            at: 0,
            seen: false,
        };
        let _ = self.shared.tx.send(Event::Note(note));
        id
    }

    async fn close_notification(&self, id: u32, #[zbus(signal_emitter)] out: SignalEmitter<'_>) {
        if self.shared.close(id) {
            let _ = self.shared.tx.send(Event::NoteGone(id));
            let _ = Self::notification_closed(&out, id, Reason::Closed as u32).await;
        }
    }

    #[zbus(signal)]
    async fn notification_closed(out: &SignalEmitter<'_>, id: u32, reason: u32)
    -> zbus::Result<()>;

    #[zbus(signal)]
    async fn action_invoked(out: &SignalEmitter<'_>, id: u32, key: &str) -> zbus::Result<()>;
}

impl Service {
    /// The process behind a name on the bus, and those that started it. Asked at
    /// once, as `notify-send` is gone a moment later.
    async fn processes(&self, sender: BusName<'_>) -> Vec<u32> {
        let Ok(bus) = zbus::fdo::DBusProxy::new(&self.ask).await else { return Vec::new() };
        match bus.get_connection_unix_process_id(sender).await {
            Ok(pid) => hyprland::ancestry(pid),
            Err(_) => Vec::new(),
        }
    }
}

/// The part of swaync that scripts use.
struct Swaync(Arc<Shared>);

#[zbus::interface(name = "org.erikreider.swaync.cc")]
impl Swaync {
    fn get_dnd(&self) -> bool {
        self.0.dnd.load(Ordering::Relaxed)
    }

    fn set_dnd(&self, on: bool) {
        self.0.set_dnd(on);
        let _ = self.0.calls.send(Call::Count);
    }

    fn toggle_dnd(&self) -> bool {
        let on = !self.get_dnd();
        self.set_dnd(on);
        on
    }

    fn notification_count(&self) -> u32 {
        self.state().0
    }

    /// One value with four parts.
    fn get_subscribe_data(&self) -> ((bool, bool, u32, bool),) {
        let (count, dnd) = self.state();
        ((dnd, false, count, false),)
    }

    fn get_visibility(&self) -> bool {
        false
    }

    fn close_all_notifications(&self) {
        let _ = self.0.tx.send(Event::Command(Command::Clear));
    }

    fn toggle_visibility(&self) {
        let _ = self.0.tx.send(Event::Command(Command::Panel(Some(Slide::Inbox))));
    }

    #[zbus(signal)]
    async fn subscribe(
        out: &SignalEmitter<'_>,
        count: u32,
        dnd: bool,
        open: bool,
    ) -> zbus::Result<()>;

    #[zbus(signal, name = "SubscribeV2")]
    async fn subscribe_v2(
        out: &SignalEmitter<'_>,
        count: u32,
        dnd: bool,
        open: bool,
        inhibited: bool,
    ) -> zbus::Result<()>;
}

impl Swaync {
    fn state(&self) -> (u32, bool) {
        (self.0.ids().open.len() as u32, self.get_dnd())
    }
}

/// News for the bus.
enum Call {
    Closed(u32, Reason),
    Invoked(u32, String),
    /// Do Not Disturb or the number of notifications changed.
    Count,
}

/// For the island to tell apps what became of their notifications.
#[derive(Clone)]
pub struct Handle(Arc<Shared>);

impl Handle {
    /// A notification from isle itself.
    pub fn add(&self, mut note: Note) {
        note.id = self.0.ids().take(0, &note.app, None);
        let _ = self.0.calls.send(Call::Count);
        let _ = self.0.tx.send(Event::Note(note));
    }

    /// The number is free at once, so a later answer cannot close a newer one.
    pub fn close(&self, id: u32, reason: Reason) {
        if self.0.close(id) {
            let _ = self.0.calls.send(Call::Closed(id, reason));
        }
    }

    pub fn open(&self, note: Note, key: Option<String>) {
        if let Some(key) = &key {
            hyprland::expect_window();
            let _ = self.0.calls.send(Call::Invoked(note.id, key.clone()));
        }
        if !note.resident {
            self.close(note.id, Reason::Dismissed);
        }
        // There is no field for a reply here, so that needs the app too.
        if key.is_none_or(|key| key == "default" || key.to_lowercase().contains("reply")) {
            thread::spawn(move || go_to(&note));
        }
    }
}

/// Go to where a notification came from.
fn go_to(note: &Note) {
    let in_tmux = |pane: &String| launch::enter_pane(pane, hyprland::focus_process);
    if !note.pane.as_ref().is_some_and(|pane| in_tmux(pane).unwrap_or(false)) {
        hyprland::follow_app(&note.pids, note.window.as_deref(), &[&note.entry, &note.app]);
    }
}

/// Offer the service. `file` is where Do Not Disturb is remembered, and `open` are
/// notifications from before a restart.
pub fn start(tx: Tx, file: PathBuf, open: HashSet<u32>) -> Result<Handle> {
    let (calls, inbox) = mpsc::channel();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let shared = Arc::new(Shared {
        tx,
        ids: Mutex::new(Ids::starting_at(now.as_secs() as i64, open)),
        calls,
        dnd: AtomicBool::new(file.exists()),
        file,
        bus: Mutex::default(),
    });
    let ours = shared.clone();
    watch("notifications", move || serve(&ours));
    let ours = shared.clone();
    thread::Builder::new().name("notes".into()).spawn(move || {
        for call in inbox {
            if let Err(e) = tell(&ours, call) {
                eprintln!("isle: notifications: {e:#}");
            }
        }
    })?;
    Ok(Handle(shared))
}

fn serve(shared: &Arc<Shared>) -> Result<()> {
    let ask = SESSION.calls()?.into_inner();
    let bus = Builder::session()?
        .serve_at(PATH, Service { shared: shared.clone(), ask })?
        .serve_at(dnd::PATH, Swaync(shared.clone()))?
        .build()?;
    let mut messages = MessageIterator::from(bus.clone());
    *shared.bus.lock().unwrap_or_else(|e| e.into_inner()) = Some(bus.clone());
    // Without the flag that says not to, this waits in line.
    let claim = |name: &str| {
        bus.request_name_with_flags(name, RequestNameFlags::AllowReplacement.into())
            .with_context(|| format!("cannot claim {name}"))
    };
    let mut here = claim(NAME)? == RequestNameReply::PrimaryOwner;
    let mut told = None;
    loop {
        if told != Some(here) {
            if here {
                claim(dnd::NAME)?;
            } else if told.is_some() {
                bus.release_name(dnd::NAME)?;
            }
            shared.tx.send(Event::Inbox(here))?;
            told = Some(here);
        }
        let Some(message) = messages.next() else { bail!("the session bus closed") };
        let message = message?;
        let header = message.header();
        let change = match header.member().map(|m| m.as_str()) {
            Some("NameAcquired") => true,
            Some("NameLost") => false,
            _ => continue,
        };
        let from_bus = header.sender().is_some_and(|s| s.as_str() == "org.freedesktop.DBus");
        if from_bus && message.body().deserialize::<&str>().is_ok_and(|name| name == NAME) {
            here = change;
        }
    }
}

fn tell(shared: &Shared, call: Call) -> Result<()> {
    let bus = shared.bus.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let bus = bus.context("not on the session bus")?;
    let to = None::<BusName>;
    match call {
        Call::Closed(id, reason) => {
            bus.emit_signal(to, PATH, NAME, "NotificationClosed", &(id, reason as u32))?;
        }
        Call::Invoked(id, key) => {
            bus.emit_signal(to, PATH, NAME, "ActionInvoked", &(id, key))?;
        }
        Call::Count => {
            let (count, dnd) = (shared.ids().open.len() as u32, shared.dnd.load(Ordering::Relaxed));
            let two = (count, dnd, false, false);
            bus.emit_signal(to.clone(), dnd::PATH, dnd::NAME, "Subscribe", &(count, dnd, false))?;
            bus.emit_signal(to, dnd::PATH, dnd::NAME, "SubscribeV2", &two)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use zbus::zvariant::{LE, serialized::Context, to_bytes};

    use super::*;

    fn hints(pairs: Vec<(&str, Value<'_>)>) -> Hints {
        let map: HashMap<&str, Value<'_>> = pairs.into_iter().collect();
        let data = to_bytes(Context::new_dbus(LE, 0), &map).unwrap();
        data.deserialize().unwrap().0
    }

    #[test]
    fn hints_may_have_any_type() {
        let h = hints(vec![
            ("urgency", Value::U8(2)),
            ("transient", Value::Bool(true)),
            ("desktop-entry", "org.example.Mail".into()),
            ("x-canonical-private-synchronous", "volume".into()),
            ("image-data", Value::new((1, 1, 3, false, 8, 3, vec![0u8; 3]))),
        ]);
        assert_eq!(h.urgency.number(), Some(2));
        assert!(h.transient.on() && !h.resident.on());
        assert_eq!(h.desktop_entry.text().as_deref(), Some("org.example.Mail"));
        assert_eq!(h.x_canonical_private_synchronous.text().as_deref(), Some("volume"));

        let odd = hints(vec![("urgency", Value::I32(1)), ("transient", "1".into())]);
        assert_eq!(odd.urgency.number(), Some(1));
        assert!(odd.transient.on());
        assert!(hints(vec![("urgency", Value::new(vec![1u8]))]).urgency.number().is_none());
        assert!(hints(Vec::new()).urgency.number().is_none());
    }

    #[test]
    fn numbers_follow_what_apps_replace() {
        let mut ids = Ids::default();
        let tag = || Some("volume".to_owned());
        assert_eq!([ids.take(0, "a", None), ids.take(0, "a", tag())], [1, 2]);
        assert_eq!(ids.take(0, "a", tag()), 2, "same name, same place");
        assert_eq!(ids.take(0, "b", tag()), 3, "names belong to one app");
        assert_eq!(ids.take(1, "a", None), 1);
        assert_eq!(ids.take(9, "a", None), 9, "one that is over keeps its number");
        assert!(ids.close(2) && !ids.close(2));
        assert_eq!(ids.take(0, "a", tag()), 4, "its name is free again");
        ids.last = 8;
        assert_eq!(ids.take(0, "a", None), 10, "never one that is taken");
        let first = |unix| Ids::starting_at(unix, HashSet::new()).take(0, "a", None);
        assert!(first(1_798_752_125) > 1000 && first(1_798_752_126) > first(1_798_752_125));
    }
}
