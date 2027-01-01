//! Paired Bluetooth devices, from BlueZ.

use std::{collections::HashMap, time::Duration};

use anyhow::{Context, Result, bail};
use zbus::{
    MatchRule,
    blocking::{Connection, Proxy, proxy::Builder},
    message::Type,
    proxy::{CacheProperties, MethodFlags},
    zvariant::{ObjectPath, OwnedObjectPath, OwnedValue},
};

use super::{
    Tx,
    bus::{self, SYSTEM},
    watch,
};
use crate::state::{Device, Event};

const NAME: &str = "org.bluez";
/// Where all of its adapters and devices are.
const DEVICES: &str = "/org/bluez";
const MANAGER: &str = "org.freedesktop.DBus.ObjectManager";
const DEVICE: &str = "org.bluez.Device1";
const BATTERY: &str = "org.bluez.Battery1";
/// More would not fit below the rest of the slide.
const MOST: usize = 4;
/// Headphones that are off let you wait.
const PATIENCE: Duration = Duration::from_secs(40);

type Properties = HashMap<String, OwnedValue>;
type Objects = HashMap<OwnedObjectPath, HashMap<String, Properties>>;

pub fn start(tx: Tx) {
    watch("bluetooth", move || {
        let result = follow(&tx);
        tx.send(Event::Devices(Vec::new()))?;
        result
    });
}

fn follow(tx: &Tx) -> Result<()> {
    let signal = || MatchRule::builder().msg_type(Type::Signal);
    let manager = signal().sender(NAME)?.path("/")?.interface(MANAGER)?.build();
    let devices = signal().sender(NAME)?.path_namespace(DEVICES)?.build();
    let signals = SYSTEM.listen(vec![manager, devices, bus::owner(NAME)?])?;
    if SYSTEM.has(NAME)? {
        tx.send(Event::Devices(read(&SYSTEM.calls()?)?))?;
    }
    for message in signals.iter() {
        if message.header().member().is_some_and(|m| m.as_str() == "NameOwnerChanged") {
            // A crash is not announced by BlueZ itself.
            if !bus::came(&message) {
                tx.send(Event::Devices(Vec::new()))?;
            }
        } else if matters(&message) {
            tx.send(Event::Devices(read(&SYSTEM.calls()?)?))?;
        }
    }
    bail!("the system bus closed")
}

/// A search for new devices makes BlueZ report signal strengths all the time.
fn matters(message: &zbus::Message) -> bool {
    let header = message.header();
    let body = message.body();
    if header.member().is_none_or(|m| m.as_str() != "PropertiesChanged") {
        // Devices that come and go. Other programs have some as well.
        return body.deserialize_unchecked::<ObjectPath>().is_ok_and(|p| p.starts_with(DEVICES));
    }
    let Ok((_, changed, gone)) = body.deserialize::<(String, Properties, Vec<String>)>() else {
        return false;
    };
    let shown = ["Connected", "Paired", "Alias", "Percentage"];
    changed.keys().chain(&gone).any(|name| shown.contains(&name.as_str()))
}

fn proxy<'a>(bus: &Connection, path: &'a str, interface: &'a str) -> Result<Proxy<'a>> {
    let builder = Builder::new(bus).destination(NAME)?.path(path)?.interface(interface)?;
    Ok(builder.cache_properties(CacheProperties::No).build()?)
}

fn read(bus: &Connection) -> Result<Vec<Device>> {
    let manager = proxy(bus, "/", MANAGER)?;
    // Do not bring it back while someone stops it.
    let flags = MethodFlags::NoAutoStart.into();
    let objects: Option<Objects> = manager.call_with_flags("GetManagedObjects", flags, &())?;
    Ok(devices(&objects.context("no answer")?))
}

/// The paired ones by name. If there are too many, connected ones come first.
fn devices(objects: &Objects) -> Vec<Device> {
    let convert = |(path, parts): (&OwnedObjectPath, &HashMap<String, Properties>)| {
        let device = parts.get(DEVICE)?;
        let is = |name: &str| device.get(name).is_some_and(|v| bool::try_from(v).unwrap_or(false));
        let text = |name: &str| device.get(name).and_then(|v| <&str>::try_from(v).ok());
        let battery = parts.get(BATTERY).and_then(|b| u8::try_from(b.get("Percentage")?).ok());
        is("Paired").then(|| Device {
            path: path.to_string(),
            name: text("Alias").or(text("Address")).unwrap_or_default().to_owned(),
            battery,
            connected: is("Connected"),
            busy: false,
        })
    };
    let mut found: Vec<Device> = objects.iter().filter_map(convert).collect();
    let by_name = |d: &Device| (d.name.to_lowercase(), d.path.clone());
    found.sort_by_cached_key(|d| (!d.connected, by_name(d)));
    found.truncate(MOST);
    found.sort_by_cached_key(by_name);
    found
}

/// Connect to a device, or let go of it. This can take a while.
pub fn connect(device: &Device, on: bool) -> Result<()> {
    let bus = zbus::blocking::connection::Builder::system()?.method_timeout(PATIENCE).build()?;
    let path = device.path.as_str();
    let done = (|| {
        if on {
            let adapter = path.rsplit_once('/').context("no adapter")?.0;
            let adapter = proxy(&bus, adapter, "org.bluez.Adapter1")?;
            if !adapter.get_property::<bool>("Powered")? {
                adapter.set_property("Powered", true)?;
            }
        }
        let method = if on { "Connect" } else { "Disconnect" };
        proxy(&bus, path, DEVICE)?.call::<_, _, ()>(method, &())?;
        anyhow::Ok(())
    })();
    done.map_err(|e| {
        eprintln!("isle: bluetooth: {e:#}");
        let what = if on { "cannot connect to" } else { "cannot disconnect" };
        anyhow::anyhow!("{what} {}", device.name)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_paired_devices() {
        let value = |v: zbus::zvariant::Value| OwnedValue::try_from(v).unwrap();
        let device = |name: &str, paired: bool, connected: bool, battery: Option<u8>| {
            let device = HashMap::from([
                ("Alias".to_owned(), value(name.into())),
                ("Paired".to_owned(), value(paired.into())),
                ("Connected".to_owned(), value(connected.into())),
            ]);
            let mut parts = HashMap::from([(DEVICE.to_owned(), device)]);
            if let Some(percent) = battery {
                let battery = HashMap::from([("Percentage".to_owned(), value(percent.into()))]);
                parts.insert(BATTERY.to_owned(), battery);
            }
            let path = format!("/org/bluez/hci0/dev_{}", name.replace(' ', "_"));
            (OwnedObjectPath::try_from(path).unwrap(), parts)
        };
        let mut all: Objects = ["b", "a", "d", "c"].map(|n| device(n, true, false, None)).into();
        all.extend([
            device("Z phones", true, true, Some(80)),
            device("stranger", false, false, None),
        ]);
        let found = devices(&all);
        let names: Vec<_> = found.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, ["a", "b", "c", "Z phones"]);
        assert_eq!((found[3].battery, found[3].connected), (Some(80), true));
        assert_eq!(found[3].path, "/org/bluez/hci0/dev_Z_phones");
    }

    #[test]
    fn looks_again_only_for_what_it_shows() {
        let gone = |path: &str| {
            let args = (ObjectPath::try_from(path).unwrap(), vec![DEVICE]);
            let signal = zbus::Message::signal("/", MANAGER, "InterfacesRemoved").unwrap();
            matters(&signal.build(&args).unwrap())
        };
        assert!(gone("/org/bluez/hci0/dev_1"));
        assert!(!gone("/net/connman/iwd/0"), "one of another program");
        let changed = |name: &str| {
            let changed = HashMap::from([(name, zbus::zvariant::Value::from(true))]);
            let interface = "org.freedesktop.DBus.Properties";
            let signal = zbus::Message::signal("/org/bluez/hci0", interface, "PropertiesChanged");
            matters(&signal.unwrap().build(&(DEVICE, changed, Vec::<&str>::new())).unwrap())
        };
        assert!(changed("Connected") && !changed("RSSI"));
    }
}
