//! Calendars from Evolution Data Server, which keeps them in step with the
//! accounts that GNOME has, such as Google.

use std::{
    collections::HashMap,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use jiff::{ToSpan, ZonedDateTime, tz::TimeZone};
use zbus::{
    MatchRule,
    blocking::{Connection, MessageIterator, connection, fdo::DBusProxy},
    message::Type,
    zvariant::{OwnedObjectPath, OwnedValue},
};

use super::{Tx, watch};
use crate::{
    ical::{self, Appointment},
    render::Rgb,
    state::Event,
};

const SOURCES: &str = "org.gnome.evolution.dataserver.Sources5";
const MANAGER: &str = "/org/gnome/evolution/dataserver/SourceManager";
const SOURCE: &str = "org.gnome.evolution.dataserver.Source";
const FACTORY: &str = "org.gnome.evolution.dataserver.Calendar8";
const FACTORY_PATH: &str = "/org/gnome/evolution/dataserver/CalendarFactory";
const CALENDAR: &str = "org.gnome.evolution.dataserver.Calendar";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
/// Starting it takes a moment.
const PATIENCE: Duration = Duration::from_secs(30);
/// Changes come in bursts. Wait until it is quiet for this long.
const QUIET: Duration = Duration::from_millis(300);
/// But not for longer than this.
const ENOUGH: Duration = Duration::from_secs(3);

type Properties = HashMap<String, OwnedValue>;
type Objects = HashMap<OwnedObjectPath, HashMap<String, Properties>>;
/// Where a calendar that is open can be reached: a path and a name.
type Open = HashMap<String, (String, String)>;

pub fn start(tx: Tx) {
    // If the service crashes, what it said before still holds.
    watch("calendar", move || follow(&tx));
}

fn follow(tx: &Tx) -> Result<()> {
    // It closes the calendars once this connection is gone.
    let calls = connection::Builder::session()?.method_timeout(PATIENCE).build()?;
    let names = DBusProxy::new(&calls)?;
    let has = |name| -> Result<bool> {
        let there =
            |names: Vec<zbus::names::OwnedBusName>| names.iter().any(|n| n.as_str() == name);
        Ok(there(names.list_activatable_names()?) || there(names.list_names()?))
    };
    if !has(SOURCES)? || !has(FACTORY)? {
        // Not installed, and nothing to say about that.
        loop {
            thread::park();
        }
    }

    let bus = Connection::session()?;
    let changes = listen(&bus)?;
    let result = report(tx, &calls, &changes);
    // Lets go of the thread that listens.
    let _ = bus.close();
    result
}

fn report(tx: &Tx, calls: &Connection, changes: &mpsc::Receiver<()>) -> Result<()> {
    let (mut open, mut sent) = (Open::new(), None);
    loop {
        let all = read(calls, &mut open)?;
        if sent.as_ref() != Some(&all) {
            tx.send(Event::Agenda(all.clone()))?;
            sent = Some(all);
        }
        changes.recv().context("the session bus closed")?;
        let first = Instant::now();
        while first.elapsed() < ENOUGH && changes.recv_timeout(QUIET).is_ok() {}
    }
}

/// Tell whenever calendars come, go or change.
fn listen(bus: &Connection) -> Result<mpsc::Receiver<()>> {
    let signal = || MatchRule::builder().msg_type(Type::Signal);
    let dbus = DBusProxy::new(bus)?;
    dbus.add_match_rule(
        signal().interface(PROPERTIES)?.member("PropertiesChanged")?.arg(0, CALENDAR)?.build(),
    )?;
    dbus.add_match_rule(
        signal()
            .sender("org.freedesktop.DBus")?
            .member("NameOwnerChanged")?
            .arg0ns("org.gnome.evolution.dataserver")?
            .build(),
    )?;
    // The iterator adds the last rule. All of them arrive on this connection.
    let sources = signal().sender(SOURCES)?.path_namespace(MANAGER)?.build();
    dbus.add_match_rule(sources)?;
    let messages = MessageIterator::from(bus.clone());
    let (tell, changes) = mpsc::channel();
    thread::Builder::new().name("calendar changes".into()).spawn(move || {
        for message in messages {
            let Ok(message) = message else { break };
            if matters(&message) && tell.send(()).is_err() {
                break;
            }
        }
    })?;
    Ok(changes)
}

/// Each time it looks for news, it also tells how that is going.
fn matters(message: &zbus::Message) -> bool {
    if message.message_type() != Type::Signal {
        return false;
    }
    match message.header().member().map(|m| m.as_str()) {
        Some("InterfacesAdded" | "InterfacesRemoved" | "NameOwnerChanged") => true,
        Some("PropertiesChanged") => {
            let body = message.body();
            let changed = body.deserialize::<(String, Properties, Vec<String>)>();
            changed.is_ok_and(|(_, changed, gone)| {
                changed.keys().chain(&gone).any(|name| name == "Revision" || name == "Data")
            })
        }
        _ => false,
    }
}

/// What all calendars have from last year to the year after next.
fn read(bus: &Connection, open: &mut Open) -> Result<Vec<Appointment>> {
    let manager = Some("org.freedesktop.DBus.ObjectManager");
    let reply = bus.call_method(Some(SOURCES), MANAGER, manager, "GetManagedObjects", &())?;
    let mut shown = shown(&reply.body().deserialize()?);
    shown.sort_by(|a, b| a.0.cmp(&b.0));
    open.retain(|uid, (path, name)| {
        let keep = shown.iter().any(|(u, _)| u == uid);
        if !keep {
            let _ = bus.call_method(Some(&**name), &**path, Some(CALENDAR), "Close", &());
        }
        keep
    });

    let (today, here) = (ZonedDateTime::now().date(), TimeZone::system());
    let from = today.first_of_year().saturating_sub(1.year());
    let until = today.last_of_year().saturating_add(2.years());
    let edge = |day: jiff::civil::Date| day.strftime("(make-time \"%Y%m%dT000000Z\")").to_string();
    let query =
        format!("(occur-in-time-range? {} {})", edge(from), edge(until.saturating_add(1.day())),);
    let mut all = Vec::new();
    for (uid, color) in shown {
        let (path, name) = match open.get(&uid) {
            Some(there) => there.clone(),
            None => match open_calendar(bus, &uid) {
                Ok(there) => open.entry(uid).or_insert(there).clone(),
                // One that does not work must not take the others with it.
                Err(e) => {
                    eprintln!("isle: calendar {uid}: {e:#}");
                    continue;
                }
            },
        };
        let reply =
            bus.call_method(Some(&*name), &*path, Some(CALENDAR), "GetObjectList", &(&query,))?;
        let texts: Vec<String> = reply.body().deserialize()?;
        all.extend(ical::read(&texts, color, (from, until), &here));
    }
    Ok(all)
}

fn open_calendar(bus: &Connection, uid: &str) -> Result<(String, String)> {
    let factory = "org.gnome.evolution.dataserver.CalendarFactory";
    let reply =
        bus.call_method(Some(FACTORY), FACTORY_PATH, Some(factory), "OpenCalendar", &(uid,))?;
    let (path, name): (String, String) = reply.body().deserialize()?;
    bus.call_method(Some(&*name), &*path, Some(CALENDAR), "Open", &())?;
    Ok((path, name))
}

/// The calendars that are switched on, with their colours.
fn shown(objects: &Objects) -> Vec<(String, Rgb)> {
    let text = |source: &Properties, name: &str| -> Option<String> {
        source.get(name).and_then(|v| v.downcast_ref::<String>().ok())
    };
    let sources: HashMap<String, String> = objects
        .values()
        .filter_map(|o| o.get(SOURCE))
        .filter_map(|source| Some((text(source, "UID")?, text(source, "Data")?)))
        .collect();
    let on = |data: &str, section| setting(data, section, "Enabled") != Some("false");
    let mut found = Vec::new();
    for (uid, data) in &sources {
        let selected = setting(data, "Calendar", "Selected") != Some("false");
        let calendar = setting(data, "Calendar", "BackendName").is_some();
        // Or the whole account is switched off.
        let parent = setting(data, "Data Source", "Parent").and_then(|uid| sources.get(uid));
        if calendar
            && selected
            && on(data, "Data Source")
            && parent.is_none_or(|data| on(data, "Data Source"))
        {
            let color = setting(data, "Calendar", "Color").and_then(Rgb::parse);
            found.push((uid.clone(), color.unwrap_or_default()));
        }
    }
    found
}

/// A value in a file with sections.
fn setting<'a>(data: &'a str, section: &str, key: &str) -> Option<&'a str> {
    let named =
        |line: &&str| line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) == Some(section);
    data.lines()
        .map(str::trim)
        .skip_while(|line| !named(line))
        .skip(1)
        .take_while(|line| !line.starts_with('['))
        .find_map(|line| line.split_once('=').filter(|(k, _)| k.trim() == key))
        .map(|(_, value)| value.trim())
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::Value;

    #[test]
    fn shows_calendars_that_are_switched_on() {
        let account =
            "[Data Source]\nDisplayName=me\nEnabled=ON\n\n[Collection]\nBackendName=google\n";
        let calendar = "[Data Source]\nDisplayName=uni\nEnabled=ON\nParent=account\n\n\
                        [Offline]\nStaySynchronized=true\n\n\
                        [Calendar]\nBackendName=caldav\nColor=#16a765\nSelected=PICK\n";
        let objects = |account: &str, calendar: &str| -> Objects {
            let source = |uid: &str, data: &str| {
                let value = |v: &str| OwnedValue::try_from(Value::from(v.to_owned())).unwrap();
                let source = [("UID".into(), value(uid)), ("Data".into(), value(data))].into();
                let path = OwnedObjectPath::try_from(format!("/{uid}")).unwrap();
                (path, HashMap::from([(SOURCE.to_owned(), source)]))
            };
            [source("account", account), source("uni", calendar)].into()
        };
        let list = |account_on: &str, on: &str, pick: &str| {
            let calendar = calendar.replace("ON", on).replace("PICK", pick);
            shown(&objects(&account.replace("ON", account_on), &calendar))
        };
        let uni = vec![("uni".to_owned(), Rgb(0x16, 0xa7, 0x65))];
        assert_eq!(list("true", "true", "true"), uni);
        assert_eq!(list("true", "true", "false"), []);
        assert_eq!(list("true", "false", "true"), []);
        assert_eq!(list("false", "true", "true"), []);
    }
}
