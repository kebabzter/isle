use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use zbus::{
    MatchRule,
    blocking::{Connection, MessageIterator, Proxy, fdo::DBusProxy},
    message::Type,
    zvariant::{ObjectPath, OwnedValue, Value},
};

use super::{Tx, call_bus, watch};
use crate::state::{Event, Player};

const PREFIX: &str = "org.mpris.MediaPlayer2.";
const PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";

pub fn start(tx: Tx, players: Vec<String>) {
    watch("player", move || follow(&tx, &players));
}

fn follow(tx: &Tx, players: &[String]) -> Result<()> {
    let bus = Connection::session()?;
    let dbus = DBusProxy::new(&bus)?;
    // Replies to calls must not have to queue behind signals, or waiting for
    // one blocks forever once the queue is full.
    let calls = call_bus()?;
    // Playback changes and seeks of any player, and players coming and going.
    let signals = MatchRule::builder().msg_type(Type::Signal).path(PATH)?.build();
    let names = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender("org.freedesktop.DBus")?
        .member("NameOwnerChanged")?
        .arg0ns("org.mpris.MediaPlayer2")?
        .build();
    dbus.add_match_rule(names)?;
    let mut sent = None;
    // The iterator adds the first rule. Both kinds arrive on this connection.
    dbus.add_match_rule(signals)?;
    let messages = MessageIterator::from(bus);
    let mut report = |force: bool| -> Result<()> {
        let player = current(&calls, players)?.and_then(|name| read(&calls, &name).ok());
        if force || player != sent {
            tx.send(Event::Player(player.clone()))?;
            sent = player;
        }
        Ok(())
    };
    report(true)?;
    for message in messages {
        let message = message?;
        let header = message.header();
        let ours = header.path().is_some_and(|p| p.as_str() == PATH)
            || header.member().is_some_and(|m| m.as_str() == "NameOwnerChanged");
        if message.message_type() == Type::Signal && ours {
            report(false)?;
        }
    }
    bail!("the session bus closed")
}

/// The configured player to show: one that is playing, or else any.
fn current(bus: &Connection, players: &[String]) -> Result<Option<String>> {
    let names = DBusProxy::new(bus)?.list_names()?;
    let running: Vec<String> = players
        .iter()
        .flat_map(|p| {
            names.iter().map(|n| n.as_str()).filter(move |n| is_player(n, p)).map(str::to_owned)
        })
        .collect();
    let playing = running.iter().find(|n| {
        proxy(bus, n)
            .and_then(|p| Ok(p.get_property::<String>("PlaybackStatus")?))
            .is_ok_and(|s| s == "Playing")
    });
    Ok(playing.or(running.first()).cloned())
}

/// Players append `.instance` and an id when they run more than once.
fn is_player(bus_name: &str, player: &str) -> bool {
    bus_name
        .strip_prefix(PREFIX)
        .and_then(|n| n.strip_prefix(player))
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

fn proxy(bus: &Connection, name: &str) -> Result<Proxy<'static>> {
    let builder = zbus::blocking::proxy::Builder::new(bus)
        .destination(name.to_owned())?
        .path(PATH)?
        .interface(PLAYER)?
        // Position changes without a signal, so a cache would go stale.
        .cache_properties(zbus::proxy::CacheProperties::No);
    Ok(builder.build()?)
}

fn read(bus: &Connection, name: &str) -> Result<Player> {
    let proxy = proxy(bus, name)?;
    let metadata: HashMap<String, OwnedValue> = proxy.get_property("Metadata")?;
    let status: String = proxy.get_property("PlaybackStatus")?;
    // Not every player reports a position.
    let position = proxy.get_property::<i64>("Position").unwrap_or(0);
    Ok(player(&metadata, &status, position, Instant::now()))
}

fn player(meta: &HashMap<String, OwnedValue>, status: &str, position: i64, now: Instant) -> Player {
    let text = |key: &str| meta.get(key).map(|v| join(v)).unwrap_or_default();
    // The spec says signed, Spotify sends unsigned.
    let length = meta.get("mpris:length").and_then(|v| match &**v {
        Value::I64(n) => u64::try_from(*n).ok(),
        Value::U64(n) => Some(*n),
        _ => None,
    });
    Player {
        id: text("mpris:trackid"),
        title: text("xesam:title"),
        artist: text("xesam:artist"),
        album: text("xesam:album"),
        playing: status == "Playing",
        length: Duration::from_micros(length.unwrap_or(0)),
        position: Duration::from_micros(position.max(0) as u64),
        since: now,
    }
}

/// A string or object path, or a list of strings joined with commas.
fn join(value: &Value) -> String {
    match value {
        Value::Str(s) => s.to_string(),
        Value::ObjectPath(p) => p.to_string(),
        Value::Array(items) => {
            items.iter().map(join).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ")
        }
        Value::Value(inner) => join(inner),
        _ => String::new(),
    }
}

/// Call a method such as `PlayPause` on the current player.
pub fn call(players: &[String], method: &str) -> Result<()> {
    with_player(players, |player| Ok(player.call_noreply(method, &())?))
}

/// Jump to a position in the track with this id. Players ignore this if they
/// have moved on to another track.
pub fn seek(players: &[String], id: &str, to: Duration) -> Result<()> {
    let id = ObjectPath::try_from(id).context("the player cannot seek")?;
    let to = i64::try_from(to.as_micros())?;
    with_player(players, |player| Ok(player.call_noreply("SetPosition", &(&id, to))?))
}

fn with_player(players: &[String], run: impl FnOnce(&Proxy) -> Result<()>) -> Result<()> {
    let bus = call_bus()?;
    let name = current(&bus, players)?.context("no player is running")?;
    run(&proxy(&bus, &name)?)?;
    // Leave only once the message is out.
    bus.graceful_shutdown();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_player_names() {
        assert!(is_player("org.mpris.MediaPlayer2.spotify", "spotify"));
        assert!(is_player("org.mpris.MediaPlayer2.spotify.instance42", "spotify"));
        assert!(!is_player("org.mpris.MediaPlayer2.spotifyd", "spotify"));
        assert!(!is_player("org.mpris.MediaPlayer2.firefox.instance_1_87", "spotify"));
    }

    #[test]
    fn reads_metadata_with_either_length_type() {
        let value = |v: Value| v.try_to_owned().unwrap();
        for length in [Value::U64(212_000_000), Value::I64(212_000_000)] {
            let meta = HashMap::from([
                ("xesam:title".to_owned(), value("Resonance".into())),
                ("xesam:artist".to_owned(), value(vec!["HOME", "Другарят"].into())),
                ("mpris:length".to_owned(), value(length)),
                ("mpris:trackid".to_owned(), value(ObjectPath::try_from("/t/1").unwrap().into())),
            ]);
            let p = player(&meta, "Playing", 83_000_000, Instant::now());
            assert_eq!((p.title.as_str(), p.artist.as_str()), ("Resonance", "HOME, Другарят"));
            assert_eq!((p.length.as_secs(), p.position.as_secs()), (212, 83));
            assert!(p.playing && p.album.is_empty() && p.id == "/t/1");
        }
    }

    #[test]
    fn empty_metadata_is_harmless() {
        let p = player(&HashMap::new(), "Stopped", -5, Instant::now());
        assert!(p.title.is_empty() && !p.playing && p.position.is_zero());
    }
}
