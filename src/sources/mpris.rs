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

use super::{Players, Tx, call_bus, names, watch};
use crate::state::{Event, Player};

const PREFIX: &str = "org.mpris.MediaPlayer2.";
const PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";

pub fn start(tx: Tx, players: Players) {
    watch("player", move || follow(&tx, &players));
}

/// Say what plays now.
pub fn report(tx: &Tx, players: &[String]) -> Result<()> {
    Ok(tx.send(Event::Player(loaded(current(&call_bus()?, players)?)))?)
}

/// An app that has only just started has nothing to show.
fn loaded(player: Option<(String, Player)>) -> Option<Player> {
    player.map(|(_, player)| player).filter(|p| p.playing || !p.title.is_empty())
}

fn follow(tx: &Tx, players: &Players) -> Result<()> {
    let bus = Connection::session()?;
    let dbus = DBusProxy::new(&bus)?;
    // Replies to calls must not have to queue behind signals, or waiting for
    // one blocks forever once the queue is full.
    let calls = call_bus()?;
    // Playback changes and seeks of any player, and players coming and going.
    let signals = MatchRule::builder().msg_type(Type::Signal).path(PATH)?.build();
    let owners = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender("org.freedesktop.DBus")?
        .member("NameOwnerChanged")?
        .arg0ns("org.mpris.MediaPlayer2")?
        .build();
    dbus.add_match_rule(owners)?;
    let mut sent = None;
    // The iterator adds the first rule. Both kinds arrive on this connection.
    dbus.add_match_rule(signals)?;
    let messages = MessageIterator::from(bus);
    let mut report = |force: bool| -> Result<()> {
        let player = loaded(current(&calls, &names(players))?);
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

/// The configured player to show, and its name on the bus.
fn current(bus: &Connection, players: &[String]) -> Result<Option<(String, Player)>> {
    let names = DBusProxy::new(bus)?.list_names()?;
    let names: Vec<&str> = names.iter().map(|n| n.as_str()).collect();
    let all = if players.is_empty() { every(&names) } else { Vec::new() };
    let mut running: Vec<(String, Player)> = players
        .iter()
        .chain(&all)
        .flat_map(|p| {
            names.iter().filter(move |n| is_player(n, p)).filter_map(|n| {
                Some((n.to_string(), Player { app: p.clone(), ..read(bus, n).ok()? }))
            })
        })
        .collect();
    let at = pick(running.iter().map(|(_, player)| player));
    Ok((!running.is_empty()).then(|| running.swap_remove(at)))
}

/// All players that run, by name. `playerctld` only repeats what others say.
fn every(names: &[&str]) -> Vec<String> {
    let name = |n: &&str| Some(n.strip_prefix(PREFIX)?.split('.').next()?.to_owned());
    let mut all: Vec<String> = names.iter().filter_map(name).collect();
    all.sort_unstable();
    all.dedup();
    all.retain(|n| n != "playerctld");
    all
}

/// Which of them to show: one that is playing, or else the first.
fn pick<'a>(players: impl Iterator<Item = &'a Player> + Clone) -> usize {
    let Some(playing) = players.clone().find(|p| p.playing) else { return 0 };
    // Two apps for the same account show the same song, one of them a little
    // late. Going back and forth between them would look like news.
    let same = |p: &Player| !p.title.is_empty() && p.title == playing.title;
    players.clone().position(|p| p.playing || same(p)).unwrap_or(0)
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
        app: String::new(),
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
    let (name, _) = current(&bus, players)?.context("no player is running")?;
    run(&proxy(&bus, &name)?)?;
    // Leave only once the message is out.
    bus.graceful_shutdown();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_every_player_once() {
        let names = [
            ":1.5",
            "org.mpris.MediaPlayer2.vlc",
            "org.mpris.MediaPlayer2.playerctld",
            "org.mpris.MediaPlayer2.firefox.instance_1_87",
            "org.mpris.MediaPlayer2.firefox.instance_1_99",
            "org.freedesktop.DBus",
        ];
        assert_eq!(every(&names), ["firefox", "vlc"]);
    }

    #[test]
    fn recognises_player_names() {
        assert!(is_player("org.mpris.MediaPlayer2.spotify", "spotify"));
        assert!(is_player("org.mpris.MediaPlayer2.spotify.instance42", "spotify"));
        assert!(!is_player("org.mpris.MediaPlayer2.spotifyd", "spotify"));
        assert!(!is_player("org.mpris.MediaPlayer2.spotifast", "spotify"));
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
    fn stays_with_the_first_of_two_that_show_the_same() {
        let p = |title: &str, playing| {
            let p = player(&HashMap::new(), "Stopped", 0, Instant::now());
            Player { title: title.into(), playing, ..p }
        };
        let at = |a: (&str, bool), b: (&str, bool)| pick([p(a.0, a.1), p(b.0, b.1)].iter());
        assert_eq!(at(("one", true), ("one", true)), 0);
        assert_eq!(at(("one", false), ("one", true)), 0, "the second one is late");
        assert_eq!(at(("one", false), ("two", true)), 1);
        assert_eq!(at(("", false), ("", true)), 1);
        assert_eq!(at(("one", false), ("two", false)), 0);
        assert_eq!(pick([].iter()), 0);
    }

    #[test]
    fn empty_metadata_is_harmless() {
        let p = player(&HashMap::new(), "Stopped", -5, Instant::now());
        assert!(p.title.is_empty() && !p.playing && p.position.is_zero());
    }
}
