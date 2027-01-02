//! Renders views with sample data to PNG files, without a compositor.

use std::{
    fs::File,
    io::BufWriter,
    path::Path,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use jiff::{civil::date, tz::TimeZone};

use crate::{
    anim::Spring,
    config::Config,
    habits::{Habits, Hours, WeekStart},
    ical::{Appointment, When},
    launch::{self, Clips, Entry, History, Launcher, Mode, Window},
    line::Line,
    notes::{Note, Urgency},
    render::{Canvas, Fonts, Rgb, scene::Paint},
    state::*,
    tabs::{self, Trouble},
    update, views,
};

pub const SAMPLES: [&str; 143] = [
    "bar",
    "ws",
    "ws-many",
    "ws-call",
    "ws-calls",
    "ws-names",
    "call",
    "calls",
    "timer-on",
    "timer-set",
    "timer-none",
    "timer-typed",
    "timer-typed-min",
    "timer-run",
    "timer-paused",
    "timer-long",
    "bar-quiet",
    "bar-long",
    "bar-bare",
    "vol",
    "vol-push",
    "vol-pushed",
    "vol-broke",
    "vol-max",
    "sound-over",
    "bar-vol-over",
    "mute",
    "light",
    "lang",
    "dnd",
    "power",
    "low",
    "net",
    "wrong",
    "track",
    "timer",
    "music",
    "sound",
    "time",
    "system",
    "load",
    "load-hot",
    "load-lone",
    "load-start",
    "own-plain",
    "own-weather",
    "own-crypto",
    "own-long",
    "own-wait",
    "own-failed",
    "own-missing",
    "system-light",
    "system-bt",
    "system-bt-only",
    "system-most",
    "sum",
    "windows",
    "restart",
    "clipboard",
    "bar-vol",
    "bar-quiet-vol",
    "bar-bare-vol",
    "out",
    "music-none",
    "sound-many",
    "sound-no-mic",
    "time-month",
    "plans",
    "plans-next",
    "plans-focus",
    "plans-long",
    "plans-many",
    "plans-most",
    "plans-none",
    "plans-month",
    "plans-over",
    "time-early",
    "us-bar",
    "us-ws",
    "us-time",
    "us-timer-run",
    "us-plans",
    "us-plans-focus",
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
    "help",
    "help-panel",
    "help-launcher",
    "help-mixed",
    "help-own",
    "help-none",
    "empty",
    "note",
    "note-short",
    "note-short-read",
    "note-read",
    "note-many",
    "note-critical",
    "note-bare",
    "note-long",
    "note-cut",
    "note-update",
    "note-update-read",
    "note-most",
    "inbox-most",
    "echo-note",
    "inbox",
    "inbox-one",
    "inbox-few",
    "inbox-action",
    "inbox-critical",
    "inbox-empty",
    "bar-unread",
    "bar-unread-dnd",
    "bar-unread-vol",
    "welcome",
    "welcome-none",
    "hint-music",
    "hint-music-none",
    "hint-sound",
    "hint-sound-many",
    "hint-time",
    "hint-plans",
    "hint-plans-focus",
    "hint-timer-set",
    "hint-system",
    "hint-system-light",
    "hint-system-bt",
    "hint-load",
    "hint-inbox",
    "hint-inbox-few",
    "hint-inbox-one",
    "hint-inbox-empty",
    "hint-apps",
    "hint-clipboard",
];

/// The keys from `contrib/hyprland.lua`.
const SHORTCUTS: [(&str, u32, &str); 21] = [
    ("apps", 64, "SPACE"),
    ("apps", 64, "R"),
    ("restart", 65, "W"),
    ("dnd", 64, "D"),
    ("pdf", 65, "P"),
    ("projects", 64, "G"),
    ("clipboard", 65, "V"),
    ("panel", 64, "I"),
    ("music", 64, "N"),
    ("sound", 64, "A"),
    ("time", 64, "T"),
    ("system", 64, "Y"),
    ("load", 64, "W"),
    ("peek", 64, "B"),
    ("lock", 65, "L"),
    ("timer", 65, "T"),
    ("open", 64, "O"),
    ("dismiss", 64, "X"),
    ("keys", 64, "slash"),
    ("hold", 64, "SUPER_L"),
    ("other", 64, "F1"),
];

const W: i32 = 940;
const H: i32 = 420;

/// Size of a picture on a monitor of the scale that the fonts are for.
fn picture(fonts: &Fonts) -> (i32, i32) {
    let cell = fonts.cell();
    (cell.px(W), cell.px(H))
}

/// Made-up notifications, the newest last.
fn notes(now: i64) -> Vec<Note> {
    let note = |id, ago: i64, app: &str, title: &str, body: &str, actions: &[&str]| Note {
        id,
        app: app.into(),
        title: title.into(),
        body: body.into(),
        actions: actions.iter().map(|a| (a.to_lowercase(), a.to_string())).collect(),
        default: true,
        at: now - ago,
        seen: ago > 3600,
        ..Note::default()
    };
    let long = "The nightly build failed after 48 minutes in step 7 of 9, while it packed the \
                assets. The log is at https://ci.example.org/builds/2026/12/31/nightly/71823/log\n\
                Three tests were skipped.\nПоследната успешна версия е от вторник, 29 декември.";
    vec![
        note(1, 90_000, "Calendar", "Dentist", "Tomorrow at 09:30", &["Snooze"]),
        note(2, 8000, "zen", "Download finished", "lecture-notes-week-12.pdf", &["Show in folder"]),
        note(
            3,
            7300,
            "org.gnome.SomeLongAppName",
            "Software updates are ready to install",
            "",
            &[],
        ),
        note(
            4,
            2400,
            "Mail",
            "Lunch on Friday?",
            "Are you free around one?",
            &["Reply", "Archive"],
        ),
        note(5, 900, "ci", "Build 71823 failed on the main branch of the-food-app", long, &[]),
        note(
            6,
            20,
            "discord",
            "Alex (#design, Isle)",
            "the rounded one looks great, can you send me the config when you are back?",
            &["Reply", "Mark as read"],
        ),
    ]
}

fn entry(title: &str, detail: &str) -> Entry {
    Entry { key: title.into(), title: title.into(), detail: detail.into(), ..Entry::default() }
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
            Sink { name: "combined_audio".into(), label: "Simultaneous Output".into() },
            Sink { name: "hdmi".into(), label: "HDMI".into() },
        ],
        mic_muted: Some(false),
    });
    m.battery = Some(Battery { percent: 73, plugged: false, charging: false, minutes: Some(194) });
    m.net = Some(Net::Wifi { ssid: "home network".into(), strength: 78 });
    m.brightness = Some(Light { level: 240, max: 1000 });
    m.dnd = Some(false);
    m.player = Some(Player {
        app: "spotifast".into(),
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

/// A month at a university.
fn plan(m: &mut Model) {
    let uni = Rgb(0x16, 0xa7, 0x65);
    let own = Rgb(0xff, 0xad, 0x46);
    let holidays = Rgb(0x9f, 0xe1, 0xe7);
    let zone = TimeZone::UTC;
    let mut all = Vec::new();
    let mut add = |(month, day), hours: Option<[(i8, i8); 2]>, title: &str, place: &str, color| {
        let day = date(if month == 12 { 2026 } else { 2027 }, month, day);
        let at = |(h, min)| zone.to_timestamp(day.at(h, min, 0, 0)).unwrap();
        let when = match hours {
            Some([from, to]) => When::Time(at(from), at(to)),
            None => When::Days(day, day),
        };
        all.push(Appointment { when, title: title.into(), place: place.into(), color });
    };
    let long = "Linear Algebra for pre-masters, lecture 7: eigenvalues, eigenvectors and why \
                anybody would want them";
    for day in [4, 11, 18, 25] {
        add((1, day), Some([(9, 0), (10, 45)]), "Programming in C", "HG 2.14", uni);
        add(
            (1, day),
            Some([(11, 0), (12, 45)]),
            "Operating Systems, tutorial",
            "Vrijhof 2, room 5.118",
            uni,
        );
        add(
            (1, day),
            Some([(13, 45), (15, 30)]),
            long,
            "Auditorium 4, main building, second floor on the left",
            uni,
        );
    }
    for (day, hour) in
        [(6, 9), (6, 11), (6, 13), (6, 15), (6, 17), (6, 19), (13, 9), (20, 9), (28, 9)]
    {
        add((1, day), Some([(hour, 0), (hour + 1, 45)]), "Discrete Mathematics", "Flux 1.02", uni);
    }
    add((1, 15), Some([(20, 0), (23, 0)]), "Вечеря с Мария", "", own);
    add((1, 1), None, "Нова година", "", holidays);
    add((12, 31), None, "New Year's Eve", "", holidays);
    add((12, 31), Some([(21, 0), (23, 30)]), "Party", "At home", own);
    add((2, 9), Some([(9, 0), (12, 0)]), "Exam: Programming in C", "Sporthal", own);
    add((3, 3), None, "Ден на Освобождението", "", holidays);
    m.agenda.set(all);
}

pub fn sample(name: &str) -> Result<(Model, Ui)> {
    if let Some(name) = name.strip_prefix("us-") {
        let (mut m, ui) = sample(name)?;
        m.habits = Habits { hours: Hours::Twelve, week: WeekStart::Sunday };
        return Ok((m, ui));
    }
    if let Some(name) = name.strip_prefix("hint-") {
        // The same after a moment without a key.
        let (m, mut ui) = sample(name)?;
        ui.hinted = true;
        return Ok((m, ui));
    }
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
            ui.workspace_changed(&m, true, now);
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
        "vol-push" | "vol-pushed" | "vol-broke" | "vol-max" | "sound-over" | "bar-vol-over" => {
            m.audio.as_mut().unwrap().volume = 1.0;
            let pushes = match name {
                "vol-push" => 1,
                "vol-pushed" => 2,
                "vol-broke" => 3,
                "vol-max" => 20,
                _ => 8,
            };
            for i in 0..pushes {
                let at = now + Duration::from_millis(200 * i);
                let (to, _) = m.turn_volume(m.audio.as_ref().unwrap().stepped(5), at);
                m.audio.as_mut().unwrap().volume = to;
            }
            match name {
                "sound-over" => ui.command(Command::Panel(Some(Slide::Sound)), &m, now),
                "bar-vol-over" => {
                    ui.command(Command::Peek, &m, now);
                    ui.volume_changed(now);
                }
                _ => ui.show_flash(Flash::Volume, &m, now),
            }
        }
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
        "wrong" => {
            let why = "config.toml, line 47: clipboard needs keys, as in \"SUPER + R\", or false";
            flash(&m, Flash::Failed(why.into()));
        }
        "track" => flash(&m, Flash::Track),
        "timer" => flash(&m, Flash::TimerDone),
        "timer-on" => {
            m.timer = Some(Timer::Paused(2232));
            flash(&m, Flash::Timer);
        }
        "timer-set" | "timer-none" | "timer-typed" | "timer-typed-min" | "timer-run"
        | "timer-paused" | "timer-long" => {
            let config = Config::default();
            (ui.minutes, ui.presets) = (config.timer_minutes, config.timer_presets);
            match name {
                "timer-run" => m.set_timer(Some(Timer::Running(m.unix + 1500))),
                "timer-paused" => m.set_timer(Some(Timer::Paused(600))),
                "timer-long" => m.set_timer(Some(Timer::Running(m.unix + 41_000))),
                _ => None,
            };
            m.unix += 378;
            ui.command(Command::Panel(Some(Slide::Timer)), &m, now);
            match name {
                "timer-typed" => "1:30".chars().for_each(|c| ui.type_time(c)),
                "timer-typed-min" => "90".chars().for_each(|c| ui.type_time(c)),
                "timer-none" => ui.type_time('0'),
                _ => {}
            }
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
            (audio.volume, audio.mic_muted, audio.sink) = (1.2, Some(true), "usb".into());
            audio.sinks.push(Sink { name: "usb".into(), label: "Scarlett Solo 3rd Gen.".into() });
            ui.command(Command::Panel(Some(Slide::Sound)), &m, now);
            ui.focus(PanelItem::Output);
        }
        "sound-no-mic" => {
            m.audio.as_mut().unwrap().mic_muted = None;
            ui.command(Command::Panel(Some(Slide::Sound)), &m, now);
        }
        "plans" | "plans-next" | "plans-focus" | "plans-long" | "plans-many" | "plans-most"
        | "plans-none" | "plans-month" | "plans-over" => {
            m.now = date(2027, 1, 4).at(10, 12, 0, 0);
            plan(&mut m);
            if name == "plans-next" {
                m.now = date(2027, 1, 8).at(18, 42, 0, 0);
            }
            ui.command(Command::Panel(Some(Slide::Time)), &m, now);
            match name {
                "plans-focus" => ui.focus(PanelItem::Plan(1)),
                "plans-long" => ui.focus(PanelItem::Plan(2)),
                "plans-many" => ui.pick_day(date(2027, 1, 6), &m),
                "plans-most" => {
                    ui.pick_day(date(2027, 1, 6), &m);
                    ui.focus(PanelItem::Plan(1));
                }
                "plans-none" => {
                    ui.pick_day(date(2027, 1, 9), &m);
                    ui.focus(PanelItem::Plan(0));
                }
                "plans-month" => ui.turn_month(1),
                "plans-over" => {
                    ui.pick_day(date(2026, 12, 31), &m);
                    ui.focus(PanelItem::Plan(1));
                }
                _ => {}
            }
        }
        "time-month" => {
            ui.command(Command::Panel(Some(Slide::Time)), &m, now);
            ui.turn_month(2);
        }
        "system-bt" | "system-bt-only" | "system-most" => {
            let device = |name: &str, battery, connected| Device {
                path: name.into(),
                name: name.into(),
                battery,
                connected,
                busy: false,
            };
            m.devices = vec![
                device("Keychron K3", Some(64), true),
                device("Kitchen speaker with a long name", None, false),
                device("WH-1000XM4", Some(100), true),
            ];
            m.devices[1].busy = true;
            if name == "system-bt-only" {
                (m.battery, m.net, m.dnd, m.brightness) = (None, None, None, None);
                m.hypr.layouts.pop();
            }
            ui.command(Command::Panel(Some(Slide::System)), &m, now);
            ui.focus(PanelItem::Device(0));
            if name == "system-most" {
                m.devices.push(device("MX Master 3S", Some(40), true));
                ui.focus(PanelItem::Device(3));
            }
        }
        "sum" | "windows" | "restart" => {
            let mut apps = vec![
                Entry { names: vec!["zen".into()], ..entry("Zen Browser", "Web Browser") },
                entry("Files", "File Manager"),
            ];
            let window = |title: &str, place: &str| Window {
                address: title.into(),
                class: "zen".into(),
                title: title.into(),
                place: place.into(),
            };
            let open = vec![
                window("layer-shell protocol — Zen Browser", "zen on 3"),
                window("Timetable 2026/27 — Zen Browser", "zen on 1"),
            ];
            launch::add_windows(&mut apps, open);
            apps.extend(launch::commands(&Config::default().commands));
            ui.launcher.set_entries(Mode::Apps, apps);
            ui.command(Command::Launch(Mode::Apps), &m, now);
            let typed = match name {
                "sum" => "1200*0.2",
                "windows" => "zen",
                _ => "rest",
            };
            typed.chars().for_each(|c| ui.launcher.insert(&c.to_string(), None));
            if name == "restart" {
                ui.launcher.confirm(now);
            }
        }
        "clipboard" => {
            let mut clips = Clips::default();
            for (text, ago) in [
                ("https://wayland.app/protocols/ext-data-control-v1", 86400),
                ("    fn total(&self) -> usize {\n        self.found.len()\n    }\n", 7300),
                ("Среща в четвъртък, 14:00, зала 325", 640),
                ("git log --oneline --graph --decorate --all --since='two weeks ago' -- src", 190),
                ("240", 5),
            ] {
                clips.add(text.into(), m.unix - ago);
            }
            ui.launcher.set_entries(Mode::Clipboard, clips.entries(m.unix));
            ui.command(Command::Launch(Mode::Clipboard), &m, now);
        }
        "system-light" => {
            ui.command(Command::Panel(Some(Slide::System)), &m, now);
            ui.focus(PanelItem::Light);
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
            (m.battery, m.brightness) = (None, None);
            m.net = Some(Net::Wifi { ssid: "VIVACOM_FiberNet_5G_extended".into(), strength: 41 });
            ui.command(Command::Panel(Some(Slide::System)), &m, now);
        }
        "system-few" => {
            (m.battery, m.net, m.brightness) = (None, None, None);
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
        "note" | "note-short" | "note-short-read" | "note-read" | "note-many" | "note-critical"
        | "note-bare" | "note-long" | "note-cut" | "note-update" | "note-update-read"
        | "echo-note" => {
            let mut all = notes(m.unix);
            m.shortcuts = SHORTCUTS.map(shortcut).to_vec();
            if name.starts_with("note-short") {
                let note = Note {
                    title: "Time's up!".into(),
                    body: "Take a break.".into(),
                    ..all[0].clone()
                };
                all.push(Note { id: 7, app: "timer".into(), ..note });
            }
            if name == "note-critical" {
                let title = "Disk almost full".into();
                let body = "Only 1.2 GB left on /home".into();
                let note = Note { title, body, urgency: Urgency::Critical, ..all[0].clone() };
                all.push(Note { id: 7, app: "disk".into(), ..note });
            }
            if name == "note-bare" {
                let title = "ok".into();
                all.push(Note { id: 7, app: "x".into(), title, ..Note::default() });
            }
            if name.starts_with("note-update") {
                all.push(Note { id: 7, ..update::sample() });
            }
            if name == "note-cut" {
                let body = "Are you free around one? There is a new place next to the station, \
                            and they have a table for four."
                    .into();
                all.push(Note { id: 7, body, ..all[3].clone() });
            }
            if name == "note-long" {
                all.truncate(5);
            }
            if name == "echo-note" {
                ui.command(Command::Panel(Some(Slide::Time)), &m, now);
            }
            let last = all.last().unwrap().id;
            m.notes = all;
            if name == "note-many" {
                ui.show_note(4, &m, now);
                ui.show_note(5, &m, now);
            }
            ui.show_note(last, &m, now);
            if name.ends_with("-read") || name == "note-long" {
                ui.island_hover();
            }
        }
        "note-most" | "inbox-most" => {
            let mut all = notes(m.unix);
            let actions =
                ["Mark as read", "Archive it", "Snooze for a day", "Reply", "Block", "Mute"];
            let title =
                "A title that is far too long for one line, and then some more of it".into();
            all.push(Note {
                id: 7,
                title,
                body: "Words that go on and on. ".repeat(40),
                actions: actions.map(|a| (a.into(), a.into())).to_vec(),
                ..all[5].clone()
            });
            m.notes = all;
            if name == "note-most" {
                m.shortcuts = SHORTCUTS.map(shortcut).to_vec();
                ui.show_note(7, &m, now);
                ui.island_hover();
            } else {
                ui.command(Command::Panel(Some(Slide::Inbox)), &m, now);
                (0..6).for_each(|_| ui.step_item(1, 0, &m));
            }
        }
        "inbox" | "inbox-one" | "inbox-few" | "inbox-action" | "inbox-critical" | "inbox-empty" => {
            m.inbox = true;
            m.notes = notes(m.unix);
            match name {
                "inbox-one" => drop(m.notes.drain(1..)),
                "inbox-few" => drop(m.notes.drain(..3)),
                "inbox-critical" => m.notes[5].urgency = Urgency::Critical,
                "inbox-empty" => m.notes.clear(),
                _ => {}
            }
            ui.command(Command::Panel(Some(Slide::Inbox)), &m, now);
            if name == "inbox-few" {
                ui.step_item(0, 1, &m);
            }
            if name == "inbox-action" {
                ui.step_item(1, 0, &m);
            }
        }
        "bar-unread" | "bar-unread-dnd" | "bar-unread-vol" => {
            m.player = None;
            m.notes = notes(m.unix);
            m.dnd = Some(name == "bar-unread-dnd");
            ui.command(Command::Peek, &m, now);
            if name == "bar-unread-vol" {
                ui.volume_changed(now);
            }
        }
        "load" | "load-hot" | "load-lone" | "load-start" => {
            let chip = |busy, heat| Chip { busy: Some(busy), heat: Some(heat), asleep: false };
            let asleep = Chip { asleep: true, ..Chip::default() };
            m.load = match name {
                "load" => Load { cpu: chip(0.23, 52), gpu: Some(chip(0.08, 46)) },
                "load-hot" => Load { cpu: chip(1.0, 100), gpu: Some(chip(0.97, 83)) },
                "load-lone" => Load { cpu: chip(0.04, 44), gpu: Some(asleep) },
                _ => Load { gpu: Some(Chip::default()), ..Load::default() },
            };
            ui.command(Command::Panel(Some(Slide::Load)), &m, now);
        }
        "own-plain" | "own-weather" | "own-crypto" | "own-long" | "own-wait" | "own-failed"
        | "own-missing" => {
            let (tab, page) = own(name);
            m.pages.insert(tab, page);
            ui.tabs = vec![Slide::Time, Slide::Music, Slide::Own(tab), Slide::Inbox];
            ui.command(Command::Panel(Some(Slide::Own(tab))), &m, now);
        }
        "music" | "sound" | "system" => ui.command(Command::Panel(Slide::parse(name)), &m, now),
        "apps" => {
            ui.launcher = launcher(Mode::Apps, "");
            ui.command(Command::Launch(Mode::Apps), &m, now);
            "fi".chars().for_each(|c| ui.launcher.insert(&c.to_string(), None));
        }
        "pdf" => ui.command(Command::Launch(Mode::Pdf), &m, now),
        "projects" => ui.command(Command::Launch(Mode::Projects), &m, now),
        "welcome" | "welcome-none" => {
            if name == "welcome" {
                m.shortcuts = SHORTCUTS.map(shortcut).to_vec();
            }
            flash(&m, Flash::Welcome);
        }
        "help" | "help-mixed" | "help-own" | "help-none" => {
            m.shortcuts = match name {
                "help-none" => Vec::new(),
                _ => SHORTCUTS.map(shortcut).to_vec(),
            };
            if name == "help-mixed" {
                m.shortcuts.push(shortcut(("inbox", 12, "Return")));
            }
            if name == "help-own" {
                let tabs = ["a-name-that-goes-on", "crypto", "disks", "mail", "updates", "weather"];
                m.shortcuts.extend(tabs.iter().zip("ACKMUE".chars()).map(|(tab, key)| Shortcut {
                    tab: Some(tab),
                    ..shortcut((tab, 65, &key.to_string()))
                }));
            }
            ui.command(Command::Keys, &m, now);
        }
        "help-panel" => {
            ui.command(Command::Panel(None), &m, now);
            ui.command(Command::Keys, &m, now);
        }
        "help-launcher" => {
            ui.command(Command::Launch(Mode::Apps), &m, now);
            ui.command(Command::Keys, &m, now);
        }
        "empty" => {
            ui.command(Command::Launch(Mode::Apps), &m, now);
            "zzz".chars().for_each(|c| ui.launcher.insert(&c.to_string(), None));
        }
        _ => bail!("unknown view {name:?}, expected one of: all {}", SAMPLES.join(" ")),
    }
    Ok((m, ui))
}

/// Tabs of the user.
fn own(name: &str) -> (&'static str, Page) {
    let printed = |text: &str| Page::Lines(tabs::read(text));
    let failed = |what, why| Page::Failed(Trouble::new(what, why));
    match name {
        "own-plain" => ("system", printed("updates\t12\ndisk\t42%\nup\t3 days\n")),
        "own-weather" => ("weather", printed(include_str!("../assets/tabs/weather.txt"))),
        "own-crypto" => ("crypto", printed(include_str!("../assets/tabs/crypto.txt"))),
        "own-long" => {
            let line = "a label that is far too long for a line\t\u{1b}[1mvalue\n";
            ("a-name-that-goes-on-and-on-forever", printed(&line.repeat(20)))
        }
        "own-wait" => ("weather", Page::Waiting),
        "own-failed" => {
            let why = "curl: (6) Could not resolve host: api.open-meteo.com";
            ("weather", failed("weather.10m.sh failed", why))
        }
        _ => ("weather", failed("there is no weather yet", "in ~/.config/isle/tabs")),
    }
}

fn shortcut((command, mods, name): (&str, u32, &str)) -> Shortcut {
    Shortcut { command: command.into(), mods, name: name.into(), tab: None }
}

/// Render `name` as it looks `at` after it starts to open.
fn render(name: &str, at: Option<Duration>, config: &Config, fonts: &mut Fonts) -> Result<Vec<u8>> {
    let (model, ui) = sample(name)?;
    let mut scene = views::scene(&ui, &model, &config.colors);
    scene.border = config.border();
    scene.style = config.style;
    let mut frame = scene.frame_target(fonts.cell());
    let scale = fonts.cell().scale;
    let below = fonts.cell().px(config.top);
    let mut top = below as f32;
    let (mut reveal, mut grown) = (1.0, 1.0);
    let line = Line::new(&model.hypr, &ui.monitor).at(model.clock(), fonts);
    if let Some(at) = at {
        let start = line.rect(0);
        let run = |from: i32, to: i32| {
            let mut s = Spring::at(from as f32);
            s.aim(to as f32);
            s.step(at.as_secs_f32() * crate::motion::PACE);
            s.px()
        };
        top = run(0, below) as f32;
        grown = run(0, crate::motion::GROWN) as f32 / crate::motion::GROWN as f32;
        frame.w = run(start.w, frame.w);
        frame.h = run(start.h, frame.h);
        if ui.view() != View::Workspaces {
            reveal = crate::motion::reveal(at);
        }
    }

    let (w, h) = picture(fonts);
    let mut data = vec![0; (w * h * 4) as usize];
    let mut canvas = Canvas::new(&mut data, w, h);
    let paint = Paint {
        scene: &scene,
        theme: &config.colors,
        frame,
        centre: w / 2,
        top: top as i32,
        reveal,
        shift: 0,
        cursor_on: true,
        gauges: &[],
        hinted: 1.0,
        shine: Some(0.45),
        hover: None,
        radius: config.radius,
        scale,
        line: &line,
        grown,
    };
    paint.draw(&mut canvas, fonts);
    on_window(&mut data, (w, h), config.colors.is_light());
    Ok(data)
}

/// Put a picture on a stand-in for a window below, to judge contrast against.
fn on_window(data: &mut [u8], (w, h): (i32, i32), light: bool) {
    let darkest = if light { 0xD8 } else { 0x30 };
    for (i, px) in data.chunks_exact_mut(4).enumerate() {
        let v = darkest + (i as i32 / w * 0x18 / h) as u32;
        let rest = 255 - px[3] as u32;
        for (c, below) in px.iter_mut().zip([v + 12, v + 6, v, 255]) {
            *c = (*c as u32 + below * rest / 255) as u8;
        }
    }
}

fn save(path: &Path, bgra: &[u8], (w, h): (i32, i32)) -> Result<()> {
    let rgb: Vec<u8> = bgra.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]).collect();
    let file = File::create(path).with_context(|| format!("cannot write {}", path.display()))?;
    let mut png = png::Encoder::new(BufWriter::new(file), w as u32, h as u32);
    png.set_color(png::ColorType::Rgb);
    png.write_header()?.write_image_data(&rgb)?;
    Ok(())
}

pub fn run(
    name: &str,
    out: &Path,
    at: Option<Duration>,
    scale: f32,
    config: &Config,
) -> Result<()> {
    let mut fonts = Fonts::new(config.font(), &config.icon_font, config.font_size);
    fonts.scale_to(scale);
    let size = picture(&fonts);
    if name != "all" {
        return save(out, &render(name, at, config, &mut fonts)?, size);
    }
    std::fs::create_dir_all(out)?;
    let start = Instant::now();
    for name in SAMPLES {
        save(&out.join(format!("{name}.png")), &render(name, at, config, &mut fonts)?, size)?;
    }
    println!("{} views in {:?}", SAMPLES.len(), start.elapsed());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::theme::Vibe;

    /// The usual settings, and some with a font that is not on the grid.
    fn configs() -> impl Iterator<Item = Config> {
        let font = crate::render::text::sans();
        let free = font.map(|font| Config { font: Some(font), ..Config::default() });
        let clean = Config { look: Vibe::Clean, ..Config::default() }.checked();
        [Some(Config::default()), free, Some(clean)].into_iter().flatten()
    }

    /// The island takes over from the line, and the other way round. Nobody may
    /// see the moment when that happens.
    #[test]
    fn every_view_starts_as_the_line() {
        configs().for_each(|config| each_view_starts_as_the_line(&config));
    }

    fn each_view_starts_as_the_line(config: &Config) {
        let mut fonts = Fonts::new(config.font(), &config.icon_font, config.font_size);
        let scales = [1.0, 1.25, 1.5, 2.0].into_iter().cycle();
        let all = SAMPLES.iter().zip(scales).chain(SAMPLES.iter().map(|name| (name, 1.0)));
        for (name, scale) in all {
            fonts.scale_to(scale);
            let (w, h) = picture(&fonts);
            let (model, ui) = sample(name).unwrap();
            let line = Line::new(&model.hypr, &ui.monitor).at(model.clock(), &fonts);
            let mut expected = vec![0; (w * h * 4) as usize];
            line.draw(&mut Canvas::new(&mut expected, w, h), &mut fonts, w, &config.colors);
            on_window(&mut expected, (w, h), false);
            let start = render(name, Some(Duration::ZERO), config, &mut fonts).unwrap();
            let wrong = start.iter().zip(&expected).position(|(a, b)| a != b);
            let wrong = wrong.map(|at| (at as i32 / 4 % w, at as i32 / 4 / w));
            assert_eq!(wrong, None, "{name} does not start as the line there at {scale}");
        }
    }

    /// Whatever it looks like, it may not panic on a tiny box.
    #[test]
    fn every_view_grows_with_any_border() {
        let all =
            configs().flat_map(|config| [0.0, 14.0, 40.0].map(|radius| (radius, config.clone())));
        for (radius, config) in all {
            let config = Config { radius, ..config.clone() };
            let mut fonts = Fonts::new(config.font(), &config.icon_font, config.font_size);
            for (at, name) in SAMPLES.iter().enumerate() {
                fonts.scale_to([1.0, 1.5, 0.5, 2.0][at % 4]);
                let at = Duration::from_millis(at as u64 * 7 % 180);
                render(name, Some(at), &config, &mut fonts).unwrap();
            }
        }
    }

    /// No view may draw past its own box, whatever the data.
    #[test]
    fn every_sample_fits_its_box() {
        configs().for_each(|config| each_sample_fits_its_box(&config));
    }

    fn each_sample_fits_its_box(config: &Config) {
        let mut fonts = Fonts::new(config.font(), &config.icon_font, config.font_size);
        for (at, name) in SAMPLES.iter().enumerate() {
            fonts.scale_to([1.0, 1.25, 1.6, 2.0][at % 4]);
            let cell = fonts.cell();
            let top = cell.px(config.top);
            let (model, ui) = sample(name).unwrap();
            let mut s = views::scene(&ui, &model, &config.colors);
            s.border = config.border();
            s.style = config.style;
            assert!(s.cols > 0.0 && s.rows > 0.0, "{name} is empty");
            assert!(s.cols <= 96.0, "{name} is {} cells wide", s.cols);
            let (frame, (_, high)) = (s.frame_target(cell), crate::shell::size(cell, top));
            assert!(top + frame.h <= high, "{name} is {} pixels high", frame.h);
            // Bold is a little wider than the same text in a row of words, which is
            // about a pixel.
            let spare = if fonts.free() { 0.12 } else { 0.01 };
            for op in &s.ops {
                if let crate::render::scene::Op::Text { col, row, text, bold, on_grid, .. } = op {
                    let end =
                        col + fonts.run(text.trim_end(), *bold, *on_grid).wide / cell.w as f32;
                    assert!(end <= s.cols + spare, "{name}: {text:?} ends at {end}/{}", s.cols);
                    assert!(row + 1.0 <= s.rows + 0.01, "{name}: {text:?} is below the box");
                }
            }
            for h in &s.hits {
                assert!(h.col + h.cols <= s.cols + 1.0 + spare, "{name}: {h:?}");
            }
        }
    }

    /// Without a line there is no time that the content has to make way for.
    #[test]
    fn nothing_is_cut_off_without_a_line() {
        use crate::render::scene::Op;

        let config = Config::default();
        let mut fonts = Fonts::new(config.font(), &config.icon_font, config.font_size);
        let (w, h) = picture(&fonts);
        let mut seen = 0;
        for name in SAMPLES {
            let (model, ui) = sample(name).unwrap();
            let scene = views::scene(&ui, &model, &config.colors);
            // As the query of the launcher before anyone types.
            if !scene.ops.iter().any(|op| matches!(op, Op::Text { text, .. } if text.is_empty())) {
                continue;
            }
            seen += 1;
            let mut drawn = |grown: f32| {
                let paint = Paint {
                    scene: &scene,
                    theme: &config.colors,
                    frame: scene.frame_target(fonts.cell()),
                    centre: w / 2,
                    top: 10,
                    reveal: 1.0,
                    shift: 0,
                    cursor_on: true,
                    gauges: &[],
                    hinted: 1.0,
                    shine: None,
                    hover: None,
                    radius: config.radius,
                    scale: 1.0,
                    line: &Line::none(1.0),
                    grown,
                };
                let mut data = vec![0; (w * h * 4) as usize];
                paint.draw(&mut Canvas::new(&mut data, w, h), &mut fonts);
                let base = config.colors.base;
                let plain = [base.2, base.1, base.0, 255];
                data.chunks_exact(4).filter(|px| px[3] == 255 && **px != plain).count()
            };
            let (almost, whole) = (drawn(0.99), drawn(1.0));
            assert!(almost * 10 > whole * 9, "{name}: {almost} of {whole} pixels");
        }
        assert!(seen > 0);
    }

    /// Each picture on screen asks for a look at the next one. If that differed
    /// just because of the time in between, it would never come to rest.
    #[test]
    fn a_moment_later_every_view_looks_the_same() {
        let theme = &Config::default().colors;
        for name in SAMPLES {
            let (mut model, ui) = sample(name).unwrap();
            let before = views::scene(&ui, &model, theme);
            model.instant += Duration::from_millis(6);
            assert!(views::scene(&ui, &model, theme) == before, "{name} changes all the time");
        }
    }
}
