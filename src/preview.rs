//! Renders views with sample data to PNG files, without a compositor.

use std::{
    fs::File,
    io::BufWriter,
    path::Path,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use jiff::civil::date;

use crate::{
    anim::Spring,
    config::Config,
    launch::{Entry, History, Launcher, Mode, Target},
    render::{Canvas, Fonts, scene::Paint},
    state::*,
    views,
};

pub const SAMPLES: [&str; 45] = [
    "bar",
    "ws",
    "ws-many",
    "ws-call",
    "ws-calls",
    "ws-names",
    "call",
    "calls",
    "timer-on",
    "bar-quiet",
    "bar-long",
    "bar-bare",
    "vol",
    "mute",
    "light",
    "lang",
    "dnd",
    "power",
    "low",
    "net",
    "track",
    "timer",
    "music",
    "sound",
    "time",
    "system",
    "bar-vol",
    "bar-quiet-vol",
    "bar-bare-vol",
    "out",
    "music-none",
    "sound-many",
    "time-month",
    "time-early",
    "system-dnd",
    "system-plugged",
    "system-low",
    "system-lone",
    "system-few",
    "system-many",
    "echo",
    "apps",
    "pdf",
    "projects",
    "empty",
];

const W: i32 = 940;
const H: i32 = 420;

fn entry(title: &str, detail: &str) -> Entry {
    Entry {
        key: title.into(),
        title: title.into(),
        detail: detail.into(),
        keywords: String::new(),
        at: 0,
        open: false,
        target: Target::Pdf("/".into()),
    }
}

fn model() -> Model {
    let mut m = Model::new(date(2026, 12, 31).at(18, 42, 7, 0), 1_000_000);
    let workspace = |id: i64, monitor: &str, apps: &[&str]| Workspace {
        name: id.to_string(),
        monitor: monitor.into(),
        apps: apps.iter().map(|a| a.to_string()).collect(),
        urgent: None,
    };
    m.hypr = Hypr {
        workspaces: vec![
            workspace(1, "HDMI-A-1", &["zen"]),
            workspace(2, "eDP-1", &["kitty", "nautilus", "mpv"]),
            workspace(3, "eDP-1", &["zen"]),
            workspace(5, "eDP-1", &["zathura"]),
        ],
        monitors: vec![
            Monitor {
                name: "eDP-1".into(),
                focused: true,
                workspace: "2".into(),
                fullscreen: false,
            },
            Monitor {
                name: "HDMI-A-1".into(),
                focused: false,
                workspace: "1".into(),
                fullscreen: false,
            },
        ],
        calls: Vec::new(),
        layouts: vec!["us".into(), "bg".into()],
        layout: 0,
    };
    m.audio = Some(Audio {
        volume: 0.6,
        muted: false,
        sink: "combined_audio".into(),
        sinks: vec![
            Sink { name: "combined_audio".into(), label: "Simultaneous_Output".into() },
            Sink { name: "hdmi".into(), label: "HDMI".into() },
        ],
        mic_muted: Some(false),
    });
    m.battery = Some(Battery { percent: 73, plugged: false, charging: false, minutes: Some(194) });
    m.net = Some(Net::Wifi { ssid: "home network".into(), strength: 78 });
    m.dnd = Some(false);
    m.player = Some(Player {
        id: "/track/1".into(),
        title: "Resonance".into(),
        artist: "HOME".into(),
        album: "Odyssey".into(),
        playing: true,
        length: Duration::from_secs(212),
        position: Duration::from_secs(83),
        since: m.instant,
    });
    m.beat = 3;
    m
}

fn launcher(mode: Mode, query: &str) -> Launcher {
    let mut l = Launcher::new(History::default());
    let apps = [
        ("Aseprite", "Sprite Editor"),
        ("Blender", "3D modeler"),
        ("Files", "File Manager"),
        ("Firewall Configuration", "Network settings"),
        ("GNU Image Manipulation Program", "Image Editor"),
        ("htop", "Process Viewer"),
        ("kitty", "Terminal emulator"),
        ("OBS Studio", "Streaming/Recording Software"),
        ("Profile Manager", ""),
        ("Spotify", "Music Player"),
        ("Zen Browser", "Web Browser"),
    ];
    let pdfs = [
        ("Алгебра и геометрия - записки 2026", "~/Documents/uni/year-1/semester-2/lectures"),
        ("contract", "~/Documents"),
        ("The Rust Programming Language, 3rd Edition, with a very long subtitle", "~/books"),
    ];
    l.set_entries(Mode::Apps, apps.map(|(a, b)| entry(a, b)).to_vec());
    l.set_entries(Mode::Pdf, pdfs.map(|(a, b)| entry(a, b)).to_vec());
    let projects = [("the-food-app", "~/dev/work"), ("rusty-rails", "~/dev/uni/year-2")];
    let mut projects = projects.map(|(a, b)| entry(a, b));
    projects[0].open = true;
    l.set_entries(Mode::Projects, projects.to_vec());
    l.open(mode);
    query.chars().for_each(|c| l.insert(&c.to_string(), None));
    l
}

pub fn sample(name: &str) -> Result<(Model, Ui)> {
    let mut m = model();
    let mut ui = Ui::new(launcher(Mode::Apps, ""));
    ui.monitor = "eDP-1".into();
    let now = m.instant;
    let mut flash = |m: &Model, f| ui.show_flash(f, m, now);
    match name {
        "bar" => ui.command(Command::Peek, &m, now),
        "bar-vol" => {
            ui.command(Command::Peek, &m, now);
            ui.volume_changed(now);
        }
        "ws" | "ws-many" | "ws-call" | "ws-calls" | "ws-names" => {
            if name == "ws-calls" || name == "ws-names" {
                m.battery.as_mut().unwrap().percent = 14;
                let shown = if name == "ws-calls" { ["2", "3"] } else { ["mail 2", "mail 3"] };
                m.hypr.monitors.iter_mut().zip(shown).for_each(|(m, w)| m.workspace = w.into());
                m.hypr.workspaces = (1..=10)
                    .map(|id| Workspace {
                        name: if name == "ws-calls" {
                            id.to_string()
                        } else {
                            format!("mail {id}")
                        },
                        monitor: "eDP-1".into(),
                        apps: vec!["google-chrome".into(), "kitty".into()],
                        urgent: (id > 6).then(|| "google-chrome".into()),
                    })
                    .collect();
            }
            if name == "ws-call" {
                m.hypr.workspaces[3].urgent = Some("discord".into());
                m.battery.as_mut().unwrap().percent = 14;
            }
            if name == "ws-many" {
                m.hypr.workspaces.extend((6..=10).map(|id| Workspace {
                    name: id.to_string(),
                    monitor: "eDP-1".into(),
                    apps: vec!["some-long-app-name".into()],
                    urgent: None,
                }));
            }
            ui.command(Command::Hold, &m, now);
            ui.workspace_changed(&m, now);
        }
        "bar-quiet" | "bar-quiet-vol" => {
            m.player = None;
            m.audio.as_mut().unwrap().volume = 0.63;
            ui.command(Command::Peek, &m, now);
            if name == "bar-quiet-vol" {
                ui.volume_changed(now);
            }
        }
        "bar-bare-vol" => {
            m.player = None;
            m.battery = None;
            m.net = None;
            m.hypr.layouts.truncate(1);
            ui.command(Command::Peek, &m, now);
            ui.volume_changed(now);
        }
        "bar-long" => {
            let p = m.player.as_mut().unwrap();
            p.title = "Лебедово езеро, оп. 20, действие II, № 10".into();
            p.artist = "Софийска филхармония и гости".into();
            m.timer = Some(Timer::Running(m.unix + 5077));
            m.dnd = Some(true);
            m.hypr.layout = 1;
            ui.command(Command::Peek, &m, now);
        }
        "bar-bare" => {
            m.player = None;
            m.battery = None;
            m.net = None;
            m.audio = None;
            m.dnd = None;
            ui.command(Command::Peek, &m, now);
        }
        "vol" => flash(&m, Flash::Volume),
        "mute" => {
            m.audio.as_mut().unwrap().muted = true;
            flash(&m, Flash::Volume);
        }
        "light" => flash(&m, Flash::Brightness(0.35)),
        "lang" => {
            m.hypr.layout = 1;
            flash(&m, Flash::Layout);
        }
        "dnd" => flash(&m, Flash::Dnd(true)),
        "power" => flash(&m, Flash::Power { plugged: true, percent: 73 }),
        "low" => flash(&m, Flash::BatteryLow(10)),
        "net" => flash(&m, Flash::Net),
        "track" => flash(&m, Flash::Track),
        "timer" => flash(&m, Flash::TimerDone),
        "timer-on" => {
            m.timer = Some(Timer::Paused(2232));
            flash(&m, Flash::Timer);
        }
        "call" => {
            flash(&m, Flash::Urgent { app: "discord".into(), workspace: "5".into(), more: 0 });
        }
        "calls" => {
            flash(&m, Flash::Urgent { app: "zen".into(), workspace: "magic".into(), more: 2 });
        }
        "time" => {
            m.timer = Some(Timer::Running(m.unix + 5077));
            ui.command(Command::Panel(Some(Slide::Time)), &m, now);
        }
        "out" => flash(&m, Flash::Output),
        "music-none" => {
            m.player = None;
            ui.command(Command::Panel(Some(Slide::Music)), &m, now);
        }
        "sound-many" => {
            let audio = m.audio.as_mut().unwrap();
            (audio.volume, audio.mic_muted, audio.sink) = (1.2, Some(true), "speaker".into());
            let label = "Raptor Lake-P/U/H cAVS Speaker".into();
            audio.sinks.push(Sink { name: "speaker".into(), label });
            ui.command(Command::Panel(Some(Slide::Sound)), &m, now);
            ui.focus(PanelItem::Output);
        }
        "time-month" => {
            ui.command(Command::Panel(Some(Slide::Time)), &m, now);
            ui.turn_month(2);
            ui.focus(PanelItem::Timer);
        }
        "system-dnd" => {
            (m.dnd, m.hypr.layout) = (Some(true), 1);
            ui.command(Command::Panel(Some(Slide::System)), &m, now);
            ui.focus(PanelItem::Dnd);
        }
        "system-plugged" => {
            m.hypr.layouts.push("de".into());
            m.hypr.layout = 2;
            m.net = Some(Net::Wired);
            m.battery =
                Some(Battery { percent: 100, plugged: true, charging: false, minutes: None });
            ui.command(Command::Panel(Some(Slide::System)), &m, now);
        }
        "system-low" => {
            m.net = Some(Net::Offline);
            m.battery =
                Some(Battery { percent: 9, plugged: false, charging: false, minutes: Some(21) });
            ui.command(Command::Panel(Some(Slide::System)), &m, now);
        }
        "system-lone" => {
            m.hypr.layouts.truncate(1);
            m.battery = None;
            m.net = Some(Net::Wifi { ssid: "VIVACOM_FiberNet_5G_extended".into(), strength: 41 });
            ui.command(Command::Panel(Some(Slide::System)), &m, now);
        }
        "system-few" => {
            (m.battery, m.net) = (None, None);
            ui.command(Command::Panel(Some(Slide::System)), &m, now);
        }
        "system-many" => {
            m.hypr.layouts = ["us", "bg", "de", "gr", "fr"].map(String::from).to_vec();
            m.dnd = None;
            m.net = Some(Net::Wifi { ssid: "VIVACOM_FiberNet_5G_extended".into(), strength: 92 });
            m.battery =
                Some(Battery { percent: 100, plugged: false, charging: false, minutes: Some(362) });
            ui.command(Command::Panel(Some(Slide::System)), &m, now);
        }
        "time-early" => {
            m.now = date(2027, 2, 3).at(9, 5, 0, 0);
            m.timer = Some(Timer::Paused(2232));
            ui.command(Command::Panel(Some(Slide::Time)), &m, now);
        }
        "echo" => {
            ui.command(Command::Panel(Some(Slide::Time)), &m, now);
            ui.show_flash(Flash::Volume, &m, now);
        }
        "music" | "sound" | "system" => ui.command(Command::Panel(Slide::parse(name)), &m, now),
        "apps" => {
            ui.launcher = launcher(Mode::Apps, "");
            ui.command(Command::Launch(Mode::Apps), &m, now);
            "fi".chars().for_each(|c| ui.launcher.insert(&c.to_string(), None));
        }
        "pdf" => ui.command(Command::Launch(Mode::Pdf), &m, now),
        "projects" => ui.command(Command::Launch(Mode::Projects), &m, now),
        "empty" => {
            ui.command(Command::Launch(Mode::Apps), &m, now);
            "zzz".chars().for_each(|c| ui.launcher.insert(&c.to_string(), None));
        }
        _ => bail!("unknown view {name:?}, expected one of: all {}", SAMPLES.join(" ")),
    }
    Ok((m, ui))
}

/// Render `name` as it looks `at` after it starts to open.
fn render(name: &str, at: Option<Duration>, config: &Config, fonts: &mut Fonts) -> Result<Vec<u8>> {
    let (model, ui) = sample(name)?;
    let mut scene = views::scene(&ui, &model, &config.colors);
    scene.border = config.border();
    let mut frame = scene.frame_target(fonts.cell());
    let mut top = config.top as f32;
    let mut reveal = 1.0;
    if let Some(at) = at {
        let start = crate::shell::closed_frame(fonts.cell());
        let run = |from: i32, to: i32| {
            let mut s = Spring::at(from as f32);
            s.aim(to as f32);
            s.step(at.as_secs_f32());
            s.px()
        };
        top = run(-start.h, config.top) as f32;
        frame.w = run(start.w, frame.w);
        frame.h = run(start.h, frame.h);
        reveal = crate::shell::reveal(at);
    }

    let mut data = vec![0; (W * H * 4) as usize];
    let mut canvas = Canvas::new(&mut data, W, H);
    let paint = Paint {
        scene: &scene,
        theme: &config.colors,
        frame,
        centre: W / 2,
        top: top as i32,
        reveal,
        shift: 0,
        cursor_on: true,
        gauge: None,
        hover: None,
        radius: config.radius,
        opacity: 1.0,
    };
    paint.draw(&mut canvas, fonts);
    // Put it on a stand-in for a window below, to judge contrast against.
    for (i, px) in data.chunks_exact_mut(4).enumerate() {
        let v = 0x30 + (i as i32 / W * 0x18 / H) as u32;
        let rest = 255 - px[3] as u32;
        for (c, below) in px.iter_mut().zip([v + 12, v + 6, v, 255]) {
            *c = (*c as u32 + below * rest / 255) as u8;
        }
    }
    Ok(data)
}

fn save(path: &Path, bgra: &[u8]) -> Result<()> {
    let rgb: Vec<u8> = bgra.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]).collect();
    let file = File::create(path).with_context(|| format!("cannot write {}", path.display()))?;
    let mut png = png::Encoder::new(BufWriter::new(file), W as u32, H as u32);
    png.set_color(png::ColorType::Rgb);
    png.write_header()?.write_image_data(&rgb)?;
    Ok(())
}

pub fn run(name: &str, out: &Path, at: Option<Duration>, config: &Config) -> Result<()> {
    let mut fonts = Fonts::new(&config.font, &config.icon_font, config.font_size);
    if name != "all" {
        return save(out, &render(name, at, config, &mut fonts)?);
    }
    std::fs::create_dir_all(out)?;
    let start = Instant::now();
    for name in SAMPLES {
        save(&out.join(format!("{name}.png")), &render(name, at, config, &mut fonts)?)?;
    }
    println!("{} views in {:?}", SAMPLES.len(), start.elapsed());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No view may draw past its own box, whatever the data.
    #[test]
    fn every_sample_fits_its_box() {
        for name in SAMPLES {
            let (model, ui) = sample(name).unwrap();
            let s = views::scene(&ui, &model, &Config::default().colors);
            assert!(s.cols > 0 && s.rows > 0.0, "{name} is empty");
            assert!(s.cols <= 96, "{name} is {} cells wide", s.cols);
            for op in &s.ops {
                if let crate::render::scene::Op::Text { col, row, text, .. } = op {
                    let end = col + crate::render::cells(text.trim_end()) as f32;
                    assert!(
                        end <= s.cols as f32 + 0.01,
                        "{name}: {text:?} ends at {end}/{}",
                        s.cols
                    );
                    assert!(row + 1.0 <= s.rows + 0.01, "{name}: {text:?} is below the box");
                }
            }
            for h in &s.hits {
                assert!(h.col + h.cols <= s.cols as f32 + 1.01, "{name}: {h:?}");
            }
        }
    }
}
