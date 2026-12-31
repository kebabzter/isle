use anyhow::{Result, bail};
use zbus::{
    MatchRule,
    blocking::{Connection, MessageIterator, Proxy},
    message::Type,
    zvariant::OwnedObjectPath,
};

use super::{Tx, watch};
use crate::state::{Event, Net};

const NAME: &str = "org.freedesktop.NetworkManager";
const PATH: &str = "/org/freedesktop/NetworkManager";

pub fn start(tx: Tx) {
    watch("network", move || {
        let result = follow(&tx);
        tx.send(Event::Net(None))?;
        result
    });
}

fn follow(tx: &Tx) -> Result<()> {
    let bus = Connection::system()?;
    // Only the manager itself: access points report strength all the time.
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(NAME)?
        .path(PATH)?
        .interface("org.freedesktop.DBus.Properties")?
        .member("PropertiesChanged")?
        .build();
    let changes = MessageIterator::for_match_rule(rule, &bus, Some(32))?;
    tx.send(Event::Net(Some(read(&bus)?)))?;
    for change in changes {
        change?;
        tx.send(Event::Net(Some(read(&bus)?)))?;
    }
    bail!("the system bus closed")
}

/// Read once and report, for fresh signal strength.
pub fn report(tx: &Tx) -> Result<()> {
    let net = read(&Connection::system()?)?;
    tx.send(Event::Net(Some(net)))?;
    Ok(())
}

fn read(bus: &Connection) -> Result<Net> {
    let proxy = |path: &OwnedObjectPath, interface: &str| -> Result<Proxy<'static>> {
        let builder = zbus::blocking::proxy::Builder::new(bus)
            .destination(NAME)?
            .path(path.clone())?
            .interface(interface.to_owned())?
            .cache_properties(zbus::proxy::CacheProperties::No);
        Ok(builder.build()?)
    };
    let manager = proxy(&OwnedObjectPath::try_from(PATH)?, NAME)?;
    let primary: OwnedObjectPath = manager.get_property("PrimaryConnection")?;
    if primary.as_str() == "/" {
        return Ok(Net::Offline);
    }
    let active = proxy(&primary, "org.freedesktop.NetworkManager.Connection.Active")?;
    let kind: String = active.get_property("Type")?;
    Ok(match kind.as_str() {
        "802-3-ethernet" => Net::Wired,
        "802-11-wireless" => {
            let path: OwnedObjectPath = active.get_property("SpecificObject")?;
            let point = proxy(&path, "org.freedesktop.NetworkManager.AccessPoint")?;
            let ssid: Vec<u8> = point.get_property("Ssid")?;
            Net::Wifi {
                ssid: String::from_utf8_lossy(&ssid).into_owned(),
                strength: point.get_property("Strength")?,
            }
        }
        _ => Net::Other(active.get_property("Id")?),
    })
}
