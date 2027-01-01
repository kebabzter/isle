//! How busy and how warm the processors are. Read only while someone looks.

use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc::{self, RecvTimeoutError, Sender},
    thread,
    time::{Duration, Instant},
};

use rustix::fs::{OFlags, fcntl_setfl};

use super::Tx;
use crate::state::{Chip, Event, Load};

const SENSORS: &str = "/sys/class/hwmon";
const NVIDIA: &str = "/sys/bus/pci/drivers/nvidia";
const CARDS: &str = "/sys/class/drm";
const EVERY: Duration = Duration::from_secs(1);
/// The load is an average over time, so the first one takes a moment.
const FIRST: Duration = Duration::from_millis(250);

/// Keeps the readings coming until it is dropped.
pub struct Meter {
    _stop: Sender<()>,
}

pub fn start(tx: Tx) -> Meter {
    let (stop, stopped) = mpsc::channel::<()>();
    let body = move || {
        let sensor = cpu_sensor(Path::new(SENSORS));
        let mut gpu = Gpu::default();
        let mut card = Card::find(Path::new(CARDS));
        let (mut before, mut busy) = (cpu_time(), None);
        let mut wait = FIRST;
        loop {
            let heat = sensor.as_deref().and_then(degrees);
            let other = || card.as_mut().map(|card| card.read(Instant::now()));
            let gpu = gpu.read(Path::new(NVIDIA)).or_else(other);
            let load = Load { cpu: Chip { busy, heat, asleep: false }, gpu };
            if tx.send(Event::Load(load)).is_err() {
                return;
            }
            match stopped.recv_timeout(wait) {
                Err(RecvTimeoutError::Timeout) => {}
                _ => return,
            }
            wait = EVERY;
            let after = cpu_time();
            busy = before.zip(after).and_then(|(a, b)| share(a, b));
            before = after;
        }
    };
    thread::Builder::new().name("load".into()).spawn(body).expect("cannot start a thread");
    Meter { _stop: stop }
}

/// What there is to read, without any readings yet.
pub fn chips() -> Load {
    let other = || Card::find(Path::new(CARDS)).map(|card| card.awake());
    let gpu = gpu_awake(Path::new(NVIDIA)).or_else(other);
    Load { cpu: Chip::default(), gpu: gpu.map(|awake| Chip { asleep: !awake, ..Chip::default() }) }
}

/// Time that all cores together spent working, and in total.
type Time = (u64, u64);

fn cpu_time() -> Option<Time> {
    parse_time(&fs::read_to_string("/proc/stat").ok()?)
}

fn parse_time(stat: &str) -> Option<Time> {
    // user nice system idle iowait irq softirq steal, then what is in user too.
    let line = stat.lines().next()?.strip_prefix("cpu ")?;
    let times: Vec<u64> =
        line.split_whitespace().take(8).map(str::parse).collect::<Result<_, _>>().ok()?;
    let idle = times.get(3)? + times.get(4)?;
    let total: u64 = times.iter().sum();
    Some((total - idle, total))
}

fn share(before: Time, after: Time) -> Option<f32> {
    // The time spent waiting can go backwards.
    let total = after.1.checked_sub(before.1).filter(|t| *t > 0)?;
    Some((after.0.saturating_sub(before.0) as f32 / total as f32).min(1.0))
}

fn text(path: PathBuf) -> Option<String> {
    fs::read_to_string(path).ok().map(|s| s.trim().to_owned())
}

/// The file with the temperature of the whole processor. Its number can be
/// another one after each start.
fn cpu_sensor(dir: &Path) -> Option<PathBuf> {
    let chips = fs::read_dir(dir).ok()?.flatten().map(|e| e.path());
    let chip = chips.into_iter().find(|c| {
        let name = text(c.join("name"));
        name.is_some_and(|n| ["coretemp", "k10temp", "zenpower"].contains(&n.as_str()))
    })?;
    let labelled = (1..=9).find(|n| {
        let label = text(chip.join(format!("temp{n}_label")));
        label.is_some_and(|l| l.starts_with("Package") || l == "Tdie" || l == "Tctl")
    });
    Some(chip.join(format!("temp{}_input", labelled.unwrap_or(1))))
}

fn degrees(file: &Path) -> Option<i32> {
    let thousandths: i32 = text(file.into())?.parse().ok()?;
    Some((thousandths + 500).div_euclid(1000))
}

/// Whether the NVIDIA GPU is running, if there is one. Asking the driver itself
/// would wake it up.
fn gpu_awake(dir: &Path) -> Option<bool> {
    let mut states = fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().contains(':'))
        .map(|e| text(e.path().join("power/runtime_status")));
    let first = states.next()?;
    Some(first.is_none_or(|s| s != "suspended"))
}

/// A GPU of AMD or Intel, which the kernel itself tells about.
struct Card {
    device: PathBuf,
    busy: Busy,
}

/// Where the load comes from.
enum Busy {
    /// In percent.
    Told(PathBuf),
    /// Milliseconds that it has been idle, and what that was the last time.
    Idle(PathBuf, Option<(Instant, u64)>),
}

/// For i915, for older versions of it, and for xe.
const IDLE: [&str; 3] = [
    "gt/gt0/rc6_residency_ms",
    "power/rc6_residency_ms",
    "device/tile0/gt0/gtidle/idle_residency_ms",
];

impl Card {
    /// The one to show. One of its own goes before the one in the processor.
    fn find(dir: &Path) -> Option<Card> {
        let number = |name: &str| name.strip_prefix("card")?.parse::<u32>().ok();
        let mut cards: Vec<(u32, PathBuf)> = fs::read_dir(dir)
            .ok()?
            .flatten()
            .filter_map(|e| Some((number(e.file_name().to_str()?)?, e.path())))
            .collect();
        cards.sort();
        let found = cards.iter().filter_map(|(_, card)| {
            let (device, percent) = (card.join("device"), card.join("device/gpu_busy_percent"));
            if percent.exists() {
                // Only a processor with a GPU in it has this voltage.
                let inside = sensor(&device, "in1_input").is_some();
                return Some((if inside { 2 } else { 0 }, device, Busy::Told(percent)));
            }
            let idle = IDLE.iter().map(|file| card.join(file)).find(|file| file.exists())?;
            // All processors of Intel have theirs in the same place.
            let inside = device.canonicalize().is_ok_and(|d| d.ends_with("0000:00:02.0"));
            Some((if inside { 2 } else { 1 }, device, Busy::Idle(idle, None)))
        });
        let (_, device, busy) = found.min_by_key(|(rank, ..)| *rank)?;
        Some(Card { device, busy })
    }

    fn awake(&self) -> bool {
        text(self.device.join("power/runtime_status")).is_none_or(|s| s != "suspended")
    }

    fn read(&mut self, now: Instant) -> Chip {
        if !self.awake() {
            // To look any closer would wake it up.
            if let Busy::Idle(_, before) = &mut self.busy {
                *before = None;
            }
            return Chip { asleep: true, ..Chip::default() };
        }
        let busy = match &mut self.busy {
            Busy::Told(file) => {
                text(file.clone()).and_then(|t| t.parse().ok()).map(|p: f32| p / 100.0)
            }
            Busy::Idle(file, before) => {
                let after = text(file.clone()).and_then(|t| t.parse().ok()).map(|idle| (now, idle));
                let (a, b) = (std::mem::replace(before, after), after);
                a.zip(b).and_then(|(a, b)| rest(a, b))
            }
        };
        // Of the whole chip, or else the closest to it.
        let heat = (1..=3).find_map(|n| degrees(&sensor(&self.device, &format!("temp{n}_input"))?));
        Chip { busy: busy.map(|b| b.clamp(0.0, 1.0)), heat, asleep: false }
    }
}

/// A file of the sensors that belong to a device, if it is there.
fn sensor(device: &Path, file: &str) -> Option<PathBuf> {
    let dirs = fs::read_dir(device.join("hwmon")).ok()?.flatten();
    dirs.map(|e| e.path().join(file)).find(|file| file.exists())
}

/// The share of the time that was not spent idle.
fn rest(before: (Instant, u64), after: (Instant, u64)) -> Option<f32> {
    let time = after.0.checked_duration_since(before.0).filter(|t| !t.is_zero())?;
    // It starts again from zero when the driver does.
    let idle = after.1.checked_sub(before.1)?;
    Some(1.0 - idle as f32 / (time.as_secs_f32() * 1000.0))
}

/// The GPU, as `nvidia-smi` sees it. That runs along and says it once a second.
/// Its library would do as well, but leaks a little every time it is closed.
#[derive(Default)]
struct Gpu {
    tool: Option<Child>,
    tried: bool,
    said: String,
    last: Chip,
}

impl Gpu {
    fn read(&mut self, dir: &Path) -> Option<Chip> {
        if self.tool.is_none() {
            if !gpu_awake(dir)? {
                return Some(Chip { asleep: true, ..Chip::default() });
            }
            if !self.tried {
                self.tried = true;
                self.tool = follow_gpu();
            }
        }
        self.listen();
        Some(self.last)
    }

    /// Take in what it has said since the last time.
    fn listen(&mut self) {
        let Some(out) = self.tool.as_mut().and_then(|t| t.stdout.as_mut()) else { return };
        let mut buf = [0; 256];
        loop {
            match out.read(&mut buf) {
                Ok(0) => {
                    // It gave up, so what it said last is out of date.
                    self.stop();
                    self.last = Chip::default();
                    return;
                }
                Ok(n) => self.said.push_str(&String::from_utf8_lossy(&buf[..n])),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
        if let Some(end) = self.said.rfind('\n') {
            if let Some(line) = self.said[..end].lines().last() {
                self.last = parse_gpu(line);
            }
            self.said.drain(..=end);
        }
    }

    fn stop(&mut self) {
        if let Some(mut tool) = self.tool.take() {
            let _ = tool.kill();
            let _ = tool.wait();
        }
    }
}

impl Drop for Gpu {
    fn drop(&mut self) {
        self.stop();
    }
}

fn follow_gpu() -> Option<Child> {
    let mut tool = Command::new("nvidia-smi")
        .args(["--id=0", "--query-gpu=utilization.gpu,temperature.gpu"])
        .args(["--format=csv,noheader,nounits", "--loop-ms=1000"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    if fcntl_setfl(tool.stdout.as_ref()?, OFlags::NONBLOCK).is_err() {
        let _ = tool.kill();
        let _ = tool.wait();
        return None;
    }
    Some(tool)
}

/// A line such as `7, 46.50`. What a GPU cannot tell is `[N/A]`.
fn parse_gpu(line: &str) -> Chip {
    let mut numbers = line.split(',').map(|n| n.trim().parse::<f32>().ok());
    let mut next = || numbers.next().flatten();
    let busy = next().map(|percent| (percent / 100.0).clamp(0.0, 1.0));
    Chip { busy, heat: next().map(|degrees| degrees.round() as i32), asleep: false }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, file: &str, value: &str) {
        let path = dir.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, format!("{value}\n")).unwrap();
    }

    #[test]
    fn load_is_the_share_of_time_spent_working() {
        // Guests, the last two, are part of the user time already.
        let before = parse_time("cpu  100 0 50 800 50 0 0 0 90 0\ncpu0 1 2 3").unwrap();
        assert_eq!(before, (150, 1000));
        let after = parse_time("cpu  160 0 80 890 70 0 0 0 95 0\n").unwrap();
        assert_eq!(share(before, after), Some(0.45));
        assert_eq!(share(after, after), None, "no time has passed");
        assert_eq!(share(after, before), None);
        assert_eq!(share((150, 1000), (140, 1010)), Some(0.0));
        assert_eq!(parse_time("cpu  1 2 x"), None);
        assert_eq!(parse_time("cpu  1 2"), None);
        assert_eq!(parse_time(""), None);
    }

    #[test]
    fn finds_the_sensor_of_the_whole_processor() {
        let dir = std::env::temp_dir().join(format!("isle-load-{}", std::process::id()));
        assert_eq!(cpu_sensor(&dir), None);
        write(&dir, "hwmon0/name", "nvme");
        write(&dir, "hwmon0/temp1_input", "58850");
        assert_eq!(cpu_sensor(&dir), None);
        write(&dir, "hwmon7/name", "k10temp");
        write(&dir, "hwmon7/temp1_input", "61000");
        assert_eq!(cpu_sensor(&dir), Some(dir.join("hwmon7/temp1_input")));
        write(&dir, "hwmon7/name", "coretemp");
        write(&dir, "hwmon7/temp1_label", "Core 0");
        write(&dir, "hwmon7/temp2_label", "Package id 0");
        write(&dir, "hwmon7/temp2_input", "51500");
        let sensor = cpu_sensor(&dir).unwrap();
        assert_eq!((sensor.ends_with("temp2_input"), degrees(&sensor)), (true, Some(52)));
        assert_eq!(degrees(&dir.join("hwmon7/temp3_input")), None);
        fs::remove_dir_all(&dir).unwrap();
    }

    /// Needs the hardware: `cargo test real_readings -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_readings_come_and_stop() {
        let (tx, rx) = calloop::channel::channel();
        let start = std::time::Instant::now();
        let meter = super::start(tx);
        for _ in 0..4 {
            let Ok(Event::Load(load)) = rx.recv() else { panic!("no reading") };
            println!("{:4} ms {load:?}", start.elapsed().as_millis());
        }
        drop(meter);
        assert!(rx.recv().is_err(), "it must stop when nobody looks");
        assert!(start.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn reads_what_nvidia_smi_says() {
        let chip = |busy, heat| Chip { busy, heat, asleep: false };
        assert_eq!(parse_gpu("7, 46.50"), chip(Some(0.07), Some(47)));
        assert_eq!(parse_gpu("100, 83"), chip(Some(1.0), Some(83)));
        assert_eq!(parse_gpu("[N/A], 46"), chip(None, Some(46)));
        assert_eq!(parse_gpu("Unable to determine the device handle"), chip(None, None));
    }

    #[test]
    fn a_gpu_that_sleeps_is_left_alone() {
        let dir = std::env::temp_dir().join(format!("isle-gpu-{}", std::process::id()));
        assert_eq!(gpu_awake(&dir), None);
        write(&dir, "bind", "");
        assert_eq!(gpu_awake(&dir), None, "a driver without a device");
        write(&dir, "0000:01:00.0/power/runtime_status", "suspended");
        assert_eq!(gpu_awake(&dir), Some(false));
        let mut gpu = Gpu::default();
        assert!(gpu.read(&dir).is_some_and(|c| c.asleep) && gpu.tool.is_none());
        write(&dir, "0000:01:00.0/power/runtime_status", "active");
        assert_eq!(gpu_awake(&dir), Some(true));
        fs::remove_dir_all(&dir).unwrap();
    }

    fn folder(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("isle-{name}-{}", std::process::id()))
    }

    #[test]
    fn reads_a_gpu_of_amd() {
        let dir = folder("amd");
        assert!(Card::find(&dir).is_none());
        // Its outputs have folders too.
        write(&dir, "card1-DP-1/status", "connected");
        write(&dir, "card1/device/vendor", "0x10de");
        assert!(Card::find(&dir).is_none(), "one that tells nothing");
        write(&dir, "card1/device/gpu_busy_percent", "37");
        write(&dir, "card1/device/power/runtime_status", "active");
        write(&dir, "card1/device/hwmon/hwmon4/temp1_input", "51500");
        let mut card = Card::find(&dir).unwrap();
        assert!(card.awake());
        let chip = card.read(Instant::now());
        assert_eq!(chip, Chip { busy: Some(0.37), heat: Some(52), asleep: false });

        write(&dir, "card1/device/power/runtime_status", "suspended");
        let asleep = Chip { asleep: true, ..Chip::default() };
        assert_eq!((card.awake(), card.read(Instant::now())), (false, asleep));
        // It may have nothing to say.
        write(&dir, "card1/device/power/runtime_status", "unsupported");
        fs::remove_dir_all(dir.join("card1/device/hwmon")).unwrap();
        write(&dir, "card1/device/gpu_busy_percent", "");
        assert_eq!(card.read(Instant::now()), Chip::default());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_gpu_of_intel_is_busy_when_it_is_not_idle() {
        let dir = folder("intel");
        for file in IDLE {
            let file = format!("card0/{file}");
            write(&dir, &file, "5000");
            let (mut card, start) = (Card::find(&dir).unwrap(), Instant::now());
            let mut at = |ms: u64, idle: &str| {
                write(&dir, &file, idle);
                card.read(start + Duration::from_millis(ms)).busy
            };
            assert_eq!(at(0, "5000"), None, "nothing to compare with");
            assert_eq!(at(1000, "5750"), Some(0.25));
            assert_eq!(at(3000, "5750"), Some(1.0));
            assert_eq!(at(4000, "6760"), Some(0.0), "the clocks differ a little");
            assert_eq!(at(5000, "10"), None, "the driver started again");
            assert_eq!(at(6000, "510"), Some(0.5));
            write(&dir, "card0/device/power/runtime_status", "suspended");
            assert_eq!(at(7000, "510"), None);
            write(&dir, "card0/device/power/runtime_status", "active");
            assert_eq!(at(8000, "510"), None, "the time asleep does not count");
            fs::remove_dir_all(&dir).unwrap();
        }
        // Graphics cards of Intel have no sensor for the whole chip.
        write(&dir, "card0/gt/gt0/rc6_residency_ms", "0");
        let mut card = Card::find(&dir).unwrap();
        assert_eq!(card.read(Instant::now()).heat, None);
        write(&dir, "card0/device/hwmon/hwmon1/temp2_input", "43000");
        assert_eq!(card.read(Instant::now()).heat, Some(43));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_card_of_its_own_goes_before_the_one_in_the_processor() {
        let dir = folder("cards");
        let shown = || {
            let device = Card::find(&dir).unwrap().device;
            device.parent().unwrap().file_name().unwrap().to_str().unwrap().to_owned()
        };
        let intel = |card: &str, place: &str| {
            write(&dir, &format!("{place}/vendor"), "0x8086");
            write(&dir, &format!("{card}/gt/gt0/rc6_residency_ms"), "1");
            std::os::unix::fs::symlink(dir.join(place), dir.join(card).join("device")).unwrap();
        };
        write(&dir, "card0/device/gpu_busy_percent", "1");
        write(&dir, "card0/device/hwmon/hwmon2/in1_input", "800");
        intel("card1", "0000:00:02.0");
        assert_eq!(shown(), "card0", "both are in a processor, so the first one");
        intel("card2", "0000:03:00.0");
        assert_eq!(shown(), "card2");
        write(&dir, "card10/device/gpu_busy_percent", "1");
        assert_eq!(shown(), "card10");
        fs::remove_dir_all(&dir).unwrap();
    }
}
