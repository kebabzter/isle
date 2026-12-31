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

use zbus::blocking::connection::Builder;

use super::{Tx, watch};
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

fn read_battery(dir: &Path) -> Option<Battery> {
    let devices = devices(dir);
    let battery = devices.iter().find(|d| {
        // Mice and headsets are batteries too, with a scope of `Device`.
        text(d, "type").as_deref() == Some("Battery")
            && text(d, "scope").as_deref() != Some("Device")
            && text(d, "present").as_deref() != Some("0")
    })?;
    let status = text(battery, "status").unwrap_or_default();
    let online = devices
        .iter()
        .filter(|d| text(d, "type").is_some_and(|t| t != "Battery"))
        .any(|d| text(d, "online").as_deref() == Some("1"));
    let charging = status == "Charging";

    // Charge and current, or energy and power, depending on the battery.
    let pick = |charge: &str, energy: &str| number(battery, charge).or(number(battery, energy));
    let now = pick("charge_now", "energy_now");
    let full = pick("charge_full", "energy_full");
    let rate = pick("current_now", "power_now").map(f64::abs).filter(|r| *r > 0.0);
    let left = if charging { full.zip(now).map(|(f, n)| f - n) } else { now };
    let minutes = left
        .zip(rate)
        .filter(|_| charging || status == "Discharging")
        .map(|(left, rate)| (left / rate * 60.0).max(0.0) as u32)
        // Right after a change the reported rate is close to zero.
        .filter(|m| *m < 48 * 60);
    Some(Battery {
        percent: number(battery, "capacity")?.clamp(0.0, 100.0) as u8,
        plugged: online || charging,
        charging,
        minutes,
    })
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
        let bus = Builder::system()?.method_timeout(Duration::from_secs(2)).build()?;
        bus.call_method(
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
    fn picks_relevant_kernel_events() {
        assert!(concerns_us(b"change@/devices/x\0ACTION=change\0SUBSYSTEM=backlight\0SEQNUM=1"));
        assert!(concerns_us(b"change@/x\0SUBSYSTEM=power_supply\0"));
        assert!(!concerns_us(b"add@/x\0SUBSYSTEM=usb\0"));
    }
}
