//! The connections to the session bus and the system bus that all sources share.
//!
//! Each bus has one to listen and one for calls, so an answer never waits behind
//! signals. What comes in goes to a queue for each listener, so a slow one holds
//! nobody up. A connection that is over is replaced as soon as someone asks.

use std::{
    ops::Deref,
    sync::{Arc, Mutex, MutexGuard, Weak, mpsc},
    thread,
    time::Duration,
};

use anyhow::{Context, Result};
use zbus::{
    MatchRule, Message,
    blocking::{Connection, MessageIterator, connection::Builder, fdo::DBusProxy},
    message::Type,
};

/// Programs that hang cost no more time than this.
const PATIENCE: Duration = Duration::from_secs(2);

pub static SESSION: Bus = Bus::new(Place::Session);
pub static SYSTEM: Bus = Bus::new(Place::System);

enum Place {
    Session,
    System,
    /// A bus of its own, for tests.
    #[cfg(test)]
    At(String),
}

pub struct Bus {
    place: Place,
    calls: Mutex<Option<Connection>>,
    ears: Mutex<Option<Ears>>,
}

/// The connection that listens, and for whom.
struct Ears {
    bus: Connection,
    listeners: Listeners,
}

/// Nothing once the connection is over, so that nobody waits for it any more.
type Listeners = Arc<Mutex<Option<Vec<Listener>>>>;

struct Listener {
    rules: Vec<MatchRule<'static>>,
    tell: Box<dyn Fn(Message) + Send>,
    /// Gone when nobody listens.
    alive: Weak<()>,
}

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(|e| e.into_inner())
}

impl Bus {
    const fn new(place: Place) -> Bus {
        Bus { place, calls: Mutex::new(None), ears: Mutex::new(None) }
    }

    fn connect(&self) -> Result<Connection> {
        let builder = match &self.place {
            Place::Session => Builder::session(),
            Place::System => Builder::system(),
            #[cfg(test)]
            Place::At(address) => Builder::address(address.as_str()),
        };
        Ok(builder?.method_timeout(PATIENCE).build()?)
    }

    /// The connection for calls. It gives up on programs that hang.
    pub fn calls(&self) -> Result<Connection> {
        let mut calls = lock(&self.calls);
        if let Some(bus) = calls.as_ref().filter(|bus| !bus.inner().is_closed()) {
            return Ok(bus.clone());
        }
        Ok(calls.insert(self.connect()?).clone())
    }

    /// Whether a program with this name runs. Asking it directly could start it.
    pub fn has(&self, name: &'static str) -> Result<bool> {
        Ok(DBusProxy::new(&self.calls()?)?.name_has_owner(name.try_into()?)?)
    }

    /// Get the signals that one of these rules is for. A rule with the name of
    /// a program does not keep out what others on this connection listen to.
    pub fn listen(&self, rules: Vec<MatchRule<'static>>) -> Result<Signals> {
        let (tell, heard) = mpsc::channel();
        let ear = self.hear(rules, move |message| {
            let _ = tell.send(message);
        })?;
        Ok(Signals { heard, _ear: ear })
    }

    /// Call this for each signal. It has to be quick, as others wait for it. It is
    /// dropped when the bus closes.
    pub fn hear(
        &self,
        rules: Vec<MatchRule<'static>>,
        tell: impl Fn(Message) + Send + 'static,
    ) -> Result<Ear> {
        let (bus, listeners) = self.ears()?;
        let alive = Arc::new(());
        let listener =
            Listener { rules: rules.clone(), tell: Box::new(tell), alive: Arc::downgrade(&alive) };
        // It listens before the bus knows, so that nothing gets lost in between.
        let mut all = lock(&listeners);
        let listening = all.as_mut().context("the bus closed")?;
        listening.retain(|l| l.alive.strong_count() > 0);
        listening.push(listener);
        drop(all);
        let mut ear = Ear { bus, rules: Vec::new(), _alive: alive };
        let dbus = DBusProxy::new(&ear.bus)?;
        for rule in rules {
            dbus.add_match_rule(rule.clone())?;
            ear.rules.push(rule);
        }
        Ok(ear)
    }

    fn ears(&self) -> Result<(Connection, Listeners)> {
        let mut ears = lock(&self.ears);
        if let Some(Ears { bus, listeners }) = ears.as_ref()
            && lock(listeners).is_some()
        {
            return Ok((bus.clone(), listeners.clone()));
        }
        let bus = self.connect()?;
        let listeners = Arc::new(Mutex::new(Some(Vec::new())));
        let (messages, hall) = (MessageIterator::from(&bus), Hall(listeners.clone()));
        let name = if matches!(self.place, Place::Session) { "session" } else { "system" };
        thread::Builder::new().name(format!("{name} signals")).spawn(move || {
            messages.map_while(Result::ok).for_each(|message| hall.announce(&message));
        })?;
        *ears = Some(Ears { bus: bus.clone(), listeners: listeners.clone() });
        Ok((bus, listeners))
    }
}

/// Where the signals are handed out. When this ends, also by a crash, all
/// listeners learn that it is over.
struct Hall(Listeners);

impl Hall {
    fn announce(&self, message: &Message) {
        if message.message_type() != Type::Signal {
            return;
        }
        for listener in lock(&self.0).iter().flatten() {
            if listener.rules.iter().any(|rule| rule.matches(message).unwrap_or(false)) {
                (listener.tell)(message.clone());
            }
        }
    }
}

impl Drop for Hall {
    fn drop(&mut self) {
        *lock(&self.0) = None;
    }
}

/// Listens until it is dropped.
pub struct Ear {
    bus: Connection,
    rules: Vec<MatchRule<'static>>,
    _alive: Arc<()>,
}

impl Drop for Ear {
    fn drop(&mut self) {
        let Ok(dbus) = DBusProxy::new(&self.bus) else { return };
        for rule in self.rules.drain(..) {
            let _ = dbus.remove_match_rule(rule);
        }
    }
}

/// Signals in the order in which they came. They end when the bus closes.
pub struct Signals {
    heard: mpsc::Receiver<Message>,
    _ear: Ear,
}

impl Deref for Signals {
    type Target = mpsc::Receiver<Message>;

    fn deref(&self) -> &Self::Target {
        &self.heard
    }
}

/// For when a program with this name comes or goes.
pub fn owner(name: &'static str) -> Result<MatchRule<'static>> {
    let rule = MatchRule::builder().msg_type(Type::Signal).sender("org.freedesktop.DBus")?;
    Ok(rule.member("NameOwnerChanged")?.arg(0, name)?.build())
}

/// Whether it is there now, from the signal for that rule.
pub fn came(message: &Message) -> bool {
    let body = message.body();
    body.deserialize::<(&str, &str, &str)>().is_ok_and(|(_, _, new)| !new.is_empty())
}

/// A bus for a test, with nobody else on it.
#[cfg(test)]
pub mod private {
    use std::{
        fs,
        io::{BufRead, BufReader},
        path::PathBuf,
        process::{Child, Command, Stdio},
    };

    use super::*;

    pub struct Daemon {
        dir: PathBuf,
        process: Child,
    }

    impl Daemon {
        pub fn start(name: &str) -> Daemon {
            let dir = std::env::temp_dir().join(format!("isle-{name}-{}", std::process::id()));
            fs::create_dir_all(&dir).unwrap();
            // Without any folders of services, it cannot start the real ones.
            let rules = format!(
                "<busconfig><type>session</type><listen>{}</listen><policy context=\"default\">\
                 <allow send_destination=\"*\" eavesdrop=\"true\"/><allow eavesdrop=\"true\"/>\
                 <allow own=\"*\"/></policy></busconfig>",
                at(&dir)
            );
            fs::write(dir.join("rules"), rules).unwrap();
            Daemon { process: run(&dir), dir }
        }

        /// End it, as a crash would.
        pub fn stop(&mut self) {
            let _ = self.process.kill();
            let _ = self.process.wait();
            let _ = fs::remove_file(self.dir.join("bus"));
        }

        pub fn again(&mut self) {
            self.process = run(&self.dir);
        }

        pub fn bus(&self) -> Bus {
            Bus::new(Place::At(at(&self.dir)))
        }

        /// A connection as another program has it.
        pub fn connect(&self) -> Connection {
            self.bus().connect().unwrap()
        }
    }

    impl Drop for Daemon {
        fn drop(&mut self) {
            self.stop();
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    fn at(dir: &std::path::Path) -> String {
        format!("unix:path={}", dir.join("bus").display())
    }

    fn run(dir: &std::path::Path) -> Child {
        let mut process = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", dir.join("rules").display()))
            .args(["--nofork", "--nopidfile", "--print-address"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .expect("this test needs dbus-daemon");
        // It says so once it listens.
        let out = process.stdout.as_mut().unwrap();
        BufReader::new(out).read_line(&mut String::new()).unwrap();
        process
    }
}

#[cfg(test)]
mod tests {
    use super::{private::Daemon, *};

    const SOON: Duration = Duration::from_secs(5);

    fn rule(path: &'static str) -> MatchRule<'static> {
        MatchRule::builder().msg_type(Type::Signal).path(path).unwrap().build()
    }

    fn say(program: &Connection, path: &str, what: u32) {
        program.emit_signal(None::<&str>, path, "org.example.Test", "Said", &what).unwrap();
    }

    fn next(signals: &Signals) -> Option<u32> {
        signals.recv_timeout(SOON).ok().map(|m| m.body().deserialize().unwrap())
    }

    #[test]
    fn listeners_share_a_connection_but_not_their_pace() {
        let daemon = Daemon::start("share");
        let (bus, program) = (daemon.bus(), daemon.connect());
        let slow = bus.listen(vec![rule("/a"), rule("/b")]).unwrap();
        let quick = bus.listen(vec![rule("/a")]).unwrap();
        assert_eq!(slow._ear.bus.unique_name(), quick._ear.bus.unique_name());
        // More than any queue of the connection holds.
        (0..500).for_each(|n| say(&program, "/a", n));
        say(&program, "/b", 500);
        say(&program, "/a", 501);
        assert!((0..500).all(|n| next(&quick) == Some(n)));
        assert_eq!(next(&quick), Some(501), "what only the other one wants");
        // An answer does not wait behind them either.
        assert!(bus.has("org.freedesktop.DBus").unwrap());
        assert!(!bus.has("org.example.Nobody").unwrap());
        assert!((0..=501).all(|n| next(&slow) == Some(n)));

        drop(quick);
        say(&program, "/a", 1);
        assert_eq!(next(&slow), Some(1), "the rule of the other one is gone, but not this one");
        let listening =
            || lock(&bus.ears.lock().unwrap().as_ref().unwrap().listeners).as_ref().unwrap().len();
        let other = bus.listen(vec![owner("org.example.Name").unwrap()]).unwrap();
        assert_eq!(listening(), 2);
        program.request_name("org.example.Name").unwrap();
        assert!(came(&other.recv_timeout(SOON).unwrap()));
        program.release_name("org.example.Name").unwrap();
        assert!(!came(&other.recv_timeout(SOON).unwrap()));
    }

    #[test]
    fn a_bus_that_comes_back_gets_new_connections() {
        let mut daemon = Daemon::start("back");
        let bus = daemon.bus();
        let signals =
            [bus.listen(vec![rule("/a")]).unwrap(), bus.listen(vec![rule("/b")]).unwrap()];
        let calls = bus.calls().unwrap();
        daemon.stop();
        // Everyone hears of it, and nobody waits for good.
        for signals in &signals {
            assert!(matches!(
                signals.recv_timeout(SOON),
                Err(mpsc::RecvTimeoutError::Disconnected)
            ));
        }
        let start = std::time::Instant::now();
        while !calls.inner().is_closed() && start.elapsed() < SOON {
            thread::sleep(Duration::from_millis(1));
        }
        assert!(bus.calls().is_err() && bus.listen(vec![rule("/a")]).is_err());
        daemon.again();
        let signals = bus.listen(vec![rule("/a")]).unwrap();
        say(&daemon.connect(), "/a", 7);
        assert_eq!(next(&signals), Some(7));
        assert!(bus.has("org.freedesktop.DBus").unwrap());
    }

    #[test]
    fn a_program_that_hangs_costs_two_seconds() {
        let daemon = Daemon::start("hang");
        let (bus, program) = (daemon.bus(), daemon.connect());
        program.request_name("org.example.Hangs").unwrap();
        let start = std::time::Instant::now();
        let calls = bus.calls().unwrap();
        let hang = calls.clone();
        let hang = thread::spawn(move || {
            hang.call_method(Some("org.example.Hangs"), "/", None::<&str>, "Wait", &()).is_err()
        });
        assert!(bus.has("org.example.Hangs").unwrap());
        assert!(start.elapsed() < PATIENCE / 2, "others do not wait with it");
        assert!(hang.join().unwrap());
        assert!((PATIENCE..PATIENCE * 2).contains(&start.elapsed()));
    }
}
