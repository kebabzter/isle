//! How busy and how warm the processors are. Read only while someone looks.

use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc::{self, RecvTimeoutError, Sender},
    thread,
    time::Duration,
};

use rustix::fs::{OFlags, fcntl_setfl};

use super::Tx;
use crate::state::{Chip, Event, Load};

const SENSORS: &str = "/sys/class/hwmon";
const NVIDIA: &str = "/sys/bus/pci/drivers/nvidia";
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
        let (mut before, mut busy) = (cpu_time(), None);
        let mut wait = FIRST;
        loop {
            let heat = sensor.as_deref().and_then(degrees);
            let gpu = gpu.read(Path::new(NVIDIA));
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
    let gpu = gpu_awake(Path::new(NVIDIA));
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
}
