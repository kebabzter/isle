//! Do Not Disturb, through the interface of swaync. The island offers the same
//! one when it shows the notifications itself, see `notify`.

use anyhow::{Result, bail};
use zbus::{MatchRule, message::Type};

use super::{
    Tx,
    bus::{self, SESSION},
    watch,
};
use crate::state::Event;

pub const NAME: &str = "org.erikreider.swaync.cc";
pub const PATH: &str = "/org/erikreider/swaync/cc";

pub fn start(tx: Tx) {
    watch("do not disturb", move || follow(&tx));
}

fn follow(tx: &Tx) -> Result<()> {
    let news =
        MatchRule::builder().msg_type(Type::Signal).interface(NAME)?.member("SubscribeV2")?;
    let signals = SESSION.listen(vec![news.build(), bus::owner(NAME)?])?;
    tx.send(Event::Dnd(get()?))?;
    for message in signals.iter() {
        let member = message.header().member().map(|m| m.to_string());
        match member.as_deref() {
            // Notification count, DND, panel open, inhibited.
            Some("SubscribeV2") => {
                let (_, dnd, _, _): (u32, bool, bool, bool) = message.body().deserialize()?;
                tx.send(Event::Dnd(Some(dnd)))?;
            }
            _ => tx.send(Event::Dnd(get()?))?,
        }
    }
    bail!("the session bus closed")
}

/// The current state, or `None` while swaync is not running. Asking it
/// directly would make D-Bus start it.
fn get() -> Result<Option<bool>> {
    if !SESSION.has(NAME)? {
        return Ok(None);
    }
    let reply = SESSION.calls()?.call_method(Some(NAME), PATH, Some(NAME), "GetDnd", &())?;
    Ok(Some(reply.body().deserialize()?))
}

pub fn set(on: bool) -> Result<()> {
    SESSION.calls()?.call_method(Some(NAME), PATH, Some(NAME), "SetDnd", &on)?;
    Ok(())
}
