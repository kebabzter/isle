//! How the computer is connected. NetworkManager tells it, and where there is
//! none, the kernel does.

use std::{
    collections::HashMap,
    fs,
    os::fd::{AsFd, OwnedFd},
    path::Path,
    sync::mpsc::RecvTimeoutError,
    thread,
    time::Duration,
};

use anyhow::{Context, Result, bail};
use rustix::{
    event::{PollFd, PollFlags, poll},
    io::{Errno, read, retry_on_intr, write},
    pipe::{PipeFlags, pipe_with},
};
use zbus::{
    MatchRule,
    blocking::{Connection, Proxy, proxy::Builder},
    message::Type,
    proxy::{CacheProperties, MethodFlags},
    zvariant::{ObjectPath, OwnedObjectPath, OwnedValue},
};

use super::{
    Tx,
    bus::{self, Bus, SYSTEM},
    kernel_news, watch,
};
use crate::state::{Event, Net};

const NAME: &str = "org.freedesktop.NetworkManager";
const PATH: &str = "/org/freedesktop/NetworkManager";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
/// NetworkManager goes away for a moment when it gets an update.
const GRACE: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 5 });

const IWD: &str = "net.connman.iwd";
const STATION: &str = "net.connman.iwd.Station";
/// What can change the way out: a cable or a radio, an address, and a route.
const GROUPS: i32 = libc::RTMGRP_LINK
    | libc::RTMGRP_IPV4_IFADDR
    | libc::RTMGRP_IPV4_ROUTE
    | libc::RTMGRP_IPV6_ROUTE;
/// One change brings others with it.
const SETTLE: Duration = Duration::from_millis(200);

type Objects = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>>;

pub fn start(tx: Tx) {
    watch("network", move || {
        let result = follow(&tx, &SYSTEM, Path::new("/"));
        tx.send(Event::Net(None))?;
        result
    });
}

/// Read once and report, for fresh signal strength.
pub fn report(tx: &Tx) -> Result<()> {
    let net = match SYSTEM.has(NAME)? {
        true => managed(&SYSTEM.calls()?)?,
        false => unmanaged(&SYSTEM, Path::new("/")),
    };
    tx.send(Event::Net(Some(net)))?;
    Ok(())
}

/// The files of the kernel are below `root`.
fn follow(tx: &Tx, bus: &Bus, root: &Path) -> Result<()> {
    loop {
        follow_manager(tx, bus)?;
        follow_kernel(tx, bus, root)?;
    }
}

/// Until NetworkManager is gone, if it is there at all.
fn follow_manager(tx: &Tx, bus: &Bus) -> Result<()> {
    // Only the manager itself: access points report strength all the time.
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(NAME)?
        .path(PATH)?
        .interface(PROPERTIES)?
        .member("PropertiesChanged")?
        .build();
    let changes = bus.listen(vec![rule, bus::owner(NAME)?])?;
    let mut there = bus.has(NAME)?;
    while there {
        match managed(&bus.calls()?) {
            Ok(net) => tx.send(Event::Net(Some(net)))?,
            Err(e) if bus.has(NAME)? => return Err(e),
            // It is on its way out, and the next signal says so.
            Err(_) => {}
        }
        changes.recv().context("the system bus closed")?;
        there = bus.has(NAME)?;
        while !there {
            match changes.recv_timeout(GRACE) {
                Ok(_) => there = bus.has(NAME)?,
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => bail!("the system bus closed"),
            }
        }
    }
    Ok(())
}

/// Until NetworkManager is there.
fn follow_kernel(tx: &Tx, bus: &Bus, root: &Path) -> Result<()> {
    let routes = kernel_news(None, GROUPS as u32)?;
    // So that it can wait for the bus and the kernel at once.
    let (bell, ring) = pipe_with(PipeFlags::CLOEXEC | PipeFlags::NONBLOCK)?;
    let station = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(IWD)?
        .interface(PROPERTIES)?
        .member("PropertiesChanged")?
        .arg(0, STATION)?
        .build();
    let _ear = bus.hear(vec![bus::owner(NAME)?, bus::owner(IWD)?, station], move |_| {
        // If it is full, it has rung already.
        let _ = write(&ring, &[0]);
    })?;
    let mut sent = None;
    while !bus.has(NAME)? {
        let net = unmanaged(bus, root);
        if sent.as_ref() != Some(&net) {
            tx.send(Event::Net(Some(net.clone())))?;
            sent = Some(net);
        }
        let mut both = [&routes, &bell].map(|fd| PollFd::new(fd, PollFlags::IN));
        retry_on_intr(|| poll(&mut both, None))?;
        thread::sleep(SETTLE);
        drain(&routes)?;
        if !drain(&bell)? {
            bail!("the system bus closed");
        }
    }
    Ok(())
}

/// Take out all there is. Returns whether more can come.
fn drain(from: &OwnedFd) -> Result<bool> {
    loop {
        match read(from.as_fd(), &mut [0; 8192]) {
            Ok(0) => return Ok(false),
            Err(Errno::AGAIN) => return Ok(true),
            // There was too much of it, or a signal came in between.
            Ok(_) | Err(Errno::NOBUFS | Errno::INTR) => {}
            Err(e) => return Err(e.into()),
        }
    }
}

fn proxy(bus: &Connection, name: &str, path: &str, interface: &str) -> Result<Proxy<'static>> {
    let builder = Builder::new(bus)
        .destination(name.to_owned())?
        .path(path.to_owned())?
        .interface(interface.to_owned())?;
    Ok(builder.cache_properties(CacheProperties::No).build()?)
}

/// What NetworkManager says.
fn managed(bus: &Connection) -> Result<Net> {
    let proxy = |path: &str, interface: &str| proxy(bus, NAME, path, interface);
    let primary: OwnedObjectPath = proxy(PATH, NAME)?.get_property("PrimaryConnection")?;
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

/// What the kernel says, and iwd if it runs.
fn unmanaged(bus: &Bus, root: &Path) -> Net {
    let text = |file: &str| fs::read_to_string(root.join(file)).unwrap_or_default();
    let way = way_v4(&text("proc/net/route")).or_else(|| way_v6(&text("proc/net/ipv6_route")));
    let Some(interface) = way else { return Net::Offline };
    let device = format!("sys/class/net/{interface}");
    let has = |file: &str| root.join(&device).join(file).exists();
    if has("wireless") || has("phy80211") {
        let (ssid, signal) = iwd(bus, &interface).unwrap_or_default();
        let strength = quality(&text("proc/net/wireless"), &interface).or(signal);
        // Without a number it counts as full, as a cable does.
        return Net::Wifi { ssid: ssid.unwrap_or(interface), strength: strength.unwrap_or(100) };
    }
    // The kind that Ethernet has.
    if text(&format!("{device}/type")).trim() == "1" { Net::Wired } else { Net::Other(interface) }
}

const UP: u32 = 1;
const REJECTS: u32 = 0x200;

/// The interface for everything that no other route is for. If there are several,
/// the one with the lowest metric.
fn way_v4(routes: &str) -> Option<String> {
    let route = |line: &str| {
        let parts: Vec<&str> = line.split_whitespace().collect();
        let [interface, to, _, flags, _, _, metric, mask, ..] = parts[..] else { return None };
        let flags = u32::from_str_radix(flags, 16).ok()?;
        let all = to == "00000000" && mask == "00000000";
        let works = all && flags & UP != 0 && flags & REJECTS == 0;
        works.then(|| (metric.parse::<u32>().ok(), interface.to_owned()))
    };
    // The first line only names the columns.
    routes.lines().skip(1).filter_map(route).min_by_key(|(metric, _)| *metric).map(|(_, way)| way)
}

fn way_v6(routes: &str) -> Option<String> {
    let route = |line: &str| {
        let parts: Vec<&str> = line.split_whitespace().collect();
        let [to, length, _, _, _, metric, _, _, flags, interface] = parts[..] else { return None };
        let number = |hex| u32::from_str_radix(hex, 16).ok();
        let all = length == "00" && to.bytes().all(|b| b == b'0');
        let works = all && number(flags)? & UP != 0 && number(flags)? & REJECTS == 0;
        works.then(|| (number(metric), interface.to_owned()))
    };
    routes.lines().filter_map(route).min_by_key(|(metric, _)| *metric).map(|(_, way)| way)
}

/// How good the kernel says that a wireless link is, in percent. New devices are
/// not in this list any more.
fn quality(links: &str, interface: &str) -> Option<u8> {
    let own =
        |line: &str| line.trim_start().strip_prefix(interface)?.strip_prefix(':').map(String::from);
    let link = links.lines().find_map(own)?;
    let quality = link.split_whitespace().nth(1)?.trim_end_matches('.').parse().ok()?;
    Some(percent(quality))
}

/// The best quality is 70.
fn percent(quality: f32) -> u8 {
    (quality / 70.0 * 100.0).round().clamp(0.0, 100.0) as u8
}

/// The name of the network that iwd has this interface in, and how strong it is.
fn iwd(bus: &Bus, interface: &str) -> Result<(Option<String>, Option<u8>)> {
    let bus = bus.calls()?;
    let all = proxy(&bus, IWD, "/", "org.freedesktop.DBus.ObjectManager")?;
    // It may be installed, but nobody asked for it to run.
    let flags = MethodFlags::NoAutoStart.into();
    let objects: Option<Objects> = all.call_with_flags("GetManagedObjects", flags, &())?;
    let Some(link) = objects.and_then(|all| station(&all, interface)) else {
        return Ok((None, None));
    };
    let station = proxy(&bus, IWD, &link.station, STATION)?;
    // In hundredths of a decibel.
    let heard: zbus::Result<Vec<(OwnedObjectPath, i16)>> = station.call("GetOrderedNetworks", &());
    let signal = heard.unwrap_or_default().into_iter().find(|(path, _)| *path == link.network);
    // The kernel has its quality from the same scale.
    let strength = signal.map(|(_, signal)| percent(f32::from(signal) / 100.0 + 110.0));
    Ok((Some(link.name), strength))
}

/// A connection of iwd.
#[derive(Debug, PartialEq)]
struct Link {
    station: OwnedObjectPath,
    network: OwnedObjectPath,
    name: String,
}

fn station(objects: &Objects, interface: &str) -> Option<Link> {
    let name = |path: &OwnedObjectPath, part: &str| -> Option<String> {
        objects.get(path)?.get(part)?.get("Name")?.downcast_ref().ok()
    };
    let is_it = |path: &&OwnedObjectPath| {
        name(path, "net.connman.iwd.Device").is_some_and(|name| name == interface)
    };
    let station = objects.keys().find(is_it)?;
    let network = objects.get(station)?.get(STATION)?.get("ConnectedNetwork")?;
    let network = OwnedObjectPath::from(network.downcast_ref::<ObjectPath>().ok()?);
    let name = name(&network, "net.connman.iwd.Network")?;
    Some(Link { station: station.clone(), network, name })
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
        time::Instant,
    };

    use zbus::zvariant::Value;

    use super::{super::bus::private::Daemon, *};

    const ROUTES: &str =
        "Iface\tDestination\tGateway \tFlags\tRefCnt\tUse\tMetric\tMask\t\tMTU\tWindow\tIRTT\n";

    #[test]
    fn finds_the_way_out() {
        let v4 = |lines: &str| way_v4(&format!("{ROUTES}{lines}"));
        assert_eq!(v4(""), None);
        let local = "wlan0\t0089A8C0\t00000000\t0001\t0\t0\t600\t00FFFFFF\t0\t0\t0\n";
        assert_eq!(v4(local), None, "a way to the neighbours only");
        let wlan = "wlan0\t00000000\t0189A8C0\t0003\t0\t0\t600\t00000000\t0\t0\t0\n";
        assert_eq!(v4(&format!("{local}{wlan}")).as_deref(), Some("wlan0"));
        let wire = "eth0\t00000000\t0189A8C0\t0003\t0\t0\t100\t00000000\t0\t0\t0\n";
        assert_eq!(v4(&format!("{wlan}{wire}")).as_deref(), Some("eth0"), "lowest metric");
        assert_eq!(v4(&wire.replace("0003", "0201")), None, "one that refuses");

        // As it is without a network: both of these refuse.
        let zero = "0".repeat(32);
        let refuse = format!("{zero} 00 {zero} 00 {zero} ffffffff 00000001 00000000 00200200 lo\n");
        assert_eq!(way_v6(&refuse.repeat(2)), None);
        let host = format!("{zero} 80 {zero} 00 {zero} 00000100 00000001 00000000 00000001 eth1\n");
        let way = |metric: &str, interface: &str| {
            let next = "fe800000000000000000000000000001";
            format!("{zero} 00 {zero} 00 {next} {metric} 1 0 00450003 {interface}\n")
        };
        let all = [refuse, host, way("00000400", "eth0"), way("00000258", "wlan0")].concat();
        assert_eq!(way_v6(&all).as_deref(), Some("wlan0"));
    }

    #[test]
    fn reads_how_good_a_link_is() {
        let links = "Inter-| sta-|   Quality        |   Discarded packets               | Missed | WE\n \
             face | tus | link level noise |  nwid  crypt   frag  retry   misc | beacon | 22\n \
             wlan0: 0000   35.  -75.  -256        0      0      0     46      2        0\n";
        assert_eq!(quality(links, "wlan0"), Some(50));
        assert_eq!(quality(links, "wlan"), None);
        assert_eq!(quality(&links.replace("35.", "70 "), "wlan0"), Some(100));
        assert_eq!(quality("", "wlan0"), None);
        assert_eq!([percent(-3.0), percent(90.0)], [0, 100]);
    }

    struct Manager;
    #[zbus::interface(name = "org.freedesktop.NetworkManager")]
    impl Manager {
        #[zbus(property)]
        fn primary_connection(&self) -> OwnedObjectPath {
            path("/active")
        }
    }

    struct Active;
    #[zbus::interface(name = "org.freedesktop.NetworkManager.Connection.Active")]
    impl Active {
        #[zbus(property, name = "Type")]
        fn kind(&self) -> &str {
            "vpn"
        }

        #[zbus(property)]
        fn id(&self) -> &str {
            "office"
        }
    }

    /// A device or a network of iwd.
    struct Named(&'static str);
    #[zbus::interface(name = "net.connman.iwd.Device")]
    impl Named {
        #[zbus(property)]
        fn name(&self) -> &str {
            self.0
        }
    }

    struct Network(&'static str);
    #[zbus::interface(name = "net.connman.iwd.Network")]
    impl Network {
        #[zbus(property)]
        fn name(&self) -> &str {
            self.0
        }
    }

    struct Station(Arc<AtomicBool>);
    #[zbus::interface(name = "net.connman.iwd.Station")]
    impl Station {
        #[zbus(property)]
        fn connected_network(&self) -> OwnedObjectPath {
            path(if self.0.load(Ordering::Relaxed) { "/iwd/cafe" } else { "/iwd/home" })
        }

        fn get_ordered_networks(&self) -> Vec<(OwnedObjectPath, i16)> {
            vec![(path("/iwd/cafe"), -4000), (path("/iwd/home"), -7500)]
        }
    }

    fn path(path: &str) -> OwnedObjectPath {
        OwnedObjectPath::try_from(path).unwrap()
    }

    /// A folder with the files of a kernel whose way out is this interface.
    fn kernel(root: &Path, interface: &str, wireless: bool) {
        let write = |file: &str, text: &str| {
            let path = root.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        let route =
            format!("{interface}\t00000000\t0189A8C0\t0003\t0\t0\t600\t00000000\t0\t0\t0\n");
        write("proc/net/route", &format!("{ROUTES}{route}"));
        write(&format!("sys/class/net/{interface}/type"), "1\n");
        if wireless {
            write(&format!("sys/class/net/{interface}/wireless/x"), "");
        }
    }

    #[test]
    fn the_kernel_steps_in_while_there_is_no_manager() {
        let mut daemon = Daemon::start("network");
        let root = std::env::temp_dir().join(format!("isle-kernel-{}", std::process::id()));
        assert_eq!(unmanaged(&daemon.bus(), &root), Net::Offline);
        kernel(&root, "tun0", false);
        fs::write(root.join("sys/class/net/tun0/type"), "65534\n").unwrap();
        assert_eq!(unmanaged(&daemon.bus(), &root), Net::Other("tun0".into()));
        kernel(&root, "wlan0", true);
        let unknown = Net::Wifi { ssid: "wlan0".into(), strength: 100 };
        assert_eq!(unmanaged(&daemon.bus(), &root), unknown);
        kernel(&root, "eth0", false);

        let (tx, rx) = calloop::channel::channel();
        let (bus, files) = (daemon.bus(), root.clone());
        let follower = thread::spawn(move || follow(&tx, &bus, &files).unwrap_err().to_string());
        let next = || {
            let start = Instant::now();
            while start.elapsed() < Duration::from_secs(5) {
                match rx.try_recv() {
                    Ok(Event::Net(net)) => return net,
                    _ => thread::sleep(Duration::from_millis(5)),
                }
            }
            panic!("no news");
        };
        assert_eq!(next(), Some(Net::Wired));

        let manager = daemon.connect();
        manager.object_server().at(PATH, Manager).unwrap();
        manager.object_server().at("/active", Active).unwrap();
        manager.request_name(NAME).unwrap();
        let office = Some(Net::Other("office".into()));
        assert_eq!(next(), office);
        // Starting again is no reason to go back and forth.
        manager.release_name(NAME).unwrap();
        thread::sleep(GRACE / 4);
        manager.request_name(NAME).unwrap();
        assert_eq!(next(), office);
        let gone = Instant::now();
        manager.release_name(NAME).unwrap();
        assert_eq!(next(), Some(Net::Wired));
        assert!(gone.elapsed() >= GRACE);

        let (iwd, cafe) = (daemon.connect(), Arc::new(AtomicBool::new(false)));
        iwd.object_server().at("/iwd/0", Named("wlan0")).unwrap();
        iwd.object_server().at("/iwd/0", Station(cafe.clone())).unwrap();
        iwd.object_server().at("/iwd/home", Network("home")).unwrap();
        iwd.object_server().at("/iwd/cafe", Network("café")).unwrap();
        iwd.object_server().at("/", zbus::fdo::ObjectManager).unwrap();
        kernel(&root, "wlan0", true);
        iwd.request_name(IWD).unwrap();
        assert_eq!(next(), Some(Net::Wifi { ssid: "home".into(), strength: 50 }));
        cafe.store(true, Ordering::Relaxed);
        let changed = HashMap::from([("State", Value::from("connected"))]);
        let news = (STATION, changed, Vec::<&str>::new());
        iwd.emit_signal(None::<&str>, "/iwd/0", PROPERTIES, "PropertiesChanged", &news).unwrap();
        assert_eq!(next(), Some(Net::Wifi { ssid: "café".into(), strength: 100 }));

        daemon.stop();
        assert_eq!(follower.join().unwrap(), "the system bus closed");
        fs::remove_dir_all(&root).unwrap();
    }

    /// Only reads: `cargo test the_real_way_out -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn the_real_way_out() {
        println!("{:?}", unmanaged(&Daemon::start("real").bus(), Path::new("/")));
    }
}
