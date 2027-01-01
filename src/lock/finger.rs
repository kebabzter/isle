//! Lets a finger open the lock screen, with the help of fprintd.
//!
//! The password goes on working next to it, whatever happens in here. There is
//! one way to `Verdict::Right`, and that is `Judge::hear`. Everything that fails
//! ends without a verdict.

use std::{
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread,
    time::Duration,
};

use anyhow::{Context, Result, anyhow, bail, ensure};
use zbus::{
    MatchRule, Message,
    blocking::{Connection, MessageIterator, connection::Builder, fdo::DBusProxy},
    message::{Sequence, Type},
    names::OwnedUniqueName,
    zvariant::{DynamicType, OwnedObjectPath},
};

const NAME: &str = "net.reactivated.Fprint";
const MANAGER: &str = "net.reactivated.Fprint.Manager";
const MANAGER_PATH: &str = "/net/reactivated/Fprint/Manager";
const DEVICE: &str = "net.reactivated.Fprint.Device";
const LOGIND: &str = "org.freedesktop.login1";
const LOGIND_MANAGER: &str = "org.freedesktop.login1.Manager";

/// After this many wrong fingers, only the password works.
const MOST: u32 = 5;
/// Some readers take a moment to start.
const PATIENCE: Duration = Duration::from_secs(10);
/// After sleep, a reader is not there at once.
const TRIES: u32 = 5;
/// Before trying a reader again that stopped by itself. Many do after some minutes
/// of waiting, so that they do not get too hot.
const REST: Duration = Duration::from_millis(if cfg!(test) { 400 } else { 60_000 });
const PAUSE: Duration = Duration::from_millis(if cfg!(test) { 20 } else { 1000 });

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Verdict {
    /// This opens the screen.
    Right,
    Wrong,
    /// Wrong too often.
    Enough,
    /// The reader could not see it well, for this reason.
    Unclear(&'static str),
    /// Something is wrong with the reader.
    Failed,
}

/// Decides which signals count, and what they mean. Any program can send some
/// that look the same.
struct Judge<At> {
    running: Option<Running<At>>,
    /// Wrong fingers since the screen was locked.
    wrong: Arc<AtomicU32>,
}

/// A verification that fprintd has started, for this connection and nobody else.
struct Running<At> {
    /// The unique name of fprintd. The bus puts it on each message, and never
    /// gives it to another program.
    by: String,
    device: String,
    /// When fprintd said that it had started.
    since: At,
}

/// What someone on the bus says about a finger.
struct Status<'a, At> {
    by: &'a str,
    device: &'a str,
    at: At,
    result: &'a str,
    done: bool,
}

impl<At: PartialOrd> Judge<At> {
    fn had_enough(&self) -> bool {
        self.wrong.load(Ordering::Relaxed) >= MOST
    }

    /// Nothing if it is not about the verification that runs now.
    fn hear(&mut self, status: &Status<At>) -> Option<Verdict> {
        let running = self.running.as_ref()?;
        let ours = status.by == running.by && status.device == running.device;
        if !ours || status.at <= running.since {
            return None;
        }
        if status.done {
            // Each one has a single result.
            self.running = None;
        }
        match (status.result, status.done) {
            ("verify-match", true) => Some(Verdict::Right),
            ("verify-no-match", true) => {
                let before = self.wrong.fetch_add(1, Ordering::Relaxed);
                Some(if before + 1 < MOST { Verdict::Wrong } else { Verdict::Enough })
            }
            (_, true) => Some(Verdict::Failed),
            ("verify-retry-scan" | "verify-remove-and-retry", _) => {
                Some(Verdict::Unclear("once more"))
            }
            ("verify-swipe-too-short", _) => Some(Verdict::Unclear("too short")),
            ("verify-finger-not-centered", _) => Some(Verdict::Unclear("not centered")),
            _ => None,
        }
    }
}

enum Turn {
    Heard(Message),
    /// The bus closed.
    Closed,
    /// Nobody needs a finger any more.
    Over,
}

/// Watches for fingers until it is dropped.
pub struct Finger(Sender<Turn>);

impl Drop for Finger {
    fn drop(&mut self) {
        let _ = self.0.send(Turn::Over);
    }
}

/// Watch for fingers in the background. `wrong` counts the wrong ones, also if
/// this starts again.
pub fn watch(wrong: Arc<AtomicU32>, tell: impl Fn(Verdict) + Send + 'static) -> Finger {
    let (turns, inbox) = mpsc::channel();
    let own = turns.clone();
    let body = move || {
        if let Err(e) = system().and_then(|bus| follow(bus, own, &inbox, wrong, &tell)) {
            report(&e);
        }
    };
    if let Err(e) = thread::Builder::new().name("finger".into()).spawn(body) {
        report(&e.into());
    }
    Finger(turns)
}

/// The bus that only root can offer fprintd on. Tests may bring their own, but a
/// real build does not care what the environment says.
fn system() -> Result<Connection> {
    let builder = match cfg!(debug_assertions) {
        true => Builder::system(),
        false => Builder::address("unix:path=/run/dbus/system_bus_socket"),
    };
    Ok(builder?.method_timeout(PATIENCE).build()?)
}

/// Closes the connection in any case, and with that, fprintd lets go of the
/// reader.
struct Line(Connection);

impl Drop for Line {
    fn drop(&mut self) {
        let _ = self.0.clone().close();
    }
}

fn follow(
    bus: Connection,
    turns: Sender<Turn>,
    inbox: &Receiver<Turn>,
    wrong: Arc<AtomicU32>,
    tell: &dyn Fn(Verdict),
) -> Result<()> {
    let line = Line(bus);
    listen(&line.0, turns)?;
    let mut judge = Judge { running: None, wrong };
    let mut reader: Option<Reader> = None;
    let mut tries = TRIES;
    let mut rests = false;
    loop {
        if judge.had_enough() {
            (tries, rests) = (0, false);
        }
        if reader.is_none() && tries > 0 {
            tries -= 1;
            match Reader::claim(&line.0, &mut judge) {
                Ok(new) => reader = Some(new),
                Err(e) if tries == 0 => report(&e),
                Err(_) => {}
            }
        }
        let patience = match reader {
            None if tries > 0 => PAUSE,
            None if rests => REST,
            _ => Duration::MAX,
        };
        let message = match inbox.recv_timeout(patience) {
            Ok(Turn::Heard(message)) => message,
            Ok(Turn::Closed) => bail!("the system bus closed"),
            Ok(Turn::Over) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {
                tries = tries.max(1);
                continue;
            }
        };
        // How often to try to get the reader again, if it has to let go of it.
        let next = if let Some(asleep) = sleep(&message) {
            // Anyone can send this one as well, but all it does is to start again.
            rests = false;
            if asleep { 0 } else { TRIES }
        } else if let Some(verdict) = hear(&mut judge, &message) {
            tell(verdict);
            match (verdict, &reader) {
                (Verdict::Unclear(_), _) => continue,
                (Verdict::Wrong, Some(reader)) => match reader.again(&mut judge) {
                    Ok(()) => continue,
                    Err(e) => report(&e),
                },
                (Verdict::Right, _) => break,
                (Verdict::Failed, _) => {
                    report(&anyhow!("the reader has stopped"));
                    rests = true;
                }
                _ => {}
            }
            0
        } else {
            continue;
        };
        judge.running = None;
        if let Some(reader) = reader.take() {
            reader.release();
        }
        tries = next;
    }
    if let Some(reader) = reader {
        reader.release();
    }
    Ok(())
}

fn report(problem: &anyhow::Error) {
    eprintln!("isle: lock: fingerprint: {problem:#}");
}

/// Pass the signals on in the order in which they come.
fn listen(bus: &Connection, turns: Sender<Turn>) -> Result<()> {
    let signal = || MatchRule::builder().msg_type(Type::Signal);
    let messages = MessageIterator::from(bus);
    let dbus = DBusProxy::new(bus)?;
    dbus.add_match_rule(signal().sender(NAME)?.interface(DEVICE)?.member("VerifyStatus")?.build())?;
    dbus.add_match_rule(
        signal().sender(LOGIND)?.interface(LOGIND_MANAGER)?.member("PrepareForSleep")?.build(),
    )?;
    thread::Builder::new().name("finger signals".into()).spawn(move || {
        for message in messages.map_while(Result::ok) {
            let signal = message.message_type() == Type::Signal;
            if signal && turns.send(Turn::Heard(message)).is_err() {
                return;
            }
        }
        let _ = turns.send(Turn::Closed);
    })?;
    Ok(())
}

/// Whether the computer goes to sleep or wakes up, if the message is about that.
fn sleep(message: &Message) -> Option<bool> {
    let header = message.header();
    let about = (header.interface()?.as_str(), header.member()?.as_str());
    (about == (LOGIND_MANAGER, "PrepareForSleep")).then(|| message.body().deserialize().ok())?
}

fn hear(judge: &mut Judge<Sequence>, message: &Message) -> Option<Verdict> {
    let (header, body) = (message.header(), message.body());
    if (header.interface()?.as_str(), header.member()?.as_str()) != (DEVICE, "VerifyStatus") {
        return None;
    }
    let (result, done) = body.deserialize::<(&str, bool)>().ok()?;
    let (by, device) = (header.sender()?.as_str(), header.path()?.as_str());
    judge.hear(&Status { by, device, at: message.recv_position(), result, done })
}

/// A reader that belongs to this connection until it is released.
struct Reader {
    bus: Connection,
    /// Not the name that everyone knows, as that could go to another program.
    by: OwnedUniqueName,
    device: OwnedObjectPath,
}

impl Reader {
    /// Take the reader and wait for a finger.
    fn claim(bus: &Connection, judge: &mut Judge<Sequence>) -> Result<Reader> {
        let dbus = DBusProxy::new(bus)?;
        // It is there only when someone needs it. If it cannot start, it has no owner.
        let _ = dbus.start_service_by_name(NAME.try_into()?, 0);
        let by = dbus.get_name_owner(NAME.try_into()?)?;
        let reply = ask(bus, &by, MANAGER_PATH, MANAGER, "GetDefaultDevice", &())?;
        let device: OwnedObjectPath = reply.body().deserialize()?;
        let reader = Reader { bus: bus.clone(), by, device };
        // Without a name, it is about the user that asks.
        let fingers: Vec<String> = reader.ask("ListEnrolledFingers", &"")?.body().deserialize()?;
        ensure!(!fingers.is_empty(), "no finger is enrolled");
        reader.ask("Claim", &"")?;
        match reader.start(judge) {
            Ok(()) => Ok(reader),
            Err(e) => {
                reader.release();
                Err(e)
            }
        }
    }

    fn start(&self, judge: &mut Judge<Sequence>) -> Result<()> {
        let reply = self.ask("VerifyStart", &"any")?;
        judge.running = Some(Running {
            by: self.by.to_string(),
            device: self.device.to_string(),
            since: reply.recv_position(),
        });
        Ok(())
    }

    fn again(&self, judge: &mut Judge<Sequence>) -> Result<()> {
        self.ask("VerifyStop", &())?;
        self.start(judge)
    }

    fn release(self) {
        // It does not matter if nothing was running.
        let _ = self.ask("VerifyStop", &());
        let _ = self.ask("Release", &());
    }

    fn ask(&self, what: &str, about: &(impl serde::Serialize + DynamicType)) -> Result<Message> {
        ask(&self.bus, &self.by, &self.device, DEVICE, what, about)
    }
}

/// Ask this very program, and take an answer from nobody else.
fn ask(
    bus: &Connection,
    by: &OwnedUniqueName,
    path: &str,
    interface: &str,
    what: &str,
    about: &(impl serde::Serialize + DynamicType),
) -> Result<Message> {
    let reply = bus.call_method(Some(by.as_str()), path, Some(interface), what, about);
    let reply = reply.with_context(|| format!("{what} does not work"))?;
    ensure!(reply.header().sender().is_some_and(|s| s == by.as_str()), "someone else answered");
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Mutex,
        atomic::{AtomicBool, AtomicUsize},
    };

    use zbus::{message::Header, object_server::SignalEmitter};

    use super::*;
    use crate::sources::bus::private::Daemon;

    const SOON: Duration = Duration::from_secs(5);
    const PLACE: &str = "/net/reactivated/Fprint/Device/0";

    fn judge() -> Judge<u32> {
        let running = Running { by: ":1.7".into(), device: PLACE.into(), since: 10 };
        Judge { running: Some(running), wrong: Arc::default() }
    }

    fn says(at: u32, result: &str, done: bool) -> Status<'_, u32> {
        Status { by: ":1.7", device: PLACE, at, result, done }
    }

    #[test]
    fn only_the_verification_that_runs_can_open() {
        let right = || says(11, "verify-match", true);
        assert_eq!(judge().hear(&right()), Some(Verdict::Right));
        for forged in [
            Status { by: ":1.8", ..right() },
            Status { by: NAME, ..right() },
            Status { by: "", ..right() },
            Status { device: "/net/reactivated/Fprint/Device/1", ..right() },
            // From before it ran.
            Status { at: 10, ..right() },
            Status { at: 9, ..right() },
        ] {
            let mut judge = judge();
            assert_eq!(judge.hear(&forged), None);
            assert!(judge.running.is_some(), "the real one still counts");
            assert_eq!(judge.hear(&right()), Some(Verdict::Right));
        }
        let mut judge = judge();
        judge.running = None;
        assert_eq!(judge.hear(&right()), None, "nothing runs");
    }

    #[test]
    fn nothing_else_than_a_match_opens() {
        for (result, done, verdict) in [
            ("verify-match", false, None),
            ("verify-matched", true, Some(Verdict::Failed)),
            ("VERIFY-MATCH", true, Some(Verdict::Failed)),
            ("", true, Some(Verdict::Failed)),
            ("", false, None),
            ("verify-unknown-error", true, Some(Verdict::Failed)),
            ("verify-disconnected", true, Some(Verdict::Failed)),
            ("verify-no-match", false, None),
            ("verify-no-match", true, Some(Verdict::Wrong)),
            ("verify-retry-scan", false, Some(Verdict::Unclear("once more"))),
            ("verify-swipe-too-short", false, Some(Verdict::Unclear("too short"))),
            ("verify-finger-not-centered", false, Some(Verdict::Unclear("not centered"))),
        ] {
            let mut judge = judge();
            assert_eq!(judge.hear(&says(11, result, done)), verdict, "{result}");
            // What is done has no second result.
            let then = judge.hear(&says(12, "verify-match", true));
            assert_eq!(then, (!done).then_some(Verdict::Right), "{result}");
        }
    }

    #[test]
    fn five_wrong_fingers_are_enough() {
        let wrong = Arc::default();
        let mut said = Vec::new();
        for _ in 0..5 {
            // Each of them may be after a crash or after sleep.
            let mut judge = Judge { wrong: Arc::clone(&wrong), ..judge() };
            assert!(!judge.had_enough());
            said.extend(judge.hear(&says(11, "verify-no-match", true)));
        }
        assert_eq!(said[..4], [Verdict::Wrong; 4]);
        assert_eq!(said[4], Verdict::Enough);
        assert!(Judge { wrong, ..judge() }.had_enough());
    }

    struct Manager;
    #[zbus::interface(name = "net.reactivated.Fprint.Manager")]
    impl Manager {
        fn get_default_device(&self) -> OwnedObjectPath {
            PLACE.try_into().unwrap()
        }
    }

    /// What the reader was asked for, and by whom.
    #[derive(Default)]
    struct Asked {
        calls: Mutex<Vec<String>>,
        read: AtomicUsize,
        by: Mutex<String>,
        no_fingers: AtomicBool,
        /// Say that it was right before it has started.
        hasty: AtomicBool,
    }

    struct Device(Arc<Asked>);
    #[zbus::interface(name = "net.reactivated.Fprint.Device")]
    impl Device {
        fn list_enrolled_fingers(&self, user: &str) -> Vec<String> {
            assert_eq!(user, "");
            let none = self.0.no_fingers.load(Ordering::Relaxed);
            if none { Vec::new() } else { vec!["right-index-finger".into()] }
        }

        fn claim(&self, user: &str, #[zbus(header)] header: Header<'_>) {
            assert_eq!(user, "");
            *self.0.by.lock().unwrap() = header.sender().unwrap().to_string();
            self.0.note("claim");
        }

        async fn verify_start(&self, finger: &str, #[zbus(signal_emitter)] out: SignalEmitter<'_>) {
            assert_eq!(finger, "any");
            if self.0.hasty.load(Ordering::Relaxed) {
                let right = ("verify-match", true);
                out.connection()
                    .emit_signal(None::<&str>, PLACE, DEVICE, "VerifyStatus", &right)
                    .await
                    .unwrap();
            }
            self.0.note("start");
        }

        fn verify_stop(&self) {
            self.0.note("stop");
        }

        fn release(&self) {
            self.0.note("release");
        }
    }

    impl Asked {
        fn note(&self, call: &str) {
            self.calls.lock().unwrap().push(call.into());
        }

        /// Wait for these to come next.
        fn expect(&self, calls: &[&str]) {
            let from = self.read.fetch_add(calls.len(), Ordering::Relaxed);
            let until = std::time::Instant::now() + SOON;
            while self.calls.lock().unwrap().len() < from + calls.len() {
                assert!(
                    std::time::Instant::now() < until,
                    "{calls:?} did not come: {:?}",
                    self.calls
                );
                thread::sleep(Duration::from_millis(1));
            }
            assert_eq!(self.calls.lock().unwrap()[from..], *calls);
        }

        fn nothing_more(&self) {
            thread::sleep(PAUSE * (TRIES + 2));
            assert_eq!(self.calls.lock().unwrap().len(), self.read.load(Ordering::Relaxed));
        }
    }

    /// A bus with an fprintd on it, and a lock screen that waits for a finger.
    struct Scene {
        daemon: Daemon,
        fprintd: Connection,
        asked: Arc<Asked>,
        turns: Option<Finger>,
        said: Receiver<Verdict>,
        end: thread::JoinHandle<Result<()>>,
    }

    fn scene(name: &str, wrong: &Arc<AtomicU32>, prepare: impl Fn(&Asked)) -> Scene {
        let daemon = Daemon::start(name);
        let (fprintd, asked) = (daemon.connect(), Arc::new(Asked::default()));
        prepare(&asked);
        fprintd.object_server().at(MANAGER_PATH, Manager).unwrap();
        fprintd.object_server().at(PLACE, Device(asked.clone())).unwrap();
        fprintd.request_name(NAME).unwrap();
        let (tell, said) = mpsc::channel();
        let (turns, inbox) = mpsc::channel();
        let (bus, own, wrong) = (daemon.connect(), turns.clone(), wrong.clone());
        let tell = move |verdict| tell.send(verdict).unwrap();
        let end = thread::spawn(move || follow(bus, own, &inbox, wrong, &tell));
        Scene { daemon, fprintd, asked, turns: Some(Finger(turns)), said, end }
    }

    /// Send such a signal, and wait until the bus has passed it on.
    fn send(from: &Connection, to: Option<&str>, path: &str, result: &str, done: bool) {
        from.emit_signal(to, path, DEVICE, "VerifyStatus", &(result, done)).unwrap();
        DBusProxy::new(from).unwrap().get_id().unwrap();
    }

    impl Scene {
        fn finger(&self, result: &str, done: bool) {
            send(&self.fprintd, None, PLACE, result, done);
        }

        fn next(&self) -> Option<Verdict> {
            self.said.recv_timeout(SOON).ok()
        }

        /// The end of it, and that it did not say anything more.
        fn end(mut self) -> Result<()> {
            self.turns = None;
            let result = self.end.join().unwrap();
            assert_eq!(self.said.try_iter().count(), 0);
            result
        }
    }

    #[test]
    fn nobody_but_fprintd_can_open() {
        let scene = scene("finger", &Arc::default(), |_| {});
        scene.asked.expect(&["claim", "start"]);
        let locker = scene.asked.by.lock().unwrap().clone();
        let forger = scene.daemon.connect();
        for to in [None, Some(locker.as_str())] {
            send(&forger, to, PLACE, "verify-match", true);
        }
        // Not even with its name.
        scene.fprintd.release_name(NAME).unwrap();
        forger.request_name(NAME).unwrap();
        for to in [None, Some(locker.as_str())] {
            send(&forger, to, PLACE, "verify-match", true);
        }
        send(&scene.fprintd, Some(&locker), "/another/reader", "verify-match", true);
        // All of them were there before this one.
        send(&scene.fprintd, Some(&locker), PLACE, "verify-retry-scan", false);
        assert_eq!(scene.next(), Some(Verdict::Unclear("once more")));
        send(&scene.fprintd, Some(&locker), PLACE, "verify-match", true);
        assert_eq!(scene.next(), Some(Verdict::Right));
        scene.asked.expect(&["stop", "release"]);
        scene.end().unwrap();
    }

    #[test]
    fn a_match_from_before_it_started_does_not_open() {
        let scene =
            scene("hasty", &Arc::default(), |asked| asked.hasty.store(true, Ordering::Relaxed));
        scene.asked.expect(&["claim", "start"]);
        scene.finger("verify-no-match", true);
        assert_eq!(scene.next(), Some(Verdict::Wrong), "the one before did not count");
        scene.asked.expect(&["stop", "start"]);
        scene.finger("verify-unknown-error", true);
        assert_eq!(scene.next(), Some(Verdict::Failed));
        scene.asked.expect(&["stop", "release"]);
        // It rests, and a match means nothing meanwhile.
        scene.finger("verify-match", true);
        scene.asked.nothing_more();
        assert_eq!(scene.said.try_recv().ok(), None);
        scene.asked.expect(&["claim", "start"]);
        scene.finger("verify-match", true);
        assert_eq!(scene.next(), Some(Verdict::Right));
        scene.end().unwrap();
    }

    #[test]
    fn stops_after_five_wrong_fingers_until_the_next_lock() {
        let wrong = Arc::default();
        let first = scene("wrong", &wrong, |_| {});
        first.asked.expect(&["claim", "start"]);
        for _ in 0..4 {
            first.finger("verify-no-match", true);
            assert_eq!(first.next(), Some(Verdict::Wrong));
            first.asked.expect(&["stop", "start"]);
        }
        first.finger("verify-no-match", true);
        assert_eq!(first.next(), Some(Verdict::Enough));
        first.asked.expect(&["stop", "release"]);
        first.finger("verify-match", true);
        wake(&first.fprintd, true);
        wake(&first.fprintd, false);
        first.asked.nothing_more();
        first.end().unwrap();
        // The same after a crash.
        let again = scene("wrong-again", &wrong, |_| {});
        again.asked.nothing_more();
        again.end().unwrap();
    }

    fn wake(from: &Connection, asleep: bool) {
        let path = "/org/freedesktop/login1";
        from.emit_signal(None::<&str>, path, LOGIND_MANAGER, "PrepareForSleep", &asleep).unwrap();
    }

    #[test]
    fn claims_the_reader_again_after_sleep() {
        let scene = scene("sleep", &Arc::default(), |_| {});
        scene.asked.expect(&["claim", "start"]);
        let logind = scene.daemon.connect();
        logind.request_name(LOGIND).unwrap();
        wake(&logind, true);
        scene.asked.expect(&["stop", "release"]);
        scene.finger("verify-match", true);
        scene.asked.nothing_more();
        wake(&logind, false);
        scene.asked.expect(&["claim", "start"]);
        // It may have missed that the computer went to sleep.
        wake(&logind, false);
        scene.asked.expect(&["stop", "release", "claim", "start"]);
        scene.finger("verify-match", true);
        assert_eq!(scene.next(), Some(Verdict::Right));
        scene.end().unwrap();
    }

    #[test]
    fn lets_go_of_the_reader_when_the_password_was_right() {
        let mut scene = scene("over", &Arc::default(), |_| {});
        scene.asked.expect(&["claim", "start"]);
        scene.turns = None;
        scene.asked.expect(&["stop", "release"]);
        scene.end().unwrap();
    }

    #[test]
    fn nothing_that_is_missing_or_breaks_opens() {
        let none =
            scene("none", &Arc::default(), |asked| asked.no_fingers.store(true, Ordering::Relaxed));
        none.finger("verify-match", true);
        none.asked.nothing_more();
        none.end().unwrap();

        let gone = scene("gone", &Arc::default(), |_| {});
        gone.asked.expect(&["claim", "start"]);
        gone.fprintd.close().unwrap();
        thread::sleep(PAUSE);
        assert_eq!(gone.said.try_iter().count(), 0);

        let mut dead = scene("dead", &Arc::default(), |_| {});
        dead.asked.expect(&["claim", "start"]);
        dead.daemon.stop();
        assert!(dead.end.join().unwrap().is_err());
        assert_eq!(dead.said.try_iter().count(), 0);

        // No fprintd at all.
        let daemon = Daemon::start("empty");
        let (turns, inbox) = mpsc::channel();
        let (bus, own) = (daemon.connect(), turns.clone());
        let end = thread::spawn(move || {
            follow(bus, own, &inbox, Arc::default(), &|verdict| panic!("{verdict:?}"))
        });
        thread::sleep(PAUSE * (TRIES + 2));
        drop(Finger(turns));
        end.join().unwrap().unwrap();
    }
}
