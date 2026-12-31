//! Do Not Disturb, through the interface of swaync. The island offers the same
//! one when it shows the notifications itself, see `notify`.

use anyhow::{Result, bail};
use zbus::{
    MatchRule,
    blocking::{Connection, MessageIterator, fdo::DBusProxy},
    message::Type,
    names::BusName,
};

use super::{Tx, call_bus, watch};
use crate::state::Event;

pub const NAME: &str = "org.erikreider.swaync.cc";
pub const PATH: &str = "/org/erikreider/swaync/cc";

pub fn start(tx: Tx) {
    watch("do not disturb", move || follow(&tx));
}

fn follow(tx: &Tx) -> Result<()> {
    let bus = Connection::session()?;
    let dbus = DBusProxy::new(&bus)?;
    let signal = || MatchRule::builder().msg_type(Type::Signal);
    dbus.add_match_rule(signal().interface(NAME)?.member("SubscribeV2")?.build())?;
    let owner = signal().sender("org.freedesktop.DBus")?.member("NameOwnerChanged")?;
    dbus.add_match_rule(owner.arg(0, NAME)?.build())?;
    let messages = MessageIterator::from(bus.clone());
    tx.send(Event::Dnd(get(&bus)?))?;
    for message in messages {
        let message = message?;
        let member = message.header().member().map(|m| m.to_string());
        match member.as_deref() {
            // Notification count, DND, panel open, inhibited.
            Some("SubscribeV2") => {
                let (_, dnd, _, _): (u32, bool, bool, bool) = message.body().deserialize()?;
                tx.send(Event::Dnd(Some(dnd)))?;
            }
            Some("NameOwnerChanged") => tx.send(Event::Dnd(get(&bus)?))?,
            _ => {}
        }
    }
    bail!("the session bus closed")
}

/// The current state, or `None` while swaync is not running. Asking it
/// directly would make D-Bus start it.
fn get(bus: &Connection) -> Result<Option<bool>> {
    if !DBusProxy::new(bus)?.name_has_owner(BusName::try_from(NAME)?)? {
        return Ok(None);
    }
    let reply = bus.call_method(Some(NAME), PATH, Some(NAME), "GetDnd", &())?;
    Ok(Some(reply.body().deserialize()?))
}

pub fn set(on: bool) -> Result<()> {
    let bus = call_bus()?;
    bus.call_method(Some(NAME), PATH, Some(NAME), "SetDnd", &on)?;
    Ok(())
}
