use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result};
use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    io::Errno,
    net::{
        AddressFamily, RecvFlags, SocketFlags, SocketType, bind,
        netlink::{KOBJECT_UEVENT, SocketAddrNetlink},
        recv, socket_with,
    },
};

use super::{Tx, bus::SYSTEM, watch};
use crate::state::{Battery, Event};

const POWER: &str = "/sys/class/power_supply";
const BACKLIGHT: &str = "/sys/class/backlight";
/// The usual exponent between light and how bright it looks.
const CURVE: f64 = 4.0;
/// The kernel does not announce every percent, so look now and then as well.
const POLL: Duration = Duration::from_secs(60);

pub fn start(tx: Tx) {
    watch("power", move || follow(&tx));
}

fn follow(tx: &Tx) -> Result<()> {
    // Kernel device events, the same ones udev listens to.
    let flags = SocketFlags::CLOEXEC | SocketFlags::NONBLOCK;
    let socket =
        socket_with(AddressFamily::NETLINK, SocketType::DGRAM, flags, Some(KOBJECT_UEVENT))?;
    bind(&socket, &SocketAddrNetlink::new(0, 1))?;

    let mut battery = None;
    let mut light = None;
    let mut buf = vec![0u8; 8192];
    let timeout = Timespec::try_from(POLL)?;
    loop {
        let new = read_battery(Path::new(POWER));
        if new != battery {
            tx.send(Event::Battery(new.clone()))?;
            battery = new;
        }
        let new = read_backlight(Path::new(BACKLIGHT));
        if let Some(value) = new.filter(|_| new != light) {
            tx.send(Event::Brightness(value))?;
            light = new;
        }
        // Sleep until a power or backlight event, or the next look.
        loop {
            match poll(&mut [PollFd::new(&socket, PollFlags::IN)], Some(&timeout)) {
                Ok(0) => break,
                Ok(_) | Err(Errno::INTR) => {}
                Err(e) => return Err(e.into()),
            }
            let mut relevant = false;
            loop {
                match recv(&socket, &mut buf[..], RecvFlags::empty()) {
                    Ok((_, n)) => relevant |= concerns_us(&buf[..n.min(buf.len())]),
                    Err(Errno::AGAIN) => break,
                    // Events were dropped, so assume the worst.
                    Err(Errno::NOBUFS) => relevant = true,
                    Err(Errno::INTR) => {}
                    Err(e) => return Err(e.into()),
                }
            }
            if relevant {
                break;
            }
        }
    }
}

fn concerns_us(event: &[u8]) -> bool {
    event.split(|b| *b == 0).any(|f| f == b"SUBSYSTEM=power_supply" || f == b"SUBSYSTEM=backlight")
}

fn devices(dir: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> =
        fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    found.sort();
    found
}

fn text(device: &Path, file: &str) -> Option<String> {
    fs::read_to_string(device.join(file)).ok().map(|s| s.trim().to_owned())
}

fn number(device: &Path, file: &str) -> Option<f64> {
    text(device, file)?.parse().ok()
}

/// What one battery says.
struct Cell {
    status: String,
    percent: f64,
    now: Option<f64>,
    full: Option<f64>,
    rate: Option<f64>,
    /// What makes a charge an energy, if it is not one already.
    volts: Option<f64>,
    is_charge: bool,
}

impl Cell {
    fn read(device: &Path) -> Option<Cell> {
        // Charge and current, or energy and power, depending on the battery.
        let is_charge = number(device, "charge_now").is_some();
        let pick = |charge, energy| number(device, if is_charge { charge } else { energy });
        Some(Cell {
            status: text(device, "status").unwrap_or_default(),
            percent: number(device, "capacity")?,
            now: pick("charge_now", "energy_now"),
            full: pick("charge_full", "energy_full"),
            rate: pick("current_now", "power_now").map(f64::abs),
            volts: number(device, "voltage_now").filter(|v| *v > 0.0).map(|micro| micro / 1e6),
            is_charge,
        })
    }

    /// In the units of those that tell their energy.
    fn into_energy(mut self) -> Cell {
        if self.is_charge {
            for value in [&mut self.now, &mut self.full, &mut self.rate] {
                *value = value.zip(self.volts).map(|(value, volts)| value * volts);
            }
        }
        self
    }
}

/// All batteries of the computer as if they were one.
fn read_battery(dir: &Path) -> Option<Battery> {
    let devices = devices(dir);
    let mut cells: Vec<Cell> = devices
        .iter()
        .filter(|d| {
            // Mice and headsets are batteries too, with a scope of `Device`.
            text(d, "type").as_deref() == Some("Battery")
                && text(d, "scope").as_deref() != Some("Device")
                && text(d, "present").as_deref() != Some("0")
        })
        .filter_map(|d| Cell::read(d))
        .collect();
    if cells.is_empty() {
        return None;
    }
    if cells.iter().any(|c| c.is_charge) && !cells.iter().all(|c| c.is_charge) {
        cells = cells.into_iter().map(Cell::into_energy).collect();
    }
    let online = devices
        .iter()
        .filter(|d| text(d, "type").is_some_and(|t| t != "Battery"))
        .any(|d| text(d, "online").as_deref() == Some("1"));
    let charging = cells.iter().any(|c| c.status == "Charging");
    Some(Battery {
        percent: percent(&cells).clamp(0.0, 100.0) as u8,
        plugged: online || charging,
        charging,
        minutes: minutes(&cells, charging),
    })
}

/// A large battery counts more than a small one. If the sizes are not known, all
/// count the same.
fn percent(cells: &[Cell]) -> f64 {
    let sizes: Option<Vec<f64>> = cells.iter().map(|c| c.full).collect();
    let sizes = sizes.filter(|all| all.iter().sum::<f64>() > 0.0);
    let sizes = sizes.unwrap_or_else(|| vec![1.0; cells.len()]);
    let charge: f64 = cells.iter().zip(&sizes).map(|(c, size)| c.percent * size).sum();
    (charge / sizes.iter().sum::<f64>()).round()
}

/// Minutes until all of them are empty or full. Some laptops use one after the
/// other, so those that rest count as well.
fn minutes(cells: &[Cell], charging: bool) -> Option<u32> {
    let active = if charging { "Charging" } else { "Discharging" };
    let rate: f64 = cells.iter().filter(|c| c.status == active).filter_map(|c| c.rate).sum();
    let left = cells.iter().map(|c| match charging {
        // This one is done, also if it stopped a little before its end.
        true if c.status == "Full" => Some(0.0),
        true => Some((c.full? - c.now?).max(0.0)),
        false => c.now,
    });
    let left = left.sum::<Option<f64>>()?;
    let minutes = (rate > 0.0).then(|| (left / rate * 60.0) as u32);
    // Right after a change the reported rate is close to zero.
    minutes.filter(|m| *m < 48 * 60)
}

fn read_backlight(dir: &Path) -> Option<f32> {
    let device = devices(dir).into_iter().next()?;
    let max = number(&device, "max_brightness").filter(|m| *m > 0.0)?;
    Some(seen(number(&device, "brightness")?, max) as f32)
}

/// How bright a level looks. Eyes tell dark levels apart better than bright
/// ones, so half as bright is far less than half the light.
fn seen(level: f64, max: f64) -> f64 {
    (level / max).clamp(0.0, 1.0).powf(1.0 / CURVE)
}

/// The level that looks this many percent brighter or darker.
fn stepped(level: f64, max: f64, by: i32) -> f64 {
    let wanted = (seen(level, max) + by as f64 / 100.0).clamp(0.0, 1.0).powf(CURVE) * max;
    // Near the dark end a small step is less than one level.
    let one = level + by.signum() as f64;
    let to = if by > 0 { wanted.round().max(one) } else { wanted.round().min(one) };
    // Never all the way to black.
    let darkest = (max * 0.02).ceil().min(level);
    to.clamp(darkest, max)
}

/// Make the screen of the laptop brighter or darker by this many percent.
/// Returns how bright it is then.
pub fn step_light(by: i32) -> Result<f32> {
    let device = devices(Path::new(BACKLIGHT)).into_iter().next();
    let device = device.context("no screen with a backlight")?;
    let read = |file| number(&device, file).context("cannot read the backlight");
    let (level, max) = (read("brightness")?, read("max_brightness")?.max(1.0));
    let to = stepped(level, max, by);
    if to != level {
        let name = device.file_name().unwrap_or_default().to_string_lossy();
        // logind lets whoever sits at the screen do this without being root.
        SYSTEM.calls()?.call_method(
            Some("org.freedesktop.login1"),
            "/org/freedesktop/login1/session/auto",
            Some("org.freedesktop.login1.Session"),
            "SetBrightness",
            &("backlight", &*name, to as u32),
        )?;
    }
    Ok(seen(to, max) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(dir: &Path, name: &str, files: &[(&str, &str)]) {
        let path = dir.join(name);
        fs::create_dir_all(&path).unwrap();
        for (file, value) in files {
            fs::write(path.join(file), format!("{value}\n")).unwrap();
        }
    }

    #[test]
    fn light_changes_in_even_steps() {
        // The same as `brightnessctl -e4 -n2 set 5%+`.
        assert_eq!((stepped(30.0, 100.0, 5), stepped(30.0, 100.0, -5)), (39.0, 23.0));
        assert_eq!((stepped(100.0, 100.0, 5), stepped(95.0, 100.0, 5)), (100.0, 100.0));
        // It never goes out, and never gets stuck on the way back.
        assert_eq!((stepped(2.0, 100.0, -5), stepped(3.0, 100.0, -50)), (2.0, 2.0));
        assert_eq!((stepped(2.0, 100.0, 1), stepped(0.0, 100.0, 5)), (3.0, 1.0));
        assert_eq!((stepped(0.0, 100.0, -5), stepped(1.0, 255.0, -5)), (0.0, 1.0));
        assert!((seen(6.25, 100.0) - 0.5).abs() < 1e-9);
    }

    #[test]
    fn reads_batteries_of_both_kinds() {
        let dir = std::env::temp_dir().join(format!("isle-power-{}", std::process::id()));
        assert_eq!(read_battery(&dir), None);
        device(&dir, "AC", &[("type", "Mains"), ("online", "0")]);
        device(
            &dir,
            "A_mouse",
            &[("type", "Battery"), ("scope", "Device"), ("capacity", "5"), ("status", "Unknown")],
        );
        assert_eq!(read_battery(&dir), None);
        device(
            &dir,
            "BAT1",
            &[
                ("type", "Battery"),
                ("status", "Discharging"),
                ("capacity", "50"),
                ("charge_now", "3000000"),
                ("charge_full", "6000000"),
                ("current_now", "1500000"),
            ],
        );
        let b = read_battery(&dir).unwrap();
        assert_eq!((b.percent, b.plugged, b.charging, b.minutes), (50, false, false, Some(120)));

        device(&dir, "AC", &[("online", "1")]);
        device(&dir, "BAT1", &[("status", "Charging")]);
        let b = read_battery(&dir).unwrap();
        assert_eq!((b.plugged, b.charging, b.minutes), (true, true, Some(120)));

        device(&dir, "BAT1", &[("status", "Full"), ("current_now", "0"), ("capacity", "100")]);
        let b = read_battery(&dir).unwrap();
        assert_eq!((b.percent, b.plugged, b.charging, b.minutes), (100, true, false, None));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn several_batteries_are_one() {
        let dir = std::env::temp_dir().join(format!("isle-batteries-{}", std::process::id()));
        // Energy and power, as on most laptops: one in use, and a small one that rests.
        let energy = |name: &str, status: &str, percent: &str, [now, full, power]: [&str; 3]| {
            let _ = fs::remove_dir_all(dir.join(name));
            let files = [("energy_now", now), ("energy_full", full), ("power_now", power)];
            device(&dir, name, &[("type", "Battery"), ("status", status), ("capacity", percent)]);
            device(&dir, name, &files);
        };
        let read = || {
            let b = read_battery(&dir).unwrap();
            (b.percent, b.charging, b.minutes)
        };
        energy("BAT0", "Discharging", "50", ["30000000", "60000000", "10000000"]);
        assert_eq!(read(), (50, false, Some(180)));
        energy("BAT1", "Unknown", "100", ["20000000", "20000000", "0"]);
        assert_eq!(read(), (63, false, Some(300)), "62.5, and both last longer");
        energy("BAT0", "Charging", "50", ["30000000", "60000000", "10000000"]);
        assert_eq!(read(), (63, true, Some(180)));
        energy("BAT1", "Full", "98", ["18000000", "20000000", "0"]);
        assert_eq!(read(), (62, true, Some(180)), "nothing more goes into this one");
        energy("BAT1", "Charging", "0", ["0", "20000000", "10000000"]);
        assert_eq!(read(), (38, true, Some(150)));

        // Slots without a battery.
        energy("BAT1", "Unknown", "0", ["0", "0", "0"]);
        assert_eq!(read(), (50, true, Some(180)));
        energy("BAT1", "Discharging", "10", ["1", "9", "9"]);
        device(&dir, "BAT1", &[("present", "0")]);
        assert_eq!(read(), (50, true, Some(180)));
        fs::remove_dir_all(dir.join("BAT1")).unwrap();
        device(&dir, "BAT1", &[("type", "Battery"), ("present", "1")]);
        assert_eq!(read(), (50, true, Some(180)));

        // One of 20 Wh that tells its charge: 2 Ah at 10 V.
        energy("BAT0", "Discharging", "50", ["30000000", "60000000", "10000000"]);
        let charge = [("charge_now", "2000000"), ("charge_full", "2000000"), ("current_now", "0")];
        device(&dir, "BAT1", &[("status", "Full"), ("capacity", "100")]);
        device(&dir, "BAT1", &charge);
        assert_eq!(read(), (75, false, None), "nobody knows how large it is");
        device(&dir, "BAT1", &[("voltage_now", "10000000")]);
        assert_eq!(read(), (63, false, Some(300)));
        device(&dir, "BAT1", &[("status", "Discharging"), ("current_now", "1000000")]);
        assert_eq!(read(), (63, false, Some(150)));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn picks_relevant_kernel_events() {
        assert!(concerns_us(b"change@/devices/x\0ACTION=change\0SUBSYSTEM=backlight\0SEQNUM=1"));
        assert!(concerns_us(b"change@/x\0SUBSYSTEM=power_supply\0"));
        assert!(!concerns_us(b"add@/x\0SUBSYSTEM=usb\0"));
    }
}
